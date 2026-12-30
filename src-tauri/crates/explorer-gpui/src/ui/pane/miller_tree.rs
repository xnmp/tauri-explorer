//! Folder tree for the last Miller column when Folder Peek is enabled (#2625).
//!
//! Renders nested folders under the pane's active Miller root with open-folder
//! icons, VS Code-style vertical depth guides (`--tree-line` / `--tree-line-active`),
//! single Tab-stop keyboard navigation, single-click open/toggle, and root
//! navigation helpers.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{EntryDrag, OnLanding, PaneEvent, PaneView};
use crate::domain::auto_enter;
use crate::domain::focus_ring::RowFocusRing;
use crate::domain::folder_peek::{self, BranchEnd, Child, Level, PeekCapability, PeekRow, PeekRows};
use crate::domain::miller::{self, ColumnEntry, NavKind, TreeKey, TreeKeyOutcome};
use crate::domain::paths;
use crate::domain::wire::native;
use crate::model::trash;
use crate::ui::app_state::AppState;
use crate::ui::bevel;
use crate::ui::icons::entry_icon_state;
use crate::ui::keyed;
use crate::ui::theme::Tokens;

/// Centre of a depth-0 folder icon from the row wrapper's left edge:
/// 1px border + 8px padding + 8px (half of 16px icon), in design px.
const TREE_GUIDE_BASE: f32 = 17.;

impl PaneView {
    /// Whether the last Miller column acts as a folder tree (#2625).
    /// Follows the existing Folder Peek setting.
    pub(super) fn miller_tree_enabled(&self, cx: &App) -> bool {
        AppState::get(cx).settings.folder_peek
    }

    /// Requests that the tree scroll `path` into view once it appears (only if
    /// out of view), resetting the keyboard cursor to follow the new location.
    pub(super) fn request_miller_reveal(&mut self, path: String) {
        self.miller.tree_cursor = None;
        self.miller.pending_reveal = Some(path);
    }

    /// Browses into `path` from the file list or folder tree, keeping the
    /// Miller tree root anchored when Miller columns are open.
    pub(super) fn browse(&mut self, path: &str, cx: &mut Context<Self>) {
        self.navigate_with(path, NavKind::Browse, cx);
    }

    /// Goes to `path` with explicit [`NavKind`]. When Miller columns are hidden,
    /// browsing behaves as a jump so turning Miller on later anchors at the
    /// current folder's parent instead of an old pre-Miller folder.
    pub fn navigate_with(&mut self, path: &str, kind: NavKind, cx: &mut Context<Self>) {
        let kind = if self.miller_layers(cx) == 0 && kind == NavKind::Browse {
            NavKind::Jump
        } else {
            kind
        };
        let wanted =
            AppState::get(cx).settings.auto_enter_single_subdir && !trash::is_location(path);
        if !wanted {
            self.commit_navigation_with(path, kind, cx);
            return;
        }
        let visibility = self.state.entry_visibility();
        let start = path.to_string();
        let read = AppState::spawn_blocking(cx, move || {
            auto_enter::descend(&start, |dir| super::lone_subfolder(dir, &visibility))
        });
        // A later navigation replaces this task, dropping the descent.
        self.descent = Some(cx.spawn(async move |this, cx| {
            let descent = read.await;
            this.update(cx, |this, cx| {
                let ticket = this.commit_navigation_with(&descent.path, kind, cx);
                this.on_landing = auto_enter::entered_toast(&descent)
                    .map(|text| (ticket, OnLanding::Entered(text)));
            })
            .ok();
        }));
    }

    pub(super) fn commit_navigation_with(
        &mut self,
        path: &str,
        kind: NavKind,
        cx: &mut Context<Self>,
    ) -> u64 {
        self.leave_home(cx);
        self.descent = None;
        self.on_landing = None;
        // The kind of navigation, never its path (#1688).
        explorer_platform::recent_actions::record("nav:navigate");
        super::FocusRing::apply(self.client, RowFocusRing::row_refocused, cx);
        self.cancel_edit();
        let request = self.state.navigate_with(path, kind);
        let ticket = request.ticket;
        self.request_miller_reveal(request.path.clone());
        cx.emit(PaneEvent::Navigated(path.to_string()));
        self.start_load(request, cx);
        ticket
    }

    /// Opens a right-clicked Miller column folder from its context menu: keeps
    /// the tree root for folders inside it, jumps for outer-column folders.
    pub(super) fn open_miller_context_folder(&mut self, folder: &str, cx: &mut Context<Self>) {
        let kind = if self.miller_tree_enabled(cx)
            && self
                .state
                .miller_root()
                .is_some_and(|root| folder != root && paths::is_within(folder, root))
        {
            NavKind::Browse
        } else {
            NavKind::Jump
        };
        self.navigate_with(folder, kind, cx);
    }

