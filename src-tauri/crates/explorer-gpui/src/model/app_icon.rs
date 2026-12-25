//! The app icon's pictures, and the Linux half of applying a choice (#2316):
//! a desktop there draws the icon its launcher entry names, not one the window
//! carries, so a choice is an entry and an icon in the user's own folders.

#[cfg(target_os = "linux")]
use std::path::{Path, PathBuf};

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

/// The sizes the Linux packages install.
#[cfg(target_os = "linux")]
const THEME_SIZES: [u32; 3] = [32, 128, 256];

/// The packages' launcher entry, which an entry of the same name in the
/// user's own folder stands in for.
#[cfg(target_os = "linux")]
const ENTRY: &str = "applications/tauri-explorer.desktop";

/// The icon name Classic is saved under. Not the packaged one: of two icons
/// with one name Qt draws the system's, whatever the user's folder holds
/// (#2408).
#[cfg(target_os = "linux")]
const CLASSIC_NAME: &str = "tauri-explorer-classic";

/// Marks an entry this app wrote, with a checksum of the rest of it: one the
/// user has edited since is theirs.
#[cfg(target_os = "linux")]
const MARK: &str = "X-TauriExplorer-AppIcon=";

/// Makes the desktop show `icon` for the app. Classic is saved in the user's
/// icon theme in `data_dir` (`$XDG_DATA_HOME`), with a copy there of the
/// packaged launcher entry, found in `system` (`$XDG_DATA_DIRS`), that names
/// it. Sunset takes both away. It runs at every start, so the copy follows the
/// packaged entry across updates. An entry the user made is left alone. Beside
/// one, or without a packaged entry, Classic can only be written over the
/// packaged icon's name, which Qt does not follow.
#[cfg(target_os = "linux")]
pub fn sync_desktop(data_dir: &Path, system: &[PathBuf], icon: AppIcon) -> std::io::Result<()> {
    let classic = icon == AppIcon::Classic;
    let entry = data_dir.join(ENTRY);
    let own = match std::fs::read_to_string(&entry) {
        Ok(text) if is_ours(&text) => Some(text),
        // The user's. It may have been ours, and still name our icon.
        Ok(text) => return sync_icons(data_dir, classic, text.contains(CLASSIC_NAME)),
        // Theirs too: a link that leads nowhere, or not UTF-8.
        Err(_) if entry.symlink_metadata().is_ok() => return sync_icons(data_dir, classic, false),
        Err(_) => None,
    };
    let wanted = system
        .iter()
        .filter(|dir| *dir != data_dir)
        .find_map(|dir| std::fs::read_to_string(dir.join(ENTRY)).ok())
        .filter(|_| classic)
        .and_then(|packaged| classic_entry(&packaged));
    match wanted {
        Some(wanted) => {
            // The icon first: an entry never names one that is not there.
            sync_icons(data_dir, false, true)?;
            if own.as_ref() != Some(&wanted) {
                crate::model::atomic_file::write(&entry, wanted.as_bytes())?;
            }
        }
        None => {
            if own.is_some() {
                std::fs::remove_file(&entry)?;
            }
            sync_icons(data_dir, classic, false)?;
        }
    }
    Ok(())
}

