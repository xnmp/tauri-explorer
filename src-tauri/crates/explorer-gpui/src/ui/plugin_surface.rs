//! Generic host-rendered GPUI surface for SDK v4 installed plugins.
//!
//! Strict dependency inversion: this view knows nothing about any specific
//! plugin (`xnmp.image-generation`, `ai.wavespeed`, `xnmp.trace-explorer`, …).
//! It opens a session via `ui.open`, renders any validated [`UiView`] using the
//! host's theme tokens and controls, forwards user interactions as `ui.event`,
//! applies live `"plugin:ui-update"` pushes, and emits host [`UiEffect`]s via
//! [`DialogEvent::PluginEffects`].

use std::collections::{HashMap, HashSet};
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
use crate::ui::settings::{
    close_button, dialog_title, dropdown, text_button, toggle, DialogEvent, Dropdown,
};
use crate::ui::theme::Tokens;

static NEXT_SESSION: AtomicU64 = AtomicU64::new(1);

fn next_session_id() -> String {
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
    closed: bool,
}

impl EventEmitter<DialogEvent> for PluginSurfaceView {}

impl Focusable for PluginSurfaceView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Drop for PluginSurfaceView {
    fn drop(&mut self) {
        if self.closed {
            return;
        }
        self.closed = true;
        // Best-effort cleanup when the view is dropped without an explicit
        // close (e.g. window closed).
        let _ = (self.package_id.as_str(), self.session_id.as_str());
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
            closed: false,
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
            closed: false,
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

    pub fn package_id(&self) -> &str {
        &self.package_id
    }

    /// Sends `ui.close` and unregisters the session from `AppState`.
    pub fn notify_closed(&mut self, cx: &mut Context<Self>) {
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
                this.apply_rpc_reply(reply, window, cx);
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
            self.sync_inputs(&view.body, window, cx);
            self.view = Some(view);
            self.error = None;
        }
        self.emit_effects(update.effects, cx);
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
                            self.sync_inputs(&view.body, window, cx);
                            self.view = Some(view);
                            self.error = None;
                        }
                        self.emit_effects(parsed.effects, cx);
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

    fn emit_effects(&mut self, effects: Vec<UiEffect>, cx: &mut Context<Self>) {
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
        if self.open_select.take().is_some() {
            cx.notify();
            return;
        }
        if let Some(view) = &self.view {
            if !view.can_close || view.busy {
                return;
            }
            self.send_event(UiEvent::CloseRequest, window, cx);
        } else {
            self.notify_closed(cx);
            cx.emit(DialogEvent::Close);
        }
    }

