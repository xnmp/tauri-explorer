//! Path presentation: breadcrumbs, tab and window titles, address-bar input.
//! Ports of `breadcrumb` logic in `NavigationBar.svelte`, `tab-title.ts` and
//! `autocomplete.ts`. Paths are wire paths with `/` separators (Unix and the
//! forward-slash form the WebView shell also normalises to).

use std::collections::{BTreeSet, HashMap};

pub const APP_WINDOW_TITLE: &str = "Tauri Explorer";

/// Last path segment; `/` for the root.
pub fn basename(path: &str) -> &str {
    Grammar::HOST.basename(path)
}

/// Which path grammar applies (`path.ts`, `navigation.ts`): POSIX, where `\`
/// is a name character, or Windows, where `\` and `/` both separate and a
/// path may start at a drive (`C:`) or a share (`\\server\share`). The free
/// functions use [`Grammar::HOST`]; tests use [`Grammar::WINDOWS`] on any host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grammar {
    windows: bool,
}

/// A Windows path's root: how it is labelled as a crumb, the folder it
/// opens (always with a separator, A:070), and the rest of the path.
struct Root<'a> {
    label: String,
    path: String,
    rest: &'a str,
}

impl Grammar {
    pub const POSIX: Self = Self { windows: false };
    pub const WINDOWS: Self = Self { windows: true };
    pub const HOST: Self = Self {
        windows: cfg!(windows),
    };

    fn is_sep(self, c: char) -> bool {
        c == '/' || (self.windows && c == '\\')
    }

