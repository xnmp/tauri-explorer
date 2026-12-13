//! Tiles panel motion in the pane (#1241, spec §9.5–§14,
//! `composables/use-tile-panels.svelte.ts`): owns the timing, the frame
//! ticks, the closing panels' ghosts and the scroll anchor; the frame math
//! is `domain::tile_motion`.
//!
//! Only user toggles (`note_peek_change`, the WebView's `peekChange`,
//! armed while the opened listing loads) animate, by mixing the previous
//! and next layout each frame. A new toggle finishes the running motion
//! first; a later change of the same toggle (its listing arriving)
//! retargets from the frame on screen. Reduced motion, refreshes, resizes
//! and grip drags are instant. A closing panel draws as an inert ghost
//! captured from the tiles it last showed. Whatever changes, the toggled
//! (or dragged) folder's row, else the first row on screen, keeps its place
//! on screen, and an opening panel above its row never scrolls past the
//! viewport's top. The opened panel is revealed after the motion.
//!
//! The plain grid (no panel open) is drawn by a uniform list, not the
//! panel layout: a motion into it or out of it compares the panel layout
//! with the grid laid out without panels (`flat_tile_model`), and the
//! anchor scrolls whichever of the two the frame draws.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui_kit::*;

use super::PaneView;
use crate::domain::navigation::ViewMode;
use crate::domain::tile_motion::{self, Anchor, GridSnapshot, Motion, MotionArm, PeekChange};
use crate::domain::tile_panels::{group_offsets, BandSide, GroupGeometry, TileModel};

/// Frame tick while a motion runs.
const FRAME: Duration = Duration::from_millis(8);

/// A closing panel's content, captured from the tiles it last drew
/// (`TileGhost`): never an entry, so nothing live reaches it.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct TileGhost {
    pub name: String,
    pub count: usize,
    pub message: Option<String>,
    pub cols: usize,
    pub track: f32,
    pub scroll_top: f32,
    /// The drawn window starts at this content row.
    pub first_row: usize,
    pub entries: Vec<GhostTile>,
}

/// A ghost's tile: its icon and name.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct GhostTile {
    pub name: String,
    /// The name that picks the icon (a file link's target's).
    pub icon_name: String,
    pub is_dir: bool,
    pub is_git: bool,
    pub is_symlink: bool,
}

/// The layout last shown: the panel layout, or the plain grid (`flat`).
struct Shown {
    grid: GridSnapshot,
    flat: bool,
}

struct Running {
    motion: Motion,
    anchor: Option<Anchor>,
    /// The panel to reveal when the motion ends.
    opened: Option<String>,
}

#[derive(Default)]
pub(super) struct TileMotion {
    /// The last user peek change and the serial counter.
    change: Option<PeekChange>,
    serial: u64,
    arm: MotionArm,
    last: Option<Shown>,
    running: Option<Running>,
    /// The frame on screen while a motion runs.
    frame: Option<Vec<GroupGeometry>>,
    pub ghosts: HashMap<String, TileGhost>,
    /// Every live panel's content as last drawn: a closing panel's ghost.
    pub sources: HashMap<String, TileGhost>,
    /// A grip drag's (or key's) panel: its row stays fixed and the change
    /// is instant.
    pub hold: Option<String>,
    ticker: Option<Task<()>>,
}

impl TileMotion {
    pub fn running(&self) -> bool {
        self.running.is_some()
    }

    /// `finishMotion`: the running motion jumps to its end.
    fn finish(&mut self) {
        self.running = None;
        self.frame = None;
        self.ghosts.clear();
        self.ticker = None;
    }

    /// Outside Tiles: nothing to animate from, and changes made meanwhile
    /// are seen.
    pub fn reset(&mut self) {
        let seen = self.change.as_ref().map(|c| c.serial);
        if self.last.is_none() && self.running.is_none() && self.arm == MotionArm::at(seen) {
            return;
        }
        self.finish();
        self.last = None;
        self.sources.clear();
        self.arm = MotionArm::at(seen);
    }

    /// Whether the panel layout was last shown, or a motion still draws it.
    pub fn leaving_panels(&self) -> bool {
        self.running.is_some() || self.last.as_ref().is_some_and(|l| !l.flat)
    }

    /// The plain grid shows, with no motion out of the panel layout.
    pub fn forget_layout(&mut self) {
        self.last = None;
        self.sources.clear();
    }
}

