//! Settings' Plugins (`PluginsDialog.svelte`, `PluginSettings.svelte`,
//! `InstalledPluginSettings.svelte`): the built-in plugins with their
//! switches and settings, and the installed packages over the shared
//! lifecycle. All of them show their switches, one plugin's page its switch
//! and settings, and Settings' filter looks through all of it. Packages use the shared
//! lifecycle (ADR 0033): install from a `.teplugin` file, enable, disable,
//! remove. Package actions run one at a time; a failure shows on its row
//! and is cleared once the package is disabled or removed (#1597).

use gpui_kit::base::TestTextExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use explorer_platform::installed_plugins::ui_protocol::SettingsSectionDecl;

use crate::model::plugins::Package;
use crate::ui::app_state::AppState;
use crate::ui::button;
use crate::ui::plugins::{self, built_ins};
use crate::ui::settings::{toggle, DialogEvent};
use crate::ui::theme::Tokens;

/// A package without a native interface (ADR 0033).
pub const WEB_ONLY: &str =
    "Made for an earlier version: its interface isn't shown; its services and jobs run.";
pub const NATIVE_UI: &str = "Native interface; its services and jobs run here.";
pub const EMPTY: &str = "No plugin packages installed.";

pub struct PluginsView {
    query: String,
    /// The plugin whose page shows; `None` for all plugins.
    page: Option<String>,
    /// `None` until the first listing lands.
    packages: Option<Vec<Package>>,
    /// The dialog's error (listing, install, an action).
    error: Option<String>,
    busy: bool,
    /// The package revision this listing reflects (`plugins:changed`).
    listed_revision: u64,
    /// An enable that failed, until the next listing says whether the
    /// package is on (its start failed: a row failure) or off (refused: the
    /// dialog's error).
    pending_failure: Option<(String, String)>,
    /// The newest listing asked for; an older one landing late is dropped.
    listing: u64,
    /// The plugins' own settings sections ("AI / Nano Banana", "AI /
    /// Upscale": their API keys), after the plugin list as in
    /// `PluginSettings.svelte`.
    keys: Entity<crate::ui::plugin_keys::PluginKeysView>,
    _changed: Subscription,
}

impl EventEmitter<DialogEvent> for PluginsView {}

