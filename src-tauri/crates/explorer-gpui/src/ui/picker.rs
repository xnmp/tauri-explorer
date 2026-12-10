//! Quick Open (Ctrl+P) and the command palette (Ctrl+Shift+P): one modal
//! list with a query input, keyboard selection and a background search.

use std::rc::Rc;

use futures::StreamExt as _;
use gpui_kit::assets::IconName;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::commands::{self, spec, Availability, CommandId, Hit};
use crate::domain::git_graph::{PaletteAction, PaletteTarget};
use crate::domain::keybindings;
use crate::domain::quick_open::{self as ranking, BackendHit, PaneEntry, RecentEntry};
use crate::domain::{paths, wire};
use crate::model::quick_open;
use crate::ui::app_state::AppState;
use crate::ui::icons;
use crate::ui::theme::{hsla, Tokens};

/// Rows PageUp/PageDown move (`palette-page-keys.spec.ts`).
pub const PAGE_ROWS: isize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickerKind {
    QuickOpen,
    Commands,
}

impl PickerKind {
    /// The empty field's prompt (`QuickOpen.svelte`, `CommandPalette.svelte`).
    pub fn placeholder(self) -> &'static str {
        match self {
            PickerKind::QuickOpen => "Search files...",
            PickerKind::Commands => "Type a command...",
        }
    }
}

/// The box's distance from the window's top, as a share of its height:
/// `topOffset="15vh"` under the WebView's CSS zoom, which scales viewport
/// units with everything else.
pub fn top_offset(zoom: f32) -> f32 {
    0.15 * zoom
}

#[derive(Debug, Clone, PartialEq)]
pub enum PickerEvent {
    Dismissed,
    RunCommand(CommandId),
    /// A live Git target of the active pane's commit graph (#520).
    RunGitTarget(PaletteAction),
    /// A plugin's command (`ui::plugins`), by contribution key.
    RunPlugin(String),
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
    /// A plugin command, by contribution key.
    Plugin(String),
    Path(ranking::Hit),
}

pub struct Picker {
    pub kind: PickerKind,
    cwd: String,
    pub input: Entity<InputState>,
    pub items: Vec<Item>,
    pub selected: usize,
    /// The recursive search is pending (debounce or stream not yet done).
    pub searching: bool,
    /// Entries the running search has scanned (`totalScanned`).
    pub scanned: usize,
    /// The running search's latest backend snapshot, unranked.
    raw: Vec<BackendHit>,
    /// The debounce, then the stream: dropping it leaves the search and
    /// cancels its backend walk.
    search_task: Option<Task<()>>,
    /// The active pane, read live.
    pane: PaneSource,
    scroll: UniformListScrollHandle,
    /// Whether the active pane shows the commit graph (command availability).
    available: Availability,
    git_targets: Vec<PaletteTarget>,
    /// Plugin commands as last listed: `(key, label)`, and the registry
    /// revision they came from. A registration while the palette is open
    /// re-lists them (#1270).
    plugin_commands: Vec<(String, String)>,
    plugin_revision: u64,
    _plugins: Option<Subscription>,
    _sub: Subscription,
    /// Ctrl+Delete: the query field binds it (delete word), and bindings
    /// run before key listeners, so Quick Open takes it first here.
    _downvote_key: Option<Subscription>,
}

impl EventEmitter<PickerEvent> for Picker {}

/// Reads the active pane live: its folder (the walk's root, read when the
/// debounce fires) and its own top-level entries (`ownDisplayEntries`).
pub type PaneSource = Rc<dyn Fn(&App) -> Option<(String, Vec<PaneEntry>)>>;

