//! Quick Open (Ctrl+P) and the command palette (Ctrl+Shift+P): one modal
//! list with a query input, keyboard selection and a background search.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::commands::{self, display_shortcut, spec, Availability, CommandId, Hit};
use crate::domain::git_graph::{PaletteAction, PaletteTarget};
use crate::domain::keybindings;
use crate::domain::{paths, wire};
use crate::model::quick_open;
use crate::ui::app_state::AppState;
use crate::ui::icons;
use crate::ui::theme::{hsla, Tokens};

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
            ..Availability::default()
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
            PickerKind::QuickOpen => self.query_files(q, cx),
        }
        cx.notify();
    }

    /// Quick Open (#600, A:162): history matches render now; the recursive
    /// walk from the pane's folder starts after a trailing debounce, and new
    /// input cancels the running walk at once.
    fn query_files(&mut self, q: &str, cx: &mut Context<Self>) {
        self.cancel.store(true, Ordering::Relaxed);
        self.search_task = None;
        let state = AppState::get(cx);
        let now = AppState::now_ms();
        let store = &state.store;
        let score = |p: &str| store.frecency_of(p, now);
        if q.trim().is_empty() {
            // Empty query: the recent list. The Recycle Bin shows only once
            // files were worked on in it (`recentQuickOpenResults`).
            let trash = crate::model::trash::LOCATION;
            self.items = store
                .recent
                .iter()
                .filter(|e| e.path != trash || score(&e.path) > 0.0)
                .take(quick_open::RESULT_LIMIT)
                .map(|e| {
                    Item::Path(quick_open::Hit {
                        name: wire::display(paths::basename(&e.path)),
                        path: e.path.clone(),
                        is_dir: e.is_dir,
                        score: 0.0,
                    })
                })
                .collect();
            self.searching = false;
            return;
        }
        let frecency_paths: Vec<String> = store.frecency.iter().map(|e| e.path.clone()).collect();
        let local = quick_open::match_history(q, &store.recent, &frecency_paths, score);
        let frecency: Vec<(String, f64)> = frecency_paths
            .iter()
            .map(|p| (p.clone(), score(p)))
            .collect();
        self.items = quick_open::merge(Vec::new(), local.clone())
            .into_iter()
            .map(Item::Path)
            .collect();
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = cancel.clone();
        let root = wire::native(&self.cwd);
        let query = q.to_string();
        self.searching = true;
        let executor = cx.background_executor().clone();
        self.search_task = Some(cx.spawn(async move |this, cx| {
            executor.timer(quick_open::SEARCH_DEBOUNCE).await;
            let hits = executor
                .spawn(async move {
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
                })
                .await;
            this.update(cx, |this, cx| {
                // The walk lands under the user's arrow keys: keep the
                // highlight on the same path when it is still listed.
                let highlighted = this.highlighted_path();
                this.items = quick_open::merge(hits, local)
                    .into_iter()
                    .map(Item::Path)
                    .collect();
                this.select_path_or_first(highlighted.as_deref());
                this.searching = false;
                cx.notify();
            })
            .ok();
        }));
    }

    /// Re-runs the current query (the history changed underneath it),
    /// keeping the highlight on the same path when it is still listed.
    pub fn requery(&mut self, cx: &mut Context<Self>) {
        let highlighted = self.highlighted_path();
        let q = self.input.read(cx).value().to_string();
        self.query(&q, cx);
        self.select_path_or_first(highlighted.as_deref());
    }

    fn highlighted_path(&self) -> Option<String> {
        match self.items.get(self.selected) {
            Some(Item::Path(hit)) => Some(hit.path.clone()),
            _ => None,
        }
    }

    fn select_path_or_first(&mut self, path: Option<&str>) {
        self.selected = path
            .and_then(|p| {
                self.items
                    .iter()
                    .position(|i| matches!(i, Item::Path(hit) if hit.path == p))
            })
            .unwrap_or(0);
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
            // Stat off the UI thread: a typed path can sit on a stalled mount.
            let stat = AppState::spawn_blocking(cx, {
                let native = wire::native(&path);
                move || native.is_dir()
            });
            cx.spawn(async move |this, cx| {
                let is_dir = stat.await;
                this.update(cx, |_, cx| cx.emit(PickerEvent::OpenPath { path, is_dir }))
                    .ok();
            })
            .detach();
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

    /// One row's height: palette rows are one line (10px + 21px + 10px);
    /// Quick Open rows stack the name over its path.
    fn row_height(&self) -> f32 {
        match self.kind {
            PickerKind::Commands => PALETTE_ROW,
            PickerKind::QuickOpen => QUICK_OPEN_ROW,
        }
    }

    fn render_item(&self, ix: usize, tk: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let selected = ix == self.selected;
        let hover = tk.c(|t| t.hover.over(t.background));
        let on_accent = tk.t.text_on_accent;
        // `.command-item` / `.result-item`: 10px/12px padding, 12px radius,
        // the selected row filled with the accent.
        let base = div()
            .id(("picker-item", ix))
            .test_support()
            .w_full()
            .h(tk.px(self.row_height()))
            .flex()
            .items_center()
            .gap(tk.px(12.))
            .px(tk.px(12.))
            .rounded(tk.px(12.))
            .text_size(tk.px(14.))
            .map(|d| {
                if selected {
                    d.bg(tk.c(|t| t.accent)).text_color(hsla(on_accent))
                } else {
                    d.text_color(tk.c(|t| t.text_primary))
                        .hover(move |s| s.bg(hover))
                }
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.selected = ix;
                this.confirm(cx);
            }));
        let category = |label: &'static str| {
            div()
                .flex_none()
                .min_w(tk.px(80.))
                .text_size(tk.px(11.))
                .text_color(if selected {
                    hsla(on_accent.mix_transparent(70.0))
                } else {
                    tk.c(|t| t.text_tertiary)
                })
                .child(label.to_uppercase())
        };
        let label = |text: String| {
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .font_weight(FontWeight::MEDIUM)
                .child(text)
        };
        match &self.items[ix] {
            Item::Command(id) => {
                let s = spec(*id);
                base.child(category(s.category.label()))
                    .child(label(s.label.to_string()))
                    .children(
                        crate::ui::actions::shortcut(cx, *id)
                            .map(|k| shortcut_chips(&display_shortcut(&k), selected, tk)),
                    )
                    .into_any_element()
            }
            Item::Git(i) => base
                .child(category("General"))
                .child(label(self.git_targets[*i].label.clone()))
                .into_any_element(),
            Item::Path(hit) => {
                let path = wire::display(&quick_open::display_path(&hit.path, &self.cwd));
                base.when(hit.is_dir, |d| {
                    // `.result-item.is-directory`: a 2px folder-colour edge.
                    d.border_l(px(2.))
                        .border_color(tk.c(|t| t.folder))
                        .pl(tk.px(10.))
                })
                .child(icons::entry_icon(
                    tk, &hit.name, hit.is_dir, false, false, 16.,
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(label(hit.name.clone()))
                        .child(
                            div()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(tk.px(12.))
                                .text_color(if selected {
                                    hsla(on_accent.mix_transparent(80.0))
                                } else {
                                    tk.c(|t| t.text_tertiary)
                                })
                                .child(path),
                        ),
                )
                .when(self.showing_recent(cx), |d| {
                    d.child(pill("recent", selected, tk))
                })
                .into_any_element()
            }
        }
    }

    /// Whether the rows are the empty query's recent folders.
    fn showing_recent(&self, cx: &App) -> bool {
        self.kind == PickerKind::QuickOpen && self.input.read(cx).value().trim().is_empty()
    }
}

