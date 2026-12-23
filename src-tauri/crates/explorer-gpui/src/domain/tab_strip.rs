//! Chrome-style tab sizing, tab search and strip scrolling (`domain/tab-strip.ts`,
//! #1705, #1881). Dimensions are logical pixels before interface zoom.
//!
//! A crowded strip keeps the active tab readable and compresses the others
//! down to an icon; past that it scrolls, and New tab and tab search stay
//! outside the scroller so they can never be pushed out of the window.

/// Widest a tab grows.
pub const TAB_MAX_WIDTH: f32 = 220.0;
/// Narrowest inactive tab: an icon target.
pub const TAB_MIN_WIDTH: f32 = 32.0;
/// The active tab never narrows below this, so its title stays readable.
pub const TAB_ACTIVE_MIN_WIDTH: f32 = 120.0;
pub const TAB_GAP: f32 = 1.0;
/// Inactive tabs narrower than this show only their icon (#1734).
pub const TAB_ICON_ONLY_BELOW: f32 = 64.0;
/// Room the scroller keeps beside the tabs at its ends.
pub const TAB_BLEED: f32 = 15.0;
/// Inactive tab width the strip keeps before it gives up its aligned start:
/// an icon plus a short readable title (#1734).
pub const TAB_COMFORT_WIDTH: f32 = 72.0;

/// How a strip of tabs lays out in the room it has.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StripLayout {
    pub active_width: f32,
    pub inactive_width: f32,
    /// Inactive tabs show only their icon.
    pub icon_only: bool,
    /// The tabs need more room than they have: the strip scrolls.
    pub overflowing: bool,
    /// The tabs and the gaps between them, as drawn.
    pub total_width: f32,
    /// The gap drawn between tabs (`.tab-list { gap }`, the layout's).
    pub gap: f32,
}

impl StripLayout {
    const EMPTY: StripLayout = StripLayout {
        active_width: 0.0,
        inactive_width: 0.0,
        icon_only: false,
        overflowing: false,
        total_width: 0.0,
        gap: TAB_GAP,
    };

    pub fn width_of(&self, index: usize, active: usize) -> f32 {
        if index == active {
            self.active_width
        } else {
            self.inactive_width
        }
    }
}

/// `tabStripLayout`: `count` tabs in `available` pixels, the active one at
/// least `active_minimum` wide, `gap` apart. As `tabStripLayout` does
/// whatever gap the stylesheet draws, the widths and the overflow are
/// judged on at least 1px gaps (`TAB_GAP`): without gaps the tabs abut, and keep
/// Default's widths. An unmeasured or invalid width still gives usable tabs
/// (which then overflow).
pub fn layout(count: usize, available: f32, active_minimum: f32, gap: f32) -> StripLayout {
    if count == 0 {
        return StripLayout {
            gap,
            ..StripLayout::EMPTY
        };
    }
    let available = if available.is_finite() {
        available.max(0.0)
    } else {
        0.0
    };
    let minimum = if active_minimum.is_finite() {
        active_minimum.clamp(TAB_MIN_WIDTH, TAB_MAX_WIDTH)
    } else {
        TAB_ACTIVE_MIN_WIDTH
    };
    let n = count as f32;
    let reserved = gap.max(TAB_GAP);
    let space = (available - (n - 1.0) * reserved).max(0.0);
    let active_width = (space / n).clamp(minimum, TAB_MAX_WIDTH);
    let inactive_width = if count == 1 {
        0.0
    } else {
        ((space - active_width) / (n - 1.0)).clamp(TAB_MIN_WIDTH, TAB_MAX_WIDTH)
    };
    let total_width = |gap: f32| active_width + (inactive_width + gap) * (n - 1.0);
    StripLayout {
        active_width,
        inactive_width,
        icon_only: inactive_width < TAB_ICON_ONLY_BELOW,
        overflowing: total_width(reserved) > available + 0.5,
        total_width: total_width(gap),
        gap,
    }
}

