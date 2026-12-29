//! The address bar's leading icon and the crumbs after it
//! (`NavigationBar.svelte`'s `anchor`, `driveAnchor`; `wsl.ts`): the icon
//! stands in for the home folder, a WSL distribution or home, a Google Drive
//! or removable mount, the Recycle Bin, or the root.

use super::paths::{Crumb, Grammar, TRASH_ANCHOR};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnchorKind {
    Home,
    WslHome,
    WslRoot,
    GoogleDrive,
    Removable,
    Trash,
    Root,
}

/// A mounted volume the address bar marks with its own icon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mount {
    pub path: String,
    pub google_drive: bool,
    /// The drive list's dimmed label: a Windows drive's `E:`.
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddressBar {
    pub kind: AnchorKind,
    /// The folder the icon opens.
    pub path: String,
    pub crumbs: Vec<Crumb>,
}

/// Google Drive File Stream nests personal files under this folder, which
/// folds into the drive's icon.
const MY_DRIVE: &str = "My Drive";

pub fn address_bar(path: &str, home: Option<&str>, mounts: &[Mount]) -> AddressBar {
    resolve(Grammar::HOST, path, home, mounts)
}

fn resolve(grammar: Grammar, path: &str, home: Option<&str>, mounts: &[Mount]) -> AddressBar {
    let (anchor, crumbs) = grammar.breadcrumbs(path, home);
    if anchor.label == TRASH_ANCHOR {
        return AddressBar {
            kind: AnchorKind::Trash,
            path: anchor.path,
            crumbs,
        };
    }
    let (_, full) = grammar.breadcrumbs(path, None);
    wsl(&full)
        .or_else(|| mounted(grammar, &full, mounts))
        .unwrap_or_else(|| AddressBar {
            kind: if anchor.label == "~" {
                AnchorKind::Home
            } else {
                AnchorKind::Root
            },
            path: anchor.path,
            crumbs,
        })
}

/// `full`, with the icon standing in for crumbs up to and including `last`.
fn folded(kind: AnchorKind, full: &[Crumb], last: usize) -> AddressBar {
    AddressBar {
        kind,
        path: full[last].path.clone(),
        crumbs: full[last + 1..].to_vec(),
    }
}

fn wsl(full: &[Crumb]) -> Option<AddressBar> {
    if let Some(i) = full.iter().position(|c| is_wsl_home(&c.path)) {
        return Some(folded(AnchorKind::WslHome, full, i));
    }
    let root = full.first()?;
    is_wsl_root(&root.path).then(|| folded(AnchorKind::WslRoot, full, 0))
}

fn mounted(grammar: Grammar, full: &[Crumb], mounts: &[Mount]) -> Option<AddressBar> {
    let (i, mount) = full.iter().enumerate().find_map(|(i, crumb)| {
        let same = |m: &&Mount| {
            grammar.is_within(&crumb.path, &m.path) && grammar.is_within(&m.path, &crumb.path)
        };
        mounts.iter().find(same).map(|m| (i, m))
    })?;
    if mount.google_drive {
        let nested = full.get(i + 1).is_some_and(|c| c.label == MY_DRIVE);
        return Some(folded(
            AnchorKind::GoogleDrive,
            full,
            i + usize::from(nested),
        ));
    }
    // A removable mount stays a crumb after the icon, named by its bare
    // drive letter when it has one (#252).
    let mut crumbs = full[i..].to_vec();
    let letter =
        drive_letter(&crumbs[0].path).or_else(|| mount.detail.as_deref().and_then(bare_letter));
    if let Some(letter) = letter {
        crumbs[0].label = letter.to_ascii_uppercase().to_string();
    }
    Some(AddressBar {
        kind: AnchorKind::Removable,
        path: crumbs[0].path.clone(),
        crumbs,
    })
}

/// `E:\…` → `E`.
pub fn drive_letter(path: &str) -> Option<char> {
    let mut chars = path.chars();
    let letter = chars.next().filter(char::is_ascii_alphabetic)?;
    (chars.next() == Some(':')).then_some(letter)
}

/// `E:` or `E` → `E`; `None` for any longer label.
fn bare_letter(detail: &str) -> Option<char> {
    let mut chars = detail.strip_suffix(':').unwrap_or(detail).chars();
    let letter = chars.next().filter(char::is_ascii_alphabetic)?;
    chars.next().is_none().then_some(letter)
}

/// The segments after a WSL share's server (`\\wsl.localhost\Distro\…`, or
/// the older `\\wsl$\…`); `None` for any other path.
fn wsl_segments(path: &str) -> Option<Vec<&str>> {
    let unc = path.strip_prefix("\\\\").or(path.strip_prefix("//"))?;
    let mut parts = unc.split(['\\', '/']).filter(|s| !s.is_empty());
    let server = parts.next()?;
    ["wsl.localhost", "wsl$"]
        .iter()
        .any(|s| server.eq_ignore_ascii_case(s))
        .then(|| parts.collect())
}

