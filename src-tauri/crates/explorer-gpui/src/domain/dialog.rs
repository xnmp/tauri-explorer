//! What the confirmation dialogs say, as data (`DeleteDialog.svelte`,
//! `ConflictDialog.svelte`): pure, so the wording and the choices are
//! tested without a window. `ui::modal` draws it.

use explorer_platform::files::copy_session::Replaced;

use crate::domain::paths;

/// A run of text; `strong` is the WebView's `<strong>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub strong: bool,
}

impl Span {
    pub fn plain(text: impl Into<String>) -> Span {
        Span {
            text: text.into(),
            strong: false,
        }
    }

    pub fn strong(text: impl Into<String>) -> Span {
        Span {
            text: text.into(),
            strong: true,
        }
    }
}

/// The spans' text run together.
pub fn plain(spans: &[Span]) -> String {
    spans.iter().map(|s| s.text.as_str()).collect()
}

/// The delete confirmation's content (`DeleteDialog.svelte`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeleteDialog {
    pub title: String,
    /// `.message`: the names and "permanently deleted" are strong.
    pub message: Vec<Span>,
    /// `.info` notes under the message.
    pub notes: Vec<String>,
    /// `.entry-list`: the first five names of a multiple delete.
    pub entries: Vec<String>,
    /// "and N more..." under the list.
    pub more: usize,
    /// The danger button: "Delete", or "Delete (N)" for several.
    pub confirm: String,
}

/// How many names the entry list shows before "and N more...".
pub const LISTED: usize = 5;

/// What the delete dialog says for `entries` (wire path or name, is a
/// folder). `windows`: the platform is Windows, where WSL and network
/// (UNC) items cannot go to the Recycle Bin and are deleted permanently
/// (`isWindows && isUncPath`), which the dialog says.
pub fn delete_dialog(entries: &[(String, bool)], permanent: bool, windows: bool) -> DeleteDialog {
    let n = entries.len();
    let name = |path: &str| crate::domain::wire::display(paths::basename(path));
    let forced = windows && !permanent && entries.iter().any(|(p, _)| is_unc(p));
    let mixed = forced && entries.iter().any(|(p, _)| !is_unc(p));
    let permanent = permanent || (forced && !mixed);
    let location_note = (forced && !mixed)
        .then(|| "Items on WSL or network locations can't be sent to the Recycle Bin.".to_string());
    let kind = if permanent {
        "Permanently delete"
    } else {
        "Delete"
    };
    let gone = || {
        vec![
            Span::strong("permanently deleted"),
            Span::plain(". This cannot be undone."),
        ]
    };
    if n == 1 {
        let (path, is_dir) = &entries[0];
        let what = if *is_dir { "folder" } else { "file" };
        let mut message = vec![Span::strong(name(path))];
        if permanent {
            message.push(Span::plain(" will be "));
            message.extend(gone());
        } else {
            message.push(Span::plain(" will be moved to the Recycle Bin."));
        }
        let notes = is_dir
            .then(|| {
                format!(
                    "All files and folders inside will also be {}.",
                    if permanent { "deleted" } else { "moved" }
                )
            })
            .into_iter()
            .chain(location_note)
            .collect();
        return DeleteDialog {
            title: format!("{kind} {what}?"),
            message,
            notes,
            entries: Vec::new(),
            more: 0,
            confirm: "Delete".into(),
        };
    }
    let message = if mixed {
        vec![
            Span::plain(
                "Local items will be moved to the Recycle Bin. Items on WSL or network locations will be ",
            ),
            Span::strong("permanently deleted"),
            Span::plain(" and cannot be restored."),
        ]
    } else if permanent {
        let mut m = vec![Span::plain(format!("These {n} items will be "))];
        m.extend(gone());
        m
    } else {
        vec![Span::plain(format!(
            "These {n} items will be moved to the Recycle Bin."
        ))]
    };
    let notes = entries
        .iter()
        .any(|(_, d)| *d)
        .then(|| "Folders and all their contents are included.".to_string())
        .into_iter()
        .chain(location_note)
        .collect();
    DeleteDialog {
        title: format!("{kind} {n} items?"),
        message,
        notes,
        entries: entries.iter().take(LISTED).map(|(p, _)| name(p)).collect(),
        more: n.saturating_sub(LISTED),
        confirm: format!("Delete ({n})"),
    }
}

