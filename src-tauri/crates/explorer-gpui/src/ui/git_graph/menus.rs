//! Anchored overlay menus for the commit graph (`GitGraphCommitMenu.svelte`,
//! `GitGraphColumnMenu.svelte`, `use-git-graph-menu.svelte.ts`, #263, #372,
//! #402, #405, #432, #458, #527, #1082):
//! - Row-scoped and chip-scoped commit action menus
//! - Scroll-anchored "Show all references" (`···`) disclosure that transitions
//!   into ref-scoped actions while inheriting its scroll anchor
//! - Header right-click column visibility & layout preferences menu.

use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::scroll::ScrollbarHandle as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::git_graph::{
    graph_viewport_moved, GraphCommit, GraphViewportPosition, RefChips, RemoteChip,
};
use crate::ui::app_state::AppState;
use crate::ui::theme::Tokens;

use super::{GitGraphView, MenuCmd};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum MenuScope {
    Row,
    Branch(String),
    Remote(RemoteChip),
    Tag(String),
}

#[derive(Debug, Clone)]
pub(super) enum OverlayMenu {
    CommitActions {
        commit: GraphCommit,
        chips: RefChips,
        scope: MenuScope,
        pos: Point<Pixels>,
        /// Captured scroller position when transitioned from an anchored
        /// references disclosure (#1082).
        anchor_viewport: Option<GraphViewportPosition>,
    },
    References {
        commit: GraphCommit,
        chips: RefChips,
        pos: Point<Pixels>,
        anchor_viewport: GraphViewportPosition,
    },
    ColumnMenu {
        pos: Point<Pixels>,
    },
}

/// An open overlay menu with the hold it keeps on its window's tooltips
/// (`tooltip::MenuGuard`): both go together, whichever way the menu
/// closes (`overlay_menu = None`, `take`, a replacement).
pub(super) struct OpenOverlay {
    menu: OverlayMenu,
    _tooltips: crate::ui::tooltip::MenuGuard,
}

impl OpenOverlay {
    fn new(menu: OverlayMenu, window: &Window, cx: &mut App) -> Self {
        OpenOverlay {
            menu,
            _tooltips: crate::ui::tooltip::MenuGuard::new(window, cx),
        }
    }
}

impl std::ops::Deref for OpenOverlay {
    type Target = OverlayMenu;

    fn deref(&self) -> &OverlayMenu {
        &self.menu
    }
}

enum BuiltItem {
    Action {
        id: Option<String>,
        label: String,
        cmd: MenuCmd,
    },
    /// Shown but refused, with its reason.
    Disabled {
        id: Option<String>,
        label: String,
        reason: String,
    },
    Separator,
}

impl GitGraphView {
    pub(super) fn current_viewport_position(&self) -> GraphViewportPosition {
        // Vertical offset from ListState's scrollbar offset; horizontal offset
        // from the horizontal table scroller.
        let top = -f32::from(self.list.offset().y);
        let left = -f32::from(self.hscroll.offset().x);
        GraphViewportPosition { top, left }
    }

    /// Dismisses an anchored menu only when the scroller actually moved from
    /// its captured position (`graphViewportMoved`, #1082). A duplicate scroll
    /// delivery at the same position preserves the menu.
    pub fn notify_scroll_position(&mut self, cx: &mut Context<Self>) {
        let current = self.current_viewport_position();
        let moved = match self.overlay_menu.as_deref() {
            Some(OverlayMenu::References {
                anchor_viewport, ..
            }) => graph_viewport_moved(*anchor_viewport, current),
            Some(OverlayMenu::CommitActions {
                anchor_viewport: Some(anchor),
                ..
            }) => graph_viewport_moved(*anchor, current),
            _ => false,
        };
        if moved {
            self.overlay_menu = None;
            cx.notify();
        }
    }

