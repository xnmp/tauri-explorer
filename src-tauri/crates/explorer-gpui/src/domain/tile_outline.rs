//! The tab-and-page outlines of a Tiles row group (#1241, spec §9.3–§9.4,
//! `domain/tile-panel-outline.ts`): an attached panel and its parent tile
//! are one contour, the tile a tab rising from the panel's edge with
//! concave fillets where they meet; a stacked panel's label tab joins its
//! parent's highlight through a ribbon routed down a free channel round the
//! panels and labels between them. The accent runs round the tab (and the
//! parent highlight) and fades into the hairline. Pure path geometry in
//! group-local logical pixels; the view strokes and fills it.

use super::tile_panels::{
    ribbon_channel, tab_x, BandSide, GroupGeometry, PanelBox, Rect, RowMetrics, RIBBON_HALF,
    R_PANEL, STACKED_LABEL_HEIGHT,
};

/// The tab's corner radius.
pub const R_TAB: f32 = 8.0;
/// The concave fillet where the tab leaves the panel's edge.
pub const R_FILLET: f32 = 6.0;
/// A ribbon's bends: an 18px radius, drawn as cubics with the circle
/// constant.
const R_BEND: f32 = 18.0;
const KAPPA: f32 = 0.552_284_8;

/// One step of a contour, as in SVG path data.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Seg {
    Move(f32, f32),
    Line(f32, f32),
    /// A circular arc of radius `r` to `to`; `sweep` is SVG's sweep flag
    /// (clockwise in y-down coordinates).
    Arc {
        r: f32,
        sweep: bool,
        to: (f32, f32),
    },
    /// A quadratic Bézier (SVG `Q`).
    Quad {
        ctrl: (f32, f32),
        to: (f32, f32),
    },
    /// A cubic Bézier (SVG `C`).
    Cubic {
        c1: (f32, f32),
        c2: (f32, f32),
        to: (f32, f32),
    },
    Close,
}

impl Seg {
    /// The point the step ends at (`None` for Close).
    pub fn end(&self) -> Option<(f32, f32)> {
        match *self {
            Seg::Move(x, y) | Seg::Line(x, y) => Some((x, y)),
            Seg::Arc { to, .. } | Seg::Quad { to, .. } | Seg::Cubic { to, .. } => Some(to),
            Seg::Close => None,
        }
    }
}

/// `path` with its round corners square.
pub fn squared(path: &[Seg]) -> Vec<Seg> {
    let mut from = (0.0, 0.0);
    let mut out = Vec::with_capacity(path.len());
    for seg in path {
        let corner = match *seg {
            // A quarter circle leaves along x or along y.
            Seg::Arc { sweep, to, .. } => {
                let along_x = ((to.0 - from.0) * (to.1 - from.1) > 0.0) == sweep;
                let corner = match along_x {
                    true => (to.0, from.1),
                    false => (from.0, to.1),
                };
                Some((corner, to))
            }
            Seg::Quad { ctrl, to } => Some((ctrl, to)),
            _ => None,
        };
        match corner {
            Some((c, to)) => out.extend([Seg::Line(c.0, c.1), Seg::Line(to.0, to.1)]),
            None => out.push(*seg),
        }
        from = seg.end().unwrap_or(from);
    }
    out
}

/// The tab's horizontal extent and its far edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TabSpec {
    pub x0: f32,
    pub x1: f32,
    pub y: f32,
}

/// `outlinePath`: a panel spanning `x0..x1` between its parent-facing edge
/// `yp` and far edge `yf`, with a tab reaching to `tab.y`. `below` is a
/// panel under its parent tile (the tab rises); otherwise the panel sits
/// above it and the tab hangs down. A tab within `R_PANEL + R_FILLET` of a
/// panel side runs flush with it.
pub fn outline_path(x0: f32, x1: f32, yp: f32, yf: f32, below: bool, tab: TabSpec) -> Vec<Seg> {
    outline_path_with(x0, x1, yp, yf, below, tab, None)
}

/// [`outline_path`] whose tab's far edge is `tab_top(rt)` (a stacked
/// label's ribbon neck) instead of a line: given the tab's corner radius,
/// it must end at `(tab.x1 - rt, tab.y)`.
fn outline_path_with(
    x0: f32,
    x1: f32,
    yp: f32,
    yf: f32,
    below: bool,
    tab: TabSpec,
    tab_top: Option<&dyn Fn(f32) -> Vec<Seg>>,
) -> Vec<Seg> {
    let d = if below { 1.0 } else { -1.0 };
    let rp = R_PANEL
        .min((yf - yp).abs() / 2.0)
        .min((x1 - x0).abs() / 2.0);
    let rt = R_TAB
        .min((yp - tab.y).abs() / 2.0)
        .min((tab.x1 - tab.x0).abs() / 2.0);
    let rf = R_FILLET;
    // Sweep flags are written for a panel below; above mirrors them.
    let sweep = |v: bool| if below { v } else { !v };
    let arc = |r: f32, v: bool, x: f32, y: f32| Seg::Arc {
        r,
        sweep: sweep(v),
        to: (x, y),
    };
    let flush_left = tab.x0 - x0 < rp + rf;
    let flush_right = x1 - tab.x1 < rp + rf;
    let tx0 = if flush_left { x0 } else { tab.x0 };
    let tx1 = if flush_right { x1 } else { tab.x1 };
    let ty = tab.y;
    let mut path = Vec::with_capacity(20);
    if flush_left {
        path.push(Seg::Move(x0, yp));
    } else {
        path.extend([
            Seg::Move(x0, yp + d * rp),
            arc(rp, true, x0 + rp, yp),
            Seg::Line(tx0 - rf, yp),
            arc(rf, false, tx0, yp - d * rf),
        ]);
    }
    path.extend([Seg::Line(tx0, ty + d * rt), arc(rt, true, tx0 + rt, ty)]);
    match tab_top {
        Some(top) => path.extend(top(rt)),
        None => path.push(Seg::Line(tx1 - rt, ty)),
    }
    path.push(arc(rt, true, tx1, ty + d * rt));
    if flush_right {
        path.push(Seg::Line(x1, yp));
    } else {
        path.extend([
            Seg::Line(tx1, yp - d * rf),
            arc(rf, false, tx1 + rf, yp),
            Seg::Line(x1 - rp, yp),
            arc(rp, true, x1, yp + d * rp),
        ]);
    }
    path.extend([
        Seg::Line(x1, yf - d * rp),
        arc(rp, true, x1 - rp, yf),
        Seg::Line(x0 + rp, yf),
        arc(rp, true, x0, yf - d * rp),
        Seg::Close,
    ]);
    path
}

