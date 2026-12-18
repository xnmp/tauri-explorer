//! AI Columns (`plugins/ai-columns`, #1886): Details columns a folder agent
//! fills in from a plain-language description, one read-only job per
//! folder and column (`AppState::ai`'s `run_agent`, the window's agent
//! caller and owner check). Rules are `domain::ai_column`; this module
//! hosts them as data (ADR 0033):
//!
//! - the Details header's column menu: "Add AI column…", "Refresh AI
//!   columns in this folder" and one "Remove AI column: <label>" per column
//!   (`Kind::ColumnMenuItem`), with palette commands for each;
//! - one `Kind::Column` per AI column, whose cells the Details view asks
//!   for through [`cells`] as it draws rows;
//! - the describe dialog ([`AiColumnView`]).
//!
//! Definitions and answers persist in `plugin.ai-columns.json`, the storage
//! the WebView's plugin uses (`AppState::plugin_keys`): definitions are
//! written at once, values 1.5s after they arrive, each write re-read and
//! merged so the other shell's columns survive. Answers are cached by path,
//! size and mtime, so either shell's answers serve the other. A path is
//! asked at most once per session until Refresh or a saved connection;
//! errors go to the window once per column. A job runs only for the folder
//! its pane lists (a Folder Peek child is not the agent's to read, as the
//! WebView's `folder_not_open`), at most `AGENT_MAX_CONCURRENT` per window
//! at a time. Closing the window cancels its jobs
//! (`WindowAi`); a refresh, a removal or switching the plugin off cancels
//! theirs.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;

use crate::domain::ai_column::{self as rules, Change, Definition, Entry, Stored};
use crate::domain::contributions::{Contribution, Kind, Registry};
use crate::domain::paths::directory_key;
use crate::domain::toast::ToastKind;
use crate::model::ai::{agent_caller, AgentRequest, AiError};
use crate::ui::app_state::AppState;
use crate::ui::button::Unavailable as _;
use crate::ui::field::{Field, TextField};
use crate::ui::plugins::{command, Handler, Invocation};
use crate::ui::settings::{backdrop, card, close_button, text_button, DialogEvent};
use crate::ui::theme::Tokens;
use crate::ui::workspace::ShowToast;
use explorer_platform::ai::domain::AGENT_MAX_CONCURRENT;

pub const PLUGIN_ID: &str = "ai-columns";
/// Values are written on a debounce, never once per answer.
const VALUES_DELAY: Duration = Duration::from_millis(1500);
/// `registerProvider`'s `width: 200`.
const COLUMN_WIDTH: f32 = 200.;
const ADD: &str = "ai-columns.add";
const REFRESH: &str = "ai-columns.refresh";

/// A folder's job for one column, and the paths some job asked about.
#[derive(Default)]
struct FolderJobs {
    job: Option<Job>,
    asked: HashSet<String>,
}

/// `request_id` is unique for the process (`next_job` never resets).
#[derive(Clone)]
struct Job {
    caller: String,
    request_id: String,
}

/// The plugin's live state: one per process, every window's columns.
#[derive(Default)]
struct AiColumns {
    stored: Stored,
    /// Changes not yet written, in order.
    pending: Vec<Change>,
    /// A values write is scheduled.
    timer: bool,
    writing: bool,
    /// (column id, folder) -> its job and asked paths.
    folders: HashMap<(String, String), FolderJobs>,
    /// Columns that reported an error since their last refresh.
    reported: HashSet<String>,
    /// Per-column registrations, replaced when the columns change.
    registered: Vec<String>,
    next_job: u64,
}

impl Global for AiColumns {}

fn state(cx: &mut App) -> &mut AiColumns {
    cx.default_global::<AiColumns>()
}

// ── Contributions ──────────────────────────────────────────────────────────

fn menu_item(
    key: &str,
    label: &str,
    needs_column: bool,
    handler: Handler,
) -> Contribution<Handler> {
    Contribution {
        key: key.into(),
        owner: PLUGIN_ID.into(),
        label: label.into(),
        kind: Kind::ColumnMenuItem { needs_column },
        handler,
    }
}

