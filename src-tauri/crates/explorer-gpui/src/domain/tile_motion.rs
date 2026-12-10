//! Tiles panel motion (#1241, spec §9.5, `domain/tile-panel-motion.ts`):
//! user toggles interpolate the row groups' heights and row tops and every
//! panel's left, width, top and height over 150ms (ease-out cubic); an
//! opening panel grows from its row and fades in, a closing one shrinks
//! back to it and fades out. Outlines and ribbons are drawn from each mixed
//! frame. Also the toggled row's scroll anchor (§14) and the motion arm
//! shared with List (`list-motion.ts`'s `stepMotionArm`): only user toggles
//! animate, armed while the opened folder's listing loads. Pure: the view
//! owns timing, ghosts and scrolling.

use std::time::{Duration, Instant};

use super::tile_panels::{BandSide, GroupGeometry, PanelBox, TileModel};

/// `TILE_MOTION_MS`.
pub const TILE_MOTION: Duration = Duration::from_millis(150);
/// `LIST_MOTION_ARM_MS`: an opened folder's listing may arrive after its
/// toggle; its changes still animate this long.
pub const MOTION_ARM: Duration = Duration::from_millis(1500);

/// `easeOutCubic`, progress clamped to 0..1; a NaN progress is finished.
pub fn ease_out_cubic(t: f32) -> f32 {
    let t = if t.is_nan() { 1.0 } else { t.clamp(0.0, 1.0) };
    1.0 - (1.0 - t).powi(3)
}

/// A laid-out grid and its top-level tiles' identities (their paths, the
/// WebView's item keys), as a motion compares two layouts.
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

/// `canAnimate`: motion only connects layouts of the same grid; anything
/// else is instant.
pub fn can_animate(from: Option<&GridSnapshot>, to: &GridSnapshot) -> bool {
    let Some(from) = from else {
        return false;
    };
    let (a, b) = (&from.model.metrics, &to.model.metrics);
    a.columns == b.columns
        && (a.width - b.width).abs() < 0.5
        && a.gap == b.gap
        && a.tile_height == b.tile_height
        && from.model.geometry.len() == to.model.geometry.len()
        && from.keys == to.keys
}

fn mix(a: f32, b: f32, e: f32) -> f32 {
    a + (b - a) * e
}

/// A box collapsed against its row: where it starts (opening) or ends
/// (closing).
fn collapsed(b: &PanelBox, row_shift: f32) -> PanelBox {
    let lift = if b.side == BandSide::Above {
        b.height
    } else {
        0.0
    };
    PanelBox {
        top: b.top + row_shift + lift,
        height: 0.0,
        label_height: 0.0,
        opacity: 0.0,
        ..b.clone()
    }
}

fn mix_box(a: &PanelBox, b: &PanelBox, e: f32) -> PanelBox {
    let label = match (a.label, b.label) {
        (Some((ax, aw)), Some((bx, bw))) => Some((mix(ax, bx, e), mix(aw, bw, e))),
        (a, b) => b.or(a),
    };
    PanelBox {
        path: b.path.clone(),
        side: b.side,
        col: b.col,
        x0: mix(a.x0, b.x0, e),
        width: mix(a.width, b.width, e),
        top: mix(a.top, b.top, e),
        height: mix(a.height, b.height, e),
        label,
        label_height: mix(a.label_height, b.label_height, e),
        opacity: mix(a.opacity, b.opacity, e),
    }
}