impl PluginsView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        // Another window or the host changed the packages: list again.
        let changed = cx.observe_global::<AppState>(|this: &mut Self, cx| {
            if AppState::get(cx).packages_revision != this.listed_revision {
                this.refresh(cx);
            }
        });
        let keys = cx.new(|cx| crate::ui::plugin_keys::PluginKeysView::new(window, cx));
        let mut view = Self {
            query: String::new(),
            page: None,
            packages: None,
            error: None,
            busy: false,
            listed_revision: 0,
            pending_failure: None,
            listing: 0,
            keys,
            _changed: changed,
        };
        view.refresh(cx);
        view
    }

    pub fn packages(&self) -> Option<&[Package]> {
        self.packages.as_deref()
    }

    fn searching(&self) -> bool {
        !self.query.trim().is_empty()
    }

    /// The page shown: none while searching, or once its package is removed.
    pub fn shown_page(&self) -> Option<&str> {
        let page = self.page.as_deref().filter(|_| !self.searching())?;
        let installed = self.packages.iter().flatten().any(|p| p.id == page);
        (installed || built_ins().iter().any(|p| p.id == page)).then_some(page)
    }

    /// Whether the page shown includes this plugin.
    fn on_page(&self, id: &str) -> bool {
        self.shown_page().is_none_or(|page| page == id)
    }

    /// Settings show on a plugin's own page and in what a search finds.
    fn shows_settings(&self) -> bool {
        self.searching() || self.shown_page().is_some()
    }

    /// Shows one plugin's page, or all plugins.
    pub fn select_page(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        self.page = id;
        self.sync_keys(cx);
        cx.notify();
    }

    /// Settings' filter.
    pub fn set_query(&mut self, query: String, cx: &mut Context<Self>) {
        self.query = query;
        self.sync_keys(cx);
        cx.notify();
    }

    fn sync_keys(&mut self, cx: &mut Context<Self>) {
        let only = self.shown_page().map(str::to_string);
        let query = self.query.clone();
        self.keys.update(cx, |keys, cx| {
            keys.set_query(query, cx);
            keys.set_only(only, cx);
        });
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn busy(&self) -> bool {
        self.busy
    }

    /// Lists the packages; failures of packages no longer enabled go.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.listed_revision = AppState::get(cx).packages_revision;
        self.listing += 1;
        let listing = self.listing;
        let list = AppState::get(cx).packages.list();
        cx.spawn(async move |this, cx| {
            let result = list.await;
            this.update(cx, |this, cx| {
                if this.listing != listing {
                    return;
                }
                match result {
                    Ok(list) => {
                        if let Some((id, e)) = this.pending_failure.take() {
                            match list.iter().find(|p| p.id == id) {
                                Some(p) if p.enabled => {
                                    cx.global_mut::<AppState>().package_failures.record(&id, e)
                                }
                                Some(p) => this.error = Some(format!("{}: {e}", p.name)),
                                None => this.error = Some(e),
                            }
                        }
                        cx.global_mut::<AppState>().package_failures.prune(&list);
                        plugins::sync_installed_packages(list.clone(), cx);
                        this.packages = Some(list);
                    }
                    Err(e) => this.error = Some(e),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Runs one package action, then lists again; one at a time.
    fn act(
        &mut self,
        work: crate::model::plugins::Reply<()>,
        failed: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = work.await;
            this.update(cx, |this, cx| {
                this.busy = false;
                match (result, failed) {
                    (Err(e), Some(id)) => this.pending_failure = Some((id, e)),
                    (Err(e), None) => this.error = Some(e),
                    (Ok(()), _) => {}
                }
                // Every window's dialog lists again.
                cx.global_mut::<AppState>().packages_revision += 1;
                this.refresh(cx);
            })
            .ok();
        })
        .detach();
    }

    pub fn set_package_enabled(&mut self, id: &str, enabled: bool, cx: &mut Context<Self>) {
        let work = AppState::get(cx).packages.set_enabled(id.into(), enabled);
        self.act(work, enabled.then(|| id.to_string()), cx);
    }

    pub fn remove_package(&mut self, id: &str, cx: &mut Context<Self>) {
        let work = AppState::get(cx).packages.uninstall(id.into());
        self.act(work, None, cx);
    }

    /// Install plugin…: the app's own file picker over package files
    /// (`installed.ts`: `pick_file` with `extensions: ["teplugin"]`), then
    /// the shared installer. Returns the picker error when opening the picker
    /// itself failed; the dialog's button shows it in `#package-error`, the
    /// palette command (outside the dialog) as a toast.
    pub fn install(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<String> {
        if self.busy {
            return None;
        }
        let request = crate::domain::file_picker::PickerRequest {
            title: "Install plugin package".into(),
            extensions: vec!["teplugin".into()],
            ..Default::default()
        };
        let picked = match crate::ui::open_file_picker(request, Some(window.bounds()), cx) {
            Ok((picked, _)) => picked,
            // The caller reports it: the dialog's own button in
            // `#package-error`, the palette command as a toast.
            Err(error) => return Some(error),
        };
        cx.spawn(async move |this, cx| {
            if let Ok(Some(mut paths)) = picked.await {
                if !paths.is_empty() {
                    let path = crate::domain::wire::native(&paths.remove(0));
                    this.update(cx, |this, cx| this.install_path(path, cx)).ok();
                }
            }
        })
        .detach();
        None
    }

    /// Installs the package file at `path`.
    pub fn install_path(&mut self, path: std::path::PathBuf, cx: &mut Context<Self>) {
        if self.busy {
            self.error = Some("Another plugin action is still running; try again.".into());
            return cx.notify();
        }
        let install = AppState::get(cx)
            .packages
            .install(crate::domain::wire::to_wire(&path));
        let work: crate::model::plugins::Reply<()> =
            Box::pin(async move { install.await.map(|_| ()) });
        self.act(work, None, cx);
    }

    /// `PluginSettings.svelte:15-28`: each plugin's name, description and
    /// switch, nothing else; its settings rows are its own section's
    /// (`ui::plugin_keys`, `PX3-N2`).
    fn render_builtins(&self, tk: &Tokens, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        // `.setting-row:last-child { border-bottom: none }`: the last
        // plugin's row, shown or filtered out.
        let last = built_ins().last().map(|p| p.id);
        for plugin in self.shown_built_ins() {
            let on = plugins::is_enabled(&plugin, cx);
            let id = plugin.id;
            out.push(
                row(
                    SharedString::from(format!("plugin-row-{id}")),
                    plugin.name.into(),
                    plugin.description.into(),
                    tk,
                )
                .when(last == Some(id), |d| d.border_b_0())
                .child(
                    toggle(format!("plugin-toggle-{id}").into(), on, tk)
                        .test_support()
                        .on_click(cx.listener(move |_, _, _, cx| {
                            plugins::set_enabled(id, !on, cx);
                            cx.notify();
                        })),
                )
                .test_support()
                .into_any_element(),
            );
        }
        out
    }

    fn render_install(&self, tk: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.busy;
        row(
            "installed-packages".into(),
            "Installed packages".into(),
            "Add a .teplugin package from disk.".into(),
            tk,
        )
        .child(
            button::sized_frame_enabled(
                "install-plugin",
                button::Family::Modal,
                button::Kind::Secondary,
                button::Size::Regular,
                !busy,
                tk.t.background,
                tk,
            )
            .test_support()
            .on_click(cx.listener(|this, _, w, cx| {
                if let Some(error) = this.install(w, cx) {
                    this.error = Some(error);
                    cx.notify();
                }
            }))
            .child("Install plugin\u{2026}".test_text("Install plugin\u{2026}")),
        )
        .into_any_element()
    }

    fn render_packages(&self, tk: &Tokens, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let busy = self.busy;
        let mut out: Vec<AnyElement> = Vec::new();
        if self.shows_install() {
            out.push(self.render_install(tk, cx));
        }
        if let Some(e) = &self.error {
            // `.packages > .package-error { margin: 0 0 8px }`, 12px.
            out.push(
                div()
                    .id("package-error")
                    .test_support()
                    .mb(tk.px(8.))
                    .text_size(tk.text_px(12.))
                    .text_color(tk.c(|t| t.critical))
                    .child(e.clone().test_text(e.clone()))
                    .into_any_element(),
            );
        }
        let Some(packages) = &self.packages else {
            return out;
        };
        if packages.is_empty() && self.shows_install() {
            // `.packages-empty { padding: 12px 0; font-size: 12px }`.
            out.push(
                div()
                    .id("packages-empty")
                    .test_support()
                    .py(tk.px(12.))
                    .text_size(tk.text_px(12.))
                    .text_color(tk.c(|t| t.text_tertiary))
                    .child(EMPTY.test_text(EMPTY))
                    .into_any_element(),
            );
        }
        let failures = AppState::get(cx).package_failures.clone();
        for (ix, p) in packages
            .iter()
            .filter(|p| self.shows_package(p))
            .enumerate()
        {
            let id = p.id.clone();
            let on = p.enabled;
            let failure = failures.get(&p.id).map(str::to_string);
            let version = format!("Version {}", p.version);
            let ui_note = if p.has_native_ui() {
                NATIVE_UI
            } else {
                WEB_ONLY
            };
            let remove_id = id.clone();
            out.push(
                div()
                    .id(("package-row", ix))
                    .test_support()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(tk.px(4.))
                    .py(tk.px(12.))
                    .border_b_1()
                    .border_color(tk.c(|t| t.divider.over(t.background)))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(tk.px(12.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(tk.px(2.))
                                    .child(label_text(&p.name, 14., FontWeight::MEDIUM, tk))
                                    .child(small_text(&p.description, tk))
                                    .child(small_text(&version, tk))
                                    .child(small_text(ui_note, tk)),
                            )
                            .child(
                                toggle(SharedString::from(format!("package-toggle-{ix}")), on, tk)
                                    .test_support()
                                    .when(busy, |d| d.opacity(0.5))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.set_package_enabled(&id, !on, cx)
                                    })),
                            )
                            .child(
                                button::sized_frame_enabled(
                                    ("package-remove", ix),
                                    button::Family::Modal,
                                    button::Kind::Danger,
                                    button::Size::Regular,
                                    !busy,
                                    tk.t.background,
                                    tk,
                                )
                                .test_support()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.remove_package(&remove_id, cx)
                                }))
                                .child("Remove".test_text("Remove")),
                            ),
                    )
                    .when_some(failure, |d, f| {
                        d.child(
                            div()
                                .id(("package-failure", ix))
                                .test_support()
                                .text_size(tk.text_px(12.))
                                .text_color(tk.c(|t| t.critical))
                                .child(f.clone().test_text(f)),
                        )
                    })
                    .into_any_element(),
            );
        }
        out
    }
}