/// Palette row pitch (`.command-item`: 10px padding around a 14px line).
pub const PALETTE_ROW: f32 = 41.0;
/// Quick Open row pitch (name over path).
pub const QUICK_OPEN_ROW: f32 = 60.0;
/// `.command-list` / `.results-list` cap.
pub const LIST_MAX: f32 = 400.0;

/// A `<kbd>` chip: 20px tall, 6px padding, subtle fill and control stroke,
/// 4px radius, 11px secondary text; on a selected row a translucent white
/// fill with on-accent text.
pub fn kbd(key: &str, selected: bool, tk: &Tokens) -> Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .min_w(tk.px(20.))
        .h(tk.px(20.))
        .px(tk.px(6.))
        .rounded(px(4.))
        .text_size(tk.px(11.))
        .map(|d| {
            if selected {
                d.bg(white().opacity(0.2))
                    .text_color(tk.c(|t| t.text_on_accent))
            } else {
                d.bg(tk.c(|t| t.pressed.over(t.background)))
                    .border_1()
                    .border_color(tk.c(|t| t.control_stroke.over(t.background)))
                    .text_color(tk.c(|t| t.text_secondary))
            }
        })
        .child(key.to_string())
}

/// The key glyph a chip shows: arrows as arrows, as the WebView prints them.
fn chip_label(key: &str) -> &str {
    match key {
        "Up" => "\u{2191}",
        "Down" => "\u{2193}",
        "Left" => "\u{2190}",
        "Right" => "\u{2192}",
        k => k,
    }
}

