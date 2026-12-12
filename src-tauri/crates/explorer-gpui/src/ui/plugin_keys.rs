//! The Plugins dialog's plugin sections: the built-ins' API keys (the
//! WebView's `PluginSettings.svelte` sections "AI / Nano Banana", "AI /
//! Rename Suggestions", "AI / Destination Suggestions" and "AI / Upscale",
//! `type: "password"` rows). A key goes from its masked field to the shared plugin
//! storage (`model::image_jobs::PluginKeys`) and the field is cleared; the
//! row only says whether a key is stored, never what it is. The field is
//! write-only, so Save with it empty changes nothing; Clear removes a
//! stored key (the WebView's field shows the stored value instead).

use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::input::InputState;
use gpui_kit::*;

use crate::model::ai::Secret;
use crate::model::image_jobs::KeyedPlugin;
use crate::ui::app_state::AppState;
use crate::ui::field::{Field, TextField};
use crate::ui::plugins_dialog::row;
use crate::ui::settings::{text_button, toggle};
use crate::ui::theme::Tokens;

/// The key rows, in the WebView's section order: plugin, section title,
/// label and help (also the Settings search terms that find Plugins).
pub const KEY_ROWS: [(KeyedPlugin, &str, &str, &str); 4] = [
    (
        KeyedPlugin::NanoBanana,
        "AI / Nano Banana",
        "Gemini API Key",
        "Required for Nano Banana image editing (right-click images).",
    ),
    (
        KeyedPlugin::AiRename,
        "AI / Rename Suggestions",
        "Gemini API Key",
        "Required for AI rename suggestions (right-click a file \u{2192} Suggest rename).",
    ),
    (
        KeyedPlugin::AiOrganize,
        "AI / Destination Suggestions",
        "Gemini API Key",
        "Required for AI destination suggestions (right-click a file \u{2192} Suggest destination).",
    ),
    (
        KeyedPlugin::Upscale,
        "AI / Upscale",
        "fal.ai API Key",
        "Required for SeedVR2 upscaling (right-click images).",
    ),
];

/// AI Rename's section rows after its key (`ai-rename/index.ts:157-171`):
/// label and help, the help read from the manifest (`PX3-N2`).
pub fn rename_count() -> (&'static str, &'static str) {
    manifest_row("Number of suggestions")
}

pub fn rename_inline() -> (&'static str, &'static str) {
    manifest_row("Inline rename autocomplete")
}

fn manifest_row(label: &'static str) -> (&'static str, &'static str) {
    let anchor = format!("label: \"{label}\"");
    let help = crate::domain::contributions::manifest_field(
        crate::ui::plugins::manifest::AI_RENAME,
        &anchor,
        "description",
    );
    (label, help.unwrap_or_default())
}

/// One key row: its plugin, label, help and whether a key is stored
/// (`None` until read).
struct KeyRow {
    kind: KeyedPlugin,
    title: &'static str,
    label: &'static str,
    description: &'static str,
    input: Entity<InputState>,
    stored: Option<bool>,
}

pub struct PluginKeysView {
    rows: Vec<KeyRow>,
    error: Option<String>,
    /// The Plugins dialog's filter.
    query: String,
    /// AI Rename's rows read the store and the plugin's switch.
    _store: Subscription,
}

