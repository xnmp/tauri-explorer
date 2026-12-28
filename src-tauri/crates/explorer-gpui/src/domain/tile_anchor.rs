//! What a Tiles panel change keeps in view (#1241, spec §14,
//! `domain/tile-panel-motion.ts`): the toggled folder's row (or the
//! dragged grip's, else the first row on screen) stays where it was on
//! screen, an opened panel is revealed, and both hold until the opened
//! folder's listing settles. What still has to move glides there
//! ([`Glide`]). Pure: the view owns the scrolling and the frames.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use super::tile_panels::{BandSide, GroupGeometry, TileModel};

/// A laid-out grid and its top-level tiles' identities (their paths, the
/// WebView's item keys), as an anchor compares two layouts.
#[derive(Debug, Clone, PartialEq)]
pub struct GridSnapshot {
    pub model: TileModel,
    pub keys: Vec<String>,
}

impl GridSnapshot {
    /// The row group holding `path`: its panel's row, else its tile's.
    pub fn group_of(&self, path: &str) -> Option<usize> {
        if let Some(spec) = self.model.panels.get(path) {
            return Some(spec.row);
        }
        let index = self.keys.iter().position(|k| k == path)?;
        Some(index / self.model.metrics.columns.max(1))
    }
}

/// `canAnimate`: whether both lay out the same grid, so that a row of one
/// is the same row of the other.
pub fn same_grid(from: &GridSnapshot, to: &GridSnapshot) -> bool {
    let (a, b) = (&from.model.metrics, &to.model.metrics);
    a.columns == b.columns
        && (a.width - b.width).abs() < 0.5
        && a.gap == b.gap
        && a.tile_height == b.tile_height
        && from.model.geometry.len() == to.model.geometry.len()
        && from.keys == to.keys
}

/// A row kept at its screen position across a geometry change: its canvas
/// top and the scroll offset then.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScrollAnchor {
    pub top: f32,
    pub scroll_top: f32,
}

/// `anchoredScrollTop` (spec §14): the outer scroll offset for an anchored
/// row now at canvas top `row_top`. The scroll follows the row, keeping it
/// where it was on screen, unless that would put `reveal_top` (an opening
/// panel above the row) above the viewport's top: the scroll then stops
/// with that top at the viewport's top, and the row moves down by exactly
/// the shortfall.
pub fn anchored_scroll_top(anchor: ScrollAnchor, row_top: f32, reveal_top: Option<f32>) -> f32 {
    let kept = anchor.scroll_top + row_top - anchor.top;
    match reveal_top {
        Some(top) if top.is_finite() => kept.min(top),
        _ => kept,
    }
}

/// The row a geometry change keeps in place: its group, where it was, and
/// the panel opening with it, whose top the anchor never scrolls past.
#[derive(Debug, Clone, PartialEq)]
pub struct Anchor {
    pub group: usize,
    pub at: ScrollAnchor,
    pub reveal: Option<String>,
}

/// `captureAnchor`: the row to keep fixed in the `shown` geometry, scrolled
/// to `scroll_top`: `group` (the toggled folder's), else the first row on
/// screen (`pad` is the list's top padding).
pub fn capture_anchor(
    shown: &[GroupGeometry],
    group: Option<usize>,
    scroll_top: f32,
    pad: f32,
    tile_height: f32,
    reveal: Option<String>,
) -> Option<Anchor> {
    let tops = super::tile_panels::group_offsets(shown);
    let group = match group {
        Some(g) => g,
        None => {
            let visible = scroll_top - pad;
            shown
                .iter()
                .enumerate()
                .position(|(i, g)| tops[i] + g.row_top + tile_height > visible)?
        }
    };
    let g = shown.get(group)?;
    Some(Anchor {
        group,
        at: ScrollAnchor {
            top: tops[group] + g.row_top,
            scroll_top,
        },
        reveal,
    })
}

/// The canvas top of `path`'s panel in `geometry`, when it opens above its
/// row (`aboveTop`).
pub fn above_top(geometry: &[GroupGeometry], path: &str) -> Option<f32> {
    let tops = super::tile_panels::group_offsets(geometry);
    geometry.iter().enumerate().find_map(|(i, g)| {
        g.boxes
            .iter()
            .find(|b| b.path == path && b.side == BandSide::Above)
            .map(|b| tops[i] + b.top)
    })
}

