//! Name rules for create, rename and paste. Existence checks are injected so
//! the rules are testable without a filesystem.

/// Default name for a new entry: "New folder", "New folder 2", … (or
/// "New File", "New File 2", …), checked case-insensitively against `taken`
/// (InlineNewFolder.svelte).
pub fn next_new_name(base: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(base) {
        return base.to_string();
    }
    (2u64..)
        .map(|n| format!("{base} {n}"))
        .find(|candidate| !taken(candidate))
        .expect("an unbounded counter always finds a free name")
}

/// `(base, extension_with_dot)`: dotfiles and directories keep their whole name.
pub fn split_extension(name: &str, is_dir: bool) -> (&str, &str) {
    if is_dir {
        return (name, "");
    }
    match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    }
}

/// Paste-without-overwrite name: "a - Copy.txt", "a - Copy (2).txt", …
/// (port of the backend's `generate_copy_name`).
pub fn copy_name(source: &str, is_dir: bool, exists: impl Fn(&str) -> bool) -> String {
    let (base, ext) = split_extension(source, is_dir);
    let first = format!("{base} - Copy{ext}");
    if !exists(&first) {
        return first;
    }
    (2u64..)
        .map(|n| format!("{base} - Copy ({n}){ext}"))
        .find(|candidate| !exists(candidate))
        .expect("an unbounded counter always finds a free name")
}