/// `accentFade`: the accent fades into the hairline over at most 64px, or
/// 60% of a short panel.
pub fn accent_fade(panel_height: f32) -> f32 {
    (0.6 * panel_height.max(0.0)).min(64.0)
}

/// Where a stacked panel's ribbon runs: from the parent's bottom edge at
/// `sx` to the label's top edge at `ex`, down `channel`.
#[derive(Debug, Clone, PartialEq)]
pub struct RibbonRoute {
    pub sx: f32,
    pub sy: f32,
    pub ex: f32,
    pub ey: f32,
    pub channel: f32,
    /// Intervening panels and labels (for the bend heights).
    pub obstacles: Vec<Rect>,
}

/// A point on a ribbon with its tangent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sample {
    pub x: f32,
    pub y: f32,
    pub dx: f32,
    pub dy: f32,
}

/// A ribbon's centre line and its two edges.
#[derive(Debug, Clone, PartialEq)]
pub struct RibbonGeometry {
    /// The centre line: straight runs and cubic bends (the hover stroke).
    pub path: Vec<Seg>,
    /// The centre line sampled, bends at 32 steps (for hit tests).
    pub centre: Vec<Sample>,
    /// Edge samples offset by the ribbon's half-width, parent to label.
    pub left: Vec<Sample>,
    pub right: Vec<Sample>,
}

struct RibbonBuilder {
    path: Vec<Seg>,
    samples: Vec<Sample>,
    at: (f32, f32),
}

impl RibbonBuilder {
    fn line(&mut self, x: f32, y: f32) {
        if (x, y) == self.at {
            return;
        }
        self.path.push(Seg::Line(x, y));
        self.samples.push(Sample {
            x,
            y,
            dx: x - self.at.0,
            dy: y - self.at.1,
        });
        self.at = (x, y);
    }

    fn curve(&mut self, c1: (f32, f32), c2: (f32, f32), to: (f32, f32)) {
        let from = self.at;
        self.path.push(Seg::Cubic { c1, c2, to });
        for i in 1..=32 {
            let t = i as f32 / 32.0;
            let u = 1.0 - t;
            let bez = |a: f32, b: f32, c: f32, d: f32| {
                u * u * u * a + 3.0 * u * u * t * b + 3.0 * u * t * t * c + t * t * t * d
            };
            let tangent = |a: f32, b: f32, c: f32, d: f32| {
                3.0 * u * u * (b - a) + 6.0 * u * t * (c - b) + 3.0 * t * t * (d - c)
            };
            self.samples.push(Sample {
                x: bez(from.0, c1.0, c2.0, to.0),
                y: bez(from.1, c1.1, c2.1, to.1),
                dx: tangent(from.0, c1.0, c2.0, to.0),
                dy: tangent(from.1, c1.1, c2.1, to.1),
            });
        }
        self.at = to;
    }

    /// Across to `x` between `y0` and `y1`: an S-curve for a short shift,
    /// else two 18px bends joined by a straight run at the middle.
    fn shift(&mut self, x: f32, y0: f32, y1: f32) {
        let (x0, dx, mid) = (self.at.0, x - self.at.0, (y0 + y1) / 2.0);
        self.line(x0, y0);
        if dx.abs() < 2.0 * R_BEND {
            self.curve((x0, mid), (x, mid), (x, y1));
        } else {
            let sign = dx.signum();
            let (r, k) = (R_BEND, KAPPA);
            self.line(x0, mid - r);
            self.curve(
                (x0, mid - r + k * r),
                (x0 + sign * (r - k * r), mid),
                (x0 + sign * r, mid),
            );
            self.line(x - sign * r, mid);
            self.curve(
                (x - sign * (r - k * r), mid),
                (x, mid + r - k * r),
                (x, mid + r),
            );
            self.line(x, y1);
        }
    }
}

