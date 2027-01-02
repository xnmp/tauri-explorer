//! The last Miller column as a folder tree (#2625): the rules are in
//! `domain::miller_tree`, the root and the open folders in the pane's state,
//! and the listings the columns' own. One Tab stop, whose keys act on the
//! row the cursor is on.

use std::rc::Rc;

use gpui_kit::*;

use super::PaneView;
use crate::domain::folder_peek::BranchEnd;
use crate::domain::menu::{MenuEntry, MenuItem};
use crate::domain::miller::ColumnSpec;
use crate::domain::miller_tree::{self, Act, Here, Key, Move, Row};
use crate::domain::toast::ToastKind;
use crate::ui::app_state::AppState;
use crate::ui::bevel;
use crate::ui::menus::MenuCommand;
use crate::ui::theme::Tokens;
use crate::ui::workspace::ShowToast;

/// How much further in each level starts, in design px.
pub(super) const INDENT: f32 = 14.;
/// The middle of a top row's icon, where the lines of its children hang.
const LINE: f32 = 17.;

/// Makes the folder the tree's root and opens it.
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub(super) struct OpenAsRoot(pub String);

/// The menu's row for it, on a folder of any column.
pub(super) fn open_as_root_item(path: String) -> MenuEntry<MenuCommand> {
    let open = MenuCommand::action(OpenAsRoot(path));
    MenuEntry::Item(MenuItem::new("Open as Root", open).icon("menu-root"))
}

/// The menu's last row names the tree, so it can be found and turned off
/// (#2667).
pub(super) fn whats_this_item() -> MenuEntry<MenuCommand> {
    let told = ShowToast(
        ToastKind::Info,
        "This is Miller Folder Peek. Turn it off in Settings or the command palette.".into(),
    );
    MenuEntry::Item(MenuItem::new("What's This?", MenuCommand::action(told)).icon("menu-help"))
}

pub(super) struct Tree {
    pub focus: FocusHandle,
    pub scroll: UniformListScrollHandle,
    /// The folder of the row the keys act on; the pane's own without one.
    cursor: Option<String>,
    /// The root and the pane's folder, as last shown.
    at: Option<(String, String)>,
    /// The pane's folder is still to be scrolled into view: its row may not
    /// be read yet.
    reveal: bool,
    pub rows: Rc<Vec<Row>>,
    pub here: Here,
}

impl Tree {
    pub fn new(cx: &mut App) -> Self {
        Self {
            focus: cx.focus_handle().tab_stop(true),
            scroll: UniformListScrollHandle::new(),
            cursor: None,
            at: None,
            reveal: false,
            rows: Rc::default(),
            here: Here::Nowhere,
        }
    }

    fn cursor(&self) -> Option<usize> {
        let named = (self.cursor.as_ref())
            .and_then(|path| self.rows.iter().position(|r| r.entry.path == *path));
        named.or(match self.here {
            Here::Row(at) | Here::Inside(at) => Some(at),
            Here::Root | Here::Nowhere => (!self.rows.is_empty()).then_some(0),
        })
    }

    pub fn cursor_path(&self) -> Option<&str> {
        Some(&self.rows[self.cursor()?].entry.path)
    }

    /// Takes the rows of this frame, and scrolls to the pane's folder where
    /// it or the root changed.
    fn show(&mut self, spec: &ColumnSpec, rows: Vec<Row>) {
        self.here = miller_tree::here(&rows, &spec.path, &spec.active_child);
        self.rows = Rc::new(rows);
        let at = (spec.path.clone(), spec.active_child.clone());
        if self.at.as_ref() != Some(&at) {
            if self.at.as_ref().is_none_or(|(root, _)| *root != at.0) {
                let top = self.scroll.0.borrow().base_handle.clone();
                top.set_offset(point(px(0.), px(0.)));
            }
            self.at = Some(at);
            self.cursor = None;
            self.reveal = true;
        }
        if let (true, Here::Row(at)) = (self.reveal, self.here) {
            self.scroll.scroll_to_item(at, ScrollStrategy::Nearest);
            self.reveal = false;
        }
    }
}

