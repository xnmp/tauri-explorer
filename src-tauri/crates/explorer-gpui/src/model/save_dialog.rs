//! A save dialog with a title (`saveVideoCopy`'s "Save a copy of video").
//!
//! GPUI's `prompt_for_new_path` takes a folder and a suggested name only;
//! its Linux portal request is always titled "Save File". On Linux the
//! app asks the FileChooser portal itself ([`FileChooser`], behind
//! [`SavePortal`]), parented to the window as GPUI parents its own, and
//! falls back to GPUI's prompt when the portal fails; only the user
//! dismissing it cancels.
//! macOS and Windows keep GPUI's prompt, untitled (residual `PV-b-R3a`:
//! `NSSavePanel.title` and `IFileSaveDialog::SetTitle`).

use std::path::PathBuf;
use std::sync::Arc;

use futures::future::LocalBoxFuture;
use gpui_kit::{App, Task, Window};

/// What the dialog asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveRequest {
    pub title: &'static str,
    pub directory: PathBuf,
    pub name: String,
}

/// What a titled dialog answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PortalAnswer {
    /// The location chosen, as a URI.
    Chosen(String),
    /// The user dismissed it.
    Cancelled,
}

/// A dialog that takes a title (Linux: the FileChooser portal,
/// [`FileChooser`]). An error (no portal, the request failed, the portal's
/// "other" response) falls back to GPUI's prompt; only a dismissal
/// cancels.
pub trait SavePortal {
    fn ask(
        &self,
        request: &SaveRequest,
        window: &Window,
    ) -> LocalBoxFuture<'static, anyhow::Result<PortalAnswer>>;
}

/// Which dialog asks. [`SaveDialog::Gpui`] by default, so tests answer it
/// with `simulate_new_path_selection` and never reach the session bus;
/// the app installs [`SaveDialog::Titled`] with [`FileChooser`] on Linux
/// (`ui::run`).
#[derive(Clone, Default)]
pub enum SaveDialog {
    #[default]
    Gpui,
    Titled(Arc<dyn SavePortal>),
}

impl std::fmt::Debug for SaveDialog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Gpui => "Gpui",
            Self::Titled(_) => "Titled",
        })
    }
}

/// Asks where to save: `Ok(None)` when the dialog is dismissed.
pub fn prompt(
    dialog: &SaveDialog,
    request: SaveRequest,
    window: &Window,
    cx: &mut App,
) -> Task<anyhow::Result<Option<PathBuf>>> {
    match dialog {
        SaveDialog::Gpui => untitled(request, cx),
        SaveDialog::Titled(portal) => titled(portal.as_ref(), request, window, cx),
    }
}

fn untitled(request: SaveRequest, cx: &mut App) -> Task<anyhow::Result<Option<PathBuf>>> {
    let chosen = cx.prompt_for_new_path(&request.directory, Some(&request.name));
    cx.spawn(async move |_| chosen.await.unwrap_or(Ok(None)))
}

fn titled(
    portal: &dyn SavePortal,
    request: SaveRequest,
    window: &Window,
    cx: &mut App,
) -> Task<anyhow::Result<Option<PathBuf>>> {
    let asked = portal.ask(&request, window);
    cx.spawn(async move |cx| match asked.await {
        Ok(PortalAnswer::Chosen(uri)) => file_path(&uri)
            .map(Some)
            .ok_or_else(|| anyhow::anyhow!("the chosen location is not a local file")),
        Ok(PortalAnswer::Cancelled) => Ok(None),
        Err(error) => {
            log::warn!("save dialog: the titled dialog failed ({error}); asking GPUI");
            let chosen =
                cx.update(|cx| cx.prompt_for_new_path(&request.directory, Some(&request.name)));
            chosen.await.unwrap_or(Ok(None))
        }
    })
}

/// The FileChooser portal's `SaveFile`, modal to the window as GPUI
/// parents its own dialogs.
#[cfg(target_os = "linux")]
pub struct FileChooser;

