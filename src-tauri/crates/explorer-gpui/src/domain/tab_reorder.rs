//! Dragging a window tab to a new place in the strip (`domain/tab-reorder.ts`,
//! `domain/tab-drag.ts`, #1642, #1749).
//!
//! A press becomes a drag once the pointer travels 5px. While it drags,
//! the insertion index is resolved from the pointer against the tabs'
//! resting slots, in the scroller's content coordinates, so a tab moving
//! aside cannot make the target oscillate. The tabs between the source
//! and the target move aside by the dragged tab's width, and the dragged
//! tab stands in the gap.

use super::tab_strip::StripLayout;

/// Distance a press must travel to become a drag (`pointer-drag.ts`).
pub const DRAG_THRESHOLD: f32 = 5.0;

/// A tab's resting box along the strip (content coordinates).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TabSlot {
    pub left: f32,
    pub width: f32,
}

/// Every tab's slot for a strip laid out as `layout`, the content starting
/// `lead` before the first tab.
pub fn slots(layout: &StripLayout, count: usize, active: usize, lead: f32) -> Vec<TabSlot> {
    let mut left = lead;
    (0..count)
        .map(|i| {
            let width = layout.width_of(i, active);
            let slot = TabSlot { left, width };
            left += width + layout.gap;
            slot
        })
        .collect()
}

/// `reorderTargetIndex`: the slot under `x`, the nearer neighbour in a
/// gap, the first or last index beyond the strip's ends.
pub fn target_index(slots: &[TabSlot], from: usize, x: f32) -> usize {
    if slots.is_empty() || from >= slots.len() || !x.is_finite() {
        return from;
    }
    for (i, slot) in slots.iter().enumerate() {
        if x < slot.left {
            if i == 0 {
                return 0;
            }
            let previous = slots[i - 1];
            return if x - (previous.left + previous.width) < slot.left - x {
                i - 1
            } else {
                i
            };
        }
        if x < slot.left + slot.width {
            return i;
        }
    }
    slots.len() - 1
}

/// Where a tab arriving from another strip lands when dropped at `x`:
/// before the first tab whose middle lies past `x`, else last.
pub fn insertion_index(slots: &[TabSlot], x: f32) -> usize {
    if !x.is_finite() {
        return slots.len();
    }
    slots
        .iter()
        .position(|slot| x < slot.left + slot.width / 2.0)
        .unwrap_or(slots.len())
}

/// What a pane released on the strip does (#2594).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanePlace {
    /// Joins the tab at this index.
    In(usize),
    /// Is a tab of its own, before the one at this index.
    Before(usize),
}

/// How much of a tab at each side of it, and at most how many px, is between
/// it and the next one rather than on it.
const EDGE_SHARE: f32 = 0.2;
const EDGE_MOST: f32 = 24.0;

/// Where a pane released at `x` goes: into the tab whose title it is on, but
/// for `own`, the tab it comes from; else between tabs.
pub fn pane_place(slots: &[TabSlot], own: Option<usize>, x: f32) -> PanePlace {
    let on = slots.iter().position(|slot| {
        let edge = (slot.width * EDGE_SHARE).min(EDGE_MOST);
        x >= slot.left + edge && x < slot.left + slot.width - edge
    });
    match on.filter(|&tab| Some(tab) != own) {
        Some(tab) => PanePlace::In(tab),
        None => PanePlace::Before(insertion_index(slots, x)),
    }
}

/// `reorderShifts`: each tab's horizontal displacement while the tab at
/// `from` is shown at `to`. The tabs it passed close up by its width plus
/// `gap`; it moves into the room they leave.
pub fn shifts(slots: &[TabSlot], from: usize, to: usize, gap: f32) -> Vec<f32> {
    let mut shifts = vec![0.0; slots.len()];
    if from >= slots.len() || to >= slots.len() || from == to {
        return shifts;
    }
    let step = slots[from].width + gap;
    let mut travelled = 0.0;
    if to > from {
        for i in from + 1..=to {
            shifts[i] = -step;
            travelled += slots[i].width + gap;
        }
        shifts[from] = travelled;
    } else {
        for i in to..from {
            shifts[i] = step;
            travelled += slots[i].width + gap;
        }
        shifts[from] = -travelled;
    }
    shifts
}