    pub(super) fn dismiss_overlay_menu(&mut self, cx: &mut Context<Self>) -> bool {
        if self.overlay_menu.take().is_some() {
            cx.notify();
            true
        } else {
            false
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn open_commit_menu(
        &mut self,
        commit: GraphCommit,
        chips: RefChips,
        scope: MenuScope,
        pos: Point<Pixels>,
        inherit_anchor: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let anchor_viewport = if inherit_anchor {
            match self.overlay_menu.as_deref() {
                Some(OverlayMenu::References {
                    anchor_viewport, ..
                }) => Some(*anchor_viewport),
                Some(OverlayMenu::CommitActions {
                    anchor_viewport, ..
                }) => *anchor_viewport,
                _ => None,
            }
        } else {
            None
        };
        self.modal = None;
        self.overlay_menu = Some(OpenOverlay::new(
            OverlayMenu::CommitActions {
                commit,
                chips,
                scope,
                pos,
                anchor_viewport,
            },
            window,
            cx,
        ));
        cx.notify();
    }

    pub(super) fn open_references_menu(
        &mut self,
        commit: GraphCommit,
        chips: RefChips,
        pos: Point<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.modal = None;
        let anchor_viewport = self.current_viewport_position();
        self.overlay_menu = Some(OpenOverlay::new(
            OverlayMenu::References {
                commit,
                chips,
                pos,
                anchor_viewport,
            },
            window,
            cx,
        ));
        cx.notify();
    }

    pub(super) fn open_column_menu(
        &mut self,
        pos: Point<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.modal = None;
        self.overlay_menu = Some(OpenOverlay::new(
            OverlayMenu::ColumnMenu { pos },
            window,
            cx,
        ));
        cx.notify();
    }

    pub(super) fn render_overlay_menu(
        &self,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let menu = self.overlay_menu.as_deref()?;
        let root_origin = self.root_origin;
        let max_w = (self.pane_width - 16.0).max(240.0);
        let clamp_pos = |pos: Point<Pixels>, est_w: f32, est_h: f32| -> (Pixels, Pixels) {
            let rel_x = (f32::from(pos.x) - f32::from(root_origin.x)).max(8.0);
            let rel_y = (f32::from(pos.y) - f32::from(root_origin.y)).max(8.0);
            let avail_w = (self.pane_width - 8.0).max(est_w + 8.0);
            let avail_h = (self.pane_height - 8.0).max(est_h + 8.0);
            let x = if rel_x + est_w > avail_w {
                (avail_w - est_w).max(8.0)
            } else {
                rel_x
            };
            let y = if rel_y + est_h > avail_h {
                (avail_h - est_h).max(8.0)
            } else {
                rel_y
            };
            (px(x), px(y))
        };

        let bg = tk.c(|t| t.card.over(t.background));
        let border = tk.c(|t| t.divider);
        let hover = tk.c(|t| t.accent).opacity(0.16);
        let text_primary = tk.c(|t| t.text_primary);
        let accent = tk.c(|t| t.accent);

        let content: AnyElement = match menu {
            OverlayMenu::ColumnMenu { pos } => {
                let prefs = AppState::get(cx).store.git_graph.clone();
                let (x, y) = clamp_pos(*pos, 240.0, 280.0);
                let caption_row = |id: &'static str,
                                   label: &'static str,
                                   caption: Option<&'static str>,
                                   checked: bool,
                                   on_toggle: fn(&mut crate::model::store::GitGraphPrefs)|
                 -> AnyElement {
                    div()
                        .id(id)
                        .test_support()
                        .flex()
                        .items_center()
                        .when(caption.is_some(), |d| d.items_start())
                        .gap(tk.px(8.))
                        .px(tk.px(10.))
                        .py(tk.px(5.))
                        .rounded(tk.px(5.))
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            AppState::update_store(cx, |s| on_toggle(&mut s.git_graph));
                            this.clamp_hscroll_after_layout_change();
                            cx.notify();
                        }))
                        .child(div().flex_none().w(tk.px(12.)).text_color(accent).child({
                            let check = if checked { "\u{2713}" } else { "" };
                            check.test_text(check)
                        }))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .child(label.test_text(label))
                                .children(
                                    // `.gravatar-option small`: the caption's own
                                    // box wraps at 290px under the label (PIX-3(j)).
                                    caption.map(|note| {
                                        div()
                                            .id("graph-gravatar-note")
                                            .test_support()
                                            .max_w(tk.px(290.))
                                            .mt(tk.px(2.))
                                            .text_size(tk.text_px(11.)) // --font-size-caption
                                            .line_height(relative(1.3))
                                            .text_color(tk.c(|t| t.text_tertiary))
                                            .child(note.test_text(note))
                                    }),
                                ),
                        )
                        .into_any_element()
                };
                let toggle_row = |id, label, checked, on_toggle| {
                    caption_row(id, label, None, checked, on_toggle)
                };
                let sep = || div().h(px(1.)).mx(tk.px(6.)).my(tk.px(4.)).bg(border);
                div()
                    .id("graph-column-menu")
                    .test_support()
                    .absolute()
                    .left(x)
                    .top(y)
                    .min_w(tk.px(232.))
                    .p(tk.px(4.))
                    .rounded(tk.px(8.))
                    .bg(bg)
                    .border_1()
                    .border_color(border)
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    // `.commit-menu`/`.menu-item`: `--font-size-body` on a
                    // `<button>`'s normal line (PIX-2(d)).
                    .text_size(tk.text_px(14.))
                    .line_height(relative(crate::ui::button::LINE))
                    .text_color(text_primary)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .child(toggle_row(
                        "graph-col-author",
                        "Author",
                        prefs.show_author,
                        |p| p.show_author = !p.show_author,
                    ))
                    .child(toggle_row("graph-col-date", "Date", prefs.show_date, |p| {
                        p.show_date = !p.show_date
                    }))
                    .child(toggle_row(
                        "graph-col-commit",
                        "Commit",
                        prefs.show_commit,
                        |p| p.show_commit = !p.show_commit,
                    ))
                    .child(toggle_row(
                        "graph-col-parent",
                        "Parent",
                        prefs.show_parent,
                        |p| p.show_parent = !p.show_parent,
                    ))
                    .child(sep())
                    .child(toggle_row(
                        "graph-toggle-avatars",
                        "Avatars",
                        prefs.show_avatars,
                        |p| p.show_avatars = !p.show_avatars,
                    ))
                    // `.gravatar-option`: the consent row explains what
                    // it sends.
                    .child(caption_row(
                        "graph-toggle-gravatar",
                        "Use Gravatar",
                        Some(crate::domain::git_avatar::GRAVATAR_NOTE),
                        prefs.gravatar_enabled,
                        |p| p.gravatar_enabled = !p.gravatar_enabled,
                    ))
                    .child(sep())
                    .child(toggle_row(
                        "graph-toggle-detail-meta",
                        "Details metadata",
                        prefs.show_detail_meta,
                        |p| p.show_detail_meta = !p.show_detail_meta,
                    ))
                    .child(toggle_row(
                        "graph-toggle-mute-merges",
                        "Mute merge commits",
                        prefs.mute_merges,
                        |p| p.mute_merges = !p.mute_merges,
                    ))
                    .child(toggle_row(
                        "graph-toggle-mute-base-update-merges",
                        "Mute base-update merges",
                        prefs.mute_base_update_merges,
                        |p| p.mute_base_update_merges = !p.mute_base_update_merges,
                    ))
                    .child(toggle_row(
                        "graph-toggle-branch-tracing",
                        "Trace branches",
                        prefs.branch_tracing,
                        |p| p.branch_tracing = !p.branch_tracing,
                    ))
                    .into_any_element()
            }
            OverlayMenu::References {
                commit, chips, pos, ..
            } => {
                let (x, y) = clamp_pos(*pos, 260.0, 260.0);
                let mut rows: Vec<AnyElement> = Vec::new();
                let mut idx: usize = 0;
                if let Some(stash) = &commit.stash {
                    let label = format!("Stash: {stash}");
                    let c = commit.clone();
                    let ch = chips.clone();
                    let p = *pos;
                    rows.push(
                        div()
                            .id(idx)
                            .test_support()
                            .px(tk.px(10.))
                            .py(tk.px(5.))
                            .rounded(tk.px(5.))
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover))
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.open_commit_menu(
                                    c.clone(),
                                    ch.clone(),
                                    MenuScope::Row,
                                    p,
                                    true,
                                    window,
                                    cx,
                                );
                            }))
                            .child(
                                div()
                                    .id(SharedString::from(format!(
                                        "graph-refs-item-stash-{stash}"
                                    )))
                                    .test_support()
                                    .child(label.clone().test_text(label)),
                            )
                            .into_any_element(),
                    );
                    idx += 1;
                }
                for head in &chips.heads {
                    let remotes = if head.remotes.is_empty() {
                        String::new()
                    } else {
                        format!(
                            " ({})",
                            head.remotes
                                .iter()
                                .map(|r| format!("{r}/{}", head.name))
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    };
                    let label = format!("Branch: {}{remotes}", head.name);
                    let c = commit.clone();
                    let ch = chips.clone();
                    let branch_name = head.name.clone();
                    let p = *pos;
                    rows.push(
                        div()
                            .id(idx)
                            .test_support()
                            .px(tk.px(10.))
                            .py(tk.px(5.))
                            .rounded(tk.px(5.))
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover))
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.open_commit_menu(
                                    c.clone(),
                                    ch.clone(),
                                    MenuScope::Branch(branch_name.clone()),
                                    p,
                                    true,
                                    window,
                                    cx,
                                );
                            }))
                            .child(
                                div()
                                    .id(SharedString::from(format!(
                                        "graph-refs-item-branch-{}",
                                        head.name
                                    )))
                                    .test_support()
                                    .child(label.clone().test_text(label)),
                            )
                            .into_any_element(),
                    );
                    idx += 1;
                }
                for remote in &chips.remotes {
                    let label = format!("Remote: {}", remote.name);
                    let c = commit.clone();
                    let ch = chips.clone();
                    let rem = remote.clone();
                    let p = *pos;
                    rows.push(
                        div()
                            .id(idx)
                            .test_support()
                            .px(tk.px(10.))
                            .py(tk.px(5.))
                            .rounded(tk.px(5.))
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover))
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.open_commit_menu(
                                    c.clone(),
                                    ch.clone(),
                                    MenuScope::Remote(rem.clone()),
                                    p,
                                    true,
                                    window,
                                    cx,
                                );
                            }))
                            .child(
                                div()
                                    .id(SharedString::from(format!(
                                        "graph-refs-item-remote-{}",
                                        remote.name
                                    )))
                                    .test_support()
                                    .child(label.clone().test_text(label)),
                            )
                            .into_any_element(),
                    );
                    idx += 1;
                }
                for tag in &chips.tags {
                    let label = format!("Tag: {tag}");
                    let c = commit.clone();
                    let ch = chips.clone();
                    let tag_name = tag.clone();
                    let p = *pos;
                    rows.push(
                        div()
                            .id(idx)
                            .test_support()
                            .px(tk.px(10.))
                            .py(tk.px(5.))
                            .rounded(tk.px(5.))
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover))
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.open_commit_menu(
                                    c.clone(),
                                    ch.clone(),
                                    MenuScope::Tag(tag_name.clone()),
                                    p,
                                    true,
                                    window,
                                    cx,
                                );
                            }))
                            .child(
                                div()
                                    .id(SharedString::from(format!("graph-refs-item-tag-{tag}")))
                                    .test_support()
                                    .child(label.clone().test_text(label)),
                            )
                            .into_any_element(),
                    );
                    idx += 1;
                }
                div()
                    .id("popup-menu")
                    .test_support()
                    .absolute()
                    .left(x)
                    .top(y)
                    .min_w(tk.px(232.))
                    .max_w(px(max_w.min(420.0)))
                    .max_h(tk.px(360.))
                    .overflow_y_scroll()
                    .p(tk.px(4.))
                    .rounded(tk.px(8.))
                    .bg(bg)
                    .border_1()
                    .border_color(border)
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    // `.commit-menu`/`.menu-item`: `--font-size-body` on a
                    // `<button>`'s normal line (PIX-2(d)).
                    .text_size(tk.text_px(14.))
                    .line_height(relative(crate::ui::button::LINE))
                    .text_color(text_primary)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .children(rows)
                    .into_any_element()
            }
            OverlayMenu::CommitActions {
                commit,
                chips,
                scope,
                pos,
                ..
            } => {
                let create_pr = match scope {
                    MenuScope::Branch(branch) => self.create_pr_item(Some(branch), cx),
                    _ => None,
                };
                let items = build_commit_menu_items(commit, chips, scope, create_pr);
                let est_h = (items.len() as f32 * 24.0 + 16.0).min(420.0);
                let (x, y) = clamp_pos(*pos, 260.0, est_h);
                let rows: Vec<AnyElement> = items
                    .into_iter()
                    .enumerate()
                    .map(|(idx, entry)| match entry {
                        BuiltItem::Separator => div()
                            .id(idx)
                            .test_support()
                            .h(px(1.))
                            .mx(tk.px(6.))
                            .my(tk.px(4.))
                            .bg(border)
                            .into_any_element(),
                        BuiltItem::Disabled { id, label, reason } => div()
                            .id(idx)
                            .test_support()
                            .px(tk.px(10.))
                            .py(tk.px(5.))
                            .flex()
                            .items_center()
                            .gap(tk.px(8.))
                            .whitespace_nowrap()
                            .opacity(0.5)
                            .child({
                                let inner = div().child(label.clone().test_text(label));
                                match id {
                                    Some(named) => inner
                                        .id(SharedString::from(named))
                                        .test_support()
                                        .into_any_element(),
                                    None => inner.into_any_element(),
                                }
                            })
                            .child(
                                div()
                                    .text_size(tk.text_px(11.))
                                    .child(reason.clone().test_text(reason)),
                            )
                            .into_any_element(),
                        BuiltItem::Action { id, label, cmd } => {
                            let base = div()
                                .id(idx)
                                .test_support()
                                .px(tk.px(10.))
                                .py(tk.px(5.))
                                .rounded(tk.px(5.))
                                .whitespace_nowrap()
                                .cursor_pointer()
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(move |this, _: &ClickEvent, w, cx| {
                                    this.overlay_menu = None;
                                    this.on_menu(&cmd, w, cx);
                                }));
                            let inner = div().child(label.clone().test_text(label));
                            let inner = match id {
                                Some(named) => inner
                                    .id(SharedString::from(named))
                                    .test_support()
                                    .into_any_element(),
                                None => inner.into_any_element(),
                            };
                            base.child(inner).into_any_element()
                        }
                    })
                    .collect();
                div()
                    .id("popup-menu")
                    .test_support()
                    .absolute()
                    .left(x)
                    .top(y)
                    .min_w(tk.px(232.))
                    .max_h(tk.px(420.))
                    .overflow_y_scroll()
                    .p(tk.px(4.))
                    .rounded(tk.px(8.))
                    .bg(bg)
                    .border_1()
                    .border_color(border)
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    // `.commit-menu`/`.menu-item`: `--font-size-body` on a
                    // `<button>`'s normal line (PIX-2(d)).
                    .text_size(tk.text_px(14.))
                    .line_height(relative(crate::ui::button::LINE))
                    .text_color(text_primary)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .children(rows)
                    .into_any_element()
            }
        };

        Some(
            div()
                .id("graph-menu-backdrop")
                .test_support()
                .absolute()
                .inset_0()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, w, cx| {
                        this.overlay_menu = None;
                        this.focus(w, cx);
                        cx.notify();
                        cx.stop_propagation();
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                        // One-click backdrop right-click (#263): if the pointer
                        // is over a different commit row, switch directly to its
                        // menu instead of merely dismissing the previous one.
                        if !this.open_menu_at_point(ev.position, window, cx) {
                            this.overlay_menu = None;
                            cx.notify();
                        }
                        cx.stop_propagation();
                    }),
                )
                .child(content)
                .into_any_element(),
        )
    }
}