/// Registers what does not depend on the columns; [`started`] adds the rest
/// once the storage is read.
pub fn activate(r: &mut Registry<Handler>, owner: &str) {
    let add: Handler = Rc::new(|inv, window, cx| {
        open_add(inv, window, cx);
        Ok(())
    });
    let refresh: Handler = Rc::new(|inv, window, cx| {
        refresh(&inv.folder, window, cx);
        Ok(())
    });
    let _ = r.register(menu_item(ADD, "Add AI column\u{2026}", false, add.clone()));
    let _ = r.register(menu_item(
        REFRESH,
        "Refresh AI columns in this folder",
        true,
        refresh,
    ));
    let _ = r.register(command(
        owner,
        "plugin.ai-columns.add",
        "AI Columns: Add AI Column\u{2026}",
        add,
    ));
}

/// Registers the per-column contributions for the stored columns, replacing
/// the previous ones.
fn sync(cx: &mut App) {
    let old = std::mem::take(&mut state(cx).registered);
    let columns = state(cx).stored.columns.clone();
    let registry = &mut cx.global_mut::<AppState>().plugins.registry;
    for key in &old {
        registry.unregister(key);
    }
    if registry.owner(PLUGIN_ID).is_none() {
        return;
    }
    let mut registered = Vec::new();
    let mut add = |item: Contribution<Handler>| {
        registered.push(item.key.clone());
        let _ = registry.register(item);
    };
    if !columns.is_empty() {
        add(command(
            PLUGIN_ID,
            "plugin.ai-columns.refresh",
            "AI Columns: Refresh AI Columns in This Folder",
            Rc::new(|inv: &Invocation, window, cx| {
                refresh(&inv.folder, window, cx);
                Ok(())
            }),
        ));
    }
    for column in &columns {
        add(Contribution {
            key: rules::details_id(&column.id),
            owner: PLUGIN_ID.into(),
            label: column.label.clone(),
            kind: Kind::Column {
                width: COLUMN_WIDTH,
                fixed: None,
            },
            handler: Rc::new(|_, _, _| Ok(())),
        });
        let id = column.id.clone();
        let remove: Handler = Rc::new(move |_, _, cx| {
            remove(&id, cx);
            Ok(())
        });
        let label = format!("Remove AI column: {}", column.label);
        add(menu_item(
            &format!("ai-columns.remove-{}", column.id),
            &label,
            false,
            remove.clone(),
        ));
        add(command(
            PLUGIN_ID,
            &format!("plugin.ai-columns.remove-{}", column.id),
            &format!("AI Columns: {label}"),
            remove,
        ));
    }
    state(cx).registered = registered;
    cx.refresh_windows();
}

/// The plugin was switched on: read its storage, then show its columns.
pub fn started(cx: &mut App) {
    let read = AppState::get(cx).plugin_keys.storage(PLUGIN_ID);
    cx.spawn(async move |cx| {
        // Unreadable storage reads as no columns, as the WebView's load.
        let text = read.await.unwrap_or_default();
        cx.update(|cx| {
            if AppState::get(cx)
                .plugins
                .registry
                .owner(PLUGIN_ID)
                .is_none()
            {
                return;
            }
            let s = state(cx);
            let mut stored = Stored::parse(&text);
            let moves = stored.replay(&s.pending, &[]);
            rules::follow(&mut s.pending, &moves);
            s.stored = stored;
            sync(cx);
        });
    })
    .detach();
}

/// The plugin was switched off: its jobs stop; written state stays.
pub fn stopped(cx: &mut App) {
    forget(None, None, cx);
    state(cx).registered.clear();
    flush(cx);
}

/// The AI connection changed: it may answer where the old one failed
/// (`ctx.text.subscribe`), so every folder is asked again and may report
/// again; cached answers stay.
pub fn connection_changed(cx: &mut App) {
    forget(None, None, cx);
    cx.refresh_windows();
}

fn cancel(jobs: Vec<Job>, cx: &mut App) {
    let service = AppState::get(cx).ai.clone();
    for job in jobs {
        service.cancel(&job.caller, &job.request_id);
    }
}