fn label_text(text: &str, size: f32, weight: FontWeight, tk: &Tokens) -> Div {
    div()
        .text_size(tk.text_px(size))
        .font_weight(weight)
        .text_color(tk.c(|t| t.text_primary))
        .overflow_hidden()
        .text_ellipsis()
        .child(text.to_string().test_text(text.to_string()))
}

fn small_text(text: &str, tk: &Tokens) -> Div {
    div()
        .text_size(tk.text_px(12.))
        .text_color(tk.c(|t| t.text_tertiary))
        .child(text.to_string().test_text(text.to_string()))
}

/// A setting row with a dynamic label (`.setting-row`): label and
/// description on the left, the caller's control on the right.
pub(crate) fn row(
    id: SharedString,
    label: String,
    description: String,
    tk: &Tokens,
) -> Stateful<Div> {
    div()
        .id(id)
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(tk.px(16.))
        .py(tk.px(12.))
        .border_b_1()
        .border_color(tk.c(|t| t.divider.over(t.background)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(tk.px(2.))
                .child(label_text(&label, 14., FontWeight::MEDIUM, tk))
                .child(small_text(&description, tk)),
        )
}

impl PluginsView {
    /// Every plugin's id, name and whether it is on: packages, then built-ins.
    pub fn entries(&self, cx: &App) -> Vec<(String, String, bool)> {
        let packages = self.packages.iter().flatten();
        packages
            .map(|p| (p.id.clone(), p.name.clone(), p.enabled))
            .chain(
                built_ins()
                    .iter()
                    .map(|p| (p.id.into(), p.name.into(), plugins::is_enabled(p, cx))),
            )
            .collect()
    }

    fn shown_built_ins(&self) -> Vec<plugins::BuiltIn> {
        let q = self.query.trim().to_lowercase();
        built_ins()
            .into_iter()
            .filter(|p| self.on_page(p.id))
            .filter(|p| {
                [p.name, p.description]
                    .iter()
                    .any(|t| t.to_lowercase().contains(&q))
            })
            .collect()
    }

    fn shows_install(&self) -> bool {
        self.shown_page().is_none()
            && crate::domain::settings::matches_query(
                &self.query,
                crate::domain::settings::PLUGINS_TERMS,
            )
    }

    fn shows_package(&self, p: &Package) -> bool {
        self.on_page(&p.id) && p.matches(&self.query)
    }

    /// The installed packages' own settings that show.
    fn shown_sections(&self, cx: &App) -> Vec<(String, SettingsSectionDecl)> {
        let q = self.query.trim().to_lowercase();
        let has = |t: &str| t.to_lowercase().contains(&q);
        let mut sections = plugins::installed_settings_sections(cx);
        sections.retain(|(id, section)| {
            self.on_page(id)
                && (has(&section.title)
                    || section.description.as_deref().is_some_and(has)
                    || section
                        .actions
                        .iter()
                        .any(|a| has(&a.label) || a.description.as_deref().is_some_and(has)))
        });
        sections
    }

    /// Whether Settings' filter finds anything here.
    pub fn has_results(&self, cx: &App) -> bool {
        self.shows_install()
            || !self.shown_built_ins().is_empty()
            || self
                .packages
                .iter()
                .flatten()
                .any(|p| self.shows_package(p))
            || !self.shown_sections(cx).is_empty()
            || self.keys.read(cx).has_results(cx)
    }

    fn render_installed_settings(&self, tk: &Tokens, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        for (pkg_id, section) in self.shown_sections(cx) {
            let action_rows: Vec<AnyElement> = section
                .actions
                .iter()
                .map(|act| {
                    let pid = pkg_id.clone();
                    let action = act.action.clone();
                    let btn_id =
                        SharedString::from(format!("pkg-action-{}-{}", section.id, act.id));
                    row(
                        SharedString::from(format!("pkg-row-{}-{}", section.id, act.id)),
                        act.label.clone(),
                        act.description.clone().unwrap_or_default(),
                        tk,
                    )
                    .test_support()
                    .child(
                        button::sized_frame_enabled(
                            btn_id,
                            button::Family::Modal,
                            button::Kind::Secondary,
                            button::Size::Regular,
                            true,
                            tk.t.background,
                            tk,
                        )
                        .test_support()
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(DialogEvent::RunPluginAction {
                                package_id: pid.clone(),
                                action: action.clone(),
                            });
                        }))
                        .child(act.label.clone().test_text(act.label.clone())),
                    )
                    .into_any_element()
                })
                .collect();
            out.push(
                div()
                    .id(SharedString::from(format!("pkg-section-{}", section.id)))
                    .test_support()
                    .w_full()
                    .flex()
                    .flex_col()
                    .mt(tk.px(24.))
                    .child(
                        div()
                            .mb(tk.px(12.))
                            .text_size(tk.text_px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(tk.c(|t| t.text_secondary))
                            .child(section.title.clone().test_text(section.title.clone())),
                    )
                    .when_some(section.description.clone(), |d, desc| {
                        d.child(small_text(&desc, tk))
                    })
                    .children(action_rows)
                    .into_any_element(),
            );
        }
        out
    }
}

impl Render for PluginsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = Tokens::get(cx);
        let builtins = self.render_builtins(&tk, cx);
        let packages = self.render_packages(&tk, cx);
        let settings = self
            .shows_settings()
            .then(|| self.render_installed_settings(&tk, cx));
        let divider = tk.c(|t| t.divider.over(t.background));
        div()
            .id("plugins-body")
            .test_support()
            .w_full()
            .flex()
            .flex_col()
            .when(!packages.is_empty(), |d| {
                d.child(
                    div()
                        .id("plugins-packages")
                        .test_support()
                        .flex_none()
                        .flex()
                        .flex_col()
                        .when(!builtins.is_empty(), |d| {
                            d.mb(tk.px(8.)).border_b_1().border_color(divider)
                        })
                        .children(packages),
                )
            })
            .children(builtins)
            .when_some(settings, |d, sections| {
                d.child(div().flex_none().h(tk.px(24.)))
                    .child(self.keys.clone())
                    .children(sections)
            })
    }
}