    /// Synchronizes local `InputState` entities against the new `UiNode` tree.
    fn sync_inputs(&mut self, root: &UiNode, window: &mut Window, cx: &mut Context<Self>) {
        let mut specs = Vec::new();
        collect_inputs(root, &mut specs);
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
            if let Some(entry) = self.inputs.get_mut(&spec.id) {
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
        let enabled = !btn.disabled && !btn.busy;
        let kind = match btn.variant {
            ButtonVariant::Primary => button::Kind::Primary,
            ButtonVariant::Danger => button::Kind::Danger,
            ButtonVariant::Secondary | ButtonVariant::Ghost => button::Kind::Secondary,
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
        .when(btn.variant == ButtonVariant::Ghost && enabled, |d| {
            d.bg(transparent_black())
                .border_color(transparent_black())
                .hover(|s| s.bg(tk.c(|t| t.hover.over(t.background))))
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
                .when(btn.busy, |d| {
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
            .rounded(tk.px(RADIUS_SM))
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
                right,
            } => {
                let divider = tk.c(|t| t.divider.over(t.background));
                let lw = left_width.unwrap_or(220.0);
                div()
                    .w_full()
                    .flex()
                    .border_1()
                    .border_color(tk.c(|t| t.control_stroke.over(t.background)))
                    .rounded(tk.px(RADIUS_SM))
                    .overflow_hidden()
                    .child(
                        div()
                            .w(tk.px(lw))
                            .flex_none()
                            .p(tk.px(10.))
                            .bg(tk.c(|t| t.card_secondary.over(t.background)))
                            .border_r_1()
                            .border_color(divider)
                            .child(self.render_node(left, tk, window, cx)),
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
                .rounded(tk.px(8.))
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
                help,
                disabled,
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
            } => self.render_file_drop_zone(
                id,
                label,
                hint.as_deref(),
                paths,
                accept_extensions,
                *max_files,
                *disabled,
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
                    .rounded(tk.px(RADIUS_SM))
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
                .rounded(tk.px(RADIUS_SM))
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
        div()
            .id(SharedString::from(format!("ps-drop-{id}")))
            .test_support()
            .w_full()
            .flex()
            .flex_col()
            .gap(tk.px(6.))
            .p(tk.px(10.))
            .rounded(tk.px(RADIUS_SM))
            .border_1()
            .border_color(tk.c(|t| t.control_stroke.over(t.background)))
            .bg(tk.c(|t| t.card_secondary.over(t.background)))
            .when(!disabled, |d| {
                d.on_drop::<ExternalPaths>(cx.listener(
                    move |this, dropped: &ExternalPaths, window, cx| {
                        let wire: Vec<String> = dropped
                            .paths()
                            .iter()
                            .map(|p| crate::domain::wire::to_wire(p))
                            .collect();
                        if !wire.is_empty() {
                            this.send_event(
                                UiEvent::DropFiles {
                                    id: zid.clone(),
                                    paths: wire,
                                },
                                window,
                                cx,
                            );
                        }
                    },
                ))
            })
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
                                    let request = crate::domain::file_picker::PickerRequest {
                                        title: title.clone(),
                                        multiple,
                                        folder: this.context.directory.clone(),
                                        extensions: pick_extensions.clone(),
                                        ..Default::default()
                                    };
                                    let Ok((picked, _)) = crate::ui::open_file_picker(
                                        request,
                                        Some(window.bounds()),
                                        cx,
                                    ) else {
                                        return;
                                    };
                                    let fid = pick_id.clone();
                                    cx.spawn_in(window, async move |this, cx| {
                                        if let Ok(Some(paths)) = picked.await {
                                            if !paths.is_empty() {
                                                let _ = this.update_in(cx, |this, window, cx| {
                                                    this.send_event(
                                                        UiEvent::DropFiles { id: fid, paths },
                                                        window,
                                                        cx,
                                                    );
                                                });
                                            }
                                        }
                                    })
                                    .detach();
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
                    .rounded(tk.px(RADIUS_SM))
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

    fn render_footer(
        &self,
        footer: &FooterNode,
        tk: &Tokens,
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

struct InputSpec {
    id: String,
    value: String,
    placeholder: Option<String>,
    masked: bool,
    write_only: bool,
    multiline: bool,
}

fn collect_inputs(node: &UiNode, out: &mut Vec<InputSpec>) {
    match node {
        UiNode::Column { children, .. }
        | UiNode::Row { children, .. }
        | UiNode::Card { children, .. } => {
            for c in children {
                collect_inputs(c, out);
            }
        }
        UiNode::SplitPane { left, right, .. } => {
            collect_inputs(left, out);
            collect_inputs(right, out);
        }
        UiNode::Heading { trailing, .. } => {
            for c in trailing {
                collect_inputs(c, out);
            }
        }
        UiNode::TextInput {
            id,
            value,
            placeholder,
            masked,
            write_only,
            multiline,
            ..
        } => {
            out.push(InputSpec {
                id: id.clone(),
                value: value.clone(),
                placeholder: placeholder.clone(),
                masked: *masked,
                write_only: *write_only,
                multiline: *multiline,
            });
        }
        _ => {}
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
        let max_h = f32::from(vp.height) * 0.88 / tk.scale;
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
            .child(
                close_button(
                    "plugin-surface-close",
                    &tk,
                    cx.listener(|this, _, window, cx| this.request_close(window, cx)),
                )
                .when(!can_close, |d| d.opacity(0.4))
                .test_support(),
            );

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
            let banners: Vec<AnyElement> = view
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
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(tk.px(12.))
                .children(err_banner)
                .children(banners)
                .child(self.render_node(&view.body, &tk, window, cx))
                .into_any_element()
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
            .map(|f| self.render_footer(f, &tk, cx));

        let gutter = crate::ui::scrollbar::shows(&self.scroll, true);
        let body = div()
            .id("plugin-surface-body")
            .test_support()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .p(tk.px(20.))
            .pr(tk.px(if gutter {
                20. + tk.t.scrollbar().gutter
            } else {
                20.
            }))
            .child(body_content);

        let _ = dialog_title;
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
        let win_handle = window.window_handle();
        backdrop("plugin-surface-backdrop", cx, move |this, cx| {
            if this.open_select.take().is_some() {
                cx.notify();
                return;
            }
            let can_close = this
                .view
                .as_ref()
                .map(|v| v.can_close && !v.busy)
                .unwrap_or(true);
            if !can_close {
                return;
            }
            if this.view.is_none() {
                this.notify_closed(cx);
                cx.emit(DialogEvent::Close);
                return;
            }
            let params = serde_json::to_value(UiEventRequest {
                session_id: this.session_id.clone(),
                event: UiEvent::CloseRequest,
            })
            .unwrap_or(Value::Null);
            let call = AppState::get(cx).packages.invoke(
                this.origin.clone(),
                this.package_id.clone(),
                "ui.event".into(),
                params,
            );
            cx.spawn(async move |this, cx| {
                let reply = call.await;
                let _ = cx.update_window(win_handle, |_, window, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.apply_rpc_reply(reply, window, cx);
                    });
                });
            })
            .detach();
        })
        .child(
            card("plugin-surface", card_w, Card::Panel, &tk)
                .max_h(tk.px(max_h))
                .overflow_hidden()
                .test_support()
                .track_focus(&self.focus)
                .on_action(|_: &crate::ui::actions::Run, _, _| {})
                .capture_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                    if e.keystroke.key == "escape" {
                        cx.stop_propagation();
                        this.request_close(window, cx);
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
                        .child(crate::ui::scrollbar::vertical(
                            "plugin-surface-vbar",
                            &self.scroll,
                            &tk,
                        )),
                )
                .children(footer_el),
        )
        .into_any_element()
    }
}