/// `isUncPath` (`domain/path.ts`): `\\server\share…` or
/// `\\?\UNC\server\share…`, with either slash; `\\.\` device paths are not.
pub fn is_unc(path: &str) -> bool {
    let n = path.replace('\\', "/");
    let server_share = |rest: &str| {
        let mut parts = rest.splitn(3, '/');
        matches!(
            (parts.next(), parts.next()),
            (Some(server), Some(share)) if !server.is_empty() && !share.is_empty()
        )
    };
    if let Some(rest) = n.strip_prefix("//?/") {
        return rest.strip_prefix("UNC/").is_some_and(server_share);
    }
    if n.starts_with("//./") {
        return false;
    }
    n.strip_prefix("//").is_some_and(server_share)
}

/// A paste-conflict choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictButton {
    Merge,
    Replace,
    KeepBoth,
    Skip,
    Cancel,
}

impl ConflictButton {
    pub fn label(self) -> &'static str {
        match self {
            ConflictButton::Merge => "Merge",
            ConflictButton::Replace => "Replace",
            ConflictButton::KeepBoth => "Keep Both",
            ConflictButton::Skip => "Skip",
            ConflictButton::Cancel => "Cancel",
        }
    }
}

/// What the conflict prompt says and offers (#2485). `true`: a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictText {
    pub title: &'static str,
    pub message: Vec<Span>,
    /// What Replace, and for two folders Merge, will do.
    pub note: String,
    /// The first is the one to suggest, Cancel is last.
    pub buttons: Vec<ConflictButton>,
    /// The checkbox that answers for every conflict of this sort left.
    pub all: &'static str,
}

pub fn conflict_text(
    name: &str,
    folder: &str,
    incoming: bool,
    existing: bool,
    replaced: Replaced,
) -> ConflictText {
    use ConflictButton::*;
    let old = if existing {
        "the whole existing folder"
    } else {
        "the existing file"
    };
    let replace = match replaced {
        Replaced::Trash => format!("Replace moves {old} to the Recycle Bin."),
        Replaced::Permanent => {
            format!("This location has no Recycle Bin, so Replace permanently deletes {old}.")
        }
        Replaced::Recovery => format!("Replace moves {old} to File Recovery."),
    };
    let merges = incoming && existing;
    let mut buttons = vec![Replace, KeepBoth, Skip, Cancel];
    if merges {
        buttons.insert(0, Merge);
    }
    ConflictText {
        title: if existing {
            "Folder already exists"
        } else {
            "File already exists"
        },
        message: vec![
            Span::strong(name),
            Span::plain(" already exists in "),
            Span::strong(folder),
            Span::plain("."),
        ],
        note: if merges {
            format!("Merge adds to the existing folder and asks about files in both. {replace}")
        } else {
            replace
        },
        buttons,
        all: match (incoming, existing) {
            (false, false) => "Do this for all files that already exist",
            (true, true) => "Do this for all folders that already exist",
            (false, true) => "Do this for all files that match a folder",
            (true, false) => "Do this for all folders that match a file",
        },
    }
}

