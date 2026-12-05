//! Quick Open (Ctrl+P) and the command palette (Ctrl+Shift+P): one modal
//! list with a query input, keyboard selection and a background search.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::commands::{self, display_shortcut, spec, Availability, CommandId, Hit};
use crate::domain::git_graph::{PaletteAction, PaletteTarget};
use crate::domain::keybindings;
use crate::domain::{paths, wire};
use crate::model::quick_open;
use crate::ui::app_state::AppState;
use crate::ui::icons;
use crate::ui::theme::Tokens;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickerKind {
    QuickOpen,
    Commands,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PickerEvent {
    Dismissed,
    RunCommand(CommandId),
    /// A live Git target of the active pane's commit graph (#520).
    RunGitTarget(PaletteAction),
    OpenPath {
        path: String,
        is_dir: bool,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Command(CommandId),
    /// Index into the picker's Git targets.
    Git(usize),
    Path(quick_open::Hit),
}

pub struct Picker {
    pub kind: PickerKind,
    cwd: String,
    pub input: Entity<InputState>,
    pub items: Vec<Item>,
    pub selected: usize,
    pub searching: bool,
    cancel: Arc<AtomicBool>,
    search_task: Option<Task<()>>,
    scroll: UniformListScrollHandle,
    /// Whether the active pane shows the commit graph (command availability).
    available: Availability,
    git_targets: Vec<PaletteTarget>,
    _sub: Subscription,
}

impl EventEmitter<PickerEvent> for Picker {}

impl Picker {
    pub fn new(kind: PickerKind, cwd: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let available = Availability {
            graph_active: false,
            git_graph_enabled: AppState::get(cx).settings.enable_git_graph,
            address_bar_hidden: !AppState::get(cx).settings.show_address_bar,
        };
        Self::with_git(kind, cwd, available, Vec::new(), window, cx)
    }

    /// The command palette over the active pane's graph state: graph-only
    /// commands are offered while it shows a graph, plus its Git targets.
    pub fn with_git(
        kind: PickerKind,
        cwd: String,
        available: Availability,
        git_targets: Vec<PaletteTarget>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let placeholder = match kind {
            PickerKind::QuickOpen => "Search files...",
            PickerKind::Commands => "Type a command...",
        };
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        input.update(cx, |st, cx| st.focus(window, cx));
        let sub = cx.subscribe_in(
            &input,
            window,
            |this, input, ev: &InputEvent, _, cx| match ev {
                InputEvent::Change => {
                    let q = input.read(cx).value().to_string();
                    this.query(&q, cx);
                }
                InputEvent::PressEnter { .. } => this.confirm(cx),
                _ => {}
            },
        );
        let mut picker = Self {
            kind,
            cwd,
            input,
            items: Vec::new(),
            selected: 0,
            searching: false,
            cancel: Arc::new(AtomicBool::new(false)),
            search_task: None,
            scroll: UniformListScrollHandle::new(),
            available,
            git_targets,
            _sub: sub,
        };
        picker.query("", cx);
        picker
    }

    /// Recomputes results. Commands filter synchronously; files walk on the
    /// background executor, cancelling the previous walk.
    pub fn query(&mut self, q: &str, cx: &mut Context<Self>) {
        self.selected = 0;
        match self.kind {
            PickerKind::Commands => {
                let available = self.available;
                let labels: Vec<String> =
                    self.git_targets.iter().map(|t| t.label.clone()).collect();
                let overrides = &AppState::get(cx).store.keybindings;
                self.items = commands::search_all(
                    q,
                    |id| commands::available(id, available),
                    |id| keybindings::effective(overrides, id),
                    &labels,
                )
                .into_iter()
                .map(|hit| match hit {
                    Hit::Command(id) => Item::Command(id),
                    Hit::Extra(i) => Item::Git(i),
                })
                .collect();
            }
            PickerKind::QuickOpen => {
                self.cancel.store(true, Ordering::Relaxed);
                let state = AppState::get(cx);
                let now = AppState::now_ms();
                if q.trim().is_empty() {
                    // Empty query: recent folders by frecency.
                    self.items = state
                        .store
                        .recent_folders(&state.home, now, state.settings.recent_items_count)
                        .into_iter()
                        .take(quick_open::RESULT_LIMIT)
                        .map(|p| {
                            Item::Path(quick_open::Hit {
                                name: wire::display(paths::basename(&p)),
                                path: p,
                                is_dir: true,
                                score: 0.0,
                            })
                        })
                        .collect();
                    self.searching = false;
                    self.search_task = None;
                } else {
                    let cancel = Arc::new(AtomicBool::new(false));
                    self.cancel = cancel.clone();
                    let frecency: Vec<(String, f64)> = state
                        .store
                        .frecency
                        .iter()
                        .map(|e| (e.path.clone(), state.store.frecency_of(&e.path, now)))
                        .collect();
                    let root = wire::native(&self.cwd);
                    let query = q.to_string();
                    self.searching = true;
                    let bg = cx.background_executor().spawn(async move {
                        quick_open::search(
                            &root,
                            &query,
                            |p| {
                                frecency
                                    .iter()
                                    .find(|(f, _)| f == p)
                                    .map_or(0.0, |(_, s)| *s)
                            },
                            &cancel,
                        )
                    });
                    self.search_task = Some(cx.spawn(async move |this, cx| {
                        let hits = bg.await;
                        this.update(cx, |this, cx| {
                            this.items = hits.into_iter().map(Item::Path).collect();
                            this.selected = 0;
                            this.searching = false;
                            cx.notify();
                        })
                        .ok();
                    }));
                }
            }
        }
        cx.notify();
    }

    /// The graph's targets changed while the palette is open (#1236): the
    /// rows update in place for the unchanged query, and the highlight stays
    /// on the same command.
    pub fn set_git_targets(
        &mut self,
        available: Availability,
        targets: Vec<PaletteTarget>,
        cx: &mut Context<Self>,
    ) {
        if self.kind != PickerKind::Commands {
            return;
        }
        let key = |item: Option<&Item>, targets: &[PaletteTarget]| match item {
            Some(Item::Command(id)) => Some(format!("cmd:{id:?}")),
            Some(Item::Git(i)) => targets.get(*i).map(|t| format!("git:{}", t.id)),
            _ => None,
        };
        let highlighted = key(self.items.get(self.selected), &self.git_targets);
        self.available = available;
        self.git_targets = targets;
        let q = self.input.read(cx).value().to_string();
        self.query(&q, cx);
        if let Some(h) = highlighted {
            if let Some(pos) = (0..self.items.len())
                .find(|&i| key(self.items.get(i), &self.git_targets).as_ref() == Some(&h))
            {
                self.selected = pos;
            }
        }
        cx.notify();
    }

    /// Each row's primary text (command label, Git target label, path name).
    pub fn item_labels(&self) -> Vec<String> {
        self.items
            .iter()
            .map(|item| match item {
                Item::Command(id) => spec(*id).label.to_string(),
                Item::Git(i) => self.git_targets[*i].label.clone(),
                Item::Path(hit) => hit.name.clone(),
            })
            .collect()
    }

    /// The highlighted row's label.
    pub fn selected_label(&self) -> Option<String> {
        self.item_labels().get(self.selected).cloned()
    }

    pub fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let n = self.items.len();
        if n == 0 {
            return;
        }
        self.selected = (self.selected as isize + delta).rem_euclid(n as isize) as usize;
        self.scroll
            .scroll_to_item(self.selected, ScrollStrategy::Nearest);
        cx.notify();
    }

    pub fn confirm(&mut self, cx: &mut Context<Self>) {
        self.cancel.store(true, Ordering::Relaxed);
        // A query that is a path (`/…`, `~…`) opens that path directly.
        let query = self.input.read(cx).value().trim().to_string();
        if self.kind == PickerKind::QuickOpen && (query.starts_with('/') || query.starts_with('~'))
        {
            let path = paths::normalize_input(&query, Some(&AppState::get(cx).home));
            let is_dir = wire::native(&path).is_dir();
            cx.emit(PickerEvent::OpenPath { path, is_dir });
            return;
        }
        match self.items.get(self.selected).cloned() {
            Some(Item::Command(id)) => cx.emit(PickerEvent::RunCommand(id)),
            Some(Item::Git(i)) => {
                if let Some(t) = self.git_targets.get(i) {
                    cx.emit(PickerEvent::RunGitTarget(t.action.clone()));
                }
            }
            Some(Item::Path(hit)) => cx.emit(PickerEvent::OpenPath {
                path: hit.path,
                is_dir: hit.is_dir,
            }),
            None => {}
        }
    }

    pub fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.cancel.store(true, Ordering::Relaxed);
        cx.emit(PickerEvent::Dismissed);
    }

    fn key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        match e.keystroke.key.as_str() {
            "escape" => self.dismiss(cx),
            "down" => self.move_selection(1, cx),
            "up" => self.move_selection(-1, cx),
            "pagedown" => self.move_selection(8, cx),
            "pageup" => self.move_selection(-8, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn render_item(&self, ix: usize, tk: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let selected = ix == self.selected;
        let base = div()
            .id(("picker-item", ix))
            .flex()
            .items_center()
            .gap(tk.px(10.))
            .h(tk.px(36.))
            .px(tk.px(12.))
            .rounded(px(6.))
            .text_size(tk.px(13.))
            .when(selected, |d| {
                d.bg(tk.c(|t| t.selection().over(t.background)))
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.selected = ix;
                this.confirm(cx);
            }));
        match &self.items[ix] {
            Item::Command(id) => {
                let s = spec(*id);
                base.child(div().flex_1().child(s.label))
                    .child(
                        div()
                            .text_color(tk.c(|t| t.text_tertiary))
                            .text_size(tk.px(11.))
                            .child(s.category.label()),
                    )
                    .children(crate::ui::actions::shortcut(cx, *id).map(|k| {
                        div()
                            .px(tk.px(6.))
                            .rounded(px(4.))
                            .bg(tk.c(|t| t.card_secondary.over(t.background)))
                            .text_size(tk.px(11.))
                            .child({
                                let shown = display_shortcut(&k);
                                shown.clone().test_text(shown)
                            })
                    }))
                    .into_any_element()
            }
            Item::Git(i) => base
                .child(div().flex_1().child(self.git_targets[*i].label.clone()))
                .child(
                    div()
                        .text_color(tk.c(|t| t.text_tertiary))
                        .text_size(tk.px(11.))
                        .child("General"),
                )
                .into_any_element(),
            Item::Path(hit) => base
                .child(icons::entry_icon(
                    tk, &hit.name, hit.is_dir, false, false, 16.,
                ))
                .child(div().flex_none().child(hit.name.clone()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_color(tk.c(|t| t.text_tertiary))
                        .text_size(tk.px(11.))
                        .child(wire::display(&quick_open::display_path(
                            &hit.path, &self.cwd,
                        ))),
                )
                .into_any_element(),
        }
    }
}

impl Render for Picker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = Tokens::get(cx);
        let empty_text = match (self.kind, self.searching) {
            (_, true) => Some("Searching..."),
            (PickerKind::Commands, false) if self.items.is_empty() => Some("No matching commands"),
            (PickerKind::QuickOpen, false) if self.items.is_empty() => Some("No files found"),
            _ => None,
        };
        let count = self.items.len();
        let tk2 = tk;
        div()
            .id("picker-backdrop")
            .size_full()
            .flex()
            .justify_center()
            .pt(tk.px(80.))
            .bg(black().opacity(0.2))
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.dismiss(cx)),
            )
            .child(
                div()
                    .id("picker")
                    .test_support()
                    .w(tk.px(600.))
                    .max_h(tk.px(480.))
                    .flex()
                    .flex_col()
                    .gap(tk.px(4.))
                    .p(tk.px(8.))
                    .rounded(px(10.))
                    .bg(tk.c(|t| t.acrylic.over(t.background)))
                    .border_1()
                    .border_color(tk.c(|t| t.divider))
                    .shadow_xl()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .capture_key_down(cx.listener(Self::key))
                    .child(Input::new(&self.input).cleanable(false))
                    .children(empty_text.map(|t| {
                        div()
                            .p(tk.px(12.))
                            .text_size(tk.px(13.))
                            .text_color(tk.c(|t| t.text_secondary))
                            .child(t)
                    }))
                    .when(count > 0, |d| {
                        d.child(
                            uniform_list(
                                "picker-items",
                                count,
                                cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                                    range
                                        .map(|ix| this.render_item(ix, &tk2, cx))
                                        .collect::<Vec<_>>()
                                }),
                            )
                            .track_scroll(&self.scroll)
                            .h(tk.px((count.min(12) as f32) * 36.)),
                        )
                    }),
            )
    }
}