/// `ribbonGeometry`: down from the parent, across to the channel in the
/// gap before the first intervening band, down the channel, across to the
/// label after the last one. Analytic tangents give parallel edges.
pub fn ribbon_geometry(route: &RibbonRoute) -> RibbonGeometry {
    let RibbonRoute {
        sx,
        sy,
        ex,
        ey,
        channel,
        ref obstacles,
    } = *route;
    let mut b = RibbonBuilder {
        path: vec![Seg::Move(sx, sy)],
        samples: vec![Sample {
            x: sx,
            y: sy,
            dx: 0.0,
            dy: 1.0,
        }],
        at: (sx, sy),
    };
    if sx != channel {
        b.shift(channel, sy + 6.0, sy + 66.0);
    }
    if ex != channel {
        let last_bottom = obstacles
            .iter()
            .map(|o| o.y1)
            .reduce(f32::max)
            .unwrap_or(sy);
        let (from, to) = (b.at.1.max(last_bottom + 10.0).max(ey - 66.0), ey - 6.0);
        b.shift(ex, from, to);
    }
    b.line(ex, ey);
    let samples = b.samples;
    let edge = |sign: f32| -> Vec<Sample> {
        samples
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let (mut dx, mut dy) = (s.dx, s.dy);
                // A collapsed bend can have a zero derivative: carry its
                // incoming tangent.
                if dx.hypot(dy) == 0.0 {
                    let q = samples[..i]
                        .iter()
                        .rev()
                        .find(|q| q.dx.hypot(q.dy) != 0.0)
                        .unwrap_or(&samples[0]);
                    (dx, dy) = (q.dx, q.dy);
                }
                let len = match dx.hypot(dy) {
                    l if l > 0.0 => l,
                    _ => 1.0,
                };
                Sample {
                    x: s.x + sign * RIBBON_HALF * dy / len,
                    y: s.y - sign * RIBBON_HALF * dx / len,
                    dx: dx / len,
                    dy: dy / len,
                }
            })
            .collect()
    };
    RibbonGeometry {
        path: b.path,
        left: edge(-1.0),
        right: edge(1.0),
        centre: samples,
    }
}