impl Picker {
    pub fn new(kind: PickerKind, cwd: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let available = Availability {
            graph_active: false,
            git_graph_enabled: AppState::get(cx).settings.enable_git_graph,
            address_bar_hidden: !AppState::get(cx).settings.show_address_bar,
            terminal_enabled: AppState::get(cx).settings.enable_terminal,
            folder_peek_on: AppState::get(cx).settings.folder_peek,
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
        // The prompt is drawn by the picker in `--text-tertiary`
        // (`.search-input::placeholder`); the input's own would take the
        // theme's muted text, the secondary colour (#2022).
        let input = cx.new(|cx| InputState::new(window, cx));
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
            scanned: 0,
            raw: Vec::new(),
            search_task: None,
            pane: Rc::new(|_| None),
            scroll: UniformListScrollHandle::new(),
            available,
            git_targets,
            plugin_commands: Vec::new(),
            plugin_revision: 0,
            _plugins: None,
            _sub: sub,
            _downvote_key: None,
        };
        if kind == PickerKind::QuickOpen {
            let handle = window.window_handle();
            let this = cx.entity().downgrade();
            picker._downvote_key = Some(cx.intercept_keystrokes(move |ev, window, cx| {
                let k = &ev.keystroke;
                let m = k.modifiers;
                if window.window_handle() != handle
                    || k.key != "delete"
                    || !m.control
                    || m.shift
                    || m.alt
                    || m.platform
                {
                    return;
                }
                let Some(this) = this.upgrade() else { return };
                cx.stop_propagation();
                this.update(cx, |p, cx| p.downvote(p.selected, cx));
            }));
        }
        if kind == PickerKind::Commands {
            picker._plugins = Some(cx.observe_global::<AppState>(|this: &mut Self, cx| {
                if AppState::get(cx).plugins.revision() != this.plugin_revision {
                    this.requery_keeping_highlight(cx);
                }
            }));
        }
        picker.query("", cx);
        picker
    }

    /// The highlighted row's identity, to find it again after a re-list.
    fn row_key(&self, item: Option<&Item>) -> Option<String> {
        match item {
            Some(Item::Command(id)) => Some(format!("cmd:{id:?}")),
            Some(Item::Git(i)) => self.git_targets.get(*i).map(|t| format!("git:{}", t.id)),
            Some(Item::Plugin(key)) => Some(format!("plugin:{key}")),
            _ => None,
        }
    }

    /// Re-runs the current query, keeping the highlight on the same row
    /// when it is still listed.
    fn requery_keeping_highlight(&mut self, cx: &mut Context<Self>) {
        let highlighted = self.row_key(self.items.get(self.selected));
        let q = self.input.read(cx).value().to_string();
        self.query(&q, cx);
        if let Some(h) = highlighted {
            if let Some(pos) = (0..self.items.len())
                .find(|&i| self.row_key(self.items.get(i)).as_ref() == Some(&h))
            {
                self.selected = pos;
            }
        }
        cx.notify();
    }

