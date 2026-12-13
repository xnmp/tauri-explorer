//! A split source's entry glide (RN-11, #1718, `domain::entry_reflow`):
//! the workspace tells the pane a split is about to resize it; the pane
//! notes where its entries are painted, lays out at its new size on the
//! next frame and draws each moved entry offset from its new place,
//! the offset shrinking to nothing over the split's 220ms. Only the plain
//! Tiles grid and the List column flows glide: Details rows do not flow
//! with width, and open Folder Peek panels opt out, as in the WebView.

use gpui_kit::*;

use super::PaneView;
use crate::domain::entry_reflow::{Glide, Positions};

use crate::domain::navigation::ViewMode;

impl PaneView {
    /// A split is about to resize this pane: its entries glide from where
    /// they are painted now (mid-glide too) once it lays out anew. Under
    /// reduced motion they move at once.
    pub fn glide_next_reflow(&mut self, cx: &App) {
        if cx.reduce_motion() {
            return;
        }
        let now = cx.background_executor().now();
        self.glide_from = self.entry_places(cx).map(|at| match &self.glide {
            Some(glide) => glide.painted(&at, now),
            None => at,
        });
    }

    /// The visible entries' places in the plain Tiles grid or a List flow,
    /// in design px within the list's viewport; `None` for the views that
    /// do not glide.
    fn entry_places(&self, cx: &App) -> Option<Positions> {
        if self.shows_placeholder() {
            return None;
        }
        match self.state.view {
            ViewMode::Tiles if self.tile_model().is_none() => Some(self.tile_places()),
            ViewMode::List => self.list_places(cx),
            _ => None,
        }
    }

    /// Starts a pending glide and has the running one follow the layout
    /// this frame draws; the views draw each entry `Glide::offset` from
    /// its place while it runs.
    pub(super) fn running_glide(&mut self, window: &mut Window, cx: &App) {
        let now = cx.background_executor().now();
        if let Some(from) = self.glide_from.take() {
            self.glide = Some(Glide::new(from, now));
        }
        let places = match &self.glide {
            Some(glide) if glide.running(now) => self.entry_places(cx),
            _ => None,
        };
        match (self.glide.as_mut(), places) {
            (Some(glide), Some(places)) => {
                glide.follow(places);
                window.request_animation_frame();
            }
            _ => self.glide = None,
        }
    }
}

/// `el` drawn `offset` design px from its place, `scale` the window's zoom
/// (`Tokens::scale`): CSS `translate`, which moves the painted entry only.
pub(super) fn glided<E: Styled>(el: E, offset: (f32, f32), scale: f32) -> E {
    if offset == (0.0, 0.0) {
        return el;
    }
    el.relative()
        .left(px(offset.0 * scale))
        .top(px(offset.1 * scale))
}
