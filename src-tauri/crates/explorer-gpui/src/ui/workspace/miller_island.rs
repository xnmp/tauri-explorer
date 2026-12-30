//! A lone pane's Miller columns in an island of their own, on Floating
//! Islands (`millerHoistedToIsland`, #434, #2634).

use super::*;
use crate::domain::inline_panels;

impl WorkspaceView {
    /// `body` (the panes and the preview) with `pane`'s island before it,
    /// which gives way in a narrow window as the columns inside a pane do.
    pub(super) fn beside_miller_island(
        &self,
        pane: PaneId,
        body: Div,
        settings: &Settings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let (tk, lt) = (Tokens::in_window(window, cx), layout::tokens(window, cx));
        let gap = tk.px(lt.gap);
        let position = preview::dock_position(settings, window);
        let docked = settings.show_preview_pane && !position.is_vertical();
        let dock = match docked {
            true => self.dock_size(position, settings, &tk, &lt, cx),
            false => (px(0.), px(0.)),
        };
        let view = cx.entity();
        let row = container_query(move |size, window, cx| {
            let room = size.width - gap - dock.0 - dock.1;
            let island = view.update(cx, |ws, cx| ws.miller_island(pane, room, window, cx));
            div()
                .flex()
                .size_full()
                .gap(gap)
                .children(island)
                .child(body)
        });
        div().flex_1().min_w_0().child(row)
    }

    fn miller_island(
        &mut self,
        id: PaneId,
        room: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (tk, lt) = (Tokens::in_window(window, cx), layout::tokens(window, cx));
        let room = f32::from(room) / tk.scale;
        let pane = self.panes.get(&id)?.clone();
        let columns = pane.update(cx, |p, cx| {
            let width = inline_panels::widths(room, Some(p.miller_width(cx)), None).miller;
            p.render_miller(&tk, &lt, window, width, cx)
        })?;
        let island = div()
            .id("miller-island")
            // Beside the pane, its file commands work from here too.
            .key_context(actions::PANE)
            .test_support()
            .flex()
            .flex_none()
            .h_full()
            .overflow_hidden();
        let island = (self.pane_drop).record(island, id, lt.miller.border, &tk);
        let island = layout::panel(island, &lt.miller, lt.app.color, &tk);
        Some(island.child(columns).into_any_element())
    }
}
