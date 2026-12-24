//! Branch filter popover (`GitGraphBranchFilter.svelte`, #342, #381, #411-#413,
//! #515, #529, #1083, #1281): fork-point merge-base lookup with exact ref
//! identities, debounced file-path filter, branch search, local-only /
//! hide-remote-only / all-branches toggles, author creator checkboxes, and
//! per-branch rows with `only` buttons.

use std::collections::HashSet;
#[cfg(any(test, feature = "test-support"))]
use std::time::Duration;

use futures::channel::oneshot;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::input::InputState;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::git_graph::{
    author_options, branch_ref, branches_by_author, filter_branches_by_query, is_author_shown,
    is_branch_shown, remote_only_branch_names, toggle_all_branches, toggle_author_in_filter,
    toggle_branch_in_filter, BranchEntry,
};
use crate::model::git_graph::{self as model, GraphFilter};
use crate::model::store::SavedGraphFilter;
use crate::ui::app_state::AppState;
use crate::ui::field::{Field, TextField};
use crate::ui::settings::{dropdown, Dropdown};
use crate::ui::theme::Tokens;
use crate::ui::tooltip::TooltipExt as _;

use super::{CheckRow, GitGraphView};

/// Why a found fork point could not be shown.
const UNREVEALED: &str =
    "Could not reveal the merge-base; history changed or is incomplete. Try again.";

/// Fork-point lookup state (`state/git-graph-branches.svelte.ts`, #1083, #1281).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum MergeBaseState {
    Idle,
    Busy,
    /// The header's "Fork point: …" label.
    Found(String),
    Error(String),
}

impl GitGraphView {
    /// Sets the file-path filter debounce delay (tests use this to exercise
    /// the #1281 debounced-reload vs merge-base race deterministically).
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_path_filter_debounce(&mut self, delay: Duration) {
        self.path_debounce_delay = delay;
    }

