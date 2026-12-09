//! Path presentation: breadcrumbs, tab and window titles, address-bar input.
//! Ports of `breadcrumb` logic in `NavigationBar.svelte`, `tab-title.ts` and
//! `autocomplete.ts`. Paths are wire paths with `/` separators (Unix and the
//! forward-slash form the WebView shell also normalises to).

use std::collections::{BTreeSet, HashMap};

pub const APP_WINDOW_TITLE: &str = "Tauri Explorer";

/// Path separators: `\` is one only on Windows; elsewhere it is a legal
/// name character (#1597, `toNativeSeparators`).
const SEPARATORS: &[char] = if cfg!(windows) { &['/', '\\'] } else { &['/'] };

fn segments(path: &str) -> Vec<&str> {
    path.split(SEPARATORS).filter(|s| !s.is_empty()).collect()
}

/// Last path segment; `/` for the root.
pub fn basename(path: &str) -> &str {
    segments(path)
        .last()
        .copied()
        .unwrap_or(if path.is_empty() { "" } else { "/" })
}

/// Parent directory, `None` at the root.
pub fn parent(path: &str) -> Option<String> {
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

/// Whether `path` is `dir` or lies inside it (whole segments only).
pub fn is_within(path: &str, dir: &str) -> bool {
    let dir = dir.trim_end_matches('/');
    path == dir
        || path
            .strip_prefix(dir)
            .is_some_and(|rest| rest.starts_with('/'))
}

pub fn join(dir: &str, name: &str) -> String {
    if dir.ends_with('/') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    }
}

/// `~` / `~/x` → home-relative absolute path.
pub fn expand_tilde(input: &str, home: Option<&str>) -> String {
    match (input, home) {
        ("~", Some(h)) => h.to_string(),
        (s, Some(h)) if s.starts_with("~/") => join(h, &s[2..]),
        (s, _) => s.to_string(),
    }
}

/// Normalises typed address-bar text: tilde, trailing slashes, `.`/`..`.
pub fn normalize_input(input: &str, home: Option<&str>) -> String {
    let expanded = expand_tilde(input.trim(), home);
    let mut parts: Vec<&str> = Vec::new();
    for seg in expanded.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    format!("/{}", parts.join("/"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Crumb {
    pub label: String,
    /// Directory this crumb navigates to.
    pub path: String,
}

/// Leading anchor plus one crumb per segment. Under `home` the home prefix
/// collapses into the anchor (labelled "~"); otherwise the anchor is "/".
pub fn breadcrumbs(path: &str, home: Option<&str>) -> (Crumb, Vec<Crumb>) {
    let home = home.filter(|h| !h.is_empty() && *h != "/");
    let (anchor, rest) = match home {
        Some(h) if path == h || path.starts_with(&format!("{}/", h.trim_end_matches('/'))) => (
            Crumb {
                label: "~".into(),
                path: h.to_string(),
            },
            &path[h.trim_end_matches('/').len()..],
        ),
        _ => (
            Crumb {
                label: "/".into(),
                path: "/".into(),
            },
            path,
        ),
    };
    let mut current = anchor.path.trim_end_matches('/').to_string();
    let crumbs = segments(rest)
        .into_iter()
        .map(|seg| {
            current = format!("{current}/{seg}");
            Crumb {
                label: seg.to_string(),
                path: current.clone(),
            }
        })
        .collect();
    (anchor, crumbs)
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

/// Keeps the first crumb plus as many tail crumbs as fit, inserting `None`
/// for the "…" gap (`breadcrumb-truncation.ts`). `widths[i]` is the measured
/// width of crumb `i` including its separator.
pub fn truncate_crumbs(widths: &[f32], available: f32) -> Vec<Option<usize>> {
    let total: f32 = widths.iter().sum();
    if widths.len() <= 2 || total <= available {
        return (0..widths.len()).map(Some).collect();
    }
    const ELLIPSIS: f32 = 28.0;
    let mut used = widths[0] + ELLIPSIS;
    let mut tail = Vec::new();
    for i in (1..widths.len()).rev() {
        if used + widths[i] > available && !tail.is_empty() {
            break;
        }
        used += widths[i];
        tail.push(i);
    }
    tail.reverse();
    let mut out = vec![Some(0)];
    if tail.first() != Some(&1) {
        out.push(None);
    }
    out.extend(tail.into_iter().map(Some));
    out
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
/// "name · parent/seg". Identical paths share the bare name.
pub fn disambiguate_titles(paths: &[String]) -> Vec<String> {
    let mut groups: HashMap<String, BTreeSet<&str>> = HashMap::new();
    for p in paths {
        groups.entry(tab_title(p)).or_default().insert(p.as_str());
    }
    let mut labels: HashMap<&str, String> = HashMap::new();
    for (base, distinct) in &groups {
        if distinct.len() == 1 {
            continue;
        }
        let segs: Vec<Vec<&str>> = distinct.iter().map(|p| segments(p)).collect();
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
            let label = if parents.is_empty() {
                base.clone()
            } else {
                format!("{base} · {}", parents.join("/"))
            };
            labels.insert(path, label);
        }
    }
    paths
        .iter()
        .map(|p| {
            labels
                .get(p.as_str())
                .cloned()
                .unwrap_or_else(|| tab_title(p))
        })
        .collect()
}

/// OS window title: "{folder} - Tauri Explorer", "~" at home.
pub fn window_title(path: &str, home: Option<&str>) -> String {
    if path.is_empty() {
        return APP_WINDOW_TITLE.into();
    }
    let folder = if home.is_some_and(|h| h.trim_end_matches('/') == path.trim_end_matches('/')) {
        "~".to_string()
    } else {
        tab_title(path)
    };
    format!("{folder} - {APP_WINDOW_TITLE}")
}

/// Splits typed address-bar text into the directory to list and the name
/// prefix to complete (`splitAutocompleteInput`).
pub fn split_autocomplete_input(input: &str, home: Option<&str>) -> (String, String) {
    let expanded = expand_tilde(input, home);
    if expanded.is_empty() || expanded == "/" {
        return ("/".into(), String::new());
    }
    match expanded.rfind('/') {
        Some(i) if i == expanded.len() - 1 => (expanded, String::new()),
        Some(i) => (expanded[..=i].to_string(), expanded[i + 1..].to_string()),
        None => ("/".into(), expanded),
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
        // The last crumb is always kept even when it alone overflows.
        assert_eq!(
            truncate_crumbs(&[50.0, 50.0, 900.0], 200.0),
            vec![Some(0), None, Some(2)]
        );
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
            disambiguate_titles(&paths),
            ["src · x", "src · y", "docs", "src · x"]
        );
        let deep = vec!["/p/same/src".to_string(), "/q/same/src".into()];
        assert_eq!(disambiguate_titles(&deep), ["src · p/same", "src · q/same"]);
        assert_eq!(disambiguate_titles(&["/".to_string()]), ["/"]);
    }

    #[test]
    fn window_titles() {
        assert_eq!(
            window_title("/home/u", Some("/home/u")),
            "~ - Tauri Explorer"
        );
        assert_eq!(
            window_title("/home/u/x", Some("/home/u")),
            "x - Tauri Explorer"
        );
        assert_eq!(window_title("", None), "Tauri Explorer");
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
            filter_suggestions(["b", "Apple", "apricot", "c"], "ap"),
            ["Apple", "apricot"]
        );
        // The listing's collation (#2073), not code points.
        assert_eq!(filter_suggestions(["uz", "Über"], ""), ["Über", "uz"]);
    }
}
