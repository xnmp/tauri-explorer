//! Branch filter popover (`GitGraphBranchFilter.svelte`, #342, #381, #411-#413,
//! #515, #529, #1083, #1281): fork-point merge-base lookup with exact ref
//! identities, debounced file-path filter, branch search, local-only /
//! hide-remote-only / all-branches toggles, author creator checkboxes, and
//! per-branch rows with `only` buttons.

use std::collections::HashSet;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::git_graph::{
    author_options, branch_ref, branches_by_author, filter_branches_by_query, is_author_shown,
    is_branch_shown, remote_only_branch_names, toggle_all_branches, toggle_author_in_filter,
    toggle_branch_in_filter, BranchEntry,
};
use crate::model::git_graph::{self as model, GraphFilter, MergeBaseState};
use crate::model::store::SavedGraphFilter;
use crate::ui::app_state::AppState;
use crate::ui::theme::Tokens;

use super::{CheckRow, GitGraphView, GraphEvent};

impl GitGraphView {
    /// Sets the file-path filter debounce delay (tests use this to exercise
    /// the #1281 debounced-reload vs merge-base race deterministically).
    pub fn set_path_filter_debounce(&mut self, delay: Duration) {
        self.path_debounce_delay = delay;
    }

    /// Sets artificial latency for merge-base lookups (tests use this to
    /// exercise watcher retirement during an in-flight lookup, #1083).
    pub fn set_merge_base_latency(&mut self, delay: Duration) {
        self.merge_base_latency = delay;
    }

    pub fn branch_search_input(&self) -> Option<Entity<InputState>> {
        self.branch_search_input.as_ref().map(|(i, _)| i.clone())
    }

    pub fn set_merge_base_branches(
        &mut self,
        first_ref: Option<String>,
        second_ref: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.first_merge_ref = first_ref;
        self.second_merge_ref = second_ref;
        self.graph.cancel_merge_base();
        cx.notify();
    }

    pub(super) fn persist_repo_filter(&self, cx: &mut App) {
        let root = self.graph.root().to_string();
        let saved = SavedGraphFilter {
            branches: self.graph.filter.branches.clone(),
            local_only: self.graph.filter.local_only,
            hide_remote_only: self.graph.filter.hide_remote_only,
        };
        AppState::update_store(cx, |store| {
            if saved == SavedGraphFilter::default() {
                store.git_graph.repo_filters.remove(&root);
            } else {
                store.git_graph.repo_filters.insert(root, saved);
            }
        });
    }

    pub(super) fn schedule_path_filter_reload(&mut self, value: String, cx: &mut Context<Self>) {
        self.graph.filter.file_path = value;
        self.path_debounce_task = None;
        let delay = self.path_debounce_delay;
        if delay.is_zero() {
            self.reload(cx);
            return;
        }
        let executor = cx.background_executor().clone();
        self.path_debounce_task = Some(cx.spawn(async move |this, cx| {
            executor.timer(delay).await;
            this.update(cx, |this, cx| {
                this.path_debounce_task = None;
                this.reload(cx);
            })
            .ok();
        }));
        cx.notify();
    }