/// `tabStripStart` (#1734): where the strip starts, as its lead. The
/// aligned start (past the surface's top-left corner, `aligned`) holds
/// while `count` tabs fit at their comfortable width (the active tab's
/// minimum plus `TAB_COMFORT_WIDTH` per other tab) in `room`, the tabs'
/// room with the strip at `floor`; otherwise the strip gives back exactly
/// the room they lack, down to `floor`. Only then do tabs narrow.
pub fn strip_start(aligned: f32, floor: f32, room: f32, count: usize, active_minimum: f32) -> f32 {
    let base = if floor.is_finite() {
        floor.max(0.0)
    } else {
        0.0
    };
    if !aligned.is_finite() || aligned <= base {
        return base;
    }
    let active = if active_minimum.is_finite() {
        active_minimum.clamp(TAB_MIN_WIDTH, TAB_MAX_WIDTH)
    } else {
        TAB_ACTIVE_MIN_WIDTH
    };
    let needed = match count {
        0 => 0.0,
        n => active + (n - 1) as f32 * (TAB_COMFORT_WIDTH + TAB_GAP),
    };
    let room = if room.is_finite() { room } else { 0.0 };
    base + (aligned - base).min((room - needed).max(0.0))
}

/// `tabSearchShown` (#1881): the tab search appears once tabs shrink to
/// icons or the strip scrolls. Judge it on the room without the button,
/// or showing the button could un-crowd the tabs and hide it again.
pub fn search_shown(count: usize, without_button: &StripLayout) -> bool {
    count > 1 && (without_button.overflowing || without_button.icon_only)
}

/// A tab as the search sees it: its title and every pane's path.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchableTab {
    pub index: usize,
    pub title: String,
    pub path: String,
}

/// `filterOpenTabs`: every word of `query` must appear, case-insensitively,
/// in the title or a path; tab order is kept. Words are literal text.
pub fn filter_open_tabs<'a>(tabs: &'a [SearchableTab], query: &str) -> Vec<&'a SearchableTab> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    tabs.iter()
        .filter(|tab| {
            let text = format!("{}\n{}", tab.title, tab.path).to_lowercase();
            words.iter().all(|w| text.contains(w.as_str()))
        })
        .collect()
}

/// `tabEdgeScrollSpeed`: pixels per second the strip scrolls while a
/// dragged tab is held near one of its ends; zero in the middle and
/// outside the viewport.
pub fn edge_scroll_speed(pointer: f32, width: f32) -> f32 {
    if !pointer.is_finite()
        || !width.is_finite()
        || width <= 0.0
        || pointer < 0.0
        || pointer > width
    {
        return 0.0;
    }
    let edge = (width / 3.0).min(24.0);
    if pointer < edge {
        -360.0 * (1.0 - pointer / edge)
    } else if pointer > width - edge {
        360.0 * (1.0 - (width - pointer) / edge)
    } else {
        0.0
    }
}

/// A horizontal extent (`left..right`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Span {
    pub left: f32,
    pub right: f32,
}

/// `tabRevealDelta`: how far to scroll so `tab` shows inside `view`,
/// keeping up to `room` free on the side it scrolls toward. A tab wider
/// than the view aligns its leading edge.
pub fn reveal_delta(tab: Span, view: Span, room: f32) -> f32 {
    if ![tab.left, tab.right, view.left, view.right]
        .iter()
        .all(|v| v.is_finite())
    {
        return 0.0;
    }
    let tab_width = (tab.right - tab.left).max(0.0);
    let view_width = (view.right - view.left).max(0.0);
    let room = if room.is_finite() { room } else { 0.0 };
    let room = room.min((view_width - tab_width) / 2.0).max(0.0);
    if tab.left < view.left + room || tab_width > view_width {
        tab.left - (view.left + room)
    } else if tab.right > view.right - room {
        tab.right - (view.right - room)
    } else {
        0.0
    }
}

/// `tabRevealScroll`: the scroll offset that shows the active tab
/// (`index`), worked out from the layout rather than painted tabs. The
/// scroller's content starts `lead` before the first tab and ends `trail`
/// after the last. A strip that fits rests unscrolled.
pub fn reveal_scroll(
    layout: &StripLayout,
    index: usize,
    scroll: f32,
    view_width: f32,
    room: f32,
    lead: f32,
    trail: f32,
) -> f32 {
    let scroll = if scroll.is_finite() {
        scroll.max(0.0)
    } else {
        0.0
    };
    if !layout.overflowing || !view_width.is_finite() {
        return 0.0;
    }
    let view_width = view_width.max(0.0);
    let left = lead + index as f32 * (layout.inactive_width + layout.gap);
    let delta = reveal_delta(
        Span {
            left,
            right: left + layout.active_width,
        },
        Span {
            left: scroll,
            right: scroll + view_width,
        },
        room,
    );
    let max = (lead + layout.total_width + trail - view_width).max(0.0);
    (scroll + delta).clamp(0.0, max)
}

