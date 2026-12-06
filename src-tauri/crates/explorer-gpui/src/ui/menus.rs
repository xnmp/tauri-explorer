//! File-list context menu (`ContextMenu.svelte`; spec § 10).
//!
//! [`file_menu_entries`] decides what the menu offers; [`FileMenu`] draws it
//! the way the WebView does (220px minimum, 9/14px rows, 16px radius,
//! plain-text hints, Delete in the critical colour). gpui-component's
//! `PopupMenu` fixes its row height and container radius and opens from the
//! keyboard at its trigger's corner, so the file list draws its own.

use gpui_kit::base::actions::{Cancel, Confirm, SelectDown, SelectUp};
use gpui_kit::base::TestTextExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::commands::{display_shortcut, CommandId};
use crate::domain::menu::{self, MenuEntry, MenuItem};
use crate::domain::navigation::ViewMode;
use crate::ui::actions::{self, Run};
use crate::ui::app_state::AppState;
use crate::ui::icons::{artwork_image, glyph};
use crate::ui::pane::PaneView;
use crate::ui::theme::Tokens;

/// Copies the selected entries' paths as text.
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub struct CopyPath;

/// Adds or removes a folder bookmark.
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub struct ToggleBookmark(pub String);

/// What a file-menu item runs.
#[derive(Debug, Clone, PartialEq)]
pub enum MenuCommand {
    Run(CommandId),
    CopyPath,
    ToggleBookmark(String),
}

impl MenuCommand {
    fn action(&self) -> Box<dyn Action> {
        match self {
            MenuCommand::Run(id) => Box::new(Run(*id)),
            MenuCommand::CopyPath => Box::new(CopyPath),
            MenuCommand::ToggleBookmark(p) => Box::new(ToggleBookmark(p.clone())),
        }
    }
}

/// What the menu needs, read from the pane before building.
#[derive(Debug, Clone)]
pub struct MenuModel {
    pub selected: Vec<(String, bool)>,
    pub view: ViewMode,
    pub show_hidden: bool,
    pub bookmarked: bool,
    pub can_paste: bool,
}

impl MenuModel {
    pub fn of(pane: &PaneView, cx: &App) -> Self {
        let selected = pane.state.selected_entries();
        let state = AppState::get(cx);
        let bookmarked = selected
            .first()
            .is_some_and(|(p, _)| state.store.is_bookmarked(p));
        Self {
            selected,
            view: pane.state.view,
            show_hidden: pane.state.show_hidden(),
            bookmarked,
            // Another program's files may be on the OS clipboard, which
            // only a read can tell: Paste is always offered, as in the
            // WebView, and reports when there is nothing to paste.
            can_paste: true,
        }
    }
}

/// The menu for the current selection. `hint` gives a command's live
/// shortcut in WebView spelling.
pub fn file_menu_entries(
    model: &MenuModel,
    hint: impl Fn(CommandId) -> Option<String>,
) -> Vec<MenuEntry<MenuCommand>> {
    use MenuEntry::{Item, Label, Separator};
    let cmd =
        |label: &str, id: CommandId| MenuItem::new(label, MenuCommand::Run(id)).hint(hint(id));
    let entries = match model.selected.as_slice() {
        [] => vec![
            Item(cmd("Paste", CommandId::Paste).disabled(!model.can_paste)),
            Separator,
            Item(cmd("New folder", CommandId::NewFolder)),
            Item(cmd("New file", CommandId::NewFile)),
            Separator,
            Label("View".into()),
            Item(cmd("Details", CommandId::ViewDetails).checked(model.view == ViewMode::Details)),
            Item(cmd("List", CommandId::ViewList).checked(model.view == ViewMode::List)),
            Item(cmd("Tiles", CommandId::ViewTiles).checked(model.view == ViewMode::Tiles)),
            Separator,
            Item(cmd("Show hidden files", CommandId::ToggleHidden).checked(model.show_hidden)),
        ],
        [(path, is_dir)] => {
            let mut out = Vec::new();
            if !*is_dir {
                out.extend([Item(cmd("Open", CommandId::OpenSelected)), Separator]);
            }
            out.extend([
                Item(cmd("Cut", CommandId::Cut)),
                Item(cmd("Copy", CommandId::Copy)),
                Item(MenuItem::new("Copy Path", MenuCommand::CopyPath)),
                Separator,
                Item(cmd("Rename", CommandId::Rename)),
                Item(cmd("Delete", CommandId::Delete).danger()),
            ]);
            if *is_dir {
                let label = if model.bookmarked {
                    "Remove Bookmark"
                } else {
                    "Add to Bookmarks"
                };
                out.extend([
                    Separator,
                    Item(MenuItem::new(
                        label,
                        MenuCommand::ToggleBookmark(path.clone()),
                    )),
                ]);
            }
            out
        }
        _ => vec![
            Item(cmd("Cut", CommandId::Cut)),
            Item(cmd("Copy", CommandId::Copy)),
            Separator,
            Item(cmd("Rename", CommandId::Rename)),
            Item(cmd("Delete", CommandId::Delete).danger()),
        ],
    };
    menu::tidy(entries)
}

