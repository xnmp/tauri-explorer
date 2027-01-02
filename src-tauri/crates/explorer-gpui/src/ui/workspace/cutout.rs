//! How the workspace draws a layout of cutouts (Frame, #2628): each pane in an
//! opening with its chrome in the notches, and the glass tab strip over the
//! frame. What the layout asks for comes from its tokens (`domain::layout`).

use super::*;
use crate::domain::cutout_shape::{TabStripPaint, TabStripShape};
use crate::domain::layout::{Cutout, PaneTitlePlace, TabStripExtent};
use crate::domain::titlebar::TRAFFIC_LIGHT_INSET;
use crate::ui::cutout::{opening, overlay_notches, tab_strip_layer, OpeningNotches};
use crate::ui::window_chrome;

/// What stands in the corners of a pane's opening.
#[derive(Default)]
pub(super) struct PaneNotches {
    /// The address bar, or the folder's title without one.
    pub address: Option<AnyElement>,
    /// The window's buttons, when no tab strip shows them.
    pub controls: Option<AnyElement>,
    pub status: Option<AnyElement>,
}

/// The top-rightmost leaf pane in a split tree (hosts single-tab window
/// controls when no preview is docked to the right).
pub(super) fn top_right_pane(node: &Node) -> PaneId {
    match node {
        Node::Leaf(id) => *id,
        Node::Split {
            axis: Axis::Row,
            second,
            ..
        } => top_right_pane(second),
        Node::Split {
            axis: Axis::Column,
            first,
            ..
        } => top_right_pane(first),
    }
}

impl WorkspaceView {
    /// `files` in an opening with its notches. Where panels stand beside the
    /// files each has its own opening (`PaneView::cutout_row`), and the
    /// notches lie over them all.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn pane_opening(
        &self,
        id: PaneId,
        cutout: Cutout,
        files: impl IntoElement,
        notches: PaneNotches,
        tk: &Tokens,
        lt: &LayoutTokens,
        cx: &App,
    ) -> Stateful<Div> {
        let name = SharedString::from(format!("pane-cutout-{id}"));
        let files = files.into_any_element();
        let notches = OpeningNotches {
            top_left: notches.address,
            top_right: notches.controls,
            bottom_right: notches.status,
            top_left_room: self.nav_measures.get(&id).map(|m| m.nav.clone()),
        };
        let pane = self.panes[&id].read(cx);
        if !self.pane_at_home(id, cx) && pane.has_inline_left(cx) {
            return overlay_notches(
                name,
                cutout,
                files,
                notches,
                pane.cutout.notches.clone(),
                tk,
            );
        }
        let focused = id == self.model.active_pane();
        let under = lt.app.color;
        opening(
            name,
            cutout,
            focused,
            under,
            notches,
            Default::default(),
            files,
            tk,
        )
    }

    /// Folder title placed inside a pane's top-left cutout notch when the
    /// address bar is hidden (`Placement::pane_title == TopLeftNotch`).
    pub(super) fn title_notch(
        &self,
        id: PaneId,
        this: &WeakEntity<Self>,
        active: bool,
        tk: &Tokens,
        lt: &LayoutTokens,
        cx: &App,
    ) -> Option<AnyElement> {
        let shown = lt.placement.pane_title == PaneTitlePlace::TopLeftNotch
            && self.titles_itself(id, lt, cx);
        shown.then(|| pane_title::row(self.title_name(id, this, active, cx), tk).into_any_element())
    }

    /// Whether the strip ends after its last button, leaving the desktop
    /// beside it: there is nothing at its far end, and the window can be seen
    /// through.
    pub(super) fn strip_stops_at_last_tab(lt: &LayoutTokens, window: &Window, cx: &App) -> bool {
        lt.placement.tab_strip_extent == TabStripExtent::TightWhenNoControls
            && !window_chrome::draws_controls(cx)
            && crate::ui::layout::window_material(window, cx).is_some()
    }

    /// How far the open tab rises above the strip: only where the desktop
    /// shows beside it, as an opaque window's strip fills the row to the top.
    pub(super) fn tab_raise(cutout: Cutout, window: &Window, cx: &App) -> f32 {
        match layout::window_material(window, cx) {
            Some(_) => cutout.tab_raise,
            None => 0.,
        }
    }

    /// The glass tab strip, its open tab part of the frame.
    pub(super) fn cutout_strip(
        &self,
        cutout: Cutout,
        lt: &LayoutTokens,
        tk: &Tokens,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let (scale, bar_h) = (tk.scale, lt.tab.titlebar_height);
        let tab_raise = Self::tab_raise(cutout, window, cx);
        let active_cell = self.tabs.active_bounds.clone();
        let end_cell = self.tabs.strip_end_bounds.clone();
        let tight = Self::strip_stops_at_last_tab(lt, window, cx);
        let left_inset = if self.integrated_title_bar {
            TRAFFIC_LIGHT_INSET
        } else {
            0.0
        };
        let first_active = self.model.active_index() == 0;
        let paint = TabStripPaint {
            frame: cutout.frame,
            strip: cutout.strip_fill,
            edge: cutout.edge,
            edge_width: cutout.edge_width,
        };
        let client_rounded = gpui_kit::component::window_corner_radii(window, cx).top_left > px(0.);
        let total_h = tk.px(bar_h
            + if tight {
                cutout.surface_radius.max(cutout.window_radius)
            } else {
                cutout.surface_radius
            });
        tab_strip_layer(scale, total_h, paint, move |bounds, window| {
            let w_css = (f32::from(bounds.size.width) / scale).max(0.0);
            let active_tab = active_cell.get().map(|b| {
                let l = (f32::from(b.left() - bounds.left()) / scale).max(0.0);
                let r = (f32::from(b.right() - bounds.left()) / scale).min(w_css);
                (l, r)
            });
            let strip_end_x = if tight {
                end_cell
                    .get()
                    .map(|b| (f32::from(b.right() - bounds.left()) / scale + 10.0).min(w_css))
            } else {
                None
            };
            let wr = if !client_rounded || window.is_maximized() {
                0.0
            } else {
                cutout.window_radius
            };
            Some(TabStripShape {
                width: w_css,
                base: bar_h,
                tab_raise,
                window_radius: wr,
                surface_radius: cutout.surface_radius,
                active_tab,
                first_tab_active: first_active,
                tab_radius: cutout.tab_radius,
                tab_fillet: cutout.tab_fillet,
                left_inset,
                strip_end_x,
            })
        })
    }
}

/// The frame's top edge moves the window while no tab strip does. It never
/// covers a pane, so file drags and marquee selection stay untouched.
pub(super) fn frame_drag_strip(
    height: Pixels,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    window_chrome::title_row(height, transparent_black(), false, window, cx)
        .absolute()
        .top(-height)
        .left_0()
        .window_control_area(WindowControlArea::Drag)
}
