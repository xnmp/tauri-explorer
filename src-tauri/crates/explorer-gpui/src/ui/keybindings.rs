//! The Keyboard Shortcuts editor (`KeybindingsDialog.svelte` +
//! `KeybindingsSettings.svelte`): every command with its effective chord,
//! grouped by category and searchable. Clicking a chord records a new one
//! (Chord records two steps); a conflict is reported and can be overridden;
//! Reset and Reset All restore defaults. Changes persist and rebind keys at
//! once. Rules are `domain/keybindings.rs`.

use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::Sizable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::commands::{display_shortcut, spec, CommandId};
use crate::domain::keybindings::{
    self, assign, conflicted, conflicts, editor_groups, is_custom, reset, stroke_string, Captured,
    Conflict, Overrides, RecordMode, Recording,
};
use crate::ui::app_state::AppState;
use crate::ui::settings::{backdrop, card, header, text_button, DialogEvent};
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
    search: Entity<InputState>,
    query: String,
    recording: Option<Recording>,
    pending: Option<Pending>,
    /// Captures keys while recording or a conflict is shown, ahead of every
    /// key binding (dropping it stops capturing).
    intercept: Option<Subscription>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<DialogEvent> for KeybindingsView {}

impl Focusable for KeybindingsView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

const CONTROLS_WIDTH: f32 = 300.;

fn overrides(cx: &App) -> Overrides {
    AppState::get(cx).store.keybindings.clone()
}

impl KeybindingsView {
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
            search,
            query: String::new(),
            recording: None,
            pending: None,
            intercept: None,
            _subs: subs,
        }
    }

    pub fn set_query(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.search
            .update(cx, |st, cx| st.set_value(query.to_string(), window, cx));
        self.query = query.to_string();
        cx.notify();
    }

    pub fn is_recording(&self) -> bool {
        self.recording.is_some() || self.pending.is_some()
    }

    /// Starts recording a chord for `target`.
    pub fn record(&mut self, target: CommandId, mode: RecordMode, window: &mut Window, cx: &mut Context<Self>) {
        self.recording = Some(Recording::new(target, mode));
        self.pending = None;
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
                this.update(cx, |v, cx| v.on_keystroke(&stroke, cx));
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
        cx.notify();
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
        let Some(stroke) = stroke_string(m.control, m.alt, m.shift, m.platform, &keystroke.key) else {
            return;
        };
        // A key after a reported conflict tries again for the same command.
        let recording = match (&self.recording, &self.pending) {
            (Some(r), _) => r.clone(),
            (None, Some(p)) => Recording::new(p.target, p.mode),
            (None, None) => return,
        };
        self.pending = None;
        match recording.capture(stroke) {
            Captured::Pending(next) => self.recording = Some(next),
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

    fn apply(&mut self, target: CommandId, keys: &str, displace: &[CommandId], cx: &mut Context<Self>) {
        let next = assign(&overrides(cx), target, keys, displace);
        AppState::set_keybindings(cx, next);
        self.recording = None;
        self.pending = None;
        self.intercept = None;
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
        AppState::set_keybindings(cx, reset(&overrides(cx), id));
        cx.notify();
    }

    fn reset_all(&mut self, cx: &mut Context<Self>) {
        self.cancel(cx);
        AppState::set_keybindings(cx, Overrides::new());
        cx.notify();
    }

    /// Escape clears the search, then closes; while recording, keys go to
    /// the recorder instead (the interceptor sees them first).
    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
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

    fn render_row(&self, id: CommandId, flagged: bool, tk: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let ov = overrides(cx);
        let key = spec(id).key;
        let label = spec(id).label;
        let custom = is_custom(&ov, id);
        let recording = self.recording.as_ref().filter(|r| r.target == id);
        let pending = self.pending.as_ref().filter(|p| p.target == id);
        let accent = tk.c(|t| t.accent);
        let controls: Vec<AnyElement> = if recording.is_some() || pending.is_some() {
            let status = match (recording, pending) {
                (Some(r), _) => r.status(),
                (None, Some(p)) => display_shortcut(&p.keys),
                _ => String::new(),
            };
            let mut out = vec![
                div()
                    .id(SharedString::from(format!("kb-status-{key}")))
                    .test_support()
                    .flex_1()
                    .text_size(tk.px(12.))
                    .text_color(accent)
                    .child(status.clone().test_text(status))
                    .into_any_element(),
                text_button(SharedString::from(format!("kb-cancel-{key}")), "Cancel", tk)
                    .on_click(cx.listener(|this, _, _, cx| this.cancel(cx)))
                    .into_any_element(),
            ];
            if let Some(p) = pending {
                let names: Vec<&str> = p.conflicts.iter().map(|c| spec(c.id).label).collect();
                let mut unique = names.clone();
                unique.dedup();
                let warning = format!("Conflicts with {}", unique.join(", "));
                let n = p.conflicts.iter().filter(|c| !c.fixed).count();
                let override_label = if n > 1 {
                    format!("Override {n} bindings")
                } else {
                    "Override".to_string()
                };
                out.push(
                    div()
                        .id(SharedString::from(format!("kb-conflict-{key}")))
                        .test_support()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(tk.px(6.))
                        .text_size(tk.px(11.))
                        .text_color(tk.c(|t| t.critical))
                        .child(div().flex_1().child(warning.clone().test_text(warning)))
                        .child(
                            text_button(SharedString::from(format!("kb-override-{key}")), override_label, tk)
                                .on_click(cx.listener(|this, _, _, cx| this.override_conflict(cx))),
                        )
                        .into_any_element(),
                );
            }
            out
        } else {
            let shown = keybindings::effective(&ov, id)
                .map(|k| display_shortcut(&k))
                .unwrap_or_else(|| "Not set".to_string());
            let mut out = vec![
                div()
                    .id(SharedString::from(format!("kb-shortcut-{key}")))
                    .test_support()
                    .flex_1()
                    .px(tk.px(8.))
                    .py(tk.px(3.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(tk.c(|t| t.control_stroke))
                    .bg(tk.c(|t| t.card.over(t.background)))
                    .text_size(tk.px(12.))
                    .font_family("monospace")
                    .cursor_pointer()
                    .hover(|s| s.bg(tk.c(|t| t.hover)))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.record(id, RecordMode::Single, w, cx)
                    }))
                    .child(shown.clone().test_text(shown))
                    .into_any_element(),
                text_button(SharedString::from(format!("kb-chord-{key}")), "Chord", tk)
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.record(id, RecordMode::Chord, w, cx)
                    }))
                    .into_any_element(),
            ];
            if custom {
                out.push(
                    text_button(SharedString::from(format!("kb-reset-{key}")), "\u{21ba}", tk)
                        .on_click(cx.listener(move |this, _, _, cx| this.reset(id, cx)))
                        .into_any_element(),
                );
            }
            out
        };
        div()
            .id(SharedString::from(format!("kb-row-{key}")))
            .test_support()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap(tk.px(12.))
            .px(tk.px(12.))
            .py(tk.px(5.))
            .rounded(px(6.))
            .border_l_2()
            .border_color(if custom { accent } else { transparent_black() })
            .when(custom, |d| d.bg(tk.c(|t| t.accent.mix_transparent(8.).over(t.background))))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(tk.px(6.))
                    .text_size(tk.px(13.))
                    .child(label.test_text(label))
                    .when(flagged, |d| {
                        d.child(
                            div()
                                .id(SharedString::from(format!("kb-flag-{key}")))
                                .test_support()
                                .px(tk.px(4.))
                                .rounded(px(4.))
                                .text_size(tk.px(10.))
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
                    .flex_wrap()
                    .items_center()
                    .gap(tk.px(6.))
                    .children(controls),
            )
            .into_any_element()
    }
}