/// An open file-list menu. It emits [`DismissEvent`] when it closes, and
/// runs its commands on `target` (the list's focus), as the rows would.
pub struct FileMenu {
    entries: Vec<MenuEntry<MenuCommand>>,
    selected: Option<usize>,
    focus: FocusHandle,
    target: FocusHandle,
}

impl EventEmitter<DismissEvent> for FileMenu {}

impl Focusable for FileMenu {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// The key context gpui-component binds Up/Down/Enter/Escape in.
const MENU_CONTEXT: &str = "PopupMenu";

impl FileMenu {
    pub fn new(
        entries: Vec<MenuEntry<MenuCommand>>,
        target: FocusHandle,
        from_keyboard: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        // The keyboard lands on the first row; a pointer leaves none lit.
        let selected = from_keyboard
            .then(|| menu::step(&entries, None, 1))
            .flatten();
        Self {
            entries,
            selected,
            focus: cx.focus_handle(),
            target,
        }
    }

    fn run(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(MenuEntry::Item(item)) = self.entries.get(ix) else {
            return;
        };
        if item.disabled {
            return;
        }
        let action = item.command.action();
        self.close(window, cx);
        self.target.dispatch_action(action.as_ref(), window, cx);
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.target.focus(window, cx);
        cx.emit(DismissEvent);
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        self.selected = menu::step(&self.entries, self.selected, by);
        cx.notify();
    }
}

impl Render for FileMenu {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = Tokens::get(cx);
        let surface = tk.c(|t| t.acrylic.over(t.background));
        let hover = tk.c(|t| t.hover.over(t.acrylic.over(t.background)));
        let lit = tk.c(|t| t.pressed.over(t.acrylic.over(t.background)));
        let flyout = BoxShadow {
            color: hsla(0., 0., 0., if tk.t.dark { 0.4 } else { 0.14 }),
            offset: point(px(0.), tk.px(8.)),
            blur_radius: tk.px(16.),
            spread_radius: px(0.),
            inset: false,
        };
        div()
            .id("popup-menu")
            .test_support()
            .key_context(MENU_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &SelectUp, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &SelectDown, _, cx| this.step(1, cx)))
            .on_action(cx.listener(|this, _: &Confirm, w, cx| {
                if let Some(ix) = this.selected {
                    this.run(ix, w, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Cancel, w, cx| this.close(w, cx)))
            .on_mouse_down_out(cx.listener(|this, _, w, cx| this.close(w, cx)))
            .occlude()
            .flex()
            .flex_col()
            .min_w(tk.px(220.))
            .max_w(tk.px(360.))
            .p(tk.px(6.))
            .rounded(tk.px(16.))
            .bg(surface)
            .border_1()
            .border_color(tk.c(|t| t.surface_stroke.over(t.background)))
            .shadow(vec![flyout])
            .font_family(crate::ui::theme::UI_FONT)
            .text_size(tk.px(13.))
            .line_height(relative(1.5))
            .text_color(tk.c(|t| t.text_primary))
            .children(self.entries.iter().enumerate().map(|(ix, entry)| {
                match entry {
                    MenuEntry::Separator => div()
                        .id(ix)
                        .h(px(1.))
                        .my(tk.px(4.))
                        .mx(tk.px(8.))
                        .bg(tk.c(|t| t.divider))
                        .into_any_element(),
                    MenuEntry::Label(label) => {
                        let upper = label.to_uppercase();
                        div()
                            .id(ix)
                            .pt(tk.px(6.))
                            .pb(tk.px(4.))
                            .px(tk.px(14.))
                            .text_size(tk.px(10.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(tk.c(|t| t.text_tertiary))
                            .child(upper.clone().test_text(upper))
                            .into_any_element()
                    }
                    MenuEntry::Item(item) => {
                        let selected = self.selected == Some(ix);
                        let text = if item.disabled {
                            tk.c(|t| t.text_tertiary)
                        } else if item.danger {
                            tk.c(|t| t.critical)
                        } else {
                            tk.c(|t| t.text_primary)
                        };
                        div()
                            .id(ix)
                            .test_support()
                            .flex()
                            .items_center()
                            .gap(tk.px(12.))
                            .px(tk.px(14.))
                            .py(tk.px(9.))
                            .rounded(tk.px(8.))
                            .text_color(text)
                            .when(selected, |d| d.bg(lit))
                            .when(!item.disabled, |d| {
                                d.cursor_pointer()
                                    .hover(move |s| s.bg(hover))
                                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                                        if this.selected != Some(ix) {
                                            this.selected = Some(ix);
                                            cx.notify();
                                        }
                                    }))
                                    .on_click(
                                        cx.listener(move |this, _, w, cx| this.run(ix, w, cx)),
                                    )
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .whitespace_nowrap()
                                    .child(item.label.clone().test_text(item.label.clone())),
                            )
                            .when_some(item.hint.clone(), |d, hint| {
                                d.child(
                                    div()
                                        .text_size(tk.px(12.))
                                        .text_color(tk.c(|t| t.text_tertiary))
                                        .child(hint.clone().test_text(hint)),
                                )
                            })
                            .when(item.checked == Some(true), |d| {
                                d.child(artwork_image(
                                    glyph("check", tk.t.accent),
                                    f32::from(tk.px(12.)),
                                ))
                            })
                            .into_any_element()
                    }
                }
            }))
    }
}

/// A command's live shortcut in WebView spelling ("Ctrl+X"), for hints
/// (`getCommandShortcut`).
pub fn hint(cx: &App) -> impl Fn(CommandId) -> Option<String> + '_ {
    move |id| actions::shortcut(cx, id).map(|keys| display_shortcut(&keys))
}

#[cfg(test)]
mod tests {
    use super::{file_menu_entries, MenuCommand, MenuModel};
    use crate::domain::commands::CommandId;
    use crate::domain::menu::{MenuEntry, MenuItem};
    use crate::domain::navigation::ViewMode;

