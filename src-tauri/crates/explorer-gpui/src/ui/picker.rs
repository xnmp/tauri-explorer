//! Quick Open (Ctrl+P) and the command palette (Ctrl+Shift+P): one modal
//! list with a query input, keyboard selection and a background search.

pub mod palette;

use std::rc::Rc;

use futures::StreamExt as _;
use gpui_kit::assets::IconName;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::commands::{self, spec, Availability, Category, CommandId, Hit};
use crate::domain::file_picker::PickerRequest;
use crate::domain::git_graph::{PaletteAction, PaletteTarget};
use crate::domain::keybindings;
use crate::domain::palette::{self as grouping, matched, matched_name, Section};
use crate::domain::pointer_intent::PointerIntent;
use crate::domain::preview::DockMode;
use crate::domain::quick_open::{self as ranking, BackendHit, PaneEntry, RecentEntry};
use crate::domain::row_window::Rows;
use crate::domain::theme::Rgba;
use crate::domain::{paths, wire};
use crate::model::quick_open;
use crate::ui::app_state::AppState;
use crate::ui::field::{prompt_placeholder, Prompt, NORMAL_LINE};
use crate::ui::frac_rows;
use crate::ui::icons;
use crate::ui::theme::{hsla, Tokens};
use crate::ui::tooltip::TooltipExt as _;
use palette::{self, LIST_PADDING, ROW};

/// Rows PageUp/PageDown move (`palette-page-keys.spec.ts`).
pub const PAGE_ROWS: isize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickerKind {
    QuickOpen,
    Commands,
}

impl PickerKind {
    /// What its title bar says, where the layout has one.
    fn title(self) -> &'static str {
        match self {
            PickerKind::QuickOpen => "Quick Open",
            PickerKind::Commands => "Command Palette",
        }
    }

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
        place: Place,
    },
}

/// Where Quick Open opens the chosen row (#2440): Enter here, Ctrl+Enter in
/// a new tab, Alt+Enter in a new pane.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Place {
    #[default]
    Here,
    NewTab,
    NewPane,
}

impl Place {
    /// The one Enter opens with `m` held, if it has one.
    fn for_enter(m: Modifiers) -> Option<Place> {
        match (m.control || m.platform, m.alt, m.shift) {
            (true, false, false) => Some(Place::NewTab),
            (false, true, false) => Some(Place::NewPane),
            _ => None,
        }
    }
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
    /// The palette rows' scores, one per item (`Quick Open debug`).
    scores: Vec<commands::Score>,
    /// The headings of the empty palette, by the row each stands over.
    sections: Vec<(usize, Section)>,
    pub selected: usize,
    /// Hover selects a row only after a deliberate pointer move (PQO-R4,
    /// `usePointerIntent`): armed at open, reset by the keyboard (and in
    /// Quick Open by typing and by new results).
    pointer: PointerIntent,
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
    /// A file picker's request: Quick Open offers only what it can choose
    /// (`PickerQuickOpen.svelte`'s `extensions` and `directoriesOnly`).
    scope: Option<Rc<PickerRequest>>,
    /// The list's scroller. Rows are laid out in fractions of a pixel as
    /// WebKit does (`PX2-N4`), which `uniform_list` cannot (it rounds its
    /// item height), so the list scrolls a plain column.
    scroll: ScrollHandle,
    /// Whether the active pane shows the commit graph (command availability).
    available: Availability,
    git_targets: Vec<PaletteTarget>,
    /// Plugin commands as last listed: `(key, label)`, and the registry
    /// revision they came from. A registration while the palette is open
    /// re-lists them (#1270).
    plugin_commands: Vec<(String, String)>,
    plugin_revision: u64,
    /// `AppState::command_history_revision` when the palette last ranked.
    history_revision: u64,
    _plugins: Option<Subscription>,
    _sub: Subscription,
    /// Ctrl+Delete and Enter with a modifier: the query field binds them, and
    /// bindings run before key listeners, so Quick Open takes them first here.
    _own_keys: Option<Subscription>,
}

impl EventEmitter<PickerEvent> for Picker {}

/// Reads the active pane live: its folder (the walk's root, read when the
/// debounce fires) and its own top-level entries (`ownDisplayEntries`).
pub type PaneSource = Rc<dyn Fn(&App) -> Option<(String, Vec<PaneEntry>)>>;

impl Picker {
    /// The field the user types the query in (tests read its placeholder).
    pub fn prompt_input(&self) -> &Entity<InputState> {
        &self.input
    }