    /// The drive (`C:`, `C:\…`) or share (`\\srv\share\…`, either
    /// separator) a Windows path starts at (`parseBreadcrumbs`' `UNC_PATH`).
    fn root(self, path: &str) -> Option<Root<'_>> {
        if !self.windows {
            return None;
        }
        let b = path.as_bytes();
        if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
            let rest = &path[2..];
            if rest.is_empty() || rest.starts_with(['/', '\\']) {
                let label = path[..2].to_string();
                let path = format!("{label}\\");
                return Some(Root { label, path, rest });
            }
        }
        let tail = path.strip_prefix(['/', '\\'])?.strip_prefix(['/', '\\'])?;
        let mut parts = tail.splitn(2, ['/', '\\']);
        let server = parts.next().filter(|s| !s.is_empty())?;
        let after = parts.next()?.trim_start_matches(['/', '\\']);
        let share_len = after.find(['/', '\\']).unwrap_or(after.len());
        let share = &after[..share_len];
        if share.is_empty() {
            return None;
        }
        let root = format!("\\\\{server}\\{share}");
        Some(Root {
            label: root.clone(),
            path: root,
            rest: &after[share_len..],
        })
    }

    fn parts(self, path: &str) -> Vec<&str> {
        path.split(|c| self.is_sep(c))
            .filter(|s| !s.is_empty())
            .collect()
    }

    /// `root` then `parts`, separated by `\`.
    fn under(root: &Root, parts: &[&str]) -> String {
        let mut out = root.path.clone();
        for (i, part) in parts.iter().enumerate() {
            if i > 0 || !out.ends_with('\\') {
                out.push('\\');
            }
            out.push_str(part);
        }
        out
    }

    /// Whether `path` starts at a root: `/`, or on Windows a drive or share.
    pub fn is_absolute(self, path: &str) -> bool {
        path.starts_with('/') || self.root(path).is_some()
    }

    /// Last path segment (a drive's is `C:`); `/` for the root.
    pub fn basename(self, path: &str) -> &str {
        match self.parts(path).last() {
            Some(last) => last,
            None if path.is_empty() => "",
            None => "/",
        }
    }

    /// Parent directory, `None` at the root (`getParentPath`): a drive's
    /// or share's root has none (C:834237fa4).
    pub fn parent(self, path: &str) -> Option<String> {
        if let Some(root) = self.root(path) {
            let parts = self.parts(root.rest);
            return (!parts.is_empty()).then(|| Self::under(&root, &parts[..parts.len() - 1]));
        }
        let trimmed = path.trim_end_matches('/');
        if trimmed.is_empty() {
            return None;
        }
        match trimmed.rfind('/') {
            Some(0) => Some("/".into()),
            Some(i) => Some(trimmed[..i].to_string()),
            None => None,
        }
    }

    /// Whether `path` is `dir` or lies inside it (whole segments only); a
    /// Windows path compares by [`directory_key`] (case and separators).
    pub fn is_within(self, path: &str, dir: &str) -> bool {
        let (path, dir) = if self.windows {
            (directory_key(path), directory_key(dir))
        } else {
            (path.to_string(), dir.trim_end_matches('/').to_string())
        };
        let dir = dir.trim_end_matches('/');
        path == dir
            || path
                .strip_prefix(dir)
                .is_some_and(|rest| rest.starts_with('/'))
    }

    /// `joinPath`: a Windows folder keeps its separator style.
    pub fn join(self, dir: &str, name: &str) -> String {
        if dir.ends_with(|c| self.is_sep(c)) {
            format!("{dir}{name}")
        } else if self.windows && dir.contains('\\') && !dir.contains('/') {
            format!("{dir}\\{name}")
        } else {
            format!("{dir}/{name}")
        }
    }

    /// `rest`'s segments with `.` and `..` applied.
    fn resolve(self, rest: &str) -> Vec<&str> {
        let mut parts: Vec<&str> = Vec::new();
        for seg in rest.split(|c| self.is_sep(c)) {
            match seg {
                "" | "." => {}
                ".." => {
                    parts.pop();
                }
                s => parts.push(s),
            }
        }
        parts
    }

    /// Normalises typed address-bar text: tilde, trailing separators,
    /// `.`/`..`; a bare drive letter is its root, `E:\` (A:070).
    pub fn normalize_input(self, input: &str, home: Option<&str>) -> String {
        let expanded = self.expand_tilde(input.trim(), home);
        match self.root(&expanded) {
            Some(mut root) => {
                if root.label.len() == 2 {
                    root.path = root.path.to_uppercase();
                }
                Self::under(&root, &self.resolve(root.rest))
            }
            None => format!("/{}", self.resolve(&expanded).join("/")),
        }
    }

    pub fn expand_tilde(self, input: &str, home: Option<&str>) -> String {
        match (input, home) {
            ("~", Some(h)) => h.to_string(),
            (s, Some(h)) if s.starts_with("~/") => self.join(h, &s[2..]),
            (s, _) => s.to_string(),
        }
    }

    /// Leading anchor plus one crumb per segment (`parseBreadcrumbs`, the
    /// navigation bar's anchor). Under `home` the home prefix collapses into
    /// the anchor (labelled "~"); otherwise the anchor is "/", opening a
    /// Windows path's drive or share, which is its first crumb.
    pub fn breadcrumbs(self, path: &str, home: Option<&str>) -> (Crumb, Vec<Crumb>) {
        if let Some(rest) = path.strip_prefix(TRASH_ROOT) {
            return (
                Crumb {
                    label: TRASH_ANCHOR.into(),
                    path: TRASH_ROOT.into(),
                },
                build_crumbs(TRASH_ROOT, self.parts(rest)),
            );
        }
        let Some(root) = self.root(path) else {
            let home = home.filter(|h| !h.is_empty() && *h != "/");
            let (anchor, rest) = match home {
                Some(h)
                    if path == h || path.starts_with(&format!("{}/", h.trim_end_matches('/'))) =>
                {
                    (
                        Crumb {
                            label: "~".into(),
                            path: h.to_string(),
                        },
                        &path[h.trim_end_matches('/').len()..],
                    )
                }
                _ => (
                    Crumb {
                        label: "/".into(),
                        path: "/".into(),
                    },
                    path,
                ),
            };
            let crumbs = build_crumbs(&anchor.path, self.parts(rest));
            return (anchor, crumbs);
        };
        let parts = self.parts(root.rest);
        let mut crumbs = Vec::with_capacity(1 + parts.len());
        crumbs.push(Crumb {
            label: root.label.clone(),
            path: root.path.clone(),
        });
        for i in 0..parts.len() {
            crumbs.push(Crumb {
                label: parts[i].to_string(),
                path: Self::under(&root, &parts[..=i]),
            });
        }
        let home_crumbs = home
            .filter(|h| self.is_within(path, h))
            .and_then(|h| Some((h, self.root(h)?)))
            .map(|(h, r)| (h, 1 + self.parts(r.rest).len()));
        match home_crumbs {
            Some((h, n)) => (
                Crumb {
                    label: "~".into(),
                    path: h.to_string(),
                },
                crumbs.split_off(n.min(crumbs.len())),
            ),
            None => (
                Crumb {
                    label: "/".into(),
                    path: root.path,
                },
                crumbs,
            ),
        }
    }
}

