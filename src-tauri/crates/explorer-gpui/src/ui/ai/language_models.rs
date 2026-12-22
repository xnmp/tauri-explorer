//! Settings → AI → Language models (`LanguageModelsSettings.svelte`,
//! `TextProfileEditor.svelte`) over the host text service: one global
//! configuration of text profiles and a default, saved with optimistic
//! revisions, explicit local checks and test generations, and write-only
//! API keys. A key goes from its masked field to the service's credential
//! store and the field is cleared; nothing here keeps, logs or shows it.

use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::ui::button::Unavailable as _;

use crate::domain::text_connections::{self as tc, Draft, Edit, Source, Transport};
use crate::model::ai::{OwnerCheck, Secret, WindowOwner};
use crate::ui::app_state::AppState;
use crate::ui::field::{Field as FieldClass, TextField};
use crate::ui::settings::{dropdown, form_switch, text_button, Dropdown};
use crate::ui::theme::Tokens;

/// The form's inputs and selects share one height (`settings-form.css`).
const CONTROL_HEIGHT: f32 = 32.;

/// The editor's text fields, bound to the selected profile.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Field {
    Name,
    Model,
    Path,
    Root,
    Env,
    Timeout,
}

impl Field {
    const ALL: [Field; 6] = [
        Field::Name,
        Field::Model,
        Field::Path,
        Field::Root,
        Field::Env,
        Field::Timeout,
    ];

    fn label(self) -> &'static str {
        match self {
            Field::Name => "Name",
            Field::Model => "Model ID",
            Field::Path => "Executable path",
            Field::Root => "API root",
            Field::Env => "Environment variable",
            Field::Timeout => "Timeout (seconds)",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Field::Name => "lm-name",
            Field::Model => "lm-model",
            Field::Path => "lm-path",
            Field::Root => "lm-root",
            Field::Env => "lm-env",
            Field::Timeout => "lm-timeout",
        }
    }
}

pub struct LanguageModelsView {
    /// The last saved configuration, and the draft over it.
    saved: Option<Draft>,
    draft: Option<Draft>,
    selected: Option<String>,
    status: Option<String>,
    error: Option<String>,
    conflict: bool,
    pending: Option<&'static str>,
    /// The open `choices` list, by its trigger id.
    open_choice: Option<&'static str>,
    fields: Vec<(Field, Entity<InputState>)>,
    key: Entity<InputState>,
    caller: String,
    owner: OwnerCheck,
    /// A test generation in flight (`ai_connection_cancel_test`).
    test_request: Option<String>,
    /// Set while inputs are being filled from the draft, so their change
    /// events are not edits.
    syncing: bool,
    _subs: Vec<Subscription>,
}

