//! The tab-and-page outline of an attached Tiles panel (#1241, spec §9.3,
//! `domain/tile-panel-outline.ts`): the open folder's tile and its panel are
//! one contour, the tile a tab rising from the panel's edge with concave
//! fillets where they meet. The accent runs round the tab and fades into
//! the panel's hairline. Pure path geometry in group-local logical pixels;
//! the view strokes and fills it. Stacked panels' ribbons are not ported.

use super::tile_panels::{tab_x, BandSide, PanelBox, RowMetrics, R_PANEL};

/// The tab's corner radius.
pub const R_TAB: f32 = 8.0;
/// The concave fillet where the tab leaves the panel's edge.
pub const R_FILLET: f32 = 6.0;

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
    Close,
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
    path.extend([
        Seg::Line(tx0, ty + d * rt),
        arc(rt, true, tx0 + rt, ty),
        Seg::Line(tx1 - rt, ty),
        arc(rt, true, tx1, ty + d * rt),
    ]);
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

/// An attached panel's contour and where its accent is solid.
#[derive(Debug, Clone, PartialEq)]
pub struct Outline {
    pub path: Vec<Seg>,
    /// The tile row's edge the tab reaches (accent solid from here) and the
    /// panel edge it leaves (still solid), then where the accent is gone.
    pub accent_solid_to: f32,
    pub accent_clear_at: f32,
    /// Top and bottom of the contour.
    pub top: f32,
    pub bottom: f32,
}

/// Whether the panel's surface is its outline's rather than its own box.
pub fn is_outlined(b: &PanelBox) -> bool {
    b.side != BandSide::Stacked || b.label.is_none()
}

/// The outline of a panel joined to its parent tile: one above or below
/// it, or a stacked panel without a label (`groupOutlines`). `None` for a
/// labelled stacked panel, which a ribbon would join (not ported).
pub fn attached_outline(b: &PanelBox, m: &RowMetrics, row_top: f32) -> Option<Outline> {
    if !is_outlined(b) {
        return None;
    }
    let below = b.side != BandSide::Above;
    let (tx0, tx1) = tab_x(b.col, m);
    let row_bottom = row_top + m.tile_height;
    let (yp, yf, ty) = if below {
        (b.top, b.top + b.height, row_top)
    } else {
        (b.top + b.height, b.top, row_bottom)
    };
    let fade = accent_fade(b.height);
    let d = if below { 1.0 } else { -1.0 };
    Some(Outline {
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
        accent_solid_to: yp,
        accent_clear_at: yp + d * fade,
        top: ty.min(yf),
        bottom: ty.max(yf),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn points(path: &[Seg]) -> Vec<(f32, f32)> {
        path.iter()
            .filter_map(|s| match *s {
                Seg::Move(x, y) | Seg::Line(x, y) => Some((x, y)),
                Seg::Arc { to, .. } => Some(to),
                Seg::Close => None,
            })
            .collect()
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
    fn attached_panels_join_their_tile_and_labelled_stacked_ones_do_not() {
        let below = attached_outline(&panel(BandSide::Below), &metrics(), 0.0).unwrap();
        assert_eq!((below.top, below.bottom), (0.0, 300.0));
        assert_eq!(below.accent_solid_to, 120.0);
        assert_eq!(below.accent_clear_at, 184.0);
        // The tab is the parent's cell (100..200, inset 2 for a 0 gap).
        assert!(points(&below.path).contains(&(110.0, 0.0)));
        let above = attached_outline(&panel(BandSide::Above), &metrics(), 192.0).unwrap();
        assert_eq!((above.top, above.bottom), (0.0, 292.0));
        assert_eq!(above.accent_clear_at, 180.0 - 64.0);
        let unlabelled = attached_outline(&panel(BandSide::Stacked), &metrics(), 0.0).unwrap();
        assert_eq!(unlabelled.path, below.path, "joins like a panel below");
        let labelled = PanelBox {
            label: Some((0.0, 80.0)),
            ..panel(BandSide::Stacked)
        };
        assert!(attached_outline(&labelled, &metrics(), 0.0).is_none());
    }
}