/// A shortcut as chips joined by "+" (`.command-shortcut`); chord steps
/// are joined by "then". The whole shortcut is the group's text.
fn shortcut_chips(shown: &str, selected: bool, tk: &Tokens) -> AnyElement {
    let sep = |text: &'static str| {
        div()
            .text_size(tk.px(12.))
            .text_color(if selected {
                tk.c(|t| t.text_on_accent)
            } else {
                tk.c(|t| t.text_tertiary)
            })
            .child(text)
    };
    let mut row = div().flex_none().flex().items_center().gap(tk.px(2.));
    for (si, step) in shown.split(' ').enumerate() {
        if si > 0 {
            row = row.child(sep("then"));
        }
        for (ki, key) in step.split('+').enumerate() {
            if ki > 0 {
                row = row.child(sep("+"));
            }
            row = row.child(kbd(chip_label(key), selected, tk));
        }
    }
    row.test_text(shown.to_string()).into_any_element()
}

/// `.result-kind`: an 11px pill on the subtle fill.
fn pill(text: &'static str, selected: bool, tk: &Tokens) -> Div {
    div()
        .flex_none()
        .px(tk.px(6.))
        .py(tk.px(2.))
        .rounded(px(4.))
        .text_size(tk.px(11.))
        .map(|d| {
            if selected {
                d.bg(white().opacity(0.2))
                    .text_color(tk.c(|t| t.text_on_accent))
            } else {
                d.bg(tk.c(|t| t.hover.over(t.background)))
                    .text_color(tk.c(|t| t.text_secondary))
            }
        })
        .child(text)
}