fn next_request_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!("lm-test-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

impl LanguageModelsView {
    /// `caller` names the settings' window; a test generation stops when
    /// the dialog or its window closes.
    pub fn new(caller: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let lifetime = WindowOwner::default();
        let owner = lifetime.check();
        let mut subs = Vec::new();
        let window_id = window.window_handle().window_id();
        let closing = lifetime.clone();
        subs.push(cx.on_window_closed(move |_, closed| {
            if closed == window_id {
                closing.close();
            }
        }));
        let (released, test_caller) = (lifetime, caller.clone());
        cx.on_release(move |this: &mut Self, cx| {
            released.close();
            if let Some(id) = this.test_request.take() {
                AppState::get(cx).ai.cancel(&test_caller, &id);
            }
        })
        .detach();
        let mut fields = Vec::new();
        for field in Field::ALL {
            let placeholder = match field {
                Field::Model => "Enter the provider's model identifier",
                Field::Path => "Empty uses desktop CLI discovery",
                Field::Root => "https://example.test/v1",
                Field::Env => "DEEPSEEK_API_KEY",
                _ => "",
            };
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
            subs.push(cx.subscribe_in(
                &input,
                window,
                move |this, input, ev: &InputEvent, _, cx| {
                    if let InputEvent::Change = ev {
                        let value = input.read(cx).value().to_string();
                        this.field_changed(field, value, cx);
                    }
                },
            ));
            fields.push((field, input));
        }
        let key = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("Enter a new key to store securely")
        });
        let mut view = Self {
            saved: None,
            draft: None,
            selected: None,
            status: None,
            error: None,
            conflict: false,
            pending: None,
            open_choice: None,
            fields,
            key,
            caller,
            owner,
            test_request: None,
            syncing: false,
            _subs: subs,
        };
        view.reload(window, cx);
        view
    }

    /// A field's input (tests focus it by its `("input", id)` element).
    pub fn field_input(&self, field: Field) -> &Entity<InputState> {
        self.input(field)
    }

    pub fn key_input(&self) -> &Entity<InputState> {
        &self.key
    }

    pub fn draft(&self) -> Option<&Draft> {
        self.draft.as_ref()
    }

    pub fn status(&self) -> Option<&str> {
        self.status.as_deref()
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn selected(&self) -> Option<&str> {
        self.selected.as_deref()
    }

    fn dirty(&self) -> bool {
        self.draft != self.saved
    }

    fn input(&self, field: Field) -> &Entity<InputState> {
        &self
            .fields
            .iter()
            .find(|(f, _)| *f == field)
            .expect("every field")
            .1
    }

    /// Reload saved settings (`ai_connections_read`).
    pub fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let read = AppState::get(cx).ai.read();
        self.pending = Some("Loading language model settings…");
        cx.spawn_in(window, async move |this, cx| {
            let result = read.await;
            this.update_in(cx, |this, window, cx| {
                this.pending = None;
                match result {
                    Ok(value) => {
                        let draft = Draft(value);
                        this.saved = Some(draft.clone());
                        this.draft = Some(draft);
                        this.conflict = false;
                        this.error = None;
                        let ids: Vec<String> = this
                            .draft
                            .as_ref()
                            .unwrap()
                            .profiles()
                            .into_iter()
                            .map(|p| p.id)
                            .collect();
                        if !this.selected.as_ref().is_some_and(|s| ids.contains(s)) {
                            this.selected = ids.first().cloned();
                        }
                        this.sync_inputs(window, cx);
                    }
                    Err(e) => this.error = Some(e.message),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Fills the fields from the selected profile.
    fn sync_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self
            .selected
            .as_ref()
            .and_then(|id| self.draft.as_ref()?.profile(id))
        else {
            return;
        };
        self.syncing = true;
        for (field, input) in self.fields.clone() {
            let value = match field {
                Field::Name => p.name.clone(),
                Field::Model => p.model.clone(),
                Field::Path => p.executable_path.clone(),
                Field::Root => p.base_url.clone(),
                Field::Env => p.env_var.clone(),
                Field::Timeout => p.timeout_secs.to_string(),
            };
            if input.read(cx).value() != value.as_str() {
                input.update(cx, |st, cx| st.set_value(value, window, cx));
            }
        }
        self.syncing = false;
    }

    fn field_changed(&mut self, field: Field, value: String, cx: &mut Context<Self>) {
        if self.syncing {
            return;
        }
        let Some(id) = self.selected.clone() else {
            return;
        };
        let edit = match field {
            Field::Name => Edit::Name(value),
            Field::Model => Edit::Model(value),
            Field::Path => Edit::ExecutablePath(value),
            Field::Root => Edit::BaseUrl(value),
            Field::Env => Edit::EnvVar(value),
            Field::Timeout => match value.trim().parse::<u64>() {
                Ok(s) => Edit::TimeoutSecs(s),
                Err(_) => return,
            },
        };
        self.edit(|d| d.edit(&id, edit), cx);
    }

    fn edit(&mut self, f: impl FnOnce(&mut Draft), cx: &mut Context<Self>) {
        if let Some(d) = &mut self.draft {
            f(d);
            self.status = None;
            cx.notify();
        }
    }

    pub fn select(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = Some(id.to_string());
        self.sync_inputs(window, cx);
        cx.notify();
    }

    pub fn add_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.draft.as_mut().and_then(Draft::add_profile);
        if let Some(id) = id {
            self.select(&id, window, cx);
        }
    }

    pub fn delete_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(id), Some(d)) = (self.selected.clone(), self.draft.as_mut()) else {
            return;
        };
        match d.delete_profile(&id) {
            Ok(()) => {
                self.selected = d.profiles().first().map(|p| p.id.clone());
                self.error = None;
                self.sync_inputs(window, cx);
            }
            Err(e) => self.error = Some(e.into()),
        }
        cx.notify();
    }

    /// Save language models (`ai_connections_save`).
    pub fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(draft), Some(saved)) = (self.draft.clone(), self.saved.as_ref()) else {
            return;
        };
        // `validateTextConfiguration`: name every bad field before sending.
        let errors = tc::validate(&draft);
        if !errors.is_empty() {
            self.error = Some(errors.join(" "));
            self.status = None;
            cx.notify();
            return;
        }
        let save = AppState::get(cx).ai.save(draft.0.clone(), saved.revision());
        self.pending = Some("Saving…");
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = save.await;
            this.update_in(cx, |this, window, cx| {
                this.pending = None;
                match result {
                    Ok(value) => {
                        let draft = Draft(value);
                        this.saved = Some(draft.clone());
                        this.draft = Some(draft);
                        this.error = None;
                        this.conflict = false;
                        this.status = Some(tc::SAVED.into());
                        this.sync_inputs(window, cx);
                        crate::ui::ai::columns::connection_changed(cx);
                    }
                    Err(e) if e.code == "configuration_changed" || e.code == "conflict" => {
                        this.conflict = true;
                        this.error = Some(tc::CONFLICT.into());
                    }
                    Err(e) => this.error = Some(e.message),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Replace API key: the masked field's text goes to the service's
    /// credential store, and the field is cleared whatever the outcome.
    pub fn replace_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = Secret::new(self.key.read(cx).value().to_string());
        self.key.update(cx, |st, cx| st.set_value("", window, cx));
        if self.dirty() {
            self.error = Some(tc::SAVE_FIRST.into());
            return cx.notify();
        }
        if key.is_blank() {
            self.error = Some(tc::EMPTY_KEY.into());
            return cx.notify();
        }
        let (Some(id), Some(saved)) = (self.selected.clone(), self.saved.as_ref()) else {
            return;
        };
        let work = AppState::get(cx)
            .ai
            .set_credential(id, key, saved.revision());
        self.apply_saved(work, window, cx);
    }

    pub fn clear_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dirty() {
            self.error = Some(tc::SAVE_FIRST.into());
            return cx.notify();
        }
        let (Some(id), Some(saved)) = (self.selected.clone(), self.saved.as_ref()) else {
            return;
        };
        let work = AppState::get(cx).ai.clear_credential(id, saved.revision());
        self.apply_saved(work, window, cx);
    }

    fn apply_saved(
        &mut self,
        work: crate::model::ai::Reply<serde_json::Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pending = Some("Saving…");
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            this.update_in(cx, |this, window, cx| {
                this.pending = None;
                match result {
                    Ok(value) => {
                        let draft = Draft(value);
                        this.saved = Some(draft.clone());
                        this.draft = Some(draft);
                        this.error = None;
                        this.sync_inputs(window, cx);
                        crate::ui::ai::columns::connection_changed(cx);
                    }
                    Err(e) => this.error = Some(e.message),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub fn check(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        let check = AppState::get(cx).ai.check(id);
        self.pending = Some("Checking locally…");
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = check.await;
            this.update(cx, |this, cx| {
                this.pending = None;
                match result {
                    Ok(c) if c.available => {
                        this.status = Some(tc::CHECK_PASSED.into());
                        this.error = None;
                    }
                    Ok(c) => {
                        this.error = Some(
                            c.error
                                .map(|e| e.message)
                                .unwrap_or_else(|| "Connection is unavailable.".into()),
                        )
                    }
                    Err(e) => this.error = Some(e.message),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub fn test(&mut self, cx: &mut Context<Self>) {
        let (Some(id), Some(saved)) = (self.selected.clone(), self.saved.as_ref()) else {
            return;
        };
        let request = next_request_id();
        self.test_request = Some(request.clone());
        let test = AppState::get(cx).ai.test(
            self.caller.clone(),
            id,
            request.clone(),
            saved.revision(),
            self.owner.clone(),
        );
        self.pending = Some("Testing generation…");
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = test.await;
            this.update(cx, |this, cx| {
                if this.test_request.as_deref() != Some(request.as_str()) {
                    return;
                }
                this.test_request = None;
                this.pending = None;
                match result {
                    Ok(text) => {
                        this.status = Some(format!("Test generated: {text}"));
                        this.error = None;
                    }
                    Err(e) if e.code == "configuration_changed" => this.error = Some(
                        "Settings changed during the test; run it again with the saved profile."
                            .into(),
                    ),
                    Err(e) => this.error = Some(e.message),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Closes an open choice list; whether one was open (Escape closes
    /// it before the settings).
    pub fn close_choice(&mut self, cx: &mut Context<Self>) -> bool {
        let was_open = self.open_choice.take().is_some();
        if was_open {
            cx.notify();
        }
        was_open
    }

    pub fn cancel_test(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.test_request.take() {
            AppState::get(cx).ai.cancel(&self.caller, &id);
            self.pending = None;
            cx.notify();
        }
    }
}

/// One of the form's `<select class="settings-select">` controls: a
/// trigger `id` showing the current option and, while open, a list whose
/// options are `(id, ix)`.
fn choices(
    id: &'static str,
    options: Vec<(String, bool)>,
    open: bool,
    tk: &Tokens,
    window: &Window,
    cx: &mut Context<LanguageModelsView>,
    pick: impl Fn(&mut LanguageModelsView, usize, &mut Window, &mut Context<LanguageModelsView>)
        + Clone
        + 'static,
) -> AnyElement {
    let label = options
        .iter()
        .find(|(_, on)| *on)
        .map(|(l, _)| l.clone())
        .unwrap_or_else(|| "Select…".to_string());
    dropdown(
        Dropdown {
            trigger: id.into(),
            list: SharedString::from(format!("{id}-options")).into(),
            options: options
                .into_iter()
                .enumerate()
                .map(|(ix, (label, on))| ((id, ix).into(), label, on))
                .collect(),
            label,
            open,
            max_width: None,
            fit_options: false,
            width: None,
            height: Some(CONTROL_HEIGHT),
        },
        tk,
        window,
        cx,
        move |this: &mut LanguageModelsView, cx| {
            this.open_choice = if this.open_choice == Some(id) {
                None
            } else {
                Some(id)
            };
            cx.notify();
        },
        move |this: &mut LanguageModelsView, ix, window, cx| {
            this.open_choice = None;
            pick(this, ix, window, cx);
            cx.notify();
        },
    )
}

fn caption(text: &str, tk: &Tokens) -> Div {
    div()
        .text_size(tk.text_px(12.))
        .text_color(tk.c(|t| t.text_tertiary))
        .child(text.to_string().test_text(text.to_string()))
}

/// `.settings-field`: a 12px medium label in the secondary colour, 6px
/// over its control (`settings-form.css`).
fn labelled(label: &'static str, control: impl IntoElement, tk: &Tokens) -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(tk.px(6.))
        .child(
            div()
                .text_size(tk.text_px(12.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(tk.c(|t| t.text_secondary))
                .child(label.test_text(label)),
        )
        .child(control)
}

/// `.settings-group > legend`: 11px semibold uppercase at 0.04em.
const LEGEND_SIZE: f32 = 11.0;

/// `.settings-group`, a `fieldset` (`settings-form.css`): a 1px divider
/// card on the tertiary control fill, `--radius-md`, `14px 16px 16px`
/// padding and 14px between fields, its `legend` notched into the top
/// border 10px in (`padding: 0 6px; margin-left: -6px` after the 16px
/// padding). The border runs through the legend's middle; the legend's
/// backing is what each half sits on (the dialog above the border, the
/// card below), so the notch hides the line and nothing else.
fn fieldset(
    id: &'static str,
    legend: &'static str,
    fields: Vec<AnyElement>,
    tk: &Tokens,
) -> impl IntoElement {
    // The legend's line box is the page's 1.5 line; the content starts
    // under it plus the 14px padding, the 1px border inside that.
    let half = tk.px(LEGEND_SIZE * 1.5 / 2.0);
    let card = tk.c(|t| t.control_fill_tertiary.over(t.background));
    let text = legend.to_uppercase();
    div()
        .id(id)
        .test_support()
        .relative()
        .w_full()
        .pt(half)
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(tk.px(14.))
                .px(tk.px(16.))
                .pb(tk.px(16.))
                .pt(half + tk.px(13.))
                .bg(card)
                .border_1()
                .border_color(tk.c(|t| t.divider))
                // `--radius-md` (`+page.svelte`).
                .rounded(tk.px(12.))
                .children(fields),
        )
        .child(
            div()
                .id(SharedString::from(format!("{id}-legend")))
                .test_support()
                .absolute()
                .top_0()
                .left(tk.px(10.))
                .h(half * 2.)
                .px(tk.px(6.))
                .flex()
                .items_center()
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .h(half)
                        .bg(tk.c(|t| t.background)),
                )
                .child(
                    div()
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .right_0()
                        .h(half)
                        .bg(card),
                )
                .child(
                    div()
                        .relative()
                        .text_size(tk.text_px(LEGEND_SIZE))
                        .line_height(half * 2.)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tk.c(|t| t.text_secondary))
                        .letter_spacing(tk.tracking(0.04, LEGEND_SIZE))
                        .child(text.clone().test_text(text)),
                ),
        )
}

impl Render for LanguageModelsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = Tokens::get(cx);
        let mut body: Vec<AnyElement> = Vec::new();
        let Some(draft) = self.draft.clone() else {
            return div()
                .id("language-models")
                .test_support()
                .w_full()
                .flex()
                .flex_col()
                .gap(tk.px(8.))
                .children(self.pending.map(|p| caption(p, &tk)))
                .children(self.error.clone().map(|e| {
                    div()
                        .id("lm-error")
                        .test_support()
                        .text_size(tk.text_px(13.))
                        .text_color(tk.c(|t| t.critical))
                        .child(e.clone().test_text(e))
                }))
                .child(
                    text_button("lm-retry", "Retry loading", &tk)
                        .test_support()
                        .on_click(cx.listener(|this, _, w, cx| this.reload(w, cx))),
                );
        };
        let enabled = draft.enabled();
        let profiles = draft.profiles();
        let default = draft.default_profile();
        let selected = self.selected.clone().and_then(|id| draft.profile(&id));
        let dirty = self.dirty();
        body.push(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(tk.text_px(14.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tk.c(|t| t.text_primary))
                        .child("Enable language models".test_text("Enable language models")),
                )
                .child(
                    form_switch("lm-enabled".into(), enabled, &tk)
                        .test_support()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.edit(|d| d.set_enabled(!enabled), cx)
                        })),
                )
                .into_any_element(),
        );
        if profiles.is_empty() {
            body.push(caption(tc::NO_PROFILES, &tk).into_any_element());
        } else {
            let default_ids: Vec<String> = profiles.iter().map(|p| p.id.clone()).collect();
            body.push(
                labelled(
                    "Default profile",
                    choices(
                        "lm-default",
                        profiles
                            .iter()
                            .map(|p| (p.name.clone(), default.as_deref() == Some(p.id.as_str())))
                            .collect(),
                        self.open_choice == Some("lm-default"),
                        &tk,
                        window,
                        cx,
                        move |this, ix, _, cx| {
                            let id = default_ids[ix].clone();
                            this.edit(|d| d.set_default(Some(&id)), cx)
                        },
                    ),
                    &tk,
                )
                .into_any_element(),
            );
        }
        // `.profile-toolbar`: Edit profile, then Add and Delete profile on
        // its row, bottom-aligned; Delete is disabled on the enabled
        // default (`LanguageModelsSettings.svelte:30-37`).
        let edit = (!profiles.is_empty()).then(|| {
            let select_ids: Vec<String> = profiles.iter().map(|p| p.id.clone()).collect();
            labelled(
                "Edit profile",
                choices(
                    "lm-profiles",
                    profiles
                        .iter()
                        .map(|p| {
                            (
                                p.name.clone(),
                                self.selected.as_deref() == Some(p.id.as_str()),
                            )
                        })
                        .collect(),
                    self.open_choice == Some("lm-profiles"),
                    &tk,
                    window,
                    cx,
                    move |this, ix, w, cx| this.select(&select_ids[ix].clone(), w, cx),
                ),
                &tk,
            )
            .flex_1()
            .min_w(tk.px(180.))
        });
        let deletable = selected
            .as_ref()
            .is_some_and(|p| !(enabled && default.as_deref() == Some(p.id.as_str())));
        let button = |id: &'static str, label: &'static str| {
            text_button(id, label, &tk).test_support().min_h(tk.px(32.))
        };
        body.push(
            div()
                .flex()
                .flex_wrap()
                .items_end()
                .gap(tk.px(8.))
                .children(edit)
                .child(
                    button("lm-add", "Add profile")
                        .on_click(cx.listener(|this, _, w, cx| this.add_profile(w, cx))),
                )
                .child(
                    button("lm-delete", "Delete profile")
                        .text_color(tk.c(|t| t.critical))
                        .when(!deletable, |d| d.opacity(0.5))
                        .when(deletable, |d| {
                            d.on_click(cx.listener(|this, _, w, cx| this.delete_profile(w, cx)))
                        }),
                )
                .into_any_element(),
        );
        if let Some(p) = &selected {
            let id = p.id.clone();
            let transport_id = id.clone();
            // `TextProfileEditor.svelte`'s "Connection details" fieldset:
            // Name, Protocol, Model ID, the transport's own fields, Timeout.
            let field = |f: Field, this: &Self| {
                labelled(
                    f.label(),
                    div().id(f.id()).test_support().w_full().child(
                        TextField::new(
                            SharedString::from(format!("{}-input", f.id())),
                            FieldClass::Settings,
                            this.input(f),
                        )
                        .w_full()
                        .h(tk.px(CONTROL_HEIGHT)),
                    ),
                    &tk,
                )
                .into_any_element()
            };
            let mut fields: Vec<AnyElement> = vec![field(Field::Name, self)];
            let protocol = labelled(
                "Protocol",
                choices(
                    "lm-protocol",
                    Transport::ALL
                        .into_iter()
                        .map(|t| (t.label().to_string(), t == p.transport))
                        .collect(),
                    self.open_choice == Some("lm-protocol"),
                    &tk,
                    window,
                    cx,
                    move |this, ix, w, cx| {
                        let id = transport_id.clone();
                        this.edit(|d| d.edit(&id, Edit::Transport(Transport::ALL[ix])), cx);
                        this.sync_inputs(w, cx);
                    },
                ),
                &tk,
            )
            .into_any_element();
            fields.push(protocol);
            fields.push(field(Field::Model, self));
            if p.transport.is_http() {
                fields.push(field(Field::Root, self));
                fields.push(caption(&tc::root_help(p.transport), &tk).into_any_element());
                let allow = p.allow_http;
                let allow_id = id.clone();
                fields.push(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        // `.settings-switch-row`, 13px in the editor
                        // (`TextProfileEditor.svelte:45`).
                        .child(
                            div()
                                .text_size(tk.text_px(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(tk.c(|t| t.text_primary))
                                .child("Allow HTTP for this endpoint"),
                        )
                        .child(
                            form_switch("lm-allow-http".into(), allow, &tk)
                                .test_support()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let id = allow_id.clone();
                                    this.edit(|d| d.edit(&id, Edit::AllowHttp(!allow)), cx)
                                })),
                        )
                        .into_any_element(),
                );
                let mut sources = vec![Source::None, Source::Environment];
                if p.source == Source::Saved {
                    sources.push(Source::Saved);
                }
                let source_id = id.clone();
                let picks = sources.clone();
                fields.push(
                    labelled(
                        "Credential source",
                        choices(
                            "lm-source",
                            sources
                                .iter()
                                .map(|s| (s.label().to_string(), *s == p.source))
                                .collect(),
                            self.open_choice == Some("lm-source"),
                            &tk,
                            window,
                            cx,
                            move |this, ix, w, cx| {
                                let id = source_id.clone();
                                this.edit(|d| d.edit(&id, Edit::Source(picks[ix])), cx);
                                this.sync_inputs(w, cx);
                            },
                        ),
                        &tk,
                    )
                    .into_any_element(),
                );
                if p.source == Source::Environment {
                    fields.push(field(Field::Env, self));
                }
            } else {
                fields.push(field(Field::Path, self));
                fields.push(caption(tc::CLI_HELP, &tk).into_any_element());
            }
            fields.push(field(Field::Timeout, self));
            body.push(
                fieldset("lm-connection", "Connection details", fields, &tk).into_any_element(),
            );
            if p.transport.is_http() {
                // `LanguageModelsSettings.svelte`'s "API key" fieldset.
                let key = vec![
                    caption(&tc::credential_status(p), &tk).into_any_element(),
                    labelled(
                        "Replacement API key",
                        div().w_full().child(
                            TextField::new("lm-key-input", FieldClass::Settings, &self.key)
                                .w_full()
                                .h(tk.px(CONTROL_HEIGHT)),
                        ),
                        &tk,
                    )
                    .into_any_element(),
                    div()
                        .flex()
                        .gap(tk.px(8.))
                        .child(
                            text_button("lm-replace-key", "Replace API key", &tk)
                                .test_support()
                                .on_click(cx.listener(|this, _, w, cx| this.replace_key(w, cx))),
                        )
                        .child(
                            text_button("lm-clear-key", "Clear credential", &tk)
                                .test_support()
                                .text_color(tk.c(|t| t.critical))
                                .on_click(cx.listener(|this, _, w, cx| this.clear_key(w, cx))),
                        )
                        .into_any_element(),
                ];
                body.push(fieldset("lm-key", "API key", key, &tk).into_any_element());
            }
        }
        body.push(caption(tc::CHECK_HELP, &tk).into_any_element());
        let testing = self.test_request.is_some();
        body.push(
            div()
                .flex()
                .flex_wrap()
                .gap(tk.px(8.))
                .child(
                    text_button("lm-save", "Save language models", &tk)
                        .test_support()
                        .unavailable(!dirty, 0.5)
                        .on_click(cx.listener(|this, _, w, cx| this.save(w, cx))),
                )
                .child(
                    text_button("lm-reload", "Reload saved settings", &tk)
                        .test_support()
                        .on_click(cx.listener(|this, _, w, cx| this.reload(w, cx))),
                )
                .child(
                    text_button("lm-check", "Check connection", &tk)
                        .test_support()
                        .unavailable(dirty, 0.5)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if !this.dirty() {
                                this.check(cx)
                            }
                        })),
                )
                .child(if testing {
                    text_button("lm-cancel-test", "Cancel test", &tk)
                        .test_support()
                        .on_click(cx.listener(|this, _, _, cx| this.cancel_test(cx)))
                } else {
                    text_button("lm-test", "Test generation", &tk)
                        .test_support()
                        .unavailable(dirty, 0.5)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if !this.dirty() {
                                this.test(cx)
                            }
                        }))
                })
                .into_any_element(),
        );
        if let Some(p) = self.pending {
            body.push(caption(p, &tk).into_any_element());
        }
        if let Some(s) = self.status.clone() {
            body.push(
                div()
                    .id("lm-status")
                    .test_support()
                    .text_size(tk.text_px(13.))
                    .text_color(tk.c(|t| t.text_secondary))
                    .child(s.clone().test_text(s))
                    .into_any_element(),
            );
        }
        if let Some(e) = self.error.clone() {
            body.push(
                div()
                    .id("lm-error")
                    .test_support()
                    .text_size(tk.text_px(13.))
                    .text_color(tk.c(|t| t.critical))
                    .child(e.clone().test_text(e))
                    .into_any_element(),
            );
        }
        div()
            .id("language-models")
            .test_support()
            .w_full()
            // `.settings-form { gap: 14px }`, the intro its first item.
            .pt(tk.px(14.))
            .flex()
            .flex_col()
            .gap(tk.px(14.))
            .children(body)
    }
}