impl PaneView {
    /// Before a peek change: a change out of the plain grid animates from
    /// the grid laid out without panels.
    pub(super) fn before_peek_change(&mut self) {
        if self.state.view != ViewMode::Tiles
            || self.tile_motion.last.is_some()
            || self.state.tree().is_some()
        {
            return;
        }
        let model = self.flat_tile_model();
        let keys = self.tile_keys(&model);
        self.tile_motion.last = Some(Shown {
            grid: GridSnapshot { model, keys },
            flat: true,
        });
    }

    /// `notePeekChange`: a user toggle of `path` (a spring change too).
    /// Without `reveal` its panel is not revealed afterwards.
    pub(super) fn note_peek_change(&mut self, path: &str, reveal: bool) {
        let m = &mut self.tile_motion;
        m.serial += 1;
        m.change = Some(PeekChange {
            path: path.to_string(),
            serial: m.serial,
            reveal,
        });
    }

    /// Keyboard moves and reveals use the settled layout.
    pub(super) fn finish_tile_motion(&mut self) {
        self.tile_motion.finish();
    }

    fn tile_keys(&self, model: &TileModel) -> Vec<String> {
        model
            .top
            .iter()
            .map(|&pos| self.state.path_at(pos))
            .collect()
    }

    /// The geometry to draw for `model` this frame: steps the motion when
    /// the layout or the user's toggle changed, then mixes the running
    /// motion's frame, keeping the anchored row in place.
    pub(super) fn motion_frame(
        &mut self,
        model: &TileModel,
        flat: bool,
        cx: &mut Context<Self>,
    ) -> Vec<GroupGeometry> {
        let now = cx.background_executor().now();
        let m = &self.tile_motion;
        let user = m
            .change
            .as_ref()
            .is_some_and(|c| Some(c.serial) != m.arm.seen);
        let changed = user
            || m.last
                .as_ref()
                .is_none_or(|l| l.flat != flat || l.grid.model != *model);
        if changed {
            self.step_tile_motion(model, flat, now, cx);
        }
        let Some(running) = &self.tile_motion.running else {
            return model.geometry.clone();
        };
        match running.motion.frame(now) {
            Some(frame) => {
                if let Some(anchor) = running.anchor.clone() {
                    self.apply_tile_anchor(&anchor, &frame);
                }
                self.tile_motion.frame = Some(frame.clone());
                frame
            }
            None => {
                let (anchor, opened) = (running.anchor.clone(), running.opened.clone());
                self.tile_motion.finish();
                if let Some(anchor) = anchor {
                    self.apply_tile_anchor(&anchor, &model.geometry);
                }
                if let Some(path) = opened {
                    self.reveal_tile_panel(model, &path);
                }
                model.geometry.clone()
            }
        }
    }