/// Whether `(x, y)` lies within `half` of the ribbon's centre line,
/// between the parent's edge and the label's (its ends are cut square, as
/// the WebView's butt-capped hit stroke).
pub fn ribbon_hit(geometry: &RibbonGeometry, x: f32, y: f32, half: f32) -> bool {
    let c = &geometry.centre;
    let (Some(first), Some(last)) = (c.first(), c.last()) else {
        return false;
    };
    if y < first.y || y > last.y {
        return false;
    }
    let near = |a: &Sample, b: &Sample| {
        let (vx, vy) = (b.x - a.x, b.y - a.y);
        let len2 = vx * vx + vy * vy;
        let t = if len2 > 0.0 {
            (((x - a.x) * vx + (y - a.y) * vy) / len2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        (x - (a.x + t * vx)).hypot(y - (a.y + t * vy)) <= half
    };
    c.len() == 1 && near(first, first) || c.windows(2).any(|w| near(&w[0], &w[1]))
}

/// The region within `reach` of the ribbon's centre line (each straight run
/// or bend's box, grown), between the parent's edge and the label's, minus
/// `covered` (the tiles, panels and labels that sit over it): a temporary
/// stacked panel's way from its tile (`outline-channel-hit`, a 64px stroke
/// under the tiles and panels).
pub fn ribbon_corridor(geometry: &RibbonGeometry, reach: f32, covered: &[Rect]) -> Vec<Rect> {
    let c = &geometry.centre;
    let (Some(first), Some(last)) = (c.first(), c.last()) else {
        return Vec::new();
    };
    let (top, bottom) = (first.y, last.y);
    let mut at = (first.x, first.y);
    let mut runs = Vec::new();
    for seg in &geometry.path {
        let mut xs = vec![at.0];
        let mut ys = vec![at.1];
        match *seg {
            Seg::Cubic { c1, c2, .. } => {
                xs.extend([c1.0, c2.0]);
                ys.extend([c1.1, c2.1]);
            }
            Seg::Quad { ctrl, .. } => {
                xs.push(ctrl.0);
                ys.push(ctrl.1);
            }
            _ => {}
        }
        let Some(end) = seg.end() else { continue };
        xs.push(end.0);
        ys.push(end.1);
        at = end;
        if matches!(seg, Seg::Move(..)) {
            continue;
        }
        let min = |v: &[f32]| v.iter().copied().fold(f32::INFINITY, f32::min);
        let max = |v: &[f32]| v.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let run = Rect {
            x0: min(&xs) - reach,
            x1: max(&xs) + reach,
            y0: (min(&ys) - reach).max(top),
            y1: (max(&ys) + reach).min(bottom),
        };
        if run.y1 > run.y0 {
            runs.push(run);
        }
    }
    covered.iter().fold(runs, |rects, hole| {
        rects.iter().flat_map(|r| subtract(r, hole)).collect()
    })
}

/// `r` minus `hole`: up to four rectangles (above, below, left, right).
pub fn subtract(r: &Rect, hole: &Rect) -> Vec<Rect> {
    let (x0, x1) = (r.x0.max(hole.x0), r.x1.min(hole.x1));
    let (y0, y1) = (r.y0.max(hole.y0), r.y1.min(hole.y1));
    if x0 >= x1 || y0 >= y1 {
        return vec![*r];
    }
    [
        Rect { y1: y0, ..*r },
        Rect { y0: y1, ..*r },
        Rect {
            x1: x0,
            y0,
            y1,
            ..*r
        },
        Rect {
            x0: x1,
            y0,
            y1,
            ..*r
        },
    ]
    .into_iter()
    .filter(|q| q.x1 > q.x0 && q.y1 > q.y0)
    .collect()
}

/// `ribbonNeck`: replaces a stacked label's top edge. Up the ribbon's left
/// edge from the label (6px concave fillets at both mouths), round the
/// parent's highlight (a tab of radius `R_TAB` over the parent tile), and
/// down the right edge back to the label's top edge, ending at
/// `(label_right - rt, ey)`.
fn ribbon_neck(
    route: &RibbonRoute,
    geometry: &RibbonGeometry,
    parent: Rect,
    label_right: f32,
    rt: f32,
) -> Vec<Seg> {
    let (sx, sy, ex, ey) = (route.sx, route.sy, route.ex, route.ey);
    let rf = R_FILLET;
    let rh = R_TAB
        .min((sy - parent.y0) / 2.0)
        .min((parent.x1 - parent.x0) / 2.0);
    let points = |xs: &[Sample], out: &mut Vec<Seg>| {
        for (i, q) in xs.iter().enumerate() {
            if i == 0 {
                out.push(Seg::Line(q.x, q.y));
                continue;
            }
            let p = xs[i - 1];
            let h = (q.x - p.x).hypot(q.y - p.y) / 3.0;
            out.push(Seg::Cubic {
                c1: (p.x + p.dx * h, p.y + p.dy * h),
                c2: (q.x - q.dx * h, q.y - q.dy * h),
                to: (q.x, q.y),
            });
        }
    };
    let inner = |v: &[Sample]| -> Vec<Sample> {
        if v.len() > 2 {
            v[1..v.len() - 1].to_vec()
        } else {
            Vec::new()
        }
    };
    let left: Vec<Sample> = inner(&geometry.left)
        .into_iter()
        .rev()
        .map(|q| Sample {
            dx: -q.dx,
            dy: -q.dy,
            ..q
        })
        .collect();
    let right = inner(&geometry.right);
    let (a, b, top, h) = (parent.x0, parent.x1, parent.y0, RIBBON_HALF);
    let arc = |x: f32, y: f32| Seg::Arc {
        r: rh,
        sweep: true,
        to: (x, y),
    };
    let mut out = vec![
        Seg::Line(ex - h - rf, ey),
        Seg::Quad {
            ctrl: (ex - h, ey),
            to: (ex - h, ey - rf),
        },
    ];
    points(&left, &mut out);
    out.extend([
        Seg::Line(sx - h, sy + rf),
        Seg::Quad {
            ctrl: (sx - h, sy),
            to: (sx - h - rf, sy),
        },
        Seg::Line(a + rh, sy),
        arc(a, sy - rh),
        Seg::Line(a, top + rh),
        arc(a + rh, top),
        Seg::Line(b - rh, top),
        arc(b, top + rh),
        Seg::Line(b, sy - rh),
        arc(b - rh, sy),
        Seg::Line(sx + h + rf, sy),
        Seg::Quad {
            ctrl: (sx + h, sy),
            to: (sx + h, sy + rf),
        },
    ]);
    points(&right, &mut out);
    out.extend([
        Seg::Line(ex + h, ey - rf),
        Seg::Quad {
            ctrl: (ex + h, ey),
            to: (ex + h + rf, ey),
        },
        Seg::Line(label_right - rt, ey),
    ]);
    out
}

/// A stop of the accent's vertical gradient: group-local y and opacity.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AccentStop {
    pub y: f32,
    pub opacity: f32,
}

/// A panel's contour and its accent.
#[derive(Debug, Clone, PartialEq)]
pub struct Outline {
    pub path: Vec<Seg>,
    /// The accent's stops, by increasing y: before the first and after the
    /// last the accent keeps their opacity.
    pub accent: Vec<AccentStop>,
    /// The contour's box (a ribbon can leave its panel's x range).
    pub x0: f32,
    pub x1: f32,
    pub top: f32,
    pub bottom: f32,
}

/// A stacked panel's ribbon.
#[derive(Debug, Clone, PartialEq)]
pub struct Ribbon {
    pub route: RibbonRoute,
    pub geometry: RibbonGeometry,
}

/// One panel's outline in its row group (`PanelOutline`).
#[derive(Debug, Clone, PartialEq)]
pub struct PanelOutline {
    pub path: String,
    pub outline: Outline,
    /// A stacked panel's ribbon from its parent tile to its label.
    pub ribbon: Option<Ribbon>,
    /// An attached panel's tab across the band gap, between its parent
    /// tile's row edge and the panel (`groupOutlines`' `bridge`): hovering
    /// it is hovering the panel, and a spring panel (#1242) holds while a
    /// drag crosses it. None for a labelled stacked panel (its ribbon is its
    /// way in) and for no gap.
    pub bridge: Option<Rect>,
}

/// A stacked label's top: its tab rises above the panel.
fn label_top(b: &PanelBox) -> f32 {
    b.top - STACKED_LABEL_HEIGHT
}

/// The panel's and its label's rectangles, group-local.
pub fn panel_rects(b: &PanelBox) -> Vec<Rect> {
    let mut rects = vec![Rect {
        x0: b.x0,
        x1: b.x0 + b.width,
        y0: b.top,
        y1: b.top + b.height,
    }];
    if let Some((x0, width)) = b.label {
        rects.push(Rect {
            x0,
            x1: x0 + width,
            y0: label_top(b),
            y1: b.top,
        });
    }
    rects
}

/// The outline of a panel joined to its parent tile above or below it, or
/// of a stacked panel without a label.
fn attached_outline(b: &PanelBox, m: &RowMetrics, row_top: f32) -> Outline {
    let below = b.side != BandSide::Above;
    let (tx0, tx1) = tab_x(b.col, m);
    let row_bottom = row_top + m.tile_height;
    let (yp, yf, ty) = if below {
        (b.top, b.top + b.height, row_top)
    } else {
        (b.top + b.height, b.top, row_bottom)
    };
    let fade = accent_fade(b.height);
    let solid = AccentStop {
        y: yp,
        opacity: 1.0,
    };
    let accent = if below {
        vec![
            solid,
            AccentStop {
                y: yp + fade,
                opacity: 0.0,
            },
        ]
    } else {
        vec![
            AccentStop {
                y: yp - fade,
                opacity: 0.0,
            },
            solid,
        ]
    };
    Outline {
        path: outline_path(
            b.x0,
            b.x0 + b.width,
            yp,
            yf,
            below,
            TabSpec {
                x0: tx0,
                x1: tx1,
                y: ty,
            },
        ),
        accent,
        x0: b.x0,
        x1: b.x0 + b.width,
        top: ty.min(yf),
        bottom: ty.max(yf),
    }
}

/// `groupOutlines`: every panel outline in a row group, in render order.
/// Attached panels join their parent tile's tab; a stacked panel's label
/// tab joins the parent's highlight through a ribbon routed round the
/// below band and earlier stacked panels.
pub fn group_outlines(g: &GroupGeometry, m: &RowMetrics) -> Vec<PanelOutline> {
    let row_top = g.row_top;
    let row_bottom = row_top + m.tile_height;
    g.boxes
        .iter()
        .enumerate()
        .map(|(index, b)| {
            let Some((lx0, lw)) = b.label.filter(|_| b.side == BandSide::Stacked) else {
                return PanelOutline {
                    path: b.path.clone(),
                    outline: attached_outline(b, m, row_top),
                    ribbon: None,
                    bridge: attached_bridge(b, m, row_top),
                };
            };
            let tab = tab_x(b.col, m);
            let label = (lx0, lx0 + lw);
            let ey = label_top(b);
            // Intervening: the below band and earlier stacked bands (boxes
            // come in render order).
            let obstacles: Vec<Rect> = g.boxes[..index]
                .iter()
                .filter(|o| o.side != BandSide::Above)
                .flat_map(panel_rects)
                .collect();
            let xs: Vec<(f32, f32)> = obstacles.iter().map(|o| (o.x0, o.x1)).collect();
            let channel = ribbon_channel(tab, label, &xs, m.width);
            let route = RibbonRoute {
                sx: channel.sx,
                sy: row_bottom,
                ex: channel.ex,
                ey,
                channel: channel.channel,
                obstacles,
            };
            let geometry = ribbon_geometry(&route);
            let parent = Rect {
                x0: tab.0,
                x1: tab.1,
                y0: row_top,
                y1: row_bottom,
            };
            let neck = |rt: f32| ribbon_neck(&route, &geometry, parent, label.1, rt);
            let path = outline_path_with(
                b.x0,
                b.x0 + b.width,
                b.top,
                b.top + b.height,
                true,
                TabSpec {
                    x0: label.0,
                    x1: label.1,
                    y: ey,
                },
                Some(&neck),
            );
            // Accent on the parent highlight and the label, fading out
            // along the ribbon.
            let fade = accent_fade(b.height);
            let mid = (route.sy + route.ey) / 2.0;
            let stop = |y: f32, opacity: f32| AccentStop { y, opacity };
            let accent = vec![
                stop(row_top, 1.0),
                stop((route.sy + 64.0).min(mid), 0.0),
                stop((route.ey - 64.0).max(mid), 0.0),
                stop(route.ey, 1.0),
                stop(b.top, 1.0),
                stop(b.top + fade, 0.0),
            ];
            let xs = path
                .iter()
                .filter_map(Seg::end)
                .map(|p| p.0)
                .chain([b.x0, b.x0 + b.width]);
            let (x0, x1) = xs.fold((f32::INFINITY, f32::NEG_INFINITY), |(a, z), x| {
                (a.min(x), z.max(x))
            });
            PanelOutline {
                path: b.path.clone(),
                outline: Outline {
                    path,
                    accent,
                    x0,
                    x1,
                    top: row_top,
                    bottom: b.top + b.height,
                },
                ribbon: Some(Ribbon { route, geometry }),
                bridge: None,
            }
        })
        .collect()
}

/// The tab's own column between the parent tile's row edge and an
/// attached panel, or None when they touch or the tab has no width.
fn attached_bridge(b: &PanelBox, m: &RowMetrics, row_top: f32) -> Option<Rect> {
    let (tx0, tx1) = tab_x(b.col, m);
    let (yp, near) = if b.side == BandSide::Above {
        (b.top + b.height, row_top)
    } else {
        (b.top, row_top + m.tile_height)
    };
    ((yp - near).abs() > 0.0 && tx1 > tx0).then(|| Rect {
        x0: tx0,
        x1: tx1,
        y0: yp.min(near),
        y1: yp.max(near),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn points(path: &[Seg]) -> Vec<(f32, f32)> {
        path.iter().filter_map(Seg::end).collect()
    }

    fn tab(x0: f32, x1: f32, y: f32) -> TabSpec {
        TabSpec { x0, x1, y }
    }

    #[test]
    fn a_panel_below_rises_into_a_tab_with_fillets_and_closes() {
        // Panel 0..400 from y 120 to 300; the tab over 100..180 up to y 0.
        let path = outline_path(0.0, 400.0, 120.0, 300.0, true, tab(100.0, 180.0, 0.0));
        assert_eq!(path.first(), Some(&Seg::Move(0.0, 130.0)));
        assert_eq!(path.last(), Some(&Seg::Close));
        let pts = points(&path);
        // The tab reaches its far edge with rounded corners.
        assert!(pts.contains(&(108.0, 0.0)) && pts.contains(&(172.0, 0.0)));
        // Fillets meet the panel edge 6px out from the tab's sides.
        assert!(pts.contains(&(94.0, 120.0)) && pts.contains(&(186.0, 120.0)));
        // Every point lies within the contour's box.
        assert!(pts
            .iter()
            .all(|&(x, y)| (0.0..=400.0).contains(&x) && (0.0..=300.0).contains(&y)));
        // Fillets bend the other way from the corners.
        let sweeps: Vec<bool> = path
            .iter()
            .filter_map(|s| match s {
                Seg::Arc { r, sweep, .. } if *r == R_FILLET => Some(*sweep),
                _ => None,
            })
            .collect();
        assert_eq!(sweeps, [false, false]);
    }

    #[test]
    fn a_panel_above_mirrors_the_contour() {
        let below = outline_path(0.0, 400.0, 120.0, 300.0, true, tab(100.0, 180.0, 0.0));
        let above = outline_path(0.0, 400.0, 180.0, 0.0, false, tab(100.0, 180.0, 300.0));
        let mirror = |p: &[Seg]| -> Vec<(f32, f32)> {
            points(p).into_iter().map(|(x, y)| (x, 300.0 - y)).collect()
        };
        assert_eq!(points(&above), mirror(&below));
        for (a, b) in above.iter().zip(&below) {
            if let (Seg::Arc { sweep: sa, .. }, Seg::Arc { sweep: sb, .. }) = (a, b) {
                assert_ne!(sa, sb, "mirrored arcs turn the other way");
            }
        }
    }

    #[test]
    fn a_tab_near_a_side_runs_flush_with_it() {
        let path = outline_path(0.0, 400.0, 120.0, 300.0, true, tab(10.0, 90.0, 0.0));
        assert_eq!(path.first(), Some(&Seg::Move(0.0, 120.0)), "flush left");
        assert!(points(&path).contains(&(0.0, 8.0)), "straight up the side");
        let right = outline_path(0.0, 400.0, 120.0, 300.0, true, tab(310.0, 395.0, 0.0));
        assert!(points(&right).contains(&(400.0, 120.0)), "flush right");
    }

    /// Squared, a contour keeps its extent and turns only at right angles.
    #[test]
    fn a_squared_contour_has_no_curve_and_no_slant() {
        for below in [true, false] {
            let t = if below {
                tab(40.0, 90.0, 0.0)
            } else {
                tab(40.0, 90.0, 120.0)
            };
            let path = outline_path(0.0, 200.0, 30.0, 100.0, below, t);
            let extent = |path: &[Seg]| {
                path.iter()
                    .filter_map(Seg::end)
                    .fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |e, (x, y)| {
                        [e[0].min(x), e[1].min(y), e[2].max(x), e[3].max(y)]
                    })
            };
            let square = squared(&path);
            assert_eq!(extent(&square), extent(&path));
            let ends: Vec<_> = square.iter().filter_map(Seg::end).collect();
            for w in ends.windows(2) {
                assert!(
                    (w[0].0 - w[1].0).abs() < 1e-3 || (w[0].1 - w[1].1).abs() < 1e-3,
                    "below {below}: {w:?} slants"
                );
            }
            assert!(!square
                .iter()
                .any(|s| matches!(s, Seg::Arc { .. } | Seg::Quad { .. } | Seg::Cubic { .. })));
        }
    }

    #[test]
    fn radii_shrink_for_tiny_panels_and_tabs() {
        let path = outline_path(0.0, 12.0, 4.0, 10.0, true, tab(3.0, 9.0, 0.0));
        for s in &path {
            if let Seg::Arc { r, .. } = s {
                assert!(*r <= R_PANEL && r.is_finite() && *r >= 0.0, "{r}");
            }
        }
        let rt = path.iter().find_map(|s| match s {
            Seg::Arc { r, to, .. } if to.1 == 0.0 => Some(*r),
            _ => None,
        });
        assert_eq!(rt, Some(2.0), "the tab's radius fits its 4px height");
    }

    #[test]
    fn the_accent_fades_over_at_most_64px() {
        assert_eq!(accent_fade(400.0), 64.0);
        assert!((accent_fade(50.0) - 30.0).abs() < 1e-4);
        assert_eq!(accent_fade(-5.0), 0.0);
    }

    fn metrics() -> RowMetrics {
        RowMetrics {
            columns: 4,
            width: 400.0,
            gap: 0.0,
            tile_height: 100.0,
        }
    }

    fn panel(side: BandSide) -> PanelBox {
        PanelBox {
            path: "/a".into(),
            side,
            col: 1,
            x0: 0.0,
            width: 400.0,
            top: if side == BandSide::Above { 0.0 } else { 120.0 },
            height: 180.0,
            label: None,
        }
    }

    #[test]
    fn attached_panels_join_their_tile_with_the_accent_at_the_panel_edge() {
        let below = attached_outline(&panel(BandSide::Below), &metrics(), 0.0);
        assert_eq!((below.top, below.bottom), (0.0, 300.0));
        assert_eq!(
            below.accent,
            [
                AccentStop {
                    y: 120.0,
                    opacity: 1.0
                },
                AccentStop {
                    y: 184.0,
                    opacity: 0.0
                }
            ]
        );
        // The tab is the parent's cell (100..200, inset 2 for a 0 gap).
        assert!(points(&below.path).contains(&(110.0, 0.0)));
        let above = attached_outline(&panel(BandSide::Above), &metrics(), 192.0);
        assert_eq!((above.top, above.bottom), (0.0, 292.0));
        assert_eq!(above.accent[0].y, 180.0 - 64.0);
        assert_eq!(above.accent[1].y, 180.0);
        let unlabelled = attached_outline(&panel(BandSide::Stacked), &metrics(), 0.0);
        assert_eq!(unlabelled.path, below.path, "joins like a panel below");
    }

    /// `groupOutlines`' bridge: the tab's column (cell 100..200 inset 2)
    /// across the gap between the row and the panel, below or above; none
    /// with no gap, and none for a labelled stacked panel.
    #[test]
    fn a_bridge_spans_only_the_tab_column_across_the_band_gap() {
        let group = |boxes: Vec<PanelBox>, row_top: f32| GroupGeometry {
            height: 400.0,
            row_top,
            boxes,
        };
        let bridge = |g: &GroupGeometry| group_outlines(g, &metrics())[0].bridge;
        let rect = |x0, x1, y0, y1| Some(Rect { x0, x1, y0, y1 });
        assert_eq!(
            bridge(&group(vec![panel(BandSide::Below)], 0.0)),
            rect(102.0, 198.0, 100.0, 120.0)
        );
        assert_eq!(
            bridge(&group(vec![panel(BandSide::Above)], 192.0)),
            rect(102.0, 198.0, 180.0, 192.0)
        );
        let touching = PanelBox {
            top: 100.0,
            ..panel(BandSide::Below)
        };
        assert_eq!(bridge(&group(vec![touching], 0.0)), None);
        let stacked = PanelBox {
            label: Some((100.0, 240.0)),
            top: 200.0,
            ..panel(BandSide::Stacked)
        };
        assert_eq!(bridge(&group(vec![stacked], 0.0)), None);
    }

    fn route(sx: f32, ex: f32, channel: f32, obstacles: Vec<Rect>) -> RibbonRoute {
        RibbonRoute {
            sx,
            sy: 129.0,
            ex,
            ey: 600.0,
            channel,
            obstacles,
        }
    }

    #[test]
    fn a_ribbon_with_a_free_channel_under_its_parent_runs_straight_down() {
        let g = ribbon_geometry(&route(396.0, 396.0, 396.0, vec![]));
        assert_eq!(g.path, [Seg::Move(396.0, 129.0), Seg::Line(396.0, 600.0)]);
        assert!(ribbon_hit(&g, 400.0, 300.0, 7.0));
        assert!(!ribbon_hit(&g, 404.0, 300.0, 3.0));
        assert!(!ribbon_hit(&g, 396.0, 120.0, 7.0), "cut square at the tile");
        assert!(!ribbon_hit(&g, 396.0, 605.0, 7.0), "and at the label");
    }

    #[test]
    fn a_bending_ribbon_turns_above_the_first_obstacle_with_parallel_edges() {
        let obstacle = Rect {
            x0: 0.0,
            x1: 441.0,
            y0: 205.0,
            y1: 513.0,
        };
        let g = ribbon_geometry(&route(430.0, 453.0, 453.0, vec![obstacle]));
        let centre = points(&g.path);
        assert_eq!(centre[0], (430.0, 129.0));
        assert_eq!(*centre.last().unwrap(), (453.0, 600.0));
        // The horizontal run happens in the gap above the obstacle.
        let curve_ys = g.path.iter().flat_map(|s| match *s {
            Seg::Cubic { c1, c2, to } => vec![c1.1, c2.1, to.1],
            _ => vec![],
        });
        assert!(curve_ys.into_iter().all(|y| y <= 205.0));
        assert_eq!(g.left.len(), g.right.len());
        assert!(g
            .left
            .iter()
            .chain(&g.right)
            .all(|q| q.x.is_finite() && q.y.is_finite()));
        let (l, r) = (g.left[0], g.right[0]);
        assert!(((l.x - r.x).hypot(l.y - r.y) - 2.0 * RIBBON_HALF).abs() < 1e-4);
        // The channel past the obstacle is on the ribbon; the obstacle is not.
        assert!(ribbon_hit(&g, 453.0, 400.0, 7.0));
        assert!(!ribbon_hit(&g, 430.0, 400.0, 7.0));
    }

    #[test]
    fn long_runs_bend_at_18px() {
        let obstacle = |y0: f32| Rect {
            x0: 0.0,
            x1: 580.0,
            y0,
            y1: 300.0,
        };
        let long = RibbonRoute {
            sy: 0.0,
            ey: 400.0,
            ..route(100.0, 600.0, 600.0, vec![obstacle(80.0)])
        };
        let g = ribbon_geometry(&long);
        assert_eq!(
            g.path
                .iter()
                .filter(|s| matches!(s, Seg::Cubic { .. }))
                .count(),
            2
        );
    }

    #[test]
    fn a_corridor_leaves_out_what_covers_it_and_ends_at_the_tile_and_label() {
        let g = ribbon_geometry(&route(396.0, 396.0, 396.0, vec![]));
        assert_eq!(
            ribbon_corridor(&g, 32.0, &[]),
            [Rect {
                x0: 364.0,
                x1: 428.0,
                y0: 129.0,
                y1: 600.0
            }]
        );
        // A panel covering the corridor's left half from y 200 to 300.
        let hole = Rect {
            x0: 300.0,
            x1: 380.0,
            y0: 200.0,
            y1: 300.0,
        };
        let parts = ribbon_corridor(&g, 32.0, &[hole]);
        let inside = |x: f32, y: f32| {
            parts
                .iter()
                .any(|r| x >= r.x0 && x < r.x1 && y >= r.y0 && y < r.y1)
        };
        assert!(!inside(370.0, 250.0), "the panel takes its own point");
        assert!(inside(390.0, 250.0) && inside(370.0, 150.0) && inside(370.0, 350.0));
        assert_eq!(subtract(&parts[0], &parts[0]), []);
        assert!(ribbon_corridor(
            &RibbonGeometry {
                path: vec![],
                centre: vec![],
                left: vec![],
                right: vec![]
            },
            32.0,
            &[]
        )
        .is_empty());
    }

    /// `tile-panel-outline.test.ts` `groupOutlines` on the WebView's
    /// fixture (Career, Personal, Inbox, AI Draft Archive, Codex at 7
    /// medium columns): Codex is stacked and its ribbon bends between
    /// Career's and Personal's panels.
    fn mock_group() -> (GroupGeometry, RowMetrics) {
        use super::super::tile_panels::{build_model, PanelSource, TileInput};
        let counts = [
            ("AI Draft Archive", 0, 11),
            ("Archive", 1, 50),
            ("Career", 2, 9),
            ("Codex", 3, 14),
            ("Inbox", 4, 6),
            ("Personal", 5, 23),
        ];
        let mut next = 100;
        let sources: Vec<PanelSource> =
            ["Career", "Personal", "Inbox", "AI Draft Archive", "Codex"]
                .iter()
                .map(|name| {
                    let &(_, index, count) = counts.iter().find(|c| c.0 == *name).unwrap();
                    next += count;
                    PanelSource {
                        path: format!("/r/{name}"),
                        index,
                        entries: (next - count..next).collect(),
                        message: None,
                    }
                })
                .collect();
        let m = build_model(
            (0..55).collect(),
            &sources,
            TileInput {
                columns: 7,
                width: 792.0,
                gap: 6.0,
                tile_height: 129.0,
                viewport_height: 1000.0,
            },
            &Default::default(),
            &Default::default(),
        );
        (m.geometry[0].clone(), m.metrics)
    }

    fn bbox(path: &[Seg]) -> (f32, f32, f32, f32) {
        points(path).iter().fold(
            (
                f32::INFINITY,
                f32::NEG_INFINITY,
                f32::INFINITY,
                f32::NEG_INFINITY,
            ),
            |(x0, x1, y0, y1), &(x, y)| (x0.min(x), x1.max(x), y0.min(y), y1.max(y)),
        )
    }

    #[test]
    fn only_the_stacked_panel_has_a_ribbon_from_its_parent_to_its_label() {
        let (g, m) = mock_group();
        let outlines = group_outlines(&g, &m);
        let paths: Vec<&str> = outlines.iter().map(|o| o.path.as_str()).collect();
        let boxes: Vec<&str> = g.boxes.iter().map(|b| b.path.as_str()).collect();
        assert_eq!(paths, boxes);
        let ribboned: Vec<&str> = outlines
            .iter()
            .filter(|o| o.ribbon.is_some())
            .map(|o| o.path.as_str())
            .collect();
        assert_eq!(ribboned, ["/r/Codex"]);
        let codex = outlines.iter().find(|o| o.path == "/r/Codex").unwrap();
        let b = g.boxes.iter().find(|b| b.path == "/r/Codex").unwrap();
        let ribbon = codex.ribbon.as_ref().unwrap();
        let centre = points(&ribbon.geometry.path);
        assert_eq!(centre[0].1, g.row_top + 129.0, "leaves the parent's bottom");
        assert_eq!(
            centre.last().unwrap().1,
            b.top - crate::domain::tile_panels::STACKED_LABEL_HEIGHT,
            "enters the label"
        );
        // It leaves inside Codex's tab and enters inside its label.
        let (tx0, tx1) = tab_x(3, &m);
        assert!(centre[0].0 >= tx0 + 20.0 && centre[0].0 <= tx1 - 20.0);
        let (lx0, lw) = b.label.unwrap();
        let end = centre.last().unwrap().0;
        assert!(end >= lx0 + 20.0 && end <= lx0 + lw - 20.0);
        // Its channel runs clear of the panels between.
        let channel = ribbon.route.channel;
        for o in &ribbon.route.obstacles {
            assert!(
                channel <= o.x0 - 12.0 || channel >= o.x1 + 12.0,
                "{channel} {o:?}"
            );
        }
        // The joined contour covers the parent highlight, the ribbon and the
        // panel, and closes.
        let (_, _, y0, y1) = bbox(&codex.outline.path);
        assert_eq!((y0, y1), (g.row_top, b.top + b.height));
        assert_eq!((codex.outline.top, codex.outline.bottom), (y0, y1));
        assert_eq!(codex.outline.path.last(), Some(&Seg::Close));
        // The parent highlight wraps the tile's sides.
        let pts = points(&codex.outline.path);
        assert!(pts.contains(&(tx0, g.row_top + R_TAB)) && pts.contains(&(tx1, g.row_top + R_TAB)));
        for o in &outlines {
            assert!(o
                .outline
                .path
                .iter()
                .all(|s| s.end().is_none_or(|(x, y)| x.is_finite() && y.is_finite())));
        }
    }

    #[test]
    fn accents_point_at_their_parent_with_ordered_stops() {
        let (g, m) = mock_group();
        for (o, b) in group_outlines(&g, &m).iter().zip(&g.boxes) {
            let ys: Vec<f32> = o.outline.accent.iter().map(|s| s.y).collect();
            assert!(ys.windows(2).all(|w| w[0] <= w[1]), "{ys:?}");
            match b.side {
                BandSide::Below => assert_eq!(ys, [b.top, b.top + accent_fade(b.height)]),
                BandSide::Above => assert_eq!(
                    ys,
                    [b.top + b.height - accent_fade(b.height), b.top + b.height]
                ),
                BandSide::Stacked => {
                    let opacities: Vec<f32> = o.outline.accent.iter().map(|s| s.opacity).collect();
                    assert_eq!(opacities, [1.0, 0.0, 0.0, 1.0, 1.0, 0.0]);
                    assert_eq!(ys[0], g.row_top, "solid round the parent");
                }
            }
        }
    }

    #[test]
    fn a_group_without_panels_has_no_outlines() {
        let g = GroupGeometry {
            height: 135.0,
            row_top: 0.0,
            boxes: vec![],
        };
        assert!(group_outlines(&g, &metrics()).is_empty());
    }
}
