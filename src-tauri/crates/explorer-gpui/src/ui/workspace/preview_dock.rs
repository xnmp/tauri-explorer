//! The preview docked beside the panes.

use super::*;

impl WorkspaceView {
    /// The width or height the preview's box asks for docked at `position`,
    /// and what parts it from the panes.
    pub(super) fn dock_size(
        &self,
        position: DockPosition,
        settings: &Settings,
        tk: &Tokens,
        lt: &LayoutTokens,
        cx: &App,
    ) -> (Pixels, Pixels) {
        let size = tk.px(preview::current_dock_size(
            self.preview.read(cx),
            settings,
            position,
        ));
        // `.preview-island` is sized by the dock inside it, so the layout's
        // border adds to the dock's size (Floating Islands: 2px).
        let size = size + layout::len(tk, lt.preview.border.map_or(0.0, |b| b.width)) * 2.;
        // A frame adds its own edges, and above and below its titles' room.
        let size = match (&lt.frame, position.is_vertical()) {
            (Some(frame), true) => size + layout::frame_extra(frame, tk).1,
            (Some(frame), false) => size + layout::frame_extra(frame, tk).0,
            (None, _) => size,
        };
        // Stacked frames stand apart by their titles' reach.
        let reaches = lt.frame.is_some_and(|f| layout::frame_reach(&f) > 0.0);
        let gap = if reaches && position.is_vertical() {
            0.0
        } else {
            lt.gap
        };
        (size, tk.px(gap))
    }

    /// The file area with the preview docked at its edge. While the preview
    /// is fullscreen its slot stays as an empty spacer, so the panes keep
    /// their size, and the preview itself is returned for the overlay.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_preview_dock(
        &self,
        files: AnyElement,
        single_tab_controls: Option<AnyElement>,
        settings: &Settings,
        tk: &Tokens,
        lt: &LayoutTokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (AnyElement, Option<Entity<PreviewView>>) {
        let fullscreen = self.preview.read(cx).is_fullscreen();
        let over = fullscreen.then(|| self.preview.clone());
        if !settings.show_preview_pane {
            return (
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(files)
                    .into_any_element(),
                over,
            );
        }
        let position = preview::dock_position(settings, window);
        let (size, gap) = self.dock_size(position, settings, tk, lt, cx);
        // A top or bottom dock keeps its preferred height but yields to the
        // file list's 120px floor in a short window (`min(preferred,
        // max(4px, 100% - 120px))`, #699): it shrinks in the flex layout, so
        // nothing feeds back into the saved height.
        let place = |d: Div| {
            if position.is_vertical() {
                d.h(size).w_full().flex_shrink(1.).min_h(tk.px(DOCK_LEAST))
            } else {
                d.flex_none().w(size).h_full()
            }
        };
        let slot = if let Some(cutout) = lt.cutout {
            let preview_notch = (lt.placement.preview_header
                == crate::domain::layout::PreviewHeaderPlace::TopLeftNotch
                && !fullscreen)
                .then(|| self.preview.read(cx).notch_header(tk))
                .flatten();
            let controls_notch = matches!(position, DockPosition::Right | DockPosition::Top)
                .then_some(single_tab_controls)
                .flatten();
            let inner = div()
                .id("preview-dock")
                .test_support()
                .size_full()
                .when(!fullscreen, |d| d.child(self.preview.clone()))
                .into_any_element();
            let open = crate::ui::cutout::opening(
                "preview-cutout",
                cutout,
                false,
                lt.app.color,
                crate::ui::cutout::OpeningNotches {
                    top_left: preview_notch,
                    top_right: controls_notch,
                    bottom_right: None,
                    top_left_room: None,
                },
                Default::default(),
                inner,
                tk,
            );
            open.into_any_element()
        } else {
            let slot = div()
                .size_full()
                .id("preview-dock")
                .test_support()
                .when(!fullscreen, |d| d.child(self.preview.clone()));
            // `.preview-island`: the layout's preview box.
            let slot = layout::panel(slot, &lt.preview, lt.app.color, tk);
            match &lt.frame {
                Some(frame) => {
                    let text = FrameText {
                        title: "Preview".into(),
                        icon: Some(Picture::Image),
                        grip: Some(PaneGrip::preview(cx.weak_entity())),
                        ..Default::default()
                    };
                    layout::framed(slot, frame, text, tk, cx)
                        .size_full()
                        .id("preview-box")
                        .test_support()
                        .into_any_element()
                }
                None => slot.into_any_element(),
            }
        };
        let strip = (!fullscreen).then(|| {
            let strip = |p: &mut PreviewView, cx: &mut Context<_>| {
                p.resize_strip(position, window, cx).into_any_element()
            };
            // Above the panes beside it, as the sidebar's handle is.
            deferred(self.preview.update(cx, strip))
        });
        let slot = place(div()).relative().child(slot).children(strip);
        let files = if position.is_vertical() {
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .min_h(tk.px(DOCK_FILE_FLOOR))
                .child(files)
                .into_any_element()
        } else {
            files
        };
        let row = div()
            .flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .when(lt.cutout.is_none(), |d| d.gap(gap));
        let row = self.pane_drop.record_dock_room(row);
        let spacer = lt.cutout.map(|c| {
            div()
                .flex_none()
                .when(position.is_vertical(), |d| d.h(gap).w_full())
                .when(!position.is_vertical(), |d| d.w(gap).h_full())
                .bg(theme::hsla(c.frame))
        });
        let body = match position {
            DockPosition::Right => row.child(files).children(spacer).child(slot),
            DockPosition::Bottom => row.flex_col().child(files).children(spacer).child(slot),
            DockPosition::Top => row.flex_col().child(slot).children(spacer).child(files),
        };
        (body.into_any_element(), over)
    }
}
