//! The app icon's pictures, and the Linux half of applying a choice (#2316):
//! a desktop there draws the icon theme's `tauri-explorer`, not one the
//! window carries, so a choice is an override in the user's own theme folder.

#[cfg(target_os = "linux")]
use std::path::Path;

use crate::domain::app_icon::AppIcon;

/// The icon's `.ico`; every frame is a PNG (`src-tauri/icons/gen_icons.py`).
fn ico(icon: AppIcon) -> &'static [u8] {
    match icon {
        AppIcon::Sunset => include_bytes!("../../../../icons/icon.ico"),
        AppIcon::Classic => include_bytes!("../../../../icons/classic/icon.ico"),
    }
}

/// The PNG to draw `icon` at `size` px with: the smallest frame at least that
/// large, else the largest.
pub fn png(icon: AppIcon, size: u32) -> &'static [u8] {
    let ico = ico(icon);
    let word = |at: usize| u32::from_le_bytes(ico[at..at + 4].try_into().unwrap()) as usize;
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    let entry = (0..count)
        .map(|ix| 6 + 16 * ix)
        // A width of 0 stands for 256.
        .map(|at| (if ico[at] == 0 { 256 } else { ico[at] as u32 }, at))
        .min_by_key(|(width, _)| (*width < size, width.abs_diff(size)))
        .map(|(_, at)| at)
        .expect("an icon has frames");
    let (length, start) = (word(entry + 8), word(entry + 12));
    &ico[start..start + length]
}

/// The sizes the Linux packages install; an override must cover each, since a
/// theme lookup takes an exact size anywhere before a near one here.
#[cfg(target_os = "linux")]
const THEME_SIZES: [u32; 3] = [32, 128, 256];

/// Makes `data_dir` (`$XDG_DATA_HOME`) show `icon` for the app: Classic is
/// written over the packaged Sunset, and Sunset takes that override away. Only
/// files holding exactly our Classic are ours; an icon the user put there
/// themselves is left alone. So `classic/icon.ico` must keep its bytes
/// (`src-tauri/icons/README.md`; `tests/app-icon.test.ts` holds it to them).
#[cfg(target_os = "linux")]
pub fn sync_theme(data_dir: &Path, icon: AppIcon) -> std::io::Result<()> {
    let theme = data_dir.join("icons/hicolor");
    let mut changed = false;
    for size in THEME_SIZES {
        let path = theme.join(format!("{size}x{size}/apps/tauri-explorer.png"));
        let classic = png(AppIcon::Classic, size);
        let current = match std::fs::read(&path) {
            Ok(bytes) => Some(bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        match (icon, current) {
            (AppIcon::Classic, None) => crate::model::atomic_file::write(&path, classic)?,
            (AppIcon::Sunset, Some(bytes)) if bytes == classic => std::fs::remove_file(&path)?,
            _ => continue,
        }
        changed = true;
    }
    if changed {
        // Desktops notice a theme change by the theme folder's own time.
        std::fs::File::open(&theme)?.set_modified(std::time::SystemTime::now())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn width(png: &[u8]) -> u32 {
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        u32::from_be_bytes(png[16..20].try_into().unwrap())
    }

    #[test]
    fn a_picture_is_never_smaller_than_asked_while_a_larger_one_exists() {
        for icon in AppIcon::ALL {
            for (asked, drawn) in [
                (1, 16),
                (16, 16),
                (30, 32),
                (50, 64),
                (256, 256),
                (900, 256),
            ] {
                assert_eq!(width(png(icon, asked)), drawn, "{icon:?} at {asked}");
            }
        }
        assert_ne!(png(AppIcon::Sunset, 32), png(AppIcon::Classic, 32));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn classic_overrides_the_theme_and_sunset_removes_the_override() {
        let data = tempfile::tempdir().unwrap();
        let file = |size: u32| {
            data.path().join(format!(
                "icons/hicolor/{size}x{size}/apps/tauri-explorer.png"
            ))
        };
        sync_theme(data.path(), AppIcon::Sunset).unwrap();
        assert_eq!(
            std::fs::read_dir(data.path()).unwrap().count(),
            0,
            "nothing to undo"
        );

        sync_theme(data.path(), AppIcon::Classic).unwrap();
        for size in THEME_SIZES {
            assert_eq!(width(&std::fs::read(file(size)).unwrap()), size);
        }
        sync_theme(data.path(), AppIcon::Sunset).unwrap();
        assert!(THEME_SIZES.iter().all(|size| !file(*size).exists()));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn an_icon_the_user_installed_is_kept() {
        let data = tempfile::tempdir().unwrap();
        let own = data
            .path()
            .join("icons/hicolor/128x128/apps/tauri-explorer.png");
        std::fs::create_dir_all(own.parent().unwrap()).unwrap();
        std::fs::write(&own, b"mine").unwrap();
        for icon in [AppIcon::Classic, AppIcon::Sunset] {
            sync_theme(data.path(), icon).unwrap();
            assert_eq!(std::fs::read(&own).unwrap(), b"mine");
        }
    }
}