/// A dialog length written `calc(<vh>vh + <plus>px)` in the WebView, in
/// window px for a window `window` px tall at `zoom` (1.4 at 140%).
///
/// WebKitGTK resolves a viewport unit under the root's CSS `zoom` from the
/// window's own size, then zooms it like any other length: `10vh` in a
/// 1000px window at 140% sits 140px down, not 100 (the WebView's Search in
/// Files card measured y140, its theme picker's `15vh` y210). Sheets that
/// mean the window's share divide by the zoom (`calc(85vh /
/// var(--settings-zoom))`): pass `divide` for those. `plus` is in CSS px.
/// A broken input (NaN, infinite, zoom <= 0) gives the window's height.
pub fn webkit_vh(window: f32, vh: f32, plus: f32, zoom: f32, divide: bool) -> f32 {
    let zoom = if zoom.is_finite() && zoom > 0. {
        zoom
    } else {
        1.
    };
    let css = window * vh / 100. + plus;
    let out = if divide { css } else { css * zoom };
    if out.is_finite() {
        out.max(0.)
    } else {
        window.max(0.)
    }
}

/// CSS `line-height: normal` for the UI face (Inter: ascender + descender
/// over the em, 1.2109), in CSS px per px of type size.
pub const NORMAL_LINE: f32 = 1.2109375;

/// Inter's ascender over the em (1984/2048); its descender is the rest of
/// [`NORMAL_LINE`].
const ASCENT: f32 = 0.96875;

/// A `normal` line of `size` CSS px under `zoom` (1.4 at 140%), in design
/// px. WebKit lays a `normal` line out at the font's ascent plus descent,
/// each rounded to whole device pixels (`FontMetrics`), so 12px type takes
/// a 15px line at 100% and 20px, not 20.3, at 140% (16.8px type), and 11px
/// takes 14 (11 + 3), not 13.3. The parity run's shortcut rows (`PX2-N15`)
/// step 66.7px at 140%, which only the whole line gives. A broken zoom
/// (NaN, infinite, <= 0) counts as 100%.
pub fn webkit_normal_line(size: f32, zoom: f32) -> f32 {
    let zoom = sane_zoom(zoom);
    let em = size * zoom;
    ((em * ASCENT).round() + (em * (NORMAL_LINE - ASCENT)).round()) / zoom
}

/// A 1px CSS border under `zoom`, in design px: WebKit floors a border's
/// width to whole device pixels, at least one, so at 140% it is one device
/// pixel (1/1.4 design px), not 1.4.
pub fn webkit_hairline(zoom: f32) -> f32 {
    let zoom = sane_zoom(zoom);
    zoom.floor().max(1.) / zoom
}

fn sane_zoom(zoom: f32) -> f32 {
    if zoom.is_finite() && zoom > 0. {
        zoom
    } else {
        1.
    }
}

#[cfg(test)]
mod tests {
    /// `PX2-N15`: whole device-pixel lines and borders, as WebKit lays
    /// them: 12px type is a 15px line at 100% and 20 device px at 140%,
    /// 13px 16 and 22; a 1px border is one device pixel at either zoom.
    #[test]
    fn normal_lines_and_hairlines_take_whole_device_pixels() {
        assert_eq!(webkit_normal_line(12., 1.), 15.);
        assert!((webkit_normal_line(12., 1.4) * 1.4 - 20.).abs() < 1e-4);
        assert_eq!(webkit_normal_line(13., 1.), 16.);
        assert!((webkit_normal_line(13., 1.4) * 1.4 - 22.).abs() < 1e-4);
        assert_eq!(webkit_hairline(1.), 1.);
        assert!((webkit_hairline(1.4) * 1.4 - 1.).abs() < 1e-4);
        assert!((webkit_hairline(2.) - 1.).abs() < 1e-4);
        assert_eq!(webkit_normal_line(12., f32::NAN), 15.);
        // Headless WebKit, `<button>` in the embedded Inter (PIX-3(k)):
        // ascent and descent round apart, so the sum can differ from the
        // rounded total.
        for (size, zoom, line) in [
            (11., 1., 14.),
            (11., 1.25, 16.),
            (11., 1.5, 20.),
            (12., 1.5, 21.),
            (13., 1.5, 24.),
            (14., 1.4, 24.),
            (15., 1., 19.),
            (16., 1., 20.),
        ] {
            let got = webkit_normal_line(size, zoom) * zoom;
            assert!((got - line).abs() < 1e-3, "{size}px at {zoom}: {got}");
        }
        assert_eq!(webkit_hairline(0.), 1.);
        assert_eq!(webkit_hairline(f32::INFINITY), 1.);
    }

