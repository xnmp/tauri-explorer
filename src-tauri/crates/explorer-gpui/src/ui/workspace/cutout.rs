//! How the workspace draws a layout of cutouts (Frame, #2628): each pane in an
//! opening with its chrome in the notches, and the glass tab strip over the
//! frame. What the layout asks for comes from its tokens (`domain::layout`).

use super::*;
use crate::domain::cutout_shape::{tab_in_view, TabStripPaint, TabStripShape};
use crate::domain::layout::{Cutout, PaneTitlePlace, TabStripExtent};
use crate::domain::tab_strip::TAB_BLEED;
use crate::domain::titlebar::TRAFFIC_LIGHT_INSET;
use crate::ui::cutout::{opening, overlay_notches, tab_strip_layer, NotchHints, OpeningNotches};
use crate::ui::{motion, window_chrome};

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

/// A notch's address: as wide as its crumbs, or for typing as the path it
/// opens with, where there is room. Its width glides from one to the other,
/// and the notch, cut to fit it, with it (#2692).
pub(super) fn address_box(
    address: AnyElement,
    typing: bool,
    path: &str,
    measure: &NavMeasure,
    tk: &Tokens,
) -> AnyElement {
    if typing {
        let text = path.chars().count() as f32 * 7.5 + 40.0;
        measure.typed.set(text.clamp(280., 560.));
    }
    let (crumbs, typed) = (px(measure.crumbs.get()), tk.px(measure.typed.get()));
    let grow = SpringAnimation::new(motion::GROW)
        .to(typing)
        .with_epsilon(0.002);
    div()
        .flex()
        .min_w_0()
        .child(address)
        .with_spring("address-box", grow, move |el, grown| match grown.0 {
            t if t <= 0. && !typing => el,
            t => el.w(crumbs + (typed - crumbs) * t),
        })
        .into_any_element()
}

impl WorkspaceView {
    /// `files` in an opening with its notches. Where panels stand beside a
    /// lone pane's files each has its own opening (`PaneView::cutout_row`),
    /// and the notches lie over them all.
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
        let home = self.pane_at_home(id, cx);
        let files = match home && pane.cutout.has_bottom {
            true => (div().size_full())
                .pb(tk.px(cutout.status_notch_height))
                .child(files)
                .into_any_element(),
            false => files,
        };
        let cutout = Cutout {
            notch_height: pane.cutout.top_height,
            ..cutout
        };
        let noted = pane.cutout.notches.clone();
        let panels = !home && pane.has_inline_left(cx);
        if panels && pane.cutout.apart {
            return overlay_notches(name, cutout, files, notches, noted, tk);
        }
        if !panels {
            noted.before_files.set(0.0);
        }
        let focused = id == self.model.active_pane();
        let under = lt.app.color;
        opening(
            name,
            cutout,
            focused,
            under,
            notches,
            NotchHints {
                noted: Some(noted),
                clears_top: panels,
                ..Default::default()
            },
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
        shown.then(|| {
            pane_title::notch(self.title_name(id, this, active, None, cx), tk).into_any_element()
        })
    }

    /// Whether the strip ends after its last button, leaving the desktop
    /// beside it: there is nothing at its far end, and the window can be seen
    /// through.
    pub(super) fn strip_stops_at_last_tab(lt: &LayoutTokens, window: &Window, cx: &App) -> bool {
        lt.placement.tab_strip_extent == TabStripExtent::TightWhenNoControls
            && !window_chrome::draws_controls(cx)
            && Self::see_through(lt, window, cx)
    }

    /// How far the open tab rises above the strip: only where the desktop
    /// shows beside it, as an opaque window's strip fills the row to the top.
    pub(super) fn tab_raise(lt: &LayoutTokens, window: &Window, cx: &App) -> f32 {
        let cutout = lt.cutout.filter(|_| Self::see_through(lt, window, cx));
        cutout.map_or(0., |c| c.tab_raise)
    }

    /// Whether the desktop shows through the window's body: it does not
    /// under reduced transparency, whatever the window was made with.
    fn see_through(lt: &LayoutTokens, window: &Window, cx: &App) -> bool {
        lt.app.color.3 < 255 && layout::window_material(window, cx).is_some()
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
        let tab_raise = Self::tab_raise(lt, window, cx);
        let active_cell = self.tabs.active_bounds.clone();
        let end_cell = self.tabs.strip_end_bounds.clone();
        let tight = Self::strip_stops_at_last_tab(lt, window, cx);
        let left_inset = if self.integrated_title_bar {
            TRAFFIC_LIGHT_INSET
        } else {
            0.0
        };
        let view_cell = self.tabs.view_bounds.clone();
        let first_tab_active = self.tabs.first_joined.get();
        let paint = TabStripPaint {
            frame: cutout.frame,
            strip: cutout.strip_fill,
            edge: cutout.edge,
            edge_width: cutout.edge_width,
        };
        let window_radius =
            f32::from(crate::ui::cutout::window_corners(lt, window, cx).top_left) / scale;
        let total_h = tk.px(bar_h
            + if tight {
                cutout.surface_radius.max(cutout.window_radius)
            } else {
                cutout.surface_radius
            });
        tab_strip_layer(scale, total_h, paint, move |bounds, _| {
            let w_css = (f32::from(bounds.size.width) / scale).max(0.0);
            let css = |x: Pixels| f32::from(x - bounds.left()) / scale;
            // What the scrolled strip shows of the open tab, if anything.
            let (start, end) = (view_cell.get()).map_or((0.0, w_css), |v| {
                (css(v.left()), css(v.right()) - TAB_BLEED)
            });
            let active_tab = (active_cell.get())
                .and_then(|b| tab_in_view((css(b.left()), css(b.right())), (start, end)));
            let strip_end_x = if tight {
                end_cell
                    .get()
                    .map(|b| (f32::from(b.right() - bounds.left()) / scale + 10.0).min(w_css))
            } else {
                None
            };
            Some(TabStripShape {
                width: w_css,
                base: bar_h,
                tab_raise,
                window_radius,
                surface_radius: cutout.surface_radius,
                active_tab,
                first_tab_active,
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