impl Render for KeybindingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = Tokens::get(cx);
        let ov = overrides(cx);
        let flagged = conflicted(&ov);
        let groups = editor_groups(&ov, &self.query);
        let empty = groups.is_empty();
        let body: Vec<AnyElement> = groups
            .into_iter()
            .map(|(category, ids)| {
                let title = category.label();
                div()
                    .id(SharedString::from(format!("kb-group-{title}")))
                    .test_support()
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .px(tk.px(12.))
                            .pt(tk.px(12.))
                            .pb(tk.px(4.))
                            .text_size(tk.px(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(tk.c(|t| t.text_secondary))
                            .child(title.test_text(title)),
                    )
                    .children(
                        ids.into_iter()
                            .map(|id| self.render_row(id, flagged.contains(&id), &tk, cx)),
                    )
                    .into_any_element()
            })
            .collect();
        backdrop("keybindings-backdrop", &tk, cx, |_, cx| cx.emit(DialogEvent::Close)).child(
            card("keybindings", 760., &tk)
                .track_focus(&self.focus)
                .capture_key_down(cx.listener(Self::key))
                .child(header(
                    "Keyboard Shortcuts",
                    "keybindings-close",
                    &tk,
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(tk.px(8.))
                        .child(div().w(tk.px(260.)).child(Input::new(&self.search).small()))
                        .child(
                            text_button("kb-reset-all", "Reset All", &tk)
                                .on_click(cx.listener(|this, _, _, cx| this.reset_all(cx))),
                        ),
                    cx.listener(|_, _, _, cx| cx.emit(DialogEvent::Close)),
                ))
                .child(
                    div()
                        .id("kb-list")
                        .test_support()
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .px(tk.px(8.))
                        .pb(tk.px(12.))
                        .children(body)
                        .when(empty, |d| {
                            d.child(
                                div()
                                    .id("kb-no-results")
                                    .test_support()
                                    .p(tk.px(16.))
                                    .text_size(tk.px(13.))
                                    .text_color(tk.c(|t| t.text_secondary))
                                    .child("No shortcuts found".test_text("No shortcuts found")),
                            )
                        }),
                ),
        )
    }
}
