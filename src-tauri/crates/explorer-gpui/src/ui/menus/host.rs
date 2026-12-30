//! Floating menu host for surfaces no pane owns (such as the sidebar).

use gpui_kit::*;

use super::{FileMenu, MenuCommand, MenuStyle};
use crate::domain::menu::MenuEntry;
use crate::ui::theme::Tokens;

/// Holds an open [`FileMenu`] for a surface no pane owns (the sidebar):
/// drawn where the host is rendered, so the menu's
/// [`MenuCommand::Dispatch`] actions bubble through the host's ancestors.
/// It closes on a choice, Escape or a press outside, and focus goes back
/// where it was when it opened.
#[derive(Default)]
pub struct MenuHost {
    open: Option<(Entity<FileMenu>, Point<Pixels>, Subscription)>,
    /// Focus to return to when nothing was focused on open.
    fallback: Option<FocusHandle>,
}

impl MenuHost {
    /// Opens `entries` at `at` (window coordinates), replacing any menu
    /// this host shows. `from_keyboard` lights the first item.
    pub fn show(
        &mut self,
        entries: Vec<MenuEntry<MenuCommand>>,
        style: MenuStyle,
        at: Point<Pixels>,
        from_keyboard: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A caret picker over a folder without subfolders still opens, as
        // the WebView's does: no card, but its backdrop takes the next
        // press and its separator shows it open (`CaretPicker.svelte`).
        if entries.is_empty() && style != MenuStyle::Caret {
            return;
        }
        // Back to where focus was, not to a menu this host replaces.
        let target = match (&self.open, window.focused(cx)) {
            (Some((menu, _, _)), _) => menu.read(cx).target.clone(),
            (None, Some(focused)) => focused,
            (None, None) => self
                .fallback
                .get_or_insert_with(|| cx.focus_handle())
                .clone(),
        };
        let menu = cx.new(|cx| FileMenu::styled(entries, style, target, from_keyboard, window, cx));
        let sub = cx.subscribe(&menu, |this, _, _: &DismissEvent, cx| {
            this.open = None;
            cx.notify();
        });
        menu.focus_handle(cx).focus(window, cx);
        self.open = Some((menu, at, sub));
        cx.notify();
    }

    /// The open menu, if any.
    pub fn menu(&self) -> Option<&Entity<FileMenu>> {
        self.open.as_ref().map(|(m, _, _)| m)
    }
}

impl Render for MenuHost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = Tokens::get(cx);
        div().children(self.open.as_ref().map(|(menu, at, _)| {
            let margin = tk.px(menu.read(cx).style.window_margin());
            deferred(
                gpui_kit::base::Positioner::corner(Anchor::TopLeft, *at)
                    .margin(margin)
                    .child(menu.clone()),
            )
            .with_priority(1)
        }))
    }
}