/// `mixGeometry`: the geometry at progress `e` (0..1; NaN is the end) from
/// `from` to `to`, groups index-aligned (a group missing from `from` holds
/// still). Boxes in both mix; a box only in `to` opens from collapsed, one
/// only in `from` (a closing panel's ghost) collapses, keeping its place
/// relative to its moving row. Boxes keep the target's render order,
/// ghosts after them.
pub fn mix_geometry(from: &[GroupGeometry], to: &[GroupGeometry], e: f32) -> Vec<GroupGeometry> {
    let t = if e.is_finite() {
        e.clamp(0.0, 1.0)
    } else {
        1.0
    };
    to.iter()
        .enumerate()
        .map(|(i, target)| {
            let source = from.get(i).unwrap_or(target);
            let shift = target.row_top - source.row_top;
            let mut boxes: Vec<PanelBox> = target
                .boxes
                .iter()
                .map(|b| match source.boxes.iter().find(|s| s.path == b.path) {
                    Some(start) => mix_box(start, b, t),
                    None => mix_box(&collapsed(b, -shift), b, t),
                })
                .collect();
            boxes.extend(
                source
                    .boxes
                    .iter()
                    .filter(|s| !target.boxes.iter().any(|b| b.path == s.path))
                    .map(|s| mix_box(s, &collapsed(s, shift), t)),
            );
            GroupGeometry {
                height: mix(source.height, target.height, t),
                row_top: mix(source.row_top, target.row_top, t),
                boxes,
            }
        })
        .collect()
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
/// the shortfall. Applied to every motion frame, the row's descent stays
/// inside the open motion.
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

/// `leavingPaths`: paths whose boxes are only in `from` (they leave during
/// this motion), in `from`'s order.
pub fn leaving_paths(from: &[GroupGeometry], to: &[GroupGeometry]) -> Vec<String> {
    let stays = |path: &str| to.iter().flat_map(|g| &g.boxes).any(|b| b.path == path);
    let mut out: Vec<String> = Vec::new();
    for b in from.iter().flat_map(|g| &g.boxes) {
        if !stays(&b.path) && !out.contains(&b.path) {
            out.push(b.path.clone());
        }
    }
    out
}

/// `geometryChanged`: whether anything moves between two geometries
/// (nothing to animate otherwise).
pub fn geometry_changed(from: &[GroupGeometry], to: &[GroupGeometry]) -> bool {
    const EPS: f32 = 0.01;
    let far = |a: f32, b: f32| (a - b).abs() > EPS;
    from.len() != to.len()
        || to.iter().zip(from).any(|(g, o)| {
            far(o.height, g.height)
                || far(o.row_top, g.row_top)
                || o.boxes.len() != g.boxes.len()
                || g.boxes.iter().zip(&o.boxes).any(|(b, a)| {
                    a.path != b.path
                        || far(a.x0, b.x0)
                        || far(a.width, b.width)
                        || far(a.top, b.top)
                        || far(a.height, b.height)
                        || a.opacity != b.opacity
                })
        })
}

/// A running motion from one geometry to another.
#[derive(Debug, Clone, PartialEq)]
pub struct Motion {
    pub from: Vec<GroupGeometry>,
    pub to: Vec<GroupGeometry>,
    pub started: Instant,
}

impl Motion {
    /// The frame at `now`, or None once the motion is over. A clock before
    /// the start is its first frame (never a step backwards).
    pub fn frame(&self, now: Instant) -> Option<Vec<GroupGeometry>> {
        let elapsed = now.saturating_duration_since(self.started);
        if elapsed >= TILE_MOTION {
            return None;
        }
        let t = elapsed.as_secs_f32() / TILE_MOTION.as_secs_f32();
        Some(mix_geometry(&self.from, &self.to, ease_out_cubic(t)))
    }

    /// When the motion ends.
    pub fn due(&self) -> Instant {
        self.started + TILE_MOTION
    }
}

/// `explorer.peekChange`: the last user peek toggle (a temporary spring
/// change too). Each has a new serial.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeekChange {
    pub path: String,
    pub serial: u64,
    /// `reveal: false` animates without revealing the panel afterwards.
    pub reveal: bool,
}

/// `MotionArm` (`list-motion.ts`): a user toggle arms motion for its
/// folder until its listing leaves loading or [`MOTION_ARM`] passes, and
/// its panel is revealed after every layout change until the listing
/// settles.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MotionArm {
    /// The last change serial already handled.
    pub seen: Option<u64>,
    pub armed: Option<(String, Instant)>,
    /// The toggled folder whose panel is revealed until its listing settles.
    pub reveal: Option<String>,
}