/// One row of a tab's context menu (`window-tab-actions.ts` `tabMenuItems`,
/// #1749).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TabMenuItem {
    pub action: TabMenuAction,
    pub label: &'static str,
    pub disabled: bool,
    pub separator_before: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabMenuAction {
    Close,
    CloseOthers,
    CloseRight,
    Duplicate,
    Reopen,
}

/// The menu for the tab at `index` of `count`: Close, Close Others (not
/// for a lone tab), Close to the Right (not for the last), Duplicate, and
/// Reopen Closed Tab while something can be reopened.
pub fn tab_menu_items(count: usize, index: usize, can_restore: bool) -> [TabMenuItem; 5] {
    let item = |action, label, disabled, separator_before| TabMenuItem {
        action,
        label,
        disabled,
        separator_before,
    };
    [
        item(TabMenuAction::Close, "Close", false, false),
        item(
            TabMenuAction::CloseOthers,
            "Close Others",
            count <= 1,
            false,
        ),
        item(
            TabMenuAction::CloseRight,
            "Close to the Right",
            index + 1 >= count,
            false,
        ),
        item(TabMenuAction::Duplicate, "Duplicate", false, true),
        item(
            TabMenuAction::Reopen,
            "Reopen Closed Tab",
            !can_restore,
            true,
        ),
    ]
}

/// The next enabled row from `from` (`None`: before the first) by `step`,
/// wrapping (`WindowTabMenu.svelte`'s arrow keys).
pub fn tab_menu_step(items: &[TabMenuItem], from: Option<usize>, step: isize) -> Option<usize> {
    let enabled: Vec<usize> = (0..items.len()).filter(|&i| !items[i].disabled).collect();
    if enabled.is_empty() {
        return None;
    }
    let n = enabled.len() as isize;
    let at = from.and_then(|f| enabled.iter().position(|&i| i == f));
    let next = match at {
        Some(at) => (at as isize + step).rem_euclid(n),
        None if step >= 0 => 0,
        None => n - 1,
    };
    Some(enabled[next as usize])
}

/// How far the edge fade ramps past the overlaid scroll button
/// (`--tab-fade-out: calc(var(--tab-fade-in) + 24px)`).
pub const EDGE_FADE: f32 = 24.0;

