//! The integrated terminal panel (`TerminalPanel.svelte`, #139): one shell
//! per window, docked under the panes. Hiding keeps the shell running; the
//! window's closing kills it (the platform registry's
//! `on_window_destroyed`, with this window as the owner).
//!
//! While the grid has focus the terminal owns the keyboard
//! (`domain::terminal_keys`): a keystroke interceptor, which runs before
//! GPUI's binding dispatch, sends every key to the shell except the core
//! navigation allowlist and the toggle chord.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use futures::StreamExt as _;
use gpui_kit::base::{HandleEdge, TestTextExt as _};
use gpui_kit::component::resize_handle;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::commands::CommandId;
use crate::domain::dock_resize::{self, DockKey, DockResize};
use crate::domain::keybindings::{self, Stroke};
use crate::domain::terminal_keys::{self, KeyAction, KeyPress, KeyRouter, Route};
use crate::domain::terminal_mouse::{self as mouse, MouseEvent as Reported, Tracking, Wheel};
use crate::domain::terminal_shell::{self, CwdFollow, InjectedCds};
use crate::domain::terminal_theme::{palette, TerminalPalette};
use crate::domain::trash_label::TRASH_HAS_NO_PATH;
use crate::model::terminal::{
    self as session, GridSize, PtyEvent, ScreenCell, SelectionKind, Span, TerminalSession,
};
use crate::ui::actions::Run;
use crate::ui::app_state::AppState;
use crate::ui::keyed;
use crate::ui::pane::{EntryDrag, TrashDrag};
use crate::ui::theme::{hsla, mono_font, Tokens};
use crate::ui::tooltip::TooltipExt as _;

/// `BASE_FONT_SIZE`, scaled by zoom.
const FONT_SIZE: f32 = 13.0;
/// How often a cd queued behind a busy command checks again.
const QUEUE_POLL: Duration = Duration::from_millis(500);

/// Drag payload of the top edge.
#[derive(Clone)]
pub struct TerminalResize;

struct ResizeGhost;

impl Render for ResizeGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

pub enum TerminalEvent {
    /// Hide the panel (its Hide button).
    Hide,
    /// The shell moved to this folder (OSC 7) and "Explorer Follows
    /// Terminal" is on.
    Navigate(String),
    /// A followed folder waits for the running command to end (the
    /// WebView's `notifyQueued` toast, once per wait).
    CdQueued,
}

/// `notifyQueued`'s message.
pub const CD_QUEUED: &str = "Terminal is running a command \u{2014} will follow when it finishes";

impl EventEmitter<TerminalEvent> for TerminalPanel {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Starting,
    Running,
    Exited,
}

pub struct TerminalPanel {
    focus: FocusHandle,
    /// The registry owner: this window.
    owner: String,
    session: TerminalSession,
    phase: Phase,
    /// The folder the current shell was started in.
    spawn_cwd: String,
    /// Each shell's id: late events of a replaced shell are dropped.
    events: Option<Task<()>>,
    router: KeyRouter,
    follow: CwdFollow,
    injected: InjectedCds,
    /// The explorer's current folder, as last reported.
    active: String,
    poll: Option<Task<()>>,
    /// Path insertions waiting for the shell's dialect (Alt+T on a cold
    /// open, #265).
    pending_inserts: Vec<Vec<String>>,
    /// The grid area's size as last painted (px), measured each frame.
    measured: Rc<Cell<(f32, f32)>>,
    /// The grid area's top-left corner as last painted (window px): where
    /// cell (0, 0) starts.
    origin: Rc<Cell<Point<Pixels>>>,
    /// A mouse selection is being dragged.
    selecting: bool,
    /// The button whose press went to the application (mouse tracking):
    /// its moves and release go there too.
    reporting: Option<mouse::Button>,
    /// The cell the application last heard of: moves report a new cell
    /// only (xterm.js `CoreMouseService`'s `_lastEvent`).
    reported_cell: Option<(usize, usize)>,
    /// The top edge's resize gesture (`domain::dock_resize`, the
    /// WebView's `useControlledSize`): a drag's draft, saved once it ends.
    resize: DockResize,
    /// The viewport when a resize began: a window resize ends it.
    resize_viewport: Option<Size<Pixels>>,
    /// The top edge's separator (`role="separator"`, a Tab stop): its
    /// arrows step the height.
    separator: FocusHandle,
    /// The pointer has rested on the handle for the delay.
    resize_hover: crate::ui::layout::DelayedHover,
    /// A PTY resize is running; another is due when it ends.
    resizing: bool,
    resize_again: bool,
    _intercept: Subscription,
    _window_closed: Subscription,
}

/// A registry owner label unique in this process: the platform's registry
/// is process-wide, so two windows (or two test apps, whose window ids both
/// start at 1) must never share one, or closing one would kill the other's
/// shell.
fn owner_label(window: &Window) -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!(
        "gpui-window-{}-{n}",
        window.window_handle().window_id().as_u64()
    )
}

