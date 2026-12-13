//! "Edit with Nano Banana" and "Upscale Image" (`NanoBananaDialog.svelte`,
//! `UpscaleDialog.svelte`): the request form for one image. Generate starts
//! the job in this window (`ui::background_jobs::start`) and closes; a
//! start that fails keeps the form with its reason. Without a stored key
//! the form is replaced by the key warning and Open Settings, which opens
//! the Plugins dialog, where the key is entered (its plugin sections,
//! `ui::plugin_keys`, as `PluginSettings.svelte`). The key itself never
//! reaches this view: it only learns whether one is stored.

use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::ui::button::Unavailable as _;

use crate::domain::toast::ToastKind;
use crate::domain::wire;
use crate::model::image_jobs::{ImageKind, ImageRequest, NANO_MODELS, UPSCALE_FACTORS};
use crate::ui::app_state::AppState;
use crate::ui::field::{Field, TextField};
use crate::ui::settings::{backdrop, card, close_button, text_button, DialogEvent, RADIUS_SM};
use crate::ui::theme::Tokens;
use crate::ui::workspace::WorkspaceView;

const WIDTH_NANO: f32 = 480.;
const WIDTH_UPSCALE: f32 = 440.;

/// Whether the plugin's key is stored (`hasApiKey`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyState {
    Checking,
    Missing,
    Present,
}

pub struct ImageJobView {
    kind: ImageKind,
    /// The image (wire path).
    source: String,
    workspace: WeakEntity<WorkspaceView>,
    key: KeyState,
    prompt: Entity<InputState>,
    output: Entity<InputState>,
    model: usize,
    factor: usize,
    submitting: bool,
    focus: FocusHandle,
    _subs: Vec<Subscription>,
}

impl EventEmitter<DialogEvent> for ImageJobView {}

impl Focusable for ImageJobView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ImageJobView {
    pub fn new(
        kind: ImageKind,
        source: String,
        workspace: WeakEntity<WorkspaceView>,
        window: &mut Window,
        cx: &mut gpui_kit::Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        let prompt = cx.new(|cx| {
            InputState::new(window, cx).placeholder("e.g. Make the sky more dramatic...")
        });
        let output = cx.new(|cx| InputState::new(window, cx));
        let enter = |this: &mut Self,
                     _: &Entity<InputState>,
                     ev: &InputEvent,
                     w: &mut Window,
                     cx: &mut gpui_kit::Context<Self>| {
            if let InputEvent::PressEnter { .. } = ev {
                this.generate(w, cx);
            }
        };
        let change = |_: &mut Self,
                      _: &Entity<InputState>,
                      ev: &InputEvent,
                      _: &mut Window,
                      cx: &mut gpui_kit::Context<Self>| {
            if let InputEvent::Change = ev {
                cx.notify();
            }
        };
        let subs = vec![
            cx.subscribe_in(&prompt, window, enter),
            cx.subscribe_in(&output, window, enter),
            cx.subscribe_in(&prompt, window, change),
            cx.subscribe_in(&output, window, change),
        ];
        match kind {
            ImageKind::NanoBanana => prompt.update(cx, |p, cx| p.focus(window, cx)),
            ImageKind::Upscale => focus.focus(window, cx),
        }
        let mut view = Self {
            kind,
            source,
            workspace,
            key: KeyState::Checking,
            prompt,
            output,
            model: 0,
            factor: 0,
            submitting: false,
            focus,
            _subs: subs,
        };
        view.check_key(cx);
        view.suggest_output(window, cx);
        view
    }

    pub fn key_state(&self) -> KeyState {
        self.key
    }

    pub fn output_name(&self, cx: &App) -> String {
        self.output.read(cx).value().to_string()
    }

    pub fn submitting(&self) -> bool {
        self.submitting
    }

