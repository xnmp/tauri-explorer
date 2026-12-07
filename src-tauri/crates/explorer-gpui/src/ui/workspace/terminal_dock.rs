//! The window's integrated terminal (`terminal.svelte.ts`, #139): created on
//! first open in the active pane's folder, then hidden and shown without
//! ending its shell. It follows the active pane's folder ("Terminal Follows
//! Explorer") and can lead it ("Explorer Follows Terminal").

use gpui_kit::*;

use super::WorkspaceView;
use crate::domain::toast::ToastKind;
use crate::ui::app_state::AppState;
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

    /// Alt+M T / "Toggle Terminal" (#250): opens and focuses the panel, or
    /// hides it and gives the keyboard back to the files.
    pub(super) fn toggle_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !AppState::get(cx).settings.enable_terminal {
            // The WebView opens the external terminal app here; this shell
            // has none.
            self.show_toast(
                ToastKind::Info,
                "The integrated terminal is off (Settings \u{203a} Experimental)".into(),
                cx,
            );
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
        }
    }

    /// The panel under the panes, while shown.
    /// The docked terminal in the layout's terminal box: Floating Islands
    /// floats it as an island under the panes, inset like them (#1651).
    pub(super) fn render_terminal(
        &self,
        tk: &crate::ui::theme::Tokens,
        lt: &crate::domain::layout::LayoutTokens,
    ) -> Option<AnyElement> {
        if !self.terminal.visible {
            return None;
        }
        let (panel, _) = self.terminal.panel.as_ref()?;
        let [top, right, bottom, left] = lt.terminal_margin;
        let frame = div()
            .id("terminal-island")
            .test_support()
            .flex_none()
            .flex()
            .flex_col()
            .mt(tk.px(top))
            .mr(tk.px(right))
            .mb(tk.px(bottom))
            .ml(tk.px(left))
            .overflow_hidden();
        Some(
            // The panel counter-zooms itself (#419), so its outline and
            // shadows stay their CSS size (`Panel::counter_zoomed`).
            crate::ui::layout::panel(
                frame,
                &lt.terminal.counter_zoomed(tk.scale),
                lt.app.color,
                tk,
            )
            .child(panel.clone())
            .into_any_element(),
        )
    }

    /// The feature flag went off: the panel goes away and its shell ends.
    pub(super) fn terminal_setting_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !AppState::get(cx).settings.enable_terminal && self.terminal.panel.is_some() {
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