    /// Flattens the folder tree rooted at `root` from the cached listings.
    /// Applies hidden files, manually hidden folders and Hide Empty at every
    /// level. Returns `None` while `root` itself has not loaded yet.
    pub(super) fn build_miller_tree(&self, root: &str, cx: &App) -> Option<PeekRows<ColumnEntry>> {
        let state = AppState::get(cx);
        let settings = &state.settings;
        let (show_hidden, hide_empty) = (self.state.show_hidden(), settings.miller_hide_empty);
        let (manual, show_manual) = (&state.manual_hidden, settings.show_manually_hidden);
        let listings = &self.miller.listings;
        let current = self.state.path();
        let filter_dir = |dir: &str| -> Option<Vec<Child<ColumnEntry>>> {
            let all = listings.entries(dir)?;
            Some(
                miller::visible_for(
                    all,
                    show_hidden,
                    |name| !show_manual && manual.is_hidden(dir, name),
                    hide_empty,
                    |p| listings.is_empty(p, show_hidden),
                    |p| paths::is_within(current, p),
                )
                .into_iter()
                .map(|e| Child {
                    item: e.clone(),
                    path: e.path.clone(),
                    is_dir: true,
                })
                .collect(),
            )
        };
        let root_children = filter_dir(root)?;
        Some(folder_peek::flatten(
            root,
            root_children,
            &self.state.miller_expanded,
            PeekCapability::Tree,
            false,
            None,
            |dir| {
                // Omit "Empty folder" status rows: a folder with files or no
                // subfolders simply shows no child rows while staying in `open`
                // so it remains watched if a subfolder is added later.
                let children = filter_dir(dir)?;
                (!children.is_empty()).then_some(Level::Loaded(children))
            },
        ))
    }

    /// Directories Miller wants OS watches on: every shown column spec (at
    /// most 3) plus up to [`folder_peek::PEEK_WATCH_CAP`] most-recently-opened
    /// reachable tree folders, keeping OS watches bounded (#2625).
    pub(super) fn miller_watch_targets(&self, cx: &App) -> Vec<String> {
        let specs = self.miller_specs(cx);
        let mut targets: Vec<String> = specs.iter().map(|c| c.path.clone()).collect();
        if self.miller_tree_enabled(cx) {
            if let Some(last) = specs.last() {
                if let Some(tree) = self.build_miller_tree(&last.path, cx) {
                    let chosen = folder_peek::choose_peek_watches(
                        &tree.open,
                        &self.state.miller_expanded,
                        folder_peek::PEEK_WATCH_CAP,
                    );
                    for path in chosen {
                        if !targets.contains(&path) {
                            targets.push(path);
                        }
                    }
                }
            }
        }
        targets
    }

    /// Activates a row in the Miller folder tree (single click or Enter/Space):
    /// clicking the current folder toggles its expansion; clicking any other
    /// folder opens it in the file list (keeping the root) and expands it.
    fn activate_tree_row(&mut self, path: &str, cx: &mut Context<Self>) {
        self.miller.tree_cursor = Some(path.to_string());
        if path == self.state.path() {
            self.state.miller_expanded.toggle(path);
            self.sync_miller(cx);
            cx.notify();
        } else {
            self.state.miller_expanded.open(path);
            self.navigate_with(path, NavKind::Browse, cx);
            self.sync_miller(cx);
        }
    }

    /// Right-click > "Open as Root" on a folder in any Miller column (#2625):
    /// makes `path` the tree root and opens it in the file list (or only moves
    /// the root when already in `path`).
    pub(super) fn open_as_miller_root(&mut self, path: &str, cx: &mut Context<Self>) {
        if path == self.state.path() {
            self.state.set_miller_root(Some(path.to_string()));
            self.sync_miller(cx);
            cx.notify();
        } else {
            self.commit_navigation_with(path, NavKind::OpenAsRoot, cx);
            self.sync_miller(cx);
        }
    }