    /// Sets artificial latency for merge-base lookups (tests use this to
    /// exercise watcher retirement during an in-flight lookup, #1083).
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_merge_base_latency(&mut self, delay: Duration) {
        self.merge_base_latency = delay;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn branch_search_input(&self) -> Option<Entity<InputState>> {
        self.branch_search_input.as_ref().map(|(i, _)| i.clone())
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_merge_base_branches(
        &mut self,
        first_ref: Option<String>,
        second_ref: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.first_merge_ref = first_ref;
        self.second_merge_ref = second_ref;
        self.cancel_merge_base();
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

    pub(super) fn merge_base_busy(&self) -> bool {
        self.merge_base == MergeBaseState::Busy
    }

    /// Drops a lookup in flight, or the last one's outcome.
    pub(super) fn cancel_merge_base(&mut self) {
        self.merge_base_task = None;
        self.merge_base = MergeBaseState::Idle;
    }

    /// Looks up the fork point of the two chosen refs and selects it (#1083,
    /// #1281, R:gg-02). A selection, a reload or another choice meanwhile
    /// drops it ([`Self::cancel_merge_base`]).
    pub fn jump_to_merge_base(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(first), Some(second)) =
            (self.first_merge_ref.clone(), self.second_merge_ref.clone())
        else {
            return;
        };
        if first == second || self.merge_base_busy() {
            return;
        }
        // #1281 (C:afe5cc888): cancel pending debounced filter reload
        // synchronously at lookup acceptance, BEFORE any await!
        self.path_debounce_task = None;
        self.merge_base = MergeBaseState::Busy;
        let label = format!(
            "Fork point: {} / {}",
            ref_display_label(&first),
            ref_display_label(&second)
        );
        #[cfg(any(test, feature = "test-support"))]
        let latency = self.merge_base_latency;
        self.merge_base_task = Some(cx.spawn_in(window, async move |this, cx| {
            #[cfg(any(test, feature = "test-support"))]
            if !latency.is_zero() {
                cx.background_executor().timer(latency).await;
            }
            let found = Self::load_merge_base(&this, first, second, cx).await;
            this.update(cx, |this, cx| {
                match found {
                    Ok(oid) => {
                        this.merge_base = MergeBaseState::Found(label);
                        this.filter_open = false;
                        this.merge_picker_open = None;
                        this.select_without_cancelling_merge_base(&oid, cx);
                    }
                    Err(e) => this.merge_base = MergeBaseState::Error(e),
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// The common ancestor of two exact refs, once it is among the loaded
    /// rows: clears the history filters that may hide it, then pages down
    /// to it.
    async fn load_merge_base(
        this: &WeakEntity<Self>,
        first: String,
        second: String,
        cx: &mut AsyncWindowContext,
    ) -> Result<String, String> {
        let gone = |_| UNREVEALED.to_string();
        let root = this
            .read_with(cx, |this, _| this.graph.root().to_string())
            .map_err(gone)?;
        let oid = cx
            .background_executor()
            .spawn(async move { model::find_merge_base(&root, &first, &second) })
            .await?
            .ok_or("These branches have no common ancestor")?;
        let reloaded = this
            .update_in(cx, |this, window, cx| this.clear_filters(window, cx))
            .map_err(gone)?;
        if let Some(shown) = reloaded {
            shown.await.map_err(|_| UNREVEALED)?;
        }
        while this
            .read_with(cx, |this, _| this.graph.position_of(&oid).is_none())
            .map_err(gone)?
        {
            let page = this
                .update(cx, |this, cx| this.load_more(cx))
                .map_err(gone)?;
            page.ok_or(UNREVEALED)?.await.map_err(|_| UNREVEALED)?;
        }
        Ok(oid)
    }

    /// Drops every history filter and reloads when any was on; the receiver
    /// resolves once the whole history shows.
    fn clear_filters(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<oneshot::Receiver<()>> {
        if self.graph.filter == GraphFilter::default() {
            return None;
        }
        self.graph.filter = GraphFilter::default();
        self.persist_repo_filter(cx);
        if let Some((input, _)) = &self.path_input {
            input
                .clone()
                .update(cx, |s, cx| s.set_value("", window, cx));
        }
        Some(self.load_history(cx))
    }

    pub(super) fn render_filter_popover(
        &self,
        tk: &Tokens,
        window: &Window,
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
        let busy = self.merge_base_busy();
        let can_jump = !busy
            && self.first_merge_ref.is_some()
            && self.second_merge_ref.is_some()
            && self.first_merge_ref != self.second_merge_ref;
        let mb_error = match &self.merge_base {
            MergeBaseState::Error(e) => Some(e.clone()),
            _ => None,
        };
        let picker_1 = self.merge_select(1, &entries, first_label, tk, window, cx);
        let picker_2 = self.merge_select(2, &entries, second_label, tk, window, cx);

        let heading = |text: &'static str| {
            div()
                .px(tk.px(6.))
                .pt(tk.px(6.))
                .pb(tk.px(2.))
                // `.bf-heading { font-size: var(--font-size-caption);
                // letter-spacing: 0.08em }` (11px) in `.branch-popover`'s
                // weight 400 (TEXT-O2), on the body's `line-height: 1.5`.
                .text_size(tk.text_px(11.))
                .line_height(tk.px(11. * 1.5))
                .letter_spacing(tk.tracking(0.08, 11.))
                .text_color(tk.c(|t| t.text_tertiary))
                .child(text.test_text(text))
        };

        let mut rows: Vec<AnyElement> = vec![
            self.check_row(
                CheckRow {
                    id: "graph-filter-local".into(),
                    label: "Local branches only".into(),
                    title: "Hide history reachable only from remote-tracking branches".into(),
                    checked: filter.local_only,
                    disabled: false,
                },
                tk,
                |this, cx| {
                    this.set_filter(|f| f.local_only = !f.local_only, cx);
                },
                cx,
            ),
            self.check_row(
                CheckRow {
                    id: "graph-filter-hide-remote".into(),
                    label: "Hide remote-only branches".into(),
                    title: "Hide every remote branch that has no local counterpart".into(),
                    checked: filter.hide_remote_only,
                    disabled: false,
                },
                tk,
                |this, cx| {
                    this.set_filter(|f| f.hide_remote_only = !f.hide_remote_only, cx);
                },
                cx,
            ),
            self.check_row(
                CheckRow {
                    id: "graph-filter-all".into(),
                    label: "All branches".into(),
                    title: "Select or deselect every branch".into(),
                    checked: filter.branches.is_none(),
                    disabled: false,
                },
                tk,
                |this, cx| {
                    let next = toggle_all_branches(this.graph.filter.branches.as_deref());
                    this.set_filter(|f| f.branches = next, cx);
                },
                cx,
            ),
        ];

        // Authors section (#411, #412, RM-7).
        if !author_list.is_empty() {
            rows.push(heading("AUTHORS").into_any_element());
            for author in author_list.iter().cloned() {
                let governed =
                    branches_by_author(&entries, authors_map, &author, &hidden_remote_only);
                let checked =
                    is_author_shown(&governed, filter.branches.as_deref(), &hidden_remote_only);
                let governed_click = governed.clone();
                rows.push(self.check_row(
                    CheckRow {
                        id: format!("graph-filter-author-{author}"),
                        title: format!("Show or hide branches created by {author}").into(),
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
                    },
                    cx,
                ));
            }
        }

        if filtered_branches.is_empty() {
            // `.bf-empty`.
            rows.push(
                div()
                    .px(tk.px(8.))
                    .py(tk.px(6.))
                    .text_size(tk.text_px(14.))
                    .line_height(tk.px(14. * 1.5))
                    .text_color(tk.c(|t| t.text_tertiary))
                    .child("No branches")
                    .into_any_element(),
            );
        } else {
            let accent = tk.c(|t| t.accent);
            let tertiary = tk.c(|t| t.text_tertiary);
            for entry in filtered_branches.iter() {
                let hidden = hidden_remote_only.contains(&entry.name);
                let shown = is_branch_shown(&entry.name, filter.branches.as_deref(), hidden);
                let name = entry.name.clone();
                let only_name = entry.name.clone();
                // `.bf-row`; `.bf-bulk-hidden` greys a branch the bulk toggle
                // hides, which keeps its row but takes no click.
                rows.push(
                    super::filter_row(tk)
                        .group("bf-row")
                        .when(hidden, |d| d.text_color(tertiary))
                        .child(
                            div()
                                .id(SharedString::from(format!(
                                    "graph-filter-branch-{}",
                                    entry.name
                                )))
                                .gtk_tooltip(if hidden {
                                    format!(
                                        "{} is hidden by \"Hide remote-only branches\"",
                                        entry.name
                                    )
                                } else {
                                    format!("Show or hide {}", entry.name)
                                })
                                .test_support()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(tk.px(6.))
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
                                        },
                                    ))
                                })
                                .child(
                                    crate::ui::markdown::native_checkbox(shown, 12., tk)
                                        .when(hidden, |d| d.opacity(0.5)),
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
                        // `.bf-remote`: a caption chip.
                        .when(entry.remote, |d| {
                            d.child(
                                div()
                                    .flex_none()
                                    .px(tk.px(3.))
                                    .rounded(tk.radius(3.))
                                    .border_1()
                                    .border_color(tk.c(|t| t.divider))
                                    .text_size(tk.text_px(11.))
                                    .line_height(tk.px(11. * 1.5))
                                    .text_color(tertiary)
                                    .child("remote"),
                            )
                        })
                        // `.bf-only`: shown while the row is hovered.
                        .when(!hidden, |d| {
                            d.child(
                                div()
                                    .id(SharedString::from(format!(
                                        "graph-filter-only-{}",
                                        only_name
                                    )))
                                    .gtk_tooltip(format!("Show only {only_name}"))
                                    .test_support()
                                    .flex_none()
                                    .px(tk.px(2.))
                                    .text_size(tk.text_px(11.))
                                    .text_color(accent)
                                    .cursor_pointer()
                                    .opacity(0.)
                                    .group_hover("bf-row", |s| s.opacity(1.))
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.set_filter(
                                            |f| f.branches = Some(vec![only_name.clone()]),
                                            cx,
                                        );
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
        // `.branch-popover` (`GitGraphBranchFilter.svelte:256-270`): a 240px
        // card at `top: 27px; left: 6px` under the header's branch glyph,
        // `max-height: 320px`; only `.bf-list` scrolls.
        // `.bf-list { overflow-y: auto; padding: 0 4px 6px }`: the bar
        // takes its gutter once the rows overflow.
        let list = div()
            .id("graph-filter-scroller")
            .test_support()
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.filter_list_scroll)
            .px(tk.px(4.))
            .when(
                crate::ui::scrollbar::shows(&self.filter_list_scroll, true),
                |d| d.pr(tk.px(4. + tk.scrollbar().gutter)),
            )
            .pb(tk.px(6.))
            .children(rows);
        let card = div()
            .id("graph-filter-bar")
            .test_support()
            .absolute()
            .top(tk.px(27.))
            .left(tk.px(6.))
            .w(tk.px(POPOVER_WIDTH))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .max_h(tk.px(320.))
            .flex()
            .flex_col()
            .rounded(tk.radius(crate::ui::modal::RADIUS_SM))
            .border_1()
            .border_color(tk.c(|t| t.divider))
            .bg(tk.c(|t| t.background))
            // `box-shadow: 0 6px 24px rgba(0, 0, 0, 0.25)`.
            .shadow(vec![BoxShadow {
                color: black().opacity(0.25),
                offset: point(px(0.), tk.px(6.)),
                blur_radius: tk.px(24.),
                spread_radius: px(0.),
                inset: false,
            }])
            .occlude()
            .child(heading("FORK POINT"))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .gap(tk.px(6.))
                    .p(tk.px(6.))
                    .child(picker_1)
                    .child(picker_2)
                    .child(
                        div()
                            .id("graph-merge-jump")
                            .test_support()
                            .flex()
                            .justify_center()
                            .px(tk.px(12.))
                            .py(tk.px(5.))
                            .rounded(tk.radius(6.))
                            .border_1()
                            .border_color(tk.c(|t| t.divider))
                            .bg(tk.c(|t| t.hover))
                            .text_size(tk.text_px(13.))
                            // A `<button>`'s `normal` line.
                            .line_height(
                                tk.px(crate::domain::dialog::webkit_normal_line(13., tk.scale)),
                            )
                            // `.prompt-btn` has no `:disabled` rule and its author
                            // `color: var(--text-primary)` beats the UA's GrayText, so a
                            // disabled Jump looks like an enabled one; only clicks stop.
                            .text_color(tk.c(|t| t.text_primary))
                            .when(can_jump, |d| {
                                d.cursor_pointer().on_click(cx.listener(
                                    |this, _: &ClickEvent, w, cx| {
                                        this.jump_to_merge_base(w, cx);
                                    },
                                ))
                            })
                            .child(jump_label.test_text(jump_label)),
                    )
                    .child(
                        // `.bf-fork-hint`: caption size on the body's 1.5 line.
                        div()
                            .id("graph-merge-hint")
                            .test_support()
                            .text_size(tk.text_px(11.))
                            .line_height(tk.px(11. * 1.5))
                            .text_color(tk.c(|t| t.text_secondary))
                            .child("Shows all branches and clears history filters."),
                    )
                    .children(mb_error.map(|e| {
                        div()
                            .id("graph-merge-error")
                            .test_support()
                            .text_size(tk.text_px(11.))
                            .text_color(tk.c(|t| t.critical))
                            .child(e.clone().test_text(e))
                    })),
            )
            .child(heading("COMMITS"))
            .children(
                self.path_input
                    .as_ref()
                    .map(|(i, _)| branch_filter_field("graph-path-filter", i, tk)),
            )
            .child(heading("BRANCHES"))
            .children(
                self.branch_search_input
                    .as_ref()
                    .map(|(i, _)| branch_filter_field("graph-branch-search", i, tk)),
            )
            .child(
                // The frame holds the scroller and its bar, as the
                // `overflow: auto` box holds its own.
                div()
                    .id("graph-filter-list")
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .flex()
                    .flex_col()
                    .child(list)
                    .child(crate::ui::scrollbar::vertical(
                        "graph-filter-list-vbar",
                        &self.filter_list_scroll,
                        tk,
                    )),
            );
        // `.menu-backdrop` (`GitGraphBranchFilter.svelte:90-96`): a press
        // outside the card closes it and goes no further.
        Some(
            div()
                .id("graph-filter-backdrop")
                .test_support()
                .absolute()
                .inset_0()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, w, cx| {
                        this.filter_open = false;
                        this.merge_picker_open = None;
                        this.focus.focus(w, cx);
                        cx.notify();
                        cx.stop_propagation();
                    }),
                )
                .child(card)
                .into_any_element(),
        )
    }
}

/// `.branch-popover { width: 240px }`.
const POPOVER_WIDTH: f32 = 240.;

/// `.bf-search` / `.bf-path-search`: a plain text input with a 6px margin
/// (`GitGraphBranchFilter.svelte:272-280`; no clear button).
fn branch_filter_field(id: &'static str, input: &Entity<InputState>, tk: &Tokens) -> TextField {
    TextField::new(id, Field::BranchFilter, input).m(tk.px(6.))
}

fn ref_display_label(full_ref: &str) -> String {
    full_ref
        .strip_prefix("refs/heads/")
        .or_else(|| full_ref.strip_prefix("refs/remotes/"))
        .unwrap_or(full_ref)
        .to_string()
}

impl GitGraphView {
    /// `.bf-fork-controls select`: the settings dropdown chrome across the
    /// card's content width (240 - 2 border - 12 padding).
    fn merge_select(
        &self,
        which: u8,
        entries: &[BranchEntry],
        label: String,
        tk: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let chosen = if which == 1 {
            &self.first_merge_ref
        } else {
            &self.second_merge_ref
        };
        // The empty first option (`<option value="">First branch...</option>`)
        // clears the choice; option `ix` is `refs[ix - 1]`.
        let placeholder = if which == 1 {
            "First branch\u{2026}"
        } else {
            "Second branch\u{2026}"
        };
        let refs: Vec<String> = entries.iter().map(branch_ref).collect();
        let none = (
            ElementId::from(SharedString::from(format!("graph-merge-opt-{which}-"))),
            placeholder.to_string(),
            chosen.is_none(),
        );
        let options = std::iter::once(none)
            .chain(entries.iter().zip(&refs).map(|(b, full)| {
                let label = if b.remote {
                    format!("{} (remote)", b.name)
                } else {
                    b.name.clone()
                };
                (
                    ElementId::from(SharedString::from(format!(
                        "graph-merge-opt-{which}-{full}"
                    ))),
                    label,
                    chosen.as_deref() == Some(full.as_str()),
                )
            }))
            .collect();
        dropdown(
            Dropdown {
                trigger: SharedString::from(if which == 1 {
                    "graph-merge-first"
                } else {
                    "graph-merge-second"
                })
                .into(),
                list: SharedString::from(format!("graph-merge-picker-{which}")).into(),
                options,
                label,
                open: self.merge_picker_open == Some(which),
                max_width: None,
                fit_options: false,
                width: Some(POPOVER_WIDTH - 14.),
                height: Some(33.),
            },
            tk,
            window,
            cx,
            move |this: &mut GitGraphView, cx| {
                this.merge_picker_open = (this.merge_picker_open != Some(which)).then_some(which);
                cx.notify();
            },
            move |this: &mut GitGraphView, ix, _, cx| {
                let full = ix.checked_sub(1).map(|i| refs[i].clone());
                if which == 1 {
                    this.first_merge_ref = full;
                } else {
                    this.second_merge_ref = full;
                }
                this.merge_picker_open = None;
                this.cancel_merge_base();
                cx.notify();
            },
        )
    }
}
