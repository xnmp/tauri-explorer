//! The window's integrated terminal (`terminal.svelte.ts`, #139): created on
//! first open in the active pane's folder, then hidden and shown without
//! ending its shell. It follows the active pane's folder ("Terminal Follows
//! Explorer") and can lead it ("Explorer Follows Terminal").

use gpui_kit::*;

use super::WorkspaceView;
use crate::domain::file_icons::pixel::Picture;
use crate::domain::toast::ToastKind;
use crate::ui::app_state::AppState;
use crate::ui::layout::FrameText;
use crate::ui::terminal::{TerminalEvent, TerminalPanel};

#[derive(Default)]
pub(super) struct TerminalDock {
    panel: Option<(Entity<TerminalPanel>, Subscription)>,
    visible: bool,
}

impl WorkspaceView {
    /// The terminal panel once opened (it survives hiding).
    pub fn terminal(&self) -> Option<Entity<TerminalPanel>> {
        self.terminal.panel.as_ref().map(|(p, _)| p.clone())
    }

    pub fn terminal_visible(&self) -> bool {
        self.terminal.visible && self.terminal.panel.is_some()
    }

    /// "Terminal Here" (Ctrl+`, `general.openTerminal`): with the
    /// integrated terminal on, toggles the panel (#250); with it off, opens
    /// the external terminal app (`terminalApp`) in the active pane's
    /// folder (#237, RM-3), a failure toasting in this window.
    pub(super) fn terminal_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if AppState::get(cx).settings.enable_terminal {
            self.toggle_terminal(window, cx);
        } else {
            let folder = self.active_pane().read(cx).state.path().to_string();
            crate::ui::file_actions::open_terminal(folder, window, cx);
        }
    }

    /// "Toggle Terminal" (#250): opens and focuses the panel, or hides it
    /// and gives the keyboard back to the files. Unavailable while the
    /// integrated terminal is off (`when: enableTerminal`).
    pub(super) fn toggle_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !AppState::get(cx).settings.enable_terminal {
            return;
        }
        if self.terminal_visible() {
            self.hide_terminal(window, cx);
        } else {
            self.open_terminal(window, cx);
        }
    }

    fn open_terminal(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TerminalPanel> {
        let panel = match self.terminal() {
            Some(panel) => panel,
            None => {
                let cwd = self.active_pane().read(cx).state.path().to_string();
                let panel = cx.new(|cx| TerminalPanel::new(cwd, window, cx));
                let sub = cx.subscribe_in(&panel, window, Self::on_terminal_event);
                self.terminal.panel = Some((panel.clone(), sub));
                panel
            }
        };
        self.terminal.visible = true;
        // A theme or folder that changed while it was hidden applies now.
        self.follow_terminal(cx);
        panel.update(cx, |p, cx| p.focus(window, cx));
        cx.notify();
        panel
    }

    fn hide_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Hiding ends a resize where it was; later input of that pointer
        // goes nowhere.
        self.end_terminal_resize(cx);
        self.terminal.visible = false;
        self.focus_active(window, cx);
        cx.notify();
    }

    /// Alt+T (#265): types the selection's paths at the prompt, opening and
    /// focusing the terminal first.
    pub(super) fn insert_paths_into_terminal(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let paths: Vec<String> = self.active_pane().read(cx).state.operation_roots().to_vec();
        if paths.is_empty() {
            return;
        }
        let panel = self.open_terminal(window, cx);
        panel.update(cx, |p, cx| p.insert_paths(paths, cx));
    }

    /// Tells the terminal where the active pane is.
    pub(super) fn follow_terminal(&self, cx: &mut Context<Self>) {
        let Some(panel) = self.terminal() else {
            return;
        };
        if self.at_home(cx) {
            return;
        }
        let path = self.active_pane().read(cx).state.path().to_string();
        panel.update(cx, |p, cx| p.follow(&path, cx));
    }

    fn on_terminal_event(
        &mut self,
        _: &Entity<TerminalPanel>,
        ev: &TerminalEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            TerminalEvent::Hide => self.hide_terminal(window, cx),
            // A folder that is gone shows the pane's own error.
            TerminalEvent::Navigate(path) => self.navigate_active(path, cx),
            TerminalEvent::CdQueued => {
                self.show_toast(ToastKind::Info, crate::ui::terminal::CD_QUEUED.into(), cx)
            }
        }
    }

    /// The panel under the panes, while shown.
    /// The docked terminal in the layout's terminal box: Floating Islands
    /// floats it as an island under the panes, inset like them (#1651).
    pub(super) fn render_terminal(
        &self,
        frame_bottom: [Pixels; 2],
        tk: &crate::ui::theme::Tokens,
        lt: &crate::domain::layout::LayoutTokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.terminal.visible {
            return None;
        }
        let panel = self.terminal()?;
        // Above the panes beside it, for both paint and the press, as the
        // sidebar's handle is.
        let strip =
            deferred(panel.update(cx, |p, cx| p.resize_strip(window, cx).into_any_element()));
        let [top, right, bottom, left] = lt.terminal_margin;
        let frame = div()
            .id("terminal-island")
            .test_support()
            .flex_none()
            .flex()
            .flex_col()
            .overflow_hidden();
        let place = |d: Div| {
            d.flex_none()
                .mt(tk.px(top))
                .mr(tk.px(right))
                .mb(tk.px(bottom))
                .ml(tk.px(left))
        };
        let island = if let Some(cutout) = lt.cutout {
            let open = crate::ui::cutout::opening(
                "terminal-cutout",
                cutout,
                false,
                lt.app.color,
                Default::default(),
                Default::default(),
                panel.into_any_element(),
                tk,
            )
            .flex_none();
            div()
                .flex_none()
                .border_t(tk.px(top))
                .border_r(tk.px(right))
                .border_b(tk.px(bottom))
                .border_l(tk.px(left))
                .rounded_bl(frame_bottom[0])
                .rounded_br(frame_bottom[1])
                .border_color(crate::ui::theme::hsla(cutout.frame))
                .child(
                    div()
                        .id("terminal-island")
                        .test_support()
                        .relative()
                        .flex_none()
                        .child(open)
                        .child(strip),
                )
                .into_any_element()
        } else {
            let island =
                // The panel counter-zooms itself (#419), so its outline and
                // shadows stay their CSS size (`Panel::counter_zoomed`).
                crate::ui::layout::panel(
                    frame,
                    &lt.terminal.counter_zoomed(tk.scale),
                    lt.app.color,
                    tk,
                )
                .child(panel);
            let island = div().relative().flex_none().child(island).child(strip);
            match &lt.frame {
                Some(frame) => {
                    let text = FrameText {
                        title: "Terminal".into(),
                        icon: Some(Picture::Shell),
                        ..Default::default()
                    };
                    place(crate::ui::layout::framed(island, frame, text, tk, cx))
                }
                None => place(div()).child(island),
            }
            .into_any_element()
        };
        Some(island)
    }

    /// Ends the sidebar's drag and every pane's inline-panel drag where
    /// they are (`blur`, a zoom change: `owner.cancel`).
    pub(super) fn end_panel_resizes(&mut self, cx: &mut Context<Self>) {
        self.sidebar_resize.retire(cx);
        let panes: Vec<_> = self.panes.values().cloned().collect();
        for pane in panes {
            pane.update(cx, |p, cx| p.end_panel_resizes(cx));
        }
    }

    /// Ends the panel's resize gesture, saving a moved draft (a window blur
    /// or resize, a zoom change, hiding, the feature turned off).
    pub(super) fn end_terminal_resize(&self, cx: &mut Context<Self>) {
        if let Some(panel) = self.terminal() {
            panel.update(cx, |p, cx| p.end_resize(cx));
        }
    }

    /// The window's viewport changed: a resize begun at another size ends.
    pub(super) fn terminal_viewport_changed(&self, viewport: Size<Pixels>, cx: &mut Context<Self>) {
        if let Some(panel) = self.terminal() {
            panel.update(cx, |p, cx| p.viewport_changed(viewport, cx));
        }
    }

    /// The feature flag went off: the panel goes away and its shell ends;
    /// a published resize draft is kept (`terminal-resize-contract.spec.ts`
    /// "disabling Terminal after a published drag preserves the size").
    pub(super) fn terminal_setting_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !AppState::get(cx).settings.enable_terminal && self.terminal.panel.is_some() {
            self.end_terminal_resize(cx);
            let had_focus = self
                .terminal()
                .is_some_and(|p| p.read(cx).focus_handle().contains_focused(window, cx));
            self.terminal = TerminalDock::default();
            if had_focus {
                self.focus_active(window, cx);
            }
            cx.notify();
        }
    }
}