impl PluginKeysView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let spec = KEY_ROWS;
        let rows = spec
            .into_iter()
            .map(|(kind, title, label, description)| KeyRow {
                kind,
                title,
                label,
                description,
                input: cx.new(|cx| {
                    InputState::new(window, cx)
                        .masked(true)
                        .placeholder("Enter a key to store it")
                }),
                stored: None,
            })
            .collect();
        let store = cx.observe_global::<AppState>(|_, cx| cx.notify());
        let mut view = Self {
            rows,
            error: None,
            query: String::new(),
            _store: store,
        };
        view.read_keys(cx);
        view
    }

    /// The Plugins dialog's filter narrows the sections
    /// (`PluginSettings.svelte:32-35`).
    pub fn set_query(&mut self, query: String, cx: &mut Context<Self>) {
        if self.query != query {
            self.query = query;
            cx.notify();
        }
    }

    /// Whether `kind`'s key is stored (`None` until read).
    pub fn stored(&self, kind: KeyedPlugin) -> Option<bool> {
        self.rows
            .iter()
            .find(|r| r.kind == kind)
            .and_then(|r| r.stored)
    }

    fn read_keys(&mut self, cx: &mut Context<Self>) {
        for kind in self.rows.iter().map(|r| r.kind) {
            let read = AppState::get(cx).plugin_keys.key(kind);
            cx.spawn(async move |this: WeakEntity<Self>, cx| {
                let stored = matches!(read.await, Ok(Some(_)));
                this.update(cx, |this, cx| {
                    if let Some(r) = this.rows.iter_mut().find(|r| r.kind == kind) {
                        r.stored = Some(stored);
                    }
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
    }

    /// Save: the field's text goes to the plugin storage and the field is
    /// cleared. An empty field saves nothing: it never shows the stored key,
    /// so an untouched Save must not erase it.
    pub fn save(&mut self, kind: KeyedPlugin, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self
            .rows
            .iter()
            .find(|r| r.kind == kind)
            .map(|r| r.input.clone())
        else {
            return;
        };
        let key = Secret::new(input.read(cx).value().to_string());
        if key.is_blank() {
            return;
        }
        input.update(cx, |i, cx| i.set_value("", window, cx));
        self.store(kind, key, cx);
    }

    /// Clear: removes the stored key.
    pub fn clear(&mut self, kind: KeyedPlugin, cx: &mut Context<Self>) {
        self.store(kind, Secret::new(String::new()), cx);
    }

    fn store(&mut self, kind: KeyedPlugin, key: Secret, cx: &mut Context<Self>) {
        let saved = AppState::get(cx).plugin_keys.set_key(kind, key);
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let result = saved.await;
            this.update(cx, |this, cx| {
                this.error = result.err();
                this.read_keys(cx);
            })
            .ok();
        })
        .detach();
    }
}

/// AI Rename's "Number of suggestions" (a stepper where the WebView has a
/// `select`, 1 to 5) and "Inline rename autocomplete" rows, while the
/// plugin is on (the WebView registers its section on activation).
fn rename_rows(
    shows: impl Fn(&str, &str) -> bool,
    tk: &Tokens,
    cx: &mut Context<PluginKeysView>,
) -> Vec<AnyElement> {
    let state = AppState::get(cx);
    let count = state
        .store
        .ai_rename_count
        .unwrap_or(crate::domain::ai_suggest::DEFAULT_RENAME_COUNT)
        .clamp(1, 5);
    let inline = state.store.ai_rename_inline != Some(false);
    let (count_label, count_help) = rename_count();
    let (inline_label, inline_help) = rename_inline();
    let mut out = Vec::new();
    if shows(count_label, count_help) {
        out.push(
            row(
                "ai-rename-count".into(),
                count_label.into(),
                count_help.into(),
                tk,
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(tk.px(6.))
                    .child(
                        text_button("ai-rename-count-less", "\u{2212}", tk)
                            .test_support()
                            .on_click(cx.listener(move |_, _, _, cx| {
                                AppState::update_store(cx, |s| {
                                    s.ai_rename_count = Some(count.saturating_sub(1).max(1))
                                });
                            })),
                    )
                    .child(
                        div()
                            .id("ai-rename-count-value")
                            .test_support()
                            .w(tk.px(20.))
                            .flex()
                            .justify_center()
                            .child(count.to_string().test_text(count.to_string())),
                    )
                    .child(
                        text_button("ai-rename-count-more", "+", tk)
                            .test_support()
                            .on_click(cx.listener(move |_, _, _, cx| {
                                AppState::update_store(cx, |s| {
                                    s.ai_rename_count = Some((count + 1).min(5))
                                });
                            })),
                    ),
            )
            .into_any_element(),
        );
    }
    if shows(inline_label, inline_help) {
        out.push(
            row(
                "ai-rename-inline".into(),
                inline_label.into(),
                inline_help.into(),
                tk,
            )
            .child(
                toggle("ai-rename-inline-toggle".into(), inline, tk)
                    .test_support()
                    .on_click(cx.listener(move |_, _, _, cx| {
                        AppState::update_store(cx, |s| {
                            s.ai_rename_inline = inline.then_some(false)
                        });
                    })),
            )
            .into_any_element(),
        );
    }
    out
}

impl Render for PluginKeysView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = Tokens::get(cx);
        let query = self.query.clone();
        let mut sections: Vec<AnyElement> = Vec::new();
        for r in &self.rows {
            let id = r.kind.id();
            let kind = r.kind;
            // A plugin's section is its contribution, registered when it
            // activates and disposed when it deactivates
            // (`plugins/api.ts:9-11`, `:542-545`): off, it has none.
            let on = crate::ui::plugins::built_ins()
                .iter()
                .find(|p| p.id == id)
                .is_some_and(|p| crate::ui::plugins::is_enabled(p, cx));
            if !on {
                continue;
            }
            // `PluginSettings.svelte:32-35`: a row shows when the query
            // matches its section's title, its label and help; the section
            // when any row does (the title is in every row's terms).
            let title = r.title;
            let shows = |label: &str, help: &str| {
                crate::domain::settings::matches_query(&query, &[title, label, help])
            };
            let key_shown = shows(r.label, r.description);
            let more = if kind == KeyedPlugin::AiRename {
                rename_rows(shows, &tk, cx)
            } else {
                Vec::new()
            };
            if !key_shown && more.is_empty() {
                continue;
            }
            let state = match r.stored {
                Some(true) => "Stored",
                Some(false) => "Not set",
                None => "",
            };
            let key = key_shown.then(|| {
                div()
                    .id(SharedString::from(format!("plugin-key-{id}")))
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(tk.px(4.))
                    .px(tk.px(12.))
                    .pt(tk.px(4.))
                    .pb(tk.px(8.))
                    .child(
                        div()
                            .text_size(tk.text_px(13.))
                            .text_color(tk.c(|t| t.text_primary))
                            .child(r.label.test_text(r.label)),
                    )
                    .child(
                        div()
                            .text_size(tk.text_px(12.))
                            .text_color(tk.c(|t| t.text_tertiary))
                            .child(r.description.test_text(r.description)),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .gap(tk.px(8.))
                            .child(
                                div()
                                    .id(SharedString::from(format!("plugin-key-field-{id}")))
                                    .flex_1()
                                    .min_w_0()
                                    .max_w(tk.px(280.))
                                    .child(
                                        TextField::new(
                                            SharedString::from(format!("plugin-key-input-{id}")),
                                            Field::PluginSetting,
                                            &r.input,
                                        )
                                        .w_full(),
                                    )
                                    .test_support(),
                            )
                            .child(
                                text_button(
                                    SharedString::from(format!("plugin-key-save-{id}")),
                                    "Save",
                                    &tk,
                                )
                                .on_click(cx.listener(move |this, _, w, cx| this.save(kind, w, cx)))
                                .test_support(),
                            )
                            .children((r.stored == Some(true)).then(|| {
                                text_button(
                                    SharedString::from(format!("plugin-key-clear-{id}")),
                                    "Clear",
                                    &tk,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| this.clear(kind, cx)))
                                .test_support()
                            }))
                            .child(
                                div()
                                    .id(SharedString::from(format!("plugin-key-state-{id}")))
                                    .flex_none()
                                    .text_size(tk.text_px(12.))
                                    .text_color(tk.c(|t| t.text_secondary))
                                    .child(state.test_text(state))
                                    .test_support(),
                            ),
                    )
                    .test_support()
            });
            sections.push(
                div()
                    .id(SharedString::from(format!("plugin-section-{id}")))
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .px(tk.px(12.))
                            .pt(tk.px(8.))
                            .text_size(tk.text_px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(tk.c(|t| t.text_primary))
                            .child(title.test_text(title)),
                    )
                    .children(key)
                    // AI Rename's section continues under its key (`PX3-N2`).
                    .children(more)
                    .test_support()
                    .into_any_element(),
            );
        }
        div()
            .id("plugin-keys")
            .w_full()
            .flex()
            .flex_col()
            .children(sections)
            .children(self.error.clone().map(|e| {
                div()
                    .px(tk.px(12.))
                    .text_size(tk.text_px(12.))
                    .text_color(tk.c(|t| t.critical))
                    .child(e.clone().test_text(e))
            }))
            .test_support()
    }
}