impl PaneView {
    pub(super) fn refresh_miller_tree(&mut self, spec: &ColumnSpec, cx: &App) {
        let app = AppState::get(cx);
        let show_hidden = self.state.show_hidden();
        let show_manual = app.settings.show_manually_hidden;
        let listings = &self.miller.listings;
        let rows = miller_tree::rows(
            &spec.path,
            &|folder| listings.entries(folder),
            &|folder| self.state.miller_open.contains(folder),
            &spec.active_child,
            &miller_tree::Filter {
                show_hidden,
                hide_empty: app.settings.miller_hide_empty,
                manually_hidden: &|folder, name| {
                    !show_manual && app.manual_hidden.is_hidden(folder, name)
                },
                is_empty: &|folder| listings.is_empty(folder, show_hidden),
            },
        );
        self.miller.tree.show(spec, rows);
    }

    /// A click, Enter or Space on a row: toggles whether the folder is open
    /// and navigates into it if the pane is elsewhere (#2646). Not past a lone
    /// subfolder (Auto-Enter): it could then never be closed again.
    pub(super) fn press_miller_row(&mut self, path: &str, cx: &mut Context<Self>) {
        self.miller.tree.cursor = Some(path.to_string());
        if path == self.state.path() {
            return self.toggle_miller_row(path, cx);
        }
        self.state.miller_open.toggle(path);
        self.commit_navigation(path, Move::Browse, cx);
    }

    fn toggle_miller_row(&mut self, path: &str, cx: &mut Context<Self>) {
        self.state.miller_open.toggle(path);
        self.sync_miller(cx);
        cx.notify();
    }

    /// Goes to `path` from the file list, or by "Open" on a Miller folder's
    /// menu, as a click on it does: the root's own row is in an outer column.
    pub(in crate::ui) fn browse_to(&mut self, path: &str, cx: &mut Context<Self>) {
        let how = match self.state.miller_root() {
            Some(root) if root == path => Move::Jump,
            _ => Move::Browse,
        };
        self.navigate_as(path, how, cx);
    }

    /// "Open as Root": one step in the history, or none where the pane is in
    /// the folder already.
    pub(super) fn open_as_root(&mut self, path: &str, cx: &mut Context<Self>) {
        if path != self.state.path() {
            self.commit_navigation(path, Move::Root, cx);
            return;
        }
        self.state.set_miller_root(Some(path.to_string()));
        self.sync_miller(cx);
        cx.notify();
    }