    pub fn new(kind: PickerKind, cwd: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let available = Availability {
            graph_active: false,
            git_graph_enabled: AppState::get(cx).settings.enable_git_graph,
            address_bar_hidden: !AppState::get(cx).settings.show_address_bar,
            terminal_enabled: AppState::get(cx).settings.enable_terminal,
            folder_peek: AppState::get(cx).settings.folder_peek,
            has_recent: !AppState::get(cx).store.recent.is_empty(),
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
        // The empty field's prompt, painted in its CSS colour
        // (`Prompt::QuickOpen` / `Prompt::Palette`, set as it draws).
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(kind.placeholder()));
        input.update(cx, |st, cx| st.focus(window, cx));
        let sub = cx.subscribe_in(
            &input,
            window,
            |this, input, ev: &InputEvent, _, cx| match ev {
                InputEvent::Change => {
                    let q = input.read(cx).value().to_string();
                    // `handleInput`: Quick Open re-anchors the pointer; the
                    // palette does not.
                    if this.kind == PickerKind::QuickOpen {
                        this.pointer.reset();
                    }
                    this.query(&q, cx);
                }
                InputEvent::PressEnter { .. } => this.confirm(Place::Here, cx),
                _ => {}
            },
        );
        let mut picker = Self {
            kind,
            cwd,
            input,
            items: Vec::new(),
            scores: Vec::new(),
            sections: Vec::new(),
            selected: 0,
            pointer: PointerIntent::armed(cx.background_executor().now()),
            searching: false,
            scanned: 0,
            raw: Vec::new(),
            search_task: None,
            pane: Rc::new(|_| None),
            scope: None,
            scroll: ScrollHandle::new(),
            available,
            git_targets,
            plugin_commands: Vec::new(),
            plugin_revision: 0,
            history_revision: 0,
            _plugins: None,
            _sub: sub,
            _own_keys: None,
        };
        if kind == PickerKind::QuickOpen {
            let handle = window.window_handle();
            let this = cx.entity().downgrade();
            picker._own_keys = Some(cx.intercept_keystrokes(move |ev, window, cx| {
                let k = &ev.keystroke;
                let m = k.modifiers;
                let downvotes = k.key == "delete" && m.control && !(m.shift || m.alt || m.platform);
                let opens = Place::for_enter(m).filter(|_| k.key == "enter");
                if window.window_handle() != handle || !(downvotes || opens.is_some()) {
                    return;
                }
                let Some(this) = this.upgrade() else { return };
                // A file picker has no other tab or pane to open.
                if opens.is_some() && this.read(cx).scope.is_some() {
                    return;
                }
                cx.stop_propagation();
                this.update(cx, |p, cx| match opens {
                    Some(place) => p.confirm(place, cx),
                    None => p.downvote(p.selected, cx),
                });
            }));
        }
        if kind == PickerKind::Commands {
            // Another window or shell may have run commands since
            // (`refreshCommandHistory` on open); the reply ranks again.
            AppState::refresh_command_history(cx);
            picker._plugins = Some(cx.observe_global::<AppState>(|this: &mut Self, cx| {
                let state = AppState::get(cx);
                if state.plugins.revision() != this.plugin_revision
                    || state.command_history_revision != this.history_revision
                {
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
                self.history_revision = AppState::get(cx).command_history_revision;
                self.plugin_commands = plugins.commands();
                let git = self.git_targets.len();
                let labels: Vec<String> = self
                    .git_targets
                    .iter()
                    .map(|t| t.label.clone())
                    .chain(self.plugin_commands.iter().map(|(_, l)| l.clone()))
                    .collect();
                let store = &AppState::get(cx).store;
                let now = AppState::now_ms();
                let plugins = &self.plugin_commands;
                // Git targets keep no history (`trackFrecency: false`).
                let frecency = |hit: Hit| match hit {
                    Hit::Command(id) => store.command_standing(spec(id).key, now),
                    Hit::Extra(i) if i < git => None,
                    Hit::Extra(i) => store.command_standing(&plugins[i - git].0, now),
                };
                let rows: Vec<(Item, commands::Score)> = commands::search_scored(
                    q,
                    |id| commands::available(id, available),
                    |id| keybindings::effective(&store.keybindings, id),
                    &labels,
                    frecency,
                )
                .into_iter()
                .map(|(hit, score)| {
                    let item = match hit {
                        Hit::Command(id) => Item::Command(id),
                        Hit::Extra(i) if i < git => Item::Git(i),
                        Hit::Extra(i) => Item::Plugin(self.plugin_commands[i - git].0.clone()),
                    };
                    (item, score)
                })
                .collect();
                self.sections.clear();
                let grouped = if q.trim().is_empty() {
                    grouping::grouped(rows, category_of)
                } else {
                    let of = |(item, score)| (Section::Recent, item, score);
                    rows.into_iter().map(of).collect()
                };
                self.items.clear();
                self.scores.clear();
                for (section, item, score) in grouped {
                    let shown = self.sections.last().map(|(_, s)| *s);
                    if q.trim().is_empty() && shown != Some(section) {
                        self.sections.push((self.items.len(), section));
                    }
                    self.items.push(item);
                    self.scores.push(score);
                }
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

    /// Quick Open in a file picker: searches from `root` (`searchRoot`)
    /// and offers only what `request` can choose.
    pub fn restrict_to(
        &mut self,
        request: PickerRequest,
        root: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prompt = request.quick_open_placeholder();
        self.input
            .update(cx, |s, cx| s.set_placeholder(prompt, window, cx));
        self.cwd = root.clone();
        self.pane = Rc::new(move |_| Some((root.clone(), Vec::new())));
        self.scope = Some(Rc::new(request));
        self.requery(cx);
    }

    /// The rows the scope lets through.
    fn admitted(&self, hits: Vec<ranking::Hit>) -> Vec<ranking::Hit> {
        match &self.scope {
            Some(request) => hits
                .into_iter()
                .filter(|hit| request.lists(&hit.name, hit.is_dir))
                .collect(),
            None => hits,
        }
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
        self.admitted(local)
    }

    /// Publishes the backend snapshot merged with the local matches. The
    /// highlight keeps its row index, clamped to the rows
    /// (`publishBackend`'s `clampSelection`): a later snapshot re-ranks under
    /// a paged highlight without sending it back to the top.
    fn publish(&mut self, q: &str, cx: &App) {
        let store = &AppState::get(cx).store;
        let now = AppState::now_ms();
        let backend = self.admitted(ranking::rank_backend(&self.raw, q, |p| {
            store.frecency_of(p, now)
        }));
        self.items = ranking::merge(backend, self.local_matches(q, cx), ranking::RESULT_LIMIT)
            .into_iter()
            .map(Item::Path)
            .collect();
        self.selected = ranking::clamp_selection(self.selected, self.items.len());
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
            let recent = ranking::recent_results(&recents, |p| store.frecency_of(p, now));
            self.items = self.admitted(recent).into_iter().map(Item::Path).collect();
            self.searching = false;
            return;
        }
        self.items = ranking::merge(Vec::new(), self.local_matches(q, cx), ranking::RESULT_LIMIT)
            .into_iter()
            .map(Item::Path)
            .collect();
        self.searching = true;
        let query = q.to_string();
        let filter = self
            .scope
            .as_ref()
            .map(|r| (r.extensions.clone(), r.directory));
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
            if let Some((extensions, directories_only)) = filter {
                let found =
                    quick_open::picker_search(query.clone(), root, extensions, directories_only);
                let found = found.await.unwrap_or_default();
                this.update(cx, |this, cx| {
                    this.raw = found;
                    this.publish(&query, cx);
                    this.pointer.reset();
                    this.searching = false;
                    cx.notify();
                })
                .ok();
                return;
            }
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
                        // `onBackendResults`: rows re-ranked under a still
                        // pointer must not take the highlight.
                        this.pointer.reset();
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

    /// Re-ranks the Quick Open rows after the history changed underneath
    /// them (`session.rerank()`): a typed query re-merges the snapshot it
    /// has without restarting its walk, the Recent list is rebuilt, and the
    /// highlight keeps its row index, clamped.
    pub fn requery(&mut self, cx: &mut Context<Self>) {
        let index = self.selected;
        let q = self.input.read(cx).value().to_string();
        if q.trim().is_empty() {
            self.query_files(&q, cx);
        } else {
            self.publish(&q, cx);
        }
        self.selected = ranking::clamp_selection(index, self.items.len());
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
        self.pointer.reset();
        self.reveal_selected(cx);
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
        self.pointer.reset();
        self.reveal_selected(cx);
        cx.notify();
    }

    /// A pointer move over the picker card (`pointer.track`), in window px.
    fn track_pointer(&mut self, at: Point<Pixels>, cx: &App) {
        let z = Tokens::get(cx).scale;
        let now = cx.background_executor().now();
        self.pointer
            .track((f32::from(at.x) / z, f32::from(at.y) / z), now);
    }

    /// The pointer over row `ix`: it becomes the highlight once the pointer
    /// has moved deliberately (`CommandPalette.svelte:204`,
    /// `QuickOpen.svelte:150-155`). No scroll: the row is under the pointer.
    fn hover_row(&mut self, ix: usize, cx: &mut Context<Self>) {
        if self.pointer.moved() && self.selected != ix && ix < self.items.len() {
            self.selected = ix;
            cx.notify();
        }
    }

    /// What the empty list says, if it has no rows.
    fn empty(&self, cx: &App) -> Option<EmptyText> {
        let has_query = !self.input.read(cx).value().trim().is_empty();
        if self.items.is_empty() {
            empty_text(self.kind, has_query, self.searching)
        } else {
            None
        }
    }

    /// The empty list's text and the colour it is painted in (as the
    /// field's `placeholder_paint_color`), `None` while there are rows.
    pub fn empty_paint(&self, cx: &App) -> Option<(&'static str, Hsla)> {
        self.empty(cx)
            .map(|e| (e.text(), e.color(&Tokens::get(cx))))
    }

    /// Runs the highlighted row, or opens it in `place`.
    pub fn confirm(&mut self, place: Place, cx: &mut Context<Self>) {
        self.search_task = None;
        // A query that is a path (`/…`, `~…`, on Windows `C:\…`) opens that
        // path directly.
        let query = self.input.read(cx).value().trim().to_string();
        if self.kind == PickerKind::QuickOpen
            && (paths::Grammar::HOST.is_absolute(&query) || query.starts_with('~'))
        {
            let path = paths::normalize_input(&query, Some(&AppState::get(cx).home));
            // Stat off the UI thread: a typed path can sit on a stalled mount.
            let stat = AppState::spawn_blocking(cx, {
                let native = wire::native(&path);
                move || native.is_dir()
            });
            cx.spawn(async move |this, cx| {
                let is_dir = stat.await;
                let open = PickerEvent::OpenPath {
                    path,
                    is_dir,
                    place,
                };
                this.update(cx, |_, cx| cx.emit(open)).ok();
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
                place,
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
        AppState::update_history(
            cx,
            [
                crate::model::history::Op::Downvote {
                    path: key,
                    dismiss: false,
                },
                crate::model::history::Op::RemoveRecent {
                    path: hit.path.clone(),
                },
            ],
        );
        let query = self.input.read(cx).value().to_string();
        if query.trim().is_empty() {
            // The Recent list: it leaves at once.
            self.items.remove(ix);
            self.selected = ranking::clamp_selection(self.selected, self.items.len());
        } else {
            // A typed query re-ranks with the lowered frecency
            // (`session.rerank()`): the row moves down, it is not hidden.
            // The highlight keeps its row index, so the next Ctrl+Delete
            // acts on the row that moved up.
            self.publish(&query, cx);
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

    /// The rows in design px: one line each, under its group's heading if it
    /// is the group's first. A Quick Open row grows with a debug block taller
    /// than that ([`quick_open_row`]).
    fn rows(&self, cx: &App) -> Rows {
        let debug = AppState::get(cx).settings.quick_open_debug && !self.showing_recent(cx);
        let mut heights: Vec<f32> = self
            .items
            .iter()
            .map(|item| match item {
                Item::Path(hit) if debug => quick_open_row(ranking::debug_lines(hit).len()),
                _ => ROW,
            })
            .collect();
        for (row, _) in &self.sections {
            heights[*row] += SECTION;
        }
        Rows::new(&heights)
    }

    /// The list's scroll top in design px, clamped as layout clamps it (a
    /// wheel step past the end, or rows that went away, leave the offset
    /// beyond the content until the next layout).
    fn scroll_top(&self, rows: &Rows, z: f32) -> f32 {
        let content = rows.total() + 2.0 * LIST_PADDING;
        frac_rows::scroll_top(&self.scroll, content, content.min(LIST_MAX), z)
    }

    /// `element.scrollIntoView({ block: "nearest" })` on the highlighted
    /// row: the least scroll that shows it, in design px at the zoom.
    fn reveal_selected(&mut self, cx: &App) {
        let z = Tokens::get(cx).scale;
        let rows = self.rows(cx);
        let view = (rows.total() + 2.0 * LIST_PADDING).min(LIST_MAX);
        let current = self.scroll_top(&rows, z);
        let top = LIST_PADDING + rows.top(self.selected);
        let bottom = LIST_PADDING + rows.bottom(self.selected);
        frac_rows::reveal(&self.scroll, current, view, top, bottom, z);
    }

    /// Row `ix`, `share` of the rows' column tall.
    fn render_item(
        &self,
        ix: usize,
        height: DefiniteLength,
        tk: &Tokens,
        settings: &crate::domain::settings::Settings,
        value: Option<Value>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selected = ix == self.selected;
        let query = self.input.read(cx).value().to_string();
        let base = palette::row_box(
            div()
                .id(("picker-item", ix))
                .test_support()
                .group("picker-row"),
            selected,
            tk,
        )
        .w_full()
        .flex()
        .items_center()
        .gap(tk.px(10.))
        .px(tk.px(10.))
        .text_size(tk.text_px(14.))
        .flex_1()
        .min_h_0()
        .on_click(cx.listener(move |this, _, _, cx| {
            this.selected = ix;
            this.confirm(Place::Here, cx);
        }))
        .map(|d| match self.kind {
            // `handleRowMouseMove`: a move over the row feeds the
            // tracker, then selects the row once it reads as deliberate.
            PickerKind::QuickOpen => {
                d.on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                    this.track_pointer(e.position, cx);
                    this.hover_row(ix, cx);
                }))
            }
            // `onmouseenter`: entering the row selects it once the
            // pointer has moved (the card tracks the moves).
            PickerKind::Commands => d.on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if *hovered {
                    this.hover_row(ix, cx);
                }
            })),
        });
        let icon = |category: Category| {
            let ink = if selected {
                tk.t.accent
            } else {
                tk.t.text_secondary
            };
            icons::artwork_image(
                icons::glyph(category_glyph(category), ink),
                f32::from(tk.px(16.)),
            )
        };
        let label = |text: String, marked| {
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .font_weight(FontWeight::MEDIUM)
                .child(palette::marked_text(text, marked, tk))
        };
        // `.debug-breakdown` (`CommandPalette.svelte:212-222`, `:449-473`):
        // with Quick Open's debug toggle on, each row's score in one line,
        // 6px apart, 10px monospace in `--text-tertiary` with the total
        // (`<b>`) in `--text-primary`.
        let debug = (self.kind == PickerKind::Commands
            && AppState::get(cx).settings.quick_open_debug)
            .then(|| self.scores.get(ix).copied().unwrap_or_default())
            .map(|score| {
                let mut lines = score.debug_lines().into_iter();
                let total = lines.next().unwrap_or_default();
                div()
                    .id(SharedString::from(format!("palette-debug-{ix}")))
                    .test_support()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(tk.px(6.))
                    .whitespace_nowrap()
                    .font_family(crate::ui::theme::css_monospace(cx))
                    // 10px at the zoom, unrounded as WebKit sets it
                    // (PX4-N2): `tk.px` set 14px for 13.
                    .text_size(px(10. * tk.scale))
                    .text_color(tk.c(|t| t.text_tertiary))
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .text_color(tk.c(|t| t.text_primary))
                            .child(total.clone().test_text(total)),
                    )
                    .children(lines.map(|l| l.clone().test_text(l)))
            });
        let row = match &self.items[ix] {
            Item::Command(id) => {
                let s = spec(*id);
                let toggle = commands::toggle_state(*id, settings);
                let shortcut = crate::ui::actions::shortcut(cx, *id);
                let marked = matched(s.label, &query, |word| {
                    let mut others = s.keywords.iter().map(|k| k.to_string()).chain([
                        s.category.label().to_lowercase(),
                        shortcut
                            .as_deref()
                            .map(|k| commands::display_shortcut(k).to_lowercase())
                            .unwrap_or_default(),
                    ]);
                    others.any(|other| other.contains(word))
                });
                base.child(icon(s.category))
                    .child(label(s.label.to_string(), marked))
                    .children(debug)
                    .children(value.map(|v| v.render(ix, tk)))
                    .children(toggle.map(|on| toggle_switch(ix, s.label, on, tk)))
                    .children(
                        shortcut.map(|k| palette::key_caps(&commands::shortcut_label(&k), tk)),
                    )
                    .into_any_element()
            }
            Item::Git(i) => {
                let name = self.git_targets[*i].label.clone();
                let marked = matched(&name, &query, |_| false);
                base.child(icon(Category::General))
                    .child(label(name, marked))
                    .children(debug)
                    .into_any_element()
            }
            Item::Plugin(key) => {
                let name = self.plugin_label(key);
                let marked = matched(&name, &query, |_| false);
                base.child(icon(Category::Plugins))
                    .child(label(name, marked))
                    .children(debug)
                    .children(
                        crate::ui::plugins::command_shortcut(key, cx)
                            .map(|keys| palette::key_caps(&keys, tk)),
                    )
                    .into_any_element()
            }
            Item::Path(hit) => {
                let folder = wire::display(&ranking::display_folder(&hit.path, &self.cwd));
                let marked = matched_name(&hit.name, &folder, &query);
                base.child(icons::entry_icon(
                    tk, &hit.name, hit.is_dir, false, false, 16., cx,
                ))
                .child(
                    // The name keeps its room first; the folder gives way.
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(tk.px(8.))
                        .child(
                            label(hit.name.clone(), marked)
                                .flex_none()
                                .max_w(relative(if folder.is_empty() { 1. } else { 0.75 })),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                // Its end tells files of one name apart.
                                .text_ellipsis_start()
                                .text_size(tk.text_px(12.))
                                .text_color(tk.c(|t| t.text_tertiary))
                                .child(folder.clone().test_text(folder)),
                        ),
                )
                .map(|d| {
                    if !self.showing_recent(cx) && AppState::get(cx).settings.quick_open_debug {
                        // `.debug-breakdown` (`QuickOpen.svelte:296-316`,
                        // `:620-641`): the effective score, then each part,
                        // stacked 1px apart in 9px monospace at line-height
                        // 1.2, `--text-tertiary`; the total an 11px `<b>`
                        // in `--text-primary`.
                        let mut lines = ranking::debug_lines(hit).into_iter();
                        let total = lines.next().unwrap_or_default();
                        d.child(
                            div()
                                .id(SharedString::from(format!("quick-open-debug-{ix}")))
                                .gtk_tooltip(wire::display(&hit.path))
                                .test_support()
                                .flex_none()
                                .flex()
                                .flex_col()
                                .items_end()
                                .gap(tk.px(1.))
                                .whitespace_nowrap()
                                .font_family(crate::ui::theme::css_monospace(cx))
                                // 9px and 11px at the zoom, unrounded as
                                // WebKit sets them (PX4-N2): `tk.px` set
                                // 13px for 12.6 at 140%, 3% wider.
                                .text_size(px(9. * tk.scale))
                                .line_height(relative(1.2))
                                .text_color(tk.c(|t| t.text_tertiary))
                                .child(
                                    div()
                                        .text_size(px(11. * tk.scale))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(tk.c(|t| t.text_primary))
                                        .child(total.clone().test_text(total)),
                                )
                                .children(lines.map(|l| l.clone().test_text(l))),
                        )
                    } else {
                        d
                    }
                })
                // `.downvote-btn` (`QuickOpen.svelte:572-590`, `margin-left` `:580`): on the
                // hovered or selected row, a 24px square with no padding
                // round its 14px glyph, pulled 4px into the row's 10px gap
                // (`margin-left: -4px`, PX6-N3).
                .child(
                    div()
                        .id(("quick-open-downvote", ix))
                        .test_support()
                        .flex_none()
                        .size(tk.px(24.))
                        .ml(-tk.px(4.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(tk.radius(4.))
                        .cursor_pointer()
                        .opacity(if selected { 1.0 } else { 0.0 })
                        .group_hover("picker-row", |s| s.opacity(1.0))
                        .gtk_tooltip("Downvote \u{2014} lowers this result's ranking. Not permanent: it recovers if you open it again. (Ctrl+Delete)",)
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        // `onmousemove={(e) => e.stopPropagation()}`: a
                        // move over the button neither tracks nor selects.
                        .on_mouse_move(|_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.downvote(ix, cx);
                        }))
                        .child(icons::artwork_image(
                            icons::glyph("downvote", tk.t.text_tertiary),
                            f32::from(tk.px(14.)),
                        )),
                )
                .into_any_element()
            }
        };
        let heading = self.sections.iter().find(|(first, _)| *first == ix);
        div()
            .w_full()
            // A share of the column's one authored height (`PX2-N4`).
            .flex_none()
            .h(height)
            .flex()
            .flex_col()
            .children(heading.map(|(_, section)| {
                palette::section(section.label(), tk)
                    .id(("palette-section", ix))
                    .test_support()
                    .h(tk.px(SECTION))
            }))
            .child(row)
            .into_any_element()
    }

    /// Whether the rows are the empty query's recent folders.
    fn showing_recent(&self, cx: &App) -> bool {
        self.kind == PickerKind::QuickOpen && self.input.read(cx).value().trim().is_empty()
    }
}

/// A heading of the empty palette.
const SECTION: f32 = 28.;
/// `.commands-container` / `.results-container` cap.
pub const LIST_MAX: f32 = 400.0;
/// A 16px input's `line-height: normal` in Inter.
const INPUT_LINE: f32 = 16.0 * NORMAL_LINE;
/// `.no-results { padding: 24px }` (`QuickOpen.svelte:611-616`,
/// `CommandPalette.svelte:407-412`).
const EMPTY_PADDING: f32 = 24.0;
/// A Quick Open row with a debug block of `lines` lines: the block
/// (`.debug-breakdown`, `QuickOpen.svelte:620-641`) is a 13.2px total (11px
/// at line-height 1.2) over 10.8px parts, 1px apart, 10px from the row's
/// edges.
pub fn quick_open_row(lines: usize) -> f32 {
    ROW.max(13.2 + lines.saturating_sub(1) as f32 * (10.8 + 1.0) + 20.0)
}

/// What the empty palette files a row under.
fn category_of(item: &Item) -> Category {
    match item {
        Item::Command(id) => spec(*id).category,
        Item::Plugin(_) => Category::Plugins,
        Item::Git(_) | Item::Path(_) => Category::General,
    }
}

/// A category's icon, in the sidebar's duotone style.
fn category_glyph(category: Category) -> &'static str {
    match category {
        Category::Navigation => "command-navigation",
        Category::File => "document",
        Category::Edit => "command-edit",
        Category::View => "command-view",
        Category::Selection => "command-selection",
        Category::Bookmarks => "bookmark-group",
        Category::General => "command-general",
        Category::Plugins => "command-plugins",
    }
}

/// What a command that opens a picker or switches a mode is set to now.
struct Value {
    text: String,
    /// The theme's own accent.
    dot: Option<Rgba>,
}

impl Value {
    fn of(
        id: CommandId,
        settings: &crate::domain::settings::Settings,
        window: &Window,
        cx: &App,
    ) -> Option<Self> {
        use crate::domain::{file_icons, option_picker, thumbnails};
        let state = AppState::get(cx);
        let theme = || {
            let dark = crate::ui::theme::system_dark(window);
            state.themes.resolve(&settings.theme, dark)
        };
        let current = |options: Vec<option_picker::PickerOption>| {
            let shown = options.into_iter().find(|o| o.current)?;
            Some(shown.label)
        };
        let text = match id {
            CommandId::SwitchTheme => theme().name.clone(),
            CommandId::ToggleTheme => if theme().dark { "Dark" } else { "Light" }.into(),
            CommandId::SwitchIconTheme => file_icons::ICON_THEMES
                .iter()
                .find(|(id, ..)| *id == settings.icon_theme)?
                .1
                .into(),
            CommandId::SwitchLayout => state.layouts.resolve(&settings.layout_theme).name.clone(),
            CommandId::CyclePreviewPanePosition => match settings.dock_mode() {
                DockMode::Right => "Right",
                DockMode::Bottom => "Bottom",
                DockMode::Top => "Top",
                DockMode::Auto => "Auto",
            }
            .into(),
            CommandId::SetListColumns => current(option_picker::list_column_options(
                settings.list_view_columns,
            ))?,
            CommandId::SetTileSize => {
                let workspace = crate::ui::workspace_of(window.window_handle(), cx)?;
                let pane = workspace.read(cx).active_pane();
                thumbnails::tile_size_label(pane.read(cx).wanted_tile_size(cx)).into()
            }
            _ => return None,
        };
        let dot =
            (id == CommandId::SwitchTheme).then(|| state.themes.tokens(&theme().id, false).accent);
        Some(Self { text, dot })
    }

    fn render(self, ix: usize, tk: &Tokens) -> impl IntoElement {
        div()
            .id(("palette-value", ix))
            .test_support()
            .flex_none()
            .flex()
            .items_center()
            .gap(tk.px(6.))
            .text_size(tk.text_px(12.))
            .text_color(tk.c(|t| t.text_secondary))
            .children(self.dot.map(|accent| {
                div()
                    .flex_none()
                    .size(tk.px(8.))
                    .rounded_full()
                    .bg(hsla(accent))
            }))
            .child(self.text.clone().test_text(self.text))
    }
}

/// A toggle's state. Its slide belongs to the `command`, not to the row,
/// which another command may take as the user types.
fn toggle_switch(ix: usize, command: &str, on: bool, tk: &Tokens) -> impl IntoElement {
    let id = SharedString::from(format!("palette-switch-{command}"));
    div()
        .id(("palette-toggle", ix))
        .test_support()
        .flex_none()
        .child(
            crate::ui::settings::small_switch(id, on, tk).test_text(if on { "on" } else { "off" }),
        )
}

/// `.search-container { padding: 16px }`.
const HEADER_PADDING: f32 = 16.0;

/// The tallest item of `.search-container`, in design px: the palette's
/// 18px ">" on the page's 1.5 line (27px, `CommandPalette.svelte:273-278`)
/// or Quick Open's input, which outgrows its 16px magnifier.
pub fn header_line(kind: PickerKind) -> f32 {
    match kind {
        PickerKind::Commands => (18.0 * 1.5_f32).max(INPUT_LINE),
        PickerKind::QuickOpen => INPUT_LINE.max(16.0),
    }
}

/// Full-window dimmed backdrop for top-aligned picker modals (`top` from the
/// viewport's top edge). Left-clicking outside the card invokes `on_dismiss`.
pub(crate) fn modal_backdrop<V: 'static>(
    id: impl Into<ElementId>,
    top: Pixels,
    cx: &mut Context<V>,
    on_dismiss: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
) -> gpui_kit::base::ObservedElement<Stateful<Div>> {
    div()
        .id(id)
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
            cx.listener(move |this, _, window, cx| on_dismiss(this, window, cx)),
        )
}

/// Top-aligned modal card: solid background, 1px surface stroke, 14px radius,
/// elevation shadow, occlusion, and left-press propagation stop.
pub(crate) fn modal_card(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    width: Pixels,
    tk: &Tokens,
) -> gpui_kit::base::ObservedElement<Stateful<Div>> {
    let shadow = BoxShadow {
        color: black().opacity(0.25),
        offset: point(px(0.), tk.px(25.)),
        blur_radius: tk.px(50.),
        spread_radius: -tk.px(12.),
        inset: false,
    };
    let card = div()
        .id(id)
        .w(width)
        .max_w(relative(0.9))
        .flex()
        .flex_col()
        .rounded(tk.radius(palette::CARD_RADIUS))
        .bg(tk.c(|t| t.background))
        .border_1()
        .border_color(tk.c(|t| t.surface_stroke.over(t.background)))
        .shadow(vec![shadow])
        .overflow_hidden()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
    let card = crate::ui::bevel::card(card, tk).test_support();
    match &tk.bevel {
        // The list and field keep their own ground under the title bar.
        Some(b) => {
            let text = crate::ui::layout::FrameText {
                title: title.into(),
                active: true,
                ..Default::default()
            };
            card.bg(crate::ui::theme::hsla(b.well))
                .child(crate::ui::bevel::caption(text, b, tk))
        }
        None => card,
    }
}

/// Borderless single-line search input sized to CSS `normal` line height.
pub(crate) fn bare_input(
    input: &Entity<InputState>,
    font_px: f32,
    tk: &Tokens,
) -> impl IntoElement {
    Styled::h(
        Input::new(input)
            .appearance(false)
            .cleanable(false)
            .px(px(0.))
            .py(px(0.))
            .text_size(tk.text_px(font_px)),
        tk.px(font_px * NORMAL_LINE),
    )
}

/// Scrolls a flex-column list tracked by `scroll` to reveal `index`.
pub(crate) fn reveal_scroll_item(scroll: &ScrollHandle, index: Option<usize>) {
    match index {
        Some(i) if i > 0 => scroll.scroll_to_item(i),
        _ => scroll.set_offset(point(px(0.), px(0.))),
    }
}

/// What the list shows when it has no rows (`.no-results`), if anything,
/// and in which colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EmptyText {
    /// `.no-results`: an outcome, in `--text-secondary`.
    Result(&'static str),
    /// `.no-results.hint`: a prompt, in `--text-tertiary`
    /// (`QuickOpen.svelte:374-376`, `:618-620`; PQO-R3).
    Hint(&'static str),
}

impl EmptyText {
    fn text(self) -> &'static str {
        match self {
            EmptyText::Result(t) | EmptyText::Hint(t) => t,
        }
    }

    fn color(self, tk: &Tokens) -> Hsla {
        match self {
            EmptyText::Result(_) => tk.c(|t| t.text_secondary),
            EmptyText::Hint(_) => tk.c(|t| t.text_tertiary),
        }
    }
}

/// The empty list's text: Quick Open keeps its rows while the walk runs and
/// reports "no match" only once it settled; with nothing typed and no recent
/// entries it prompts. The palette always lists commands for an empty
/// query, so its own hint (`CommandPalette.svelte:239-241`) cannot show.
fn empty_text(kind: PickerKind, has_query: bool, searching: bool) -> Option<EmptyText> {
    match kind {
        PickerKind::Commands => Some(EmptyText::Result("No matching commands")),
        PickerKind::QuickOpen if !has_query => {
            Some(EmptyText::Hint("Start typing to search files..."))
        }
        PickerKind::QuickOpen if searching => None,
        PickerKind::QuickOpen => Some(EmptyText::Result("No matching files found")),
    }
}

impl Render for Picker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = Tokens::in_window(window, cx);
        let commands = self.kind == PickerKind::Commands;
        // A toggle's badge shows this window's state (#2110's preview pane).
        let settings = crate::ui::workspace_of(window.window_handle(), cx).map_or_else(
            || AppState::get(cx).settings.clone(),
            |w| w.read(cx).effective_settings(cx),
        );
        prompt_placeholder(
            &self.input,
            match self.kind {
                PickerKind::QuickOpen => Prompt::QuickOpen,
                PickerKind::Commands => Prompt::Palette,
            },
            &tk,
            cx,
        );
        let empty = self.empty(cx);
        let status = (self.kind == PickerKind::QuickOpen && self.searching).then_some(self.scanned);
        let count = self.items.len();
        let recent = self.showing_recent(cx) && count > 0;
        // `.commands-container { max-height: 400px; overflow-y: auto }`
        // holds the list and its padding, which scroll together. An
        // overflowing list reserves the 8px scrollbar gutter (WebKitGTK's
        // scrollbars are not overlays, `PX2-N6`).
        let rows = self.rows(cx);
        let rows_h = rows.total();
        let content_h = rows_h + 2.0 * LIST_PADDING;
        let list_h = content_h.min(LIST_MAX);
        let gutter = if content_h > LIST_MAX {
            tk.scrollbar().gutter
        } else {
            0.0
        };
        // One authored height per box: GPUI rounds every authored length
        // to the device grid, so a header built from its rounded padding
        // and line came out up to 2px short at 140% (`PX2-N3`, `PX2-N7`).
        let header_h = tk.px(2.0 * HEADER_PADDING + header_line(self.kind)) + px(1.);
        // `Modal.svelte` top-aligned: a 40% black backdrop, the box
        // `15vh` from the top, opening without animation. The WebView's
        // CSS zoom scales viewport units too, so at 140% the box sits 21%
        // of the window down (#2022: the capture measured ~210px of 1000).
        let top = window.viewport_size().height * top_offset(tk.scale);
        // Only the rows in view and `OVERSCAN` either side are built; the
        // rest are two spacers. Every box is a share of the column's one
        // authored height, so the edges stay where WebKit puts them
        // (`PX2-N4`) and a frame costs the view, not the list (batch PQO
        // review: 2,000 rows cost ~85ms a frame in a debug build).
        let shown = rows.window(
            self.scroll_top(&rows, tk.scale) - LIST_PADDING,
            list_h,
            frac_rows::OVERSCAN,
        );
        let column = frac_rows::column(&rows, shown, &tk, |ix, h| {
            let value = match &self.items[ix] {
                Item::Command(id) => Value::of(*id, &settings, window, cx),
                _ => None,
            };
            self.render_item(ix, h, &tk, &settings, value, cx)
        });
        modal_backdrop("picker-backdrop", top, cx, |this, _, cx| this.dismiss(cx)).child(
            // `.command-palette` / `.quick-open`: 600px.
            modal_card("picker", self.kind.title(), tk.px(600.), &tk)
                // The dialog's `onmousemove={(e) => pointer.track(..)}`.
                .on_mouse_move(
                    cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                        this.track_pointer(e.position, cx)
                    }),
                )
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
                        .h(header_h)
                        .px(tk.px(HEADER_PADDING))
                        .border_b_1()
                        .border_color(tk.c(|t| t.divider.over(t.background)))
                        .child(if commands {
                            div()
                                .flex_none()
                                .text_size(tk.text_px(18.))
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
                                .child(bare_input(&self.input, 16., &tk)),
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
                                            .text_size(tk.text_px(11.))
                                            .text_color(tk.c(|t| t.text_tertiary))
                                            .child(text.clone().test_text(text)),
                                    )
                                })
                                .child(crate::ui::spinner::spinner(
                                    "quick-open-spinner",
                                    crate::ui::spinner::Size::Search,
                                    &tk,
                                ))
                        })),
                )
                .when(recent, |d| {
                    d.child(
                        palette::section(Section::Recent.label(), &tk)
                            .px(tk.px(LIST_PADDING + 10.))
                            .pt(tk.px(LIST_PADDING))
                            .h(tk.px(SECTION)),
                    )
                })
                .children(empty.map(|e| {
                    // `.no-results { padding: 24px }` round a 14px line
                    // on the page's 1.5: one authored height, 69px, as
                    // the header's, so the rounded padding and line do
                    // not add up to 2px more at 140% (PX6-N7).
                    div()
                        .id("picker-empty")
                        .test_support()
                        .w_full()
                        .h(tk.px(2. * EMPTY_PADDING + 14. * 1.5))
                        .px(tk.px(EMPTY_PADDING))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(tk.text_px(14.))
                        .text_color(e.color(&tk))
                        .child(e.text().test_text(e.text()))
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
                                div()
                                    .id("picker-scroll")
                                    .test_support()
                                    .size_full()
                                    .overflow_y_scroll()
                                    .track_scroll(&self.scroll)
                                    .child(
                                        div()
                                            .w_full()
                                            .p(tk.px(LIST_PADDING))
                                            .pr(tk.px(LIST_PADDING + gutter))
                                            .child(
                                                // Rows share one authored
                                                // height, so each edge lands
                                                // where WebKit's fractional
                                                // layout puts it (`PX2-N4`).
                                                column,
                                            ),
                                    ),
                            )
                            .child(crate::ui::scrollbar::vertical(
                                "picker-vbar",
                                &self.scroll,
                                &tk,
                            )),
                    )
                }),
        )
    }
}