/// Parent directory, `None` at the root.
pub fn parent(path: &str) -> Option<String> {
    Grammar::HOST.parent(path)
}

/// Whether `path` is `dir` or lies inside it (whole segments only).
pub fn is_within(path: &str, dir: &str) -> bool {
    Grammar::HOST.is_within(path, dir)
}

pub fn join(dir: &str, name: &str) -> String {
    Grammar::HOST.join(dir, name)
}

/// `~` / `~/x` → home-relative absolute path.
pub fn expand_tilde(input: &str, home: Option<&str>) -> String {
    Grammar::HOST.expand_tilde(input, home)
}

/// Normalises typed address-bar text (`Grammar::normalize_input`).
pub fn normalize_input(input: &str, home: Option<&str>) -> String {
    Grammar::HOST.normalize_input(input, home)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Crumb {
    pub label: String,
    /// Directory this crumb navigates to.
    pub path: String,
}

/// Leading anchor plus crumbs (`Grammar::breadcrumbs`).
pub fn breadcrumbs(path: &str, home: Option<&str>) -> (Crumb, Vec<Crumb>) {
    Grammar::HOST.breadcrumbs(path, home)
}

/// The Recycle Bin location (`model::trash::LOCATION`).
const TRASH_ROOT: &str = "trash://";

/// The address bar's anchor label for the Recycle Bin: the `trash://` root
/// collapses into a bin icon, as a home prefix collapses into the home icon
/// (`trashBreadcrumbAnchor`, #2018), instead of a root folder and the raw
/// scheme.
pub const TRASH_ANCHOR: &str = "trash";

fn build_crumbs(base: &str, parts: Vec<&str>) -> Vec<Crumb> {
    let mut current = base.trim_end_matches('/').to_string();
    parts
        .into_iter()
        .map(|seg| {
            current = format!("{current}/{seg}");
            Crumb {
                label: seg.to_string(),
                path: current.clone(),
            }
        })
        .collect()
}

/// The navigation bar's horizontal padding (`.navigation-bar`: 10px each
/// side) and the content width at or below which its back / forward / up /
/// refresh buttons hide (`@container (max-width: 400px)`), design pixels.
pub const NAV_BAR_PADDING: f32 = 10.0;
pub const NAV_CONTROLS_MIN: f32 = 400.0;

/// Whether the navigation buttons show in a bar `bar_width` design pixels
/// wide: its content box must be wider than 400px.
pub fn nav_controls_fit(bar_width: f32) -> bool {
    bar_width - 2.0 * NAV_BAR_PADDING > NAV_CONTROLS_MIN
}

/// Keeps as many tail crumbs as fit, after the first one while the last fits
/// beside it, with `None` for the "…" gap. `widths[i]` is the measured width
/// of crumb `i` including its separator.
pub fn truncate_crumbs(widths: &[f32], available: f32) -> Vec<Option<usize>> {
    const ELLIPSIS: f32 = 28.0;
    let all = (0..widths.len()).map(Some);
    let [first, .., last] = widths else {
        return all.collect();
    };
    if widths.iter().sum::<f32>() <= available {
        return all.collect();
    }
    let keeps_first = first + ELLIPSIS + last <= available;
    let mut used = ELLIPSIS + last + if keeps_first { *first } else { 0.0 };
    let mut from = widths.len() - 1;
    while from > 1 && used + widths[from - 1] <= available {
        from -= 1;
        used += widths[from];
    }
    let head = keeps_first.then_some(Some(0));
    // A gap hides a folder: the first, or some after it.
    let gap = (!keeps_first || from > 1).then_some(None);
    let tail = (from..widths.len()).map(Some);
    head.into_iter().chain(gap).chain(tail).collect()
}

/// Tab label for one path (`extractFolderName`): basename, full path at root.
pub fn tab_title(path: &str) -> String {
    // The Recycle Bin location (`model::trash::LOCATION`).
    if path.trim_end_matches('/') == "trash:" {
        return "Recycle Bin".into();
    }
    let name = basename(path);
    if !name.is_empty() && name != "/" {
        name.to_string()
    } else if path.is_empty() {
        "Explorer".into()
    } else {
        path.to_string()
    }
}

/// VS Code-style disambiguation (`disambiguateTabTitles`): colliding
/// basenames gain the shortest parent tail that tells them apart,
/// "name · parent/seg". Identical paths share the bare name. `drive_name`
/// names the root of a drive that has a name of its own.
pub fn disambiguate_titles(
    paths: &[String],
    drive_name: &dyn Fn(&str) -> Option<String>,
) -> Vec<String> {
    let title = |p: &str| drive_name(p).unwrap_or_else(|| tab_title(p));
    let mut groups: HashMap<String, BTreeSet<&str>> = HashMap::new();
    for p in paths {
        groups.entry(title(p)).or_default().insert(p.as_str());
    }
    let mut labels: HashMap<&str, String> = HashMap::new();
    for (base, distinct) in &groups {
        if distinct.len() == 1 {
            continue;
        }
        let segs: Vec<Vec<&str>> = distinct.iter().map(|p| Grammar::HOST.parts(p)).collect();
        let max_len = segs.iter().map(Vec::len).max().unwrap_or(0);
        let mut k = 2;
        while k < max_len {
            let tails: BTreeSet<String> = segs
                .iter()
                .map(|s| s[s.len().saturating_sub(k)..].join("/"))
                .collect();
            if tails.len() == distinct.len() {
                break;
            }
            k += 1;
        }
        for (path, s) in distinct.iter().zip(&segs) {
            let parents = &s[s.len().saturating_sub(k)..s.len().saturating_sub(1)];
            let within = match drive_name(path) {
                // Two drives may well have one name.
                Some(_) => tab_title(path),
                None => parents.join("/"),
            };
            let label = if within.is_empty() || within == *base {
                base.clone()
            } else {
                format!("{base} · {within}")
            };
            labels.insert(path, label);
        }
    }
    paths
        .iter()
        .map(|p| labels.get(p.as_str()).cloned().unwrap_or_else(|| title(p)))
        .collect()
}

/// OS window title: "{folder} - Tauri Explorer", "~" at home; `drive_name`
/// is the name of the drive whose root `path` is.
pub fn window_title(path: &str, home: Option<&str>, drive_name: Option<String>) -> String {
    if path.is_empty() {
        return APP_WINDOW_TITLE.into();
    }
    let folder = if home.is_some_and(|h| h.trim_end_matches('/') == path.trim_end_matches('/')) {
        "~".to_string()
    } else {
        drive_name.unwrap_or_else(|| tab_title(path))
    };
    format!("{folder} - {APP_WINDOW_TITLE}")
}

/// Splits typed address-bar text into the directory to list and the name
/// prefix to complete (`splitAutocompleteInput`).
pub fn split_autocomplete_input(input: &str, home: Option<&str>) -> (String, String) {
    Grammar::HOST.split_autocomplete_input(input, home)
}

impl Grammar {
    /// `split_autocomplete_input` for this grammar: a Windows path splits
    /// at either separator.
    pub fn split_autocomplete_input(self, input: &str, home: Option<&str>) -> (String, String) {
        let expanded = expand_tilde(input, home);
        if expanded.is_empty() || expanded == "/" {
            return ("/".into(), String::new());
        }
        match expanded.rfind(|c| self.is_sep(c)) {
            Some(i) if i == expanded.len() - 1 => (expanded, String::new()),
            Some(i) => (expanded[..=i].to_string(), expanded[i + 1..].to_string()),
            None => ("/".into(), expanded),
        }
    }
}

pub const MAX_SUGGESTIONS: usize = 12;

/// Directory names starting with `prefix` (case-insensitive), sorted, capped.
pub fn filter_suggestions<'a>(
    dir_names: impl IntoIterator<Item = &'a str>,
    prefix: &str,
) -> Vec<&'a str> {
    let lower = prefix.to_lowercase();
    let mut out: Vec<&str> = dir_names
        .into_iter()
        .filter(|n| n.to_lowercase().starts_with(&lower))
        .collect();
    out.sort_by(|a, b| explorer_core::collation::cmp_wire_names(a, b));
    out.truncate(MAX_SUGGESTIONS);
    out
}