/// The jobs of `column` (all when `None`; of one folder when `folder` is
/// set) and its reported error, forgotten: their paths are asked again
/// when their rows show.
fn forget(column: Option<&str>, folder: Option<&str>, cx: &mut App) {
    let s = state(cx);
    let mut jobs = Vec::new();
    s.folders.retain(|(c, f), folder_jobs| {
        let hit = column.is_none_or(|want| c == want)
            && folder.is_none_or(|want| *f == directory_key(want));
        if hit {
            jobs.extend(folder_jobs.job.take());
        }
        !hit
    });
    match column {
        Some(column) => {
            s.reported.remove(column);
        }
        None => s.reported.clear(),
    }
    cancel(jobs, cx);
}

// ── Actions ────────────────────────────────────────────────────────────────

/// "Add AI column…": the dialog, or without a folder-agent connection the
/// Language models settings (`openAdd`).
fn open_add(inv: &Invocation, window: &mut Window, cx: &mut App) {
    let service = AppState::get(cx).ai.clone();
    let client = window.window_handle().window_id().as_u64();
    let owner = AppState::get(cx)
        .ai_owners
        .get(&client)
        .map(|o| o.check())
        .unwrap_or_else(|| std::sync::Arc::new(|| false));
    let workspace = inv.workspace.clone();
    window
        .spawn(cx, async move |cx| {
            let available = service.describe_agent(owner).await.unwrap_or(false);
            let _ = cx.update(|window, cx| {
                let Some(ws) = workspace.upgrade() else {
                    return;
                };
                if available {
                    ws.update(cx, |ws, cx| ws.open_ai_column(window, cx));
                } else {
                    window.dispatch_action(
                        Box::new(ShowToast(
                            ToastKind::Info,
                            "AI columns need a Claude Code or Codex connection".into(),
                        )),
                        cx,
                    );
                    ws.update(cx, |ws, cx| ws.open_settings(window, cx));
                }
            });
        })
        .detach();
}

/// Adds a column for `description` (the dialog's Add).
pub fn add(description: &str, window: &mut Window, cx: &mut App) {
    match rules::create_column(description, &state(cx).stored.columns) {
        Some(column) => {
            queue(Change::Add(column), cx);
            sync(cx);
        }
        None => window.dispatch_action(
            Box::new(ShowToast(
                ToastKind::Info,
                "No room for another AI column; remove one first".into(),
            )),
            cx,
        ),
    }
}

fn remove(id: &str, cx: &mut App) {
    if !state(cx).stored.has(id) {
        return;
    }
    forget(Some(id), None, cx);
    queue(Change::Remove(id.to_string()), cx);
    sync(cx);
}

/// Reruns every column's job for `folder`, ignoring cached values.
fn refresh(folder: &str, window: &mut Window, cx: &mut App) {
    if folder.is_empty() {
        window.dispatch_action(
            Box::new(ShowToast(
                ToastKind::Info,
                "Open a folder to refresh its AI columns".into(),
            )),
            cx,
        );
        return;
    }
    let ids: Vec<String> = state(cx)
        .stored
        .columns
        .iter()
        .map(|c| c.id.clone())
        .collect();
    for id in ids {
        forget(Some(&id), Some(folder), cx);
        queue(Change::DropFolder(id, folder.to_string()), cx);
    }
    cx.refresh_windows();
}

// ── Cells ──────────────────────────────────────────────────────────────────

/// What a Details view asks of the plugin as it draws rows.
pub struct CellRequest<'a> {
    /// The shown columns' Details ids, in order.
    pub columns: &'a [String],
    /// The rows drawn.
    pub rows: &'a [Entry],
    /// The folder the pane lists: jobs run only there.
    pub folder: &'a str,
    /// The folder's entries, read only when a job starts.
    pub listing: &'a dyn Fn() -> Vec<Entry>,
    pub window: AnyWindowHandle,
}