/// One [`step_motion_arm`].
#[derive(Debug, Clone, PartialEq)]
pub struct ArmStep {
    pub next: MotionArm,
    /// Animate this layout change.
    pub animate: bool,
    /// Reveal this panel after the change (after its motion, if one runs).
    pub reveal: Option<String>,
}

impl MotionArm {
    /// `motionArmAt`: nothing armed, `serial` already seen.
    pub fn at(serial: Option<u64>) -> Self {
        Self {
            seen: serial,
            ..Self::default()
        }
    }

    /// The folder the arm follows: armed for motion, or awaiting its reveal.
    pub fn tracked(&self) -> Option<&str> {
        self.armed
            .as_ref()
            .map(|(p, _)| p.as_str())
            .or(self.reveal.as_deref())
    }
}

/// `stepMotionArm`: a new change (unseen serial) arms its folder; the
/// settling change (the listing leaving loading) is the last animated one.
/// `card_of` names the panel that is `path` or holds it; `carried` is a
/// panel a now-interrupted motion was to reveal at its end.
pub fn step_motion_arm(
    state: &MotionArm,
    change: Option<&PeekChange>,
    now: Instant,
    loading: impl Fn(&str) -> bool,
    card_of: impl Fn(&str) -> Option<String>,
    carried: Option<&str>,
) -> ArmStep {
    let user = change.filter(|c| Some(c.serial) != state.seen);
    let mut armed = match user {
        Some(c) => Some((c.path.clone(), now + MOTION_ARM)),
        None => state.armed.clone(),
    };
    let mut pending = match user {
        Some(c) => c.reveal.then(|| c.path.clone()),
        None => state.reveal.clone(),
    };
    if armed.as_ref().is_some_and(|(_, until)| now > *until) {
        armed = None;
    }
    let animate = armed.is_some();
    if armed.as_ref().is_some_and(|(p, _)| !loading(p)) {
        armed = None;
    }
    let target = pending.as_deref().and_then(&card_of);
    let owed = carried.and_then(&card_of);
    if pending.as_deref().is_some_and(|p| !loading(p)) {
        pending = None;
    }
    ArmStep {
        next: MotionArm {
            seen: change.map(|c| c.serial).or(state.seen),
            armed,
            reveal: pending,
        },
        animate,
        reveal: target.or(owed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::tile_panels::tests::{mock_model, source};
    use crate::domain::tile_panels::{build_model, TileInput, BAND_GAP};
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
    fn lasts_150ms_with_an_ease_out_cubic() {
        assert_eq!(TILE_MOTION, Duration::from_millis(150));
        assert_eq!(ease_out_cubic(0.0), 0.0);
        assert_eq!(ease_out_cubic(1.0), 1.0);
        assert!(close(ease_out_cubic(0.5), 0.875));
        assert_eq!(ease_out_cubic(-3.0), 0.0, "clamped below");
        assert_eq!(ease_out_cubic(7.0), 1.0, "clamped above");
        assert_eq!(ease_out_cubic(f32::NAN), 1.0, "NaN is finished");
    }

    #[test]
    fn only_animates_between_layouts_of_the_same_grid() {
        let (a, b) = (snap(&["Career"]), snap(&["Career", "Personal"]));
        assert!(can_animate(Some(&a), &b));
        assert!(!can_animate(None, &b));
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
        assert!(can_animate(Some(&other(input)), &b), "the fixture's grid");
        let six = other(TileInput {
            columns: 6,
            ..input
        });
        assert!(!can_animate(Some(&six), &b), "another column count");
        let narrow = other(TileInput {
            width: 700.0,
            ..input
        });
        assert!(!can_animate(Some(&narrow), &b), "another width");
        let mut renamed = a.clone();
        renamed.keys[10] = "other".into();
        assert!(!can_animate(Some(&renamed), &b), "other items");
        let mut fewer = a.clone();
        fewer.keys.pop();
        assert!(!can_animate(Some(&fewer), &b), "fewer items");
    }

    #[test]
    fn grows_an_opening_panel_from_its_row_and_fades_it_in() {
        let (from, to) = (geometry(&[]), geometry(&["Career"]));
        let start = mix_geometry(&from, &to, 0.0);
        let career = box_of(&start, "Career");
        assert_eq!((career.height, career.opacity), (0.0, 0.0));
        assert_eq!(start[0].height, from[0].height);
        assert_eq!(mix_geometry(&from, &to, 1.0), to);
        let half = mix_geometry(&from, &to, 0.5);
        let end = box_of(&to, "Career");
        assert!(close(box_of(&half, "Career").height, end.height / 2.0));
        assert!(close(box_of(&half, "Career").opacity, 0.5));
        // A below panel grows down from its row's bottom.
        assert_eq!(career.top, end.top);
    }

    #[test]
    fn keeps_an_opening_above_panel_attached_to_its_moving_row() {
        let from = geometry(&["Career", "Personal"]);
        let to = geometry(&["Career", "Personal", "Inbox"]);
        assert_eq!(box_of(&to, "Inbox").side, BandSide::Above);
        let career_offset = box_of(&to, "Career").top - to[0].row_top;
        for e in [0.0, 0.2, 0.5, 0.9, 1.0] {
            let frame = mix_geometry(&from, &to, e);
            let inbox = box_of(&frame, "Inbox");
            assert!(
                close(inbox.top + inbox.height, frame[0].row_top - BAND_GAP),
                "{e}: {inbox:?} {}",
                frame[0].row_top
            );
            // Below-band members travel with the row.
            assert!(close(
                box_of(&frame, "Career").top - frame[0].row_top,
                career_offset
            ));
        }
    }

    /// The row's and the panel's screen tops (from the viewport's top) per
    /// frame of opening Inbox above Career's row, with the row first shown
    /// `row_at` from the top.
    fn on_screen(row_at: f32) -> Vec<(f32, f32)> {
        let from = geometry(&["Career", "Personal"]);
        let to = geometry(&["Career", "Personal", "Inbox"]);
        let anchor = ScrollAnchor {
            top: from[0].row_top,
            scroll_top: from[0].row_top - row_at,
        };
        [0.0, 0.1, 0.3, 0.5, 0.8, 1.0]
            .iter()
            .map(|&e| {
                let frame = mix_geometry(&from, &to, e);
                let panel = box_of(&frame, "Inbox").top;
                let scroll = anchored_scroll_top(anchor, frame[0].row_top, Some(panel));
                (frame[0].row_top - scroll, panel - scroll)
            })
            .collect()
    }

    #[test]
    fn an_opening_above_panel_keeps_its_row_fixed_while_the_panel_fits() {
        let inbox = box_of(&geometry(&["Career", "Personal", "Inbox"]), "Inbox").height;
        let row_at = inbox + 100.0;
        for (row, panel) in on_screen(row_at) {
            assert!(close(row, row_at), "{row} {row_at}");
            assert!(panel >= 0.0);
        }
    }

    #[test]
    fn at_the_top_the_scroll_stops_at_the_panel_and_the_row_moves_down_by_the_shortfall() {
        let from = geometry(&["Career", "Personal"]);
        let to = geometry(&["Career", "Personal", "Inbox"]);
        let row_at = from[0].row_top; // the list at its top
        let shown = on_screen(row_at);
        for &(_, panel) in &shown {
            assert!(panel >= -EPS, "never above the viewport: {panel}");
        }
        for w in shown.windows(2) {
            assert!(w[1].0 >= w[0].0 - EPS, "the row never moves up: {shown:?}");
        }
        let (row, panel) = *shown.last().unwrap();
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
    fn shrinks_a_closing_panels_ghost_back_to_its_row_and_re_splits_the_rest() {
        let from = geometry(&["Career", "Personal"]);
        let to = geometry(&["Personal"]);
        assert_eq!(leaving_paths(&from, &to), ["/r/Career"]);
        let end = mix_geometry(&from, &to, 1.0);
        let ghost = box_of(&end, "Career");
        assert_eq!((ghost.height, ghost.opacity), (0.0, 0.0));
        assert_eq!(box_of(&end, "Personal"), &to[0].boxes[0]);
        assert_eq!(
            end[0].boxes.last().unwrap().path,
            "/r/Career",
            "ghosts draw after the live boxes"
        );
        let half = mix_geometry(&from, &to, 0.5);
        let (a, b) = (box_of(&from, "Personal"), &to[0].boxes[0]);
        assert!(close(box_of(&half, "Personal").x0, (a.x0 + b.x0) / 2.0));
        assert!(close(
            box_of(&half, "Personal").width,
            (a.width + b.width) / 2.0
        ));
    }

    #[test]
    fn a_closing_stacked_label_collapses_with_its_panel() {
        let open = ["Career", "Personal", "Inbox", "AI Draft Archive", "Codex"];
        let from = geometry(&open);
        let to = geometry(&open[..4]);
        let codex = box_of(&from, "Codex");
        assert_eq!(codex.side, BandSide::Stacked);
        assert!(codex.label.is_some() && codex.label_height > 0.0);
        let half = mix_geometry(&from, &to, 0.5);
        let ghost = box_of(&half, "Codex");
        assert!(close(ghost.label_height, codex.label_height / 2.0));
        assert_eq!(
            ghost.label, codex.label,
            "a label only one side keeps its x"
        );
    }

    /// Members of one band may overlap sideways while they re-split (the
    /// opening one fading in); different bands never overlap.
    #[test]
    fn bands_never_overlap_mid_motion() {
        let states: [&[&str]; 5] = [
            &[],
            &["Career"],
            &["Career", "Personal"],
            &["Career", "Personal", "Inbox"],
            &["Career", "Personal", "Inbox", "AI Draft Archive", "Codex"],
        ];
        for a in &states {
            for b in &states {
                let (from, to) = (geometry(a), geometry(b));
                for e in [0.1, 0.4, 0.7] {
                    let frame = mix_geometry(&from, &to, e);
                    let boxes: Vec<&PanelBox> = frame[0]
                        .boxes
                        .iter()
                        .filter(|x| x.opacity > 0.0 && x.height > 0.0)
                        .collect();
                    for x in &boxes {
                        for y in &boxes {
                            if std::ptr::eq(*x, *y)
                                || (x.side == y.side && x.side != BandSide::Stacked)
                                || x.x0 + x.width <= y.x0
                                || y.x0 + y.width <= x.x0
                            {
                                continue;
                            }
                            assert!(
                                x.top + x.height <= y.top + 0.01
                                    || y.top + y.height <= x.top + 0.01,
                                "{a:?} -> {b:?} @{e}: {x:?} {y:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn detects_whether_anything_moves() {
        let a = geometry(&["Career"]);
        assert!(!geometry_changed(&a, &geometry(&["Career"])));
        assert!(geometry_changed(&a, &geometry(&["Career", "Personal"])));
        assert!(geometry_changed(&a, &a[1..]), "a group fewer");
        let mut faded = a.clone();
        faded[0].boxes[0].opacity = 0.5;
        assert!(geometry_changed(&a, &faded));
        assert!(!geometry_changed(&[], &[]));
    }

    #[test]
    fn clamps_malformed_progress_and_mismatched_groups() {
        let (from, to) = (geometry(&[]), geometry(&["Career"]));
        assert_eq!(mix_geometry(&from, &to, f32::NAN), to);
        assert_eq!(mix_geometry(&from, &to, f32::INFINITY), to);
        assert_eq!(mix_geometry(&from, &to, -1.0)[0].height, from[0].height);
        assert_eq!(mix_geometry(&from, &to, 1e9), to);
        // Groups only in `to` hold still; groups only in `from` are dropped.
        let short = &from[..1];
        let frame = mix_geometry(short, &to, 0.5);
        assert_eq!(frame.len(), to.len());
        assert_eq!(frame[1..], to[1..]);
        assert_eq!(mix_geometry(&from, &to[..1], 0.5).len(), 1);
        assert!(mix_geometry(&from, &[], 0.5).is_empty());
    }

    #[test]
    fn a_motion_runs_150ms_and_never_steps_back() {
        let t0 = Instant::now();
        let motion = Motion {
            from: geometry(&[]),
            to: geometry(&["Career"]),
            started: t0,
        };
        let first = mix_geometry(&motion.from, &motion.to, 0.0);
        assert_eq!(motion.frame(t0), Some(first.clone()));
        assert_eq!(box_of(&first, "Career").height, 0.0);
        let mid = motion.frame(t0 + Duration::from_millis(75)).unwrap();
        let h = box_of(&mid, "Career").height;
        assert!(h > 0.0 && h < box_of(&motion.to, "Career").height);
        assert_eq!(motion.frame(t0 + TILE_MOTION), None);
        assert_eq!(motion.due(), t0 + TILE_MOTION);
        let later = Motion {
            started: t0 + Duration::from_secs(1),
            ..motion.clone()
        };
        assert_eq!(later.frame(t0), Some(first), "clock before start");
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

    fn change(path: &str, serial: u64, reveal: bool) -> PeekChange {
        PeekChange {
            path: path.into(),
            serial,
            reveal,
        }
    }

    #[test]
    fn a_toggle_arms_motion_while_its_listing_loads_and_reveals_it_until_it_settles() {
        let t0 = Instant::now();
        let open = |p: &str| Some(p.to_string());
        let arm = MotionArm::at(Some(1));
        // An old change animates nothing.
        let old = change("/a", 1, true);
        let step = step_motion_arm(&arm, Some(&old), t0, |_| false, open, None);
        assert!(!step.animate && step.reveal.is_none());
        // A new one animates; still loading, it stays armed and revealed.
        let c = change("/a", 2, true);
        let step = step_motion_arm(&arm, Some(&c), t0, |_| true, open, None);
        assert!(step.animate);
        assert_eq!(step.reveal.as_deref(), Some("/a"));
        assert_eq!(step.next.tracked(), Some("/a"));
        // The settling change still animates, then the arm is spent.
        let later = t0 + Duration::from_millis(200);
        let settled = step_motion_arm(&step.next, Some(&c), later, |_| false, open, None);
        assert!(settled.animate);
        assert_eq!(settled.reveal.as_deref(), Some("/a"));
        let after = step_motion_arm(&settled.next, Some(&c), later, |_| false, open, None);
        assert!(!after.animate && after.reveal.is_none());
        assert_eq!(after.next.tracked(), None);
        // A listing slower than the arm stops animating, still revealed.
        let slow = t0 + MOTION_ARM + Duration::from_millis(1);
        let late = step_motion_arm(&step.next, Some(&c), slow, |_| true, open, None);
        assert!(!late.animate);
        assert_eq!(late.reveal.as_deref(), Some("/a"));
    }

    #[test]
    fn a_change_without_reveal_and_a_carried_reveal() {
        let t0 = Instant::now();
        let arm = MotionArm::at(None);
        let spring = change("/s", 1, false);
        let step = step_motion_arm(&arm, Some(&spring), t0, |_| true, |p| Some(p.into()), None);
        assert!(step.animate);
        assert_eq!(step.reveal, None);
        // A closed folder has no panel to reveal; an interrupted motion's
        // owed reveal is kept.
        let closed = change("/c", 2, true);
        let step = step_motion_arm(
            &step.next,
            Some(&closed),
            t0,
            |_| false,
            |p| (p == "/o").then(|| p.to_string()),
            Some("/o"),
        );
        assert_eq!(step.reveal.as_deref(), Some("/o"));
        assert_eq!(step.next.seen, Some(2));
        // No change at all keeps what was seen.
        let none = step_motion_arm(&MotionArm::at(Some(4)), None, t0, |_| false, |_| None, None);
        assert_eq!(none.next.seen, Some(4));
        assert!(!none.animate);
    }
}
