//! The Keyboard Shortcuts editor (`KeybindingsDialog.svelte` +
//! `KeybindingsSettings.svelte`): every command with its effective chord,
//! grouped by category and searchable. Clicking a chord records a new one
//! (Chord records two steps); a conflict is reported and can be overridden;
//! Reset and Reset All restore defaults; Export and Import save and load the
//! overrides as JSON. A chord's second key times out after 1.5 s, and a
//! click outside the recording row or leaving the window cancels. Changes
//! persist and rebind keys at once. Rules are `domain/keybindings.rs`.

use std::collections::HashSet;

use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::commands::{display_shortcut, shortcut_label, spec, CommandId};
use crate::domain::keybindings::{
    self, assign, conflicted, conflicts, editor_groups, is_custom, recorded, reset, Captured,
    Conflict, EditorLine, Overrides, RecordMode, Recording,
};
use crate::domain::row_window::Rows;
use crate::ui::app_state::AppState;
use crate::ui::field::{Field, TextField, NORMAL_LINE};
use crate::ui::frac_rows;
use crate::ui::settings::{backdrop, close_button, dialog_title, DialogEvent, RADIUS_SM};
use crate::ui::theme::Tokens;

/// A recorded chord that collides with other bindings, awaiting Override.
#[derive(Debug, Clone)]
struct Pending {
    target: CommandId,
    mode: RecordMode,
    keys: String,
    conflicts: Vec<Conflict>,
}

pub struct KeybindingsView {
    focus: FocusHandle,
    scroll: ScrollHandle,
    search: Entity<InputState>,
    query: String,
    recording: Option<Recording>,
    pending: Option<Pending>,
    /// Captures keys while recording or a conflict is shown, ahead of every
    /// key binding (dropping it stops capturing).
    intercept: Option<Subscription>,
    /// Set while the recorder handles a keystroke. GPUI still delivers an
    /// intercepted key to key-down listeners, so the dialog's own Escape
    /// handling and the search field must skip it.
    consumed: bool,
    /// Cancels a chord whose second key does not come (dropping it stops
    /// the timer).
    deadline: Option<Task<()>>,
    /// "Chord recording timed out. Try again."
    recording_status: Option<String>,
    /// The last import's outcome (`.import-status`).
    import_status: Option<String>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<DialogEvent> for KeybindingsView {}

impl Focusable for KeybindingsView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

const CONTROLS_WIDTH: f32 = 280.;
/// `.keybindings-list { max-height: 400px }`.
const LIST_MAX: f32 = 400.;

fn overrides(cx: &App) -> Overrides {
    AppState::get(cx).store.keybindings.clone()
}

impl KeybindingsView {
    /// The field the user types the query in (tests read its placeholder).
    pub fn prompt_input(&self) -> &Entity<InputState> {
        &self.search
    }

    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search shortcuts..."));
        search.update(cx, |st, cx| st.focus(window, cx));
        let subs = vec![
            cx.subscribe_in(&search, window, |this, input, ev: &InputEvent, _, cx| {
                if let InputEvent::Change = ev {
                    this.query = input.read(cx).value().to_string();
                    cx.notify();
                }
            }),
            // Switching away mid-recording would otherwise keep swallowing
            // keys when the user comes back.
            cx.observe_window_activation(window, |this, window, cx| {
                if !window.is_window_active() {
                    this.cancel(cx);
                }
            }),
        ];
        Self {
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            search,
            query: String::new(),
            recording: None,
            pending: None,
            intercept: None,
            consumed: false,
            deadline: None,
            recording_status: None,
            import_status: None,
            _subs: subs,
        }
    }

    pub fn set_query(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.search
            .update(cx, |st, cx| st.set_value(query.to_string(), window, cx));
        self.query = query.to_string();
        cx.notify();
    }

    /// The search field's text.
    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn is_recording(&self) -> bool {
        self.recording.is_some() || self.pending.is_some()
    }

