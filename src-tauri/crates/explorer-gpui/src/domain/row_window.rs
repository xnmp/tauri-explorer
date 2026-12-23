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
    /// Summed in f64 (`FRAC-R6`): f32 sums of fractional heights drift
    /// thousands of px by 100k rows and step rows a quantum apart.
    tops: Vec<f64>,
}

impl Rows {
    /// Rows of the given heights, top to bottom.
    pub fn new(heights: &[f32]) -> Rows {
        let mut tops = Vec::with_capacity(heights.len() + 1);
        let mut at = 0.0;
        tops.push(at);
        for h in heights {
            at += f64::from(h.max(0.0));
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
        self.top(self.len())
    }

    /// Row `k`'s top edge (the total past the last row).
    pub fn top(&self, k: usize) -> f32 {
        self.edge(k) as f32
    }

    /// Row `k`'s bottom edge.
    pub fn bottom(&self, k: usize) -> f32 {
        self.top(k + 1)
    }

    fn edge(&self, k: usize) -> f64 {
        self.tops[k.min(self.len())]
    }

    /// The rows `span` at `scale`, as a share of a column `laid` zoomed px
    /// tall: taken from the f64 edges, so a share is off by one f32
    /// rounding, not by the error of subtracting two large f32 edges.
    pub fn share(&self, span: Range<usize>, scale: f32, laid: f32) -> f32 {
        if laid <= 0. {
            return 0.;
        }
        let rows = self.edge(span.end) - self.edge(span.start.min(span.end));
        (rows * f64::from(scale) / f64::from(laid)) as f32
    }

    /// The share of that column left below row `from`'s top.
    pub fn rest(&self, from: usize, scale: f32, laid: f32) -> f32 {
        if laid <= 0. {
            return 0.;
        }
        (1. - self.edge(from) * f64::from(scale) / f64::from(laid)).max(0.) as f32
    }

    /// The rows that meet `[from, from + view)` (offsets from the first
    /// row's top), widened by `overscan` rows on each side. Empty when no
    /// row does.
    pub fn window(&self, from: f32, view: f32, overscan: usize) -> Range<usize> {
        let n = self.len();
        // First row whose bottom is below `from`; first row starting at or
        // past the view's end.
        let (from, to) = (f64::from(from), f64::from(from) + f64::from(view));
        let first = self.tops[1..].partition_point(|&bottom| bottom <= from);
        let end = self.tops[..n].partition_point(|&top| top < to);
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

    /// `FRAC-R6`: 100k rows of a fractional height at 200%. Summed in f32
    /// the last rows started thousands of px early and stepped 137 or 137.5
    /// zoomed px apart; every share must place a row where WebKit's
    /// arithmetic does.
    #[test]
    fn a_hundred_thousand_fractional_rows_keep_their_pitch_at_200_percent() {
        let (n, h, scale) = (100_000usize, 68.6f32, 2.0f32);
        let rows = Rows::new(&vec![h; n]);
        let exact = |k: usize| k as f64 * f64::from(h) * f64::from(scale);
        let laid = exact(n).round() as f32;
        assert!((f64::from(rows.total()) * 2. - exact(n)).abs() < 1.0);
        for k in (n - 10..n).chain([0, 1, n / 2]) {
            // Where layout puts row k: its spacer's share, then its own.
            let top = f64::from(rows.share(0..k, scale, laid)) * f64::from(laid);
            assert!(
                (top - exact(k)).abs() < 0.5,
                "row {k} at {top}, WebKit {}",
                exact(k)
            );
            let pitch = f64::from(rows.share(k..k + 1, scale, laid)) * f64::from(laid);
            assert!((pitch - 137.2).abs() < 1e-3, "row {k} is {pitch} tall");
            let below = f64::from(rows.rest(k + 1, scale, laid)) * f64::from(laid);
            assert!((top + pitch + below - f64::from(laid)).abs() < 0.5);
        }
        let last = rows.window(rows.total() - 400., 400., 0);
        assert_eq!(
            last,
            n - 6..n,
            "the window at the end is still the last rows"
        );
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