#[cfg(target_os = "linux")]
impl SavePortal for FileChooser {
    fn ask(
        &self,
        request: &SaveRequest,
        window: &Window,
    ) -> LocalBoxFuture<'static, anyhow::Result<PortalAnswer>> {
        // Raw handles, read while the window is borrowed: the portal names
        // the window it is modal to (an X11 id, or a Wayland surface
        // exported through xdg-foreign before the request is sent).
        let handle = raw_window_handle::HasWindowHandle::window_handle(window)
            .ok()
            .map(|h| h.as_raw());
        let display = raw_window_handle::HasDisplayHandle::display_handle(window)
            .ok()
            .map(|d| d.as_raw());
        let request = request.clone();
        Box::pin(async move {
            let identifier = match handle {
                Some(handle) => {
                    ashpd::WindowIdentifier::from_raw_handle(&handle, display.as_ref()).await
                }
                None => None,
            };
            let reply = ashpd::desktop::file_chooser::SaveFileRequest::default()
                .identifier(identifier)
                .modal(true)
                .title(request.title)
                .current_name(request.name.as_str())
                .current_folder(&request.directory)?
                .send()
                .await?;
            portal_answer(
                reply
                    .response()
                    .map(|files| files.uris().iter().map(|u| u.to_string()).collect()),
            )
        })
    }
}

/// The portal's response as an answer: only `Cancelled` (and a success
/// naming no file) is the user dismissing it; `Other` (the dialog failed, not the user) is an error,
/// which falls back to GPUI's prompt.
#[cfg(target_os = "linux")]
fn portal_answer(response: Result<Vec<String>, ashpd::Error>) -> anyhow::Result<PortalAnswer> {
    match response {
        // The spec's success carries the chosen file's URI; one naming
        // none chose nothing, which is the user ending the dialog.
        Ok(uris) => Ok(uris
            .into_iter()
            .next()
            .map_or(PortalAnswer::Cancelled, PortalAnswer::Chosen)),
        Err(ashpd::Error::Response(ashpd::desktop::ResponseError::Cancelled)) => {
            Ok(PortalAnswer::Cancelled)
        }
        Err(error) => Err(error.into()),
    }
}

/// The local path a portal's `file://` answer names; anything else is no
/// answer.
fn file_path(uri: &str) -> Option<PathBuf> {
    let url = url::Url::parse(uri).ok()?;
    if url.scheme() != "file" {
        return None;
    }
    url.to_file_path().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn only_a_dismissal_cancels_the_portal() {
        use ashpd::desktop::ResponseError;
        let uri = "file:///home/me/a.webm".to_string();
        assert_eq!(
            portal_answer(Ok(vec![uri.clone()])).unwrap(),
            PortalAnswer::Chosen(uri)
        );
        assert_eq!(
            portal_answer(Err(ashpd::Error::Response(ResponseError::Cancelled))).unwrap(),
            PortalAnswer::Cancelled
        );
        assert!(portal_answer(Err(ashpd::Error::Response(ResponseError::Other))).is_err());
        // A success naming no file chose nothing: not a second dialog.
        assert_eq!(portal_answer(Ok(vec![])).unwrap(), PortalAnswer::Cancelled);
    }

    #[cfg(unix)]
    #[test]
    fn a_file_uri_names_its_path_and_nothing_else_does() {
        assert_eq!(
            file_path("file:///home/me/Videos/a%20copy%20%C3%A9.webm"),
            Some(PathBuf::from("/home/me/Videos/a copy \u{e9}.webm"))
        );
        assert_eq!(file_path("https://example.invalid/x.webm"), None);
        assert_eq!(file_path("not a uri"), None);
        assert_eq!(file_path(""), None);
        // A remote host is not a local path.
        assert_eq!(file_path("file://elsewhere/x.webm"), None);
    }
}