fn is_wsl_root(path: &str) -> bool {
    wsl_segments(path).is_some_and(|s| s.len() == 1)
}

fn is_wsl_home(path: &str) -> bool {
    wsl_segments(path).is_some_and(|s| s.len() == 3 && s[1].eq_ignore_ascii_case("home"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: Option<&str> = Some("C:\\Users\\me");

    fn windows(path: &str, mounts: &[Mount]) -> (AnchorKind, String, Vec<String>) {
        shown(resolve(Grammar::WINDOWS, path, HOME, mounts))
    }

    fn posix(path: &str, mounts: &[Mount]) -> (AnchorKind, String, Vec<String>) {
        shown(resolve(Grammar::POSIX, path, Some("/home/me"), mounts))
    }

    fn shown(bar: AddressBar) -> (AnchorKind, String, Vec<String>) {
        let labels = bar.crumbs.into_iter().map(|c| c.label).collect();
        (bar.kind, bar.path, labels)
    }

    fn mount(path: &str, google_drive: bool, detail: Option<&str>) -> Mount {
        Mount {
            path: path.into(),
            google_drive,
            detail: detail.map(Into::into),
        }
    }

    fn expect(kind: AnchorKind, path: &str, crumbs: &[&str]) -> (AnchorKind, String, Vec<String>) {
        (
            kind,
            path.into(),
            crumbs.iter().map(|c| c.to_string()).collect(),
        )
    }

    #[test]
    fn a_wsl_distribution_and_its_homes_take_the_icon() {
        use AnchorKind::{Root, WslHome, WslRoot};
        let root = "\\\\wsl.localhost\\Ubuntu";
        let home = "\\\\wsl.localhost\\Ubuntu\\home\\me";
        assert_eq!(windows(root, &[]), expect(WslRoot, root, &[]));
        assert_eq!(
            windows(&format!("{root}\\etc\\apt"), &[]),
            expect(WslRoot, root, &["etc", "apt"])
        );
        // `/home` alone is nobody's home.
        assert_eq!(
            windows(&format!("{root}\\home"), &[]),
            expect(WslRoot, root, &["home"])
        );
        assert_eq!(windows(home, &[]), expect(WslHome, home, &[]));
        assert_eq!(
            windows(&format!("{home}\\src"), &[]),
            expect(WslHome, home, &["src"])
        );
        assert_eq!(windows("\\\\WSL$\\Debian", &[]).0, WslRoot);
        assert_eq!(windows("\\\\nas\\home\\me\\x", &[]).0, Root);
    }

    #[test]
    fn google_drive_folds_its_mount_and_my_drive_into_the_icon() {
        use AnchorKind::{GoogleDrive, Home};
        let g = [mount("G:\\", true, Some("G:"))];
        assert_eq!(windows("G:\\", &g), expect(GoogleDrive, "G:\\", &[]));
        assert_eq!(
            windows("g:\\My Drive\\Taxes", &g),
            expect(GoogleDrive, "g:\\My Drive", &["Taxes"])
        );
        assert_eq!(
            windows("G:\\Shared drives", &g),
            expect(GoogleDrive, "G:\\", &["Shared drives"])
        );
        // A mount inside the home folder wins over the home icon.
        let rclone = [mount("/home/me/GoogleDrive", true, None)];
        assert_eq!(
            posix("/home/me/GoogleDrive/a", &rclone),
            expect(GoogleDrive, "/home/me/GoogleDrive", &["a"])
        );
        assert_eq!(posix("/home/me/GoogleDriveOld", &rclone).0, Home);
    }

    #[test]
    fn a_removable_mount_keeps_its_crumb_named_by_its_letter() {
        use AnchorKind::Removable;
        let e = [mount("E:\\", false, Some("E:"))];
        assert_eq!(
            windows("e:\\photos", &e),
            expect(Removable, "e:\\", &["E", "photos"])
        );
        let usb = [mount("/media/me/USB", false, Some("sdb1"))];
        assert_eq!(
            posix("/media/me/USB/photos", &usb),
            expect(Removable, "/media/me/USB", &["USB", "photos"])
        );
        assert_eq!(posix("/media/me", &usb).0, AnchorKind::Root);
    }

    #[test]
    fn home_root_and_the_recycle_bin_keep_their_icons() {
        use AnchorKind::{Home, Root, Trash};
        assert_eq!(posix("/home/me/x", &[]), expect(Home, "/home/me", &["x"]));
        assert_eq!(posix("/etc", &[]), expect(Root, "/", &["etc"]));
        assert_eq!(posix("trash://", &[]).0, Trash);
        assert_eq!(windows("C:\\Users\\me\\x", &[]).0, Home);
        assert_eq!(
            windows("C:\\Windows", &[]),
            expect(Root, "C:\\", &["C:", "Windows"])
        );
        assert_eq!(posix("", &[]).0, Root);
    }
}