    fn model(selected: &[(&str, bool)]) -> MenuModel {
        MenuModel {
            selected: selected.iter().map(|(p, d)| (p.to_string(), *d)).collect(),
            view: ViewMode::Details,
            show_hidden: false,
            bookmarked: false,
            can_paste: false,
        }
    }

    fn labels(entries: &[MenuEntry<MenuCommand>]) -> Vec<String> {
        entries
            .iter()
            .map(|e| match e {
                MenuEntry::Item(i) => i.label.clone(),
                MenuEntry::Separator => "-".into(),
                MenuEntry::Label(l) => format!("[{l}]"),
            })
            .collect()
    }

    #[test]
    fn a_file_offers_open_then_clipboard_then_rename_and_a_danger_delete() {
        let entries = file_menu_entries(&model(&[("/a/x.txt", false)]), |id| {
            (id == CommandId::Cut).then(|| "Ctrl+X".to_string())
        });
        assert_eq!(
            labels(&entries),
            [
                "Open",
                "-",
                "Cut",
                "Copy",
                "Copy Path",
                "-",
                "Rename",
                "Delete"
            ]
        );
        let item = |label: &str| match entries
            .iter()
            .find(|e| matches!(e, MenuEntry::Item(i) if i.label == label))
        {
            Some(MenuEntry::Item(i)) => i.clone(),
            _ => panic!("{label}"),
        };
        assert!(item("Delete").danger);
        assert!(!item("Rename").danger);
        assert_eq!(item("Cut").hint.as_deref(), Some("Ctrl+X"));
        assert_eq!(item("Copy Path").hint, None);
    }

    #[test]
    fn a_folder_offers_its_bookmark_toggle_and_the_background_offers_views() {
        let folder = file_menu_entries(&model(&[("/a/d", true)]), |_| None);
        assert_eq!(labels(&folder).first().map(String::as_str), Some("Cut"));
        assert!(folder.contains(&MenuEntry::Item(MenuItem::new(
            "Add to Bookmarks",
            MenuCommand::ToggleBookmark("/a/d".into())
        ))));
        let background = file_menu_entries(&model(&[]), |_| None);
        assert_eq!(
            labels(&background),
            [
                "Paste",
                "-",
                "New folder",
                "New file",
                "-",
                "[View]",
                "Details",
                "List",
                "Tiles",
                "-",
                "Show hidden files"
            ]
        );
        assert!(
            matches!(&background[0], MenuEntry::Item(i) if i.disabled),
            "nothing to paste"
        );
        assert!(matches!(&background[6], MenuEntry::Item(i) if i.checked == Some(true)));
    }
}