/// Each tab's shift while a tab from another strip would land at `at`:
/// the tabs from `at` on move right by `room` to make way for it.
pub fn arrival_shifts(count: usize, at: usize, room: f32) -> Vec<f32> {
    (0..count)
        .map(|i| if i >= at { room } else { 0.0 })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_arriving_tab_moves_the_tabs_from_its_place_on() {
        assert_eq!(super::arrival_shifts(3, 1, 120.0), vec![0.0, 120.0, 120.0]);
        assert_eq!(
            super::arrival_shifts(2, 2, 120.0),
            vec![0.0, 0.0],
            "after the last"
        );
        assert_eq!(super::arrival_shifts(2, 0, 120.0), vec![120.0, 120.0]);
    }

    use super::*;
    use crate::domain::tab_strip::{layout, TAB_GAP};

    /// #2594: a tab's title takes the pane, its edges leave it a tab of its
    /// own on that side, and so does all of the tab it comes from.
    #[test]
    fn a_pane_joins_the_tab_it_is_on_or_goes_between() {
        use PanePlace::{Before, In};
        let tab = |left, width| TabSlot { left, width };
        let slots = [tab(0.0, 200.0), tab(204.0, 200.0), tab(408.0, 36.0)];
        let at = |x| pane_place(&slots, Some(0), x);
        assert_eq!(at(50.0), Before(0), "its own tab");
        assert_eq!(at(150.0), Before(1), "its own tab's other half");
        assert_eq!(at(202.0), Before(1), "the gap");
        assert_eq!((at(227.0), at(229.0)), (Before(1), In(1)), "left edge");
        assert_eq!((at(379.0), at(381.0)), (In(1), Before(2)), "right edge");
        assert_eq!((at(410.0), at(426.0)), (Before(2), In(2)), "a narrow tab");
        assert_eq!((at(442.0), at(900.0)), (Before(3), Before(3)));
        assert_eq!(pane_place(&slots, None, 100.0), In(0), "from elsewhere");
        assert_eq!(pane_place(&slots, None, f32::NAN), Before(3));
        assert_eq!(pane_place(&[], None, 5.0), Before(0));
    }

    #[test]
    fn an_arriving_tab_lands_by_the_middles_it_passed() {
        let slots = [
            TabSlot {
                left: 0.,
                width: 100.,
            },
            TabSlot {
                left: 104.,
                width: 100.,
            },
        ];
        assert_eq!(insertion_index(&slots, -20.), 0, "before the strip");
        assert_eq!(insertion_index(&slots, 49.), 0, "first tab's left half");
        assert_eq!(insertion_index(&slots, 51.), 1, "first tab's right half");
        assert_eq!(insertion_index(&slots, 160.), 2, "last tab's right half");
        assert_eq!(insertion_index(&slots, 9e9), 2, "past the end");
        assert_eq!(insertion_index(&slots, f32::NAN), 2, "malformed");
        assert_eq!(insertion_index(&[], 10.), 0, "empty strip");
    }

    // Four tabs: an active 120px tab at index 1, the others 60px, 1px gaps.
    fn four() -> Vec<TabSlot> {
        [(0.0, 60.0), (61.0, 120.0), (182.0, 60.0), (243.0, 60.0)]
            .iter()
            .map(|&(left, width)| TabSlot { left, width })
            .collect()
    }

    #[test]
    fn the_target_is_the_slot_under_the_pointer_clamped_at_the_ends() {
        let s = four();
        assert_eq!(target_index(&s, 0, 30.0), 0);
        assert_eq!(target_index(&s, 0, 62.0), 1);
        assert_eq!(target_index(&s, 0, 200.0), 2);
        assert_eq!(target_index(&s, 3, 10.0), 0);
        assert_eq!(target_index(&s, 2, -50.0), 0);
        assert_eq!(target_index(&s, 0, 9999.0), 3);
    }

    #[test]
    fn a_gap_resolves_to_the_nearer_neighbour_and_bad_input_keeps_the_source() {
        let gappy = [
            TabSlot {
                left: 0.0,
                width: 50.0,
            },
            TabSlot {
                left: 60.0,
                width: 50.0,
            },
        ];
        assert_eq!(target_index(&gappy, 0, 52.0), 0);
        assert_eq!(target_index(&gappy, 0, 58.0), 1);
        assert_eq!(target_index(&[], 0, 10.0), 0);
        assert_eq!(target_index(&four(), 1, f32::NAN), 1);
        assert_eq!(target_index(&four(), 9, 10.0), 9);
    }

    /// Where each tab ends up when the move is made.
    fn moved_lefts(s: &[TabSlot], from: usize, to: usize) -> Vec<f32> {
        let mut order: Vec<usize> = (0..s.len()).collect();
        let t = order.remove(from);
        order.insert(to, t);
        let mut lefts = vec![0.0; s.len()];
        let mut left = 0.0;
        for i in order {
            lefts[i] = left;
            left += s[i].width + 1.0;
        }
        lefts
    }

    #[test]
    fn shifts_lay_every_tab_out_where_the_move_puts_it() {
        let s = four();
        assert_eq!(shifts(&s, 1, 1, 1.0), [0.0; 4]);
        assert_eq!(shifts(&s, 1, 7, 1.0), [0.0; 4]);
        for (from, to) in [(0, 2), (1, 3), (3, 0), (2, 1), (0, 3)] {
            let shown: Vec<f32> = shifts(&s, from, to, 1.0)
                .iter()
                .zip(&s)
                .map(|(d, slot)| slot.left + d)
                .collect();
            assert_eq!(shown, moved_lefts(&s, from, to), "{from}->{to}");
        }
    }

    #[test]
    fn slots_follow_the_layout_with_the_active_tab_wider() {
        let l = layout(4, 1000.0, 120.0, TAB_GAP);
        let s = slots(&l, 4, 1, 12.0);
        assert_eq!(s[0].left, 12.0);
        assert_eq!(s[1].width, l.active_width);
        assert_eq!(
            s[2].left,
            12.0 + l.inactive_width + 1.0 + l.active_width + 1.0
        );
    }

    /// Without a gap the slots abut, and a dragged tab's
    /// neighbours close up by its width alone.
    #[test]
    fn a_strip_without_gaps_abuts_its_slots_and_shifts_by_widths() {
        let l = layout(4, 1000.0, 120.0, 0.0);
        let s = slots(&l, 4, 1, 0.0);
        assert_eq!(s[2].left, l.inactive_width + l.active_width);
        let to = target_index(&s, 0, s[2].left + 1.0);
        assert_eq!(to, 2);
        let shifts = shifts(&s, 0, to, l.gap);
        assert_eq!(shifts[1], -l.inactive_width);
        assert_eq!(shifts[0], l.active_width + l.inactive_width);
    }
}