/// Each row's value per column (`None`: empty, unknown or loading). Rows
/// no job asked about yet start one job per column for the pane's folder.
pub fn cells(req: &CellRequest<'_>, cx: &mut App) -> Vec<Vec<Option<String>>> {
    let folder = directory_key(req.folder);
    let caller = agent_caller(req.window.window_id().as_u64());
    let mut out = vec![vec![None; req.columns.len()]; req.rows.len()];
    let mut listed: Option<Vec<Entry>> = None;
    for (j, key) in req.columns.iter().enumerate() {
        let Some(column) = state(cx)
            .stored
            .columns
            .iter()
            .find(|c| rules::details_id(&c.id) == *key)
            .cloned()
        else {
            continue;
        };
        let key = (column.id.clone(), folder.clone());
        let mut misses = Vec::new();
        for (i, row) in req.rows.iter().enumerate() {
            let s = state(cx);
            match s.stored.lookup(&column.id, &rules::value_key(row)) {
                Some(value) => out[i][j] = Some(value.to_string()),
                // Only the pane's folder is asked: a Folder Peek child waits,
                // unmarked, until its own folder is opened (`folder_not_open`).
                None if rules::folder_of(&row.path) == folder
                    && !s
                        .folders
                        .get(&key)
                        .is_some_and(|f| f.asked.contains(&row.path)) =>
                {
                    misses.push(row.clone())
                }
                None => {}
            }
        }
        let s = state(cx);
        let running = s.folders.get(&key).is_some_and(|f| f.job.is_some());
        // The service runs AGENT_MAX_CONCURRENT jobs per window and queues a
        // few more, refusing the rest: a job waits its turn here instead, and
        // the redraw after each completion starts the next.
        let busy = s
            .folders
            .values()
            .filter(|f| f.job.as_ref().is_some_and(|j| j.caller == caller))
            .count()
            >= AGENT_MAX_CONCURRENT;
        if !misses.is_empty() && !running && !busy {
            let listed = listed.get_or_insert_with(|| (req.listing)());
            start_job(&column, req.folder, &misses, listed, req.window, cx);
        }
    }
    out
}

fn start_job(
    column: &Definition,
    folder: &str,
    priority: &[Entry],
    listed: &[Entry],
    window: AnyWindowHandle,
    cx: &mut App,
) {
    let client = window.window_id().as_u64();
    let Some(owner) = AppState::get(cx).ai_owners.get(&client).map(|o| o.check()) else {
        return;
    };
    let service = AppState::get(cx).ai.clone();
    let s = state(cx);
    let key = (column.id.clone(), directory_key(folder));
    let stored = &s.stored;
    let asked = &s.folders.entry(key.clone()).or_default().asked;
    let plan = rules::plan_job(&column.description, priority, listed, asked, |e| {
        stored.lookup(&column.id, &rules::value_key(e)).is_some()
    });
    let jobs = s.folders.get_mut(&key).expect("just made");
    let Some(plan) = plan else {
        // Only unaskable names: counted as asked, so this never loops.
        jobs.asked.extend(priority.iter().map(|e| e.path.clone()));
        return;
    };
    s.next_job += 1;
    let job = Job {
        caller: agent_caller(client),
        request_id: format!("ai-columns-{}", s.next_job),
    };
    s.folders.get_mut(&key).expect("just made").job = Some(job.clone());
    let request = AgentRequest {
        request_id: job.request_id.clone(),
        folder: folder.to_string(),
        instructions: plan.prompt.instructions.clone(),
        input: plan.prompt.input.clone(),
        max_output_tokens: plan.prompt.max_output_tokens,
        timeout_ms: rules::JOB_TIMEOUT_MS,
    };
    let reply = service.run_agent(job.caller.clone(), owner.clone(), request);
    let label = column.label.clone();
    cx.spawn(async move |cx| {
        let result = reply.await;
        cx.update(|cx| {
            let s = state(cx);
            let Some(jobs) = s.folders.get_mut(&key).filter(|f| {
                f.job
                    .as_ref()
                    .is_some_and(|j| j.request_id == job.request_id)
            }) else {
                // Refreshed, removed or switched off meanwhile.
                return;
            };
            jobs.job = None;
            if owner() {
                // The window closed: another window showing the folder asks again.
                return;
            }
            jobs.asked.extend(plan.asked_paths().map(str::to_string));
            let report = match result {
                Err(AiError { code, .. }) if code == "folder_not_open" => None,
                Err(e) => Some(format!("AI column \"{label}\": {}", e.message)),
                Ok(text) => {
                    let answers = rules::parse_folder_reply(&text, &plan.prompt.names);
                    queue(Change::Values(key.0.clone(), plan.pairs(&answers)), cx);
                    answers.is_empty().then(|| {
                        format!("AI column \"{label}\": the agent's reply could not be read")
                    })
                }
            };
            if let Some(message) = report.filter(|_| state(cx).reported.insert(key.0.clone())) {
                let _ = window.update(cx, |_, window, cx| {
                    window.dispatch_action(Box::new(ShowToast(ToastKind::Error, message)), cx)
                });
            }
            cx.refresh_windows();
        });
    })
    .detach();
}