/// The scroll offset that keeps `anchor`'s row in place in `geometry`
/// (`applyAnchor`), or None when its group is gone.
pub fn anchor_target(anchor: &Anchor, geometry: &[GroupGeometry]) -> Option<f32> {
    let g = geometry.get(anchor.group)?;
    let tops = super::tile_panels::group_offsets(geometry);
    let reveal = anchor
        .reveal
        .as_deref()
        .and_then(|p| above_top(geometry, p));
    Some(anchored_scroll_top(
        anchor.at,
        tops[anchor.group] + g.row_top,
        reveal,
    ))
}

/// `revealRange`: the scroll offset that shows canvas range `top..bottom`
/// in a `view`-tall viewport scrolled to `current`, moving minimally (a
/// range taller than the view shows its top). None when it already shows.
pub fn reveal_target(current: f32, view: f32, top: f32, bottom: f32) -> Option<f32> {
    let target = if top < current || bottom - top > view {
        top
    } else if bottom > current + view {
        bottom - view
    } else {
        current
    };
    ((target - current).abs() >= 0.5).then_some(target)
}

/// `TILE_MOTION_MS`.
pub const GLIDE: Duration = Duration::from_millis(150);

/// Where a layout shows its rows and panels: every row's top on screen and
/// every panel's height.
#[derive(Debug, Clone, PartialEq)]
pub struct Placed {
    rows: Vec<f32>,
    panels: HashMap<String, f32>,
}

impl Placed {
    /// `model` scrolled to `scroll_top`.
    pub fn of(model: &TileModel, scroll_top: f32) -> Self {
        Self {
            rows: (model.geometry.iter().zip(&model.offsets))
                .map(|(g, top)| top + g.row_top - scroll_top)
                .collect(),
            panels: (model.geometry.iter().flat_map(|g| &g.boxes))
                .map(|b| (b.path.clone(), b.height))
                .collect(),
        }
    }
}

/// A layout change's motion (#2508): the new layout and its scroll offset
/// apply at once, and each row is drawn displaced by what it moved on
/// screen, less and less. A panel grows from its row as the rows below
/// uncover it; a closed one is gone, and the rows close up over its place.
#[derive(Debug, Clone, PartialEq)]
pub struct Glide {
    start: Instant,
    /// How far each row was from its new place on screen.
    rows: Vec<f32>,
    /// The panels' heights before (none for one that opens).
    panels: HashMap<String, f32>,
}

impl Glide {
    /// From what was on screen to `to`, or None when no row moves.
    pub fn new(from: Placed, to: &Placed, start: Instant) -> Option<Self> {
        if from.rows.len() != to.rows.len() {
            return None;
        }
        let rows: Vec<f32> = (from.rows.iter().zip(&to.rows))
            .map(|(a, b)| a - b)
            .collect();
        rows.iter().any(|d| d.abs() >= 0.5).then_some(Self {
            start,
            rows,
            panels: from.panels,
        })
    }

    pub fn running(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.start) < GLIDE
    }

    /// `model` as drawn at `now` (ease-out cubic).
    pub fn frame(&self, mut model: TileModel, now: Instant) -> TileModel {
        if self.rows.len() != model.geometry.len() {
            return model;
        }
        let t = now.saturating_duration_since(self.start).as_secs_f32() / GLIDE.as_secs_f32();
        let left = (1.0 - t.clamp(0.0, 1.0)).powi(3);
        for (top, moved) in model.offsets.iter_mut().zip(&self.rows) {
            *top += moved * left;
        }
        for b in model.geometry.iter_mut().flat_map(|g| &mut g.boxes) {
            let before = self.panels.get(&b.path).copied().unwrap_or(0.0);
            let cut = (b.height - before) * left;
            b.height -= cut;
            if b.side == BandSide::Above {
                b.top += cut;
            }
        }
        model
    }
}

/// A user's peek toggle (`explorer.peekChange`, a temporary spring change
/// too).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toggle {
    pub path: String,
    /// Whether its panel is revealed.
    pub reveal: bool,
}

