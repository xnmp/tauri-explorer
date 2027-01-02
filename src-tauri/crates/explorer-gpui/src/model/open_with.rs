//! The Open with… backend seam (#822): the installed-application catalogue
//! for a file and the launch of one of them, both the platform's
//! (`explorer_platform::files::open_with`). The app wires [`Apps::system`];
//! tests swap in a recording launch (and, when needed, a catalogue) so no
//! application is ever started.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use crate::domain::open_with::Application;

pub type Reply<T> = Pin<Box<dyn Future<Output = Result<T, String>> + Send>>;

/// Lists the applications for a file (wire path).
pub type Catalogue = Arc<dyn Fn(String) -> Reply<Vec<Application>> + Send + Sync>;

/// Opens a file (wire path) with an installed application by desktop ID.
/// The ID is passed through as data; nothing builds a command line from it.
pub type OpenWithLauncher = Arc<dyn Fn(String, String) -> Reply<()> + Send + Sync>;

/// Shows the OS's own Open with chooser for a file (`show_open_with_dialog`,
/// Windows #2199), modal to `owner` (HWND as `isize`, or 0).
pub type SystemChooser = Arc<dyn Fn(String, isize) -> Reply<()> + Send + Sync>;

#[derive(Clone)]
pub struct Apps {
    pub list: Catalogue,
    pub launch: OpenWithLauncher,
    pub show_system_dialog: SystemChooser,
}

impl Apps {
    /// The platform's catalogue and launcher, run on the platform runtime
    /// so neither blocks the UI thread.
    pub fn system() -> Self {
        Self {
            list: system_catalogue(),
            launch: Arc::new(|path, id| {
                Box::pin(async move {
                    crate::model::platform::spawn(
                        explorer_platform::files::open_with::open_file_with_application(path, id),
                    )
                    .await
                    .map_err(|e| e.to_string())
                })
            }),
            show_system_dialog: system_dialog(),
        }
    }
}

/// The platform's own Open with chooser (Windows #2199).
pub fn system_dialog() -> SystemChooser {
    Arc::new(|path, owner| {
        Box::pin(async move {
            crate::model::platform::spawn(
                explorer_platform::files::open_with::show_open_with_dialog(path, owner),
            )
            .await
            .map_err(|e| e.to_string())
        })
    })
}

/// The platform's catalogue: GIO's installed applications for the file's
/// content type (on Linux; elsewhere an error the menu never reaches).
pub fn system_catalogue() -> Catalogue {
    Arc::new(|path| {
        Box::pin(async move {
            let listed = crate::model::platform::spawn(
                explorer_platform::files::open_with::list_open_with_applications(path),
            )
            .await
            .map_err(|e| e.to_string())?;
            Ok(crate::model::platform::spawn_blocking(move || applications(&listed)).await)
        })
    })
}

fn applications(
    listed: &[explorer_platform::files::open_with::OpenWithApplication],
) -> Vec<Application> {
    listed
        .iter()
        .map(|app| Application {
            id: app.id().to_string(),
            name: app.name().to_string(),
            description: app.description().map(str::to_string),
            icon: app.icon().and_then(icon_svg),
        })
        .collect()
}

/// The widest an application's picture is kept, in pixels.
const ICON_SIDE: u32 = 96;

/// An application's icon file as a self-contained SVG: itself, or its
/// picture, shrunk, in a square one.
fn icon_svg(file: &std::path::Path) -> Option<String> {
    use base64::Engine as _;
    if file.extension().is_some_and(|ext| ext == "svg") {
        return std::fs::read_to_string(file).ok();
    }
    let picture = image::open(file).ok()?;
    let picture = match picture.width().max(picture.height()) > ICON_SIDE {
        true => picture.thumbnail(ICON_SIDE, ICON_SIDE),
        false => picture,
    };
    let mut png = std::io::Cursor::new(Vec::new());
    (picture.to_rgba8())
        .write_to(&mut png, image::ImageFormat::Png)
        .ok()?;
    let data = base64::engine::general_purpose::STANDARD.encode(png.into_inner());
    Some(format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {ICON_SIDE} {ICON_SIDE}"><image width="{ICON_SIDE}" height="{ICON_SIDE}" href="data:image/png;base64,{data}"/></svg>"#
    ))
}