    /// The `$effect.pre` of `useTilePanels`: decides motion and captures
    /// the anchor while the previous layout is still the one on screen.
    fn step_tile_motion(
        &mut self,
        model: &TileModel,
        flat: bool,
        now: Instant,
        cx: &mut Context<Self>,
    ) {
        let next = GridSnapshot {
            model: model.clone(),
            keys: self.tile_keys(model),
        };
        let change = self.tile_motion.change.clone();
        let user = change
            .as_ref()
            .filter(|c| Some(c.serial) != self.tile_motion.arm.seen);
        let tracked = self.tile_motion.arm.tracked().map(str::to_string);
        let carried = self
            .tile_motion
            .running
            .as_ref()
            .and_then(|r| r.opened.clone());
        let state = &self.state;
        let step = tile_motion::step_motion_arm(
            &self.tile_motion.arm,
            change.as_ref(),
            now,
            |p| state.folders.is_loading(p),
            |p| model.panels.contains_key(p).then(|| p.to_string()),
            carried.as_deref(),
        );
        self.tile_motion.arm = step.next.clone();
        let previous = self.tile_motion.last.replace(Shown { grid: next, flat });
        let hold = self.tile_motion.hold.take();
        let Some(previous) = previous else {
            return;
        };
        let next = &self.tile_motion.last.as_ref().expect("just set").grid;
        let same = tile_motion::can_animate(Some(&previous.grid), next);
        let path = match user {
            Some(c) => Some(c.path.clone()),
            None => hold.clone().or(tracked),
        };
        let shown = self
            .tile_motion
            .frame
            .clone()
            .unwrap_or_else(|| previous.grid.model.geometry.clone());
        let anchor = if same {
            tile_motion::capture_anchor(
                &shown,
                path.and_then(|p| previous.grid.group_of(&p)),
                self.tiles_scroll_top(previous.flat),
                super::tiles::GRID_TOP,
                model.metrics.tile_height,
                step.reveal.clone(),
            )
        } else {
            None
        };
        let animate = step.animate && same && hold.is_none() && !cx.reduce_motion();
        if user.is_some() || !animate {
            self.tile_motion.finish();
        }
        // Retargeting a running motion starts from its current frame.
        let from = self
            .tile_motion
            .frame
            .clone()
            .unwrap_or(previous.grid.model.geometry);
        if animate && tile_motion::geometry_changed(&from, &model.geometry) {
            let m = &mut self.tile_motion;
            m.ghosts = tile_motion::leaving_paths(&from, &model.geometry)
                .into_iter()
                .filter_map(|p| {
                    let ghost = m.ghosts.get(&p).or_else(|| m.sources.get(&p))?.clone();
                    Some((p, ghost))
                })
                .collect();
            let motion = Motion {
                from,
                to: model.geometry.clone(),
                started: now,
            };
            let due = motion.due();
            m.running = Some(Running {
                motion,
                anchor,
                opened: step.reveal,
            });
            self.start_tile_ticker(due, cx);
        } else {
            self.tile_motion.finish();
            if let Some(anchor) = anchor {
                self.apply_tile_anchor(&anchor, &model.geometry);
            }
            if let Some(path) = step.reveal {
                self.reveal_tile_panel(model, &path);
            }
        }
    }

    /// Redraws every frame until the motion is due.
    fn start_tile_ticker(&mut self, due: Instant, cx: &mut Context<Self>) {
        self.tile_motion.ticker = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(FRAME).await;
            let more = this
                .update(cx, |_, cx| {
                    cx.notify();
                    cx.background_executor().now() < due
                })
                .unwrap_or(false);
            if !more {
                break;
            }
        }));
    }

    /// The Tiles scroll offset (design px) of the panel layout, or of the
    /// plain grid.
    pub(super) fn tiles_scroll_top(&self, flat: bool) -> f32 {
        let offset = if flat {
            self.rows_scroll.0.borrow().base_handle.offset()
        } else {
            self.peek.tiles_scroll.offset()
        };
        -(offset.y.to_f64() as f32) / self.zoom.max(0.01)
    }

    /// Scrolls both Tiles layouts to `top` (design px), so whichever draws
    /// next shows it.
    fn set_tiles_scroll_top(&self, top: f32) {
        let offset = point(px(0.), px(-top.max(0.0) * self.zoom));
        self.peek.tiles_scroll.set_offset(offset);
        self.rows_scroll.0.borrow().base_handle.set_offset(offset);
    }

    /// `applyAnchor`: the anchored row back where it was on screen in
    /// `geometry`, within the list's scroll range.
    fn apply_tile_anchor(&self, anchor: &Anchor, geometry: &[GroupGeometry]) {
        let Some(target) = tile_motion::anchor_target(anchor, geometry) else {
            return;
        };
        let content =
            group_offsets(geometry).last().copied().unwrap_or(0.0) + 2.0 * super::tiles::GRID_TOP;
        let max = (content - self.design_viewport().1).max(0.0);
        self.set_tiles_scroll_top(target.clamp(0.0, max));
    }

    /// `revealPanel`: scrolls minimally so `path`'s panel (and a stacked
    /// one's label) shows. GPUI's scroll handles have no smooth scroll, so
    /// the WebView's smooth reveal after a motion is instant here.
    fn reveal_tile_panel(&self, model: &TileModel, path: &str) {
        let Some((group, b)) = model.panel_box(path) else {
            return;
        };
        let label = if b.side == BandSide::Stacked {
            b.label_height
        } else {
            0.0
        };
        let top = model.offsets[group] + b.top - label;
        let bottom = model.offsets[group] + b.top + b.height;
        let view = self.design_viewport().1 - 2.0 * super::tiles::GRID_TOP;
        let current = self.tiles_scroll_top(false);
        if let Some(target) = tile_motion::reveal_target(current, view, top, bottom) {
            self.set_tiles_scroll_top(target);
        }
    }
}
