//! A save dialog with a title (`saveVideoCopy`'s "Save a copy of video").
//!
//! GPUI's `prompt_for_new_path` takes a folder and a suggested name only;
//! its Linux portal request is always titled "Save File". On Linux the
//! app asks the FileChooser portal itself, parented to the window as GPUI
//! parents its own, and falls back to GPUI's prompt when the portal fails.
//! macOS and Windows keep GPUI's prompt, untitled (residual `PV-b-R3a`:
//! `NSSavePanel.title` and `IFileSaveDialog::SetTitle`).

use std::path::PathBuf;

use gpui_kit::{App, Task, Window};

/// What the dialog asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveRequest {
    pub title: &'static str,
    pub directory: PathBuf,
    pub name: String,
}

/// Which dialog asks. [`SaveDialog::Gpui`] by default, so tests answer it
/// with `simulate_new_path_selection` and never reach the session bus;
/// the app installs [`SaveDialog::Titled`] (`ui::run`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SaveDialog {
    #[default]
    Gpui,
    Titled,
}

/// Asks where to save: `Ok(None)` when the dialog is dismissed.
pub fn prompt(
    dialog: SaveDialog,
    request: SaveRequest,
    window: &Window,
    cx: &mut App,
) -> Task<anyhow::Result<Option<PathBuf>>> {
    match dialog {
        SaveDialog::Gpui => untitled(request, cx),
        SaveDialog::Titled => titled(request, window, cx),
    }
}

fn untitled(request: SaveRequest, cx: &mut App) -> Task<anyhow::Result<Option<PathBuf>>> {
    let chosen = cx.prompt_for_new_path(&request.directory, Some(&request.name));
    cx.spawn(async move |_| chosen.await.unwrap_or(Ok(None)))
}

#[cfg(not(target_os = "linux"))]
fn titled(request: SaveRequest, _: &Window, cx: &mut App) -> Task<anyhow::Result<Option<PathBuf>>> {
    untitled(request, cx)
}

#[cfg(target_os = "linux")]
fn titled(
    request: SaveRequest,
    window: &Window,
    cx: &mut App,
) -> Task<anyhow::Result<Option<PathBuf>>> {
    // Raw handles, read while the window is borrowed: the portal names the
    // window it is modal to (an X11 id, or a Wayland surface exported
    // through xdg-foreign before the request is sent).
    let handle = raw_window_handle::HasWindowHandle::window_handle(window)
        .ok()
        .map(|h| h.as_raw());
    let display = raw_window_handle::HasDisplayHandle::display_handle(window)
        .ok()
        .map(|d| d.as_raw());
    cx.spawn(async move |cx| {
        let identifier = match handle {
            Some(handle) => {
                ashpd::WindowIdentifier::from_raw_handle(&handle, display.as_ref()).await
            }
            None => None,
        };
        match portal(&request, identifier).await {
            Ok(chosen) => Ok(chosen),
            Err(error) => {
                log::warn!("save dialog: the FileChooser portal failed ({error}); asking GPUI");
                let chosen =
                    cx.update(|cx| cx.prompt_for_new_path(&request.directory, Some(&request.name)));
                chosen.await.unwrap_or(Ok(None))
            }
        }
    })
}

#[cfg(target_os = "linux")]
async fn portal(
    request: &SaveRequest,
    identifier: Option<ashpd::WindowIdentifier>,
) -> anyhow::Result<Option<PathBuf>> {
    let builder = ashpd::desktop::file_chooser::SaveFileRequest::default()
        .identifier(identifier)
        .modal(true)
        .title(request.title)
        .current_name(request.name.as_str())
        .current_folder(&request.directory)?;
    let reply = builder.send().await?;
    match reply.response() {
        Ok(files) => Ok(files.uris().first().and_then(|uri| file_path(uri.as_str()))),
        // Cancelled or closed.
        Err(ashpd::Error::Response(_)) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// The local path a portal's `file://` answer names; anything else is no
/// answer.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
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
