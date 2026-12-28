//! Context-menu model (`ContextMenu.svelte`): the entries a menu shows and
//! keyboard movement over them. Generic over the command an item runs, so
//! it holds no GPUI types.

/// Columns in a context-menu quick-action grid (4×2 for the 8 standard file
/// actions).
pub const GRID_COLUMNS: usize = 4;

/// One menu row or compact grid tile.
#[derive(Debug, Clone, PartialEq)]
pub enum MenuEntry<C> {
    Item(MenuItem<C>),
    /// Compact icon-above-label tile; consecutive tiles render in a
    /// [`GRID_COLUMNS`]-wide grid at the top of the menu.
    Tile(MenuItem<C>),
    /// `.context-menu-divider`.
    Separator,
    /// `.context-menu-label`: an uppercase section heading.
    Label(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct MenuItem<C> {
    pub label: String,
    pub command: C,
    /// Plain-text shortcut hint (`ContextMenuHint.svelte`).
    pub hint: Option<String>,
    /// Destructive: drawn in `--system-critical`.
    pub danger: bool,
    /// `Some` for a check item.
    pub checked: Option<bool>,
    pub disabled: bool,
    /// The leading 16px stroke glyph's name (`ui::icons::glyph_svg`).
    pub icon: Option<&'static str>,
    /// Why a disabled item is unavailable (the item's `title`).
    pub reason: Option<String>,
}

impl<C> MenuItem<C> {
    pub fn new(label: impl Into<String>, command: C) -> Self {
        Self {
            label: label.into(),
            command,
            hint: None,
            danger: false,
            checked: None,
            disabled: false,
            icon: None,
            reason: None,
        }
    }

    /// Disables the item, saying why when `reason` is `Some`.
    pub fn unavailable(mut self, reason: Option<&str>) -> Self {
        self.disabled = reason.is_some();
        self.reason = reason.map(str::to_string);
        self
    }

    pub fn icon(mut self, icon: &'static str) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn hint(mut self, hint: Option<String>) -> Self {
        self.hint = hint;
        self
    }

    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = Some(checked);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl<C> MenuEntry<C> {
    /// The item carried by a row or tile, if any.
    pub fn item(&self) -> Option<&MenuItem<C>> {
        match self {
            MenuEntry::Item(item) | MenuEntry::Tile(item) => Some(item),
            MenuEntry::Separator | MenuEntry::Label(_) => None,
        }
    }

    pub fn is_tile(&self) -> bool {
        matches!(self, MenuEntry::Tile(_))
    }

    /// Whether the keyboard can land on this entry.
    pub fn is_actionable(&self) -> bool {
        self.item().is_some_and(|item| !item.disabled)
    }
}

/// Drops leading, trailing and doubled separators, as the WebView hides a
/// first-child divider and never draws two in a row.
pub fn tidy<C>(entries: Vec<MenuEntry<C>>) -> Vec<MenuEntry<C>> {
    let mut out: Vec<MenuEntry<C>> = Vec::with_capacity(entries.len());
    for entry in entries {
        let is_sep = matches!(entry, MenuEntry::Separator);
        let after_sep_or_start = out
            .last()
            .is_none_or(|last| matches!(last, MenuEntry::Separator));
        if is_sep && after_sep_or_start {
            continue;
        }
        out.push(entry);
    }
    if matches!(out.last(), Some(MenuEntry::Separator)) {
        out.pop();
    }
    out
}

/// Contiguous `[start, end)` run of [`MenuEntry::Tile`] containing `ix`.
fn tile_run<C>(entries: &[MenuEntry<C>], ix: usize) -> Option<(usize, usize)> {
    if !entries.get(ix).is_some_and(MenuEntry::is_tile) {
        return None;
    }
    let mut start = ix;
    while start > 0 && entries[start - 1].is_tile() {
        start -= 1;
    }
    let mut end = ix + 1;
    while end < entries.len() && entries[end].is_tile() {
        end += 1;
    }
    Some((start, end))
}

/// Closest actionable tile to `preferred_col` in grid row `row` of `[start, end)`.
fn pick_in_grid_row<C>(
    entries: &[MenuEntry<C>],
    start: usize,
    end: usize,
    row: usize,
    preferred_col: usize,
) -> Option<usize> {
    let row_start = start + row * GRID_COLUMNS;
    let row_end = (row_start + GRID_COLUMNS).min(end);
    (row_start..row_end)
        .filter(|&i| entries[i].is_actionable())
        .min_by_key(|&i| {
            let col = i - row_start;
            (col.abs_diff(preferred_col), col)
        })
}

/// The next actionable entry from `from` in vertical direction `step`
/// (+1 down, -1 up), wrapping. Inside a tile grid, Up/Down move between grid
/// rows while keeping the column when possible, then flow into the list below
/// (or wrap). With nothing selected, Down starts at the first actionable entry
/// and Up at the last. `None` when nothing is actionable.
pub fn step<C>(entries: &[MenuEntry<C>], from: Option<usize>, step: isize) -> Option<usize> {
    let n = entries.len();
    if n == 0 {
        return None;
    }
    let dir = if step >= 0 { 1isize } else { -1isize };
    let Some(cur) = from.map(|i| i.min(n - 1)) else {
        return if dir > 0 {
            (0..n).find(|&i| entries[i].is_actionable())
        } else {
            (0..n).rev().find(|&i| entries[i].is_actionable())
        };
    };
    if let Some((start, end)) = tile_run(entries, cur) {
        let offset = cur - start;
        let row = offset / GRID_COLUMNS;
        let col = offset % GRID_COLUMNS;
        let rows = (end - start).div_ceil(GRID_COLUMNS);
        if dir > 0 {
            for r in (row + 1)..rows {
                if let Some(hit) = pick_in_grid_row(entries, start, end, r, col) {
                    return Some(hit);
                }
            }
            if let Some(hit) = (end..n)
                .chain(0..start)
                .find(|&i| entries[i].is_actionable())
            {
                return Some(hit);
            }
            for r in 0..=row {
                if let Some(hit) = pick_in_grid_row(entries, start, end, r, col) {
                    return Some(hit);
                }
            }
            return None;
        } else {
            for r in (0..row).rev() {
                if let Some(hit) = pick_in_grid_row(entries, start, end, r, col) {
                    return Some(hit);
                }
            }
            if let Some(hit) = (0..start)
                .rev()
                .chain((end..n).rev())
                .find(|&i| entries[i].is_actionable())
            {
                return Some(hit);
            }
            for r in (row..rows).rev() {
                if let Some(hit) = pick_in_grid_row(entries, start, end, r, col) {
                    return Some(hit);
                }
            }
            return None;
        }
    }
    let next = (1..=n as isize)
        .map(|k| (cur as isize + dir * k).rem_euclid(n as isize) as usize)
        .find(|&i| entries[i].is_actionable())?;
    // Entering a tile grid from below lands on the bottom row's leftmost
    // enabled tile (aligned with the list text and clear of bottom-right Delete).
    if dir < 0 {
        if let Some((start, end)) = tile_run(entries, next) {
            let row = (next - start) / GRID_COLUMNS;
            if let Some(leftmost) = pick_in_grid_row(entries, start, end, row, 0) {
                return Some(leftmost);
            }
        }
    }
    Some(next)
}

/// Steps horizontally (+1 right, -1 left) across enabled tiles within the
/// current tile grid, wrapping inside the grid. Returns `None` if `from` is
/// not on a tile or no tile is actionable.
pub fn step_horizontal<C>(
    entries: &[MenuEntry<C>],
    from: Option<usize>,
    step: isize,
) -> Option<usize> {
    let cur = from?;
    let (start, end) = tile_run(entries, cur)?;
    let len = end - start;
    let dir = if step >= 0 { 1isize } else { -1isize };
    let offset = (cur - start) as isize;
    (1..=len as isize)
        .map(|k| start + (offset + dir * k).rem_euclid(len as isize) as usize)
        .find(|&i| entries[i].is_actionable())
}

/// Which way a context menu's submenus open (`ContextMenu.svelte`
/// `submenuFlip`): left of their row when the menu's right edge plus a
/// 200px submenu allowance passes 8px inside the window, upward when its
/// bottom plus a 280px allowance passes 8px inside the bottom. The
/// allowances and the margin are CSS pixels, so they grow with the zoom;
/// the menu's box and the window are in window pixels. One decision for
/// every submenu of the menu, as in the WebView.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SubmenuFlip {
    pub left: bool,
    pub up: bool,
}

pub const SUBMENU_WIDTH_ALLOWANCE: f32 = 200.;
pub const SUBMENU_HEIGHT_ALLOWANCE: f32 = 280.;
const SUBMENU_EDGE: f32 = 8.;

/// `menu` is `(x, y, width, height)` and `window` `(width, height)`, both in
/// window pixels; `zoom` is the app zoom (1.0 at 100%).
pub fn submenu_flip(menu: (f32, f32, f32, f32), window: (f32, f32), zoom: f32) -> SubmenuFlip {
    let (x, y, w, h) = menu;
    let zoom = if zoom.is_finite() && zoom > 0. {
        zoom
    } else {
        1.
    };
    SubmenuFlip {
        left: x + w + SUBMENU_WIDTH_ALLOWANCE * zoom > window.0 - SUBMENU_EDGE * zoom,
        up: y + h + SUBMENU_HEIGHT_ALLOWANCE * zoom > window.1 - SUBMENU_EDGE * zoom,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(label: &str) -> MenuEntry<u8> {
        MenuEntry::Item(MenuItem::new(label, 0))
    }

    #[test]
    fn tidy_drops_edge_and_doubled_separators() {
        let entries = vec![
            MenuEntry::Separator,
            item("a"),
            MenuEntry::Separator,
            MenuEntry::Separator,
            item("b"),
            MenuEntry::Separator,
        ];
        assert_eq!(
            tidy(entries),
            vec![item("a"), MenuEntry::Separator, item("b")]
        );
        assert_eq!(tidy::<u8>(vec![MenuEntry::Separator]), vec![]);
        assert_eq!(tidy::<u8>(vec![]), vec![]);
    }

    #[test]
    fn arrows_skip_separators_labels_and_disabled_rows_and_wrap() {
        let entries = vec![
            MenuEntry::Label("View".into()),
            item("a"),
            MenuEntry::Separator,
            MenuEntry::Item(MenuItem::new("off", 0).disabled(true)),
            item("b"),
        ];
        assert_eq!(step(&entries, None, 1), Some(1), "Down starts at the top");
        assert_eq!(step(&entries, None, -1), Some(4), "Up starts at the bottom");
        assert_eq!(step(&entries, Some(1), 1), Some(4));
        assert_eq!(step(&entries, Some(4), 1), Some(1), "wraps");
        assert_eq!(step(&entries, Some(1), -1), Some(4), "wraps upward");
        assert_eq!(step(&entries, Some(99), 1), Some(1), "out of range clamps");
    }

    #[test]
    fn a_menu_without_actionable_rows_selects_nothing() {
        let entries: Vec<MenuEntry<u8>> = vec![
            MenuEntry::Label("x".into()),
            MenuEntry::Item(MenuItem::new("off", 0).disabled(true)),
        ];
        assert_eq!(step(&entries, None, 1), None);
        assert_eq!(step::<u8>(&[], None, 1), None);
    }

    /// `context-menu-zoom-placement.spec.ts`: at 120% the edge is
    /// `width - 8*zoom - menuWidth - 200*zoom`; 60px either side decides.
    #[test]
    fn submenus_flip_exactly_past_the_allowance_at_zoom() {
        let (vw, vh, mw, zoom) = (1280., 720., 230., 1.2);
        let edge = vw - 8. * zoom - mw - 200. * zoom;
        let at = |x: f32| submenu_flip((x, 50., mw, 300.), (vw, vh), zoom);
        assert!(!at(edge - 60.).left);
        assert!(at(edge + 60.).left);
        assert!(!at(edge).left, "exactly at the edge still fits");
        assert!(!at(edge - 60.).up, "50 + 300 + 336 fits above 710.4");
        assert!(submenu_flip((0., 200., mw, 300.), (vw, vh), zoom).up);
        // At 100% the allowance is 200px.
        assert!(submenu_flip((850., 0., 230., 100.), (1280., 720.), 1.).left);
        assert!(!submenu_flip((842., 0., 230., 100.), (1280., 720.), 1.).left);
    }

    #[test]
    fn tile_grid_steps_in_two_dimensions_and_flows_into_list_rows() {
        let tile = |label: &str, disabled: bool| {
            MenuEntry::Tile(MenuItem::new(label, 0).disabled(disabled))
        };
        // 4×2 grid with slot 1 (Open with) disabled, then separator + 2 rows.
        let entries = vec![
            tile("Open", false),      // 0 (r0, c0)
            tile("Open with", true),  // 1 (r0, c1, disabled)
            tile("Cut", false),       // 2 (r0, c2)
            tile("Copy", false),      // 3 (r0, c3)
            tile("Copy path", false), // 4 (r1, c0)
            tile("Rename", false),    // 5 (r1, c1)
            tile("Hide", false),      // 6 (r1, c2)
            tile("Delete", false),    // 7 (r1, c3)
            MenuEntry::Separator,     // 8
            item("Compress"),         // 9
            item("AI"),               // 10
        ];
        // Horizontal skips disabled Open with and wraps within the grid.
        assert_eq!(step_horizontal(&entries, Some(0), 1), Some(2));
        assert_eq!(step_horizontal(&entries, Some(7), 1), Some(0));
        assert_eq!(step_horizontal(&entries, Some(0), -1), Some(7));
        assert_eq!(step_horizontal(&entries, Some(9), 1), None, "not a tile");

        // Down preserves column across rows, then enters the list below.
        assert_eq!(step(&entries, Some(0), 1), Some(4));
        assert_eq!(step(&entries, Some(2), 1), Some(6));
        assert_eq!(step(&entries, Some(6), 1), Some(9));
        assert_eq!(step(&entries, Some(9), 1), Some(10));
        assert_eq!(step(&entries, Some(10), 1), Some(0), "wraps to top-left");

        // Up from the first list row lands on row 1's leftmost enabled tile
        // (Copy path, col 0), not bottom-right Delete.
        assert_eq!(step(&entries, Some(9), -1), Some(4));
        assert_eq!(step(&entries, Some(4), -1), Some(0));
        assert_eq!(step(&entries, Some(0), -1), Some(10), "wraps to bottom");
        // Up from Rename (r1, c1) skips disabled Open with (r0, c1) to nearest
        // enabled in r0 (Open, c0, tie-broken left).
        assert_eq!(step(&entries, Some(5), -1), Some(0));
    }

    #[test]
    fn a_bad_zoom_counts_as_100_percent() {
        for zoom in [0., -1., f32::NAN, f32::INFINITY] {
            assert_eq!(
                submenu_flip((842., 0., 230., 100.), (1280., 720.), zoom),
                submenu_flip((842., 0., 230., 100.), (1280., 720.), 1.)
            );
        }
    }
}
