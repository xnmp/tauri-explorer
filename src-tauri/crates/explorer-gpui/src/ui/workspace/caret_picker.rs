//! The breadcrumb caret picker (`CaretPicker.svelte`, `NavigationBar.svelte`
//! `.caret-btn`): each separator before a crumb lists the child folders of
//! the folder before it, by name, in the shared menu
//! ([`MenuStyle::Caret`]) 4px under the separator; a row opens that folder
//! as a breadcrumb does (no auto-enter). Escape or a press outside closes
//! it; while one is open, a press on a separator only closes it, as the
//! WebView's backdrop takes that press.

use gpui_kit::*;

use super::{subfolder_names, WorkspaceView};
use crate::domain::menu::{MenuEntry, MenuItem};
use crate::domain::{paths, wire};
use crate::model::workspace::PaneId;
use crate::ui::app_state::AppState;
use crate::ui::menus::{Dispatch, MenuCommand, MenuHost, MenuStyle};
use crate::ui::theme::Tokens;

/// Opens a folder in the active pane as a breadcrumb does: shown as it is,
/// not auto-entered (`navigateTo(path, { autoEnterSingleSubdir: false })`).
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub struct NavigateExact(pub String);

pub(super) struct CaretPicker {
    host: Entity<MenuHost>,
    /// The pane and folder the newest picker lists.
    listing: Option<(PaneId, String)>,
    /// Its read; a newer press drops it.
    _load: Option<Task<()>>,
}

impl CaretPicker {
    pub(super) fn new(cx: &mut App) -> Self {
        Self {
            host: cx.new(|_| MenuHost::default()),
            listing: None,
            _load: None,
        }
    }

    /// Drawn at the window root, so a row's [`NavigateExact`] reaches it.
    pub(super) fn host(&self) -> Entity<MenuHost> {
        self.host.clone()
    }
}

/// The picker's rows: `parent`'s child folders (wire names), in
/// `list_directory`'s name order (`Intl.Collator`'s).
fn entries(parent: &str, mut names: Vec<String>) -> Vec<MenuEntry<MenuCommand>> {
    names.sort_by(|a, b| explorer_core::collation::cmp_wire_names(a, b));
    names
        .into_iter()
        .map(|name| {
            let path = paths::join(parent, &name);
            MenuEntry::Item(
                MenuItem::new(
                    wire::display(&name),
                    MenuCommand::Dispatch(Dispatch::new(NavigateExact(path))),
                )
                .icon("caret-folder"),
            )
        })
        .collect()
}

impl WorkspaceView {
    /// Whether `pane`'s separator listing `parent` has its picker open
    /// (`.caret-btn.caret-active`).
    pub(super) fn caret_open(&self, pane: PaneId, parent: &str, cx: &App) -> bool {
        self.caret.host.read(cx).menu().is_some()
            && self
                .caret
                .listing
                .as_ref()
                .is_some_and(|(p, path)| *p == pane && path == parent)
    }

    /// A press on a separator while a picker is open closes it and goes no
    /// further (`.caret-picker-backdrop` takes the press). Returns whether
    /// one was open.
    pub(super) fn close_caret_picker(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(menu) = self.caret.host.read(cx).menu().cloned() else {
            return false;
        };
        menu.update(cx, |m, cx| m.close(window, cx));
        true
    }

    /// Lists `parent`'s child folders under the separator at `anchor`.
    pub(super) fn open_caret_picker(
        &mut self,
        pane: PaneId,
        parent: String,
        anchor: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.activate_pane(pane, window, cx);
        let at = point(anchor.left(), anchor.bottom() + Tokens::get(cx).px(4.));
        let native = wire::native(&parent);
        let read = AppState::spawn_blocking(cx, move || subfolder_names(&native));
        self.caret.listing = Some((pane, parent.clone()));
        self.caret._load = Some(cx.spawn_in(window, async move |this, cx| {
            let rows = entries(&parent, read.await);
            this.update_in(cx, |this, window, cx| {
                this.caret.host.update(cx, |host, cx| {
                    host.show(rows, MenuStyle::Caret, at, false, window, cx)
                });
                cx.notify();
            })
            .ok();
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::{entries, Dispatch, MenuCommand, MenuEntry, MenuItem, NavigateExact};

    fn rows(entries: &[MenuEntry<MenuCommand>]) -> Vec<(String, String)> {
        entries
            .iter()
            .map(|e| match e {
                MenuEntry::Item(MenuItem {
                    label,
                    command: MenuCommand::Dispatch(Dispatch(action)),
                    ..
                }) => {
                    let nav = action.as_any().downcast_ref::<NavigateExact>().unwrap();
                    (label.clone(), nav.0.clone())
                }
                other => panic!("not a folder row: {other:?}"),
            })
            .collect()
    }

    #[test]
    fn rows_are_the_folders_by_name_each_opening_its_path() {
        let names = ["beta", "Alpha", "item10", "item2", ".hidden"].map(String::from);
        assert_eq!(
            rows(&entries("/home/u", names.to_vec())),
            [
                (".hidden", "/home/u/.hidden"),
                ("Alpha", "/home/u/Alpha"),
                ("beta", "/home/u/beta"),
                // `Intl.Collator`'s default is not numeric.
                ("item10", "/home/u/item10"),
                ("item2", "/home/u/item2"),
            ]
            .map(|(a, b)| (a.to_string(), b.to_string()))
        );
    }

    #[test]
    fn the_root_joins_without_a_double_separator_and_no_folders_give_no_rows() {
        assert_eq!(
            rows(&entries("/", vec!["etc".into()])),
            [("etc".to_string(), "/etc".to_string())]
        );
        assert!(entries("/x", Vec::new()).is_empty());
    }
}
