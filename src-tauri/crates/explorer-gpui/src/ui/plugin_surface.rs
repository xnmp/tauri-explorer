//! Generic host-rendered GPUI surface for SDK v4 installed plugins.
//!
//! Strict dependency inversion: this view knows nothing about any specific
//! plugin (`xnmp.image-generation`, `ai.wavespeed`, `xnmp.trace-explorer`, …).
//! It opens a session via `ui.open`, renders any validated [`UiView`] using the
//! host's theme tokens and controls, forwards user interactions as `ui.event`,
//! applies live `"plugin:ui-update"` pushes, and emits host [`UiEffect`]s via
//! [`DialogEvent::PluginEffects`].

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};

use explorer_platform::installed_plugins::ui_protocol::{
    Badge, BannerNode, ButtonNode, ButtonVariant, DialogDecl, FooterNode, ListItem, SelectOption,
    Tone, UiCloseRequest, UiContext, UiEffect, UiEvent, UiEventRequest, UiNode, UiOpenRequest,
    UiPushUpdate, UiReply, UiView,
};
use gpui_kit::assets::IconName;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{json, Value};

use crate::ui::app_state::AppState;
use crate::ui::button;
use crate::ui::field::{Field, TextField};
use crate::ui::modal::{backdrop, card, Card, RADIUS_SM};
use crate::ui::pane::EntryDrag;
use crate::ui::settings::{close_button, dropdown, text_button, toggle, DialogEvent, Dropdown};
use crate::ui::theme::Tokens;

static NEXT_SESSION: AtomicU64 = AtomicU64::new(1);

/// A session id no other surface or file view of this run has.
pub(super) fn next_session_id() -> String {
    format!("ps-{}", NEXT_SESSION.fetch_add(1, Ordering::Relaxed))
}

#[derive(Clone)]
enum FieldState {
    Line(Entity<InputState>),
    Area(Entity<TextareaState>),
}

impl FieldState {
    fn value(&self, cx: &App) -> String {
        match self {
            FieldState::Line(e) => e.read(cx).value().to_string(),
            FieldState::Area(e) => e.read(cx).value().to_string(),
        }
    }

    fn set_value(&self, value: String, window: &mut Window, cx: &mut App) {
        match self {
            FieldState::Line(e) => e.update(cx, |st, cx| st.set_value(value, window, cx)),
            FieldState::Area(e) => e.update(cx, |st, cx| st.set_value(value, window, cx)),
        }
    }
}

struct InputEntry {
    state: FieldState,
    _sub: Subscription,
    masked: bool,
    write_only: bool,
    multiline: bool,
    last_server_value: String,
}

pub struct PluginSurfaceView {
    focus: FocusHandle,
    scroll: ScrollHandle,
    session_id: String,
    package_id: String,
    package_name: String,
    surface_id: String,
    default_title: String,
    default_width: f32,
    embedded: bool,
    origin: String,
    context: UiContext,
    view: Option<UiView>,
    loading: bool,
    error: Option<String>,
    inputs: HashMap<String, InputEntry>,
    open_select: Option<String>,
    /// The open list is that select's right-click menu, not its options.
    open_context: bool,
    /// The open searchable select's filter field.
    find: Option<(Entity<InputState>, Subscription)>,
    /// Image tiles by path; `None` while loading or when there is none.
    thumbs: HashMap<String, Option<std::sync::Arc<RenderImage>>>,
    closed: bool,
    /// Events not sent yet. One is in flight at a time, so the backend sees
    /// them in order and each reply answers the newest event it covers.
    outbox: VecDeque<UiEvent>,
    in_flight: Option<UiEvent>,
    /// Jobs this surface asked for are awaiting acceptance.
    starting_job: bool,
}

impl EventEmitter<DialogEvent> for PluginSurfaceView {}

impl Focusable for PluginSurfaceView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl PluginSurfaceView {
    pub fn new(
        package_id: String,
        package_name: String,
        decl: DialogDecl,
        origin: String,
        context: UiContext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let session_id = next_session_id();
        let weak = cx.entity().downgrade();
        cx.global_mut::<AppState>()
            .plugins
            .register_surface(session_id.clone(), weak);
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let mut this = Self {
            focus,
            scroll: ScrollHandle::new(),
            session_id,
            package_id,
            package_name,
            surface_id: decl.surface_id,
            default_title: decl.title,
            default_width: decl.width.unwrap_or(720.0),
            embedded: false,
            origin,
            context,
            view: None,
            loading: true,
            error: None,
            inputs: HashMap::new(),
            open_select: None,
            open_context: false,
            find: None,
            thumbs: HashMap::new(),
            closed: false,
            outbox: VecDeque::new(),
            in_flight: None,
            starting_job: false,
        };
        this.open_session(window, cx);
        this
    }

    /// Creates an inline embedded surface (no modal backdrop or window chrome)
    /// for host slots such as an Image Editor tool panel.
    #[allow(clippy::too_many_arguments)]
    pub fn new_embedded(
        package_id: String,
        package_name: String,
        surface_id: String,
        title: String,
        origin: String,
        context: UiContext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let session_id = next_session_id();
        let weak = cx.entity().downgrade();
        cx.global_mut::<AppState>()
            .plugins
            .register_surface(session_id.clone(), weak);
        let focus = cx.focus_handle();
        let mut this = Self {
            focus,
            scroll: ScrollHandle::new(),
            session_id,
            package_id,
            package_name,
            surface_id,
            default_title: title,
            default_width: 420.0,
            embedded: true,
            origin,
            context,
            view: None,
            loading: true,
            error: None,
            inputs: HashMap::new(),
            open_select: None,
            open_context: false,
            find: None,
            thumbs: HashMap::new(),
            closed: false,
            outbox: VecDeque::new(),
            in_flight: None,
            starting_job: false,
        };
        this.open_session(window, cx);
        this
    }

    /// Dispatches a synthetic action to the active session (e.g. host resume
    /// after a child dialog closes).
    pub fn send_action(
        &mut self,
        id: &str,
        value: Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.closed {
            return;
        }
        self.send_event(
            UiEvent::Action {
                id: id.to_string(),
                value,
            },
            window,
            cx,
        );
    }

    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    pub fn is_closed(&self) -> bool {
        self.closed
    }

    pub fn package_id(&self) -> &str {
        &self.package_id
    }

    /// Sends `ui.close` and unregisters the session from `AppState`.
    pub fn notify_closed(&mut self, cx: &mut App) {
        if self.closed {
            return;
        }
        self.closed = true;
        cx.global_mut::<AppState>()
            .plugins
            .unregister_surface(&self.session_id);
        let params = serde_json::to_value(UiCloseRequest {
            session_id: self.session_id.clone(),
        })
        .unwrap_or(Value::Null);
        let call = AppState::get(cx).packages.invoke(
            self.origin.clone(),
            self.package_id.clone(),
            "ui.close".into(),
            params,
        );
        cx.background_executor()
            .spawn(async move {
                let _ = call.await;
            })
            .detach();
    }