/// Which ends of the strip fade (`fade-start`, `fade-end`): an
/// overflowing strip fades the side that has more to scroll to.
pub fn edge_fade(overflowing: bool, scroll: f32, max_scroll: f32) -> (bool, bool) {
    (
        overflowing && scroll >= 1.0,
        overflowing && scroll < max_scroll - 1.0,
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_tab_menu_disables_what_cannot_run_and_its_keys_wrap() {
        let items = tab_menu_items(1, 0, false);
        let labels: Vec<_> = items.iter().map(|i| i.label).collect();
        assert_eq!(
            labels,
            [
                "Close",
                "Close Others",
                "Close to the Right",
                "Duplicate",
                "Reopen Closed Tab"
            ]
        );
        let disabled: Vec<_> = items.iter().map(|i| i.disabled).collect();
        assert_eq!(disabled, [false, true, true, false, true]);
        assert!(items[3].separator_before && items[4].separator_before);
        assert_eq!(tab_menu_step(&items, None, 1), Some(0));
        assert_eq!(tab_menu_step(&items, Some(0), 1), Some(3), "skips disabled");
        assert_eq!(tab_menu_step(&items, Some(3), 1), Some(0), "wraps");
        assert_eq!(tab_menu_step(&items, Some(0), -1), Some(3));
        let items = tab_menu_items(3, 1, true);
        assert!(items.iter().all(|i| !i.disabled));
        assert!(
            tab_menu_items(3, 2, true)[2].disabled,
            "nothing to the right"
        );
    }

    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.01
    }

    // `tab-strip.test.ts` § tab strip start (#1734).
    const ALIGNED: f32 = 282.0;
    const FLOOR: f32 = 12.0;

    #[test]
    fn the_strip_keeps_its_aligned_start_while_tabs_fit_comfortably() {
        assert_eq!(
            strip_start(ALIGNED, FLOOR, 760.0, 3, TAB_ACTIVE_MIN_WIDTH),
            ALIGNED
        );
        assert_eq!(
            strip_start(ALIGNED, FLOOR, 760.0, 6, TAB_ACTIVE_MIN_WIDTH),
            ALIGNED
        );
    }

    #[test]
    fn the_strip_gives_back_exactly_the_room_comfortable_tabs_lack() {
        let room = 420.0;
        let starts: Vec<f32> = (1..=6)
            .map(|n| strip_start(ALIGNED, FLOOR, room, n, TAB_ACTIVE_MIN_WIDTH))
            .collect();
        assert!(starts.windows(2).all(|w| w[1] <= w[0]), "{starts:?}");
        let four = strip_start(ALIGNED, FLOOR, room, 4, TAB_ACTIVE_MIN_WIDTH);
        assert!(four > FLOOR && four < ALIGNED, "{four}");
        let left = room - (four - FLOOR);
        assert!(close(
            left,
            TAB_ACTIVE_MIN_WIDTH + 3.0 * (TAB_COMFORT_WIDTH + TAB_GAP)
        ));
        let l = layout(4, left, TAB_ACTIVE_MIN_WIDTH, TAB_GAP);
        assert!(!l.icon_only && !l.overflowing);
        // Crowded: the window-edge start, before any tab narrows.
        assert_eq!(
            strip_start(ALIGNED, FLOOR, 300.0, 4, TAB_ACTIVE_MIN_WIDTH),
            FLOOR
        );
        assert_eq!(
            strip_start(ALIGNED, FLOOR, 300.0, 40, TAB_ACTIVE_MIN_WIDTH),
            FLOOR
        );
        // A wider active tab (renaming) reserves more.
        assert!(
            strip_start(ALIGNED, FLOOR, 420.0, 3, 180.0)
                < strip_start(ALIGNED, FLOOR, 420.0, 3, 120.0)
        );
    }

    #[test]
    fn the_strip_start_survives_unmeasured_and_extreme_inputs() {
        // Never before the floor; a missing alignment is the floor.
        assert_eq!(
            strip_start(4.0, FLOOR, 760.0, 3, TAB_ACTIVE_MIN_WIDTH),
            FLOOR
        );
        assert_eq!(
            strip_start(f32::NAN, FLOOR, 760.0, 3, TAB_ACTIVE_MIN_WIDTH),
            FLOOR
        );
        assert_eq!(
            strip_start(f32::INFINITY, FLOOR, 760.0, 3, TAB_ACTIVE_MIN_WIDTH),
            FLOOR
        );
        // An unmeasured room is no room.
        for room in [f32::NAN, -50.0, f32::INFINITY] {
            assert_eq!(
                strip_start(ALIGNED, FLOOR, room, 3, TAB_ACTIVE_MIN_WIDTH),
                FLOOR,
                "{room}"
            );
        }
        assert_eq!(
            strip_start(ALIGNED, FLOOR, 760.0, 0, TAB_ACTIVE_MIN_WIDTH),
            ALIGNED
        );
        assert_eq!(
            strip_start(ALIGNED, FLOOR, 760.0, 1_000_000, TAB_ACTIVE_MIN_WIDTH),
            FLOOR
        );
        assert_eq!(strip_start(ALIGNED, f32::NAN, 760.0, 3, f32::NAN), ALIGNED);
    }

    #[test]
    fn comfortable_tabs_cap_and_crowded_ones_go_icon_only() {
        assert_eq!(
            layout(3, 1200.0, TAB_ACTIVE_MIN_WIDTH, TAB_GAP).active_width,
            220.0
        );
        let crowded = layout(18, 750.0, TAB_ACTIVE_MIN_WIDTH, TAB_GAP);
        assert!(crowded.active_width >= 120.0);
        assert!(crowded.inactive_width >= 32.0 && crowded.inactive_width < 64.0);
        assert!(crowded.icon_only);
        assert!(close(crowded.total_width, 750.0), "{crowded:?}");
        assert!(!crowded.overflowing);
    }

    /// A layout may draw no gap: its tabs keep Default's widths and
    /// overflow (`tabStripLayout` reserves 1px gaps whatever is drawn) and
    /// abut, so the strip is that much narrower.
    #[test]
    fn a_strip_without_gaps_keeps_the_widths_and_abuts_its_tabs() {
        for (count, room) in [(3, 1200.0), (18, 750.0), (100, 300.0)] {
            let (one, none) = (
                layout(count, room, TAB_ACTIVE_MIN_WIDTH, TAB_GAP),
                layout(count, room, TAB_ACTIVE_MIN_WIDTH, 0.0),
            );
            assert_eq!(
                (none.active_width, none.inactive_width, none.overflowing),
                (one.active_width, one.inactive_width, one.overflowing),
                "{count} tabs"
            );
            let sum = none.active_width + none.inactive_width * (count - 1) as f32;
            assert!(close(none.total_width, sum), "{count} tabs: {none:?}");
        }
        let l = layout(30, 400.0, 120.0, 0.0);
        let at = |i: usize| reveal_scroll(&l, i, 0.0, 400.0, 0.0, 0.0, 0.0);
        assert!(close(at(29) - at(28), l.inactive_width), "reveals abut too");
    }

    /// Wider gaps (Terminal's framed tabs) come out of the tabs' room: a
    /// strip said to fit does.
    #[test]
    fn wide_gaps_are_reserved_so_a_fitting_strip_fits() {
        for count in 1..60 {
            let l = layout(count, 900.0, TAB_ACTIVE_MIN_WIDTH, 6.0);
            assert_eq!(l.overflowing, l.total_width > 900.5, "{count}: {l:?}");
        }
        let l = layout(8, 900.0, TAB_ACTIVE_MIN_WIDTH, 6.0);
        assert!(close(l.total_width, 900.0), "narrowed to fit: {l:?}");
    }

    #[test]
    fn extreme_counts_scroll_instead_of_shrinking_targets_away() {
        let l = layout(100, 300.0, TAB_ACTIVE_MIN_WIDTH, TAB_GAP);
        assert_eq!(l.inactive_width, 32.0);
        assert_eq!(l.active_width, 120.0);
        assert!(l.overflowing && l.total_width > 300.0);
        assert!(layout(1_000_000, 1000.0, 120.0, TAB_GAP)
            .total_width
            .is_finite());
    }

    #[test]
    fn a_wider_active_minimum_still_fits_when_there_is_room() {
        let l = layout(10, 600.0, 180.0, TAB_GAP);
        assert_eq!(l.active_width, 180.0);
        assert!(close(l.total_width, 600.0));
        assert!(!l.overflowing);
    }

    #[test]
    fn no_tabs_take_no_room_and_unmeasured_widths_stay_usable() {
        assert_eq!(layout(0, 300.0, 120.0, TAB_GAP), StripLayout::EMPTY);
        for width in [0.0, -100.0, f32::NAN, f32::INFINITY] {
            let l = layout(2, width, 120.0, TAB_GAP);
            assert_eq!((l.active_width, l.inactive_width), (120.0, 32.0), "{width}");
            assert!(l.overflowing, "{width}");
        }
        let one = layout(1, 180.0, 120.0, TAB_GAP);
        assert_eq!((one.active_width, one.total_width), (180.0, 180.0));
        assert!(!one.overflowing);
        let nan_min = layout(2, 1000.0, f32::NAN, TAB_GAP);
        assert_eq!(nan_min.active_width, 220.0);
    }

    #[test]
    fn search_shows_only_once_tabs_crowd() {
        assert!(!search_shown(3, &layout(3, 900.0, 120.0, TAB_GAP)));
        assert!(search_shown(3, &layout(3, 200.0, 120.0, TAB_GAP)));
        assert!(search_shown(18, &layout(18, 900.0, 120.0, TAB_GAP)));
        assert!(
            !search_shown(1, &layout(1, 10.0, 120.0, TAB_GAP)),
            "one tab"
        );
    }

    fn tabs() -> Vec<SearchableTab> {
        [
            ("src", "/work/Explorer/src"),
            ("src", "/work/website/src"),
            ("Research workspace", "/notes\n/work/website/docs"),
        ]
        .iter()
        .enumerate()
        .map(|(index, (t, p))| SearchableTab {
            index,
            title: t.to_string(),
            path: p.to_string(),
        })
        .collect()
    }

    fn ids(found: Vec<&SearchableTab>) -> Vec<usize> {
        found.into_iter().map(|t| t.index).collect()
    }

    #[test]
    fn search_tells_identical_names_apart_by_path_and_keeps_order() {
        let t = tabs();
        assert_eq!(ids(filter_open_tabs(&t, " SRC  explorer ")), [0]);
        assert_eq!(ids(filter_open_tabs(&t, "website")), [1, 2]);
        assert_eq!(ids(filter_open_tabs(&t, "RESEARCH docs")), [2]);
    }

    #[test]
    fn empty_queries_keep_every_tab_and_symbols_are_literal() {
        let t = tabs();
        assert_eq!(ids(filter_open_tabs(&t, " \n ")), [0, 1, 2]);
        assert!(filter_open_tabs(&t, "[.*").is_empty());
        assert!(filter_open_tabs(&[], "src").is_empty());
    }

    #[test]
    fn edge_scrolling_is_bounded_and_idle_in_the_middle() {
        assert_eq!(edge_scroll_speed(0.0, 300.0), -360.0);
        assert_eq!(edge_scroll_speed(12.0, 300.0), -180.0);
        assert_eq!(edge_scroll_speed(150.0, 300.0), 0.0);
        assert_eq!(edge_scroll_speed(288.0, 300.0), 180.0);
        assert_eq!(edge_scroll_speed(300.0, 300.0), 360.0);
        for (p, w) in [(-1.0, 300.0), (301.0, 300.0), (0.0, 0.0), (f32::NAN, 300.0)] {
            assert_eq!(edge_scroll_speed(p, w), 0.0, "{p} {w}");
        }
        assert_eq!(edge_scroll_speed(4.0, 9.0), 0.0);
    }

    #[test]
    fn reveal_keeps_room_on_the_side_it_scrolls_toward() {
        let view = Span {
            left: 0.0,
            right: 300.0,
        };
        let s = |left, right| Span { left, right };
        assert_eq!(reveal_delta(s(-50.0, 70.0), view, 15.0), -65.0);
        assert_eq!(reveal_delta(s(250.0, 370.0), view, 15.0), 85.0);
        assert_eq!(reveal_delta(s(20.0, 140.0), view, 15.0), 0.0);
        assert_eq!(reveal_delta(s(10.0, 290.0), view, 15.0), 0.0);
        assert_eq!(reveal_delta(s(400.0, 690.0), view, 15.0), 395.0);
        assert_eq!(reveal_delta(s(40.0, 400.0), view, 15.0), 40.0);
        assert_eq!(reveal_delta(s(f32::NAN, 3.0), view, 15.0), 0.0);
    }

    #[test]
    fn reveal_scroll_shows_the_active_tab_within_bounds() {
        let l = layout(30, 400.0, 120.0, TAB_GAP);
        assert!(l.overflowing);
        let view = 400.0;
        // The last tab, from the start: scrolled to the end, not past it.
        let end = reveal_scroll(&l, 29, 0.0, view, 15.0, 12.0, 15.0);
        let max = 12.0 + l.total_width + 15.0 - view;
        assert!(close(end, max), "{end} {max}");
        // The first tab, from the end: back to the start.
        assert_eq!(reveal_scroll(&l, 0, end, view, 15.0, 12.0, 15.0), 0.0);
        // A tab already in view leaves the scroll alone.
        let mid = reveal_scroll(&l, 10, 0.0, view, 15.0, 12.0, 15.0);
        assert_eq!(reveal_scroll(&l, 10, mid, view, 15.0, 12.0, 15.0), mid);
        // A strip that fits never scrolls.
        let fits = layout(3, 900.0, 120.0, TAB_GAP);
        assert_eq!(reveal_scroll(&fits, 2, 50.0, 900.0, 15.0, 12.0, 15.0), 0.0);
        assert_eq!(reveal_scroll(&l, 3, f32::NAN, view, 15.0, 12.0, 15.0), 0.0);
    }

    #[test]
    fn only_an_overflowing_strip_fades_and_only_toward_hidden_tabs() {
        assert_eq!(edge_fade(false, 50.0, 100.0), (false, false));
        assert_eq!(edge_fade(true, 0.0, 100.0), (false, true));
        assert_eq!(edge_fade(true, 50.0, 100.0), (true, true));
        assert_eq!(edge_fade(true, 100.0, 100.0), (true, false));
    }
}
