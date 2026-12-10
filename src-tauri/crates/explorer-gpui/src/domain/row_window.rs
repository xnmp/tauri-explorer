//! Rows of mixed heights in fractional design pixels, as WebKit lays out a
//! list: where each row starts, which rows a scrolled viewport meets, and
//! the scroll that reveals one. The command palette and Quick Open lay out
//! their rows this way (batch PQO, `PX2-N4`), which `uniform_list` (one
//! height, rounded to the device grid) cannot, and build only the rows
//! [`Rows::window`] names, so a frame costs the rows in view, not the list.

use std::ops::Range;

/// Row offsets from the first row's top edge.
#[derive(Debug, Clone, PartialEq)]
pub struct Rows {
    /// `tops[k]` is row `k`'s top; the last entry is the rows' total height.
    tops: Vec<f32>,
}

impl Rows {
    /// Rows of the given heights, top to bottom.
    pub fn new(heights: &[f32]) -> Rows {
        let mut tops = Vec::with_capacity(heights.len() + 1);
        let mut at = 0.0;
        tops.push(at);
        for h in heights {
            at += h.max(0.0);
            tops.push(at);
        }
        Rows { tops }
    }

    pub fn len(&self) -> usize {
        self.tops.len() - 1
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// All rows, end to end.
    pub fn total(&self) -> f32 {
        self.tops[self.len()]
    }

    /// Row `k`'s top edge (the total past the last row).
    pub fn top(&self, k: usize) -> f32 {
        self.tops[k.min(self.len())]
    }

    /// Row `k`'s bottom edge.
    pub fn bottom(&self, k: usize) -> f32 {
        self.top(k + 1)
    }

    /// The rows that meet `[from, from + view)` (offsets from the first
    /// row's top), widened by `overscan` rows on each side. Empty when no
    /// row does.
    pub fn window(&self, from: f32, view: f32, overscan: usize) -> Range<usize> {
        let n = self.len();
        // First row whose bottom is below `from`; first row starting at or
        // past the view's end.
        let first = self.tops[1..].partition_point(|&bottom| bottom <= from);
        let end = self.tops[..n].partition_point(|&top| top < from + view);
        if first >= end {
            return first.min(n)..first.min(n);
        }
        first.saturating_sub(overscan)..(end + overscan).min(n)
    }
}

#[cfg(test)]
mod tests {
    use super::Rows;

    #[test]
    fn rows_start_where_the_heights_before_them_end() {
        let rows = Rows::new(&[41.0, 68.6, 61.0]);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows.top(0), 0.0);
        assert!((rows.top(2) - 109.6).abs() < 1e-4);
        assert!((rows.bottom(2) - 170.6).abs() < 1e-4);
        assert!((rows.total() - 170.6).abs() < 1e-4);
        assert_eq!(rows.top(9), rows.total(), "past the end: the total");
        assert!(Rows::new(&[]).is_empty());
        assert_eq!(Rows::new(&[]).total(), 0.0);
        assert_eq!(Rows::new(&[-5.0, 10.0]).total(), 10.0, "no negative row");
    }

    #[test]
    fn the_window_is_the_rows_in_view_and_their_overscan() {
        let rows = Rows::new(&[41.0; 2000]);
        // A 384px view at the top: rows 0..=9 (row 9 is cut).
        assert_eq!(rows.window(0.0, 384.0, 0), 0..10);
        assert_eq!(rows.window(0.0, 384.0, 3), 0..13);
        // Scrolled to the middle: a row cut at the top edge counts.
        assert_eq!(rows.window(41_000.0 + 20.0, 384.0, 0), 1000..1010);
        assert_eq!(rows.window(41_000.0 + 20.0, 384.0, 3), 997..1013);
        // An edge exactly on a boundary: the row above is out.
        assert_eq!(rows.window(41.0, 41.0, 0), 1..2);
        // At the end, and past it: never beyond the rows.
        assert_eq!(rows.window(2000.0 * 41.0 - 384.0, 384.0, 3), 1987..2000);
        assert_eq!(rows.window(1e9, 384.0, 3), 2000..2000);
        // However long the list, the window is bounded by the view.
        for from in [0.0, 12_345.6, 81_616.0] {
            assert!(rows.window(from, 400.0, 3).len() <= 400 / 41 + 2 + 6);
        }
        assert_eq!(Rows::new(&[]).window(0.0, 400.0, 3), 0..0);
    }

    #[test]
    fn mixed_heights_window_by_their_own_edges() {
        let rows = Rows::new(&[61.0, 68.6, 61.0, 61.0, 61.0]);
        // 61..129.6 is row 1; a view from 100 to 180 meets rows 1 and 2,
        // one to 200 also row 3 (from 190.6).
        assert_eq!(rows.window(100.0, 80.0, 0), 1..3);
        assert_eq!(rows.window(100.0, 80.0, 1), 0..4);
        assert_eq!(rows.window(100.0, 100.0, 0), 1..4);
        // Before the first row (the list's top padding): from row 0.
        assert_eq!(rows.window(-8.0, 50.0, 0), 0..1);
    }
}
