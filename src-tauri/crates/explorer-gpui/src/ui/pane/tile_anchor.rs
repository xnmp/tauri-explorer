//! What a Tiles panel change keeps in view (#1241, spec §14,
//! `composables/use-tile-panels.svelte.ts`; the maths is
//! `domain::tile_anchor`). Whatever changes,
//! the toggled (or dragged) folder's row, else the first row on screen,
//! keeps its place on screen, and an opening panel above its row never
//! scrolls past the viewport's top; then the opened panel is revealed. The
//! new layout and scroll apply at once, and the rows a toggle moves glide
//! to their places in it (`domain::tile_anchor::Glide`).
//!
//! The plain grid (no panel open) is drawn by a uniform list, not the
//! panel layout: a change into it or out of it compares the panel layout
//! with the grid laid out without panels (`flat_tile_model`), and the
//! anchor scrolls both.

use gpui_kit::*;

use super::PaneView;
use crate::domain::navigation::ViewMode;
use crate::domain::tile_anchor::{self, Anchor, Followed, Glide, GridSnapshot, Placed, Toggle};
use crate::domain::tile_panels::{group_offsets, GroupGeometry, TileModel, STACKED_LABEL_HEIGHT};

/// The layout last shown: the panel layout, or the plain grid (`flat`).
struct Shown {
    grid: GridSnapshot,
    flat: bool,
}

#[derive(Default)]
pub(super) struct TileAnchor {
    followed: Followed,
    last: Option<Shown>,
    /// A grip drag's (or key's) panel: its row stays fixed.
    pub hold: Option<String>,
    /// The rows' motion and the folder it runs in.
    glide: Option<(String, Glide)>,
}

impl TileAnchor {
    /// Whether the panel layout was last shown.
    pub fn leaving_panels(&self) -> bool {
        self.last.as_ref().is_some_and(|l| !l.flat)
    }

    /// The plain grid shows.
    pub fn forget_layout(&mut self) {
        self.last = None;
    }
}

impl PaneView {
    /// Before a peek change: a change out of the plain grid is anchored
    /// from the grid laid out without panels.
    pub(super) fn before_peek_change(&mut self) {
        if self.state.drawn_view() != ViewMode::Tiles
            || self.tile_anchor.last.is_some()
            || self.state.tree().is_some()
        {
            return;
        }
        let grid = self.grid_snapshot(&self.flat_tile_model());
        self.tile_anchor.last = Some(Shown { grid, flat: true });
    }

    /// `notePeekChange`: a user toggle of `path` (a spring change too).
    /// Without `reveal` its panel is not revealed afterwards.
    pub(super) fn note_peek_change(&mut self, path: &str, reveal: bool) {
        self.tile_anchor.followed.note(Toggle {
            path: path.to_string(),
            reveal,
        });
    }

    fn grid_snapshot(&self, model: &TileModel) -> GridSnapshot {
        GridSnapshot {
            model: model.clone(),
            keys: model
                .top
                .iter()
                .map(|&pos| self.state.path_at(pos))
                .collect(),
        }
    }

    /// Before `model` is drawn: when the layout or the user's toggle
    /// changed, scrolls so the anchored row keeps its place and the opened
    /// panel shows (the `$effect.pre` of `useTilePanels`).
    pub(super) fn anchor_tiles(&mut self, model: &TileModel, flat: bool, cx: &App) {
        let shown = self.tile_anchor.last.as_ref();
        if !self.tile_anchor.followed.is_fresh()
            && shown.is_some_and(|l| l.flat == flat && l.grid.model == *model)
        {
            return;
        }
        let next = self.grid_snapshot(model);
        let folders = &self.state.folders;
        let toggle = self
            .tile_anchor
            .followed
            .step(|path| folders.is_loading(path));
        let hold = self.tile_anchor.hold.take();
        let previous = self.tile_anchor.last.take();
        let now = cx.background_executor().now();
        let glide = self.tile_anchor.glide.take();
        let glides = toggle.is_some() && !cx.reduce_motion();
        let reveal = toggle
            .as_ref()
            .map(|(t, _)| t)
            .filter(|t| t.reveal && model.panels.contains_key(&t.path))
            .map(|t| t.path.clone());
        if let Some(previous) = previous {
            let from = self.tiles_scroll_top(previous.flat);
            let path = match toggle {
                Some((t, true)) => Some(t.path),
                followed => hold.or(followed.map(|(t, _)| t.path)),
            };
            let anchor = tile_anchor::same_grid(&previous.grid, &next)
                .then(|| {
                    tile_anchor::capture_anchor(
                        &previous.grid.model.geometry,
                        path.and_then(|p| previous.grid.group_of(&p)),
                        from,
                        super::tiles::GRID_TOP,
                        model.metrics.tile_height,
                        reveal.clone(),
                    )
                })
                .flatten();
            if let Some(anchor) = &anchor {
                self.apply_tile_anchor(anchor, &model.geometry);
            }
            if let Some(path) = reveal {
                self.reveal_tile_panel(model, &path);
            }
            if glides && anchor.is_some() {
                // One still running goes on from where its rows are.
                let shown = previous.grid.model;
                let shown = match glide {
                    Some((_, g)) => g.frame(shown, now),
                    None => shown,
                };
                let to = Placed::of(model, self.tiles_scroll_top(flat));
                self.tile_anchor.glide = Glide::new(Placed::of(&shown, from), &to, now)
                    .map(|glide| (self.state.path().to_string(), glide));
            }
        }
        self.tile_anchor.last = Some(Shown { grid: next, flat });
    }

    /// The glide drawing this frame, if one still runs.
    pub(super) fn tile_glide(&mut self, cx: &App) -> Option<Glide> {
        let now = cx.background_executor().now();
        let here = self.state.path();
        self.tile_anchor
            .glide
            .take_if(|(folder, g)| folder != here || !g.running(now));
        self.tile_anchor.glide.as_ref().map(|(_, g)| g.clone())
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
    pub(super) fn set_tiles_scroll_top(&self, top: f32) {
        let offset = point(px(0.), px(-top.max(0.0) * self.zoom));
        self.peek.tiles_scroll.set_offset(offset);
        self.rows_scroll.0.borrow().base_handle.set_offset(offset);
    }

    /// `applyAnchor`: the anchored row back where it was on screen in
    /// `geometry`, within the list's scroll range.
    fn apply_tile_anchor(&self, anchor: &Anchor, geometry: &[GroupGeometry]) {
        let Some(target) = tile_anchor::anchor_target(anchor, geometry) else {
            return;
        };
        let content =
            group_offsets(geometry).last().copied().unwrap_or(0.0) + 2.0 * super::tiles::GRID_TOP;
        let max = (content - self.clear_height()).max(0.0);
        self.set_tiles_scroll_top(target.clamp(0.0, max));
    }

    /// `revealPanel`: scrolls minimally so `path`'s panel (and a stacked
    /// one's label) shows.
    fn reveal_tile_panel(&self, model: &TileModel, path: &str) {
        let Some((group, b)) = model.panel_box(path) else {
            return;
        };
        let label = b.label.map_or(0.0, |_| STACKED_LABEL_HEIGHT);
        let top = model.offsets[group] + b.top - label;
        let bottom = model.offsets[group] + b.top + b.height;
        let view = self.clear_height() - 2.0 * super::tiles::GRID_TOP;
        let current = self.tiles_scroll_top(false);
        if let Some(target) = tile_anchor::reveal_target(current, view, top, bottom) {
            self.set_tiles_scroll_top(target);
        }
    }
}