    /// Starts the fork-point jump (`jumpToMergeBase`, #1083, #1281, R:gg-02):
    /// synchronously cancels any pending debounced path-filter reload before
    /// awaiting `git_history::merge_base`, then clears history filters, pages
    /// through history if needed, and selects + reveals the ancestor commit.
    pub fn jump_to_merge_base(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(first_ref), Some(second_ref)) =
            (self.first_merge_ref.clone(), self.second_merge_ref.clone())
        else {
            return;
        };
        if first_ref == second_ref || self.graph.merge_base_busy() {
            return;
        }
        let first_label = ref_display_label(&first_ref);
        let second_label = ref_display_label(&second_ref);
        // #1281 (C:afe5cc888): cancel pending debounced filter reload
        // synchronously at lookup acceptance, BEFORE any await!
        self.path_debounce_task = None;
        let Some(ticket) = self
            .graph
            .begin_merge_base(first_label.clone(), second_label.clone())
        else {
            return;
        };
        let root = self.graph.root().to_string();
        let latency = self.merge_base_latency;
        let bg = cx.background_executor().clone();
        let path_input = self.path_input.as_ref().map(|(i, _)| i.clone());
        let win_handle = window.window_handle();
        self.merge_base_task = Some(cx.spawn(async move |this, cx| {
            if !latency.is_zero() {
                bg.timer(latency).await;
            }
            let r = root.clone();
            let f = first_ref.clone();
            let s = second_ref.clone();
            let found = bg
                .spawn(async move { model::find_merge_base(&r, &f, &s) })
                .await;
            let oid = match found {
                Ok(Some(oid)) => oid,
                Ok(None) => {
                    let _ = this.update(cx, |this, cx| {
                        this.graph.settle_merge_base(
                            ticket,
                            Err("These branches have no common ancestor".into()),
                        );
                        cx.notify();
                    });
                    return;
                }
                Err(e) => {
                    let _ = this.update(cx, |this, cx| {
                        this.graph.settle_merge_base(ticket, Err(e));
                        cx.notify();
                    });
                    return;
                }
            };

            // Check still current before clearing filters and revealing.
            let still_current = this
                .read_with(cx, |this, _| this.graph.is_merge_base_current(ticket))
                .unwrap_or(false);
            if !still_current {
                return;
            }

            // Clear history curation if any filter is active, then reload cleanly
            // without cancelling this merge-base lookup.
            let needs_clear = this
                .read_with(cx, |this, _| {
                    this.graph.filter != GraphFilter::default()
                })
                .unwrap_or(false);
            if needs_clear {
                if let Some(input) = path_input {
                    let _ = cx.update_window(win_handle, |_, w, cx| {
                        input.update(cx, |s, cx| s.set_value("", w, cx));
                    });
                }
                let reload_req = this
                    .update(cx, |this, cx| {
                        if !this.graph.is_merge_base_current(ticket) {
                            return None;
                        }
                        this.graph.filter = GraphFilter::default();
                        this.persist_repo_filter(cx);
                        let (rt, limit) = this.graph.request_reload_for_reveal();
                        Some((rt, limit))
                    })
                    .ok()
                    .flatten();
                let Some((reload_ticket, limit)) = reload_req else {
                    return;
                };
                let r = root.clone();
                let snap = bg
                    .spawn(async move {
                        model::load_snapshot(
                            &r,
                            &GraphFilter::default(),
                            limit,
                            &AtomicBool::new(false),
                        )
                    })
                    .await;
                let ok = this
                    .update(cx, |this, cx| {
                        if !this.graph.is_merge_base_current(ticket) {
                            return false;
                        }
                        let applied =
                            this.graph.apply_reload(reload_ticket, snap, AppState::now_ms());
                        if applied {
                            this.sync_list_reset();
                            cx.emit(GraphEvent::TargetsChanged);
                            cx.notify();
                        }
                        applied
                    })
                    .unwrap_or(false);
                if !ok {
                    return;
                }
            }

            // Page through history until `oid` is loaded or history ends.
            loop {
                let state = this
                    .update(cx, |this, _| {
                        if !this.graph.is_merge_base_current(ticket) {
                            return None;
                        }
                        if this.graph.position_of(&oid).is_some() {
                            return Some(Ok(true));
                        }
                        match this.graph.request_more() {
                            Some((mt, cursor)) => Some(Err((
                                mt,
                                cursor,
                                this.graph.filter.clone(),
                                this.graph.refs().cloned().unwrap_or_default(),
                            ))),
                            None => Some(Ok(false)),
                        }
                    })
                    .ok()
                    .flatten();
                match state {
                    None => return,
                    Some(Ok(true)) => break,
                    Some(Ok(false)) => {
                        let _ = this.update(cx, |this, cx| {
                            this.graph.settle_merge_base(
                                ticket,
                                Err("Could not reveal the merge-base; history changed or is incomplete. Try again.".into()),
                            );
                            cx.notify();
                        });
                        return;
                    }
                    Some(Err((mt, cursor, filter, refs))) => {
                        let r = root.clone();
                        let page = bg
                            .spawn(async move {
                                model::load_more(
                                    &r,
                                    &filter,
                                    &refs,
                                    &cursor,
                                    &AtomicBool::new(false),
                                )
                            })
                            .await;
                        let appended = this
                            .update(cx, |this, cx| {
                                if !this.graph.is_merge_base_current(ticket) {
                                    return false;
                                }
                                let old_len = this.graph.rows().len();
                                let out = this.graph.apply_more(mt, page);
                                if out == model::MoreOutcome::Appended {
                                    let new_len = this.graph.rows().len();
                                    this.list.splice(old_len..old_len, new_len - old_len);
                                    cx.notify();
                                    true
                                } else {
                                    false
                                }
                            })
                            .unwrap_or(false);
                        if !appended {
                            let _ = this.update(cx, |this, cx| {
                                this.graph.settle_merge_base(
                                    ticket,
                                    Err("Could not reveal the merge-base; history changed or is incomplete. Try again.".into()),
                                );
                                cx.notify();
                            });
                            return;
                        }
                    }
                }
            }

            // Reveal and settle!
            let _ = this.update(cx, |this, cx| {
                if !this.graph.is_merge_base_current(ticket) {
                    return;
                }
                if this.graph.settle_merge_base(ticket, Ok(oid.clone())) {
                    this.filter_open = false;
                    this.merge_picker_open = None;
                    this.select_without_cancelling_merge_base(&oid, cx);
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    pub(super) fn render_filter_popover(
        &self,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.filter_open {
            return None;
        }
        let refs = self.graph.refs().cloned().unwrap_or_default();
        let entries = refs.branch_entries();
        let remote_only: HashSet<String> = remote_only_branch_names(&entries).into_iter().collect();
        let hidden_remote_only: HashSet<String> = if self.graph.filter.hide_remote_only {
            remote_only.clone()
        } else {
            HashSet::new()
        };
        let filter = self.graph.filter.clone();
        let filtered_branches = filter_branches_by_query(&entries, &self.branch_query);
        let authors_map = self.graph.branch_authors();
        let author_list = author_options(authors_map);

        // Fork point section (#1083).
        let first_label = self
            .first_merge_ref
            .as_deref()
            .map(ref_display_label)
            .unwrap_or_else(|| "First branch\u{2026}".into());
        let second_label = self
            .second_merge_ref
            .as_deref()
            .map(ref_display_label)
            .unwrap_or_else(|| "Second branch\u{2026}".into());
        let busy = self.graph.merge_base_busy();
        let can_jump = !busy
            && self.first_merge_ref.is_some()
            && self.second_merge_ref.is_some()
            && self.first_merge_ref != self.second_merge_ref;
        let mb_error = match self.graph.merge_base() {
            MergeBaseState::Error(e) => Some(e.clone()),
            _ => None,
        };
        let picker_1 = self.render_merge_picker(1, &entries, tk, cx);
        let picker_2 = self.render_merge_picker(2, &entries, tk, cx);

        let heading = |text: &'static str| {
            div()
                .pt(tk.px(4.))
                .text_size(tk.px(10.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(tk.c(|t| t.text_tertiary))
                .child(text)
        };

        let mut rows: Vec<AnyElement> = vec![
            self.check_row(
                CheckRow {
                    id: "graph-filter-local".into(),
                    label: "Local branches only".into(),
                    checked: filter.local_only,
                    disabled: false,
                },
                tk,
                |this, cx| {
                    this.set_filter(|f| f.local_only = !f.local_only, cx);
                    this.persist_repo_filter(cx);
                },
                cx,
            ),
            self.check_row(
                CheckRow {
                    id: "graph-filter-hide-remote".into(),
                    label: "Hide remote-only branches".into(),
                    checked: filter.hide_remote_only,
                    disabled: false,
                },
                tk,
                |this, cx| {
                    this.set_filter(|f| f.hide_remote_only = !f.hide_remote_only, cx);
                    this.persist_repo_filter(cx);
                },
                cx,
            ),
            self.check_row(
                CheckRow {
                    id: "graph-filter-all".into(),
                    label: "All branches".into(),
                    checked: filter.branches.is_none(),
                    disabled: false,
                },
                tk,
                |this, cx| {
                    let next = toggle_all_branches(this.graph.filter.branches.as_deref());
                    this.set_filter(|f| f.branches = next, cx);
                    this.persist_repo_filter(cx);
                },
                cx,
            ),
        ];

        // Authors section (#411, #412, RM-7).
        if !author_list.is_empty() {
            rows.push(heading("AUTHORS").into_any_element());
            for author in author_list {
                let governed =
                    branches_by_author(&entries, authors_map, &author, &hidden_remote_only);
                let checked =
                    is_author_shown(&governed, filter.branches.as_deref(), &hidden_remote_only);
                let governed_click = governed.clone();
                rows.push(self.check_row(
                    CheckRow {
                        id: format!("graph-filter-author-{author}"),
                        label: author,
                        checked,
                        disabled: governed.is_empty(),
                    },
                    tk,
                    move |this, cx| {
                        let all = this.all_branch_names();
                        let next = toggle_author_in_filter(
                            this.graph.filter.branches.as_deref(),
                            &all,
                            &governed_click,
                        );
                        this.set_filter(|f| f.branches = next, cx);
                        this.persist_repo_filter(cx);
                    },
                    cx,
                ));
            }
        }

        if filtered_branches.is_empty() {
            rows.push(
                div()
                    .px(tk.px(6.))
                    .py(tk.px(4.))
                    .text_size(tk.px(12.))
                    .text_color(tk.c(|t| t.text_tertiary))
                    .child("No branches")
                    .into_any_element(),
            );
        } else {
            let accent = tk.c(|t| t.accent);
            let hover = tk.c(|t| t.hover);
            for entry in filtered_branches {
                let hidden = hidden_remote_only.contains(&entry.name);
                let shown = is_branch_shown(&entry.name, filter.branches.as_deref(), hidden);
                let name = entry.name.clone();
                let only_name = entry.name.clone();
                rows.push(
                    div()
                        .flex()
                        .items_center()
                        .gap(tk.px(4.))
                        .h(tk.px(22.))
                        .px(tk.px(4.))
                        .rounded(tk.px(4.))
                        .hover(move |s| s.bg(hover))
                        .child(
                            div()
                                .id(SharedString::from(format!(
                                    "graph-filter-branch-{}",
                                    entry.name
                                )))
                                .test_support()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(tk.px(6.))
                                .text_size(tk.px(12.))
                                .when(hidden, |d| d.opacity(0.5))
                                .when(!hidden, |d| {
                                    d.cursor_pointer().on_click(cx.listener(
                                        move |this, _: &ClickEvent, _, cx| {
                                            let all = this.all_branch_names();
                                            let next = toggle_branch_in_filter(
                                                this.graph.filter.branches.as_deref(),
                                                &all,
                                                &name,
                                            );
                                            this.set_filter(|f| f.branches = next, cx);
                                            this.persist_repo_filter(cx);
                                        },
                                    ))
                                })
                                .child(
                                    div()
                                        .flex_none()
                                        .size(tk.px(12.))
                                        .rounded(px(3.))
                                        .border_1()
                                        .border_color(tk.c(|t| t.text_secondary))
                                        .when(shown, |d| d.bg(accent)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .child(entry.name.clone().test_text(entry.name.clone())),
                                ),
                        )
                        .when(entry.remote, |d| {
                            d.child(
                                div()
                                    .flex_none()
                                    .px(tk.px(3.))
                                    .rounded(tk.px(3.))
                                    .border_1()
                                    .border_color(tk.c(|t| t.divider))
                                    .text_size(tk.px(10.))
                                    .text_color(tk.c(|t| t.text_tertiary))
                                    .child("remote"),
                            )
                        })
                        .when(!hidden, |d| {
                            d.child(
                                div()
                                    .id(SharedString::from(format!(
                                        "graph-filter-only-{}",
                                        only_name
                                    )))
                                    .test_support()
                                    .flex_none()
                                    .px(tk.px(3.))
                                    .text_size(tk.px(11.))
                                    .text_color(accent)
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.set_filter(
                                            |f| f.branches = Some(vec![only_name.clone()]),
                                            cx,
                                        );
                                        this.persist_repo_filter(cx);
                                    }))
                                    .child("only"),
                            )
                        })
                        .into_any_element(),
                );
            }
        }

        let jump_label = if busy {
            "Finding merge-base\u{2026}"
        } else {
            "Jump to merge-base"
        };
        let popover_max_h = (self.pane_height - 40.0).clamp(320.0, 560.0);
        Some(
            div()
                .id("graph-filter-bar")
                .test_support()
                .flex()
                .flex_col()
                .gap(tk.px(3.))
                .p(tk.px(6.))
                .max_h(px(popover_max_h))
                .overflow_y_scroll()
                .border_b_1()
                .border_color(tk.c(|t| t.divider))
                .bg(tk.c(|t| t.card_secondary))
                .child(heading("FORK POINT"))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(tk.px(6.))
                        .child(
                            div()
                                .id("graph-merge-first")
                                .test_support()
                                .px(tk.px(8.))
                                .py(tk.px(4.))
                                .rounded(tk.px(4.))
                                .border_1()
                                .border_color(tk.c(|t| t.divider))
                                .bg(tk.c(|t| t.background))
                                .text_size(tk.px(11.))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.merge_picker_open = if this.merge_picker_open == Some(1) {
                                        None
                                    } else {
                                        Some(1)
                                    };
                                    cx.notify();
                                }))
                                .child(first_label.clone().test_text(first_label)),
                        )
                        .child(
                            div()
                                .id("graph-merge-second")
                                .test_support()
                                .px(tk.px(8.))
                                .py(tk.px(4.))
                                .rounded(tk.px(4.))
                                .border_1()
                                .border_color(tk.c(|t| t.divider))
                                .bg(tk.c(|t| t.background))
                                .text_size(tk.px(11.))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.merge_picker_open = if this.merge_picker_open == Some(2) {
                                        None
                                    } else {
                                        Some(2)
                                    };
                                    cx.notify();
                                }))
                                .child(second_label.clone().test_text(second_label)),
                        )
                        .child(
                            div()
                                .id("graph-merge-jump")
                                .test_support()
                                .px(tk.px(10.))
                                .py(tk.px(4.))
                                .rounded(tk.px(4.))
                                .border_1()
                                .border_color(tk.c(|t| t.divider))
                                .bg(tk.c(|t| t.hover))
                                .text_size(tk.px(11.))
                                .when(!can_jump, |d| d.opacity(0.5))
                                .when(can_jump, |d| {
                                    d.cursor_pointer().on_click(cx.listener(
                                        |this, _: &ClickEvent, w, cx| {
                                            this.jump_to_merge_base(w, cx);
                                        },
                                    ))
                                })
                                .child(jump_label.test_text(jump_label)),
                        ),
                )
                .children(picker_1)
                .children(picker_2)
                .child(
                    div()
                        .text_size(tk.px(11.))
                        .text_color(tk.c(|t| t.text_secondary))
                        .child("Shows all branches and clears history filters."),
                )
                .children(mb_error.map(|e| {
                    div()
                        .id("graph-merge-error")
                        .test_support()
                        .text_size(tk.px(11.))
                        .text_color(tk.c(|t| t.critical))
                        .child(e.clone().test_text(e))
                }))
                .child(heading("COMMITS"))
                .children(
                    self.path_input
                        .as_ref()
                        .map(|(i, _)| Input::new(i).cleanable(true)),
                )
                .child(heading("BRANCHES"))
                .children(
                    self.branch_search_input
                        .as_ref()
                        .map(|(i, _)| Input::new(i).cleanable(true)),
                )
                .children(rows)
                .into_any_element(),
        )
    }
}