// ── Storage ────────────────────────────────────────────────────────────────

/// Applies `change` here and queues it for the file: definitions now,
/// values on the debounce.
fn queue(change: Change, cx: &mut App) {
    if matches!(&change, Change::Values(_, pairs) if pairs.is_empty()) {
        return;
    }
    let values = matches!(change, Change::Values(..));
    let s = state(cx);
    s.stored.apply(&change);
    s.pending.push(change);
    if !values {
        flush(cx);
    } else if !s.timer {
        s.timer = true;
        cx.spawn(async move |cx| {
            cx.background_executor().timer(VALUES_DELAY).await;
            cx.update(|cx| {
                state(cx).timer = false;
                flush(cx);
            });
        })
        .detach();
    }
}

/// Writes the pending changes, one write at a time: the file is read again
/// and the changes replayed on it, so another writer's columns stay. A
/// failed read skips the write rather than replace the file with a guess.
fn flush(cx: &mut App) {
    let s = state(cx);
    if s.writing || s.pending.is_empty() {
        return;
    }
    s.writing = true;
    let changes = std::mem::take(&mut s.pending);
    let ours: Vec<String> = s.stored.columns.iter().map(|c| c.id.clone()).collect();
    let keys = AppState::get(cx).plugin_keys.clone();
    let work = crate::ui::mutations::tracked(
        async move {
            let text = keys.storage(PLUGIN_ID).await?;
            let mut file = Stored::parse(&text);
            let moves = file.replay(&changes, &ours);
            keys.merge_storage(
                PLUGIN_ID,
                explorer_platform::config_merge::ConfigChanges {
                    set: file.document(),
                    seed: Some(serde_json::Map::new()),
                    ..Default::default()
                },
            )
            .await
            .map(|()| moves)
        },
        cx,
    );
    cx.spawn(async move |cx| {
        let moves = work
            .await
            .inspect_err(|e| log::warn!("[ai-columns] could not save: {e}"))
            .unwrap_or_default();
        cx.update(|cx| {
            // Ours moved off an id the other shell took: its jobs and
            // contributions follow.
            for (from, to) in &moves {
                forget(Some(from), None, cx);
                state(cx).stored.rename(from, to);
            }
            if !moves.is_empty() {
                rules::follow(&mut state(cx).pending, &moves);
                sync(cx);
            }
            state(cx).writing = false;
            if !state(cx).timer {
                flush(cx);
            }
        });
    })
    .detach();
}

// ── The describe dialog ──────────────────────────────────────────────────

/// `AiColumnDialog.svelte`: the user describes the property in words.
pub struct AiColumnView {
    description: Entity<InputState>,
    focus: FocusHandle,
    _subs: Vec<Subscription>,
}

impl EventEmitter<DialogEvent> for AiColumnView {}

impl Focusable for AiColumnView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

const NOTE: &str = "A folder agent answers for every file of the folder in one job, reading only the files it needs (read-only). Answers are kept until a file changes; refresh the folder from this menu to ask again.";

impl AiColumnView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let description = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("e.g. \"invoice date\" or \"is this an invoice?\"")
        });
        let subs = vec![
            cx.subscribe_in(&description, window, |this, _, ev, w, cx| match ev {
                InputEvent::PressEnter { .. } => this.submit(w, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            }),
        ];
        description.update(cx, |d, cx| d.focus(window, cx));
        Self {
            description,
            focus: cx.focus_handle(),
            _subs: subs,
        }
    }

    fn text(&self, cx: &App) -> String {
        self.description.read(cx).value().to_string()
    }

    fn ready(&self, cx: &App) -> bool {
        !rules::normalize_description(&self.text(cx)).is_empty()
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ready(cx) {
            return;
        }
        let text = self.text(cx);
        add(&text, window, cx);
        cx.emit(DialogEvent::Close);
    }

    fn key_down(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if e.keystroke.key == "escape" {
            cx.emit(DialogEvent::Close);
            cx.stop_propagation();
        }
    }
}

