//! A pane with panels inside it, on a layout of cutouts (Frame, #2628). A
//! lone pane's panels and files get an opening each, and the notches the
//! workspace draws over the whole pane cut into whichever lie under them. In
//! a split they share the pane's one opening, so that what belongs together
//! stands together (#2700).

use super::*;
use crate::domain::inline_panels::Widths;
use crate::domain::layout::Cutout;
use crate::domain::theme::Rgba;
use crate::ui::cutout::{opening, NotchBounds, NotchHints, NOTCH_CLEAR, NOTCH_PAD};

/// The frame between a pane's panels and its files.
pub(super) const PANEL_GAP: f32 = 10.0;

#[derive(Default)]
pub(crate) struct PaneCutout {
    pub has_top: bool,
    pub has_bottom: bool,
    /// How tall the notches in the pane's top edge are, in design pixels.
    pub top_height: f32,
    /// Whether each panel has an opening of its own.
    pub apart: bool,
    pub notches: NotchBounds,
}

impl PaneCutout {
    /// Whether any notch is cut into the pane's top edge.
    pub fn notched(&self) -> bool {
        self.has_top || self.notches.top_right.get().is_some()
    }
}

impl PaneCutout {
    /// How far the status bar's notch reaches in from the right.
    pub(super) fn status_width(&self, tk: &Tokens) -> Pixels {
        (self.notches.bottom_right.get()).map_or(px(0.), |b| b.size.width + tk.px(NOTCH_CLEAR))
    }
}

impl PaneView {
    /// The height of the status bar's notch in this pane, in design pixels:
    /// the files run down beside it, and their lists end above it.
    pub(super) fn notch_room(&self) -> f32 {
        (self.layout.as_ref().and_then(|lt| lt.cutout))
            .filter(|_| self.cutout.has_bottom)
            .map_or(0.0, |c| c.status_notch_height)
    }

    /// A scroller of files with its bar, which ends above that notch.
    pub(super) fn with_vertical<H: gpui_kit::base::ScrollbarHandle + Clone>(
        &self,
        files: impl IntoElement,
        id: &'static str,
        handle: &H,
        tk: &Tokens,
    ) -> AnyElement {
        let above = tk.px(self.notch_room());
        crate::ui::scrollbar::with_vertical_above(above, files, id, handle, tk)
    }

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
        let PaneCutout {
            has_top,
            top_height,
            apart,
            notches,
            ..
        } = &self.cutout;
        let cutout = Cutout {
            notch_height: *top_height,
            ..cutout
        };
        // The Miller columns' own width takes in the frame after them.
        let gap = if *apart { PANEL_GAP } else { 0.0 };
        let scm_width = widths.scm.map_or(0.0, |w| w + gap);
        let left = widths.miller.unwrap_or(0.0) + scm_width;
        if notches.before_files.replace(left) != left {
            crate::ui::redraw_after_frame(window);
        }
        let under_notch = |el: AnyElement| {
            div()
                .h_full()
                .flex()
                .flex_col()
                .when(*has_top, |d| {
                    d.border_t(tk.px(cutout.notch_height))
                        .border_color(if *apart { frame } else { transparent_black() })
                })
                .child(div().flex().flex_col().flex_1().min_h_0().child(el))
        };
        let reaches_files = notches
            .top_left
            .get()
            .is_none_or(|b| f32::from(b.size.width) / tk.scale - left > NOTCH_PAD);
        let reserve_top = notches.top_right.get().is_some() || *has_top && reaches_files;
        if !apart {
            // A line down the whole opening before each that follows another.
            let line = tk.c(|t| t.divider);
            let parted = miller.is_some();
            return div()
                .size_full()
                .flex()
                .children(miller.map(under_notch))
                .children(scm.map(|scm| {
                    (under_notch(scm.into_any_element()))
                        .when(parted, |d| d.border_l_1().border_color(line))
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .border_l_1()
                        .border_color(line)
                        .when(reserve_top, |d| d.pt(tk.px(cutout.notch_height)))
                        .child(main),
                );
        }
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
                reserve_top,
                ..Default::default()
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