    use super::*;

    /// Measured in run `2026-12-11-013409` (1000px window, 140%): Search in
    /// Files' `10vh` offset at y140, the theme picker's `15vh` at y210, the
    /// Plugins card's `calc((100vh - 32px) / zoom)` cap 968px tall
    /// (y16-984), Settings' `calc(85vh / zoom)` 850px.
    #[test]
    fn viewport_units_zoom_with_the_page() {
        assert_eq!(webkit_vh(1000., 10., 0., 1.4, false), 140.);
        assert_eq!(webkit_vh(1000., 15., 0., 1.4, false), 210.);
        assert_eq!(webkit_vh(1000., 100., -32., 1.4, true), 968.);
        assert_eq!(webkit_vh(1000., 85., 0., 1.4, true), 850.);
        assert_eq!(webkit_vh(1000., 10., 0., 1., false), 100.);
        assert_eq!(webkit_vh(1000., 10., 0., f32::NAN, false), 100.);
        assert_eq!(webkit_vh(1000., 10., 0., 0., false), 100.);
        assert_eq!(webkit_vh(10., 100., -32., 1., true), 0.);
        assert_eq!(webkit_vh(1000., f32::INFINITY, 0., 1., false), 1000.);
    }

    fn one(path: &str, dir: bool) -> Vec<(String, bool)> {
        vec![(path.to_string(), dir)]
    }

    #[test]
    fn a_single_delete_names_the_entry_in_strong_text() {
        let d = delete_dialog(&one("/a/x.txt", false), false, false);
        assert_eq!(d.title, "Delete file?");
        assert_eq!(
            d.message,
            [
                Span::strong("x.txt"),
                Span::plain(" will be moved to the Recycle Bin.")
            ]
        );
        assert!(d.notes.is_empty() && d.entries.is_empty());
        assert_eq!(d.confirm, "Delete");

        let d = delete_dialog(&one("/a/d", true), true, false);
        assert_eq!(d.title, "Permanently delete folder?");
        assert_eq!(
            plain(&d.message),
            "d will be permanently deleted. This cannot be undone."
        );
        let strong: Vec<_> = d
            .message
            .iter()
            .filter(|s| s.strong)
            .map(|s| &s.text)
            .collect();
        assert_eq!(strong, ["d", "permanently deleted"]);
        assert_eq!(
            d.notes,
            ["All files and folders inside will also be deleted."]
        );
        let d = delete_dialog(&one("/a/d", true), false, false);
        assert_eq!(
            d.notes,
            ["All files and folders inside will also be moved."]
        );
    }

    #[test]
    fn a_multiple_delete_lists_five_names_and_counts_the_rest() {
        let many: Vec<(String, bool)> = (0..7).map(|i| (format!("/a/f{i}"), i == 0)).collect();
        let d = delete_dialog(&many, false, false);
        assert_eq!(d.title, "Delete 7 items?");
        assert_eq!(
            plain(&d.message),
            "These 7 items will be moved to the Recycle Bin."
        );
        assert_eq!(d.notes, ["Folders and all their contents are included."]);
        assert_eq!(d.entries, ["f0", "f1", "f2", "f3", "f4"]);
        assert_eq!(d.more, 2);
        assert_eq!(d.confirm, "Delete (7)");

        let d = delete_dialog(&many[1..6], true, false);
        assert_eq!(d.title, "Permanently delete 5 items?");
        assert_eq!(
            plain(&d.message),
            "These 5 items will be permanently deleted. This cannot be undone."
        );
        assert!(d.notes.is_empty(), "no folders");
        assert_eq!((d.entries.len(), d.more), (5, 0), "exactly five: no 'more'");
    }