/// One spelling per folder, for comparison only (`nativeDirectoryKey`,
/// `domain/path.ts`): a POSIX path keeps its backslashes (legal name
/// characters) and loses only trailing `/`; anything else takes
/// `directoryKey`'s rules — `/` separators, no trailing `/`, and Windows
/// paths (`C:`, UNC) case-folded except a WSL share's Linux suffix.
pub fn directory_key(path: &str) -> String {
    fn strip_trailing(path: String) -> String {
        if path.len() > 1 && path.ends_with('/') {
            path.trim_end_matches('/').to_string()
        } else {
            path
        }
    }
    if path.starts_with('/') && !path.starts_with("//") {
        return strip_trailing(path.to_string());
    }
    let norm = strip_trailing(path.replace('\\', "/"));
    for host in ["//wsl$", "//wsl.localhost"] {
        let named = norm
            .get(..host.len())
            .is_some_and(|p| p.eq_ignore_ascii_case(host));
        let at_boundary = matches!(norm.as_bytes().get(host.len()), None | Some(b'/'));
        if named && at_boundary {
            return format!("{host}{}", &norm[host.len()..]);
        }
    }
    let bytes = norm.as_bytes();
    let drive = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    if drive || norm.starts_with("//") {
        norm.to_lowercase()
    } else {
        norm
    }
}

