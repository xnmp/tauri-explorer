//! Context-menu model (`ContextMenu.svelte`): the entries a menu shows and
//! keyboard movement over them. Generic over the command an item runs, so
//! it holds no GPUI types.

/// One menu row.
#[derive(Debug, Clone, PartialEq)]
pub enum MenuEntry<C> {
    Item(MenuItem<C>),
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
    /// Whether the keyboard can land on this row.
    pub fn is_actionable(&self) -> bool {
        matches!(self, MenuEntry::Item(item) if !item.disabled)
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

/// The next actionable row from `from` in direction `step` (+1 down, -1
/// up), wrapping. With nothing selected, Down starts at the first row and
/// Up at the last. `None` when no row is actionable.
pub fn step<C>(entries: &[MenuEntry<C>], from: Option<usize>, step: isize) -> Option<usize> {
    let n = entries.len();
    if n == 0 {
        return None;
    }
    let start: isize = match from {
        Some(i) => i.min(n - 1) as isize,
        None if step >= 0 => -1,
        None => n as isize,
    };
    let dir = if step >= 0 { 1 } else { -1 };
    (1..=n as isize)
        .map(|k| (start + dir * k).rem_euclid(n as isize) as usize)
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
    fn a_bad_zoom_counts_as_100_percent() {
        for zoom in [0., -1., f32::NAN, f32::INFINITY] {
            assert_eq!(
                submenu_flip((842., 0., 230., 100.), (1280., 720.), zoom),
                submenu_flip((842., 0., 230., 100.), (1280., 720.), 1.)
            );
        }
    }
}
