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
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::model::ai::Secret;
use crate::model::image_jobs::KeyedPlugin;
use crate::ui::app_state::AppState;
use crate::ui::field::{Field, TextField};
use crate::ui::plugins_dialog::row;
use crate::ui::settings::{dropdown, section_title, text_button, toggle, Dropdown};
use crate::ui::theme::Tokens;

/// The key rows for the remaining built-in AI plugins: plugin, section title,
/// label and help (also the Settings search terms that find Plugins).
pub const KEY_ROWS: [(KeyedPlugin, &str, &str, &str); 2] = [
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
];

/// AI Rename's section rows after its key (`ai-rename/index.ts:157-171`):
/// label and help (`PX3-N2`).
pub const RENAME_COUNT: (&str, &str) = ("Number of suggestions", "How many names to propose.");
pub const RENAME_INLINE: (&str, &str) = (
    "Inline rename autocomplete",
    "Suggest a name in the rename box (press Tab to accept). Queries the model each time a rename starts.",
);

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
    /// The one plugin whose section shows; `None` for all of them.
    only: Option<String>,
    /// Whether AI Rename's "Number of suggestions" list is open.
    count_open: bool,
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
            only: None,
            count_open: false,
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

    /// Whether the search finds a row of a plugin that is on.
    pub fn has_results(&self, cx: &App) -> bool {
        self.rows.iter().any(|r| {
            let rename = [RENAME_COUNT, RENAME_INLINE];
            let extra = rename.iter().filter(|_| r.kind == KeyedPlugin::AiRename);
            is_on(r.kind, cx)
                && std::iter::once(&(r.label, r.description))
                    .chain(extra)
                    .any(|(label, help)| self.finds(r.title, label, help))
        })
    }

    /// `PluginSettings.svelte:32-35`: a row shows when the query matches its
    /// section's title, its label and help; the section when any row does
    /// (the title is in every row's terms).
    fn finds(&self, title: &str, label: &str, help: &str) -> bool {
        crate::domain::settings::matches_query(&self.query, &[title, label, help])
    }

    pub fn set_only(&mut self, plugin: Option<String>, cx: &mut Context<Self>) {
        if self.only != plugin {
            self.only = plugin;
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

/// AI Rename's "Number of suggestions" (a `select` of 1 to 5, `.theme-
/// select`: 220px, WebKit's 40px menulist) and "Inline rename
/// autocomplete" rows, while the plugin is on (the WebView registers its
/// section on activation).
fn rename_rows(
    shows: impl Fn(&str, &str) -> bool,
    open: bool,
    tk: &Tokens,
    window: &Window,
    cx: &mut Context<PluginKeysView>,
) -> Vec<Stateful<Div>> {
    let state = AppState::get(cx);
    let count = state
        .store
        .ai_rename_count
        .unwrap_or(crate::domain::ai_suggest::DEFAULT_RENAME_COUNT)
        .clamp(1, 5);
    let inline = state.store.ai_rename_inline != Some(false);
    let (count_label, count_help) = RENAME_COUNT;
    let (inline_label, inline_help) = RENAME_INLINE;
    let mut out = Vec::new();
    if shows(count_label, count_help) {
        let select = dropdown(
            Dropdown {
                trigger: "ai-rename-count-value".into(),
                list: "ai-rename-count-options".into(),
                options: (1..=5u8)
                    .map(|n| {
                        let id = ("ai-rename-count-option", n as usize - 1).into();
                        (id, n.to_string(), n == count)
                    })
                    .collect(),
                label: count.to_string(),
                open,
                max_width: None,
                fit_options: false,
                width: Some(220.),
                height: Some(40.),
            },
            tk,
            window,
            cx,
            |this: &mut PluginKeysView, cx| {
                this.count_open = !this.count_open;
                cx.notify();
            },
            |this: &mut PluginKeysView, ix, _, cx| {
                this.count_open = false;
                AppState::update_store(cx, |s| s.ai_rename_count = Some(ix as u8 + 1));
            },
        );
        out.push(
            row(
                "ai-rename-count".into(),
                count_label.into(),
                count_help.into(),
                tk,
            )
            .child(select),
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
            ),
        );
    }
    out
}

fn is_on(kind: KeyedPlugin, cx: &App) -> bool {
    crate::ui::plugins::built_ins()
        .iter()
        .find(|p| p.id == kind.id())
        .is_some_and(|p| crate::ui::plugins::is_enabled(p, cx))
}

impl Render for PluginKeysView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = Tokens::get(cx);
        let mut sections: Vec<Stateful<Div>> = Vec::new();
        for r in &self.rows {
            let id = r.kind.id();
            let kind = r.kind;
            if self.only.as_deref().is_some_and(|only| only != id) {
                continue;
            }
            // A plugin's section is its contribution, registered when it
            // activates and disposed when it deactivates
            // (`plugins/api.ts:9-11`, `:542-545`): off, it has none.
            if !is_on(kind, cx) {
                continue;
            }
            let title = r.title;
            let shows = |label: &str, help: &str| self.finds(title, label, help);
            let state = match r.stored {
                Some(true) => "Stored",
                Some(false) => "Not set",
                None => "",
            };
            // `.setting-row`: label and help, then the key's `.text-input`
            // (220px, `padding: 6px 8px`) and the shell's
            // write-only Save / Clear and stored state.
            let key = shows(r.label, r.description).then(|| {
                row(
                    SharedString::from(format!("plugin-key-{id}")),
                    r.label.into(),
                    r.description.into(),
                    &tk,
                )
                .child(
                    // `.text-input`'s `max-width: 50%` of the row: on a
                    // narrow window the field takes the half and its
                    // buttons wrap under it, leaving the help its half.
                    div()
                        .flex()
                        .flex_wrap()
                        .justify_end()
                        .min_w_0()
                        .max_w(relative(0.5))
                        .items_center()
                        .gap(tk.px(8.))
                        .child(
                            div()
                                .id(SharedString::from(format!("plugin-key-field-{id}")))
                                .w(tk.px(220.))
                                .min_w_0()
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
            });
            // AI Rename's section continues under its key (`PX3-N2`).
            let more = if kind == KeyedPlugin::AiRename {
                rename_rows(shows, self.count_open, &tk, window, cx)
            } else {
                Vec::new()
            };
            let mut rows: Vec<Stateful<Div>> = key.into_iter().chain(more).collect();
            let Some(last) = rows.pop() else {
                continue;
            };
            // `.setting-row:last-child { border-bottom: none }`.
            rows.push(last.border_b_0());
            sections.push(
                div()
                    .id(SharedString::from(format!("plugin-section-{id}")))
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(section_title(title, &tk))
                    .children(rows.into_iter().map(|r| r.test_support())),
            );
        }
        // `.settings-section { margin-bottom: 24px }`, none after the last.
        let n = sections.len();
        div()
            .id("plugin-keys")
            .w_full()
            .flex()
            .flex_col()
            .children(
                sections
                    .into_iter()
                    .enumerate()
                    .map(|(i, s)| s.when(i + 1 < n, |s| s.mb(tk.px(24.))).test_support()),
            )
            .children(self.error.clone().map(|e| {
                div()
                    .text_size(tk.text_px(12.))
                    .text_color(tk.c(|t| t.critical))
                    .child(e.clone().test_text(e))
            }))
            .test_support()
    }
}
