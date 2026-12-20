//! Dragging a window tab to a new place in the strip (`domain/tab-reorder.ts`,
//! `domain/tab-drag.ts`, #1642, #1749).
//!
//! A press becomes a drag once the pointer travels 5px. While it drags,
//! the insertion index is resolved from the pointer against the tabs'
//! resting slots, captured once at the press in the scroller's content
//! coordinates, so a tab moving aside cannot make the target oscillate and
//! edge scrolling does not invalidate them. The tabs between the source
//! and the target move aside by the dragged tab's width, and the dragged
//! tab stands in the gap. Off the strip it is shown at home, so a release
//! there moves nothing (`reorder.update(id, null)`). A release drops it
//! where it stands; Escape, another press or anything that ends the gesture
//! leaves the order alone.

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

/// How a pointer move changed the gesture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moved {
    /// Still a press below the threshold.
    Pressed,
    /// The press just became a drag.
    Started,
    /// A drag moved; its target is `TabDrag::target`.
    Dragging,
}

/// How a release ended the gesture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Released {
    /// A press that never dragged: an ordinary click.
    Click,
    /// A drag dropped: move the tab at `from` to `to` (equal: no change).
    Drop { from: usize, to: usize },
}

/// One press-to-release tab gesture.
#[derive(Debug, Clone, PartialEq)]
pub struct TabDrag {
    from: usize,
    start: (f32, f32),
    slots: Vec<TabSlot>,
    dragging: bool,
    to: usize,
}

impl TabDrag {
    /// A press on the tab at `from`, at window point `at`, over a strip
    /// whose resting slots are `slots`.
    pub fn press(from: usize, at: (f32, f32), slots: Vec<TabSlot>) -> Self {
        Self {
            from,
            start: at,
            slots,
            dragging: false,
            to: from,
        }
    }

    pub fn from(&self) -> usize {
        self.from
    }

    pub fn dragging(&self) -> bool {
        self.dragging
    }

    /// Where the dragged tab would land.
    pub fn target(&self) -> usize {
        self.to
    }

    /// The pointer moved to window point `at`, which is `content_x` along
    /// the strip's content, or `None` off the strip.
    pub fn moved(&mut self, at: (f32, f32), content_x: Option<f32>) -> Moved {
        let started =
            !self.dragging && (at.0 - self.start.0).hypot(at.1 - self.start.1) >= DRAG_THRESHOLD;
        if started {
            self.dragging = true;
        }
        if !self.dragging {
            return Moved::Pressed;
        }
        self.retarget(content_x);
        if started {
            Moved::Started
        } else {
            Moved::Dragging
        }
    }

    /// Re-resolves the target for the same pointer after the strip
    /// scrolled under it; off the strip (`None`) the tab goes home.
    pub fn retarget(&mut self, content_x: Option<f32>) {
        if self.dragging {
            self.to = match content_x {
                Some(x) => target_index(&self.slots, self.from, x),
                None => self.from,
            };
        }
    }

    /// Each tab's displacement while dragging; all zero before.
    pub fn shifts(&self) -> Vec<f32> {
        if !self.dragging {
            return vec![0.0; self.slots.len()];
        }
        // The slots' own spacing: the strip's gap.
        let gap = match &self.slots[..] {
            [a, b, ..] => b.left - a.left - a.width,
            _ => 0.0,
        };
        shifts(&self.slots, self.from, self.to, gap)
    }

    pub fn release(self) -> Released {
        if self.dragging {
            Released::Drop {
                from: self.from,
                to: self.to,
            }
        } else {
            Released::Click
        }
    }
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

    /// Without a gap (Hairline Ledger) the slots abut, and a dragged tab's
    /// neighbours close up by its width alone.
    #[test]
    fn a_strip_without_gaps_abuts_its_slots_and_shifts_by_widths() {
        let l = layout(4, 1000.0, 120.0, 0.0);
        let s = slots(&l, 4, 1, 0.0);
        assert_eq!(s[2].left, l.inactive_width + l.active_width);
        let mut d = TabDrag::press(0, (5.0, 10.0), s.clone());
        d.moved((5.0 + s[2].left, 10.0), Some(s[2].left + 1.0));
        assert_eq!(d.target(), 2);
        assert_eq!(d.shifts()[1], -l.inactive_width);
        assert_eq!(d.shifts()[0], l.active_width + l.inactive_width);
    }

    #[test]
    fn a_press_below_the_threshold_releases_as_a_click() {
        let mut d = TabDrag::press(0, (10.0, 10.0), four());
        assert_eq!(d.moved((13.0, 13.0), Some(200.0)), Moved::Pressed);
        assert_eq!(d.target(), 0, "no target before the drag");
        assert_eq!(d.shifts(), [0.0; 4]);
        assert_eq!(d.release(), Released::Click);
    }

    #[test]
    fn a_drag_starts_once_tracks_the_pointer_and_drops_at_its_target() {
        let mut d = TabDrag::press(0, (30.0, 10.0), four());
        assert_eq!(d.moved((35.0, 10.0), Some(35.0)), Moved::Started);
        assert_eq!(d.moved((200.0, 10.0), Some(200.0)), Moved::Dragging);
        assert_eq!(d.target(), 2);
        assert!(d.shifts()[1] < 0.0 && d.shifts()[0] > 0.0);
        // Back over its own slot: no displacement.
        d.moved((30.0, 10.0), Some(30.0));
        assert_eq!(d.shifts(), [0.0; 4]);
        d.moved((250.0, 10.0), Some(250.0));
        // The strip scrolled under a still pointer.
        d.retarget(Some(100.0));
        assert_eq!(d.target(), 1);
        assert_eq!(d.release(), Released::Drop { from: 0, to: 1 });
    }

    #[test]
    fn off_the_strip_the_tab_goes_home_and_a_release_moves_nothing() {
        let mut d = TabDrag::press(0, (30.0, 10.0), four());
        d.moved((200.0, 10.0), Some(200.0));
        assert_eq!(d.target(), 2);
        d.moved((200.0, 300.0), None);
        assert_eq!(d.target(), 0);
        assert_eq!(d.shifts(), [0.0; 4]);
        assert_eq!(d.release(), Released::Drop { from: 0, to: 0 });
    }
}
