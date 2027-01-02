//! A pane with panels inside it, on a layout of cutouts (Frame, #2628): each
//! panel and the files get an opening of their own, and the notches the
//! workspace draws over the whole pane cut into whichever lie under them.

use super::*;
use crate::domain::inline_panels::Widths;
use crate::domain::layout::Cutout;
use crate::domain::theme::Rgba;
use crate::ui::cutout::{opening, NotchBounds, NotchHints, NOTCH_PAD};

/// The frame between a pane's panels and its files.
pub(super) const PANEL_GAP: f32 = 10.0;

#[derive(Default)]
pub(crate) struct PaneCutout {
    pub has_top: bool,
    pub has_bottom: bool,
    pub notches: NotchBounds,
}

impl PaneCutout {
    /// Whether any notch is cut into the pane's top edge.
    pub fn notched(&self) -> bool {
        self.has_top || self.notches.top_right.get().is_some()
    }
}

impl PaneView {
    /// Whether Miller columns or the SCM panel stand left of the files.
    pub(crate) fn has_inline_left(&self, cx: &App) -> bool {
        (!self.miller_hoisted && !self.miller_specs(cx).is_empty()) || self.scm_panel(cx).is_some()
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn cutout_row(
        &self,
        cutout: Cutout,
        under: Rgba,
        widths: &Widths,
        miller: Option<AnyElement>,
        scm: Option<Stateful<Div>>,
        main: AnyElement,
        tk: &Tokens,
        window: &mut Window,
    ) -> Div {
        let frame = hsla(cutout.frame);
        // The Miller columns' own width takes in the frame after them.
        let scm_width = widths.scm.map_or(0.0, |w| w + PANEL_GAP);
        let left = widths.miller.unwrap_or(0.0) + scm_width;
        let PaneCutout {
            has_top,
            has_bottom,
            notches,
        } = &self.cutout;
        if notches.before_files.replace(left) != left {
            crate::ui::redraw_after_frame(window);
        }
        let under_notch = |el: AnyElement| {
            div()
                .h_full()
                .flex()
                .flex_col()
                .when(*has_top, |d| {
                    d.border_t(tk.px(cutout.notch_height)).border_color(frame)
                })
                .child(div().flex().flex_col().flex_1().min_h_0().child(el))
        };
        let reaches_files = notches
            .top_left
            .get()
            .is_none_or(|b| f32::from(b.size.width) / tk.scale - left > NOTCH_PAD);
        let scm = scm.map(|scm| {
            let id = SharedString::from(format!("scm-cutout-{}", self.id));
            let none = (Default::default(), Default::default());
            let open = opening(
                id,
                cutout,
                false,
                under,
                none.0,
                none.1,
                scm.into_any_element(),
                tk,
            );
            under_notch(
                div()
                    .flex()
                    .flex_col()
                    .size_full()
                    .border_r(tk.px(PANEL_GAP))
                    .border_color(frame)
                    .child(open)
                    .into_any_element(),
            )
        });
        let files = opening(
            SharedString::from(format!("pane-main-cutout-{}", self.id)),
            cutout,
            self.active,
            under,
            Default::default(),
            NotchHints {
                measured: Some(notches.clone()),
                top_left_offset_x: left,
                reserve_top: notches.top_right.get().is_some() || *has_top && reaches_files,
                reserve_bottom: *has_bottom,
            },
            main,
            tk,
        );
        div()
            .size_full()
            .flex()
            .children(miller.map(under_notch))
            .children(scm)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(files),
            )
    }
}
