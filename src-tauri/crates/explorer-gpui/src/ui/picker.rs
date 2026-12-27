//! Quick Open (Ctrl+P) and the command palette (Ctrl+Shift+P): one modal
//! list with a query input, keyboard selection and a background search.

use std::rc::Rc;

use futures::StreamExt as _;
use gpui_kit::assets::IconName;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::commands::{self, spec, Availability, CommandId, Hit};
use crate::domain::file_picker::PickerRequest;
use crate::domain::git_graph::{PaletteAction, PaletteTarget};
use crate::domain::keybindings;
use crate::domain::pointer_intent::PointerIntent;
use crate::domain::quick_open::{self as ranking, BackendHit, PaneEntry, RecentEntry};
use crate::domain::row_window::Rows;
use crate::domain::{paths, wire};
use crate::model::quick_open;
use crate::ui::app_state::AppState;
use crate::ui::field::{prompt_placeholder, Prompt, NORMAL_LINE};
use crate::ui::frac_rows;
use crate::ui::icons;
use crate::ui::theme::{hsla, Tokens};
use crate::ui::tooltip::TooltipExt as _;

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
                (self.items, self.scores) = commands::search_scored(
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
                .unzip();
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

    /// The rows in design px: palette rows are one line (10px + 21px +
    /// 10px); Quick Open rows stack the name over its path, and grow with
    /// a debug block taller than that ([`quick_open_row`]).
    fn rows(&self, cx: &App) -> Rows {
        let debug = AppState::get(cx).settings.quick_open_debug && !self.showing_recent(cx);
        let heights: Vec<f32> = self
            .items
            .iter()
            .map(|item| match item {
                Item::Path(hit) if debug => quick_open_row(Some(ranking::debug_lines(hit).len())),
                Item::Path(_) => quick_open_row(None),
                _ => PALETTE_ROW,
            })
            .collect();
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
        cx: &mut Context<Self>,
    ) -> AnyElement {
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
            // A share of the column's one authored height (`PX2-N4`).
            .flex_none()
            .h(height)
            .flex()
            .items_center()
            .gap(tk.px(12.))
            .px(tk.px(12.))
            .rounded(tk.radius(12.))
            .text_size(tk.text_px(14.))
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
                PickerKind::Commands => {
                    d.on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        if *hovered {
                            this.hover_row(ix, cx);
                        }
                    }))
                }
            });
        let category = |label: &'static str| {
            div()
                .flex_none()
                .min_w(tk.px(80.))
                .text_size(tk.text_px(11.))
                // `.command-category { letter-spacing: 0.05em }`.
                .letter_spacing(tk.tracking(0.05, 11.))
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
        // `.debug-breakdown` (`CommandPalette.svelte:212-222`, `:449-473`):
        // with Quick Open's debug toggle on, each row's score in one line,
        // 6px apart, 10px monospace in `--text-tertiary` with the total
        // (`<b>`) in `--text-primary`; on the selected row all on-accent at
        // 70%.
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
                    .map(|d| {
                        if selected {
                            d.text_color(hsla(on_accent)).opacity(0.7)
                        } else {
                            d.text_color(tk.c(|t| t.text_tertiary))
                        }
                    })
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .when(!selected, |d| d.text_color(tk.c(|t| t.text_primary)))
                            .child(total.clone().test_text(total)),
                    )
                    .children(lines.map(|l| l.clone().test_text(l)))
            });
        match &self.items[ix] {
            Item::Command(id) => {
                let s = spec(*id);
                let toggle = commands::toggle_state(*id, settings);
                base.child(category(s.category.label()))
                    .child(label(s.label.to_string()))
                    .children(toggle.map(|on| toggle_badge(ix, on, selected, tk)))
                    .children(debug)
                    .children(
                        crate::ui::actions::shortcut(cx, *id)
                            .map(|k| shortcut_chips(&commands::shortcut_label(&k), selected, tk)),
                    )
                    .into_any_element()
            }
            Item::Git(i) => base
                .child(category("General"))
                .child(label(self.git_targets[*i].label.clone()))
                .children(debug)
                .into_any_element(),
            Item::Plugin(key) => base
                .child(category("Plugins"))
                .child(label(self.plugin_label(key)))
                .children(debug)
                .children(
                    crate::ui::plugins::command_shortcut(key, cx)
                        .map(|keys| shortcut_chips(&keys, selected, tk)),
                )
                .into_any_element(),
            Item::Path(hit) => {
                let path = wire::display(&ranking::display_path(&hit.path, &self.cwd));
                base.when(hit.is_dir, |d| {
                    // `.result-item.is-directory`: a 2px folder-colour edge.
                    d.border_l(px(2.))
                        .border_color(tk.c(|t| t.folder))
                        .pl(tk.px(10.))
                })
                // A selected file's icon turns white (`.file-icon`'s
                // `filter: brightness(0) invert(1)`), whatever the theme; a
                // folder keeps its colour.
                .child(if selected && !hit.is_dir {
                    div()
                        .id(("quick-open-icon-white", ix))
                        .test_support()
                        .child(icons::entry_silhouette(
                            tk,
                            &hit.name,
                            hit.is_dir,
                            crate::domain::theme::Rgba::hex(0xffffff),
                            16., cx,
                        ))
                        .into_any_element()
                } else {
                    icons::entry_icon(tk, &hit.name, hit.is_dir, false, false, 16., cx)
                        .into_any_element()
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        // `.result-content { gap: 2px }`.
                        .gap(tk.px(2.))
                        .child(label(hit.name.clone()))
                        .child(
                            div()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(tk.text_px(12.))
                                .text_color(if selected {
                                    hsla(on_accent.mix_transparent(80.0))
                                } else {
                                    tk.c(|t| t.text_tertiary)
                                })
                                .child(path),
                        ),
                )
                .map(|d| {
                    if self.showing_recent(cx) {
                        // The empty query's recent rows always show the
                        // pill, never a score block (`QuickOpen.svelte:357`,
                        // PX4-N1).
                        d.child(recent_badge(ix, selected, tk))
                    } else if AppState::get(cx).settings.quick_open_debug {
                        // `.debug-breakdown` (`QuickOpen.svelte:296-316`,
                        // `:620-641`): the effective score, then each part,
                        // stacked 1px apart in 9px monospace at line-height
                        // 1.2, `--text-tertiary`; the total an 11px `<b>`
                        // in `--text-primary`. The CSS has no selected-row
                        // rule, so the colours hold on the accent.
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
                    } else if hit.is_dir {
                        // `.result-kind`: folder-tinted.
                        d.child(tag("folder".into(), true, selected, tk))
                    } else {
                        // `.result-score`: the rounded score.
                        d.child(tag(format!("{}%", hit.score.round()), false, selected, tk))
                    }
                })
                // `.downvote-btn` (`QuickOpen.svelte:572-590`, `margin-left` `:580`): on the
                // hovered or selected row, a 24px square with no padding
                // round its 14px glyph, pulled 4px into the row's 12px gap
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

/// Palette row pitch (`.command-item`, `CommandPalette.svelte:305-313`:
/// 10px padding round the 14px label on the page's 1.5 line). WebKit lays
/// rows out in fractions: 57.4px at 140%, never rounded per row.
pub const PALETTE_ROW: f32 = 41.0;
/// Quick Open row pitch (`.result-item`, `QuickOpen.svelte:466-474`):
/// 10px padding round `.result-content` (`:507-513`), the 21px name, a
/// 2px gap and the 18px path.
pub const QUICK_OPEN_ROW: f32 = 61.0;
/// `.commands-container` / `.results-container` cap.
pub const LIST_MAX: f32 = 400.0;
/// A 16px input's `line-height: normal` in Inter.
const INPUT_LINE: f32 = 16.0 * NORMAL_LINE;
/// `.commands-list { padding: 8px }`.
const LIST_PADDING: f32 = 8.0;
/// `.no-results { padding: 24px }` (`QuickOpen.svelte:611-616`,
/// `CommandPalette.svelte:407-412`).
const EMPTY_PADDING: f32 = 24.0;
/// A Quick Open row with a debug block of `lines` lines, if shown: the
/// block (`.debug-breakdown`, `QuickOpen.svelte:620-641`) is a 13.2px total
/// (11px at line-height 1.2) over 10.8px parts, 1px apart. Past three
/// lines it outgrows the 41px name and path, and the WebView's row grows.
pub fn quick_open_row(lines: Option<usize>) -> f32 {
    let block = lines.map_or(0.0, |n| 13.2 + n.saturating_sub(1) as f32 * (10.8 + 1.0));
    QUICK_OPEN_ROW.max(block + 20.0)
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

/// Top-aligned modal card: solid background, 1px surface stroke, 16px radius,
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
        .rounded(tk.radius(16.))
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

/// Shared `"CURRENT"` pill used in option and theme pickers.
pub(crate) fn current_badge(id: impl Into<ElementId>, selected: bool, tk: &Tokens) -> AnyElement {
    let (fill, ink) = if selected {
        (white().opacity(0.2), tk.c(|t| t.text_on_accent))
    } else {
        (tk.c(|t| t.hover), tk.c(|t| t.text_tertiary))
    };
    div()
        .id(id)
        .test_support()
        .flex_none()
        .px(tk.px(6.))
        .py(tk.px(2.))
        .rounded(tk.radius(4.))
        .text_size(tk.text_px(10.))
        .letter_spacing(tk.tracking(0.05, 10.))
        .line_height(tk.px(10. * NORMAL_LINE))
        .bg(fill)
        .text_color(ink)
        .child("CURRENT".test_text("current"))
        .into_any_element()
}

/// Shared keyboard-hint row used in picker and content-search footers.
pub(crate) fn footer_hints(hints: &[(&[&str], &'static str)], tk: &Tokens) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(tk.px(16.))
        .children(hints.iter().map(|&(keys, label)| {
            div()
                .flex()
                .items_center()
                .gap(tk.px(4.))
                .text_size(tk.text_px(12.))
                .text_color(tk.c(|t| t.text_tertiary))
                .children(keys.iter().map(|k| kbd(k, false, tk)))
                .child(label.test_text(label))
        }))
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
        .text_size(tk.text_px(11.))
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
            .text_size(tk.text_px(12.))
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
        .text_size(tk.text_px(11.))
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

/// `.result-kind.recent-badge` (`QuickOpen.svelte:357`, CSS `:528-546`,
/// `:566-570`): 10px `--text-tertiary` on `--subtle-fill-secondary`, 2px/6px
/// padding, 4px radius; on the selected row the fill turns translucent
/// white and the text keeps its colour (the selected rule recolours only
/// `.result-score`).
fn recent_badge(ix: usize, selected: bool, tk: &Tokens) -> impl IntoElement {
    div()
        .id(("quick-open-recent", ix))
        .test_support()
        .flex_none()
        .px(tk.px(6.))
        .py(tk.px(2.))
        .rounded(px(4.))
        .text_size(tk.text_px(10.))
        .text_color(tk.c(|t| t.text_tertiary))
        .map(|d| {
            if selected {
                d.bg(white().opacity(0.2))
            } else {
                d.bg(tk.c(|t| t.hover.over(t.background)))
            }
        })
        .child("recent".test_text("recent"))
}

/// `.toggle-badge` (`CommandPalette.svelte:208-211`, CSS `:348-370`): a
/// pill (1px/7px padding) of 10px bold text after the label. OFF: on
/// `--subtle-fill-tertiary` in `--text-tertiary` with a `--control-stroke`
/// edge; ON: the accent at 22% in `--accent-text` with an edge of the
/// accent at 40%; on the selected row translucent white, on-accent text,
/// no visible edge; `letter-spacing: 0.04em` (`PS-2`).
fn toggle_badge(ix: usize, on: bool, selected: bool, tk: &Tokens) -> impl IntoElement {
    let text = if on { "ON" } else { "OFF" };
    div()
        .id(("palette-toggle", ix))
        .test_support()
        .flex_none()
        .px(tk.px(7.))
        .py(tk.px(1.))
        .rounded_full()
        .border_1()
        .text_size(tk.text_px(10.))
        .letter_spacing(tk.tracking(0.04, 10.))
        .font_weight(FontWeight::BOLD)
        .map(|d| match (selected, on) {
            (true, _) => d
                .bg(white().opacity(0.2))
                .border_color(transparent_black())
                .text_color(tk.c(|t| t.text_on_accent)),
            (false, true) => d
                .bg(tk.c(|t| t.accent.mix_transparent(22.0).over(t.background)))
                .border_color(tk.c(|t| t.accent.mix_transparent(40.0).over(t.background)))
                .text_color(tk.c(|t| t.status_text.accent)),
            (false, false) => d
                .bg(tk.c(|t| t.pressed.over(t.background)))
                .border_color(tk.c(|t| t.control_stroke.over(t.background)))
                .text_color(tk.c(|t| t.text_tertiary)),
        })
        .child(text.test_text(text))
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
        let debug = AppState::get(cx).settings.quick_open_debug;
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
        // holds the list and its 8px padding, which scroll together. An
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
            self.render_item(ix, h, &tk, &settings, cx)
        });
        let mut hints: Vec<(&[&str], &'static str)> = vec![
            (&["\u{2191}", "\u{2193}"], "Navigate"),
            (&["Enter"], if commands { "Execute" } else { "Open" }),
        ];
        if !commands {
            hints.push((&["Ctrl+Del"], "Downvote"));
        }
        hints.push((&["Esc"], "Close"));
        if !commands {
            hints.push((&["Alt+D"], if debug { "Debug ON" } else { "Debug" }));
        }
        modal_backdrop("picker-backdrop", top, cx, |this, _, cx| this.dismiss(cx)).child(
            // `.command-palette` / `.quick-open`: 600px, the solid
            // background, a surface stroke, 16px radius.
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
                        div()
                            .px(tk.px(16.))
                            .pt(tk.px(8.))
                            .pb(tk.px(4.))
                            .text_size(tk.text_px(11.))
                            // `.section-label { letter-spacing: 0.05em }`.
                            .letter_spacing(tk.tracking(0.05, 11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(tk.c(|t| t.text_tertiary))
                            .child("RECENT"),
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
                })
                // `.footer`: key hints on the secondary card fill.
                .child(
                    footer_hints(&hints, &tk)
                        .id("picker-footer")
                        .test_support()
                        .px(tk.px(16.))
                        .py(tk.px(10.))
                        .bg(tk.c(|t| t.card_secondary.over(t.background)))
                        // GPUI clips to rectangles: round with the box.
                        .rounded_b(tk.radius(15.))
                        .border_t_1()
                        .border_color(tk.c(|t| t.divider.over(t.background))),
                ),
        )
    }
}