/// The mark for an entry whose other lines are `lines`: FNV-1a, which every
/// version works out alike.
#[cfg(target_os = "linux")]
fn mark<'a>(lines: impl Iterator<Item = &'a str>) -> String {
    let sum = lines
        .flat_map(|line| line.bytes().chain(*b"\n"))
        .fold(0xcbf2_9ce4_8422_2325u64, |sum, byte| {
            (sum ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    format!("{MARK}{sum:016x}")
}

#[cfg(target_os = "linux")]
fn is_ours(entry: &str) -> bool {
    let rest = entry.lines().filter(|line| !line.starts_with(MARK));
    let mark = mark(rest);
    entry.lines().any(|line| line == mark)
}

/// `packaged` with Classic for its icon, or `None` if it is no launcher entry.
/// `TryExec` hides the copy once the package is gone.
#[cfg(target_os = "linux")]
fn classic_entry(packaged: &str) -> Option<String> {
    fn value<'a>(line: &'a str, key: &str) -> Option<&'a str> {
        let (name, value) = line.split_once('=')?;
        (name.trim() == key).then(|| value.trim())
    }
    let lines: Vec<&str> = packaged.lines().collect();
    let start = 1 + lines
        .iter()
        .position(|line| line.trim_end() == "[Desktop Entry]")?;
    let end = lines[start..]
        .iter()
        .position(|line| line.starts_with('['))
        .map_or(lines.len(), |len| start + len);
    let keys = &lines[start..end];
    let program = keys.iter().find_map(|line| value(line, "Exec"))?;
    let program = program.split_whitespace().next()?;
    let known = keys.iter().any(|line| value(line, "TryExec").is_some());
    let icon = format!("Icon={CLASSIC_NAME}");
    let try_exec = (!known && !program.contains(['"', '\\'])).then(|| format!("TryExec={program}"));

    let mut out =
        vec!["# Written by Tauri Explorer for its App Icon setting. Edit it and it is yours."];
    out.extend(&lines[..start]);
    let at = out.len();
    out.push(&icon);
    out.extend(try_exec.as_deref());
    out.extend(keys.iter().filter(|line| value(line, "Icon").is_none()));
    out.extend(&lines[end..]);
    let mark = mark(out.iter().copied());
    out.insert(at, &mark);
    Some(out.join("\n") + "\n")
}

/// Saves Classic over the packaged name (`over`, all that earlier versions
/// did) and under its own (`named`), or takes it away from there. Only files holding exactly
/// our Classic are ours, so `classic/icon.ico` must keep its bytes
/// (`src-tauri/icons/README.md`; `tests/app-icon.test.ts` holds it to them).
#[cfg(target_os = "linux")]
fn sync_icons(data_dir: &Path, over: bool, named: bool) -> std::io::Result<()> {
    let theme = data_dir.join("icons/hicolor");
    let mut changed = false;
    for size in THEME_SIZES {
        let ours = png(AppIcon::Classic, size);
        for (name, wanted) in [("tauri-explorer", over), (CLASSIC_NAME, named)] {
            let path = theme.join(format!("{size}x{size}/apps/{name}.png"));
            let current = match std::fs::read(&path) {
                Ok(bytes) => Some(bytes),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => return Err(e),
            };
            match (wanted, current) {
                (true, None) => crate::model::atomic_file::write(&path, ours)?,
                (false, Some(bytes)) if bytes == ours => std::fs::remove_file(&path)?,
                _ => continue,
            }
            changed = true;
        }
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
    struct Desk {
        root: tempfile::TempDir,
    }

    #[cfg(target_os = "linux")]
    impl Desk {
        const PACKAGED: &str = include_str!("../../../../../packaging/tauri-explorer.desktop");

        /// A user's folder beside a system one with the package's entry.
        fn new() -> Self {
            let root = tempfile::tempdir().unwrap();
            let desk = Desk { root };
            desk.package(Self::PACKAGED);
            desk
        }
        fn package(&self, entry: &str) {
            let path = self.system().join(ENTRY);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, entry).unwrap();
        }
        fn system(&self) -> PathBuf {
            self.root.path().join("system")
        }
        fn data(&self) -> PathBuf {
            self.root.path().join("data")
        }
        fn choose(&self, icon: AppIcon) {
            let system = [self.root.path().join("none"), self.system()];
            sync_desktop(&self.data(), &system, icon).unwrap();
        }
        fn entry(&self) -> Option<String> {
            std::fs::read_to_string(self.data().join(ENTRY)).ok()
        }
        fn icon(&self, name: &str, size: u32) -> PathBuf {
            self.data()
                .join(format!("icons/hicolor/{size}x{size}/apps/{name}.png"))
        }
        fn write(&self, path: PathBuf, bytes: &[u8]) {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, bytes).unwrap();
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn classic_has_its_own_name_and_entry_and_sunset_removes_both() {
        let desk = Desk::new();
        desk.choose(AppIcon::Sunset);
        assert!(!desk.data().exists(), "nothing to undo");

        desk.choose(AppIcon::Classic);
        let entry = desk.entry().unwrap();
        let icons: Vec<&str> = entry.lines().filter(|l| l.starts_with("Icon=")).collect();
        assert_eq!(icons, ["Icon=tauri-explorer-classic"]);
        // Everything else the package says stays.
        for line in Desk::PACKAGED.lines().filter(|l| !l.starts_with("Icon=")) {
            assert!(entry.lines().any(|l| l == line), "{line}");
        }
        assert!(entry.lines().any(|l| l == "TryExec=tauri-explorer"));
        for size in THEME_SIZES {
            let saved = std::fs::read(desk.icon(CLASSIC_NAME, size)).unwrap();
            assert_eq!(width(&saved), size);
            assert!(!desk.icon("tauri-explorer", size).exists());
        }

        desk.choose(AppIcon::Sunset);
        assert_eq!(desk.entry(), None);
        assert!(THEME_SIZES
            .iter()
            .all(|size| !desk.icon(CLASSIC_NAME, *size).exists()));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_entry_follows_the_packages_across_an_update() {
        let desk = Desk::new();
        desk.choose(AppIcon::Classic);
        desk.package(
            "[Desktop Entry]\nName=New\nExec=\"/opt/a b\" %U\nIcon=tauri-explorer\n\
             Actions=tab;\n\n[Desktop Action tab]\nName=Tab\nIcon=tab\nExec=x --new-tab\n",
        );
        desk.choose(AppIcon::Classic);
        let entry = desk.entry().unwrap();
        assert!(entry.contains("Name=New\nExec=\"/opt/a b\" %U\nActions=tab;\n"));
        assert!(entry.contains("[Desktop Action tab]\nName=Tab\nIcon=tab\nExec=x --new-tab\n"));
        assert!(
            !entry.contains("TryExec"),
            "a quoted program is not guessed"
        );
        assert!(!entry.contains("Icon=tauri-explorer\n"));
        // A line of the package's own spelling, and a file cut short.
        desk.package("[Desktop Entry]\nName=New\nExec = x\nIcon = tauri-explorer\n");
        desk.choose(AppIcon::Classic);
        let entry = desk.entry().unwrap();
        let icons = entry.lines().filter(|l| l.starts_with("Icon"));
        assert_eq!(icons.collect::<Vec<_>>(), ["Icon=tauri-explorer-classic"]);
        desk.package("");
        desk.choose(AppIcon::Classic);
        assert_eq!(desk.entry(), None);
        desk.package(Desk::PACKAGED);
        desk.choose(AppIcon::Classic);

        // With the package gone, so is what stood in for its entry.
        std::fs::remove_file(desk.system().join(ENTRY)).unwrap();
        desk.choose(AppIcon::Classic);
        assert_eq!(desk.entry(), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn what_the_user_made_is_kept() {
        for icon in [AppIcon::Classic, AppIcon::Sunset] {
            let desk = Desk::new();
            let own = "[Desktop Entry]\nName=Mine\nExec=mine\n";
            desk.write(desk.data().join(ENTRY), own.as_bytes());
            desk.write(desk.icon("tauri-explorer", 128), b"mine");
            // Earlier versions wrote Classic over the packaged name.
            desk.write(desk.icon("tauri-explorer", 32), png(AppIcon::Classic, 32));
            desk.choose(icon);
            assert_eq!(desk.entry().as_deref(), Some(own));
            assert_eq!(
                std::fs::read(desk.icon("tauri-explorer", 128)).unwrap(),
                b"mine"
            );
            // Beside their entry Classic still stands in for the packaged
            // icon, as earlier versions had it.
            let over = desk.icon("tauri-explorer", 32).exists();
            assert_eq!(over, icon == AppIcon::Classic);
        }
        let desk = Desk::new();
        desk.write(desk.icon("tauri-explorer", 32), png(AppIcon::Classic, 32));
        desk.choose(AppIcon::Classic);
        assert!(
            !desk.icon("tauri-explorer", 32).exists(),
            "ours names its own"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn an_entry_of_ours_that_the_user_edits_is_theirs() {
        let desk = Desk::new();
        desk.choose(AppIcon::Classic);
        let edited = desk.entry().unwrap() + "NoDisplay=true\n";
        desk.write(desk.data().join(ENTRY), edited.as_bytes());
        for icon in [AppIcon::Classic, AppIcon::Sunset] {
            desk.choose(icon);
            assert_eq!(desk.entry().as_deref(), Some(edited.as_str()));
            assert!(desk.icon(CLASSIC_NAME, 128).exists(), "it names this icon");
        }
    }
}