/// Character range of `name` preselected when rename starts: the stem for
/// files with an extension, the whole name otherwise. Byte offsets.
pub fn rename_selection(name: &str, is_dir: bool) -> std::ops::Range<usize> {
    let (base, ext) = split_extension(name, is_dir);
    if ext.is_empty() {
        0..name.len()
    } else {
        0..base.len()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenameCheck {
    /// Commit this trimmed name.
    Commit(String),
    /// Unchanged: close silently.
    Unchanged,
    /// Stay open and show this message inline.
    Invalid(String),
}

/// Validates the editor draft before touching the filesystem. Messages are the
/// WebView shell's strings (`use-inline-rename.svelte.ts`, `error.rs`).
pub fn check_rename(original: &str, draft: &str) -> RenameCheck {
    let name = draft.trim();
    if name.is_empty() {
        return RenameCheck::Invalid("Name cannot be empty".into());
    }
    if name == original {
        return RenameCheck::Unchanged;
    }
    check_new_name(name).map_or(RenameCheck::Commit(name.to_string()), RenameCheck::Invalid)
}

/// Shared validation for new and renamed entries; `None` when valid.
pub fn check_new_name(name: &str) -> Option<String> {
    if name.contains('/') || name.contains('\\') {
        return Some(format!("Name cannot contain path separators: {name}"));
    }
    if name == "." || name == ".." {
        return Some(format!("Invalid name: {name}"));
    }
    if name.contains('\0') {
        return Some(format!("Invalid name: {name}"));
    }
    None
}

/// A derived image's free name beside its source (`findAvailableFilename`):
/// `photo_edit.png`, then `photo_edit_2.png` … `_20`, then a timestamped
/// name. A name without an extension (or a dotfile) gets `.png`.
pub fn available_output_name(
    name: &str,
    suffix: &str,
    exists: impl Fn(&str) -> bool,
    now_ms: u64,
) -> String {
    let (base, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ".png"),
    };
    std::iter::once(format!("{base}{suffix}{ext}"))
        .chain((2..=20).map(|n| format!("{base}{suffix}_{n}{ext}")))
        .find(|candidate| !exists(candidate))
        .unwrap_or_else(|| format!("{base}{suffix}_{now_ms}{ext}"))
}

/// The rename box's chrome across: `padding: 2px 6px` and a 1px border
/// each side (`EntryName.svelte` `.rename-input`).
pub const RENAME_BOX_CHROME: f32 = 14.0;
/// How far the Details/List box sits left of the name, so its text starts
/// where the name's did (`margin-left: -7px`: border and padding).
pub const RENAME_BOX_LEAD: f32 = 7.0;

/// The Details/List box's line: a 13px `<input>`'s `line-height: normal`
/// in Inter (about 1.21, as the settings search field). With its padding
/// and border the box is 21.75px tall, 3px past its line each way
/// (`margin: -3px 0`).
pub const RENAME_LINE: f32 = 15.75;
/// The Details/List box's height: its line, `padding: 2px` and a 1px
/// border above and below.
pub const RENAME_BOX_HEIGHT: f32 = RENAME_LINE + 2.0 * 2.0 + 2.0 * 1.0;

/// The Tiles box's line: `.tile-rename`'s `line-height: 1.4` at 13px.
pub const RENAME_TILE_LINE: f32 = 13.0 * 1.4;
/// `.rename-input`'s padding down (`padding: 2px 6px`) and border
/// (`EntryName.svelte:297-300`).
pub const RENAME_PAD_Y: f32 = 2.0;
pub const RENAME_EDGE: f32 = 1.0;
/// `.rename-input { border-radius: var(--radius-sm) }` (`EntryName.svelte:301`),
/// `--radius-sm: 8px` (`+page.svelte:399`); it was drawn at 4px (PX-T1).
pub const RENAME_RADIUS: f32 = 8.0;

/// The Tiles box's height in design px for a draft laid out in `rows`
/// lines at `zoom` (1.4 at 140%; PX2-N1). `autoSizeRename` sets `height:
/// scrollHeight + 2` (`EntryName.svelte:167-168`, `box-sizing:
/// border-box`). `scrollHeight` is the padding box (the lines and 2px
/// padding above and below) snapped to whole device pixels and reported in
/// CSS px the way WebKit's `adjustForAbsoluteZoom` does: zoomed in, one
/// device pixel more, divided by the zoom, then truncated after a 0.01
/// nudge (`roundForImpreciseConversion`). So at 140% one line is 24px, two
/// 43 and three 61 (33.6, 60.2 and 85.4 device px: the parity run's boxes
/// fill 31, 58 and 83 device rows inside their 1px edges); at 100% 24, 42
/// and 61. A broken zoom counts as 100%.
pub fn tile_rename_box_height(rows: usize, zoom: f32) -> f32 {
    let zoom = if zoom.is_finite() && zoom > 0.0 {
        zoom
    } else {
        1.0
    };
    let padding_box = rows.max(1) as f32 * RENAME_TILE_LINE + 2.0 * RENAME_PAD_Y;
    let device = (padding_box * zoom).round();
    let scroll_height = if zoom == 1.0 {
        device
    } else {
        let device = if zoom > 1.0 { device + 1.0 } else { device };
        (device / zoom + 0.01).floor()
    };
    scroll_height + 2.0 * RENAME_EDGE
}

/// The Tiles box's drawn height in zoomed px (PX2-N1): WebKit's height
/// ([`tile_rename_box_height`]) at the zoom, unless the rows,
/// `RENAME_TILE_LINE` apart unrounded, need more to end inside the bottom
/// edge. `chrome` is what the shell draws above and below them that they
/// cannot use (both edges and the top padding, in zoomed px, each rounded
/// to whole pixels). WebKit's `scrollHeight` holds the rows and both
/// paddings to within its rounding, so its rows always end inside the
/// edge, at worst half a pixel into the bottom padding; the shell's
/// insets round up below 100%, which would push the rows into the edge
/// (4 rows at 50%: 0.4px), so there the box grows a pixel.
pub fn tile_rename_box_px(rows: usize, zoom: f32, chrome: f32) -> f32 {
    let zoom = if zoom.is_finite() && zoom > 0.0 {
        zoom
    } else {
        1.0
    };
    let chrome = if chrome.is_finite() {
        chrome.max(0.0)
    } else {
        0.0
    };
    let webkit = tile_rename_box_height(rows, zoom) * zoom;
    let rows_need = rows.max(1) as f32 * RENAME_TILE_LINE * zoom + chrome;
    webkit.max(rows_need.ceil())
}
/// The Tiles box's width bounds (`autoSizeRename`'s `MIN`, `MAX`).
pub const RENAME_TILE_MIN: f32 = 64.0;
pub const RENAME_TILE_MAX: f32 = 200.0;
/// Where a Tiles draft wraps: the widest box's inner width. A draft
/// narrower than this has a box at least 8px wider than itself, so it
/// wraps only once the box is at its widest.
pub const RENAME_TILE_WRAP: f32 = RENAME_TILE_MAX - RENAME_BOX_CHROME;

/// The rename box's width in design px for a draft `text_width` wide
/// (`autoSizeRename`): Details and List hug the text (+1px for the caret),
/// 32 to 340px, overflowing the neighbouring columns; Tiles grow to 200px
/// with 8px to spare, at least 64px, then wrap. A broken measure gives the
/// least.
pub fn rename_box_width(text_width: f32, tiles: bool) -> f32 {
    let text = if text_width.is_finite() {
        text_width.max(0.0)
    } else {
        0.0
    };
    if tiles {
        (text + RENAME_BOX_CHROME + 8.0)
            .ceil()
            .clamp(RENAME_TILE_MIN, RENAME_TILE_MAX)
    } else {
        (text.ceil() + RENAME_BOX_CHROME + 1.0).clamp(32.0, 340.0)
    }
}

/// Where a Tiles box `box_width` wide starts within its tile label
/// `label` (left, right, window px): centred on the label, then moved
/// inside `area` less an 8px margin, its left edge first when it is wider
/// than the room (`autoSizeRename`'s nudge). Returned relative to the
/// label's left.
pub fn tile_rename_left(label: (f32, f32), box_width: f32, area: (f32, f32)) -> f32 {
    const PAD: f32 = 8.0;
    let centred = (label.1 - label.0 - box_width) / 2.0;
    let left = label.0 + centred;
    let nudge = if left < area.0 + PAD {
        area.0 + PAD - left
    } else if left + box_width > area.1 - PAD {
        area.1 - PAD - (left + box_width)
    } else {
        0.0
    };
    let out = centred + nudge;
    if out.is_finite() {
        out
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_names_count_from_two_case_insensitively() {
        let taken = ["new folder", "New folder 2"];
        let is_taken = |n: &str| taken.iter().any(|t| t.eq_ignore_ascii_case(n));
        assert_eq!(next_new_name("New folder", is_taken), "New folder 3");
        assert_eq!(next_new_name("New File", is_taken), "New File");
    }

    #[test]
    fn copy_names_keep_extensions_and_dotfiles() {
        let none = |_: &str| false;
        assert_eq!(copy_name("a.txt", false, none), "a - Copy.txt");
        assert_eq!(copy_name(".bashrc", false, none), ".bashrc - Copy");
        assert_eq!(copy_name("v1.2", true, none), "v1.2 - Copy");
        let taken = |n: &str| n == "a - Copy.txt" || n == "a - Copy (2).txt";
        assert_eq!(copy_name("a.txt", false, taken), "a - Copy (3).txt");
    }

    #[test]
    fn rename_preselects_the_stem() {
        assert_eq!(rename_selection("photo.final.png", false), 0..11);
        assert_eq!(rename_selection(".env", false), 0..4);
        assert_eq!(rename_selection("my.dir", true), 0..6);
        assert_eq!(rename_selection("Ünïcödé.txt", false), 0.."Ünïcödé".len());
    }

    #[test]
    fn rename_validation_messages() {
        assert_eq!(
            check_rename("a", "   "),
            RenameCheck::Invalid("Name cannot be empty".into())
        );
        assert_eq!(check_rename("a", " a "), RenameCheck::Unchanged);
        assert_eq!(
            check_rename("a", "b/c"),
            RenameCheck::Invalid("Name cannot contain path separators: b/c".into())
        );
        assert_eq!(
            check_rename("a", ".."),
            RenameCheck::Invalid("Invalid name: ..".into())
        );
        assert_eq!(
            check_rename("a", " b.txt "),
            RenameCheck::Commit("b.txt".into())
        );
    }

    #[test]
    fn derived_outputs_take_the_first_free_suffix() {
        let taken = ["photo_edit.png", "photo_edit_2.png"];
        assert_eq!(
            available_output_name("photo.png", "_edit", |n| taken.contains(&n), 7),
            "photo_edit_3.png"
        );
        assert_eq!(
            available_output_name(".env", "_upscaled", |_| false, 7),
            ".env_upscaled.png"
        );
        assert_eq!(
            available_output_name("a.b.jpg", "_x", |_| true, 7),
            "a.b_x_7.jpg"
        );
    }

    /// PX2-N1: `height: scrollHeight + 2`, with WebKit's zoomed
    /// `scrollHeight` (literal values from `EntryName.svelte:167-168` and
    /// the 18.2px line plus 2px padding each side).
    #[test]
    fn a_tiles_rename_box_holds_its_rows_inside_its_drawn_insets() {
        // 100%: 1px edges and 2px top padding; WebKit's box always holds
        // the rows (one row: 18.2 + 4 in 24; four: 72.8 + 4 in 79).
        for rows in 1..=12 {
            let webkit = tile_rename_box_height(rows, 1.0);
            assert_eq!(tile_rename_box_px(rows, 1.0, 4.0), webkit, "{rows}");
            assert!(rows as f32 * 18.2 + 4.0 <= webkit, "{rows}");
        }
        // 140%, 1px edges and 3px top padding drawn (1.4 and 2.8 rounded):
        // WebKit's 33.6 and 60.2 hold 25.48 + 5 and 50.96 + 5.
        assert_eq!(tile_rename_box_px(1, 1.4, 5.0), 24.0 * 1.4);
        assert_eq!(tile_rename_box_px(2, 1.4, 5.0), 43.0 * 1.4);
        // 50%, edges and padding drawn 1px each: WebKit's 39 for 4 rows
        // (78 at 50%) would end 0.4px into the bottom edge; 36.4 + 3 -> 40.
        assert_eq!(tile_rename_box_height(4, 0.5) * 0.5, 39.0);
        assert_eq!(tile_rename_box_px(4, 0.5, 3.0), 40.0);
        // Broken inputs fall back to 100% and no chrome.
        assert_eq!(tile_rename_box_px(1, f32::NAN, f32::NAN), 24.0);
        assert_eq!(tile_rename_box_px(0, 1.0, -3.0), 24.0);
        assert_eq!(tile_rename_box_px(1, -2.0, f32::INFINITY), 24.0);
    }

    #[test]
    fn a_tiles_rename_box_is_its_scroll_height_plus_its_edges() {
        // 100%: 22.2 -> 22, 40.4 -> 40, 58.6 -> 59 (+ 2).
        assert_eq!(tile_rename_box_height(1, 1.0), 24.0);
        assert_eq!(tile_rename_box_height(2, 1.0), 42.0);
        assert_eq!(tile_rename_box_height(3, 1.0), 61.0);
        // 140%: 31.08 -> 31 -> 32/1.4 = 22.86 -> 22; 56.56 -> 57 -> 41;
        // 82.04 -> 82 -> 59 (+ 2).
        assert_eq!(tile_rename_box_height(1, 1.4), 24.0);
        assert_eq!(tile_rename_box_height(2, 1.4), 43.0);
        assert_eq!(tile_rename_box_height(3, 1.4), 61.0);
        // No rows still draws one; a broken zoom is 100%.
        assert_eq!(tile_rename_box_height(0, 1.4), 24.0);
        assert_eq!(tile_rename_box_height(2, f32::NAN), 42.0);
        assert_eq!(tile_rename_box_height(2, 0.0), 42.0);
        // A huge draft grows with its rows, never overflowing.
        assert!(tile_rename_box_height(10_000, 1.4).is_finite());
    }

    #[test]
    fn the_rename_box_hugs_the_name_within_its_bounds() {
        // Details/List: text + 14px chrome + 1px caret room, 32..340.
        assert_eq!(rename_box_width(0.0, false), 32.0);
        assert_eq!(rename_box_width(100.2, false), 116.0);
        assert_eq!(rename_box_width(5000.0, false), 340.0);
        // Tiles: text + 14 + 8, 64..200 (wider names wrap).
        assert_eq!(rename_box_width(10.0, true), 64.0);
        assert_eq!(rename_box_width(100.0, true), 122.0);
        assert_eq!(rename_box_width(900.0, true), 200.0);
        for broken in [f32::NAN, f32::INFINITY, -50.0] {
            assert_eq!(rename_box_width(broken, false), 32.0);
            assert_eq!(rename_box_width(broken, true), 64.0);
        }
    }

    #[test]
    fn a_tiles_rename_box_is_centred_then_kept_inside_the_pane() {
        // Centred on a 100px label at 300..400 in a 0..1000 pane.
        assert_eq!(
            tile_rename_left((300.0, 400.0), 160.0, (0.0, 1000.0)),
            -30.0
        );
        // An edge tile: moved right to 8px inside the pane's left.
        assert_eq!(tile_rename_left((0.0, 100.0), 160.0, (0.0, 1000.0)), 8.0);
        // And left at the right edge.
        assert_eq!(
            tile_rename_left((900.0, 1000.0), 160.0, (0.0, 1000.0)),
            -68.0
        );
        // A pane narrower than the box: its left edge wins.
        assert_eq!(tile_rename_left((0.0, 100.0), 200.0, (0.0, 150.0)), 8.0);
        assert_eq!(tile_rename_left((f32::NAN, 1.0), 10.0, (0.0, 1.0)), 0.0);
    }
}