#[cfg(test)]
mod nav_bar_tests {
    use super::*;

    #[test]
    fn nav_buttons_hide_once_the_bar_content_is_400px_or_less() {
        assert!(nav_controls_fit(421.0));
        assert!(!nav_controls_fit(420.0), "a 400px content box hides them");
        assert!(!nav_controls_fit(300.0));
        assert!(
            !nav_controls_fit(f32::NAN),
            "an unmeasured junk width hides"
        );
        assert!(nav_controls_fit(f32::MAX), "unmeasured: shown");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directory_keys_spell_each_folder_once() {
        assert_eq!(directory_key("/home/u/repo/"), "/home/u/repo");
        assert_eq!(directory_key("/home/u/repo"), "/home/u/repo");
        assert_eq!(directory_key("/"), "/");
        assert_ne!(
            directory_key("/home/U"),
            directory_key("/home/u"),
            "POSIX keeps case"
        );
        assert_eq!(
            directory_key("/a\\b"),
            "/a\\b",
            "a POSIX backslash is a name character"
        );
        assert_eq!(directory_key("C:\\Users\\Me\\Repo\\"), "c:/users/me/repo");
        assert_eq!(directory_key("c:/users/me/repo"), "c:/users/me/repo");
        assert_eq!(directory_key("\\\\Server\\Share"), "//server/share");
        assert_eq!(
            directory_key("\\\\WSL.localhost\\Ubuntu\\home\\Me"),
            "//wsl.localhost/Ubuntu/home/Me",
            "the WSL host folds, its Linux suffix keeps case"
        );
        assert_eq!(directory_key("//wsl$/Ubuntu/X/"), "//wsl$/Ubuntu/X");
        assert_eq!(directory_key("//wsl$x/Y"), "//wsl$x/y", "not a WSL host");
        assert_eq!(directory_key(""), "");
        assert_eq!(
            directory_key("//\u{212A}sl$/X"),
            "//\u{212A}sl$/x".to_lowercase(),
            "a non-ASCII look-alike is not the WSL host"
        );
    }

    #[test]
    fn parents_and_basenames() {
        assert_eq!(parent("/a/b"), Some("/a".into()));
        assert_eq!(parent("/a"), Some("/".into()));
        assert_eq!(parent("/"), None);
        assert_eq!(basename("/a/b/"), "b");
        assert_eq!(basename("/"), "/");
    }

    #[test]
    fn the_recycle_bin_is_an_anchor_with_no_crumbs() {
        let (anchor, crumbs) = breadcrumbs("trash://", Some("/home/u"));
        assert_eq!(
            (anchor.label.as_str(), anchor.path.as_str()),
            (TRASH_ANCHOR, "trash://")
        );
        assert!(crumbs.is_empty(), "no `trash:` crumb after the bin icon");
        let (_, crumbs) = breadcrumbs("/srv/trash:/x", None);
        assert_eq!(
            crumbs[0].label, "srv",
            "a folder named trash: is just a folder"
        );
    }

    #[test]
    fn breadcrumbs_collapse_home() {
        let (anchor, crumbs) = breadcrumbs("/home/u/Documents/x", Some("/home/u"));
        assert_eq!(
            anchor,
            Crumb {
                label: "~".into(),
                path: "/home/u".into()
            }
        );
        assert_eq!(
            crumbs.iter().map(|c| c.path.as_str()).collect::<Vec<_>>(),
            ["/home/u/Documents", "/home/u/Documents/x"]
        );
        let (anchor, crumbs) = breadcrumbs("/home/user2/x", Some("/home/u"));
        assert_eq!(anchor.label, "/");
        assert_eq!(crumbs[0].path, "/home");
        let (_, crumbs) = breadcrumbs("/", Some("/home/u"));
        assert!(crumbs.is_empty());
    }

    /// A backslash is an ordinary character in a POSIX name: `a\b` is one
    /// crumb, and its crumb opens that folder (#1597, `toNativeSeparators`
    /// gates `\\` to Windows).
    #[cfg(not(windows))]
    #[test]
    fn a_backslash_in_a_posix_name_is_not_a_separator() {
        let (_, crumbs) = breadcrumbs("/srv/a\\b/c", None);
        assert_eq!(
            crumbs.iter().map(|c| c.path.as_str()).collect::<Vec<_>>(),
            ["/srv", "/srv/a\\b", "/srv/a\\b/c"]
        );
        assert_eq!(basename("/srv/a\\b"), "a\\b");
        assert_eq!(tab_title("/srv/a\\b"), "a\\b");
    }

    const W: Grammar = Grammar::WINDOWS;

    fn crumb_pairs(crumbs: &[Crumb]) -> Vec<(&str, &str)> {
        crumbs
            .iter()
            .map(|c| (c.label.as_str(), c.path.as_str()))
            .collect()
    }

    /// A:070, C:51d4a6e47 (`normalizePathInput`): a bare drive letter is
    /// its drive's root, never `/e:`; typed Windows paths keep their root.
    #[test]
    fn a_typed_drive_letter_or_share_keeps_its_windows_root() {
        assert_eq!(W.normalize_input("e:", None), "E:\\");
        assert_eq!(W.normalize_input(" E: ", None), "E:\\");
        assert_eq!(
            W.normalize_input("c:/Users/me/../you/", None),
            "C:\\Users\\you"
        );
        assert_eq!(W.normalize_input("C:\\..", None), "C:\\");
        assert_eq!(
            W.normalize_input("\\\\srv\\share\\a\\..", None),
            "\\\\srv\\share"
        );
        assert_eq!(
            W.normalize_input("//srv/share/a", None),
            "\\\\srv\\share\\a"
        );
        assert_eq!(
            W.normalize_input("~/Docs", Some("C:\\Users\\me")),
            "C:\\Users\\me\\Docs"
        );
        assert_eq!(
            W.normalize_input("/a/../b", None),
            "/b",
            "a rooted POSIX spelling"
        );
        assert_eq!(
            Grammar::POSIX.normalize_input("e:", None),
            "/e:",
            "a POSIX name"
        );
    }

    /// C:834237fa4, `getParentPath`/`parentDir`: a drive's or a share's
    /// root has no parent, a top-level folder's parent is its root.
    #[test]
    fn windows_parents_stop_at_the_drive_or_share_root() {
        assert_eq!(W.parent("C:\\Users\\me"), Some("C:\\Users".into()));
        assert_eq!(W.parent("C:\\Users\\"), Some("C:\\".into()));
        assert_eq!(W.parent("C:/Users"), Some("C:\\".into()));
        assert_eq!(W.parent("C:\\"), None);
        assert_eq!(W.parent("C:"), None);
        assert_eq!(W.parent("\\\\srv\\share\\d"), Some("\\\\srv\\share".into()));
        assert_eq!(W.parent("\\\\srv\\share"), None);
        assert_eq!(W.parent("//srv/share/"), None);
        assert_eq!(W.parent("/a/b"), Some("/a".into()));
        assert_eq!(W.parent("trash:/x"), Some("trash:".into()));
    }

    /// C:8e8b3d6e7, C:834237fa4, C:84ae52ca6 (`parseBreadcrumbs`, the
    /// navigation bar's anchor): the drive or share is the first crumb, the
    /// root anchor opens it, and the home collapse folds case and separators.
    #[test]
    fn windows_breadcrumbs_start_at_the_drive_or_share() {
        let (anchor, crumbs) = W.breadcrumbs("C:\\Users\\me\\x", None);
        assert_eq!((anchor.label.as_str(), anchor.path.as_str()), ("/", "C:\\"));
        assert_eq!(
            crumb_pairs(&crumbs),
            [
                ("C:", "C:\\"),
                ("Users", "C:\\Users"),
                ("me", "C:\\Users\\me"),
                ("x", "C:\\Users\\me\\x")
            ]
        );
        let (anchor, crumbs) = W.breadcrumbs("\\\\srv\\share\\a", None);
        assert_eq!(anchor.path, "\\\\srv\\share");
        assert_eq!(
            crumb_pairs(&crumbs),
            [
                ("\\\\srv\\share", "\\\\srv\\share"),
                ("a", "\\\\srv\\share\\a")
            ]
        );
        let home = Some("C:\\Users\\me");
        let (anchor, crumbs) = W.breadcrumbs("c:/users/ME/Docs", home);
        assert_eq!(
            (anchor.label.as_str(), anchor.path.as_str()),
            ("~", "C:\\Users\\me")
        );
        assert_eq!(crumb_pairs(&crumbs), [("Docs", "c:\\users\\ME\\Docs")]);
        let (anchor, crumbs) = W.breadcrumbs("C:\\Users\\me", home);
        assert_eq!(anchor.label, "~");
        assert!(crumbs.is_empty());
        let (anchor, _) = W.breadcrumbs("C:\\Users\\meter", home);
        assert_eq!(anchor.label, "/", "a sibling sharing the prefix");
    }

    /// `joinPath`: a Windows folder keeps its separator style.
    #[test]
    fn windows_joins_keep_the_folder_s_separators() {
        assert_eq!(W.join("C:\\Users", "f"), "C:\\Users\\f");
        assert_eq!(W.join("C:\\", "f"), "C:\\f");
        assert_eq!(W.join("C:/Users", "f"), "C:/Users/f");
        assert_eq!(Grammar::POSIX.join("/a\\", "f"), "/a\\/f");
    }

    /// `directoryKey`: a Windows folder lies within another whatever the
    /// case or separators; whole segments only.
    #[test]
    fn windows_containment_folds_case_and_separators() {
        assert!(W.is_within("C:\\Users\\Me\\x", "c:/users/me"));
        assert!(W.is_within("C:\\Users\\Me", "c:\\users\\me\\"));
        assert!(!W.is_within("C:\\Users\\Mex", "C:\\Users\\Me"));
        assert!(!Grammar::POSIX.is_within("/A/b", "/a"));
    }

    #[test]
    fn the_recycle_bin_tab_is_named_not_shown_as_its_scheme() {
        assert_eq!(tab_title("trash://"), "Recycle Bin");
        assert_eq!(tab_title("/srv/trash:"), "trash:");
    }

    #[test]
    fn is_within_matches_whole_segments() {
        assert!(is_within("/a/b", "/a/b"));
        assert!(is_within("/a/b/c", "/a/b/"));
        assert!(!is_within("/a/bc", "/a/b"));
        assert!(!is_within("/a", "/a/b"));
    }

    #[test]
    fn truncation_keeps_first_and_tail() {
        assert_eq!(
            truncate_crumbs(&[50.0, 50.0, 50.0], 500.0),
            vec![Some(0), Some(1), Some(2)]
        );
        assert_eq!(
            truncate_crumbs(&[50.0; 6], 200.0),
            vec![Some(0), None, Some(4), Some(5)]
        );
        // The folder you are in outlasts the first one.
        for widths in [vec![50.0, 50.0, 900.0], vec![50.0, 150.0, 130.0]] {
            assert_eq!(truncate_crumbs(&widths, 200.0), vec![None, Some(2)]);
        }
        assert_eq!(truncate_crumbs(&[80.0, 90.0], 150.0), vec![None, Some(1)]);
        assert_eq!(truncate_crumbs(&[900.0], 150.0), vec![Some(0)]);
    }

    #[test]
    fn tab_titles_disambiguate_collisions_only() {
        let paths = vec![
            "/a/x/src".to_string(),
            "/b/y/src".into(),
            "/c/docs".into(),
            "/a/x/src".into(),
        ];
        assert_eq!(
            disambiguate_titles(&paths, &|_| None),
            ["src · x", "src · y", "docs", "src · x"]
        );
        let deep = vec!["/p/same/src".to_string(), "/q/same/src".into()];
        let unnamed = |paths: &[String]| disambiguate_titles(paths, &|_| None);
        assert_eq!(unnamed(&deep), ["src · p/same", "src · q/same"]);
        assert_eq!(unnamed(&["/".to_string()]), ["/"]);
    }

    /// #2595: a drive's root has the drive's name, told from a folder or
    /// another drive of that name by where it is.
    #[test]
    fn a_drive_root_is_titled_by_the_drives_name() {
        let drive_name = |p: &str| matches!(p, "/m/e" | "/m/f").then(|| "TOURO".to_string());
        let titles = |paths: &[&str]| {
            let paths: Vec<String> = paths.iter().map(|p| p.to_string()).collect();
            disambiguate_titles(&paths, &drive_name)
        };
        assert_eq!(titles(&["/m/e", "/m/e/x"]), ["TOURO", "x"]);
        assert_eq!(titles(&["/m/e", "/m/f"]), ["TOURO · e", "TOURO · f"]);
        assert_eq!(titles(&["/m/e", "/x/TOURO"]), ["TOURO · e", "TOURO · x"]);
    }

    #[test]
    fn window_titles() {
        assert_eq!(
            window_title("/home/u", Some("/home/u"), None),
            "~ - Tauri Explorer"
        );
        assert_eq!(
            window_title("/home/u/x", Some("/home/u"), None),
            "x - Tauri Explorer"
        );
        assert_eq!(window_title("", None, None), "Tauri Explorer");
        assert_eq!(
            window_title("/m/e", None, Some("TOURO".into())),
            "TOURO - Tauri Explorer"
        );
    }

    #[test]
    fn address_input() {
        assert_eq!(normalize_input("~/a/../b/", Some("/home/u")), "/home/u/b");
        assert_eq!(normalize_input("/../..", None), "/");
        assert_eq!(
            split_autocomplete_input("~/Doc", Some("/home/u")),
            ("/home/u/".into(), "Doc".into())
        );
        assert_eq!(
            split_autocomplete_input("/usr/", None),
            ("/usr/".into(), String::new())
        );
        assert_eq!(
            Grammar::WINDOWS.split_autocomplete_input(r"C:\Users\Do", None),
            (r"C:\Users\".into(), "Do".into())
        );
        assert_eq!(
            filter_suggestions(["b", "Apple", "apricot", "c"], "ap"),
            ["Apple", "apricot"]
        );
        // The listing's collation (#2073), not code points.
        assert_eq!(filter_suggestions(["uz", "Über"], ""), ["Über", "uz"]);
    }
}