    /// Starts recording a chord for `target`.
    pub fn record(
        &mut self,
        target: CommandId,
        mode: RecordMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.recording = Some(Recording::new(target, mode));
        self.pending = None;
        self.deadline = None;
        self.recording_status = None;
        if self.intercept.is_none() {
            let handle = window.window_handle();
            let this = cx.entity().downgrade();
            self.intercept = Some(cx.intercept_keystrokes(move |ev, window, cx| {
                if window.window_handle() != handle {
                    return;
                }
                let Some(this) = this.upgrade() else {
                    return;
                };
                cx.stop_propagation();
                let stroke = ev.keystroke.clone();
                this.update(cx, |v, cx| {
                    v.consumed = true;
                    v.on_keystroke(&stroke, cx);
                });
                // The key-down pass runs synchronously within this dispatch;
                // a key that never reaches it must not eat the next one.
                let this = this.downgrade();
                cx.defer(move |cx| {
                    this.update(cx, |v, _| v.consumed = false).ok();
                });
            }));
        }
        cx.notify();
    }

    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        if !self.is_recording() {
            return;
        }
        self.recording = None;
        self.pending = None;
        self.intercept = None;
        self.deadline = None;
        cx.notify();
    }

    /// The recording-status line ("Chord recording timed out. Try again.").
    pub fn recording_status(&self) -> Option<&str> {
        self.recording_status.as_deref()
    }

    fn on_keystroke(&mut self, keystroke: &Keystroke, cx: &mut Context<Self>) {
        if keystroke.is_modifier_key() {
            return;
        }
        let m = keystroke.modifiers;
        if keystroke.key == "escape" && !m.modified() {
            self.cancel(cx);
            return;
        }
        let Some(stroke) = recorded(m.control, m.alt, m.shift, m.platform, &keystroke.key) else {
            return;
        };
        // A key after a reported conflict tries again for the same command.
        let recording = match (&self.recording, &self.pending) {
            (Some(r), _) => r.clone(),
            (None, Some(p)) => Recording::new(p.target, p.mode),
            (None, None) => return,
        };
        self.pending = None;
        self.deadline = None;
        match recording.capture(stroke) {
            Captured::Pending(next) => {
                self.recording = Some(next);
                // `createShortcutRecorder`: the second key has 1.5 s.
                self.deadline = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(keybindings::CHORD_TIMEOUT)
                        .await;
                    this.update(cx, |v, cx| {
                        v.cancel(cx);
                        v.recording_status = Some(keybindings::CHORD_TIMED_OUT.into());
                    })
                    .ok();
                }));
            }
            Captured::Complete { target, keys } => {
                let found = conflicts(&overrides(cx), target, &keys);
                if found.is_empty() {
                    self.apply(target, &keys, &[], cx);
                } else {
                    self.recording = None;
                    self.pending = Some(Pending {
                        target,
                        mode: recording.mode,
                        keys,
                        conflicts: found,
                    });
                }
            }
        }
        cx.notify();
    }

    fn apply(
        &mut self,
        target: CommandId,
        keys: &str,
        displace: &[CommandId],
        cx: &mut Context<Self>,
    ) {
        let next = assign(&overrides(cx), target, keys, displace);
        AppState::set_keybindings(cx, next);
        self.recording = None;
        self.pending = None;
        self.intercept = None;
        self.deadline = None;
        cx.notify();
    }

    /// Accepts the reported conflict: the new chord wins and every other
    /// command bound to overlapping keys is unbound.
    pub fn override_conflict(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.pending.clone() else {
            return;
        };
        let displace: Vec<CommandId> = p
            .conflicts
            .iter()
            .filter(|c| !c.fixed)
            .map(|c| c.id)
            .collect();
        self.apply(p.target, &p.keys, &displace, cx);
    }

    fn reset(&mut self, id: CommandId, cx: &mut Context<Self>) {
        let next = reset(&overrides(cx), id);
        AppState::set_keybindings(cx, next);
        cx.notify();
    }

    fn reset_all(&mut self, cx: &mut Context<Self>) {
        self.cancel(cx);
        AppState::set_keybindings(cx, Overrides::new());
        cx.notify();
    }

    /// Saves the overrides as `keybindings.json` where the user picks
    /// (`exportKeybindings`, which downloads it).
    fn export(&mut self, cx: &mut Context<Self>) {
        self.cancel(cx);
        let text = keybindings::export(&overrides(cx), AppState::keybindings_version(cx));
        let dir = dirs::download_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_default();
        let picked = cx.prompt_for_new_path(&dir, Some("keybindings.json"));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = picked.await else {
                return;
            };
            let write =
                cx.update(|cx| AppState::spawn_blocking(cx, move || std::fs::write(path, text)));
            if let Err(e) = write.await {
                this.update(cx, |v, cx| {
                    v.import_status = Some(format!("Export failed: {e}"));
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    /// Picks a keybindings file and imports it (`handleImport`).
    fn pick_import(&mut self, cx: &mut Context<Self>) {
        self.cancel(cx);
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import keybindings".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let read =
                cx.update(|cx| AppState::spawn_blocking(cx, move || std::fs::read_to_string(path)));
            let text = read.await;
            this.update(cx, |v, cx| match text {
                Ok(text) => v.import(&text, cx),
                Err(_) => {
                    v.import_status = Some(keybindings::IMPORT_NOT_JSON.into());
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Applies an imported file's text and reports what was skipped.
    pub fn import(&mut self, text: &str, cx: &mut Context<Self>) {
        self.cancel(cx);
        match keybindings::import(&overrides(cx), text) {
            Ok(done) => {
                self.import_status = Some(done.status());
                AppState::set_keybindings(cx, done.next);
            }
            Err(message) => self.import_status = Some(message.to_string()),
        }
        cx.notify();
    }

    /// Escape clears the search, then closes; while recording, keys go to
    /// the recorder instead (the interceptor sees them first).
    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.consumed) {
            // Already handled by the recorder: keep it out of the search.
            cx.stop_propagation();
            return;
        }
        if e.keystroke.key != "escape" {
            return;
        }
        cx.stop_propagation();
        if self.query.is_empty() {
            cx.emit(DialogEvent::Close);
        } else {
            self.set_query("", window, cx);
        }
    }

    /// Whether `id`'s row records a chord or shows its conflict (its
    /// height then follows its wrapped content).
    fn is_active(&self, id: CommandId) -> bool {
        self.recording.as_ref().is_some_and(|r| r.target == id)
            || self.pending.as_ref().is_some_and(|p| p.target == id)
    }

    /// One line of the list in its `height` (a share of its column,
    /// `ui::frac_rows`): a category's title, or a row whose own box is
    /// `row_h` of the line's `line_h` (the rest is the gap after it).
    #[allow(clippy::too_many_arguments)]
    fn render_line(
        &self,
        line: EditorLine,
        line_h: f32,
        row_h: f32,
        height: DefiniteLength,
        flagged: &HashSet<CommandId>,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let slot = div().w_full().flex_none().h(height).flex().flex_col();
        match line {
            EditorLine::Title(category) => {
                let title = category.label();
                let upper = title.to_uppercase();
                // `.category-title`: 11px semibold tertiary on the page's
                // 1.5 line, 4px under it to its rule; its 4px margin and
                // the group's 4px gap are the line's (`editor_lines`).
                slot.id(SharedString::from(format!("kb-group-{title}")))
                    .test_support()
                    .child(
                        div()
                            .pb(tk.px(4.))
                            .border_b_1()
                            .border_color(tk.c(|t| t.divider.over(t.background)))
                            .text_size(tk.text_px(11.))
                            // `.category-title { letter-spacing: 0.05em }`.
                            .letter_spacing(tk.tracking(0.05, 11.))
                            .line_height(relative(1.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(tk.c(|t| t.text_tertiary))
                            .child(upper.test_text(title)),
                    )
                    .into_any_element()
            }
            EditorLine::Row(id) => {
                let share = if line_h > 0. { row_h / line_h } else { 1. };
                slot.child(self.render_row(
                    id,
                    flagged.contains(&id),
                    Some(relative(share)),
                    tk,
                    cx,
                ))
                .into_any_element()
            }
        }
    }

    fn render_row(
        &self,
        id: CommandId,
        flagged: bool,
        height: Option<DefiniteLength>,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ov = overrides(cx);
        let key = spec(id).key;
        let label = spec(id).label;
        let custom = is_custom(&ov, id);
        let recording = self.recording.as_ref().filter(|r| r.target == id);
        let pending = self.pending.as_ref().filter(|p| p.target == id);
        let active = recording.is_some() || pending.is_some();
        let accent = tk.c(|t| t.accent);
        let controls: Vec<AnyElement> = if active {
            let status = match (recording, pending) {
                (Some(r), _) => r.status(),
                (None, Some(p)) => display_shortcut(&p.keys),
                _ => String::new(),
            };
            vec![
                // `.recording-text`, pulsing to half opacity and back each
                // second (`pulse 1s ease-in-out infinite`).
                crate::ui::motion::pulse(
                    div()
                        .id(SharedString::from(format!("kb-status-{key}")))
                        .test_support()
                        .text_size(tk.text_px(12.))
                        .text_color(accent)
                        .child(status.clone().test_text(status)),
                    SharedString::from(format!("kb-pulse-{key}")),
                    std::time::Duration::from_secs(1),
                    std::time::Duration::ZERO,
                    1.,
                    0.5,
                )
                .into_any_element(),
                small_button(SharedString::from(format!("kb-cancel-{key}")), "Cancel", tk)
                    .test_support()
                    .on_click(cx.listener(|this, _, _, cx| this.cancel(cx)))
                    .into_any_element(),
            ]
        } else {
            let mut out = vec![shortcut_button(
                SharedString::from(format!("kb-shortcut-{key}")),
                keybindings::effective(&ov, id).as_deref(),
                tk,
            )
            .test_support()
            .on_click(cx.listener(move |this, _, w, cx| this.record(id, RecordMode::Single, w, cx)))
            .into_any_element()];
            out.push(
                // `.header-btn.chord-btn`: the header buttons' chrome.
                header_button(SharedString::from(format!("kb-chord-{key}")), "Chord", tk)
                    .test_support()
                    .on_click(
                        cx.listener(move |this, _, w, cx| {
                            this.record(id, RecordMode::Chord, w, cx)
                        }),
                    )
                    .into_any_element(),
            );
            if custom {
                // `.reset-btn`
                let hover = tk.c(|t| t.hover.over(t.background));
                out.push(
                    div()
                        .id(SharedString::from(format!("kb-reset-{key}")))
                        .test_support()
                        .size(tk.px(24.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(tk.px(RADIUS_SM))
                        .text_size(tk.text_px(14.))
                        .text_color(tk.c(|t| t.text_tertiary))
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover).text_color(accent))
                        .on_click(cx.listener(move |this, _, _, cx| this.reset(id, cx)))
                        .child("\u{21ba}")
                        .into_any_element(),
                );
            }
            out
        };
        let warning = pending.map(|p| {
            let mut names: Vec<&str> = p.conflicts.iter().map(|c| spec(c.id).label).collect();
            names.dedup();
            let text = format!("Conflicts with {}", names.join(", "));
            let n = p.conflicts.iter().filter(|c| !c.fixed).count();
            let override_label = if n > 1 {
                format!("Override {n} bindings")
            } else {
                "Override".to_string()
            };
            let critical = tk.c(|t| t.critical);
            // `.conflict-warning` + `.override-btn`
            div()
                .id(SharedString::from(format!("kb-conflict-{key}")))
                .test_support()
                .w_full()
                .mt(tk.px(4.))
                .flex()
                .flex_wrap()
                .items_center()
                .gap(tk.px(8.))
                .px(tk.px(8.))
                .py(tk.px(4.))
                .rounded(tk.px(RADIUS_SM))
                .bg(rgba(0xff00001a))
                .text_size(tk.text_px(11.))
                .text_color(critical)
                .child(div().flex_1().min_w_0().child(text.clone().test_text(text)))
                .child(
                    div()
                        .id(SharedString::from(format!("kb-override-{key}")))
                        .test_support()
                        .px(tk.px(8.))
                        .py(tk.px(2.))
                        .rounded(tk.px(RADIUS_SM))
                        .bg(critical)
                        .text_size(tk.text_px(10.))
                        .text_color(white())
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .hover(|s| s.opacity(0.8))
                        .on_click(cx.listener(|this, _, _, cx| this.override_conflict(cx)))
                        .child(override_label.clone().test_text(override_label)),
                )
        });
        let hover = tk.c(|t| t.hover.over(t.background));
        // `.shortcut-row` (`.recording`, `.customized`)
        div()
            .id(SharedString::from(format!("kb-row-{key}")))
            .test_support()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .px(tk.px(8.))
            .py(tk.px(6.))
            .when_some(height, |d, h| d.flex_none().h(h))
            .rounded(tk.px(RADIUS_SM))
            .when(active, |d| {
                // `handleOutsideRecordingRow`: a press anywhere else ends it.
                d.bg(tk.c(|t| t.pressed.over(t.background)))
                    .on_mouse_down_out(crate::ui::modal::outside_press(
                        cx.listener(|this, _, _, cx| this.cancel(cx)),
                    ))
            })
            .when(!active, |d| d.hover(move |s| s.bg(hover)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(tk.px(6.))
                    .text_size(tk.text_px(13.))
                    .text_color(if custom {
                        accent
                    } else {
                        tk.c(|t| t.text_secondary)
                    })
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(label.test_text(label)),
                    )
                    .when(flagged, |d| {
                        d.child(
                            div()
                                .id(SharedString::from(format!("kb-flag-{key}")))
                                .test_support()
                                .flex_none()
                                .px(tk.px(6.))
                                .rounded(tk.px(4.))
                                .bg(rgba(0xff00001a))
                                .text_size(tk.text_px(10.))
                                .text_color(tk.c(|t| t.critical))
                                .child("Conflict".test_text("Conflict")),
                        )
                    }),
            )
            .child(
                div()
                    .id(SharedString::from(format!("kb-controls-{key}")))
                    .test_support()
                    .w(tk.px(CONTROLS_WIDTH))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(tk.px(6.))
                    .children(controls),
            )
            .children(warning)
            .into_any_element()
    }
}

/// `.header-btn` / `.reset-all-btn` (one rule): Export, Import and Reset
/// All beside the search field, and each row's Chord. A `<button>` takes
/// WebKit's `font: -webkit-small-control`, so its line is CSS `normal`,
/// not the page's 1.5: 8+8 padding, a 12px `normal` line and the border
/// make it 32.5px, which sets the rows' 48.5px pitch (`PX2-N15`).
fn header_button(id: impl Into<ElementId>, label: &'static str, tk: &Tokens) -> Stateful<Div> {
    let hover = tk.c(|t| t.control_fill_secondary.over(t.background));
    div()
        .id(id)
        .flex_none()
        .px(tk.px(12.))
        .py(tk.px(8.))
        .line_height(tk.px(12. * NORMAL_LINE))
        .rounded(tk.px(RADIUS_SM))
        .border_1()
        .border_color(tk.c(|t| t.control_stroke.over(t.background)))
        .bg(tk.c(|t| t.control_fill.over(t.background)))
        .text_size(tk.text_px(12.))
        .letter_spacing(crate::ui::theme::FORM_CONTROL_TRACKING)
        .text_color(tk.c(|t| t.text_secondary))
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .child(label.test_text(label))
}

/// `.cancel-btn`: the recording row's compact button (a `<button>`, so a
/// CSS `normal` line).
fn small_button(id: SharedString, label: &'static str, tk: &Tokens) -> Stateful<Div> {
    let hover = tk.c(|t| t.control_fill_secondary.over(t.background));
    div()
        .id(id)
        .flex_none()
        .px(tk.px(8.))
        .py(tk.px(4.))
        .line_height(tk.px(11. * NORMAL_LINE))
        .rounded(tk.px(RADIUS_SM))
        .border_1()
        .border_color(tk.c(|t| t.control_stroke.over(t.background)))
        .bg(tk.c(|t| t.control_fill.over(t.background)))
        .text_size(tk.text_px(11.))
        .letter_spacing(crate::ui::theme::FORM_CONTROL_TRACKING)
        .text_color(tk.c(|t| t.text_secondary))
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .child(label.test_text(label))
}

/// `.shortcut-btn`: each key a `kbd` chip, `+` between keys of a step and
/// "then" between chord steps; "Not set" when unbound. Keys read as the
/// WebView shows them (`getDisplayShortcut` → `formatShortcut`'s
/// `DISPLAY_NAMES`: arrows as glyphs, "Esc", "Del"; `PX2-N15`). The full
/// display string is tagged for tests.
fn shortcut_button(id: SharedString, keys: Option<&str>, tk: &Tokens) -> Stateful<Div> {
    let accent = tk.c(|t| t.accent);
    let tertiary = tk.c(|t| t.text_tertiary);
    let shown = keys.map(shortcut_label);
    let chip = |part: String| {
        div()
            .min_w(tk.px(20.))
            .h(tk.px(20.))
            .px(tk.px(6.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(tk.px(3.))
            .border_1()
            .border_color(tk.c(|t| t.control_stroke.over(t.background)))
            .bg(tk.c(|t| t.background))
            .text_size(tk.text_px(11.))
            .letter_spacing(crate::ui::theme::FORM_CONTROL_TRACKING)
            .text_color(tk.c(|t| t.text_secondary))
            .child(part)
    };
    let sep = |text: &'static str| {
        div()
            .text_size(tk.text_px(10.))
            .text_color(tertiary)
            .child(text)
    };
    let mut parts: Vec<AnyElement> = Vec::new();
    match &shown {
        Some(display) => {
            for (step_ix, step) in display.split(' ').enumerate() {
                if step_ix > 0 {
                    parts.push(sep("then").into_any_element());
                }
                // "Ctrl++" ends in the plus key itself.
                let keys: Vec<String> = match step.strip_suffix("++") {
                    Some(mods) => mods
                        .split('+')
                        .map(str::to_string)
                        .chain(["+".to_string()])
                        .collect(),
                    None => step.split('+').map(str::to_string).collect(),
                };
                for (i, k) in keys.into_iter().enumerate() {
                    if i > 0 {
                        parts.push(sep("+").into_any_element());
                    }
                    parts.push(chip(k).into_any_element());
                }
            }
        }
        None => parts.push(
            div()
                .text_size(tk.text_px(11.))
                .line_height(tk.px(11. * NORMAL_LINE))
                .italic()
                .text_color(tertiary)
                .child("Not set")
                .into_any_element(),
        ),
    }
    let label = shown.unwrap_or_else(|| "Not set".to_string());
    div()
        .id(id)
        .flex_none()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(tk.px(2.))
        .px(tk.px(8.))
        .py(tk.px(4.))
        .line_height(tk.px(11. * NORMAL_LINE))
        .rounded(tk.px(RADIUS_SM))
        .border_1()
        .border_color(tk.c(|t| t.control_stroke.over(t.background)))
        .bg(tk.c(|t| t.pressed.over(t.background)))
        .cursor_pointer()
        .hover(move |s| s.border_color(accent))
        .children(parts)
        // Invisible to the eye (same chips), visible to tests.
        .child(
            div()
                .absolute()
                .size_0()
                .overflow_hidden()
                .child(label.clone().test_text(label)),
        )
}

impl Render for KeybindingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = Tokens::get(cx);
        let ov = overrides(cx);
        let flagged = conflicted(&ov);
        let groups = editor_groups(&ov, &self.query);
        let empty = groups.is_empty();
        // `.keybindings-list`: the lines at WebKit's fractional pitch, each
        // a share of its column (`PX2-N15`, `ui::frac_rows`). A recording
        // row wraps to its content, so it splits the list: the lines
        // before it, the row, and the lines after it.
        let lines = keybindings::editor_lines(&groups, tk.scale);
        let row_h = keybindings::editor_row_height(tk.scale);
        let active = lines
            .iter()
            .position(|(line, _)| matches!(line, EditorLine::Row(id) if self.is_active(*id)));
        // Without a recording row the list is one column, built only where
        // the 400px view meets it; while one records (a moment, at a row
        // the user can see) every line is built.
        // The list's view is at most 400px and never taller than the
        // window, both known this frame (its own bounds are the previous
        // layout's: a window that just grew left the list blank below).
        let view = LIST_MAX.min(f32::from(window.viewport_size().height) / tk.scale);
        let mut body: Vec<AnyElement> = Vec::new();
        let segment =
            |range: std::ops::Range<usize>, body: &mut Vec<AnyElement>, cx: &mut Context<Self>| {
                if range.is_empty() {
                    return;
                }
                let heights: Vec<f32> = lines[range.clone()].iter().map(|(_, h)| *h).collect();
                let rows = Rows::new(&heights);
                let shown = if active.is_none() {
                    let top = frac_rows::scroll_top(&self.scroll, rows.total(), view, tk.scale);
                    rows.window(top, view, frac_rows::OVERSCAN)
                } else {
                    0..rows.len()
                };
                let at = range.start;
                body.push(
                    frac_rows::column(&rows, shown, &tk, |k, height| {
                        let (line, line_h) = lines[at + k];
                        self.render_line(line, line_h, row_h, height, &flagged, &tk, cx)
                    })
                    .into_any_element(),
                );
            };
        match active {
            Some(a) => {
                segment(0..a, &mut body, cx);
                if let (EditorLine::Row(id), line_h) = lines[a] {
                    body.push(
                        div()
                            .w_full()
                            .flex_none()
                            .pb(tk.px((line_h - row_h).max(0.)))
                            .child(self.render_row(id, flagged.contains(&id), None, &tk, cx))
                            .into_any_element(),
                    );
                }
                segment(a + 1..lines.len(), &mut body, cx);
            }
            None => segment(0..lines.len(), &mut body, cx),
        }
        backdrop("keybindings-backdrop", cx, |_, cx| cx.emit(DialogEvent::Close)).child(
            crate::ui::modal::inset_card("keybindings", 680., crate::ui::modal::Card::Panel, &tk, window)
                .test_support()
                .track_focus(&self.focus)
                .capture_key_down(cx.listener(Self::key))
                // `header`: title, hint and close
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_start()
                        .justify_between()
                        .gap(tk.px(12.))
                        .p(tk.px(20.))
                        .border_b_1()
                        .border_color(tk.c(|t| t.divider.over(t.background)))
                        .child(
                            // Wraps in a narrow window, so the close button
                            // stays inside the card.
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(tk.px(6.))
                                .child(dialog_title("Keyboard Shortcuts", &tk))
                                .child(
                                    div()
                                        .text_size(tk.text_px(12.))
                                        .text_color(tk.c(|t| t.text_secondary))
                                        .child("Choose a binding to change it. Press Escape to cancel recording."),
                                ),
                        )
                        .child(close_button(
                            "keybindings-close",
                            &tk,
                            cx.listener(|_, _, _, cx| cx.emit(DialogEvent::Close)),
                        )
            .test_support()),
                )
                // As Settings shows a settings.json it cannot save: the
                // shortcuts stay as they are (the WebView toasts this).
                .children(AppState::get(cx).keybindings_error.clone().map(|e| {
                    let text = format!(
                        "{} could not be used, keeping the current shortcuts: {e}",
                        crate::model::keybindings_file::FILE_NAME
                    );
                    div()
                        .id("keybindings-error")
                        .test_support()
                        .px(tk.px(20.))
                        .py(tk.px(8.))
                        .text_size(tk.text_px(12.))
                        .text_color(tk.c(|t| t.critical))
                        .child(text.clone().test_text(text))
                }))
                // `.dialog-content` > `.keybindings-settings`
                .child(
                    div()
                        .flex_initial()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .gap(tk.px(12.))
                        .p(tk.px(20.))
                        // `.keybindings-header { flex-wrap: wrap }`
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .flex_none()
                                .items_center()
                                .gap(tk.px(8.))
                                // `.search-input { flex: 1; min-width: 120px }`
                                .child(
                                    TextField::new("kb-search", Field::KeybindingsSearch, &self.search)
                                        .flex_1()
                                        .min_w(tk.px(120.)),
                                )
                                .child(
                                    header_button("kb-export", "Export", &tk)
                                        .test_support()
                                        .on_click(cx.listener(|this, _, _, cx| this.export(cx))),
                                )
                                .child(
                                    header_button("kb-import", "Import", &tk)
                                        .test_support()
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.pick_import(cx)),
                                        ),
                                )
                                .child(
                                    header_button("kb-reset-all", "Reset All", &tk)
                                        .test_support()
                                        .on_click(cx.listener(|this, _, _, cx| this.reset_all(cx))),
                                ),
                        )
                        .children(
                            [
                                ("kb-import-status", self.import_status.clone()),
                                ("kb-recording-status", self.recording_status.clone()),
                            ]
                            .into_iter()
                            .filter_map(|(id, text)| {
                                let text = text?;
                                // `.import-status`
                                Some(
                                    div()
                                        .id(id)
                                        .test_support()
                                        .flex_none()
                                        .px(tk.px(12.))
                                        .py(tk.px(8.))
                                        .rounded(tk.px(RADIUS_SM))
                                        .bg(tk.c(|t| t.card_secondary.over(t.background)))
                                        .text_size(tk.text_px(12.))
                                        .text_color(tk.c(|t| t.text_secondary))
                                        .child(text.clone().test_text(text)),
                                )
                            }),
                        )
                        // `.keybindings-list { max-height: 400px; overflow-y:
                        // auto }`: the list, not the card, scrolls, and the
                        // card is as tall as its content (`PX2-N15`).
                        .child(
                            div()
                                .relative()
                                .flex_initial()
                                .min_h_0()
                                .max_h(tk.px(LIST_MAX))
                                .flex()
                                .flex_col()
                                .child(
                            div()
                                .id("kb-list")
                                .test_support()
                                .flex_initial()
                                .min_h_0()
                                .overflow_y_scroll()
                                .track_scroll(&self.scroll)
                                .flex()
                                .flex_col()
                                .children(body)
                                .when(empty, |d| {
                                    d.child(
                                        div()
                                            .id("kb-no-results")
                                            .test_support()
                                            .p(tk.px(24.))
                                            .text_center()
                                            .text_size(tk.text_px(13.))
                                            .text_color(tk.c(|t| t.text_tertiary))
                                            .child("No shortcuts found".test_text("No shortcuts found")),
                                    )
                                }),
                                )
                                .child(crate::ui::scrollbar::vertical(
                                    "kb-vbar",
                                    &self.scroll,
                                    &tk,
                                )),
                        ),
                ),
        )
    }
}
