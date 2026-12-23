//! The icon on the user's shortcuts to this app (#2335). Windows' taskbar
//! draws a window with the icon of the Start Menu shortcut that opens its
//! executable, whatever icon the window itself carries, and reads it when the
//! app's first window opens.

use std::path::{Path, PathBuf};

use windows::core::{Interface, HSTRING};
use windows::Win32::System::Com::{
    CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READWRITE,
};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};

use crate::files::windows_restore::StaApartment;

/// Shows the executable's icon resource `resource` on the user's Start Menu
/// and taskbar shortcuts to it. A machine-wide shortcut needs an
/// administrator to change, so it keeps its icon.
pub fn show_icon(resource: u16) {
    let (Some(roaming), Ok(exe)) = (dirs::config_dir(), std::env::current_exe()) else {
        return;
    };
    for folder in [
        r"Microsoft\Windows\Start Menu\Programs",
        r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar",
    ] {
        show_icon_in(&roaming.join(folder), &exe, resource);
    }
}

fn show_icon_in(folder: &Path, exe: &Path, resource: u16) {
    let Ok(_apartment) = StaApartment::new() else {
        return;
    };
    // Scoop's shortcuts go through a junction, so compare real paths.
    let Ok(exe) = dunce::canonicalize(exe) else {
        return;
    };
    for entry in ignore::WalkBuilder::new(folder)
        .standard_filters(false)
        .build()
        .flatten()
    {
        let path = entry.path();
        if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
        {
            if let Err(e) = set_icon(path, &exe, resource) {
                log::warn!("could not change a shortcut's icon: {e}");
            }
        }
    }
}

/// Changes one shortcut, if it opens `exe` and still shows one of its icons:
/// a picture the user gave it themselves stays.
fn set_icon(shortcut: &Path, exe: &Path, resource: u16) -> windows::core::Result<()> {
    let mut text = [0u16; 1024];
    // SAFETY: COM is initialised on this thread, and every buffer outlives
    // its call.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        let file: IPersistFile = link.cast()?;
        file.Load(&HSTRING::from(shortcut), STGM_READWRITE)?;
        link.GetPath(&mut text, std::ptr::null_mut(), 0)?;
        let target = path_in(&text);
        // By name first: resolving another program's path could wait on an
        // unreachable network drive.
        let named = |path: &Path| path.file_name().map(|n| n.to_ascii_lowercase());
        if named(&target) != named(exe) || !dunce::canonicalize(&target).is_ok_and(|t| t == exe) {
            return Ok(());
        }
        let mut index = 0;
        link.GetIconLocation(&mut text, &mut index)?;
        let current = path_in(&text);
        // Negative: a resource id rather than a position.
        let wanted = -i32::from(resource);
        let own = current.as_os_str().is_empty() || current == target;
        if !own || (current == target && index == wanted) {
            return Ok(());
        }
        link.SetIconLocation(&HSTRING::from(target.as_path()), wanted)?;
        file.Save(None, true)
    }
}

fn path_in(text: &[u16]) -> PathBuf {
    use std::os::windows::ffi::OsStringExt;
    let end = text.iter().position(|c| *c == 0).unwrap_or(text.len());
    std::ffi::OsString::from_wide(&text[..end]).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(at: &Path) -> (IShellLinkW, IPersistFile) {
        // SAFETY: the caller holds an apartment.
        unsafe {
            let link: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            let file: IPersistFile = link.cast().unwrap();
            if at.exists() {
                file.Load(&HSTRING::from(at), STGM_READWRITE).unwrap();
            }
            (link, file)
        }
    }

    fn make(at: &Path, target: &Path, icon: Option<&Path>) {
        let (link, file) = link(at);
        // SAFETY: as above.
        unsafe {
            link.SetPath(&HSTRING::from(target)).unwrap();
            link.SetArguments(&HSTRING::from("--kept")).unwrap();
            if let Some(icon) = icon {
                link.SetIconLocation(&HSTRING::from(icon), 0).unwrap();
            }
            file.Save(&HSTRING::from(at), true).unwrap();
        }
    }

    fn icon(at: &Path) -> (PathBuf, i32) {
        let (link, _) = link(at);
        let (mut text, mut index) = ([0u16; 1024], 0);
        // SAFETY: as above.
        unsafe { link.GetIconLocation(&mut text, &mut index).unwrap() };
        (path_in(&text), index)
    }

    #[test]
    fn only_the_apps_own_shortcuts_change_and_a_custom_icon_stays() {
        let _apartment = StaApartment::new().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(dir.path()).unwrap();
        let [app, other, custom] = ["app.exe", "other.exe", "mine.ico"].map(|name| {
            let path = root.join(name);
            std::fs::write(&path, b"").unwrap();
            path
        });
        let menu = root.join("menu");
        std::fs::create_dir_all(menu.join("Scoop Apps")).unwrap();
        let plain = menu.join("app.lnk");
        let nested = menu.join("Scoop Apps").join("app.lnk");
        let foreign = menu.join("other.lnk");
        let customised = menu.join("custom.lnk");
        make(&plain, &app, None);
        make(&nested, &app, Some(&app));
        make(&foreign, &other, None);
        make(&customised, &app, Some(&custom));
        let untouched = icon(&foreign);

        for resource in [2, 3, 2] {
            show_icon_in(&menu, &app, resource);
            let wanted = (app.clone(), -i32::from(resource));
            assert_eq!(icon(&plain), wanted);
            assert_eq!(icon(&nested), wanted);
        }
        assert_eq!(icon(&foreign), untouched);
        assert_eq!(icon(&customised), (custom, 0));

        let mut arguments = [0u16; 64];
        // SAFETY: as above.
        unsafe { link(&plain).0.GetArguments(&mut arguments).unwrap() };
        assert_eq!(path_in(&arguments), Path::new("--kept"));
    }
}