impl Render for AiColumnView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = Tokens::get(cx);
        let ready = self.ready(cx);
        let accent = tk.t.status_text.accent;
        // `.plugin-dialog .btn`: 8px 20px, 13px medium.
        let btn = |id: &'static str, label: &'static str| {
            text_button(id, label, &tk)
                .test_support()
                .px(tk.px(20.))
                .py(tk.px(8.))
        };
        backdrop("ai-column-backdrop", cx, |_: &mut Self, cx| {
            cx.emit(DialogEvent::Close)
        })
        .child(crate::ui::motion::reveal(
            card("ai-column-dialog", 440., crate::ui::modal::Card::Panel, &tk)
                .test_support()
                .track_focus(&self.focus)
                .capture_key_down(cx.listener(Self::key_down))
                .child(
                    // `.dialog-header`: 16px 20px over a divider.
                    div()
                        .id("ai-column-header")
                        .test_support()
                        .flex()
                        .items_center()
                        .justify_between()
                        .px(tk.px(20.))
                        .py(tk.px(16.))
                        .border_b_1()
                        .border_color(tk.c(|t| t.divider))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(tk.px(8.))
                                .child(crate::ui::icons::artwork_image(
                                    crate::ui::icons::glyph("ai-column", accent),
                                    f32::from(tk.px(20.)),
                                ))
                                .child(
                                    div()
                                        .id("ai-column-title")
                                        .test_support()
                                        .text_size(tk.text_px(16.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(tk.c(|t| t.text_primary))
                                        .child("Add AI column".test_text("Add AI column")),
                                ),
                        )
                        .child(
                            close_button("ai-column-close", &tk, {
                                let me = cx.entity().downgrade();
                                move |_, _, cx| {
                                    me.update(cx, |_, cx| cx.emit(DialogEvent::Close)).ok();
                                }
                            })
                            .test_support(),
                        ),
                )
                .child(
                    // `.dialog-body`: 20px, a 16px column gap.
                    div()
                        .id("ai-column-body")
                        .test_support()
                        .p(tk.px(20.))
                        .flex()
                        .flex_col()
                        .gap(tk.px(16.))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(tk.px(6.))
                                .child({
                                    let label = "What should the column show for each file?";
                                    div()
                                        .id("ai-column-label")
                                        .test_support()
                                        .text_size(tk.text_px(13.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(tk.c(|t| t.text_secondary))
                                        .child(label.test_text(label))
                                })
                                .child(
                                    div()
                                        .id("ai-column-description")
                                        .test_support()
                                        .w_full()
                                        .child(
                                            TextField::new(
                                                "ai-column-description-input",
                                                Field::PluginPrompt,
                                                &self.description,
                                            )
                                            .w_full(),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .id("ai-column-note")
                                .test_support()
                                .text_size(tk.text_px(12.))
                                .line_height(relative(1.45))
                                .text_color(tk.c(|t| t.text_tertiary))
                                .child(NOTE.test_text(NOTE)),
                        )
                        .child(
                            div()
                                .id("ai-column-actions")
                                .test_support()
                                .flex()
                                .justify_end()
                                .gap(tk.px(8.))
                                .child(btn("ai-column-cancel", "Cancel").on_click(
                                    cx.listener(|_, _, _, cx| cx.emit(DialogEvent::Close)),
                                ))
                                .child(
                                    btn("ai-column-add", "Add")
                                        .border_color(tk.c(|t| t.accent))
                                        .bg(tk.c(|t| t.accent))
                                        .text_color(tk.c(|t| t.text_on_accent))
                                        .unavailable_over(!ready, 0.5, tk.t.background)
                                        .on_click(cx.listener(|this, _, w, cx| this.submit(w, cx))),
                                ),
                        ),
                ),
            "ai-column-reveal",
            tk.px(1.),
            crate::ui::motion::MODAL_CARD_QUICK,
        ))
    }
}