impl TerminalPanel {
    pub fn new(cwd: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        // xterm's textarea, after the panel's controls, is a Tab stop.
        let focus = cx.focus_handle().tab_stop(true);
        let handle = window.window_handle();
        let this = cx.entity().downgrade();
        let intercept = cx.intercept_keystrokes(move |ev, window, cx| {
            if window.window_handle() != handle {
                return;
            }
            let Some(this) = this.upgrade() else {
                return;
            };
            if !this.read(cx).focus.is_focused(window) {
                return;
            }
            cx.stop_propagation();
            let keystroke = ev.keystroke.clone();
            this.update(cx, |t, cx| t.on_key(&keystroke, window, cx));
        });
        cx.on_focus_out(&focus, window, |this: &mut Self, _, _, _| {
            this.router.reset();
            this.report_focus(false);
        })
        .detach();
        cx.on_focus(&focus, window, |this: &mut Self, _, _| {
            this.report_focus(true)
        })
        .detach();
        let owner = owner_label(window);
        // The window's shells die with it, and with this panel.
        let window_id = window.window_handle().window_id();
        let window_closed = cx.on_window_closed({
            let owner = owner.clone();
            move |_, closed| {
                if closed == window_id {
                    explorer_platform::terminal::on_window_destroyed(&owner);
                }
            }
        });
        cx.on_release({
            let owner = owner.clone();
            move |_, _| explorer_platform::terminal::on_window_destroyed(&owner)
        })
        .detach();
        let mut panel = Self {
            focus,
            owner,
            session: TerminalSession::new(GridSize::clamped(80, 24)),
            phase: Phase::Starting,
            spawn_cwd: cwd.clone(),
            events: None,
            router: KeyRouter::default(),
            follow: CwdFollow::default(),
            injected: InjectedCds::default(),
            active: cwd.clone(),
            poll: None,
            pending_inserts: Vec::new(),
            measured: Rc::new(Cell::new((0., 0.))),
            origin: Rc::new(Cell::new(Point::default())),
            selecting: false,
            reporting: None,
            reported_cell: None,
            resize: DockResize::default(),
            resize_viewport: None,
            separator: cx.focus_handle().tab_stop(true),
            resize_hover: Default::default(),
            resizing: false,
            resize_again: false,
            _intercept: intercept,
            _window_closed: window_closed,
        };
        panel.start(cwd, cx);
        panel
    }

