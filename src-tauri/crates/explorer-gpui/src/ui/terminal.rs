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
use crate::domain::keybindings::{self, Stroke};
use crate::domain::settings::clamp_terminal_height;
use crate::domain::terminal_keys::{self, KeyPress, KeyRouter, Route, Special};
use crate::domain::terminal_shell::{self, CwdFollow, InjectedCds};
use crate::domain::terminal_theme::{palette, TerminalPalette};
use crate::model::terminal::{self as session, GridSize, PtyEvent, Span, TerminalSession};
use crate::ui::actions::Run;
use crate::ui::app_state::AppState;
use crate::ui::theme::{hsla, mono_font, Tokens};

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
}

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
    /// The height being dragged, until release.
    draft: Option<f32>,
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
        let focus = cx.focus_handle();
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
            this.router.reset()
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
            draft: None,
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
        self.session.scroll_to_bottom();
        self.write_bytes(text.as_bytes());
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
                .filter_map(|id| {
                    let keys = keybindings::effective(overrides, id)?;
                    Some((id, keybindings::parse(&keys)?))
                })
                .collect();
        let core_bound = |id: CommandId, stroke: &Stroke| {
            keybindings::bindings(overrides)
                .into_iter()
                .filter(|(bound, _)| *bound == id)
                .filter_map(|(_, keys)| keybindings::parse(&keys))
                .any(|steps| steps.len() == 1 && steps[0] == *stroke)
        };
        match self.router.route(&press, core_bound, &toggles) {
            Route::Command(id) => window.dispatch_action(Box::new(Run(id)), cx),
            Route::Swallow => {}
            Route::Terminal => {
                let mac = cfg!(target_os = "macos");
                if terminal_keys::special(&press, mac) == Some(Special::Paste) {
                    if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                        let bytes = terminal_keys::encode_paste(&text, self.session.modes());
                        self.session.scroll_to_bottom();
                        self.write_bytes(&bytes);
                    }
                } else if let Some(bytes) = terminal_keys::encode(&press, self.session.modes(), mac)
                {
                    self.session.scroll_to_bottom();
                    self.write_bytes(&bytes);
                }
                cx.notify();
            }
        }
    }

    /// Alt+T (#265): the selected paths at the prompt, quoted for the
    /// spawned shell; held until its dialect is known.
    pub fn insert_paths(&mut self, paths: Vec<String>, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        if self.phase == Phase::Starting {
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
            let (busy, cwd) = status_fields(&status);
            this.update(cx, |t, cx| {
                if t.session.id != Some(id) {
                    return;
                }
                let cwd = cwd.map(|c| terminal_shell::from_shell_cwd(&c, &t.session.profile));
                let active = t.active.clone();
                if let Some(path) = t.follow.decide(&target, &active, cwd.as_deref(), busy) {
                    t.inject_cd(&path);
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
                    let (busy, cwd) = status_fields(status);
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

    fn cell_size(window: &mut Window, cx: &App) -> (f32, f32) {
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

    fn commit_height(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(h) = self.draft.take() {
            AppState::update_settings(cx, |s| s.terminal_panel_height = clamp_terminal_height(h));
            cx.notify();
        }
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

    fn render_line(spans: &[Span], palette: &TerminalPalette, family: &SharedString) -> StyledText {
        let mut text = String::new();
        let mut runs = Vec::with_capacity(spans.len());
        for span in spans {
            let (mut fg, mut bg) = (
                span.fg.resolve(palette),
                span.bg.map(|b| b.resolve(palette)),
            );
            if span.cursor {
                bg = Some(palette.cursor);
                fg = palette.background;
            }
            let mut f = font(family.clone());
            if span.bold {
                f.weight = FontWeight::BOLD;
            }
            if span.italic {
                f.style = FontStyle::Italic;
            }
            text.push_str(&span.text);
            runs.push(TextRun {
                len: span.text.len(),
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
            });
        }
        StyledText::new(text).with_runs(runs)
    }
}

/// `TerminalStatus`'s fields through its wire form (they are private).
fn status_fields(status: &explorer_platform::terminal::TerminalStatus) -> (bool, Option<String>) {
    let wire = serde_json::to_value(status).unwrap_or_default();
    let busy = wire.get("busy").and_then(|b| b.as_bool()).unwrap_or(false);
    let cwd = wire.get("cwd").and_then(|c| c.as_str()).map(str::to_string);
    (busy, cwd)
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
        let (_, line_h) = Self::cell_size(window, cx);
        let height = self
            .draft
            .unwrap_or(AppState::get(cx).settings.terminal_panel_height);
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
            .text_size(tk.px(FONT_SIZE))
            .line_height(px(line_h))
            .text_color(hsla(palette.foreground))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, w, cx| {
                    this.focus.focus(w, cx);
                    cx.stop_propagation();
                }),
            )
            .on_scroll(cx.listener(move |this, e: &ScrollEvent, _, cx| {
                let dy = f32::from(e.delta.pixel_delta(px(line_h)).y);
                let lines = (dy / line_h).round() as i32;
                if lines != 0 {
                    this.session.scroll(lines);
                    cx.notify();
                }
            }))
            .child(
                canvas(
                    move |bounds, window, _| {
                        let size = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                        if measured.replace(size) != size {
                            window.refresh();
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
                    .h(px(line_h))
                    .whitespace_nowrap()
                    .child(Self::render_line(spans, &palette, &family))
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
            .rounded(tk.px(4.))
            .cursor_pointer()
            .text_color(tk.c(|t| t.text_secondary))
            .hover(|s| s.bg(tk.c(|t| t.hover)))
            .tooltip(|w, cx| {
                gpui_kit::component::tooltip::Tooltip::new("Hide terminal").build(w, cx)
            })
            .on_click(cx.listener(|_, _, _, cx| cx.emit(TerminalEvent::Hide)))
            .child(crate::ui::icons::artwork_image(
                crate::ui::icons::glyph("terminal-hide", tk.t.text_secondary),
                f32::from(tk.px(14.)),
            ));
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
                .text_size(tk.px(13.))
                .child("Shell exited".test_text("Shell exited"))
                .child(
                    div()
                        .id("terminal-restart")
                        .test_support()
                        .px(tk.px(14.))
                        .py(tk.px(4.))
                        .rounded(tk.px(4.))
                        .border_1()
                        .border_color(tk.c(|t| t.control_stroke))
                        .bg(tk.c(|t| t.control_fill))
                        .text_color(tk.c(|t| t.text_primary))
                        .cursor_pointer()
                        .hover(|s| s.bg(tk.c(|t| t.control_fill_secondary)))
                        .on_click(cx.listener(|this, _, w, cx| {
                            this.restart(cx);
                            this.focus.focus(w, cx);
                        }))
                        .child("Restart".test_text("Restart")),
                )
        });
        div()
            .id("terminal-panel")
            .test_support()
            .relative()
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .h((tk.px(height) - outline * 2.0).max(px(0.0)))
            .bg(hsla(palette.background))
            .rounded(inner)
            .when_some(rule, |d, rule| d.border_t_1().border_color(hsla(rule)))
            .child(header)
            .child(grid)
            .children(exited)
            .child(
                resize_handle::<TerminalResize, ResizeGhost>("terminal-resize", Axis::Vertical)
                    .inside(HandleEdge::Leading)
                    .with_appearance(crate::ui::layout::edge_handle(&lt.resize, &tk))
                    .on_drag(TerminalResize, |_, _, _, cx| cx.new(|_| ResizeGhost)),
            )
            .on_drag_move::<TerminalResize>(cx.listener(
                move |this, e: &DragMoveEvent<TerminalResize>, _, cx| {
                    let h = f32::from(e.bounds.bottom() - e.event.position.y) / scale;
                    this.draft = Some(clamp_terminal_height(h));
                    cx.notify();
                },
            ))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::commit_height))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::commit_height))
    }
}