    fn miller_tree_key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let tree = &mut self.miller.tree;
        let Some(at) = tree.cursor().filter(|_| !e.keystroke.modifiers.modified()) else {
            return;
        };
        let key = match e.keystroke.key.as_str() {
            "up" => Key::Up,
            "down" => Key::Down,
            "home" => Key::Home,
            "end" => Key::End,
            "left" => Key::Left,
            "right" => Key::Right,
            "enter" | "space" => {
                cx.stop_propagation();
                if !e.is_held {
                    let path = tree.rows[at].entry.path.clone();
                    self.press_miller_row(&path, cx);
                }
                return;
            }
            _ => return,
        };
        cx.stop_propagation();
        match miller_tree::key(&tree.rows, at, key) {
            Act::Nothing => {}
            Act::To(at) => {
                let path = tree.rows[at].entry.path.clone();
                tree.scroll.scroll_to_item(at, ScrollStrategy::Nearest);
                // Delete, Rename, Copy and the rest act on it, as on a row
                // right-clicked.
                self.state.select_context_folder(&path);
                tree.cursor = Some(path);
                cx.notify();
            }
            Act::Toggle(at) => {
                let path = tree.rows[at].entry.path.clone();
                tree.cursor = Some(path.clone());
                self.toggle_miller_row(&path, cx);
            }
        }
    }

    /// The column's body: the rows in view, with the lines that hang from
    /// the open folders.
    pub(super) fn render_miller_tree(
        &self,
        i: usize,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tree = &self.miller.tree;
        let id = self.id;
        let bar = tree.scroll.0.borrow().base_handle.clone();
        let gutter = match crate::ui::scrollbar::shows(&bar, true) {
            true => tk.scrollbar().gutter,
            false => 0.,
        };
        let cutout = self.layout.as_ref().is_some_and(|lt| lt.cutout.is_some());
        let pad = if cutout { 8. } else { 4. };
        let list = uniform_list(
            SharedString::from(format!("miller-entries-{id}-{i}")),
            tree.rows.len(),
            cx.processor(|this, range: std::ops::Range<usize>, window, cx| {
                let tk = Tokens::in_window(window, cx);
                let rows = this.miller.tree.rows.clone();
                range
                    .map(|at| this.render_miller_row(&rows, at, &tk, window, cx))
                    .collect()
            }),
        )
        .track_scroll(&tree.scroll)
        .size_full()
        .pb(tk.px(4.));
        let content = div()
            .id(SharedString::from(format!("miller-tree-{id}")))
            .size_full()
            .pl(tk.px(pad))
            .pr(tk.px(pad + gutter))
            .track_focus(&tree.focus)
            .key_context(crate::ui::actions::CONTROL)
            .on_key_down(cx.listener(Self::miller_tree_key))
            // The keys go on from the row clicked, as in any tree.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, w, cx| {
                    cx.stop_propagation();
                    this.miller.tree.focus.focus(w, cx);
                    cx.emit(super::PaneEvent::Activated);
                }),
            )
            .child(list);
        div()
            .flex_1()
            .min_h_0()
            .child(crate::ui::scrollbar::with_vertical(
                content,
                SharedString::from(format!("miller-vbar-{id}-{i}")),
                &bar,
                tk,
            ))
            .into_any_element()
    }

    fn render_miller_row(
        &self,
        rows: &[Row],
        at: usize,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let row = &rows[at];
        let here = self.miller.tree.here;
        let lit = match here {
            Here::Row(at) | Here::Inside(at) => miller_tree::active_group(rows, at),
            Here::Root | Here::Nowhere => None,
        };
        let place = super::miller_entry::Place::Tree {
            depth: row.depth,
            open: row.open,
            holds_current: here == Here::Inside(at),
        };
        let active = here == Here::Row(at);
        let entry = self.render_miller_entry(row.entry.clone(), active, place, tk, window, cx);
        div()
            .w_full()
            .relative()
            // The 1px between a column's entries, which the lines cross.
            .pb(px(1.))
            .children(tree_lines(rows, at, lit, tk))
            .child(entry)
            .into_any_element()
    }
}

/// One line for each open folder the row is in, under that folder's icon
/// (`--tree-line`, the group the pane is in `--tree-line-active`). Layouts
/// with 3D edges dot them, down to the last child and out to each.
fn tree_lines(rows: &[Row], at: usize, lit: Option<usize>, tk: &Tokens) -> Vec<AnyElement> {
    let path = &rows[at].entry.path;
    let mut out = Vec::new();
    for line in miller_tree::lines(rows, at, lit) {
        let left = tk.px(LINE + line.depth as f32 * INDENT - 0.5);
        let el = div()
            .id(SharedString::from(format!(
                "miller-line-{path}-{}",
                line.depth
            )))
            .test_support()
            .absolute()
            .left(left)
            .top_0()
            .w(tk.px(1.));
        let Some(b) = tk.bevel.as_ref() else {
            let color = tk.c(|t| match line.active {
                true => t.tree_line_active,
                false => t.tree_line,
            });
            out.push(el.bottom_0().bg(color).into_any_element());
            continue;
        };
        let dots = bevel::dots(b, tk);
        out.extend(line.end.map(|end| {
            let el = match end {
                BranchEnd::Below => el.bottom_0(),
                BranchEnd::Here => el.h(relative(0.5)),
            };
            el.bg(dots).into_any_element()
        }));
        if line.depth + 1 == rows[at].depth {
            let out_to_icon = div().absolute().left(left).top(relative(0.5));
            let dash = out_to_icon.h(tk.px(1.)).w(tk.px(INDENT - 8.)).bg(dots);
            out.push(dash.into_any_element());
        }
    }
    out
}