/// Builds the commit action menu items. For [`MenuScope::Row`], preserves the
/// exact slot ordering (including separators) asserted by `tests/ui_git_graph.rs`.
/// For chip-scoped menus (`Branch`/`Remote`/`Tag`), scopes Checkout, Rename,
/// Tracking Checkout, and Delete entries strictly to the clicked ref (#405, #432, #1082).
fn build_commit_menu_items(
    c: &GraphCommit,
    chips: &RefChips,
    scope: &MenuScope,
    create_pr: Option<crate::domain::git_pr::CreatePrItem>,
) -> Vec<BuiltItem> {
    let oid = c.oid.clone();
    if let Some(stash) = &c.stash {
        return vec![
            BuiltItem::Action {
                id: None,
                label: format!("Apply Stash {stash}"),
                cmd: MenuCmd::StashApply(stash.clone()),
            },
            BuiltItem::Action {
                id: None,
                label: format!("Pop Stash {stash}"),
                cmd: MenuCmd::StashPop(stash.clone()),
            },
            BuiltItem::Separator,
            BuiltItem::Action {
                id: None,
                label: "Copy Commit Hash".into(),
                cmd: MenuCmd::CopyHash(oid),
            },
        ];
    }

    let checkout_branch = match scope {
        MenuScope::Branch(b) => Some(b.clone()),
        _ => chips.heads.first().map(|h| h.name.clone()),
    };

    let mut out = vec![
        BuiltItem::Action {
            id: None,
            label: "Create Branch\u{2026}".into(),
            cmd: MenuCmd::CreateBranch(oid.clone()),
        },
        BuiltItem::Action {
            id: None,
            label: "Create Tag\u{2026}".into(),
            cmd: MenuCmd::CreateTag(oid.clone()),
        },
        BuiltItem::Separator,
    ];

    match scope {
        MenuScope::Remote(remote) => {
            out.push(BuiltItem::Action {
                id: Some("graph-menu-checkout-tracking".into()),
                label: format!("Checkout {} (tracking {})", remote.branch, remote.name),
                cmd: MenuCmd::CheckoutTracking {
                    remote: remote.remote.clone(),
                    branch: remote.branch.clone(),
                },
            });
        }
        MenuScope::Row => {
            for remote in &chips.remotes {
                out.push(BuiltItem::Action {
                    id: Some("graph-menu-checkout-tracking".into()),
                    label: format!("Checkout {} (tracking {})", remote.branch, remote.name),
                    cmd: MenuCmd::CheckoutTracking {
                        remote: remote.remote.clone(),
                        branch: remote.branch.clone(),
                    },
                });
            }
        }
        MenuScope::Branch(_) | MenuScope::Tag(_) => {}
    }

    let checkout_label = match &checkout_branch {
        Some(b) => format!("Checkout {b}"),
        None => "Checkout (detached)".into(),
    };
    out.push(BuiltItem::Action {
        id: None,
        label: checkout_label,
        cmd: MenuCmd::Checkout {
            branch: checkout_branch.clone(),
            oid: oid.clone(),
        },
    });
    out.push(BuiltItem::Action {
        id: None,
        label: "Cherry-pick".into(),
        cmd: MenuCmd::CherryPick(oid.clone()),
    });
    out.push(BuiltItem::Action {
        id: None,
        label: "Revert".into(),
        cmd: MenuCmd::Revert(oid.clone()),
    });
    out.push(BuiltItem::Separator);
    out.push(BuiltItem::Action {
        id: None,
        label: "Merge into current branch".into(),
        cmd: MenuCmd::Merge(checkout_branch.unwrap_or_else(|| oid.clone())),
    });
    out.push(BuiltItem::Action {
        id: None,
        label: "Rebase current branch on this Commit".into(),
        cmd: MenuCmd::Rebase(oid.clone()),
    });
    out.push(BuiltItem::Action {
        id: None,
        label: "Reset current branch to this Commit\u{2026}".into(),
        cmd: MenuCmd::Reset {
            oid: oid.clone(),
            summary: c.summary.clone(),
        },
    });

    match scope {
        MenuScope::Branch(b) => {
            out.push(BuiltItem::Action {
                id: None,
                label: format!("Rename Branch '{b}'\u{2026}"),
                cmd: MenuCmd::Rename(b.clone()),
            });
        }
        MenuScope::Row => {
            for head in &chips.heads {
                out.push(BuiltItem::Action {
                    id: None,
                    label: format!("Rename Branch '{}'\u{2026}", head.name),
                    cmd: MenuCmd::Rename(head.name.clone()),
                });
            }
        }
        MenuScope::Remote(_) | MenuScope::Tag(_) => {}
    }

    // A local-branch-scoped menu offers PR creation (#1847).
    if let Some(item) = create_pr {
        let id = Some("graph-menu-create-pr".to_string());
        let label = "Create pull request\u{2026}".to_string();
        out.push(match item.disabled {
            Some(reason) => BuiltItem::Disabled { id, label, reason },
            None => BuiltItem::Action {
                id,
                label,
                cmd: MenuCmd::CreatePr(item.branch),
            },
        });
    }

    let deletable_branches: Vec<(String, Vec<String>)> = chips
        .heads
        .iter()
        .filter(|h| !h.active)
        .filter(|h| match scope {
            MenuScope::Branch(b) => &h.name == b,
            MenuScope::Row => true,
            MenuScope::Remote(_) | MenuScope::Tag(_) => false,
        })
        .map(|h| (h.name.clone(), h.remotes.clone()))
        .collect();
    let deletable_tags: Vec<String> = match scope {
        MenuScope::Tag(t) => vec![t.clone()],
        MenuScope::Row => chips.tags.clone(),
        MenuScope::Branch(_) | MenuScope::Remote(_) => Vec::new(),
    };
    // Every remote chip of the row, whatever the scope
    // (`GitGraphCommitMenu.svelte`'s `menuChips.remotes`).
    let remotes = &chips.remotes;
    if !deletable_branches.is_empty() || !remotes.is_empty() || !deletable_tags.is_empty() {
        out.push(BuiltItem::Separator);
        for (name, remotes) in deletable_branches {
            out.push(BuiltItem::Action {
                id: None,
                label: format!("Delete Branch '{name}'\u{2026}"),
                cmd: MenuCmd::DeleteBranch { name, remotes },
            });
        }
        for remote in remotes {
            out.push(BuiltItem::Action {
                id: Some(format!("graph-menu-delete-remote-{}", remote.name)),
                label: format!("Delete Remote Branch '{}'", remote.name),
                cmd: MenuCmd::DeleteRemoteBranch {
                    remote: remote.remote.clone(),
                    branch: remote.branch.clone(),
                },
            });
        }
        for tag in deletable_tags {
            out.push(BuiltItem::Action {
                id: None,
                label: format!("Delete Tag '{tag}'\u{2026}"),
                cmd: MenuCmd::DeleteTag(tag),
            });
        }
    }

    out.push(BuiltItem::Separator);
    out.push(BuiltItem::Action {
        id: None,
        label: "Copy Commit Hash".into(),
        cmd: MenuCmd::CopyHash(oid),
    });
    out.push(BuiltItem::Action {
        id: None,
        label: "Copy Commit Subject".into(),
        cmd: MenuCmd::CopySubject(c.summary.clone()),
    });
    out
}