    /// `DeleteDialog.svelte`'s location wording: on Windows a UNC item
    /// cannot go to the Recycle Bin. All UNC: the dialog says it deletes
    /// permanently; mixed: it says which go where. Elsewhere, or for an
    /// explicit permanent delete, the paths do not matter.
    #[test]
    fn network_items_on_windows_say_they_are_deleted_permanently() {
        let unc = one(r"\\server\share\a.txt", false);
        let d = delete_dialog(&unc, false, true);
        assert_eq!(d.title, "Permanently delete file?");
        assert_eq!(
            d.notes,
            ["Items on WSL or network locations can't be sent to the Recycle Bin."]
        );
        assert_eq!(delete_dialog(&unc, false, false).title, "Delete file?");

        let mixed = vec![
            (r"\\wsl$\Ubuntu\x".to_string(), false),
            (r"C:\x".to_string(), false),
        ];
        let d = delete_dialog(&mixed, false, true);
        assert_eq!(d.title, "Delete 2 items?");
        assert!(plain(&d.message).starts_with("Local items will be moved to the Recycle Bin."));
        assert!(d.notes.is_empty());
    }

    #[test]
    fn unc_paths_are_told_from_device_and_local_paths() {
        assert!(is_unc(r"\\server\share"));
        assert!(is_unc("//server/share/dir"));
        assert!(is_unc(r"\\?\UNC\server\share\x"));
        assert!(!is_unc(r"\\?\C:\x"));
        assert!(!is_unc(r"\\.\pipe\x"));
        assert!(!is_unc(r"\\server"));
        assert!(!is_unc(r"\\\share"));
        assert!(!is_unc("/home/me"));
        assert!(!is_unc(""));
    }

    #[test]
    fn the_conflict_prompt_says_what_replace_does_and_offers_merge_for_two_folders() {
        use ConflictButton::*;
        let text =
            |incoming, existing, replaced| conflict_text("a", "to", incoming, existing, replaced);
        let file = text(false, false, Replaced::Trash);
        assert_eq!(file.title, "File already exists");
        assert_eq!(plain(&file.message), "a already exists in to.");
        assert_eq!(
            file.note,
            "Replace moves the existing file to the Recycle Bin."
        );
        assert_eq!(file.buttons, [Replace, KeepBoth, Skip, Cancel]);
        assert_eq!(file.all, "Do this for all files that already exist");

        let folder = text(true, true, Replaced::Trash);
        assert_eq!(folder.title, "Folder already exists");
        assert_eq!(folder.buttons, [Merge, Replace, KeepBoth, Skip, Cancel]);
        assert!(folder.note.contains("Merge adds to the existing folder"));
        assert!(folder.note.contains("the whole existing folder"));
        assert_eq!(folder.all, "Do this for all folders that already exist");

        // A file over a folder and a folder over a file do not share a
        // "for all" answer, so each names its own direction.
        let file_over_folder = text(false, true, Replaced::Permanent);
        assert_eq!(file_over_folder.title, "Folder already exists");
        assert!(!file_over_folder.buttons.contains(&Merge));
        assert_eq!(
            file_over_folder.note,
            "This location has no Recycle Bin, so Replace permanently deletes the whole existing folder."
        );
        assert_eq!(
            file_over_folder.all,
            "Do this for all files that match a folder"
        );

        let folder_over_file = text(true, false, Replaced::Recovery);
        assert_eq!(folder_over_file.title, "File already exists");
        assert!(!folder_over_file.buttons.contains(&Merge));
        assert_eq!(
            folder_over_file.note,
            "Replace moves the existing file to File Recovery."
        );
        assert_eq!(
            folder_over_file.all,
            "Do this for all folders that match a file"
        );
    }
}