    fn open_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.on_release(|this, cx| {
            // A window closing drops its dialog without asking it.
            this.notify_closed(cx);
            for image in this.thumbs.drain().filter_map(|(_, image)| image) {
                cx.drop_image(image, None);
            }
        })
        .detach();
        self.loading = true;
        self.error = None;
        let params = serde_json::to_value(UiOpenRequest {
            surface_id: self.surface_id.clone(),
            session_id: self.session_id.clone(),
            context: self.context.clone(),
        })
        .unwrap_or(Value::Null);
        let call = AppState::get(cx).packages.invoke(
            self.origin.clone(),
            self.package_id.clone(),
            "ui.open".into(),
            params,
        );
        cx.spawn_in(window, async move |this, cx| {
            let reply = call.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.loading = false;
                this.apply_rpc_reply(reply, window, cx);
            });
        })
        .detach();
    }

    fn send_event(&mut self, event: UiEvent, window: &mut Window, cx: &mut Context<Self>) {
        let is_change = matches!(event, UiEvent::Change { .. });
        // A second press of the same button, or Escape, before the reply is
        // one press: it must not also answer the question the first one asks.
        let pending = matches!(event, UiEvent::Action { .. } | UiEvent::CloseRequest)
            && self
                .in_flight
                .iter()
                .chain(&self.outbox)
                .any(|e| *e == event);
        if pending || self.starting_job && !is_change {
            return;
        }
        match (self.outbox.back_mut(), &event) {
            // Only the latest text of a field being typed in matters.
            (Some(UiEvent::Change { id: last, value }), UiEvent::Change { id, value: new })
                if last == id =>
            {
                *value = new.clone();
            }
            _ => self.outbox.push_back(event),
        }
        self.send_next(window, cx);
    }

    fn send_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.in_flight.is_some() || self.closed {
            return;
        }
        let Some(event) = self.outbox.pop_front() else {
            return;
        };
        self.in_flight = Some(event.clone());
        let params = serde_json::to_value(UiEventRequest {
            session_id: self.session_id.clone(),
            event,
        })
        .unwrap_or(Value::Null);
        let call = AppState::get(cx).packages.invoke(
            self.origin.clone(),
            self.package_id.clone(),
            "ui.event".into(),
            params,
        );
        cx.spawn_in(window, async move |this, cx| {
            let reply = call.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.in_flight = None;
                this.apply_rpc_reply(reply, window, cx);
                this.send_next(window, cx);
            });
        })
        .detach();
    }

    /// Starts jobs through the host, which records them for the Jobs panel.
    fn start_jobs(
        &mut self,
        kind: String,
        requests: Vec<Value>,
        then: Vec<UiEffect>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.starting_job {
            return;
        }
        self.starting_job = true;
        self.error = None;
        let packages = AppState::get(cx).packages.clone();
        let (origin, package) = (self.origin.clone(), self.package_id.clone());
        cx.spawn_in(window, async move |this, cx| {
            let total = requests.len();
            let mut accepted = 0;
            let mut refusal = None;
            for request in requests {
                let params = json!({ "kind": kind, "request": request });
                let start =
                    packages.invoke(origin.clone(), package.clone(), "jobs.start".into(), params);
                match start.await {
                    Ok(_) => accepted += 1,
                    Err(err) => {
                        refusal = Some(err);
                        break;
                    }
                }
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.starting_job = false;
                match refusal {
                    None => this.run_effects(then, window, cx),
                    Some(err) if accepted == 0 => this.error = Some(err),
                    // Staying open would invite starting the accepted ones again.
                    Some(err) => {
                        let failed = UiEffect::Toast {
                            tone: Tone::Critical,
                            message: format!("Started {accepted} of {total}: {err}"),
                        };
                        let rest = then
                            .into_iter()
                            .filter(|e| !matches!(e, UiEffect::Toast { .. }));
                        this.run_effects(std::iter::once(failed).chain(rest).collect(), window, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Applies an async `"plugin:ui-update"` push from the backend.
    pub fn apply_push(
        &mut self,
        update: UiPushUpdate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if update.session_id != self.session_id || self.closed {
            return;
        }
        if let Err(err) = update.validate() {
            self.error = Some(format!("{}: {err}", self.package_name));
            cx.notify();
            return;
        }
        if let Some(view) = update.view {
            self.sync_inputs(&view, window, cx);
            self.view = Some(view);
            self.error = None;
        }
        self.run_effects(update.effects, window, cx);
        cx.notify();
    }

    fn apply_rpc_reply(
        &mut self,
        reply: Result<Value, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match reply {
            Ok(raw) => match serde_json::from_value::<UiReply>(raw) {
                Ok(parsed) => match parsed.validate() {
                    Ok(()) => {
                        if let Some(view) = parsed.view {
                            self.sync_inputs(&view, window, cx);
                            self.view = Some(view);
                            self.error = None;
                        }
                        self.run_effects(parsed.effects, window, cx);
                    }
                    Err(err) => {
                        self.error =
                            Some(format!("{}: invalid UI reply ({err})", self.package_name));
                    }
                },
                Err(err) => {
                    self.error = Some(format!("{}: malformed UI reply ({err})", self.package_name));
                }
            },
            Err(err) => {
                self.error = Some(err);
            }
        }
        cx.notify();
    }

    fn run_effects(&mut self, effects: Vec<UiEffect>, window: &mut Window, cx: &mut Context<Self>) {
        let (jobs, effects): (Vec<_>, Vec<_>) = effects
            .into_iter()
            .partition(|e| matches!(e, UiEffect::StartJobs { .. }));
        for job in jobs {
            if let UiEffect::StartJobs {
                job_kind,
                requests,
                then,
            } = job
            {
                self.start_jobs(job_kind, requests, then, window, cx);
            }
        }
        if effects.is_empty() {
            return;
        }
        if effects.iter().any(|e| matches!(e, UiEffect::Close)) {
            self.notify_closed(cx);
        }
        cx.emit(DialogEvent::PluginEffects {
            package_id: self.package_id.clone(),
            effects,
        });
    }

    fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.close_select(window, cx) {
            cx.notify();
            return;
        }
        if let Some(view) = &self.view {
            if !view.can_close || view.busy || self.starting_job {
                return;
            }
            self.send_event(UiEvent::CloseRequest, window, cx);
        } else {
            self.notify_closed(cx);
            cx.emit(DialogEvent::Close);
        }
    }

    /// Synchronizes local `InputState` entities against the new `UiNode` tree.
    fn sync_inputs(&mut self, view: &UiView, window: &mut Window, cx: &mut Context<Self>) {
        let mut specs = Vec::new();
        let mut images = Vec::new();
        for node in fields(view) {
            collect_inputs(node, &mut specs, &mut images);
        }
        self.sync_thumbs(images, window, cx);
        let live: HashSet<String> = specs.iter().map(|s| s.id.clone()).collect();
        self.inputs.retain(|id, _| live.contains(id));

        for spec in specs {
            let recreate = self.inputs.get(&spec.id).is_some_and(|e| {
                e.masked != spec.masked
                    || e.write_only != spec.write_only
                    || e.multiline != spec.multiline
            });
            if recreate {
                self.inputs.remove(&spec.id);
            }
            let newer_queued = self
                .in_flight
                .iter()
                .chain(&self.outbox)
                .any(|e| matches!(e, UiEvent::Change { id, .. } if *id == spec.id));
            if let Some(entry) = self.inputs.get_mut(&spec.id) {
                if newer_queued {
                    continue;
                }
                if !spec.write_only && entry.last_server_value != spec.value {
                    let current = entry.state.value(cx);
                    if current != spec.value {
                        entry.state.set_value(spec.value.clone(), window, cx);
                    }
                    entry.last_server_value = spec.value;
                }
            } else {
                let id_for_sub = spec.id.clone();
                let write_only = spec.write_only;
                let (state, sub) = if spec.multiline && !spec.masked {
                    let area = cx.new(|cx| {
                        let mut st = TextareaState::new(window, cx);
                        if let Some(ph) = &spec.placeholder {
                            st = st.placeholder(ph.clone());
                        }
                        if !write_only && !spec.value.is_empty() {
                            st.set_value(spec.value.clone(), window, cx);
                        }
                        st
                    });
                    let sub = cx.subscribe_in(
                        &area,
                        window,
                        move |this, input, ev: &InputEvent, window, cx| {
                            if let InputEvent::Change = ev {
                                if write_only {
                                    return;
                                }
                                let val = input.read(cx).value().to_string();
                                if let Some(entry) = this.inputs.get_mut(&id_for_sub) {
                                    if entry.last_server_value == val {
                                        return;
                                    }
                                    entry.last_server_value = val.clone();
                                }
                                this.send_event(
                                    UiEvent::Change {
                                        id: id_for_sub.clone(),
                                        value: Value::String(val),
                                    },
                                    window,
                                    cx,
                                );
                            }
                        },
                    );
                    (FieldState::Area(area), sub)
                } else {
                    let line = cx.new(|cx| {
                        let mut st = InputState::new(window, cx);
                        if spec.masked {
                            st = st.masked(true);
                        }
                        if let Some(ph) = &spec.placeholder {
                            st = st.placeholder(ph.clone());
                        }
                        if !write_only && !spec.value.is_empty() {
                            st.set_value(spec.value.clone(), window, cx);
                        }
                        st
                    });
                    let sub = cx.subscribe_in(
                        &line,
                        window,
                        move |this, input, ev: &InputEvent, window, cx| match ev {
                            InputEvent::Change if !write_only => {
                                let val = input.read(cx).value().to_string();
                                if let Some(entry) = this.inputs.get_mut(&id_for_sub) {
                                    if entry.last_server_value == val {
                                        return;
                                    }
                                    entry.last_server_value = val.clone();
                                }
                                this.send_event(
                                    UiEvent::Change {
                                        id: id_for_sub.clone(),
                                        value: Value::String(val),
                                    },
                                    window,
                                    cx,
                                );
                            }
                            InputEvent::PressEnter { .. } if write_only => {
                                let val = input.read(cx).value().to_string();
                                input.update(cx, |st, cx| st.set_value(String::new(), window, cx));
                                this.send_event(
                                    UiEvent::Submit {
                                        id: id_for_sub.clone(),
                                        value: Value::String(val),
                                    },
                                    window,
                                    cx,
                                );
                            }
                            _ => {}
                        },
                    );
                    (FieldState::Line(line), sub)
                };
                if spec.autofocus {
                    match &state {
                        FieldState::Line(e) => e.update(cx, |st, cx| st.focus(window, cx)),
                        FieldState::Area(e) => e.update(cx, |st, cx| st.focus(window, cx)),
                    }
                }
                self.inputs.insert(
                    spec.id,
                    InputEntry {
                        state,
                        _sub: sub,
                        masked: spec.masked,
                        write_only,
                        multiline: spec.multiline,
                        last_server_value: if write_only {
                            String::new()
                        } else {
                            spec.value
                        },
                    },
                );
            }
        }
    }

    fn sync_thumbs(&mut self, images: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.thumbs.retain(|path, image| {
            let kept = images.contains(path);
            if let Some(image) = image.take_if(|_| !kept) {
                let _ = window.drop_image(image);
            }
            kept
        });
        for path in images {
            if self.thumbs.contains_key(&path) {
                continue;
            }
            self.thumbs.insert(path.clone(), None);
            let size = crate::domain::thumbnails::TileSize {
                display: TILE as u32,
                generate: 256,
                quality: 80,
            };
            let load = crate::model::thumbnails::load(path.clone(), size, Default::default());
            cx.spawn(async move |this, cx| {
                let Some(image) = load.await.and_then(crate::ui::thumbnails::render_image) else {
                    return;
                };
                let _ = this.update(cx, |this, cx| {
                    if let Some(slot) = this.thumbs.get_mut(&path) {
                        *slot = Some(image);
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }

    fn close_select(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some((field, _)) = self.find.take() {
            // The filter field goes away with the list: without this the
            // dialog's own keys (Escape, Ctrl+Enter) reach nothing.
            if field.focus_handle(cx).is_focused(window) {
                self.focus.focus(window, cx);
            }
        }
        self.open_context = false;
        self.open_select.take().is_some()
    }

    fn open_context_menu(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.close_select(window, cx);
        self.open_select = Some(id.to_string());
        self.open_context = true;
        cx.notify();
    }

    fn toggle_select(
        &mut self,
        id: &str,
        searchable: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let opening = self.open_context || self.open_select.as_deref() != Some(id);
        self.close_select(window, cx);
        if opening {
            self.open_select = Some(id.to_string());
            if searchable {
                let field = cx.new(|cx| InputState::new(window, cx).placeholder("Search\u{2026}"));
                field.update(cx, |field, cx| field.focus(window, cx));
                let sub = cx.subscribe_in(
                    &field,
                    window,
                    |this, _, ev: &InputEvent, window, cx| match ev {
                        InputEvent::Change => cx.notify(),
                        InputEvent::PressEnter { .. } => this.pick_first(window, cx),
                        _ => {}
                    },
                );
                self.find = Some((field, sub));
            }
        }
        cx.notify();
    }

    fn found(&self, option: &SelectOption, cx: &App) -> bool {
        let Some((field, _)) = &self.find else {
            return true;
        };
        let query = field.read(cx).value().trim().to_lowercase();
        [Some(&option.label), option.group.as_ref()]
            .into_iter()
            .flatten()
            .any(|text| text.to_lowercase().contains(&query))
    }

    /// Enter in the filter field chooses the first option still listed.
    fn pick_first(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, options)) = self.open_select.as_deref().and_then(|id| {
            let view = self.view.as_ref()?;
            fields(view).find_map(|node| find_select(node, id))
        }) else {
            return;
        };
        let Some(value) = options
            .iter()
            .find(|o| self.found(o, cx))
            .map(|o| o.value.clone())
        else {
            return;
        };
        let id = id.to_string();
        self.close_select(window, cx);
        self.send_event(
            UiEvent::Change {
                id,
                value: Value::String(value),
            },
            window,
            cx,
        );
        cx.notify();
    }

    fn render_tone_color(tone: Tone, tk: &Tokens) -> Hsla {
        match tone {
            Tone::Default => tk.c(|t| t.text_primary),
            Tone::Secondary => tk.c(|t| t.text_secondary),
            Tone::Muted => tk.c(|t| t.text_tertiary),
            Tone::Accent | Tone::Info => tk.c(|t| t.accent),
            Tone::Caution => tk.c(|t| t.caution),
            Tone::Critical => tk.c(|t| t.critical),
        }
    }

    fn render_badge(&self, badge: &Badge, tk: &Tokens) -> AnyElement {
        let fg = match badge.tone {
            Tone::Accent | Tone::Info => tk.c(|t| t.accent),
            Tone::Caution => tk.c(|t| t.caution),
            Tone::Critical => tk.c(|t| t.critical),
            _ => tk.c(|t| t.text_secondary),
        };
        let bg = match badge.tone {
            Tone::Accent | Tone::Info => tk.c(|t| t.accent.mix(t.background, 14.0)),
            Tone::Caution => tk.c(|t| t.caution.mix(t.background, 14.0)),
            Tone::Critical => tk.c(|t| t.critical.mix(t.background, 14.0)),
            _ => tk.c(|t| t.control_fill_secondary.over(t.background)),
        };
        div()
            .flex_none()
            .px(tk.px(8.))
            .py(tk.px(2.))
            .rounded_full()
            .bg(bg)
            .text_size(tk.text_px(11.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(fg)
            .child(badge.label.clone().test_text(badge.label.clone()))
            .into_any_element()
    }

    fn render_button(&self, btn: &ButtonNode, tk: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let id = SharedString::from(format!("ps-btn-{}", btn.id));
        let action_id = btn.id.clone();
        let starting = self.starting_job && btn.variant == ButtonVariant::Primary;
        let busy = btn.busy || starting;
        let enabled = !btn.disabled && !busy;
        let kind = match btn.variant {
            ButtonVariant::Primary => button::Kind::Primary,
            ButtonVariant::Danger => button::Kind::Danger,
            ButtonVariant::Secondary => button::Kind::Secondary,
            ButtonVariant::Ghost => button::Kind::Quiet,
        };
        let label = btn.label.clone();
        let el = button::sized_frame_enabled(
            id,
            button::Family::Modal,
            kind,
            button::Size::Regular,
            enabled,
            tk.t.background,
            tk,
        )
        .test_support()
        .when(btn.variant == ButtonVariant::Ghost, |d| {
            d.bg(transparent_black()).border_color(transparent_black())
        })
        .when(enabled, |d| {
            d.on_click(cx.listener(move |this, _, window, cx| {
                this.send_event(
                    UiEvent::Action {
                        id: action_id.clone(),
                        value: Value::Null,
                    },
                    window,
                    cx,
                );
            }))
        })
        .child(
            div()
                .flex()
                .items_center()
                .gap(tk.px(6.))
                .when(busy, |d| {
                    d.child(crate::ui::spinner::spinner(
                        SharedString::from(format!("ps-spin-{}", btn.id)),
                        crate::ui::spinner::Size::Mount,
                        tk,
                    ))
                })
                .child(label.clone().test_text(label)),
        );
        el.into_any_element()
    }

    fn render_banner(
        &self,
        idx: usize,
        banner: &BannerNode,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (border, bg, text_color) = match banner.tone {
            Tone::Critical => (
                tk.c(|t| t.critical.mix(t.background, 45.0)),
                tk.c(|t| t.critical.mix(t.background, 10.0)),
                tk.c(|t| t.critical),
            ),
            Tone::Caution => (
                tk.c(|t| t.caution.mix(t.background, 45.0)),
                tk.c(|t| t.caution.mix(t.background, 10.0)),
                tk.c(|t| t.text_primary),
            ),
            _ => (
                tk.c(|t| t.control_stroke.over(t.background)),
                tk.c(|t| t.card_secondary.over(t.background)),
                tk.c(|t| t.text_primary),
            ),
        };
        let actions: Vec<AnyElement> = banner
            .actions
            .iter()
            .map(|b| self.render_button(b, tk, cx))
            .collect();
        div()
            .id(SharedString::from(format!("ps-banner-{idx}")))
            .test_support()
            .w_full()
            .flex()
            .flex_col()
            .gap(tk.px(8.))
            .px(tk.px(12.))
            .py(tk.px(10.))
            .rounded(tk.radius(RADIUS_SM))
            .border_1()
            .border_color(border)
            .bg(bg)
            .child(
                div()
                    .text_size(tk.text_px(13.))
                    .text_color(text_color)
                    .child(banner.text.clone().test_text(banner.text.clone())),
            )
            .when(!actions.is_empty(), |d| {
                d.child(div().flex().flex_wrap().gap(tk.px(8.)).children(actions))
            })
            .into_any_element()
    }

    fn render_node(
        &self,
        node: &UiNode,
        tk: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match node {
            UiNode::Column { gap, children } => div()
                .w_full()
                .flex()
                .flex_col()
                .gap(tk.px(gap.unwrap_or(12.0)))
                .children(children.iter().map(|c| self.render_node(c, tk, window, cx)))
                .into_any_element(),
            UiNode::Row {
                gap,
                wrap,
                justify_between,
                children,
            } => div()
                .w_full()
                .flex()
                .items_center()
                .gap(tk.px(gap.unwrap_or(8.0)))
                .when(*wrap, |d| d.flex_wrap())
                .when(*justify_between, |d| d.justify_between())
                .children(children.iter().map(|c| self.render_node(c, tk, window, cx)))
                .into_any_element(),
            UiNode::SplitPane {
                left_width,
                left,
                left_footer,
                right,
            } => {
                let divider = tk.c(|t| t.divider.over(t.background));
                let lw = left_width.unwrap_or(220.0);
                div()
                    .w_full()
                    .flex()
                    .border_1()
                    .border_color(tk.c(|t| t.control_stroke.over(t.background)))
                    .rounded(tk.radius(RADIUS_SM))
                    .overflow_hidden()
                    .child(
                        div()
                            .w(tk.px(lw))
                            .flex_none()
                            .p(tk.px(10.))
                            .bg(tk.c(|t| t.card_secondary.over(t.background)))
                            .border_r_1()
                            .border_color(divider)
                            .flex()
                            .flex_col()
                            .gap(tk.px(10.))
                            .child(self.render_node(left, tk, window, cx))
                            .children(
                                left_footer
                                    .as_ref()
                                    .map(|node| self.render_node(node, tk, window, cx)),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .p(tk.px(16.))
                            .child(self.render_node(right, tk, window, cx)),
                    )
                    .into_any_element()
            }
            UiNode::Card {
                title,
                description,
                children,
            } => div()
                .w_full()
                .flex()
                .flex_col()
                .gap(tk.px(10.))
                .p(tk.px(14.))
                .border_1()
                .border_color(tk.c(|t| t.divider.over(t.background)))
                .rounded(tk.radius(8.))
                .bg(tk.c(|t| t.control_fill_tertiary.over(t.background)))
                .when_some(title.clone(), |d, t| {
                    d.child(
                        div()
                            .text_size(tk.text_px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(tk.c(|t| t.text_primary))
                            .child(t.clone().test_text(t)),
                    )
                })
                .when_some(description.clone(), |d, desc| {
                    d.child(
                        div()
                            .text_size(tk.text_px(12.))
                            .text_color(tk.c(|t| t.text_secondary))
                            .child(desc.clone().test_text(desc)),
                    )
                })
                .children(children.iter().map(|c| self.render_node(c, tk, window, cx)))
                .into_any_element(),
            UiNode::Divider => div()
                .w_full()
                .h(tk.px(1.))
                .bg(tk.c(|t| t.divider.over(t.background)))
                .into_any_element(),
            UiNode::EmptyState { title, body } => div()
                .w_full()
                .py(tk.px(24.))
                .flex()
                .flex_col()
                .items_center()
                .gap(tk.px(6.))
                .child(
                    div()
                        .text_size(tk.text_px(14.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tk.c(|t| t.text_primary))
                        .child(title.clone().test_text(title.clone())),
                )
                .when_some(body.clone(), |d, b| {
                    d.child(
                        div()
                            .max_w(tk.px(420.))
                            .text_center()
                            .text_size(tk.text_px(12.))
                            .text_color(tk.c(|t| t.text_secondary))
                            .child(b.clone().test_text(b)),
                    )
                })
                .into_any_element(),
            UiNode::Heading {
                text,
                subtitle,
                badge,
                trailing,
            } => div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(tk.px(12.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(tk.px(2.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(tk.px(8.))
                                .child(
                                    div()
                                        .text_size(tk.text_px(15.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(tk.c(|t| t.text_primary))
                                        .child(text.clone().test_text(text.clone())),
                                )
                                .children(badge.as_ref().map(|b| self.render_badge(b, tk))),
                        )
                        .when_some(subtitle.clone(), |d, sub| {
                            d.child(
                                div()
                                    .text_size(tk.text_px(12.))
                                    .text_color(tk.c(|t| t.text_secondary))
                                    .child(sub.clone().test_text(sub)),
                            )
                        }),
                )
                .when(!trailing.is_empty(), |d| {
                    d.child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(tk.px(8.))
                            .children(trailing.iter().map(|c| self.render_node(c, tk, window, cx))),
                    )
                })
                .into_any_element(),
            UiNode::Text { text, tone } => div()
                .w_full()
                .text_size(
                    tk.text_px(if matches!(tone, Tone::Secondary | Tone::Muted) {
                        12.
                    } else {
                        13.
                    }),
                )
                .text_color(Self::render_tone_color(*tone, tk))
                .child(text.clone().test_text(text.clone()))
                .into_any_element(),
            UiNode::Badge(badge) => self.render_badge(badge, tk),
            UiNode::Banner(banner) => self.render_banner(99, banner, tk, cx),
            UiNode::KeyValueList { rows } => div()
                .w_full()
                .flex()
                .flex_col()
                .gap(tk.px(6.))
                .children(rows.iter().map(|r| {
                    div()
                        .w_full()
                        .flex()
                        .justify_between()
                        .gap(tk.px(12.))
                        .child(
                            div()
                                .text_size(tk.text_px(12.))
                                .text_color(tk.c(|t| t.text_secondary))
                                .child(r.label.clone().test_text(r.label.clone())),
                        )
                        .child(
                            div()
                                .text_size(tk.text_px(12.))
                                .text_color(tk.c(|t| t.text_primary))
                                .child(r.value.clone().test_text(r.value.clone())),
                        )
                }))
                .into_any_element(),
            UiNode::Spinner { label } => div()
                .flex()
                .items_center()
                .gap(tk.px(8.))
                .child(crate::ui::spinner::spinner(
                    "ps-spinner",
                    crate::ui::spinner::Size::ProgressRow,
                    tk,
                ))
                .when_some(label.clone(), |d, l| {
                    d.child(
                        div()
                            .text_size(tk.text_px(12.))
                            .text_color(tk.c(|t| t.text_secondary))
                            .child(l.clone().test_text(l)),
                    )
                })
                .into_any_element(),
            UiNode::List {
                id,
                items,
                empty_text,
            } => self.render_list(id, items, empty_text.as_deref(), tk, cx),
            UiNode::TextInput {
                id,
                label,
                help,
                error,
                write_only,
                submit_label,
                secondary_action,
                disabled,
                multiline,
                compact,
                toolbar,
                ..
            } if *compact => {
                self.render_compact_input(id, label, *multiline, toolbar, *disabled, tk, window, cx)
            }
            UiNode::TextInput {
                id,
                label,
                help,
                error,
                write_only,
                submit_label,
                secondary_action,
                disabled,
                ..
            } => self.render_text_input(
                id,
                label,
                help.as_deref(),
                error.as_deref(),
                *write_only,
                submit_label.as_deref(),
                secondary_action.as_ref(),
                *disabled,
                tk,
                cx,
            ),
            UiNode::Select {
                id,
                label,
                value,
                options,
                disabled,
                compact,
                searchable,
                action,
                context_menu,
                ..
            } if *compact || *searchable || action.is_some() => {
                let current = options.iter().find(|o| o.value == *value);
                let trigger = Trigger {
                    id,
                    label,
                    text: current.map_or(value.as_str(), |o| o.label.as_str()),
                    look: if *compact { Look::Chip } else { Look::Field },
                    disabled: *disabled,
                };
                self.render_picker(
                    trigger,
                    Some(value),
                    options,
                    *searchable,
                    action.as_ref(),
                    context_menu,
                    tk,
                    window,
                    cx,
                )
            }
            UiNode::Menu {
                id,
                label,
                options,
                disabled,
            } => {
                let trigger = Trigger {
                    id,
                    label,
                    text: label,
                    look: Look::Button,
                    disabled: *disabled,
                };
                self.render_picker(trigger, None, options, false, None, &[], tk, window, cx)
            }
            UiNode::Select {
                id,
                label,
                value,
                options,
                help,
                disabled,
                ..
            } => self.render_select(
                id,
                label,
                value,
                options,
                help.as_deref(),
                *disabled,
                tk,
                window,
                cx,
            ),
            UiNode::Toggle {
                id,
                label,
                checked,
                description,
                disabled,
            } => {
                let toggle_id = SharedString::from(format!("ps-toggle-{id}"));
                let field_id = id.clone();
                let next = !*checked;
                let enabled = !*disabled;
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(tk.px(12.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(tk.px(2.))
                            .child(
                                div()
                                    .text_size(tk.text_px(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(tk.c(|t| t.text_primary))
                                    .child(label.clone().test_text(label.clone())),
                            )
                            .when_some(description.clone(), |d, desc| {
                                d.child(
                                    div()
                                        .text_size(tk.text_px(12.))
                                        .text_color(tk.c(|t| t.text_tertiary))
                                        .child(desc.clone().test_text(desc)),
                                )
                            }),
                    )
                    .child(
                        toggle(toggle_id, *checked, tk)
                            .test_support()
                            .when(!enabled, |d| d.opacity(0.5))
                            .when(enabled, |d| {
                                d.on_click(cx.listener(move |this, _, window, cx| {
                                    this.send_event(
                                        UiEvent::Change {
                                            id: field_id.clone(),
                                            value: Value::Bool(next),
                                        },
                                        window,
                                        cx,
                                    );
                                }))
                            }),
                    )
                    .into_any_element()
            }
            UiNode::NumberInput {
                id,
                label,
                value,
                min,
                max,
                step,
                help,
                disabled,
            } => self.render_number_input(
                id,
                label,
                *value,
                *min,
                *max,
                *step,
                help.as_deref(),
                *disabled,
                tk,
                cx,
            ),
            UiNode::Button(btn) => self.render_button(btn, tk, cx),
            UiNode::FileDropZone {
                id,
                label,
                hint,
                paths,
                accept_extensions,
                max_files,
                disabled,
                thumbnails,
                reorderable,
            } => self.render_file_drop_zone(
                id,
                label,
                hint.as_deref(),
                paths,
                accept_extensions,
                *max_files,
                *disabled,
                (*thumbnails, *reorderable && paths.len() > 1),
                tk,
                cx,
            ),
        }
    }

    fn render_list(
        &self,
        list_id: &str,
        items: &[ListItem],
        empty_text: Option<&str>,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if items.is_empty() {
            let msg = empty_text.unwrap_or("Nothing here yet.").to_string();
            return div()
                .py(tk.px(8.))
                .text_size(tk.text_px(12.))
                .text_color(tk.c(|t| t.text_tertiary))
                .child(msg.clone().test_text(msg))
                .into_any_element();
        }
        let hover = tk.c(|t| t.hover.over(t.background));
        let sel_bg = tk.c(|t| t.selection().over(t.background));
        let sel_border = tk.c(|t| t.control_stroke.over(t.background));
        div()
            .id(SharedString::from(format!("ps-list-{list_id}")))
            .test_support()
            .w_full()
            .flex()
            .flex_col()
            .gap(tk.px(4.))
            .children(items.iter().map(|item| {
                let lid = list_id.to_string();
                let iid = item.id.clone();
                let el_id = SharedString::from(format!("ps-item-{list_id}-{}", item.id));
                let enabled = !item.disabled;
                div()
                    .id(el_id)
                    .test_support()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(tk.px(2.))
                    .px(tk.px(10.))
                    .py(tk.px(8.))
                    .rounded(tk.radius(RADIUS_SM))
                    .border_1()
                    .border_color(if item.selected {
                        sel_border
                    } else {
                        transparent_black()
                    })
                    .when(item.selected, |d| d.bg(sel_bg))
                    .when(!item.selected && enabled, |d| d.hover(move |s| s.bg(hover)))
                    .when(enabled, |d| {
                        d.cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.send_event(
                                    UiEvent::Select {
                                        id: lid.clone(),
                                        item_id: iid.clone(),
                                    },
                                    window,
                                    cx,
                                );
                            }))
                    })
                    .when(!enabled, |d| d.opacity(0.5))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(tk.px(6.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(tk.text_px(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(tk.c(|t| t.text_primary))
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .child(item.title.clone().test_text(item.title.clone())),
                            )
                            .children(item.badge.as_ref().map(|b| self.render_badge(b, tk))),
                    )
                    .when_some(item.subtitle.clone(), |d, sub| {
                        d.child(
                            div()
                                .text_size(tk.text_px(11.))
                                .text_color(tk.c(|t| t.text_secondary))
                                .overflow_hidden()
                                .text_ellipsis()
                                .child(sub.clone().test_text(sub)),
                        )
                    })
            }))
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_text_input(
        &self,
        id: &str,
        label: &str,
        help: Option<&str>,
        error: Option<&str>,
        write_only: bool,
        submit_label: Option<&str>,
        secondary_action: Option<&ButtonNode>,
        disabled: bool,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(entry) = self.inputs.get(id) else {
            return div().into_any_element();
        };
        let field_el = match &entry.state {
            FieldState::Line(st) => TextField::new(
                SharedString::from(format!("ps-input-{id}")),
                Field::Modal,
                st,
            ),
            FieldState::Area(st) => TextField::area(
                SharedString::from(format!("ps-input-{id}")),
                Field::Modal,
                st,
                4,
            ),
        }
        .disabled(disabled)
        .flex_1()
        .min_w_0();

        let submit_btn = submit_label.map(|slabel| {
            let sid = id.to_string();
            let input = entry.state.clone();
            let btn_id = SharedString::from(format!("ps-submit-{id}"));
            let label_s = slabel.to_string();
            text_button(btn_id, label_s, tk)
                .test_support()
                .when(disabled, |d| d.opacity(0.5))
                .when(!disabled, |d| {
                    d.on_click(cx.listener(move |this, _, window, cx| {
                        if this.starting_job {
                            return;
                        }
                        let val = input.value(cx);
                        if write_only {
                            input.set_value(String::new(), window, cx);
                        }
                        this.send_event(
                            UiEvent::Submit {
                                id: sid.clone(),
                                value: Value::String(val),
                            },
                            window,
                            cx,
                        );
                    }))
                })
        });

        let secondary_btn = secondary_action.map(|b| self.render_button(b, tk, cx));

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(tk.px(4.))
            .child(
                div()
                    .text_size(tk.text_px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(tk.c(|t| t.text_primary))
                    .child(label.to_string().test_text(label.to_string())),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(tk.px(8.))
                    .child(field_el)
                    .children(submit_btn)
                    .children(secondary_btn),
            )
            .when_some(help, |d, h| {
                let h = h.to_string();
                d.child(
                    div()
                        .text_size(tk.text_px(11.))
                        .text_color(tk.c(|t| t.text_tertiary))
                        .child(h.clone().test_text(h)),
                )
            })
            .when_some(error, |d, e| {
                let e = e.to_string();
                d.child(
                    div()
                        .text_size(tk.text_px(12.))
                        .text_color(tk.c(|t| t.critical))
                        .child(e.clone().test_text(e)),
                )
            })
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_select(
        &self,
        id: &str,
        label: &str,
        current: &str,
        options: &[SelectOption],
        help: Option<&str>,
        disabled: bool,
        tk: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = !disabled && self.open_select.as_deref() == Some(id);
        let current_label = options
            .iter()
            .find(|o| o.value == current)
            .map(|o| o.label.clone())
            .unwrap_or_else(|| current.to_string());
        let trigger_id = ElementId::from(SharedString::from(format!("ps-select-{id}")));
        let list_id = ElementId::from(SharedString::from(format!("ps-select-list-{id}")));
        let opts: Vec<(ElementId, String, bool)> = options
            .iter()
            .map(|o| {
                (
                    ElementId::from(SharedString::from(format!("ps-opt-{id}-{}", o.value))),
                    o.label.clone(),
                    o.value == current,
                )
            })
            .collect();
        let values: Vec<String> = options.iter().map(|o| o.value.clone()).collect();
        let toggle_id = id.to_string();
        let pick_id = id.to_string();
        let control = dropdown(
            Dropdown {
                trigger: trigger_id,
                list: list_id,
                options: opts,
                label: current_label,
                open,
                max_width: None,
                fit_options: false,
                width: None,
                height: Some(32.),
            },
            tk,
            window,
            cx,
            move |this: &mut Self, cx| {
                if !disabled {
                    this.open_select = (this.open_select.as_deref() != Some(toggle_id.as_str()))
                        .then(|| toggle_id.clone());
                    cx.notify();
                }
            },
            move |this: &mut Self, ix, window, cx| {
                this.open_select = None;
                if let Some(val) = values.get(ix) {
                    this.send_event(
                        UiEvent::Change {
                            id: pick_id.clone(),
                            value: Value::String(val.clone()),
                        },
                        window,
                        cx,
                    );
                }
                cx.notify();
            },
        );
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(tk.px(4.))
            .when(disabled, |d| d.opacity(0.5))
            .child(
                div()
                    .text_size(tk.text_px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(tk.c(|t| t.text_primary))
                    .child(label.to_string().test_text(label.to_string())),
            )
            .child(control)
            .when_some(help, |d, h| {
                let h = h.to_string();
                d.child(
                    div()
                        .text_size(tk.text_px(11.))
                        .text_color(tk.c(|t| t.text_tertiary))
                        .child(h.clone().test_text(h)),
                )
            })
            .into_any_element()
    }

    /// A trigger with a list under it that can group, filter and end in an
    /// action. `current` is `None` for a menu, whose choices are actions.
    #[allow(clippy::too_many_arguments)]
    fn render_picker(
        &self,
        trigger: Trigger,
        current: Option<&str>,
        options: &[SelectOption],
        searchable: bool,
        action: Option<&ButtonNode>,
        context_menu: &[SelectOption],
        tk: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Trigger {
            id,
            label,
            text,
            look,
            disabled,
        } = trigger;
        let open = !disabled && self.open_select.as_deref() == Some(id);
        let is_menu = current.is_none();
        let hover = tk.c(|t| t.control_fill_secondary);
        let toggle_id = id.to_string();
        let menu_id = id.to_string();
        let text = text.to_string();
        let button = div()
            .id(SharedString::from(format!("ps-select-{id}")))
            .test_support()
            .flex()
            .items_center()
            .gap(tk.px(6.))
            .h(tk.px(if look == Look::Chip { 30. } else { 34. }))
            .px(tk.px(10.))
            .rounded(tk.radius(RADIUS_SM))
            .border_1()
            .border_color(if open {
                tk.c(|t| t.accent)
            } else {
                tk.c(|t| t.control_stroke)
            })
            .bg(tk.c(|t| t.control_fill))
            .text_size(tk.text_px(13.))
            .text_color(tk.c(|t| t.text_primary))
            .when(look != Look::Chip, |d| d.w_full())
            .when(look == Look::Button, |d| d.justify_center())
            .when(disabled, |d| d.opacity(0.5))
            .when(!disabled, |d| {
                d.cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.toggle_select(&toggle_id, searchable, window, cx)
                    }))
            })
            .when(!disabled && !context_menu.is_empty(), |d| {
                d.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, _, window, cx| {
                        this.open_context_menu(&menu_id, window, cx)
                    }),
                )
            })
            .when(is_menu, |d| {
                d.child(Icon::new(IconName::Plus).with_size(tk.px(14.)))
            })
            .child(
                div()
                    .min_w_0()
                    .when(look == Look::Field, |d| d.flex_1())
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(text.clone().test_text(text)),
            )
            .when(!is_menu, |d| {
                d.child(Icon::new(IconName::ChevronDown).with_size(tk.px(12.)))
            });
        let list = open.then(|| {
            if self.open_context {
                self.render_options(id, None, context_menu, None, tk, window, cx)
            } else {
                self.render_options(id, current, options, action, tk, window, cx)
            }
        });
        div()
            .flex()
            .flex_col()
            .gap(tk.px(4.))
            .when(look == Look::Chip, |d| d.flex_none())
            .when(look != Look::Chip, |d| d.w_full())
            .when(look == Look::Field, |d| {
                d.child(
                    div()
                        .text_size(tk.text_px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tk.c(|t| t.text_primary))
                        .child(label.to_string().test_text(label.to_string())),
                )
            })
            // The list floats from where its empty wrapper sits: right under
            // the trigger.
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(button)
                    .children(list.map(|list| div().child(list))),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_options(
        &self,
        id: &str,
        current: Option<&str>,
        options: &[SelectOption],
        action: Option<&ButtonNode>,
        tk: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let shown: Vec<&SelectOption> = options.iter().filter(|o| self.found(o, cx)).collect();
        let muted = tk.c(|t| t.text_tertiary);
        let row = |row_id: String| {
            let hover = tk.c(|t| t.hover.over(t.background));
            div()
                .id(SharedString::from(row_id))
                .test_support()
                .flex()
                .flex_none()
                .items_center()
                .gap(tk.px(12.))
                .px(tk.px(10.))
                .py(tk.px(6.))
                .rounded(tk.radius(4.))
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
        };
        let heading = |text: &str| {
            div()
                .px(tk.px(10.))
                .pt(tk.px(8.))
                .pb(tk.px(2.))
                .text_size(tk.text_px(11.))
                .text_color(muted)
                .child(text.to_string().test_text(text.to_string()))
        };
        let mut rows: Vec<AnyElement> = Vec::new();
        for (i, o) in shown.iter().enumerate() {
            if let Some(group) = o.group.as_deref() {
                if i == 0 || shown[i - 1].group.as_deref() != Some(group) {
                    rows.push(heading(group).into_any_element());
                }
            }
            let selected = current == Some(o.value.as_str());
            let is_menu = current.is_none();
            let (field, value) = (id.to_string(), o.value.clone());
            rows.push(
                row(format!("ps-opt-{id}-{}", o.value))
                    .when(selected, |d| {
                        d.bg(tk.c(|t| t.selection().over(t.background)))
                            .font_weight(FontWeight::MEDIUM)
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.close_select(window, cx);
                        let (id, value) = (field.clone(), Value::String(value.clone()));
                        let event = if is_menu {
                            UiEvent::Action { id, value }
                        } else {
                            UiEvent::Change { id, value }
                        };
                        this.send_event(event, window, cx);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex_1()
                            .whitespace_nowrap()
                            .child(o.label.clone().test_text(o.label.clone())),
                    )
                    .children(o.note.clone().map(|note| {
                        div()
                            .flex_none()
                            .text_size(tk.text_px(11.))
                            .text_color(muted)
                            .child(note.clone().test_text(note))
                    }))
                    .into_any_element(),
            );
        }
        if shown.is_empty() {
            rows.push(heading("No matches").into_any_element());
        }
        let footer = action.map(|btn| {
            let (action_id, label) = (btn.id.clone(), btn.label.clone());
            div()
                .flex_none()
                .pt(tk.px(4.))
                .mt(tk.px(4.))
                .border_t_1()
                .border_color(tk.c(|t| t.divider.over(t.background)))
                .child(
                    row(format!("ps-btn-{}", btn.id))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.close_select(window, cx);
                            this.send_event(
                                UiEvent::Action {
                                    id: action_id.clone(),
                                    value: Value::Null,
                                },
                                window,
                                cx,
                            );
                            cx.notify();
                        }))
                        .child(label.clone().test_text(label)),
                )
        });
        let room = window.viewport_size().height - px(16.);
        let open_id = id.to_string();
        deferred(
            anchored().snap_to_window_with_margin(px(8.)).child(
                div()
                    .id(SharedString::from(format!("ps-select-list-{id}")))
                    .test_support()
                    .occlude()
                    .flex()
                    .flex_col()
                    .mt(tk.px(4.))
                    .min_w(tk.px(if self.find.is_some() { 300. } else { 180. }))
                    .max_h(tk.px(360.).min(room))
                    .p(tk.px(4.))
                    .rounded(tk.radius(RADIUS_SM))
                    .bg(tk.c(|t| t.background))
                    .border_1()
                    .border_color(tk.c(|t| t.surface_stroke.over(t.background)))
                    .shadow_lg()
                    .text_size(tk.text_px(13.))
                    .text_color(tk.c(|t| t.text_primary))
                    .on_mouse_down_out(crate::ui::modal::outside_press(cx.listener(
                        move |this, _, window, cx| {
                            if this.open_select.as_deref() == Some(open_id.as_str()) {
                                this.close_select(window, cx);
                                cx.notify();
                            }
                        },
                    )))
                    .children(self.find.as_ref().map(|(field, _)| {
                        div().flex_none().pb(tk.px(4.)).child(
                            TextField::new("ps-select-find", Field::PluginsSearch, field).w_full(),
                        )
                    }))
                    .child(
                        div()
                            .id(SharedString::from(format!("ps-select-rows-{id}")))
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .children(rows),
                    )
                    .children(footer),
            ),
        )
        .with_priority(1)
        .into_any_element()
    }

    /// A field without a label row: one line has its label beside it, several
    /// lines hold a toolbar in the same frame.
    #[allow(clippy::too_many_arguments)]
    fn render_compact_input(
        &self,
        id: &str,
        label: &str,
        multiline: bool,
        toolbar: &[UiNode],
        disabled: bool,
        tk: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(entry) = self.inputs.get(id) else {
            return div().into_any_element();
        };
        let input_id = SharedString::from(format!("ps-input-{id}"));
        match &entry.state {
            FieldState::Area(st) if multiline => div()
                .w_full()
                .flex()
                .flex_col()
                .rounded(tk.radius(8.))
                .border_1()
                .border_color(tk.c(|t| t.control_stroke))
                .bg(tk.c(|t| t.control_fill))
                .child(
                    TextField::area(input_id, Field::Modal, st, 5)
                        .disabled(disabled)
                        .w_full()
                        .border_color(transparent_black())
                        .bg(transparent_black()),
                )
                .when(!toolbar.is_empty(), |d| {
                    d.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(tk.px(6.))
                            .p(tk.px(8.))
                            .children(toolbar.iter().map(|n| self.render_node(n, tk, window, cx))),
                    )
                })
                .into_any_element(),
            FieldState::Line(st) => div()
                .flex()
                .flex_none()
                .items_center()
                .gap(tk.px(8.))
                .child(
                    div()
                        .text_size(tk.text_px(12.))
                        .text_color(tk.c(|t| t.text_secondary))
                        .child(label.to_string().test_text(label.to_string())),
                )
                .child(
                    TextField::new(input_id, Field::Settings, st)
                        .disabled(disabled)
                        .w(tk.px(180.)),
                )
                .into_any_element(),
            FieldState::Area(_) => div().into_any_element(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_number_input(
        &self,
        id: &str,
        label: &str,
        value: f64,
        min: f64,
        max: f64,
        step: f64,
        help: Option<&str>,
        disabled: bool,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let dec_ok = !disabled && value - step >= min - 1e-9;
        let inc_ok = !disabled && value + step <= max + 1e-9;
        let dec_id = id.to_string();
        let inc_id = id.to_string();
        let shown = if (value - value.round()).abs() < 1e-6 {
            format!("{}", value.round() as i64)
        } else {
            format!("{value:.2}")
        };
        let step_btn = |dir: &str, icon: IconName, ok: bool, next: f64, fid: String| {
            let bid = SharedString::from(format!("ps-num-{dir}-{fid}"));
            div()
                .id(bid)
                .test_support()
                .size(tk.px(28.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(tk.radius(RADIUS_SM))
                .border_1()
                .border_color(tk.c(|t| t.control_stroke))
                .bg(tk.c(|t| t.control_fill))
                .text_color(tk.c(|t| t.text_secondary))
                .when(!ok, |d| d.opacity(0.4))
                .when(ok, |d| {
                    d.cursor_pointer()
                        .hover(|s| s.bg(tk.c(|t| t.control_fill_secondary)))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.send_event(
                                UiEvent::Change {
                                    id: fid.clone(),
                                    value: json!(next),
                                },
                                window,
                                cx,
                            );
                        }))
                })
                .child(Icon::new(icon).with_size(tk.px(14.)))
        };
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(tk.px(4.))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(tk.px(12.))
                    .child(
                        div()
                            .text_size(tk.text_px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(tk.c(|t| t.text_primary))
                            .child(label.to_string().test_text(label.to_string())),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(tk.px(6.))
                            .child(step_btn(
                                "dec",
                                IconName::Minus,
                                dec_ok,
                                (value - step).max(min),
                                dec_id,
                            ))
                            .child(
                                div()
                                    .min_w(tk.px(52.))
                                    .text_center()
                                    .text_size(tk.text_px(13.))
                                    .text_color(tk.c(|t| t.text_primary))
                                    .child(shown.clone().test_text(shown)),
                            )
                            .child(step_btn(
                                "inc",
                                IconName::Plus,
                                inc_ok,
                                (value + step).min(max),
                                inc_id,
                            )),
                    ),
            )
            .when_some(help, |d, h| {
                let h = h.to_string();
                d.child(
                    div()
                        .text_size(tk.text_px(11.))
                        .text_color(tk.c(|t| t.text_tertiary))
                        .child(h.clone().test_text(h)),
                )
            })
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_file_drop_zone(
        &self,
        id: &str,
        label: &str,
        hint: Option<&str>,
        paths: &[String],
        accept: &[String],
        max_files: Option<usize>,
        disabled: bool,
        (thumbnails, reorderable): (bool, bool),
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let zid = id.to_string();
        let pid = id.to_string();
        let extensions: Vec<String> = accept
            .iter()
            .map(|e| e.trim().trim_start_matches('.').to_ascii_lowercase())
            .filter(|e| !e.is_empty())
            .collect();
        let can_add = !disabled && max_files.is_none_or(|limit| paths.len() < limit);
        let multiple = max_files != Some(1);
        let pick_title = format!("Choose files for {label}");
        let zone = div()
            .id(SharedString::from(format!("ps-drop-{id}")))
            .test_support()
            .w_full()
            .flex()
            .rounded(tk.radius(8.))
            .when(!disabled, |d| {
                let eid = zid.clone();
                let fill = tk.c(|t| t.accent.mix(t.background, 14.0));
                d.drag_over::<ExternalPaths>(move |s, _, _, _| s.bg(fill))
                    .drag_over::<EntryDrag>(move |s, _, _, _| s.bg(fill))
                    .on_drop(
                        cx.listener(move |this, dropped: &ExternalPaths, window, cx| {
                            cx.stop_propagation();
                            this.drop_files(&zid, dropped.paths(), window, cx);
                        }),
                    )
                    .on_drop(cx.listener(move |this, dragged: &EntryDrag, window, cx| {
                        cx.stop_propagation();
                        crate::ui::mutations::drag_ended(cx);
                        this.drop_files(&eid, dragged.paths(), window, cx);
                    }))
            });
        if thumbnails {
            let tiles = paths
                .iter()
                .enumerate()
                .map(|(i, path)| {
                    let movable = (reorderable && !disabled).then_some(paths);
                    self.render_tile(id, i, path, disabled, movable, tk, cx)
                })
                .collect::<Vec<_>>();
            let add = can_add.then(|| {
                let (pick_id, title, extensions) = (pid.clone(), pick_title.clone(), extensions);
                let hover = tk.c(|t| t.hover.over(t.background));
                div()
                    .id(SharedString::from(format!("ps-drop-pick-{id}")))
                    .test_support()
                    .flex_none()
                    .size(tk.px(TILE))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(tk.px(6.))
                    .rounded(tk.radius(8.))
                    .border_1()
                    .border_dashed()
                    .border_color(tk.c(|t| t.text_tertiary))
                    .text_size(tk.text_px(12.))
                    .text_color(tk.c(|t| t.text_secondary))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.pick_files(
                            &pick_id,
                            title.clone(),
                            multiple,
                            extensions.clone(),
                            window,
                            cx,
                        )
                    }))
                    .child(Icon::new(IconName::Plus).with_size(tk.px(16.)))
                    .child(label.to_string().test_text(label.to_string()))
            });
            return zone
                .flex_wrap()
                .gap(tk.px(10.))
                .children(tiles)
                .children(add)
                .into_any_element();
        }
        zone.flex_col()
            .gap(tk.px(6.))
            .p(tk.px(10.))
            .rounded(tk.radius(RADIUS_SM))
            .border_1()
            .border_color(tk.c(|t| t.control_stroke.over(t.background)))
            .bg(tk.c(|t| t.card_secondary.over(t.background)))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(tk.px(8.))
                    .child(
                        div()
                            .text_size(tk.text_px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(tk.c(|t| t.text_primary))
                            .child(label.to_string().test_text(label.to_string())),
                    )
                    .when(can_add, |d| {
                        let pick_extensions = extensions.clone();
                        let pick_id = pid.clone();
                        let title = pick_title.clone();
                        d.child(
                            text_button(
                                SharedString::from(format!("ps-drop-pick-{id}")),
                                "Add files\u{2026}",
                                tk,
                            )
                            .test_support()
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.pick_files(
                                        &pick_id,
                                        title.clone(),
                                        multiple,
                                        pick_extensions.clone(),
                                        window,
                                        cx,
                                    )
                                },
                            )),
                        )
                    }),
            )
            .when_some(hint, |d, h| {
                let h = h.to_string();
                d.child(
                    div()
                        .text_size(tk.text_px(11.))
                        .text_color(tk.c(|t| t.text_tertiary))
                        .child(h.clone().test_text(h)),
                )
            })
            .children(paths.iter().enumerate().map(|(i, path)| {
                let name = path.rsplit(['/', '\\']).next().unwrap_or(path).to_string();
                let rid = id.to_string();
                let rpath = path.clone();
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(tk.px(8.))
                    .px(tk.px(8.))
                    .py(tk.px(4.))
                    .rounded(tk.radius(RADIUS_SM))
                    .bg(tk.c(|t| t.control_fill.over(t.background)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(tk.text_px(12.))
                            .text_color(tk.c(|t| t.text_primary))
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(name.clone().test_text(name)),
                    )
                    .when(!disabled, |d| {
                        d.child(
                            div()
                                .id(SharedString::from(format!("ps-drop-rm-{id}-{i}")))
                                .test_support()
                                .cursor_pointer()
                                .text_size(tk.text_px(12.))
                                .text_color(tk.c(|t| t.text_secondary))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.send_event(
                                        UiEvent::RemoveFile {
                                            id: rid.clone(),
                                            path: rpath.clone(),
                                        },
                                        window,
                                        cx,
                                    );
                                }))
                                .child("\u{00D7}"),
                        )
                    })
            }))
            .into_any_element()
    }

    fn drop_files(
        &mut self,
        zone: &str,
        paths: &[std::path::PathBuf],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let paths: Vec<String> = (paths.iter())
            .map(|p| crate::domain::wire::to_wire(p))
            .collect();
        if !paths.is_empty() {
            let id = zone.to_string();
            self.send_event(UiEvent::DropFiles { id, paths }, window, cx);
        }
    }

    fn pick_files(
        &mut self,
        field: &str,
        title: String,
        multiple: bool,
        extensions: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let request = crate::domain::file_picker::PickerRequest {
            title,
            multiple,
            folder: self.context.directory.clone(),
            extensions,
            ..Default::default()
        };
        let Ok((picked, _)) = crate::ui::open_file_picker(request, Some(window.bounds()), cx)
        else {
            return;
        };
        let id = field.to_string();
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Some(paths)) = picked.await {
                if !paths.is_empty() {
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.send_event(UiEvent::DropFiles { id, paths }, window, cx);
                    });
                }
            }
        })
        .detach();
    }

    /// One image: its picture, or its name until (or unless) there is one.
    /// With `movable` (every image of the zone) it can be dragged onto another
    /// to take its place, or moved with Left and Right, and says which
    /// it is.
    #[allow(clippy::too_many_arguments)]
    fn render_tile(
        &self,
        id: &str,
        index: usize,
        path: &str,
        disabled: bool,
        movable: Option<&[String]>,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
        let name = crate::domain::wire::display(name).to_string();
        let (field, wire) = (id.to_string(), path.to_string());
        let picture = self.thumbs.get(path).cloned().flatten();
        let accent = tk.c(|t| t.accent);
        div()
            // By path, so the keyboard stays on an image that moves.
            .id(SharedString::from(format!("ps-tile-{id}-{path}")))
            .test_support()
            .when_some(movable, |d, paths| {
                let drag = TileDrag {
                    zone: format!("{}:{id}", self.session_id),
                    index,
                };
                let ghost = picture.clone();
                let zone = drag.zone.clone();
                let (paths, keyed) = (paths.to_vec(), paths.to_vec());
                let (field, keyed_field) = (id.to_string(), id.to_string());
                d.focusable()
                    .tab_index(0)
                    .cursor_grab()
                    .focus_visible(move |s| s.border_2().border_color(accent))
                    .drag_over::<TileDrag>(move |s, drag, _, _| {
                        if drag.zone == zone {
                            s.border_2().border_color(accent)
                        } else {
                            s
                        }
                    })
                    .on_drag(drag.clone(), move |_, _, _, cx| {
                        let picture = ghost.clone();
                        cx.new(|_| TileGhost(picture))
                    })
                    .on_drop(cx.listener(move |this, from: &TileDrag, window, cx| {
                        if from.zone == drag.zone {
                            this.move_file(&field, &paths, from.index, index, window, cx);
                        }
                    }))
                    .on_key_down(cx.listener(move |this, e: &KeyDownEvent, window, cx| {
                        let to = match e.keystroke.key.as_str() {
                            "left" => index.checked_sub(1),
                            "right" => Some(index + 1),
                            _ => return,
                        };
                        if let Some(to) = to.filter(|_| !e.keystroke.modifiers.modified()) {
                            cx.stop_propagation();
                            this.move_file(&keyed_field, &keyed, index, to, window, cx);
                        }
                    }))
            })
            .relative()
            .flex_none()
            .size(tk.px(TILE))
            .rounded(tk.radius(8.))
            .overflow_hidden()
            .bg(tk.c(|t| t.control_fill_secondary.over(t.background)))
            .child(match picture {
                Some(image) => img(image)
                    .size_full()
                    .rounded(tk.radius(8.))
                    .object_fit(ObjectFit::Cover)
                    .into_any_element(),
                None => div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .p(tk.px(8.))
                    .text_size(tk.text_px(11.))
                    .text_color(tk.c(|t| t.text_secondary))
                    .child(name.clone().test_text(name))
                    .into_any_element(),
            })
            .when(movable.is_some(), |d| {
                let number = (index + 1).to_string();
                d.child(
                    div()
                        .absolute()
                        .left(tk.px(4.))
                        .bottom(tk.px(4.))
                        .px(tk.px(6.))
                        .rounded_full()
                        .bg(tk.c(|t| t.background))
                        .text_size(tk.text_px(11.))
                        .text_color(tk.c(|t| t.text_primary))
                        .child(number.clone().test_text(number)),
                )
            })
            .when(!disabled, |d| {
                d.child(
                    div()
                        .id(SharedString::from(format!("ps-drop-rm-{id}-{index}")))
                        .test_support()
                        .absolute()
                        .top(tk.px(4.))
                        .right(tk.px(4.))
                        .size(tk.px(22.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(tk.c(|t| t.background))
                        .text_color(tk.c(|t| t.text_primary))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.send_event(
                                UiEvent::RemoveFile {
                                    id: field.clone(),
                                    path: wire.clone(),
                                },
                                window,
                                cx,
                            );
                        }))
                        .child(Icon::new(IconName::Close).with_size(tk.px(12.))),
                )
            })
            .into_any_element()
    }

    fn move_file(
        &mut self,
        zone: &str,
        paths: &[String],
        from: usize,
        to: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(paths) = moved(paths, from, to) {
            let id = zone.to_string();
            self.send_event(UiEvent::ReorderFiles { id, paths }, window, cx);
        }
    }

    /// Ctrl/Cmd+Enter presses the footer's enabled primary button.
    fn submit_primary(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.view.as_ref().and_then(|v| {
            v.footer.as_ref()?.actions.iter().find_map(|b| {
                (b.variant == ButtonVariant::Primary && !b.disabled && !b.busy)
                    .then(|| b.id.clone())
            })
        });
        if let Some(id) = id {
            self.send_action(&id, Value::Null, window, cx);
        }
    }

    /// A split pane that is a fixed-height dialog's whole body: each side
    /// scrolls by itself between the header and the footer. `notices` head the
    /// right side.
    fn render_filling_split(
        &self,
        (left_width, left, left_footer, right): (f32, &UiNode, Option<&UiNode>, &UiNode),
        notices: Vec<AnyElement>,
        tk: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let divider = tk.c(|t| t.divider.over(t.background));
        div()
            .id("plugin-surface-body")
            .test_support()
            .flex_1()
            .min_h_0()
            .flex()
            .child(
                div()
                    .w(tk.px(left_width))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(tk.px(10.))
                    .p(tk.px(12.))
                    .border_r_1()
                    .border_color(divider)
                    .child(
                        div()
                            .id("plugin-surface-left")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .child(self.render_node(left, tk, window, cx)),
                    )
                    .children(left_footer.map(|n| self.render_node(n, tk, window, cx))),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(
                        div()
                            .id("plugin-surface-right")
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .p(tk.px(20.))
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .flex_col()
                                    .gap(tk.px(12.))
                                    .children(notices)
                                    .child(self.render_node(right, tk, window, cx)),
                            ),
                    )
                    .child(crate::ui::scrollbar::vertical(
                        "plugin-surface-vbar",
                        &self.scroll,
                        tk,
                    )),
            )
            .into_any_element()
    }

    fn render_footer(
        &self,
        footer: &FooterNode,
        tk: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let divider = tk.c(|t| t.divider.over(t.background));
        div()
            .id("plugin-surface-footer")
            .test_support()
            .flex_none()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap(tk.px(12.))
            .px(tk.px(20.))
            .py(tk.px(12.))
            .border_t_1()
            .border_color(divider)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(tk.px(8.))
                    .children(
                        footer
                            .leading
                            .iter()
                            .map(|n| self.render_node(n, tk, window, cx)),
                    )
                    .when(footer.dirty, |d| {
                        d.child(div().size(tk.px(7.)).rounded_full().bg(tk.c(|t| t.accent)))
                    })
                    .when_some(footer.status.clone(), |d, s| {
                        d.child(
                            div()
                                .text_size(tk.text_px(12.))
                                .text_color(tk.c(|t| t.text_secondary))
                                .child(s.clone().test_text(s)),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(tk.px(8.))
                    .children(footer.actions.iter().map(|b| self.render_button(b, tk, cx))),
            )
            .into_any_element()
    }
}

/// An image tile's side in design px.
const TILE: f32 = 104.;

/// An image of a reorderable drop zone being dragged within it.
#[derive(Clone)]
struct TileDrag {
    /// The session and field, so it lands in no other zone.
    zone: String,
    index: usize,
}

struct TileGhost(Option<std::sync::Arc<RenderImage>>);

impl Render for TileGhost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = Tokens::get(cx);
        div()
            .size(tk.px(TILE * 0.7))
            .rounded(tk.radius(8.))
            .overflow_hidden()
            .opacity(0.85)
            .bg(tk.c(|t| t.control_fill_secondary.over(t.background)))
            .children(
                self.0
                    .clone()
                    .map(|image| img(image).size_full().object_fit(ObjectFit::Cover)),
            )
    }
}

/// `paths` with the one at `from` moved to position `to`; `None` when that
/// changes nothing or there is no such position.
fn moved(paths: &[String], from: usize, to: usize) -> Option<Vec<String>> {
    if from == to || from >= paths.len() || to >= paths.len() {
        return None;
    }
    let mut paths = paths.to_vec();
    let path = paths.remove(from);
    paths.insert(to, path);
    Some(paths)
}

/// How a [`PluginSurfaceView::render_picker`] trigger is drawn.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Look {
    Chip,
    Field,
    Button,
}

struct Trigger<'a> {
    id: &'a str,
    label: &'a str,
    text: &'a str,
    look: Look,
    disabled: bool,
}

struct InputSpec {
    id: String,
    value: String,
    placeholder: Option<String>,
    masked: bool,
    write_only: bool,
    multiline: bool,
    autofocus: bool,
}

/// The children of `node`, for walks over the tree.
fn children(node: &UiNode) -> Vec<&UiNode> {
    match node {
        UiNode::Column { children, .. }
        | UiNode::Row { children, .. }
        | UiNode::Card { children, .. } => children.iter().collect(),
        UiNode::SplitPane {
            left,
            left_footer,
            right,
            ..
        } => [Some(left), left_footer.as_ref(), Some(right)]
            .into_iter()
            .flatten()
            .map(|n| &**n)
            .collect(),
        UiNode::Heading { trailing, .. } => trailing.iter().collect(),
        UiNode::TextInput { toolbar, .. } => toolbar.iter().collect(),
        _ => Vec::new(),
    }
}

/// The parts of a view that hold fields: its body and the footer's start.
fn fields(view: &UiView) -> impl Iterator<Item = &UiNode> {
    std::iter::once(&view.body).chain(view.footer.iter().flat_map(|f| &f.leading))
}

fn find_select<'a>(node: &'a UiNode, id: &str) -> Option<(&'a str, &'a [SelectOption])> {
    match node {
        UiNode::Select {
            id: own, options, ..
        } if own == id => Some((own, options)),
        _ => children(node).into_iter().find_map(|n| find_select(n, id)),
    }
}

/// The text fields under `node`, and the files it shows as image tiles.
fn collect_inputs(node: &UiNode, out: &mut Vec<InputSpec>, images: &mut Vec<String>) {
    match node {
        UiNode::TextInput {
            id,
            value,
            placeholder,
            masked,
            write_only,
            multiline,
            autofocus,
            ..
        } => out.push(InputSpec {
            id: id.clone(),
            value: value.clone(),
            placeholder: placeholder.clone(),
            masked: *masked,
            write_only: *write_only,
            multiline: *multiline,
            autofocus: *autofocus,
        }),
        UiNode::FileDropZone {
            paths,
            thumbnails: true,
            ..
        } => images.extend(paths.iter().cloned()),
        _ => {}
    }
    for child in children(node) {
        collect_inputs(child, out, images);
    }
}

impl Render for PluginSurfaceView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = Tokens::get(cx);
        let divider = tk.c(|t| t.divider.over(t.background));
        let title = self
            .view
            .as_ref()
            .map(|v| v.title.clone())
            .unwrap_or_else(|| self.default_title.clone());
        let subtitle = self.view.as_ref().and_then(|v| v.subtitle.clone());
        let width = self
            .view
            .as_ref()
            .and_then(|v| v.width)
            .unwrap_or(self.default_width);
        let vp = window.viewport_size();
        let card_w = (f32::from(vp.width) * 0.92 / tk.scale).min(width);
        let can_close = self
            .view
            .as_ref()
            .map(|v| v.can_close && !v.busy)
            .unwrap_or(true);

        let header = div()
            .id("plugin-surface-header")
            .test_support()
            .flex_none()
            .w_full()
            .flex()
            .items_start()
            .justify_between()
            .gap(tk.px(12.))
            .px(tk.px(20.))
            .py(tk.px(16.))
            .border_b_1()
            .border_color(divider)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(tk.px(2.))
                    .child(
                        div()
                            .text_size(tk.text_px(18.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(tk.c(|t| t.text_primary))
                            .child(title.clone().test_text(title)),
                    )
                    .when_some(subtitle, |d, sub| {
                        d.child(
                            div()
                                .text_size(tk.text_px(12.))
                                .text_color(tk.c(|t| t.text_secondary))
                                .child(sub.clone().test_text(sub)),
                        )
                    }),
            )
            .children(
                self.view
                    .iter()
                    .flat_map(|v| &v.header_actions)
                    .map(|b| self.render_button(b, &tk, cx)),
            )
            .child(
                close_button(
                    "plugin-surface-close",
                    &tk,
                    cx.listener(|this, _, window, cx| this.request_close(window, cx)),
                )
                .when(!can_close, |d| d.opacity(0.4))
                .test_support(),
            );

        let mut fills = false;
        let body_content: AnyElement = if self.loading && self.view.is_none() {
            div()
                .py(tk.px(24.))
                .flex()
                .items_center()
                .gap(tk.px(8.))
                .child(crate::ui::spinner::spinner(
                    "ps-loading-spinner",
                    crate::ui::spinner::Size::ProgressRow,
                    &tk,
                ))
                .child(
                    div()
                        .text_size(tk.text_px(13.))
                        .text_color(tk.c(|t| t.text_secondary))
                        .child("Loading\u{2026}".test_text("Loading\u{2026}")),
                )
                .into_any_element()
        } else if let Some(view) = self.view.clone() {
            let mut banners: Vec<AnyElement> = view
                .banners
                .iter()
                .enumerate()
                .map(|(i, b)| self.render_banner(i, b, &tk, cx))
                .collect();
            let err_banner = self.error.as_ref().map(|e| {
                self.render_banner(
                    90,
                    &BannerNode {
                        tone: Tone::Critical,
                        text: e.clone(),
                        actions: vec![],
                    },
                    &tk,
                    cx,
                )
            });
            banners.splice(0..0, err_banner);
            match &view.body {
                UiNode::SplitPane {
                    left_width,
                    left,
                    left_footer,
                    right,
                } if view.height.is_some() && !self.embedded => {
                    fills = true;
                    self.render_filling_split(
                        (
                            left_width.unwrap_or(220.),
                            left,
                            left_footer.as_deref(),
                            right,
                        ),
                        banners,
                        &tk,
                        window,
                        cx,
                    )
                }
                body => div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(tk.px(12.))
                    .children(banners)
                    .child(self.render_node(body, &tk, window, cx))
                    .into_any_element(),
            }
        } else {
            let err = self
                .error
                .clone()
                .unwrap_or_else(|| "Could not open plugin surface.".into());
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(tk.px(12.))
                .child(self.render_banner(
                    0,
                    &BannerNode {
                        tone: Tone::Critical,
                        text: err,
                        actions: vec![],
                    },
                    &tk,
                    cx,
                ))
                .child(
                    div().flex().child(
                        text_button("ps-retry-open", "Retry", &tk)
                            .test_support()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_session(window, cx);
                            })),
                    ),
                )
                .into_any_element()
        };

        let footer_el = self
            .view
            .as_ref()
            .and_then(|v| v.footer.as_ref())
            .map(|f| self.render_footer(f, &tk, window, cx));

        let gutter = crate::ui::scrollbar::shows(&self.scroll, true);
        let body = if fills {
            body_content
        } else {
            div()
                .id("plugin-surface-body")
                .test_support()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .p(tk.px(20.))
                .pr(tk.px(if gutter {
                    20. + tk.scrollbar().gutter
                } else {
                    20.
                }))
                .child(body_content)
                .into_any_element()
        };

        if self.embedded {
            return div()
                .id("plugin-surface-embedded")
                .test_support()
                .size_full()
                .min_h_0()
                .flex()
                .flex_col()
                .track_focus(&self.focus)
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .child(body)
                        .child(crate::ui::scrollbar::vertical(
                            "plugin-surface-vbar",
                            &self.scroll,
                            &tk,
                        )),
                )
                .children(footer_el)
                .into_any_element();
        }
        // Plugin dialogs hold typed work: a click outside only closes a list.
        backdrop("plugin-surface-backdrop", cx, |this, cx| {
            this.find = None;
            this.open_context = false;
            if this.open_select.take().is_some() {
                cx.notify();
            }
        })
        .child(
            card("plugin-surface", card_w, Card::Panel, &tk)
                // Of the window, or of the pane it covers.
                .max_h(relative(0.88))
                .when_some(self.view.as_ref().and_then(|v| v.height), |d, h| {
                    d.h(tk.px(h))
                })
                .overflow_hidden()
                .test_support()
                .track_focus(&self.focus)
                .on_action(|_: &crate::ui::actions::Run, _, _| {})
                .capture_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                    if e.keystroke.key == "escape" {
                        cx.stop_propagation();
                        this.request_close(window, cx);
                    } else if e.keystroke.key == "enter" && e.keystroke.modifiers.secondary(cx) {
                        cx.stop_propagation();
                        this.submit_primary(window, cx);
                    }
                }))
                .child(header)
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .child(body)
                        .when(!fills, |d| {
                            d.child(crate::ui::scrollbar::vertical(
                                "plugin-surface-vbar",
                                &self.scroll,
                                &tk,
                            ))
                        }),
                )
                .children(footer_el),
        )
        .into_any_element()
    }
}