/// The toggle layout changes belong to: an opened folder's listing may
/// arrive after its toggle, so its row and panel are followed until then.
#[derive(Debug, Default)]
pub struct Followed {
    fresh: Option<Toggle>,
    loading: Option<Toggle>,
}

impl Followed {
    pub fn note(&mut self, toggle: Toggle) {
        self.fresh = Some(toggle);
    }

    /// Whether a toggle has no layout change yet.
    pub fn is_fresh(&self) -> bool {
        self.fresh.is_some()
    }

    /// The toggle a layout change belongs to, and whether this is its first
    /// one. The change that finds its listing settled is its last.
    pub fn step(&mut self, loading: impl Fn(&str) -> bool) -> Option<(Toggle, bool)> {
        let fresh = self.fresh.take();
        let first = fresh.is_some();
        let toggle = fresh.or_else(|| self.loading.take())?;
        self.loading = loading(&toggle.path).then(|| toggle.clone());
        Some((toggle, first))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::tile_panels::tests::{mock_model, source};
    use crate::domain::tile_panels::{build_model, PanelBox, TileInput, BAND_GAP};
    use std::collections::HashMap;

    const EPS: f32 = 1e-3;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < EPS
    }

    /// The mock grid with `open` panels, keyed by tile index.
    fn snap(open: &[&str]) -> GridSnapshot {
        let model = mock_model(open, &[]).0;
        let keys = (0..model.top.len()).map(|i| format!("k{i}")).collect();
        GridSnapshot { model, keys }
    }

    fn geometry(open: &[&str]) -> Vec<GroupGeometry> {
        snap(open).model.geometry
    }