    /// Recomputes results. Commands filter synchronously; files walk on the
    /// background executor, cancelling the previous walk.
    pub fn query(&mut self, q: &str, cx: &mut Context<Self>) {
        self.selected = 0;
        match self.kind {
            PickerKind::Commands => {
                let available = self.available;
                let plugins = &AppState::get(cx).plugins;
                self.plugin_revision = plugins.revision();
                self.plugin_commands = plugins.commands();
                let git = self.git_targets.len();
                let labels: Vec<String> = self
                    .git_targets
                    .iter()
                    .map(|t| t.label.clone())
                    .chain(self.plugin_commands.iter().map(|(_, l)| l.clone()))
                    .collect();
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
                    Hit::Extra(i) if i < git => Item::Git(i),
                    Hit::Extra(i) => Item::Plugin(self.plugin_commands[i - git].0.clone()),
                })
                .collect();
            }
            PickerKind::QuickOpen => self.query_files(q, cx),
        }
        cx.notify();
    }

    /// Supplies the active pane: its entries match at once (#385) and its
    /// folder roots the walk (`searchRoot`).
    pub fn set_pane(&mut self, pane: PaneSource) {
        self.pane = pane;
    }

    /// Recent, frecent and pane-entry matches (`localQuickOpenMatches`).
    fn local_matches(&self, q: &str, cx: &App) -> Vec<ranking::Hit> {
        let store = &AppState::get(cx).store;
        let now = AppState::now_ms();
        let recents: Vec<RecentEntry> = store
            .recent
            .iter()
            .map(|e| RecentEntry {
                path: e.path.clone(),
                is_dir: e.is_dir,
            })
            .collect();
        let frecency_paths: Vec<String> = store.frecency.iter().map(|e| e.path.clone()).collect();
        let mut local =
            ranking::match_history(q, &recents, &frecency_paths, |p| store.frecency_of(p, now));
        if let Some((_, entries)) = (self.pane)(cx) {
            local.extend(ranking::match_pane_entries(q, &entries));
        }
        local
    }

    /// Publishes the backend snapshot merged with the local matches, keeping
    /// the highlight on the same path when it is still listed.
    fn publish(&mut self, q: &str, cx: &App) {
        let store = &AppState::get(cx).store;
        let now = AppState::now_ms();
        let backend = ranking::rank_backend(&self.raw, q, |p| store.frecency_of(p, now));
        let highlighted = self.highlighted_path();
        self.items = ranking::merge(backend, self.local_matches(q, cx), ranking::RESULT_LIMIT)
            .into_iter()
            .map(Item::Path)
            .collect();
        self.select_path_or_first(highlighted.as_deref());
    }

    /// Quick Open (#600, #651, A:162): local matches render now; the shared
    /// recursive search from the pane's folder starts after a trailing
    /// debounce, and new input leaves the running search at once, cancelling
    /// its walk. Each snapshot re-ranks with the live frecency; `done` is
    /// final.
    fn query_files(&mut self, q: &str, cx: &mut Context<Self>) {
        self.search_task = None;
        self.raw.clear();
        self.scanned = 0;
        if q.trim().is_empty() {
            let store = &AppState::get(cx).store;
            let now = AppState::now_ms();
            let recents: Vec<RecentEntry> = store
                .recent
                .iter()
                .map(|e| RecentEntry {
                    path: e.path.clone(),
                    is_dir: e.is_dir,
                })
                .collect();
            self.items = ranking::recent_results(&recents, |p| store.frecency_of(p, now))
                .into_iter()
                .map(Item::Path)
                .collect();
            self.searching = false;
            return;
        }
        self.items = ranking::merge(Vec::new(), self.local_matches(q, cx), ranking::RESULT_LIMIT)
            .into_iter()
            .map(Item::Path)
            .collect();
        self.searching = true;
        let query = q.to_string();
        let executor = cx.background_executor().clone();
        self.search_task = Some(cx.spawn(async move |this, cx| {
            executor.timer(ranking::SEARCH_DEBOUNCE).await;
            // The pause may have changed the stores (the pane finished
            // loading or moved): re-read them, and the root, now.
            let Ok(root) = this.update(cx, |this, cx| {
                if let Some((path, _)) = (this.pane)(cx) {
                    this.cwd = path;
                }
                this.publish(&query, cx);
                cx.notify();
                this.cwd.clone()
            }) else {
                return;
            };
            let mut stream = match quick_open::start(query.clone(), root).await {
                Ok(stream) => stream,
                Err(_) => {
                    // No walk here (a missing folder, the Recycle Bin): the
                    // local matches stand.
                    this.update(cx, |this, cx| {
                        this.searching = false;
                        cx.notify();
                    })
                    .ok();
                    return;
                }
            };
            while let Some(batch) = stream.events.next().await {
                let done = batch.done;
                let alive = this
                    .update(cx, |this, cx| {
                        this.raw = batch.results;
                        this.scanned = batch.total_scanned;
                        this.publish(&query, cx);
                        if done {
                            this.searching = false;
                        }
                        cx.notify();
                    })
                    .is_ok();
                if done || !alive {
                    return;
                }
            }
            // The worker ended without a final snapshot.
            this.update(cx, |this, cx| {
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
        // Git targets keep their ids across a reload, so the highlight
        // follows its row.
        let highlighted = self.row_key(self.items.get(self.selected));
        self.available = available;
        self.git_targets = targets;
        let q = self.input.read(cx).value().to_string();
        self.query(&q, cx);
        if let Some(h) = highlighted {
            if let Some(pos) = (0..self.items.len())
                .find(|&i| self.row_key(self.items.get(i)).as_ref() == Some(&h))
            {
                self.selected = pos;
            }
        }
        cx.notify();
    }

    fn plugin_label(&self, key: &str) -> String {
        self.plugin_commands
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, l)| l.clone())
            .unwrap_or_default()
    }

    /// Each row's primary text (command label, Git target label, path name).
    pub fn item_labels(&self) -> Vec<String> {
        self.items
            .iter()
            .map(|item| match item {
                Item::Command(id) => spec(*id).label.to_string(),
                Item::Git(i) => self.git_targets[*i].label.clone(),
                Item::Plugin(key) => self.plugin_label(key),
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

    /// PageUp/PageDown (#1419): ten rows, stopping at the ends instead of
    /// wrapping as the arrows do.
    pub fn page_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let n = self.items.len();
        if n == 0 {
            return;
        }
        self.selected = (self.selected as isize + delta).clamp(0, n as isize - 1) as usize;
        self.scroll
            .scroll_to_item(self.selected, ScrollStrategy::Nearest);
        cx.notify();
    }

    pub fn confirm(&mut self, cx: &mut Context<Self>) {
        self.search_task = None;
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
            Some(Item::Plugin(key)) => cx.emit(PickerEvent::RunPlugin(key)),
            Some(Item::Path(hit)) => cx.emit(PickerEvent::OpenPath {
                path: hit.path,
                is_dir: hit.is_dir,
            }),
            None => {}
        }
    }

    pub fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.search_task = None;
        cx.emit(PickerEvent::Dismissed);
    }

    /// Downvotes Quick Open row `ix` (#438): its frecency is softly
    /// penalised and it leaves the recent list, so it drops out of the rows
    /// now; using it again restores its ranking.
    pub fn downvote(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(Item::Path(hit)) = self.items.get(ix).cloned() else {
            return;
        };
        let key = ranking::downvote_key(&hit);
        AppState::update_store(cx, |s| {
            s.downvote(&key, false);
            s.remove_recent(&hit.path);
        });
        let query = self.input.read(cx).value().to_string();
        if query.trim().is_empty() {
            // The Recent list: it leaves at once.
            self.items.remove(ix);
            self.selected = ranking::clamp_selection(self.selected, self.items.len());
        } else {
            // A typed query re-ranks with the lowered frecency
            // (`session.rerank()`): the row moves down, it is not hidden.
            // The highlight keeps its row index (`clampSelection`), so the
            // next Ctrl+Delete acts on the row that moved up.
            let index = self.selected;
            self.publish(&query, cx);
            self.selected = ranking::clamp_selection(index, self.items.len());
        }
        cx.notify();
    }

    fn key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let m = e.keystroke.modifiers;
        if self.kind == PickerKind::QuickOpen
            && e.keystroke.key == "d"
            && m.alt
            && !m.control
            && !m.shift
        {
            AppState::update_settings(cx, |s| s.quick_open_debug = !s.quick_open_debug);
            cx.notify();
            cx.stop_propagation();
            return;
        }
        match e.keystroke.key.as_str() {
            "escape" => self.dismiss(cx),
            "down" => self.move_selection(1, cx),
            "up" => self.move_selection(-1, cx),
            "pagedown" => self.page_selection(PAGE_ROWS, cx),
            "pageup" => self.page_selection(-PAGE_ROWS, cx),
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
            .group("picker-row")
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
                            .map(|k| shortcut_chips(&commands::shortcut_label(&k), selected, tk)),
                    )
                    .into_any_element()
            }
            Item::Git(i) => base
                .child(category("General"))
                .child(label(self.git_targets[*i].label.clone()))
                .into_any_element(),
            Item::Plugin(key) => base
                .child(category("Plugins"))
                .child(label(self.plugin_label(key)))
                .into_any_element(),
            Item::Path(hit) => {
                let path = wire::display(&ranking::display_path(&hit.path, &self.cwd));
                base.when(hit.is_dir, |d| {
                    // `.result-item.is-directory`: a 2px folder-colour edge.
                    d.border_l(px(2.))
                        .border_color(tk.c(|t| t.folder))
                        .pl(tk.px(10.))
                })
                // A selected row's icon turns white (`filter: brightness(0)
                // invert(1)`), whatever the theme.
                .child(if selected {
                    div()
                        .id(("quick-open-icon-white", ix))
                        .test_support()
                        .child(icons::entry_silhouette(
                            tk,
                            &hit.name,
                            hit.is_dir,
                            crate::domain::theme::Rgba::hex(0xffffff),
                            16.,
                        ))
                        .into_any_element()
                } else {
                    icons::entry_icon(tk, &hit.name, hit.is_dir, false, false, 16.)
                        .into_any_element()
                })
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
                .map(|d| {
                    if AppState::get(cx).settings.quick_open_debug {
                        // `.debug-breakdown`: the effective score, then
                        // each part.
                        let lines = ranking::debug_lines(hit);
                        d.child(
                            div()
                                .id(SharedString::from(format!("quick-open-debug-{ix}")))
                                .test_support()
                                .flex()
                                .flex_col()
                                .items_end()
                                .text_size(tk.px(10.))
                                .font_family(crate::ui::theme::mono_font(cx))
                                .children(lines.into_iter().map(|l| l.clone().test_text(l))),
                        )
                    } else if self.showing_recent(cx) {
                        d.child(pill("recent", selected, tk))
                    } else if hit.is_dir {
                        // `.result-kind`: folder-tinted.
                        d.child(tag("folder".into(), true, selected, tk))
                    } else {
                        // `.result-score`: the rounded score.
                        d.child(tag(format!("{}%", hit.score.round()), false, selected, tk))
                    }
                })
                // `.downvote-btn`: on the hovered or selected row.
                .child(
                    div()
                        .id(("quick-open-downvote", ix))
                        .test_support()
                        .flex_none()
                        .p(tk.px(4.))
                        .rounded(tk.px(4.))
                        .cursor_pointer()
                        .opacity(if selected { 1.0 } else { 0.0 })
                        .group_hover("picker-row", |s| s.opacity(1.0))
                        .tooltip(|w, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(
                                "Downvote \u{2014} lowers this result's ranking. Not permanent: it recovers if you open it again. (Ctrl+Delete)",
                            )
                            .build(w, cx)
                        })
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.downvote(ix, cx);
                        }))
                        .child(icons::artwork_image(
                            icons::glyph(
                                "downvote",
                                if selected {
                                    on_accent
                                } else {
                                    tk.t.text_tertiary
                                },
                            ),
                            f32::from(tk.px(14.)),
                        )),
                )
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
/// A 16px input's `line-height: normal` in Inter (about 1.21).
const INPUT_LINE: f32 = 19.4;
/// `.commands-list { padding: 8px }`.
const LIST_PADDING: f32 = 8.0;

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
/// `.result-kind` (folder-tinted) or `.result-score` (neutral): 11px text,
/// 2px/6px padding, 4px radius; translucent white on the selected row.
fn tag(text: String, folder: bool, selected: bool, tk: &Tokens) -> Div {
    div()
        .flex_none()
        .px(tk.px(6.))
        .py(tk.px(2.))
        .rounded(px(4.))
        .text_size(tk.px(11.))
        .map(|d| match (selected, folder) {
            (true, _) => d
                .bg(white().opacity(0.2))
                .text_color(tk.c(|t| t.text_on_accent)),
            (false, true) => d
                .bg(tk.c(|t| t.folder.mix_transparent(15.0).over(t.background)))
                .text_color(tk.c(|t| t.folder)),
            (false, false) => d
                .bg(tk.c(|t| t.hover.over(t.background)))
                .text_color(tk.c(|t| t.text_tertiary)),
        })
        .child(text)
}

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
        let debug = AppState::get(cx).settings.quick_open_debug;
        let has_text = !self.input.read(cx).value().is_empty();
        let has_query = !self.input.read(cx).value().trim().is_empty();
        // `.no-results`: Quick Open keeps its rows while the walk runs and
        // reports "no match" only once it settled.
        let empty_text = match self.kind {
            _ if !self.items.is_empty() => None,
            PickerKind::Commands => Some("No matching commands"),
            PickerKind::QuickOpen if !has_query => Some("Start typing to search files..."),
            PickerKind::QuickOpen if self.searching => None,
            PickerKind::QuickOpen => Some("No matching files found"),
        };
        let status = (self.kind == PickerKind::QuickOpen && self.searching).then_some(self.scanned);
        let count = self.items.len();
        let recent = self.showing_recent(cx) && count > 0;
        // `.commands-container { max-height: 400px }` holds the list and its
        // 8px padding (border-box), which scroll together.
        let list_h = (count as f32 * self.row_height() + 2.0 * LIST_PADDING).min(LIST_MAX);
        // `Modal.svelte` top-aligned: a 40% black backdrop, the box
        // `15vh` from the top, opening without animation. The WebView's
        // CSS zoom scales viewport units too, so at 140% the box sits 21%
        // of the window down (#2022: the capture measured ~210px of 1000).
        let top = window.viewport_size().height * top_offset(tk.scale);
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
                            .id("picker-input-row")
                            .test_support()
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
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .relative()
                                    .child(
                                        // A 16px `<input>` at CSS `normal` line
                                        // height, not gpui-component's 32px box.
                                        // (`Input::h` sizes only multi-line
                                        // inputs; the style refinement wins.)
                                        Styled::h(
                                            Input::new(&self.input)
                                                .appearance(false)
                                                .cleanable(false)
                                                .px(px(0.))
                                                .py(px(0.))
                                                .text_size(tk.px(16.)),
                                            tk.px(INPUT_LINE),
                                        ),
                                    )
                                    .when(!has_text, |d| {
                                        let prompt = self.kind.placeholder();
                                        d.child(
                                            div()
                                                .id("picker-placeholder")
                                                .test_support()
                                                .absolute()
                                                .left_0()
                                                .top_0()
                                                .h(tk.px(INPUT_LINE))
                                                .flex()
                                                .items_center()
                                                .text_size(tk.px(16.))
                                                .text_color(tk.c(|t| t.text_tertiary))
                                                .whitespace_nowrap()
                                                .child(prompt.test_text(prompt)),
                                        )
                                    }),
                            )
                            // `.search-status`: "N scanned" and a spinner
                            // while the recursive search runs.
                            .children(status.map(|scanned| {
                                div()
                                    .id("quick-open-status")
                                    .test_support()
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .gap(tk.px(8.))
                                    .when(scanned > 0, |d| {
                                        let text = format!(
                                            "{} scanned",
                                            crate::domain::format::grouped(scanned)
                                        );
                                        d.child(
                                            div()
                                                .text_size(tk.px(11.))
                                                .text_color(tk.c(|t| t.text_tertiary))
                                                .child(text.clone().test_text(text)),
                                        )
                                    })
                                    .child(
                                        Spinner::new()
                                            .with_size(tk.px(16.))
                                            .color(tk.c(|t| t.accent)),
                                    )
                            })),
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
                    .when(count > 0, |d| {
                        d.child(
                            div()
                                .id("picker-list")
                                .test_support()
                                .relative()
                                .w_full()
                                .h(tk.px(list_h))
                                .child(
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
                                    .size_full()
                                    .p(tk.px(LIST_PADDING)),
                                )
                                .child(crate::ui::scrollbar::vertical(
                                    "picker-vbar",
                                    &self.scroll,
                                    &tk,
                                )),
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
                            .when(!commands, |d| d.child(hint(&["Ctrl+Del"], "Downvote")))
                            .child(hint(&["Esc"], "Close"))
                            .when(!commands, |d| {
                                d.child(hint(&["Alt+D"], if debug { "Debug ON" } else { "Debug" }))
                            }),
                    ),
            )
    }
}
