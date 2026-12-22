//! How a pane's width is shared between the panels beside its main view
//! (Miller columns, the SCM panel) and the main view itself
//! (`src/lib/domain/inline-panels.ts`, #2005, and `ExplorerPane.svelte`'s
//! `.pane-content` minimums). Panes shrink to fit the window, so a pane can
//! be too narrow for its panels' preferred widths. Space then gives way in
//! this order:
//!
//! 1. The panels keep their preference while the main view keeps
//!    `min(240, half)`.
//! 2. The panels shrink toward their own minimum.
//! 3. The main view gives way, down to its reserve `min(96, half)`.
//! 4. The panels go below their minimums, in proportion to them.
//!
//! The WebView leaves this to CSS minimums over flex-shrinking panels; a
//! native shell needs the widths themselves, so this resolves the same flex
//! layout (a panel shrinks from its preference in proportion to it, and
//! stops at its minimum). All sizes are design pixels.

use crate::domain::miller;
use crate::domain::panel_resize::ResizeSize;

/// `SCM_PANEL_WIDTH` (`domain/inline-panels.ts`): the SCM panel's width
/// preference, dragged or stepped by its separator's keys. Below 200 an
/// SCM row's hover actions cover its name.
pub const SCM_WIDTH: ResizeSize = ResizeSize {
    min: 200.0,
    max: 500.0,
    default: 280.0,
};

/// The widths a pane's row resolves to. A panel it does not show is `None`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Widths {
    pub miller: Option<f32>,
    pub scm: Option<f32>,
    /// What is left for the main view.
    pub main: f32,
}

/// One shown panel: its preference and its resolved bounds.
struct Item {
    base: f32,
    min: f32,
}

/// Resolves a pane `container` wide with the panels shown at their
/// preferred widths (`None`: not shown).
pub fn widths(container: f32, miller_pref: Option<f32>, scm_pref: Option<f32>) -> Widths {
    let container = if container.is_finite() {
        container.max(0.0)
    } else {
        0.0
    };
    let own = |pref: Option<f32>, size: ResizeSize| pref.map(|p| (size.clamp(p), size.min));
    let shown = [own(miller_pref, miller::WIDTH), own(scm_pref, SCM_WIDTH)];
    let inline_min: f32 = shown.iter().flatten().map(|(_, min)| min).sum();
    let reserve = 96.0_f32.min(container / 2.0);
    // `.pane-content > :is(.file-list, .git-graph-view)`'s `min-width`.
    let main_floor = reserve.max(240.0_f32.min(container / 2.0).min(container - inline_min));
    // A panel's `min-width`: its own, or its share of what the reserve
    // leaves, whichever is less (step 4).
    let room = (container - reserve).max(0.0);
    let items: Vec<Option<Item>> = shown
        .iter()
        .map(|s| {
            s.map(|(base, min)| Item {
                base,
                min: min.min(room * min / inline_min),
            })
        })
        .collect();
    let sizes = shrink(&items, (container - main_floor).max(0.0));
    let used: f32 = sizes.iter().flatten().sum();
    Widths {
        miller: sizes[0],
        scm: sizes[1],
        main: (container - used).max(0.0),
    }
}

/// CSS's flex shrink: the panels' bases cut to `room` in proportion to
/// their bases, a panel that would pass its minimum frozen there and the
/// rest taking the remainder.
fn shrink(items: &[Option<Item>], room: f32) -> Vec<Option<f32>> {
    let mut size: Vec<Option<f32>> = items.iter().map(|i| i.as_ref().map(|i| i.base)).collect();
    let mut frozen = vec![false; items.len()];
    loop {
        let total: f32 = size.iter().flatten().sum();
        let over = total - room;
        if over <= 0.0 {
            return size;
        }
        // The shrinkable bases (a frozen panel keeps its size).
        let weight: f32 = items
            .iter()
            .zip(&frozen)
            .filter_map(|(i, f)| i.as_ref().filter(|_| !f).map(|i| i.base))
            .sum();
        if weight <= 0.0 {
            return size;
        }
        let mut clamped = false;
        for (i, item) in items.iter().enumerate() {
            let Some(item) = item else { continue };
            if frozen[i] {
                continue;
            }
            let want = size[i].unwrap_or(item.base) - over * item.base / weight;
            if want < item.min {
                size[i] = Some(item.min);
                frozen[i] = true;
                clamped = true;
            } else {
                size[i] = Some(want);
            }
        }
        if !clamped {
            return size;
        }
        // A frozen panel changed the total: shrink the others again from
        // their bases.
        for (i, item) in items.iter().enumerate() {
            if let (Some(item), false) = (item, frozen[i]) {
                size[i] = Some(item.base);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const M: Option<f32> = Some(200.0);
    const S: Option<f32> = Some(280.0);

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.01
    }

    #[test]
    fn a_wide_pane_keeps_every_preference() {
        let w = widths(1000.0, M, S);
        assert_eq!((w.miller, w.scm, w.main), (M, S, 520.0));
    }

    #[test]
    fn panels_shrink_in_proportion_while_the_main_view_keeps_its_240() {
        let w = widths(700.0, M, S);
        assert_eq!(w.main, 240.0, "step 1: the list holds min(240, half)");
        let (m, s) = (w.miller.unwrap(), w.scm.unwrap());
        assert!(near(m + s, 460.0));
        assert!(m < 200.0 && s < 280.0, "both shrank: {m} {s}");
        assert!(near((200.0 - m) / 200.0, (280.0 - s) / 280.0), "pro rata");
    }

    #[test]
    fn the_main_view_gives_way_once_the_panels_reach_their_minimums() {
        let w = widths(500.0, M, S);
        assert_eq!((w.miller, w.scm), (Some(120.0), Some(200.0)), "step 2");
        assert_eq!(w.main, 180.0, "step 3: it takes what is left");
    }

    #[test]
    fn a_narrow_pane_holds_the_lists_reserve_and_squeezes_the_panels_pro_rata() {
        // 800px window split in two: ~380 per pane (the e2e spec's case).
        let w = widths(380.0, M, S);
        assert_eq!(w.main, 96.0, "step 4: min(96, half) is kept");
        let (m, s) = (w.miller.unwrap(), w.scm.unwrap());
        assert!(m < 120.0 && s < 200.0, "below their minimums: {m} {s}");
        assert!(near(m / s, 120.0 / 200.0), "in proportion to them");
    }

    #[test]
    fn a_pane_narrower_than_the_reserve_splits_in_half() {
        let w = widths(100.0, M, S);
        assert_eq!(w.main, 50.0);
        assert!(near(w.miller.unwrap() + w.scm.unwrap(), 50.0));
    }

    #[test]
    fn one_panel_alone_and_no_panel() {
        assert_eq!(widths(1000.0, None, None).main, 1000.0);
        let one = widths(300.0, M, None);
        assert_eq!(one.scm, None);
        assert_eq!(one.main, 150.0, "half the pane");
        assert!(near(one.miller.unwrap() + one.main, 300.0));
    }

    #[test]
    fn junk_widths_never_panic_or_go_negative() {
        for c in [f32::NAN, -5.0, 0.0, f32::INFINITY] {
            let w = widths(c, M, S);
            assert!(w.main >= 0.0 && w.miller.unwrap() >= 0.0 && w.scm.unwrap() >= 0.0);
        }
        // Stored preferences out of bounds are clamped first.
        let w = widths(2000.0, Some(9999.0), Some(1.0));
        assert_eq!((w.miller, w.scm), (Some(600.0), Some(200.0)));
    }
}