impl Render for Picker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = Tokens::get(cx);
        let commands = self.kind == PickerKind::Commands;
        let empty_text = match (self.kind, self.searching) {
            (_, true) => Some("Searching..."),
            (PickerKind::Commands, false) if self.items.is_empty() => Some("No matching commands"),
            (PickerKind::QuickOpen, false) if self.items.is_empty() => Some("No files found"),
            _ => None,
        };
        let count = self.items.len();
        let recent = self.showing_recent(cx) && count > 0;
        let list_h = (count as f32 * self.row_height()).min(LIST_MAX);
        // `Modal.svelte` top-aligned: a 40% black backdrop, the box 15% of
        // the window height from the top, opening without animation.
        let top = window.viewport_size().height * 0.15;
        let tk2 = tk;
        let shadow = BoxShadow {
            color: black().opacity(0.25),
            offset: point(px(0.), tk.px(25.)),
            blur_radius: tk.px(50.),
            spread_radius: -tk.px(12.),
            inset: false,
        };
        let hint = |keys: &[&str], label: &'static str| {
            div()
                .flex()
                .items_center()
                .gap(tk.px(4.))
                .text_size(tk.px(12.))
                .text_color(tk.c(|t| t.text_tertiary))
                .children(keys.iter().map(|k| kbd(k, false, &tk)))
                .child(label.test_text(label))
        };
        div()
            .id("picker-backdrop")
            .test_support()
            .size_full()
            .flex()
            .justify_center()
            .items_start()
            .pt(top)
            .bg(black().opacity(0.4))
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.dismiss(cx)),
            )
            .child(
                // `.command-palette` / `.quick-open`: 600px, the solid
                // background, a surface stroke, 16px radius.
                div()
                    .id("picker")
                    .test_support()
                    .w(tk.px(600.))
                    .max_w(relative(0.9))
                    .flex()
                    .flex_col()
                    .rounded(tk.px(16.))
                    .bg(tk.c(|t| t.background))
                    .border_1()
                    .border_color(tk.c(|t| t.surface_stroke.over(t.background)))
                    .shadow(vec![shadow])
                    .overflow_hidden()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .capture_key_down(cx.listener(Self::key))
                    // Input row: the palette's ">" prompt or Quick Open's
                    // magnifier, then a borderless 16px field.
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(tk.px(if commands { 8. } else { 12. }))
                            .p(tk.px(16.))
                            .border_b_1()
                            .border_color(tk.c(|t| t.divider.over(t.background)))
                            .child(if commands {
                                div()
                                    .flex_none()
                                    .text_size(tk.px(18.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(tk.c(|t| t.accent))
                                    .child(">")
                                    .into_any_element()
                            } else {
                                Icon::new(IconName::Search)
                                    .with_size(tk.px(16.))
                                    .text_color(tk.c(|t| t.text_tertiary))
                                    .into_any_element()
                            })
                            .child(
                                div().flex_1().min_w_0().child(
                                    Input::new(&self.input)
                                        .appearance(false)
                                        .cleanable(false)
                                        .px(px(0.))
                                        .py(px(0.))
                                        .text_size(tk.px(16.)),
                                ),
                            ),
                    )
                    .when(recent, |d| {
                        d.child(
                            div()
                                .px(tk.px(16.))
                                .pt(tk.px(8.))
                                .pb(tk.px(4.))
                                .text_size(tk.px(11.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tk.c(|t| t.text_tertiary))
                                .child("RECENT"),
                        )
                    })
                    .children(empty_text.map(|t| {
                        div()
                            .w_full()
                            .p(tk.px(24.))
                            .flex()
                            .justify_center()
                            .text_size(tk.px(14.))
                            .text_color(tk.c(|t| t.text_secondary))
                            .child(t)
                    }))
                    .when(count > 0 && !self.searching, |d| {
                        d.child(
                            div().w_full().p(tk.px(8.)).child(
                                uniform_list(
                                    "picker-items",
                                    count,
                                    cx.processor(
                                        move |this, range: std::ops::Range<usize>, _, cx| {
                                            range
                                                .map(|ix| this.render_item(ix, &tk2, cx))
                                                .collect::<Vec<_>>()
                                        },
                                    ),
                                )
                                .track_scroll(&self.scroll)
                                .w_full()
                                .h(tk.px(list_h)),
                            ),
                        )
                    })
                    // `.footer`: key hints on the secondary card fill.
                    .child(
                        div()
                            .id("picker-footer")
                            .test_support()
                            .flex()
                            .flex_wrap()
                            .gap(tk.px(16.))
                            .px(tk.px(16.))
                            .py(tk.px(10.))
                            .bg(tk.c(|t| t.card_secondary.over(t.background)))
                            // GPUI clips to rectangles: round with the box.
                            .rounded_b(tk.px(15.))
                            .border_t_1()
                            .border_color(tk.c(|t| t.divider.over(t.background)))
                            .child(hint(&["\u{2191}", "\u{2193}"], "Navigate"))
                            .child(hint(&["Enter"], if commands { "Execute" } else { "Open" }))
                            .child(hint(&["Esc"], "Close")),
                    ),
            )
    }
}
