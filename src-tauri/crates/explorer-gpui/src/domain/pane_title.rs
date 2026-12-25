//! The folder title a pane carries while its address bar is hidden (#2402):
//! where it sits on the pane's top edge, and the curve that joins a raised
//! title to that edge. Pure: `ui::pane_title` paints it.

/// A title's place, in design px. `top` is from the pane's top edge and
/// `left` from its left one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    /// How far the pane's top left corner rises round the title; 0 where the
    /// title breaks the edge's line instead.
    pub raise: f32,
    /// Room kept above the pane's edge, and under it before the content.
    pub room: f32,
    pub inset: f32,
    pub left: f32,
    pub top: f32,
}

/// The title's line.
pub const HEIGHT: f32 = 16.0;
/// Clear of the title on each side: before its line starts again, or before
/// a raised corner starts down.
pub const CLEAR: f32 = 7.0;
/// What a raised corner keeps from whatever is above it (#2414).
const ABOVE: f32 = 6.0;
/// Where the title breaks the edge's line, the pane's fill rises this far
/// behind it, so one background holds the whole name (#2411). It is rounded by
/// [`TAB_RADIUS`], and the line fades out over [`FADE`] on its way there.
pub const TAB: f32 = HEIGHT / 2.0 + 1.0;
pub const TAB_RADIUS: f32 = 5.0;
pub const FADE: f32 = 10.0;
/// How wide the curve down from a raised corner is, for its height.
const CURVE: f32 = 2.2;

/// Whether a pane has its title (#2409): the tab already names a lone pane's
/// folder where the strip shows.
pub fn adds_a_name(panes: usize, tab_strip: bool) -> bool {
    panes > 1 || !tab_strip
}

impl Place {
    /// For a layout whose panes have `gap` free above them.
    pub fn new(raise: f32, gap: f32) -> Self {
        if raise > 0.0 {
            Place {
                raise,
                room: (raise + ABOVE - gap).max(5.0),
                inset: 9.0,
                left: 14.0,
                top: -5.0,
            }
        } else {
            Place {
                raise: 0.0,
                room: 13.0,
                inset: 7.0,
                // In line with the first column's name.
                left: 24.0,
                top: -HEIGHT / 2.0,
            }
        }
    }

    pub fn curve(&self) -> f32 {
        self.raise * CURVE
    }
}

/// One device pixel of the curve: how much of it the pane's edge covers, and
/// how much the fill inside that edge does. The last of a column is all fill,
/// and stands for the `rows` from there down.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pixel {
    pub x: usize,
    pub y: usize,
    pub rows: usize,
    pub edge: f32,
    pub fill: f32,
}

/// The pixels of the curve from a corner raised by `raise` down to the edge,
/// `width` across, under an edge `stroke` thick, all in device px. Rows run
/// from the raised corner's top to the inside of the pane's edge.
pub fn curve(raise: usize, width: usize, stroke: usize) -> Vec<Pixel> {
    let (r, w, s) = (raise as f32, width as f32, stroke as f32);
    let mut out = Vec::new();
    for x in 0..width {
        let at = x as f32 + 0.5;
        let y0 = height(at, r, w);
        // The distance to the curve is the drop to it along its normal.
        let slope = height(at + 0.5, r, w) - height(at - 0.5, r, w);
        let cos = 1.0 / (1.0 + slope * slope).sqrt();
        for y in 0..raise + stroke {
            let depth = (y as f32 + 0.5 - y0) * cos;
            let covered = (depth + 0.5).clamp(0.0, 1.0);
            let fill = (depth - s + 0.5).clamp(0.0, 1.0);
            if covered > 0.0 {
                out.push(Pixel {
                    x,
                    y,
                    rows: if fill < 1.0 { 1 } else { raise + stroke - y },
                    edge: covered - fill,
                    fill,
                });
            }
            if fill >= 1.0 {
                break;
            }
        }
    }
    out
}

/// How far down the curve is in device column `x`, in whole pixels.
pub fn level(x: usize, raise: usize, width: usize) -> f32 {
    height(x as f32 + 0.5, raise as f32, width as f32).round()
}

/// How far down the curve is at `x` of `width`: level at both ends
/// (`C 45% 0, 45% raise, 100% raise`).
fn height(x: f32, raise: f32, width: f32) -> f32 {
    let x = (x / width).clamp(0.0, 1.0);
    let across = |t: f32| 3.0 * 0.45 * t * (1.0 - t) + t * t * t;
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..20 {
        let mid = (lo + hi) / 2.0;
        if across(mid) < x {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let t = (lo + hi) / 2.0;
    raise * t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The curve meets the raised top and the edge without a step, falls all
    /// the way, and its line keeps its weight on the slope.
    #[test]
    fn the_curve_joins_both_edges_and_keeps_its_weight() {
        for (raise, width, stroke) in [(9, 20, 1), (13, 28, 1), (18, 40, 2)] {
            let px = curve(raise, width, stroke);
            let case = format!("{raise} by {width}, stroke {stroke}");
            let middle = |x: usize| {
                let of = px.iter().filter(|p| p.x == x);
                let (sum, weight) = of.fold((0.0, 0.0), |(s, w), p| {
                    (s + (p.y as f32 + 0.5) * p.edge, w + p.edge)
                });
                (sum / weight, weight)
            };
            let half = stroke as f32 / 2.0;
            let (first, last) = (middle(0), middle(width - 1));
            assert!((first.0 - half).abs() < 0.3, "{case}: starts at the top");
            assert!(
                (last.0 - (raise as f32 + half)).abs() < 0.3,
                "{case}: ends on the edge, {last:?}"
            );
            for x in 1..width {
                assert!(
                    middle(x).0 >= middle(x - 1).0 - 1e-3,
                    "{case}: falls at {x}"
                );
                let weight = middle(x).1;
                assert!(
                    weight > 0.8 * stroke as f32 && weight < 2.2 * stroke as f32,
                    "{case}: {weight} at {x}"
                );
            }
            assert!(px
                .iter()
                .all(|p| p.edge >= 0.0 && p.edge + p.fill <= 1.0001));
        }
        assert!(curve(0, 0, 1).is_empty());
    }

    #[test]
    fn a_title_shows_only_where_no_tab_says_the_same() {
        assert!(!adds_a_name(1, true), "the tab names it");
        assert!(adds_a_name(1, false), "no strip");
        assert!(adds_a_name(2, true) && adds_a_name(2, false), "a split");
    }

    /// A raised corner never reaches what is above the pane.
    #[test]
    fn a_raised_corner_has_room_whatever_the_gap() {
        for gap in [0.0, 6.0, 8.0, 20.0] {
            let p = Place::new(9.0, gap);
            assert!(p.room + gap - p.raise >= ABOVE, "gap {gap}: {p:?}");
        }
        assert_eq!(Place::new(9.0, 8.0).room, 7.0);
    }
}