    fn check_key(&mut self, cx: &mut gpui_kit::Context<Self>) {
        let read = AppState::get(cx).plugin_keys.key(self.kind.into());
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let present = matches!(read.await, Ok(Some(_)));
            this.update(cx, |this, cx| {
                this.key = if present {
                    KeyState::Present
                } else {
                    KeyState::Missing
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// `findAvailableFilename(dir, name, "_edit" | "_upscaled")`.
    fn suggest_output(&mut self, window: &mut Window, cx: &mut gpui_kit::Context<Self>) {
        let dir = crate::domain::paths::parent(&self.source).unwrap_or_default();
        let name = wire::display(crate::domain::paths::basename(&self.source));
        let suffix = match self.kind {
            ImageKind::NanoBanana => "_edit",
            ImageKind::Upscale => "_upscaled",
        };
        let now = AppState::clock_ms(cx);
        let probe = AppState::get(cx)
            .blocking
            .spawn(cx.background_executor(), move || {
                let dir = wire::native(&dir);
                crate::domain::naming::available_output_name(
                    &name,
                    suffix,
                    |candidate| dir.join(candidate).symlink_metadata().is_ok(),
                    now,
                )
            });
        let window_handle = window.window_handle();
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let name = probe.await;
            cx.update_window(window_handle, |_, window, cx| {
                this.update(cx, |this, cx| {
                    // Never overwrite what the user typed meanwhile.
                    if this.output.read(cx).value().is_empty() {
                        this.output
                            .update(cx, |o, cx| o.set_value(name, window, cx));
                    }
                })
                .ok();
            })
            .ok();
        })
        .detach();
    }

    fn request(&self, cx: &App) -> Option<ImageRequest> {
        let output = self.output.read(cx).value().trim().to_string();
        let output_dir = crate::domain::paths::parent(&self.source).unwrap_or_default();
        if output.is_empty() {
            return None;
        }
        match self.kind {
            ImageKind::NanoBanana => {
                let prompt = self.prompt.read(cx).value().trim().to_string();
                (!prompt.is_empty()).then(|| ImageRequest::NanoBanana {
                    source: self.source.clone(),
                    prompt,
                    output_dir,
                    output_filename: output,
                    model: NANO_MODELS[self.model].0.to_string(),
                })
            }
            ImageKind::Upscale => Some(ImageRequest::Upscale {
                source: self.source.clone(),
                output_dir,
                output_filename: output,
                factor: UPSCALE_FACTORS[self.factor].0,
            }),
        }
    }

    /// Generate (or Enter): starts the job in this window.
    pub fn generate(&mut self, _: &mut Window, cx: &mut gpui_kit::Context<Self>) {
        if self.submitting || self.key != KeyState::Present {
            return;
        }
        let Some(request) = self.request(cx) else {
            return;
        };
        self.submitting = true;
        cx.notify();
        let name = wire::display(crate::domain::paths::basename(&self.source));
        let kind = self.kind;
        let started = crate::ui::background_jobs::start(self.workspace.clone(), request, cx);
        let ws = self.workspace.clone();
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let result = started.await;
            let (toast, close) = match &result {
                Ok(_) => (
                    match kind {
                        ImageKind::NanoBanana => {
                            (ToastKind::Info, format!("Nano Banana job started: {name}"))
                        }
                        ImageKind::Upscale => (ToastKind::Info, format!("Upscale started: {name}")),
                    },
                    true,
                ),
                Err(e) => (
                    match kind {
                        ImageKind::NanoBanana => {
                            (ToastKind::Error, format!("Failed to start job: {e}"))
                        }
                        ImageKind::Upscale => {
                            (ToastKind::Error, format!("Failed to start upscale: {e}"))
                        }
                    },
                    false,
                ),
            };
            ws.update(cx, |ws, cx| ws.show_toast(toast.0, toast.1, cx))
                .ok();
            this.update(cx, |this, cx| {
                if close {
                    cx.emit(DialogEvent::Close);
                } else {
                    this.submitting = false;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn close(&mut self, cx: &mut gpui_kit::Context<Self>) {
        if !self.submitting {
            cx.emit(DialogEvent::Close);
        }
    }

    fn key_down(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut gpui_kit::Context<Self>) {
        match e.keystroke.key.as_str() {
            "escape" => {
                self.close(cx);
                cx.stop_propagation();
            }
            // Upscale has no text field holding focus: Enter submits.
            "enter" if self.kind == ImageKind::Upscale => {
                self.generate(w, cx);
                cx.stop_propagation();
            }
            _ => {}
        }
    }
}

fn label(id: &'static str, text: &'static str, tk: &Tokens) -> impl IntoElement {
    div()
        .id(id)
        .text_size(tk.text_px(12.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(tk.c(|t| t.text_secondary))
        .child(text.test_text(text))
        .test_support()
}

/// A row of choices (the WebView's `<select>`), the chosen one marked.
fn choices(
    id: &'static str,
    options: Vec<&'static str>,
    chosen: usize,
    disabled: bool,
    tk: &Tokens,
    cx: &mut gpui_kit::Context<ImageJobView>,
    pick: fn(&mut ImageJobView, usize),
) -> impl IntoElement {
    let accent = tk.c(|t| t.accent);
    div()
        .id(id)
        .flex()
        .flex_wrap()
        .gap(tk.px(6.))
        .children(options.into_iter().enumerate().map(|(ix, text)| {
            text_button((id, ix), text, tk)
                .test_support()
                .when(ix == chosen, |b| b.border_color(accent).text_color(accent))
                .when(!disabled, |b| {
                    b.on_click(cx.listener(move |this, _, _, cx| {
                        pick(this, ix);
                        cx.notify();
                    }))
                })
        }))
        .test_support()
}

impl Render for ImageJobView {
    fn render(&mut self, _: &mut Window, cx: &mut gpui_kit::Context<Self>) -> impl IntoElement {
        let tk = Tokens::get(cx);
        let (title, width) = match self.kind {
            ImageKind::NanoBanana => ("Edit with Nano Banana", WIDTH_NANO),
            ImageKind::Upscale => ("Upscale Image", WIDTH_UPSCALE),
        };
        let name = wire::display(crate::domain::paths::basename(&self.source));
        let ready = self.request(cx).is_some() && !self.submitting;
        let submitting = self.submitting;
        let body: Vec<AnyElement> = match self.key {
            KeyState::Checking => vec![],
            KeyState::Missing => vec![div()
                .id("image-job-key-warning")
                .test_support()
                .flex()
                .items_center()
                .gap(tk.px(8.))
                .px(tk.px(12.))
                .py(tk.px(10.))
                .rounded(tk.px(RADIUS_SM))
                .bg(tk.c(|t| t.control_fill.over(t.background)))
                .text_size(tk.text_px(13.))
                .text_color(tk.c(|t| t.text_primary))
                .child({
                    let text = crate::ui::background_jobs::missing_key(self.kind);
                    div().flex_1().child(text.clone().test_text(text))
                })
                .child(
                    text_button("image-job-open-settings", "Open Settings", &tk)
                        .test_support()
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(DialogEvent::OpenPlugins))),
                )
                .into_any_element()],
            KeyState::Present => {
                let mut fields: Vec<AnyElement> = Vec::new();
                match self.kind {
                    ImageKind::NanoBanana => {
                        fields
                            .push(label("image-job-model-label", "Model", &tk).into_any_element());
                        fields.push(
                            choices(
                                "image-job-model",
                                NANO_MODELS.iter().map(|(_, l)| *l).collect(),
                                self.model,
                                submitting,
                                &tk,
                                cx,
                                |this, ix| this.model = ix,
                            )
                            .into_any_element(),
                        );
                        fields.push(
                            label("image-job-prompt-label", "Edit prompt", &tk).into_any_element(),
                        );
                        fields.push(
                            div()
                                .id("image-job-prompt")
                                .test_support()
                                .w_full()
                                .child(
                                    TextField::new(
                                        "image-job-prompt-input",
                                        Field::PluginPrompt,
                                        &self.prompt,
                                    )
                                    .disabled(submitting)
                                    .w_full(),
                                )
                                .into_any_element(),
                        );
                    }
                    ImageKind::Upscale => {
                        fields
                            .push(label("image-job-factor-label", "Scale", &tk).into_any_element());
                        fields.push(
                            choices(
                                "image-job-factor",
                                UPSCALE_FACTORS.iter().map(|(_, l)| *l).collect(),
                                self.factor,
                                submitting,
                                &tk,
                                cx,
                                |this, ix| this.factor = ix,
                            )
                            .into_any_element(),
                        );
                    }
                }
                fields.push(
                    label("image-job-output-label", "Output filename", &tk).into_any_element(),
                );
                fields.push(
                    div()
                        .id("image-job-output")
                        .test_support()
                        .w_full()
                        .child(
                            TextField::new(
                                "image-job-output-input",
                                Field::PluginPrompt,
                                &self.output,
                            )
                            .disabled(submitting)
                            .w_full(),
                        )
                        .into_any_element(),
                );
                let generate = if submitting {
                    "Starting..."
                } else {
                    "Generate"
                };
                fields.push(
                    div()
                        .flex()
                        .justify_end()
                        .gap(tk.px(8.))
                        .pt(tk.px(8.))
                        .child(
                            text_button("image-job-cancel", "Cancel", &tk)
                                .test_support()
                                .unavailable(submitting, 0.5)
                                .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
                        )
                        .child(
                            text_button("image-job-generate", generate, &tk)
                                .test_support()
                                .bg(tk.c(|t| t.accent))
                                .text_color(tk.c(|t| t.text_on_accent))
                                .unavailable_over(!ready, 0.5, tk.t.background)
                                .on_click(cx.listener(|this, _, w, cx| this.generate(w, cx))),
                        )
                        .into_any_element(),
                );
                fields
            }
        };
        backdrop("image-job-backdrop", cx, |this: &mut Self, cx| {
            this.close(cx)
        })
        .child(crate::ui::motion::reveal(
            card("image-job", width, crate::ui::modal::Card::Panel, &tk)
                .test_support()
                .track_focus(&self.focus)
                .capture_key_down(cx.listener(Self::key_down))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .px(tk.px(24.))
                        .pt(tk.px(20.))
                        .child(
                            div()
                                .id("image-job-title")
                                .test_support()
                                .flex_1()
                                .text_size(tk.text_px(16.))
                                .font_weight(FontWeight::BOLD)
                                .text_color(tk.c(|t| t.text_primary))
                                .child(title.test_text(title)),
                        )
                        .child(
                            close_button("image-job-close", &tk, {
                                let me = cx.entity().downgrade();
                                move |_, _, cx| {
                                    me.update(cx, |this, cx| this.close(cx)).ok();
                                }
                            })
                            .test_support(),
                        ),
                )
                .child(
                    div()
                        .id("image-job-body")
                        .test_support()
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .px(tk.px(24.))
                        .py(tk.px(16.))
                        .flex()
                        .flex_col()
                        .gap(tk.px(8.))
                        .child(
                            div()
                                .id("image-job-file")
                                .test_support()
                                .flex()
                                .gap(tk.px(6.))
                                .text_size(tk.text_px(13.))
                                .child(div().text_color(tk.c(|t| t.text_secondary)).child("File:"))
                                .child(
                                    div()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .text_color(tk.c(|t| t.text_primary))
                                        .child(name.clone().test_text(name)),
                                ),
                        )
                        .children(body),
                ),
            "image-job-reveal",
            tk.px(1.),
            crate::ui::motion::MODAL_CARD_QUICK,
        ))
    }
}

// ── The built-in plugins ─────────────────────────────────────────────────

use std::rc::Rc;

use crate::domain::contributions::{Applies, MenuGroup, Registry};
use crate::ui::plugins::{command, menu_action, Handler, Invocation};

/// Opens `kind`'s dialog for the invocation's image; from the palette, a
/// selection that does not qualify says what to select instead.
fn open(kind: ImageKind, applies: Applies, hint: &'static str) -> Handler {
    Rc::new(move |inv: &Invocation, window, cx| {
        if !applies.matches(&inv.selection) {
            window.dispatch_action(
                Box::new(crate::ui::workspace::ShowToast(
                    ToastKind::Info,
                    hint.into(),
                )),
                cx,
            );
            return Ok(());
        }
        let source = inv.selection[0].0.clone();
        let workspace = inv
            .workspace
            .upgrade()
            .ok_or_else(|| "The window closed".to_string())?;
        workspace.update(cx, |ws, cx| ws.open_image_job(kind, source, window, cx));
        Ok(())
    })
}

/// Nano Banana (`plugins/nano-banana`): AI image editing with Gemini.
pub fn activate_nano_banana(r: &mut Registry<Handler>, owner: &str) {
    let handler = open(
        ImageKind::NanoBanana,
        Applies::OneImage,
        "Select an image first",
    );
    let _ = r.register(menu_action(
        owner,
        "nano-banana.edit",
        "Edit with Nano Banana",
        MenuGroup::Ai,
        Applies::OneImage,
        handler.clone(),
    ));
    let _ = r.register(command(
        owner,
        "plugin.nano-banana.edit",
        "Nano Banana: Edit Image…",
        handler,
    ));
}

/// Upscale (`plugins/upscale`): SeedVR2 upscaling on fal.ai.
pub fn activate_upscale(r: &mut Registry<Handler>, owner: &str) {
    let handler = open(
        ImageKind::Upscale,
        Applies::OneUpscalableImage,
        "Select a JPG, PNG, or WebP image first",
    );
    let _ = r.register(menu_action(
        owner,
        "upscale.run",
        "Upscale Image",
        MenuGroup::Ai,
        Applies::OneUpscalableImage,
        handler.clone(),
    ));
    let _ = r.register(command(
        owner,
        "plugin.upscale.run",
        "Upscale: Upscale Image…",
        handler,
    ));
}