    /// Reserves a terminal id (so input typed meanwhile is held, #882) and
    /// spawns the shell in `cwd`.
    fn start(&mut self, cwd: String, cx: &mut Context<Self>) {
        let size = self.session.size();
        self.session = TerminalSession::new(size);
        self.phase = Phase::Starting;
        self.spawn_cwd = cwd.clone();
        self.follow.reset();
        self.injected.clear();
        self.poll = None;
        let id = match explorer_platform::terminal::terminal_reserve_id(&self.owner) {
            Ok(id) => id,
            Err(e) => {
                self.fail(&e.to_string());
                return;
            }
        };
        self.session.id = Some(id);
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<PtyEvent>();
        let spawn = session::spawn(self.owner.clone(), id, Some(cwd.clone()), size, tx);
        self.events = Some(cx.spawn(async move |this, cx| {
            let spawned = spawn.await;
            let ok = this
                .update(cx, |t, cx| t.spawned(id, spawned, &cwd, cx))
                .unwrap_or(false);
            if !ok {
                return;
            }
            while let Some(event) = rx.next().await {
                if this.update(cx, |t, cx| t.on_pty(id, event, cx)).is_err() {
                    return;
                }
            }
            this.update(cx, |t, cx| {
                if t.session.id == Some(id) {
                    t.session.close();
                    t.phase = Phase::Exited;
                    t.follow.reset();
                    t.poll = None;
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    fn fail(&mut self, message: &str) {
        self.session.apply(PtyEvent::Output(format!(
            "Could not start the shell: {message}\r\n"
        )));
        self.session.close();
        self.phase = Phase::Exited;
    }

    fn spawned(
        &mut self,
        id: u64,
        result: Result<terminal_shell::ShellProfile, String>,
        cwd: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.session.id != Some(id) {
            return false;
        }
        match result {
            Ok(profile) => {
                self.session.profile = profile;
                self.phase = Phase::Running;
                for paths in std::mem::take(&mut self.pending_inserts) {
                    self.insert_now(&paths);
                }
                // The explorer may have moved while the shell started (#1580).
                if AppState::get(cx).settings.terminal_follows_explorer {
                    let active = self.active.clone();
                    if self.follow.started(id, cwd, &active) {
                        self.sync(active, cx);
                    }
                }
            }
            Err(e) => self.fail(&e),
        }
        // A resize that landed while the shell started.
        self.push_size(cx);
        cx.notify();
        true
    }

    fn on_pty(&mut self, id: u64, event: PtyEvent, cx: &mut Context<Self>) {
        if self.session.id != Some(id) {
            return;
        }
        let cwd = match &event {
            PtyEvent::Cwd(path) => Some(path.clone()),
            _ => None,
        };
        let exited = matches!(event, PtyEvent::Exit(_));
        let reply = self.session.apply(event);
        if !reply.is_empty() {
            self.write_bytes(&reply);
        }
        if exited {
            self.phase = Phase::Exited;
        }
        if let Some(raw) = cwd {
            self.shell_moved(&raw, cx);
        }
        cx.notify();
    }

    /// OSC 7: our own cd's echo never navigates (#266); another move does
    /// when "Explorer Follows Terminal" is on.
    fn shell_moved(&mut self, raw: &str, cx: &mut Context<Self>) {
        let path = terminal_shell::from_shell_cwd(raw, &self.session.profile);
        if self.injected.consume(&path) {
            return;
        }
        if AppState::get(cx).settings.explorer_follows_terminal
            && !terminal_shell::same_directory(&path, &self.active)
        {
            cx.emit(TerminalEvent::Navigate(path));
        }
    }

    // ── Input ───────────────────────────────────────────────────────────

    fn write_bytes(&mut self, bytes: &[u8]) {
        let Some(id) = self.session.id else {
            return;
        };
        if self.session.closed() {
            return;
        }
        let seq = self.session.next_seq();
        let data = String::from_utf8_lossy(bytes).into_owned();
        // Enqueue only: the platform orders writes by `seq` (#709, #882).
        let _ = explorer_platform::terminal::terminal_write(&self.owner, id, seq, data);
    }

    /// Types `text` at the prompt, as typing would.
    pub fn type_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.user_input(text.as_bytes());
        cx.notify();
    }

    fn on_key(&mut self, keystroke: &Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        let m = keystroke.modifiers;
        let press = KeyPress {
            key: &keystroke.key,
            key_char: keystroke.key_char.as_deref(),
            ctrl: m.control,
            alt: m.alt,
            shift: m.shift,
            cmd: m.platform,
        };
        let overrides = &AppState::get(cx).store.keybindings;
        let toggles: Vec<(CommandId, Vec<Stroke>)> =
            [CommandId::OpenTerminal, CommandId::ToggleTerminal]
                .into_iter()
                .filter_map(|id| Some((id, keybindings::effective(overrides, id)?)))
                .flat_map(|(id, keys)| {
                    keybindings::variants(&keys)
                        .into_iter()
                        .map(move |k| (id, k))
                })
                .filter_map(|(id, keys)| Some((id, keybindings::parse(&keys)?)))
                .collect();
        // A command keeps its key here even where a user binding on the same
        // one takes it elsewhere.
        let core_bound = |id: CommandId, stroke: &Stroke| {
            let bound = keybindings::bindings(overrides).into_iter();
            let own = bound
                .filter(|(bound, _)| *bound == id)
                .map(|(_, keys)| keys);
            (keybindings::effective(overrides, id).into_iter())
                .chain(own)
                .flat_map(|keys| keybindings::variants(&keys))
                .filter_map(|keys| keybindings::parse(&keys))
                .any(|steps| steps.len() == 1 && steps[0] == *stroke)
        };
        match self.router.route(&press, core_bound, &toggles) {
            Route::Command(id) => window.dispatch_action(Box::new(Run::keys(id)), cx),
            Route::Swallow => {}
            Route::Terminal => {
                let mac = cfg!(target_os = "macos");
                let shortcuts = terminal_keys::effective_line_shortcuts(
                    &AppState::get(cx).settings.terminal_shortcuts,
                    mac,
                );
                let action = terminal_keys::key_action(
                    &press,
                    self.session.modes(),
                    mac,
                    terminal_keys::PLATFORM_META,
                    self.session.has_selection(),
                    &shortcuts,
                );
                match action {
                    KeyAction::Copy => {
                        // VS Code parity (#374): the user is copying
                        // terminal text, not interrupting the shell.
                        // A selection of blank cells copies its empty
                        // text (`getSelection`), as xterm.js does.
                        let text = self.session.selection_text().unwrap_or_default();
                        self.session.clear_selection();
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                    }
                    KeyAction::Paste => {
                        if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                            let bytes = terminal_keys::encode_paste(&text, self.session.modes());
                            self.user_input(&bytes);
                        }
                    }
                    KeyAction::ScrollPage(pages) => {
                        let page = i32::from(self.session.size().rows.saturating_sub(1)).max(1);
                        self.session.scroll(pages * page);
                    }
                    KeyAction::Write(bytes) => self.user_input(&bytes),
                    KeyAction::Nothing => {}
                }
                cx.notify();
            }
        }
    }

    /// DECSET 1004: an application that asked hears `ESC [ I` when the
    /// terminal gets the keyboard and `ESC [ O` when it loses it (xterm.js
    /// `CoreBrowserTerminal`'s textarea focus and blur).
    fn report_focus(&mut self, focused: bool) {
        if self.session.focus_reporting() {
            self.write_bytes(if focused { b"\x1b[I" } else { b"\x1b[O" });
        }
    }

    /// Typed or pasted input (xterm.js `onUserInput`): it clears the
    /// selection and returns the view to the live screen.
    fn user_input(&mut self, bytes: &[u8]) {
        self.session.clear_selection();
        self.session.scroll_to_bottom();
        self.write_bytes(bytes);
    }

    /// Alt+T or a drop (#265): the paths at the prompt, quoted for the
    /// spawned shell; held until its dialect is known, and with the shell
    /// exited until Restart starts the next one.
    pub fn insert_paths(&mut self, paths: Vec<String>, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        if self.phase != Phase::Running {
            self.pending_inserts.push(paths);
        } else {
            self.insert_now(&paths);
        }
        cx.notify();
    }

    fn insert_now(&mut self, paths: &[String]) {
        let text = terminal_shell::paths_insertion(paths, &self.session.profile);
        self.session.scroll_to_bottom();
        self.write_bytes(text.as_bytes());
    }

    // ── Terminal follows explorer (#149) ─────────────────────────────────

    /// The active pane now shows `path`.
    pub fn follow(&mut self, path: &str, cx: &mut Context<Self>) {
        if self.active == path {
            return;
        }
        self.active = path.to_string();
        if !AppState::get(cx).settings.terminal_follows_explorer {
            return;
        }
        let session = (self.phase == Phase::Running)
            .then_some(self.session.id)
            .flatten();
        if self.follow.follow(path, session) {
            self.sync(path.to_string(), cx);
        }
    }

    /// Asks the shell whether it is busy and where it is, then cds,
    /// queues or skips.
    fn sync(&mut self, target: String, cx: &mut Context<Self>) {
        let Some(id) = self.session.id else {
            return;
        };
        let status = crate::model::platform::spawn(explorer_platform::terminal::terminal_status(
            self.owner.clone(),
            id,
        ));
        cx.spawn(async move |this, cx| {
            let Ok(status) = status.await else {
                return; // the shell is gone
            };
            let (busy, cwd) = (status.busy, status.cwd);
            this.update(cx, |t, cx| {
                if t.session.id != Some(id) {
                    return;
                }
                let cwd = cwd.map(|c| terminal_shell::from_shell_cwd(&c, &t.session.profile));
                let active = t.active.clone();
                let waiting = t.follow.queued().is_some();
                if let Some(path) = t.follow.decide(&target, &active, cwd.as_deref(), busy) {
                    t.inject_cd(&path);
                }
                if t.follow.queued().is_some() && !waiting {
                    cx.emit(TerminalEvent::CdQueued);
                }
                if t.follow.queued().is_some() && t.poll.is_none() {
                    t.start_poll(id, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn start_poll(&mut self, id: u64, cx: &mut Context<Self>) {
        let owner = self.owner.clone();
        self.poll = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(QUEUE_POLL).await;
            let status = crate::model::platform::spawn(
                explorer_platform::terminal::terminal_status(owner.clone(), id),
            )
            .await;
            let done = this
                .update(cx, |t, _| {
                    let Ok(status) = &status else {
                        t.follow.reset();
                        return true;
                    };
                    let (busy, cwd) = (status.busy, status.cwd.clone());
                    let cwd = cwd.map(|c| terminal_shell::from_shell_cwd(&c, &t.session.profile));
                    let active = t.active.clone();
                    if let Some(path) = t.follow.poll(&active, cwd.as_deref(), busy) {
                        t.inject_cd(&path);
                    }
                    t.follow.queued().is_none()
                })
                .unwrap_or(true);
            if done {
                this.update(cx, |t, _| t.poll = None).ok();
                return;
            }
        }));
    }

    fn inject_cd(&mut self, path: &str) {
        let Some(line) = terminal_shell::cd_sync_sequence(path, &self.session.profile) else {
            return;
        };
        self.injected.add(path);
        self.write_bytes(line.as_bytes());
    }

    // ── Size ────────────────────────────────────────────────────────────

    /// One cell's (width, height) in window pixels at the current zoom.
    pub fn cell_size(window: &mut Window, cx: &App) -> (f32, f32) {
        let tk = Tokens::get(cx);
        let size = tk.px(FONT_SIZE);
        let ts = window.text_system();
        let id = ts.resolve_font(&font(mono_font(cx)));
        let width = ts
            .em_advance(id, size)
            .map(f32::from)
            .unwrap_or(f32::from(size) * 0.6)
            .max(1.0);
        (width, (f32::from(size) * 1.2).round().max(1.0))
    }

    /// Resizes the grid to the painted area and tells the PTY.
    fn fit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (w, h) = self.measured.get();
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let (cw, ch) = Self::cell_size(window, cx);
        let size = GridSize::clamped(
            (w / cw).floor().min(f32::from(u16::MAX)) as u16,
            (h / ch).floor().min(f32::from(u16::MAX)) as u16,
        );
        if self.session.resize(size) {
            self.push_size(cx);
        }
    }

    /// Tells the PTY the grid's size. One resize is in flight at a time and
    /// the newest size follows it, so two resizes from a drag can never
    /// land out of order and leave the PTY a step behind the grid.
    fn push_size(&mut self, cx: &mut Context<Self>) {
        let (Some(id), Phase::Running) = (self.session.id, self.phase) else {
            return;
        };
        if self.resizing {
            self.resize_again = true;
            return;
        }
        self.resizing = true;
        let size = self.session.size();
        let resize = crate::model::platform::spawn(explorer_platform::terminal::terminal_resize(
            self.owner.clone(),
            id,
            size.cols,
            size.rows,
        ));
        cx.spawn(async move |this, cx| {
            // A lost resize is corrected by the next one (#929).
            let _ = resize.await;
            this.update(cx, |t, cx| {
                t.resizing = false;
                // The newest size of whichever shell runs now.
                if std::mem::take(&mut t.resize_again) {
                    t.push_size(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Ends a resize gesture, saving its moved draft: the release, a
    /// window blur or resize, a zoom change, hiding the panel or turning
    /// the terminal off (`useControlledSize`'s `cancel`).
    pub fn end_resize(&mut self, cx: &mut Context<Self>) {
        let source = dock_resize::terminal_source(&AppState::get(cx).settings);
        self.resize_viewport = None;
        let active = self.resize.is_resizing(&source);
        if let Some(commit) = self.resize.end(&source) {
            AppState::update_settings(cx, |s| commit.target.write(s, commit.value));
        }
        if active {
            cx.notify();
        }
    }

    /// The window was resized: a gesture's coordinates no longer hold.
    pub fn viewport_changed(&mut self, viewport: Size<Pixels>, cx: &mut Context<Self>) {
        if self
            .resize_viewport
            .is_some_and(|started| started != viewport)
        {
            self.end_resize(cx);
        }
    }

    /// A resize gesture owns the panel (`.terminal-panel.resizing`).
    pub fn is_resizing(&self, cx: &App) -> bool {
        self.resize
            .is_resizing(&dock_resize::terminal_source(&AppState::get(cx).settings))
    }

    /// The panel's height in design pixels: a live draft, else the saved
    /// one.
    pub fn height(&self, cx: &App) -> f32 {
        self.resize
            .value(&dock_resize::terminal_source(&AppState::get(cx).settings))
    }

    /// Gives the keyboard to the top edge's separator (the WebView's Tab
    /// stop), where Up/Down step 10px and Home/End jump to the bounds.
    pub fn focus_separator(&self, window: &mut Window, cx: &mut App) {
        self.separator.focus(window, cx);
    }

    fn separator_key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let m = &e.keystroke.modifiers;
        if m.control || m.alt || m.platform {
            return;
        }
        let Some(key) = DockKey::from_key(&e.keystroke.key) else {
            return;
        };
        let source = dock_resize::terminal_source(&AppState::get(cx).settings);
        let Some(commits) = self.resize.key(key, &source) else {
            return;
        };
        self.resize_viewport = None;
        for commit in commits {
            AppState::update_settings(cx, |s| commit.target.write(s, commit.value));
        }
        cx.stop_propagation();
        cx.notify();
    }

    // ── Selection (RM-1) ────────────────────────────────────────────────

    /// The screen cell under `position` (window px), clamped to the grid.
    fn cell_at(&self, position: Point<Pixels>, window: &mut Window, cx: &App) -> ScreenCell {
        let (cw, ch) = Self::cell_size(window, cx);
        let origin = self.origin.get();
        let x = (f32::from(position.x - origin.x) / cw).max(0.0);
        let y = (f32::from(position.y - origin.y) / ch).max(0.0);
        ScreenCell {
            row: y.floor() as usize,
            col: x.floor() as usize,
            right_half: x.fract() >= 0.5,
        }
    }

    /// The screen cell under `position` for a mouse report: 0-based and
    /// clamped to the grid (xterm.js `getMouseReportCoords`).
    fn report_cell(
        &self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &App,
    ) -> (usize, usize) {
        let cell = self.cell_at(position, window, cx);
        let size = self.session.size();
        (
            cell.col.min(usize::from(size.cols).saturating_sub(1)),
            cell.row.min(usize::from(size.rows).saturating_sub(1)),
        )
    }

    /// Sends `event` at `position` to the application, if its tracking mode
    /// reports it.
    fn report(
        &mut self,
        event: Reported,
        position: Point<Pixels>,
        modifiers: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (col, row) = self.report_cell(position, window, cx);
        let modes = self.session.mouse_modes();
        if let Some(bytes) = mouse::report(&modes, event, mouse_mods(modifiers), col, row) {
            self.reported_cell = Some((col, row));
            self.user_input(&bytes);
            cx.notify();
        }
    }

    /// A press the application takes (mouse tracking, no selection forced):
    /// reported, no selection (xterm.js `bindMouse`'s `mousedown`).
    fn app_press(
        &mut self,
        e: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(button) = mouse_button(e.button) else {
            return false;
        };
        let mac = cfg!(target_os = "macos");
        if !mouse::app_takes_pointer(&self.session.mouse_modes(), mouse_mods(e.modifiers), mac) {
            return false;
        }
        self.focus.focus(window, cx);
        cx.stop_propagation();
        self.selecting = false;
        self.reporting = Some(button);
        self.report(Reported::Press(button), e.position, e.modifiers, window, cx);
        true
    }

    fn press(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.app_press(e, window, cx) {
            return;
        }
        self.focus.focus(window, cx);
        cx.stop_propagation();
        let kind = match e.click_count {
            0 | 1 => SelectionKind::Cells,
            2 => SelectionKind::Words,
            _ => SelectionKind::Lines,
        };
        let cell = self.cell_at(e.position, window, cx);
        self.session.start_selection(cell, kind);
        self.selecting = true;
        cx.notify();
    }

    /// A move while a reported button is held, anywhere in the window
    /// (xterm.js listens on the document): reported at the grid's nearest
    /// cell. A move without the button means its release was missed.
    fn held_move(&mut self, e: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(button) = self.reporting else {
            return;
        };
        if e.pressed_button.and_then(mouse_button) != Some(button) {
            self.reporting = None;
            return;
        }
        if self.reported_cell != Some(self.report_cell(e.position, window, cx)) {
            self.report(
                Reported::Move(Some(button)),
                e.position,
                e.modifiers,
                window,
                cx,
            );
        }
    }

    fn pointer_moved(&mut self, e: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.reporting.is_some() {
            // The window-wide listener has it (`held_move`).
            return;
        }
        let tracking = self.session.mouse_modes().tracking;
        if tracking == Tracking::Motion && !self.selecting {
            if self.reported_cell != Some(self.report_cell(e.position, window, cx)) {
                self.report(Reported::Move(None), e.position, e.modifiers, window, cx);
            }
            return;
        }
        if !self.selecting {
            return;
        }
        if e.pressed_button != Some(MouseButton::Left) {
            // Its release was missed (outside the window).
            self.selecting = false;
            return;
        }
        let cell = self.cell_at(e.position, window, cx);
        self.session.extend_selection(cell);
        cx.notify();
    }

    fn release(&mut self, e: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        let reported = mouse_button(e.button).filter(|b| self.reporting == Some(*b));
        if let Some(button) = reported {
            self.reporting = None;
            self.report(
                Reported::Release(button),
                e.position,
                e.modifiers,
                window,
                cx,
            );
            return;
        }
        if e.button == MouseButton::Left {
            self.selecting = false;
        }
    }

    /// One wheel event: reported, arrow keys in the alternate screen, or
    /// the scrollback (`domain::terminal_mouse::wheel`).
    fn wheel(&mut self, e: &ScrollEvent, line_h: f32, window: &mut Window, cx: &mut Context<Self>) {
        let dy = f32::from(e.delta.pixel_delta(px(line_h)).y);
        let lines = (dy / line_h).round() as i32;
        let (col, row) = self.report_cell(e.position, window, cx);
        let modes = self.session.mouse_modes();
        match mouse::wheel(&modes, lines, mouse_mods(e.modifiers), col, row) {
            Wheel::Send(bytes) => self.user_input(&bytes),
            Wheel::Scroll(lines) => self.session.scroll(lines),
            Wheel::Nothing => return,
        }
        cx.notify();
    }

    /// The selected text, if any.
    pub fn selection_text(&self) -> Option<String> {
        self.session.selection_text()
    }

    // ── Drops (RM-4) ────────────────────────────────────────────────────

    /// Files dropped on the panel: their paths at the prompt, as Alt+T
    /// types them, and the keyboard to the shell (#265).
    fn dropped(
        &mut self,
        paths: &[std::path::PathBuf],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let paths: Vec<String> = paths
            .iter()
            .map(|p| crate::domain::wire::to_wire(p))
            .collect();
        self.insert_paths(paths, cx);
        self.focus.focus(window, cx);
    }

    // ── Queries (tests) ─────────────────────────────────────────────────

    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.focus.focus(window, cx);
    }

    /// The screen's text, one line per row.
    pub fn screen_text(&self) -> String {
        self.session.text()
    }

    pub fn terminal_id(&self) -> Option<u64> {
        self.session.id
    }

    pub fn owner(&self) -> &str {
        &self.owner
    }

    pub fn exited(&self) -> bool {
        self.phase == Phase::Exited
    }

    /// The output channel closed: every output of the shell was applied.
    pub fn output_closed(&self) -> bool {
        self.session.closed()
    }

    /// A cd waits behind a running command and is being polled for.
    pub fn cd_queued(&self) -> bool {
        self.poll.is_some()
    }

    pub fn grid_size(&self) -> GridSize {
        self.session.size()
    }

    /// The palette of the theme drawn now (a picker preview included),
    /// with the theme's own `--terminal-*` pins (#261, #1651).
    pub fn palette(cx: &App) -> TerminalPalette {
        let catalog = &AppState::get(cx).themes;
        let active = cx
            .try_global::<crate::ui::theme::ActiveTheme>()
            .map(|a| a.id.clone())
            .unwrap_or_default();
        let def = catalog.resolve(&active, false);
        palette(&Tokens::get(cx).t, |name| catalog.var_color(def, name))
    }

    fn restart(&mut self, cx: &mut Context<Self>) {
        let cwd = self.active.clone();
        self.start(cwd, cx);
        cx.notify();
    }

    /// One screen row: one styled text with a run per span (a full screen
    /// of single-cell runs stays one element per row). A wide character
    /// (CJK, emoji) is two blank cells in that text, carrying its colours,
    /// so every later column stays where the pointer's cell arithmetic
    /// (`cell_at`) finds it whatever the fallback glyph's advance; the
    /// character paints over them in a two-cell box.
    fn render_line(
        row: usize,
        spans: &[Span],
        palette: &TerminalPalette,
        family: &SharedString,
        cell_w: f32,
    ) -> Div {
        let line = Self::line_runs(spans, palette, family);
        let wide = line.wide.into_iter().map(|(col, text, glyph)| {
            div()
                .id(SharedString::from(format!("terminal-wide-{row}-{col}")))
                .test_support()
                .absolute()
                .top_0()
                .left(px(cell_w * f32::from(col)))
                .w(px(cell_w * 2.0))
                .child(StyledText::new(text).with_runs(vec![glyph]))
        });
        div()
            .relative()
            .child(
                div()
                    .flex_none()
                    .child(StyledText::new(line.text).with_runs(line.runs)),
            )
            .children(wide)
    }

    /// The text and runs [`Self::render_line`] paints for one row.
    fn line_runs(spans: &[Span], palette: &TerminalPalette, family: &SharedString) -> LineRuns {
        let mut line = LineRuns {
            text: String::new(),
            runs: Vec::with_capacity(spans.len()),
            wide: Vec::new(),
        };
        let mut col = 0u16;
        for span in spans {
            if span.wide {
                line.text.push_str("  ");
                line.runs.push(Self::span_run(span, 2, palette, family));
                let glyph = TextRun {
                    background_color: None,
                    ..Self::span_run(span, span.text.len(), palette, family)
                };
                line.wide.push((col, span.text.clone().into(), glyph));
            } else {
                line.text.push_str(&span.text);
                line.runs
                    .push(Self::span_run(span, span.text.len(), palette, family));
            }
            col += span.cols;
        }
        line
    }

    /// A span's colours and style for `len` bytes of text.
    fn span_run(
        span: &Span,
        len: usize,
        palette: &TerminalPalette,
        family: &SharedString,
    ) -> TextRun {
        let (mut fg, mut bg) = (
            span.fg.resolve(palette),
            span.bg.map(|b| b.resolve(palette)),
        );
        if span.cursor {
            bg = Some(palette.cursor);
            fg = palette.background;
        } else if span.selected {
            // xterm.js paints its translucent selection over the cell.
            bg = Some(palette.selection.over(bg.unwrap_or(palette.background)));
        }
        let mut f = font(family.clone());
        f.features = crate::ui::theme::no_ligatures();
        if span.bold {
            f.weight = FontWeight::BOLD;
        }
        if span.italic {
            f.style = FontStyle::Italic;
        }
        TextRun {
            len,
            font: f,
            color: hsla(fg),
            background_color: bg.map(hsla),
            underline: span.underline.then(|| UnderlineStyle {
                thickness: px(1.),
                color: Some(hsla(fg)),
                wavy: false,
            }),
            strikethrough: span.strikeout.then(|| StrikethroughStyle {
                thickness: px(1.),
                color: Some(hsla(fg)),
            }),
        }
    }
}

/// One row's text and runs, and each wide character's own run at its
/// column (drawn over its two blank cells).
struct LineRuns {
    text: String,
    runs: Vec<TextRun>,
    wide: Vec<(u16, SharedString, TextRun)>,
}

/// A button the terminal reports (xterm.js reports the first three).
fn mouse_button(button: MouseButton) -> Option<mouse::Button> {
    match button {
        MouseButton::Left => Some(mouse::Button::Left),
        MouseButton::Middle => Some(mouse::Button::Middle),
        MouseButton::Right => Some(mouse::Button::Right),
        _ => None,
    }
}

fn mouse_mods(m: Modifiers) -> mouse::Mods {
    mouse::Mods {
        shift: m.shift,
        alt: m.alt,
        ctrl: m.control,
    }
}

impl Focusable for TerminalPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for TerminalPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.fit(window, cx);
        let tk = Tokens::get(cx);
        let palette = Self::palette(cx);
        let family = mono_font(cx);
        let (cell_w, line_h) = Self::cell_size(window, cx);
        let height = self.height(cx);
        let scale = tk.scale;
        // The layout's terminal box (`ui::layout`): the island's outline
        // is drawn round this panel and counts in its height (CSS
        // `border-box`); its fill rounds to the island's inner corners
        // (GPUI cannot clip it to them); its own top rule, unless the
        // layout's outline replaces it.
        let lt = crate::ui::layout::tokens(window, cx);
        let island = lt.terminal.counter_zoomed(scale);
        let outline = crate::ui::layout::len(&tk, island.border.map_or(0.0, |b| b.width));
        let inner = (crate::ui::layout::len(&tk, island.radius) - outline).max(px(0.0));
        let rule = lt.terminal_rule;
        let lines = self.session.lines();
        let measured = self.measured.clone();
        let origin = self.origin.clone();
        let grid = div()
            .id("terminal-grid")
            .test_support()
            .key_context("Terminal")
            .track_focus(&self.focus)
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .px(tk.px(8.))
            .pt(tk.px(4.))
            .cursor_text()
            .font_family(family.clone())
            .text_size(tk.text_px(FONT_SIZE))
            // xterm.js draws its own grid (`letterSpacing: 0`): the page's
            // tracking does not reach it.
            .letter_spacing(px(0.))
            .line_height(px(line_h))
            .text_color(hsla(palette.foreground))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|this, e, w, cx| {
                    this.app_press(e, w, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, e, w, cx| {
                    this.app_press(e, w, cx);
                }),
            )
            .on_mouse_move(cx.listener(Self::pointer_moved))
            .on_scroll(cx.listener(move |this, e: &ScrollEvent, w, cx| {
                this.wheel(e, line_h, w, cx);
            }))
            // Every release, and while a reported button is held its moves,
            // wherever the pointer goes (xterm.js adds document listeners
            // on the press). Listening every frame, not from the frame
            // after the press, keeps the moves that arrive before it.
            .child({
                let this = cx.entity().downgrade();
                canvas(
                    |_, _, _| {},
                    move |_, _, window, _| {
                        let moved = this.clone();
                        window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                            if phase == DispatchPhase::Capture {
                                moved.update(cx, |t, cx| t.held_move(e, window, cx)).ok();
                            }
                        });
                        let released = this.clone();
                        window.on_mouse_event(move |e: &MouseUpEvent, phase, window, cx| {
                            if phase == DispatchPhase::Capture {
                                released.update(cx, |t, cx| t.release(e, window, cx)).ok();
                            }
                        });
                    },
                )
                .absolute()
                .size_0()
            })
            .child(
                canvas(
                    move |bounds, window, _| {
                        origin.set(bounds.origin);
                        let size = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                        if measured.replace(size) != size {
                            crate::ui::redraw_after_frame(window);
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top(tk.px(4.))
                .left(tk.px(8.))
                .right(tk.px(8.))
                .bottom_0(),
            )
            .children(lines.iter().enumerate().map(|(i, spans)| {
                let text: String = spans.iter().map(|s| s.text.as_str()).collect();
                div()
                    .id(("terminal-line", i))
                    .test_support()
                    .h(px(line_h))
                    .whitespace_nowrap()
                    .child(Self::render_line(i, spans, &palette, &family, cell_w))
                    .test_text(text.trim_end().to_string())
            }));
        let hide = div()
            .id("terminal-hide")
            .test_support()
            .flex()
            .items_center()
            .justify_center()
            .w(tk.px(24.))
            .h(tk.px(22.))
            .rounded(tk.radius(4.))
            .cursor_pointer()
            .text_color(tk.c(|t| t.text_secondary))
            .hover(|s| s.bg(tk.c(|t| t.hover)))
            .gtk_tooltip("Hide terminal")
            .relative()
            .child(crate::ui::icons::artwork_image(
                crate::ui::icons::glyph("terminal-hide", tk.t.text_secondary),
                f32::from(tk.px(14.)),
            ));
        // `.action-btn` is a `<button>`.
        let stop = |id: &'static str, radius: f32| keyed::Stop {
            id: id.into(),
            radius: tk.px(radius),
            keys: keyed::Keys::Button,
            click: true,
        };
        let hide = keyed::control(
            hide,
            stop("terminal-hide", 4.),
            keyed::press(cx, |_, _, cx| cx.emit(TerminalEvent::Hide)),
            &tk,
            window,
            cx,
        );
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .px(tk.px(8.))
            .py(tk.px(2.))
            .border_b_1()
            .border_color(tk.c(|t| t.divider))
            .child(
                crate::ui::icons::artwork_image(
                    crate::ui::icons::glyph("terminal", tk.t.text_secondary),
                    f32::from(tk.px(14.)),
                )
                .test_alt_text("Terminal"),
            )
            .child(hide);
        let exited = (self.phase == Phase::Exited).then(|| {
            let restart = div()
                .id("terminal-restart")
                .test_support()
                .relative()
                .px(tk.px(14.))
                .py(tk.px(4.))
                .rounded(tk.radius(4.))
                .border_1()
                .border_color(tk.c(|t| t.control_stroke))
                .bg(tk.c(|t| t.control_fill))
                .text_color(tk.c(|t| t.text_primary))
                .letter_spacing(crate::ui::theme::FORM_CONTROL_TRACKING)
                .cursor_pointer()
                .hover(|s| s.bg(tk.c(|t| t.control_fill_secondary)))
                .child("Restart".test_text("Restart"));
            let press = keyed::press(cx, |this, w, cx| {
                this.restart(cx);
                this.focus.focus(w, cx);
            });
            let restart = keyed::control(
                restart,
                stop("terminal-restart", 4.),
                press,
                &tk,
                window,
                cx,
            );
            div()
                .id("terminal-exited")
                .test_support()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .top(tk.px(27.))
                .flex()
                .items_center()
                .justify_center()
                .gap(tk.px(12.))
                .bg(tk.c(|t| t.background.mix_transparent(75.)))
                .text_color(tk.c(|t| t.text_secondary))
                .text_size(tk.text_px(13.))
                .child("Shell exited".test_text("Shell exited"))
                .child(restart)
        });
        let own_background = palette.background != tk.t.card.over(tk.t.background);
        // A frame's panel or an opening's glass shows through it.
        let see_through = lt.frame.is_some() || lt.cutout.is_some();
        let drop_fill = hsla(tk.t.accent.mix_transparent(8.0).over(palette.background));
        let accent = tk.c(|t| t.accent);
        div()
            .id("terminal-panel")
            .test_support()
            .relative()
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .h((tk.px(height) - outline * 2.0).max(px(0.0)))
            // Framed, the terminal sits on the window's one surface, unless
            // the theme gives its terminal a colour of its own.
            .when(!see_through || own_background, |d| {
                d.bg(hsla(palette.background))
            })
            .rounded(inner)
            .when_some(rule, |d, rule| d.border_t_1().border_color(hsla(rule)))
            // The separator's Tab stop, ahead of the header's as the
            // page's handle is; the handle itself is drawn last, over the
            // panel's edge.
            .child(
                div()
                    .id("terminal-resize-stop")
                    .absolute()
                    .size_0()
                    .track_focus(&self.separator)
                    .on_key_down(cx.listener(Self::separator_key)),
            )
            .child(header)
            .child(grid)
            .children(exited)
            // Drop target (#265): files dropped here are typed at the
            // prompt. The outline (`box-shadow: inset 0 0 0 1px accent`)
            // is an overlay, so the feedback never moves the grid.
            .drag_over::<EntryDrag>(move |s, _, _, _| s.bg(drop_fill))
            .drag_over::<ExternalPaths>(move |s, _, _, _| s.bg(drop_fill))
            .on_drop(cx.listener(|this, d: &EntryDrag, window, cx| {
                cx.stop_propagation();
                crate::ui::mutations::drag_ended(cx);
                this.dropped(d.paths(), window, cx);
            }))
            .on_drop(cx.listener(|this, p: &ExternalPaths, window, cx| {
                cx.stop_propagation();
                this.dropped(p.paths(), window, cx);
            }))
            .on_drop(cx.listener(|_, _: &TrashDrag, window, cx| {
                cx.stop_propagation();
                crate::ui::mutations::trash_refused(TRASH_HAS_NO_PATH, window, cx);
            }))
            .child(
                div()
                    .id("terminal-drop-outline")
                    .test_support()
                    .absolute()
                    .inset_0()
                    .rounded(inner)
                    .border_1()
                    .border_color(transparent_black())
                    .drag_over::<EntryDrag>(move |s, _, _, _| s.border_color(accent))
                    .drag_over::<ExternalPaths>(move |s, _, _, _| s.border_color(accent)),
            )
            .child(
                resize_handle::<TerminalResize, ResizeGhost>("terminal-resize", Axis::Vertical)
                    .inside(HandleEdge::Leading)
                    .with_appearance(crate::ui::layout::edge_handle(
                        &lt.resize,
                        &tk,
                        crate::ui::pane::FocusRing::focus_visible(&self.separator, window, cx),
                        self.resize_hover.lit(),
                    ))
                    .on_hover(cx.listener(|this, over: &bool, _, cx| {
                        this.resize_hover.set(*over, |p| &mut p.resize_hover, cx)
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                            // The separator's own press leaves the keyboard
                            // where it was (`startResize` prevents the
                            // pointerdown's default).
                            cx.stop_propagation();
                            window.prevent_default();
                            if e.click_count > 1 {
                                return;
                            }
                            let source = dock_resize::terminal_source(&AppState::get(cx).settings);
                            this.resize_viewport = Some(window.viewport_size());
                            if let Some(commit) =
                                this.resize
                                    .start(f32::from(e.position.y), scale, None, &source)
                            {
                                AppState::update_settings(cx, |s| {
                                    commit.target.write(s, commit.value)
                                });
                            }
                            cx.notify();
                        }),
                    )
                    .on_drag(TerminalResize, |_, _, _, cx| cx.new(|_| ResizeGhost)),
            )
            .on_drag_move::<TerminalResize>(cx.listener(
                move |this, e: &DragMoveEvent<TerminalResize>, _, cx| {
                    // The button is no longer held: its release was missed,
                    // so the drag ends here.
                    if e.event.pressed_button != Some(MouseButton::Left) {
                        this.end_resize(cx);
                        return;
                    }
                    let source = dock_resize::terminal_source(&AppState::get(cx).settings);
                    this.resize.drag(f32::from(e.event.position.y), &source);
                    cx.notify();
                },
            ))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| this.end_resize(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| this.end_resize(cx)),
            )
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::SharedString;

    use super::{Span, TerminalPanel};
    use crate::model::terminal::CellColor;

    fn span(text: &str) -> Span {
        Span {
            text: text.into(),
            fg: CellColor::Foreground,
            bg: None,
            bold: false,
            italic: false,
            underline: false,
            strikeout: false,
            cursor: false,
            selected: false,
            cols: text.chars().count() as u16,
            wide: false,
        }
    }

    /// TM review: every run the terminal paints, plain or styled, under the
    /// cursor or selected, turns standard and contextual ligatures off, so
    /// `fi`, `ffi` or `->` keep one cell per character (xterm.js draws no
    /// ligatures by default). The test text system cannot shape ligatures,
    /// so the run's features are the contract.
    #[test]
    fn every_terminal_run_turns_ligatures_off() {
        let palette =
            crate::domain::terminal_theme::palette(&crate::domain::theme::tokens(true), |_| None);
        let family = SharedString::from("Nimbus Mono PS");
        let styled = [
            span("office -> fi"),
            Span {
                bold: true,
                ..span("ffi")
            },
            Span {
                italic: true,
                ..span("fl")
            },
            Span {
                underline: true,
                strikeout: true,
                ..span("=>")
            },
            Span {
                cursor: true,
                ..span("f")
            },
            Span {
                selected: true,
                bg: Some(CellColor::Indexed(4)),
                ..span("fi")
            },
            Span {
                wide: true,
                cols: 2,
                ..span("中")
            },
        ];
        // The runs the row is painted with: one per span, and the wide
        // character's own.
        let line = TerminalPanel::line_runs(&styled, &palette, &family);
        assert_eq!(line.runs.len(), styled.len());
        assert_eq!(line.wide.len(), 1);
        let wide = line.wide.iter().map(|(_, _, run)| run);
        for (i, run) in line.runs.iter().chain(wide).enumerate() {
            let features = run.font.features.tag_value_list();
            for tag in ["liga", "calt"] {
                assert!(
                    features.iter().any(|(t, v)| t == tag && *v == 0),
                    "{tag} is not off for run {i}: {features:?}"
                );
            }
            assert_eq!(run.font.family, family, "run {i}");
        }
    }
}