    fn box_of<'a>(g: &'a [GroupGeometry], name: &str) -> &'a PanelBox {
        g[0].boxes
            .iter()
            .find(|b| b.path == format!("/r/{name}"))
            .unwrap_or_else(|| panic!("{name} in {g:?}"))
    }

    #[test]
    fn anchors_only_between_layouts_of_the_same_grid() {
        let (a, b) = (snap(&["Career"]), snap(&["Career", "Personal"]));
        assert!(same_grid(&a, &b));
        let other = |input: TileInput| {
            let model = build_model(
                (0..55).collect(),
                &[source("/r/Career", 2, 100..109)],
                input,
                &HashMap::new(),
                &HashMap::new(),
            );
            let keys = (0..model.top.len()).map(|i| format!("k{i}")).collect();
            GridSnapshot { model, keys }
        };
        let input = TileInput {
            columns: 7,
            width: 792.0,
            gap: 6.0,
            tile_height: 129.0,
            viewport_height: 1000.0,
        };
        assert!(same_grid(&other(input), &b), "the fixture's grid");
        let six = other(TileInput {
            columns: 6,
            ..input
        });
        assert!(!same_grid(&six, &b), "another column count");
        let narrow = other(TileInput {
            width: 700.0,
            ..input
        });
        assert!(!same_grid(&narrow, &b), "another width");
        let mut renamed = a.clone();
        renamed.keys[10] = "other".into();
        assert!(!same_grid(&renamed, &b), "other items");
        let mut fewer = a.clone();
        fewer.keys.pop();
        assert!(!same_grid(&fewer, &b), "fewer items");
    }

    /// The row's and the panel's screen tops (from the viewport's top) once
    /// Inbox opens above Career's row, with the row first shown `row_at`
    /// from the top.
    fn on_screen(row_at: f32) -> (f32, f32) {
        let from = geometry(&["Career", "Personal"]);
        let to = geometry(&["Career", "Personal", "Inbox"]);
        let anchor = ScrollAnchor {
            top: from[0].row_top,
            scroll_top: from[0].row_top - row_at,
        };
        let panel = box_of(&to, "Inbox").top;
        let scroll = anchored_scroll_top(anchor, to[0].row_top, Some(panel));
        (to[0].row_top - scroll, panel - scroll)
    }

    #[test]
    fn an_opening_above_panel_keeps_its_row_fixed_while_the_panel_fits() {
        let inbox = box_of(&geometry(&["Career", "Personal", "Inbox"]), "Inbox").height;
        let row_at = inbox + 100.0;
        let (row, panel) = on_screen(row_at);
        assert!(close(row, row_at), "{row} {row_at}");
        assert!(panel >= 0.0);
    }

    #[test]
    fn at_the_top_the_scroll_stops_at_the_panel_and_the_row_moves_down_by_the_shortfall() {
        let from = geometry(&["Career", "Personal"]);
        let to = geometry(&["Career", "Personal", "Inbox"]);
        let row_at = from[0].row_top; // the list at its top
        let (row, panel) = on_screen(row_at);
        assert!(close(panel, 0.0));
        let shortfall = to[0].row_top - box_of(&to, "Inbox").top - row_at;
        assert!(shortfall > 0.0);
        assert!(close(row - row_at, shortfall), "{row} {row_at} {shortfall}");
    }

    #[test]
    fn the_anchor_follows_the_row_alone_without_an_above_panel_or_a_finite_top() {
        let anchor = ScrollAnchor {
            top: 300.0,
            scroll_top: 120.0,
        };
        assert_eq!(anchored_scroll_top(anchor, 520.0, None), 340.0);
        assert_eq!(anchored_scroll_top(anchor, 520.0, Some(f32::NAN)), 340.0);
        assert_eq!(
            anchored_scroll_top(anchor, 520.0, Some(f32::INFINITY)),
            340.0
        );
        assert_eq!(anchored_scroll_top(anchor, 520.0, Some(400.0)), 340.0);
        assert_eq!(anchored_scroll_top(anchor, 520.0, Some(200.0)), 200.0);
    }

    #[test]
    fn the_anchor_keeps_the_toggled_row_else_the_first_one_on_screen() {
        let shown = geometry(&["Career"]);
        let a = capture_anchor(&shown, Some(1), 50.0, 6.0, 129.0, None).unwrap();
        let tops = crate::domain::tile_panels::group_offsets(&shown);
        assert_eq!(a.group, 1);
        assert_eq!(
            a.at,
            ScrollAnchor {
                top: tops[1] + shown[1].row_top,
                scroll_top: 50.0
            }
        );
        // Unnamed: the first row whose tile shows below the scroll.
        let first = capture_anchor(&shown, None, tops[2] + 10.0, 6.0, 129.0, None).unwrap();
        assert_eq!(first.group, 2);
        assert_eq!(
            capture_anchor(&shown, Some(99), 0.0, 6.0, 129.0, None),
            None
        );
        assert_eq!(
            capture_anchor(&shown, None, 1e9, 6.0, 129.0, None),
            None,
            "nothing shown"
        );
        assert_eq!(capture_anchor(&[], None, 0.0, 6.0, 129.0, None), None);
        // Applied to a new layout, the row stays put: the scroll moves by
        // the row's shift.
        let next = geometry(&["Career", "Personal", "Inbox"]);
        let anchor = capture_anchor(&shown, Some(0), 400.0, 6.0, 129.0, None).unwrap();
        let target = anchor_target(&anchor, &next).unwrap();
        assert!(close(target - 400.0, next[0].row_top - shown[0].row_top));
        // Revealing Inbox above stops at its top.
        let reveal = Anchor {
            reveal: Some("/r/Inbox".into()),
            at: ScrollAnchor {
                top: 0.0,
                scroll_top: 0.0,
            },
            ..anchor
        };
        assert_eq!(anchor_target(&reveal, &next), above_top(&next, "/r/Inbox"));
        assert_eq!(above_top(&next, "/r/Career"), None, "a below panel");
        assert_eq!(anchor_target(&Anchor { group: 9, ..reveal }, &next), None);
    }

    #[test]
    fn a_snapshot_finds_a_folders_row_by_panel_or_tile() {
        let s = snap(&["Career"]);
        assert_eq!(s.group_of("/r/Career"), Some(0));
        assert_eq!(s.group_of("k8"), Some(1), "7 columns");
        assert_eq!(s.group_of("missing"), None);
    }

    #[test]
    fn reveal_moves_minimally() {
        assert_eq!(reveal_target(100.0, 500.0, 200.0, 300.0), None, "shown");
        assert_eq!(
            reveal_target(100.0, 500.0, 50.0, 120.0),
            Some(50.0),
            "above"
        );
        assert_eq!(
            reveal_target(100.0, 500.0, 550.0, 700.0),
            Some(200.0),
            "below"
        );
        assert_eq!(
            reveal_target(100.0, 500.0, 300.0, 1000.0),
            Some(300.0),
            "taller"
        );
    }

    fn toggle(path: &str, reveal: bool) -> Toggle {
        Toggle {
            path: path.into(),
            reveal,
        }
    }

    #[test]
    fn a_toggle_is_followed_until_a_change_finds_its_listing_settled() {
        let mut f = Followed::default();
        assert_eq!(f.step(|_| true), None, "nothing toggled");
        f.note(toggle("/a", true));
        assert!(f.is_fresh());
        assert_eq!(f.step(|_| true), Some((toggle("/a", true), true)));
        assert!(!f.is_fresh());
        assert_eq!(f.step(|_| true), Some((toggle("/a", true), false)));
        assert_eq!(f.step(|_| false), Some((toggle("/a", true), false)));
        assert_eq!(f.step(|_| true), None, "settled");
    }

    #[test]
    fn a_new_toggle_replaces_the_one_still_loading() {
        let mut f = Followed::default();
        f.note(toggle("/a", true));
        f.step(|_| true);
        f.note(toggle("/s", false));
        assert_eq!(f.step(|_| false), Some((toggle("/s", false), true)));
        assert_eq!(f.step(|_| true), None);
    }

    #[test]
    fn a_glide_starts_where_the_rows_were_and_ends_at_the_layout() {
        let (from, to) = (snap(&[]).model, snap(&["Career"]).model);
        let t0 = Instant::now();
        let after = Placed::of(&to, 40.0);
        let glide = Glide::new(Placed::of(&from, 0.0), &after, t0).unwrap();
        // On screen, scrolled to the new offset, the first frame is the
        // layout before, and no panel has any height yet.
        let first = Placed::of(&glide.frame(to.clone(), t0), 40.0);
        for (a, b) in first.rows.iter().zip(Placed::of(&from, 0.0).rows) {
            assert!(close(*a, b), "{a} {b}");
        }
        assert!(first.panels.values().all(|h| close(*h, 0.0)));
        // On the way, a panel reaches no further than the padding of the
        // row below it (the wider gap of a band is still opening).
        for ms in [10, 40, 80, 120, 149] {
            let now = t0 + Duration::from_millis(ms);
            assert!(glide.running(now));
            let f = glide.frame(to.clone(), now);
            let b = &f.geometry[0].boxes[0];
            let past = f.offsets[0] + b.top + b.height - f.offsets[1];
            assert!(past <= BAND_GAP - to.metrics.gap, "{ms}: {past}");
        }
        assert!(!glide.running(t0 + GLIDE));
        assert_eq!(glide.frame(to.clone(), t0 + GLIDE), to);
        assert_eq!(glide.frame(to.clone(), t0 + GLIDE * 9), to);
    }

    #[test]
    fn nothing_glides_that_does_not_move_or_is_another_grid() {
        let model = snap(&["Career"]).model;
        let (at, t0) = (Placed::of(&model, 0.0), Instant::now());
        assert_eq!(Glide::new(at.clone(), &at, t0), None);
        let mut short = at.clone();
        short.rows.pop();
        assert_eq!(Glide::new(short, &at, t0), None);
        // A listing that changed under a running glide is drawn as it is.
        let glide = Glide::new(at, &Placed::of(&model, 40.0), t0).unwrap();
        let mut other = model.clone();
        other.geometry.pop();
        assert_eq!(glide.frame(other.clone(), t0), other);
    }

    #[test]
    fn an_above_panel_grows_up_from_its_row() {
        let (from, to) = (snap(&["Career"]), snap(&["Career", "Archive"]));
        let t0 = Instant::now();
        let glide = Glide::new(
            Placed::of(&from.model, 0.0),
            &Placed::of(&to.model, 0.0),
            t0,
        )
        .unwrap();
        let end = box_of(&to.model.geometry, "Archive").clone();
        assert_eq!(end.side, BandSide::Above);
        let mid = glide.frame(to.model.clone(), t0 + GLIDE / 3);
        let mid = box_of(&mid.geometry, "Archive");
        assert!(mid.height > 0.0 && mid.height < end.height);
        assert!(close(mid.top + mid.height, end.top + end.height));
    }
}