    /// Handles keyboard navigation when the Miller folder tree has focus.
    fn tree_key_down(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.miller.tree_focus.is_focused(window) {
            return;
        }
        let k = &e.keystroke;
        if k.modifiers.modified() {
            return;
        }
        let key = match k.key.as_str() {
            "up" => TreeKey::Up,
            "down" => TreeKey::Down,
            "home" => TreeKey::Home,
            "end" => TreeKey::End,
            "left" => TreeKey::Left,
            "right" => TreeKey::Right,
            "enter" | "space" if e.is_held => {
                cx.stop_propagation();
                return;
            }
            "enter" | "space" => TreeKey::Activate,
            _ => return,
        };
        let specs = self.miller_specs(cx);
        let Some(last) = specs.last() else {
            return;
        };
        let Some(tree) = self.build_miller_tree(&last.path, cx) else {
            return;
        };
        let outcome = miller::tree_key(
            &tree,
            self.miller.tree_cursor.as_deref(),
            self.state.path(),
            key,
        );
        cx.stop_propagation();
        super::FocusRing::apply(self.client, RowFocusRing::keyboard_move, cx);
        match outcome {
            TreeKeyOutcome::None => {}
            TreeKeyOutcome::Move(target) => {
                self.miller.tree_cursor = Some(target.clone());
                self.miller.pending_reveal = Some(target);
                cx.notify();
            }
            TreeKeyOutcome::Expand(target) => {
                self.miller.tree_cursor = Some(target.clone());
                self.state.miller_expanded.open(&target);
                self.sync_miller(cx);
                cx.notify();
            }
            TreeKeyOutcome::Collapse(target) => {
                self.miller.tree_cursor = Some(target.clone());
                self.state.miller_expanded.toggle(&target);
                self.sync_miller(cx);
                cx.notify();
            }
            TreeKeyOutcome::Activate(target) => {
                self.activate_tree_row(&target, cx);
            }
        }
    }

    /// Resolves the keyboard focus ring and pending scroll reveal for the tree
    /// column before painting, so hoisted `miller-island` renders never lag a
    /// frame behind `PaneView::render`.
    pub(super) fn prepare_miller_tree_render(
        &mut self,
        tree_on: bool,
        root_and_tree: Option<(&str, &PeekRows<ColumnEntry>)>,
        window: &Window,
        cx: &App,
    ) {
        let tree_ring = if tree_on
            && super::FocusRing::focus_visible(&self.miller.tree_focus, window, cx)
        {
            root_and_tree.and_then(|(_, tree)| {
                miller::resolve_tree_cursor(
                    tree,
                    self.miller.tree_cursor.as_deref(),
                    self.state.path(),
                )
                .and_then(|ix| match tree.rows.get(ix) {
                    Some(PeekRow::Entry { path, .. }) => Some(path.clone()),
                    _ => None,
                })
            })
        } else {
            None
        };
        if tree_ring.is_some() {
            self.miller_ring = tree_ring;
        } else if !self
            .miller
            .focus
            .borrow()
            .values()
            .any(|h| super::FocusRing::focus_visible(h, window, cx))
        {
            self.miller_ring = None;
        }
        // Scroll the revealed folder into view once it appears in the tree
        // (ScrollHandle::scroll_to_item only scrolls if out of view).
        if let Some(target) = self.miller.pending_reveal.clone() {
            if let Some((root, tree)) = root_and_tree {
                if let Some(ix) = tree.rows.iter().position(|r| match r {
                    PeekRow::Entry { path, .. } => path == &target,
                    _ => false,
                }) {
                    let scroll = self
                        .miller
                        .scrolls
                        .borrow_mut()
                        .entry(root.to_string())
                        .or_default()
                        .clone();
                    scroll.scroll_to_item(ix);
                    self.miller.pending_reveal = None;
                } else if target == root
                    || tree
                        .open
                        .iter()
                        .all(|p| self.miller.listings.entries(p).is_some())
                {
                    self.miller.pending_reveal = None;
                }
            }
        }
    }