fn ref_display_label(full_ref: &str) -> String {
    full_ref
        .strip_prefix("refs/heads/")
        .or_else(|| full_ref.strip_prefix("refs/remotes/"))
        .unwrap_or(full_ref)
        .to_string()
}

impl GitGraphView {
    fn render_merge_picker(
        &self,
        which: u8,
        entries: &[BranchEntry],
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.merge_picker_open != Some(which) {
            return None;
        }
        let hover = tk.c(|t| t.hover);
        Some(
            div()
                .id(SharedString::from(format!("graph-merge-picker-{which}")))
                .test_support()
                .flex()
                .flex_col()
                .max_h(tk.px(120.))
                .overflow_y_scroll()
                .rounded(tk.px(4.))
                .border_1()
                .border_color(tk.c(|t| t.divider))
                .bg(tk.c(|t| t.background))
                .children(entries.iter().map(|b| {
                    let full = branch_ref(b);
                    let label = if b.remote {
                        format!("{} (remote)", b.name)
                    } else {
                        b.name.clone()
                    };
                    let id = format!("graph-merge-opt-{which}-{}", full);
                    div()
                        .id(SharedString::from(id))
                        .test_support()
                        .px(tk.px(6.))
                        .py(tk.px(3.))
                        .text_size(tk.px(11.))
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if which == 1 {
                                this.first_merge_ref = Some(full.clone());
                            } else {
                                this.second_merge_ref = Some(full.clone());
                            }
                            this.merge_picker_open = None;
                            this.graph.cancel_merge_base();
                            cx.notify();
                        }))
                        .child(label.clone().test_text(label))
                }))
                .into_any_element(),
        )
    }
}