    pub(super) fn render_miller_tree_body(
        &self,
        i: usize,
        root_path: &str,
        tree: PeekRows<ColumnEntry>,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = self.id;
        let scroll = self
            .miller
            .scrolls
            .borrow_mut()
            .entry(root_path.to_string())
            .or_default()
            .clone();
        let current = self.state.path();
        let collapsed_parent = miller::collapsed_ancestor(&tree, current);
        let active_group = miller::active_tree_group(&tree, current);
        let rows: Vec<AnyElement> = tree
            .rows
            .iter()
            .enumerate()
            .filter_map(|(row_ix, row)| match row {
                PeekRow::Entry {
                    item,
                    depth,
                    expanded,
                    ..
                } => Some(self.render_tree_row(
                    row_ix,
                    item,
                    *depth,
                    *expanded,
                    &tree,
                    collapsed_parent.as_deref(),
                    active_group.as_deref(),
                    tk,
                    cx,
                )),
                _ => None,
            })
            .collect();
        let has_rows = !rows.is_empty();
        let list = div()
            .id(SharedString::from(format!("miller-entries-{id}-{i}")))
            .test_support()
            .when(has_rows, |d| {
                d.track_focus(&self.miller.tree_focus)
                    .key_context(crate::ui::actions::CONTROL)
                    .on_key_down(cx.listener(Self::tree_key_down))
                    .on_key_up(cx.listener(|this, e: &KeyUpEvent, w, cx| {
                        if this.miller.tree_focus.is_focused(w) && e.keystroke.key == "space" {
                            cx.stop_propagation();
                        }
                    }))
            })
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&scroll)
            .px(tk.px(4.))
            .when(crate::ui::scrollbar::shows(&scroll, true), |d| {
                d.pr(tk.px(4. + tk.scrollbar().gutter))
            })
            .pb(tk.px(4.))
            .flex()
            .flex_col()
            .children(rows);
        div()
            .flex_1()
            .min_h_0()
            .child(crate::ui::scrollbar::with_vertical(
                list,
                SharedString::from(format!("miller-vbar-{id}-{i}")),
                &scroll,
                tk,
            ))
            .into_any_element()
    }

    /// Vertical depth lines for one tree row: VS Code-style 1px lines in
    /// `--tree-line` / `--tree-line-active`, or dotted tree branches for
    /// layouts with 3D edges (#2625).
    fn tree_guides(
        &self,
        row_ix: usize,
        depth: usize,
        tree: &PeekRows<ColumnEntry>,
        active_group: Option<&str>,
        tk: &Tokens,
    ) -> Vec<AnyElement> {
        let indent = miller::TREE_INDENT;
        if let Some(b) = tk.bevel.as_ref() {
            let dot = tk.px(1.);
            let line = |x: f32| div().absolute().left(tk.px(x)).bg(bevel::dots(b, tk));
            let mut out = Vec::new();
            for (g_depth, end) in folder_peek::branches(tree, row_ix) {
                let x = TREE_GUIDE_BASE + g_depth as f32 * indent;
                let down = line(x).top_0().w(dot);
                out.push(match end {
                    BranchEnd::Below => down.bottom_0(),
                    BranchEnd::Here => down.h(relative(0.5)),
                });
            }
            if depth > 0 {
                let x = TREE_GUIDE_BASE + (depth - 1) as f32 * indent;
                // Reach from parent's icon centre to the child's icon left edge.
                let reach = indent - 8.0;
                out.push(line(x).top(relative(0.5)).h(dot).w(tk.px(reach)));
            }
            return out.into_iter().map(IntoElement::into_any_element).collect();
        }
        tree.groups
            .iter()
            .filter(|g| g.start_row <= row_ix && row_ix < g.end_row)
            .map(|g| {
                let is_active = active_group == Some(g.path.as_str());
                let color = if is_active {
                    tk.c(|t| t.tree_line_active)
                } else {
                    tk.c(|t| t.tree_line)
                };
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(tk.px(TREE_GUIDE_BASE + g.depth as f32 * indent))
                    .w(tk.px(1.))
                    .bg(color)
                    .into_any_element()
            })
            .collect()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_tree_row(
        &self,
        row_ix: usize,
        entry: &ColumnEntry,
        depth: usize,
        expanded: bool,
        tree: &PeekRows<ColumnEntry>,
        collapsed_parent: Option<&str>,
        active_group: Option<&str>,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active = entry.path == self.state.path();
        let outlined = !active && collapsed_parent == Some(entry.path.as_str());
        let wash = tk.c(|t| t.accent.mix_transparent(14.0));
        let bar = self
            .layout
            .as_ref()
            .and_then(|lt| lt.row_style.other_selected.fg)
            .filter(|_| active)
            .map(|ink| (tk.c(|t| t.accent), tk.on_accent(ink)));
        let row_tk = &bar.map_or(*tk, |(_, on)| on);
        let fill = bar.map_or(wash, |(fill, _)| fill);
        let radius = row_tk.radius(if bar.is_some() { 0. } else { 8. });
        let look = super::Ghost::of(
            miller::is_hidden(&entry.name),
            self.miller
                .listings
                .is_empty(&entry.path, self.state.show_hidden())
                == Some(true),
            AppState::get(cx).clipboard.is_cut(&entry.path),
        );
        let hover = row_tk.c(|t| t.hover);
        let ghost = entry.name.clone();
        let picture = super::drag_ghost::GhostPicture {
            name: entry.name.clone(),
            is_dir: true,
            is_git: false,
            is_symlink: false,
            box_size: 16.,
            glyph: 16.,
            thumb: None,
            folder: None,
        };
        let target = entry.path.clone();
        let ring = self.miller_ring.as_deref() == Some(entry.path.as_str());
        let border_color = if outlined {
            tk.c(|t| t.accent)
        } else {
            transparent_black()
        };
        let row = div()
            .id(SharedString::from(format!("miller-entry-{}", entry.path)))
            .test_support()
            .role(Role::TreeItem)
            .aria_level(depth + 1)
            .aria_expanded(expanded)
            .aria_selected(active)
            .relative()
            .children(ring.then(|| {
                div()
                    .id("miller-focus-ring")
                    .test_support()
                    .absolute()
                    .inset_0()
                    .rounded(row_tk.radius(8.))
                    .border(row_tk.px(2.))
                    .border_color(row_tk.c(|t| t.focus_stroke))
            }))
            .flex()
            .flex_none()
            .items_center()
            .gap(row_tk.px(8.))
            .w_full()
            .pl(row_tk.px(8. + depth as f32 * miller::TREE_INDENT))
            .pr(row_tk.px(8.))
            .py(row_tk.px(4.))
            .border_1()
            .border_color(border_color)
            .rounded(radius)
            .text_size(row_tk.text_px(13.))
            .letter_spacing(crate::ui::theme::FORM_CONTROL_TRACKING)
            .line_height(relative(1.2))
            .text_color(row_tk.c(|t| t.text_primary))
            .cursor_pointer()
            .map(|d| {
                if active {
                    d.bg(fill).font_weight(FontWeight::MEDIUM)
                } else {
                    d.hover(move |s| s.bg(hover))
                }
            })
            .child(
                super::ghost_icon(&entry.path, look, active)
                    .test_support()
                    .flex_none()
                    .size(row_tk.px(16.))
                    .flex()
                    .items_center()
                    .child(entry_icon_state(
                        row_tk,
                        &entry.name,
                        true,
                        entry.is_git_repo,
                        entry.is_symlink,
                        16.,
                        expanded,
                        cx,
                    )),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .when(look.quiet_name, |d| {
                        d.text_color(row_tk.c(|t| t.text_secondary))
                    })
                    .child(super::distinct_text::name(&entry.name, entry.diff_at)),
            )
            .on_mouse_down(MouseButton::Left, keyed::claim_press)
            .on_click(cx.listener({
                let target = target.clone();
                move |this, e: &ClickEvent, _, cx| {
                    let ClickEvent::Mouse(click) = e else {
                        return;
                    };
                    // A double-click opens the folder once; its second click
                    // must not collapse it (#2625).
                    if click.up.button != MouseButton::Left || click.up.click_count != 1 {
                        return;
                    }
                    cx.stop_propagation();
                    this.activate_tree_row(&target, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener({
                    let target = target.clone();
                    move |this, e: &MouseDownEvent, w, cx| {
                        cx.stop_propagation();
                        this.focus.focus(w, cx);
                        cx.emit(PaneEvent::Activated);
                        this.state.select_context_folder(&target);
                        this.open_file_menu(e.position, false, Some(target.clone()), w, cx);
                        w.prevent_default();
                    }
                }),
            )
            .on_drag(
                EntryDrag::new(
                    true,
                    self.client,
                    super::DragSource {
                        pane: cx.entity_id(),
                        miller: true,
                    },
                ),
                {
                    let (ghost, picture) = (ghost.clone(), picture.clone());
                    let dragged = native(&entry.path);
                    move |d: &EntryDrag, pointer, _, cx| {
                        d.begin(vec![dragged.clone()], cx);
                        let picture = Some(picture.clone());
                        cx.new(|_| {
                            super::drag_ghost::DragGhost::new(
                                d.paths().len(),
                                &ghost,
                                picture,
                                pointer,
                            )
                        })
                    }
                },
            )
            .external_drag_payload::<EntryDrag>(move |d, w, cx| {
                let viewer = d.source.pane;
                let payload =
                    super::drag_ghost::os_payload(d.paths(), &ghost, Some(&picture), viewer, w, cx);
                Some(payload)
            });
        let row = self.drop_into(row, entry.path.clone(), cx);
        let guides = self.tree_guides(row_ix, depth, tree, active_group, tk);
        div()
            .relative()
            .w_full()
            .flex_none()
            .pb(px(1.))
            .child(row)
            .children(guides)
            .into_any_element()
    }
}
