//! Settings' Plugins (`e2e/plugins-installed-packages.spec.ts`,
//! `plugins-settings-menu.spec.ts`, `plugin-system.spec.ts`): built-in
//! plugins switch on and off, AI Rename's settings persist, and installed
//! packages list, install, enable, disable and remove through the
//! `Packages` seam (an in-memory catalogue here; ADR 0033). A package
//! failure stays on its row only while the package is enabled (#1597).

use crate::common;

use common::ai::{fixture, Fixture, Scripted};
use common::layout::{self, Axis, Role};
use explorer_gpui::domain::settings::Section;
use explorer_gpui::model::plugins::{Memory, Package};
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::plugins_dialog::{PluginsView, EMPTY, WEB_ONLY};
use explorer_gpui::ui::workspace::Overlay;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Entity, TestAppContext};

fn package(id: &str, name: &str, version: &str, enabled: bool) -> Package {
    Package {
        id: id.into(),
        name: name.into(),
        description: format!("{name} for tests"),
        version: version.into(),
        enabled,
        sdk_version: 3,
        ui_protocol: None,
        contributes: None,
    }
}

fn with_packages(cx: &mut TestAppContext, packages: Memory) -> Fixture {
    fixture(cx, Scripted::available(), &["notes.md"], &[], move |s| {
        s.packages = std::sync::Arc::new(packages)
    })
}

fn catalogue() -> Memory {
    let m = Memory::default();
    m.0.lock().unwrap().packages = vec![
        package("xnmp.trace-explorer", "Trace Explorer", "1.4.2", false),
        package("md.tools", "Markdown Tools", "0.9.0", false),
    ];
    m
}

fn dialog(cx: &mut TestAppContext, fx: &Fixture) -> Option<Entity<PluginsView>> {
    fx.ws.read_with(cx, |ws, cx| match ws.overlay() {
        Some(Overlay::Settings(v)) if v.read(cx).active_section() == Section::Plugins => {
            Some(v.read(cx).plugins().clone())
        }
        _ => None,
    })
}

fn click(cx: &mut TestAppContext, fx: &Fixture, id: impl Into<gpui_kit::ElementId>) {
    let id = id.into();
    // Scroll the control into view: a package row or a plugin section's
    // row below the fold, or a built-in above it.
    let past = fx.with_window(cx, |w, _| {
        let body = w.find_all("settings-body").first().map(|b| b.bounds())?;
        let b = w.find(id.clone()).bounds();
        if b.bottom() > body.bottom() {
            Some(-(b.bottom() - body.bottom() + gpui_kit::px(16.)))
        } else if b.top() < body.top() {
            Some(body.top() - b.top() + gpui_kit::px(16.))
        } else {
            None
        }
    });
    if let Some(by) = past {
        fx.with_window(cx, |w, cx| {
            w.scroll(
                "settings-body",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(gpui_kit::px(0.), by)),
                cx,
            )
        });
        fx.settle(cx);
    }
    fx.with_window(cx, |w, cx| w.click(id, cx));
    fx.settle(cx);
}

fn open(cx: &mut TestAppContext, fx: &Fixture) {
    fx.palette(cx, "Plugins");
    fx.keys(cx, "enter");
    assert!(dialog(cx, fx).is_some(), "the palette's Plugins opens it");
}

/// Shows one plugin's page from the sidebar, ending any search.
fn page(cx: &mut TestAppContext, fx: &Fixture, id: &str) {
    if !shows(cx, fx, "plugins-nav") {
        click(cx, fx, "settings-nav-plugins");
    }
    let link = format!("plugins-nav-{id}");
    fx.with_window(cx, |w, cx| w.click(link, cx));
    fx.settle(cx);
}

fn shows(cx: &mut TestAppContext, fx: &Fixture, id: &str) -> bool {
    let id = id.to_string();
    fx.with_window(cx, |w, _| w.try_find(id).is_some())
}

/// Settings > Plugins: the sidebar lists every plugin, and picking one leaves
/// only its own switch and settings.
#[gpui_kit::test]
fn the_sidebar_shows_one_plugin_at_a_time(cx: &mut TestAppContext) {
    let packages = catalogue();
    let fx = with_packages(cx, packages.clone());
    open(cx, &fx);
    let listed = fx.texts_in(cx, "plugins-nav");
    for want in ["Trace Explorer", "Markdown Tools", "AI Rename"] {
        assert!(listed.contains(&want.to_string()), "{want} in {listed:?}");
    }
    assert!(
        !shows(cx, &fx, "plugin-key-ai-rename"),
        "settings wait on their plugin's page"
    );
    let size = |cx: &mut TestAppContext| fx.with_window(cx, |w, _| w.find("settings").bounds());
    let before = size(cx);

    page(cx, &fx, "ai-rename");
    assert!(shows(cx, &fx, "plugin-toggle-ai-rename"));
    assert!(shows(cx, &fx, "plugin-key-ai-rename"));
    assert!(!shows(cx, &fx, "plugin-toggle-ai-organize"));
    assert!(!shows(cx, &fx, "plugin-key-ai-organize"));
    assert!(!shows(cx, &fx, "install-plugin"));
    assert_eq!(size(cx), before, "the dialog keeps its size");

    // A search looks through every plugin; picking one ends it.
    click(cx, &fx, "settings-filter");
    cx.simulate_input(fx.handle, "destination suggestions");
    fx.settle(cx);
    assert!(shows(cx, &fx, "plugin-key-ai-organize"));
    page(cx, &fx, "md.tools");
    let body = fx.texts_in(cx, "plugins-body");
    assert!(body.contains(&"Version 0.9.0".to_string()), "{body:?}");
    assert!(!body.contains(&"Trace Explorer".to_string()), "{body:?}");

    // The switch and Remove act on the plugin shown; removed, its page goes.
    click(cx, &fx, "package-toggle-0");
    click(cx, &fx, ("package-remove", 0usize));
    assert_eq!(
        packages.0.lock().unwrap().calls,
        ["enable md.tools true", "uninstall md.tools"]
    );
    assert!(shows(cx, &fx, "install-plugin"), "back to all plugins");

    // The Plugins entry goes back to all of them; another section closes them.
    page(cx, &fx, "ai-rename");
    click(cx, &fx, "settings-nav-plugins");
    assert!(shows(cx, &fx, "install-plugin"));
    click(cx, &fx, "settings-nav-appearance");
    assert!(!shows(cx, &fx, "plugins-nav"));
    assert!(!shows(cx, &fx, "plugins-body"));
}

/// The card clips to a rectangle, so the sidebar's fill has to follow the
/// card's rounded corners: nothing of it shows in them.
#[gpui_kit::test]
fn the_sidebar_keeps_the_dialogs_left_corners_round(cx: &mut TestAppContext) {
    let fx = with_packages(cx, catalogue());
    let fill = cx.read(|cx| {
        let t = explorer_gpui::ui::theme::Tokens::get(cx).t;
        explorer_gpui::ui::theme::hsla(t.pressed.over(t.background))
    });
    fx.keys(cx, "ctrl-,");
    // Past the opening animation.
    fx.settle(cx);
    let b = layout::Rect::of(fx.with_window(cx, |w, _| w.find("settings-sidebar").bounds()));
    let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
    let filled = |x: f32, y: f32| {
        matches!(common::paint::top_paint(&quads, scale, gpui_kit::point(x, y)),
            Some(common::paint::Paint::Solid(c)) if common::paint::same(c, fill))
    };
    assert!(
        filled(b.x0 + 3., (b.y0 + b.y1) / 2.),
        "the sidebar is filled"
    );
    assert!(!filled(b.x0 + 1., b.y0 + 1.), "top left");
    assert!(!filled(b.x0 + 1., b.y1 - 1.), "bottom left");
}

#[gpui_kit::test]
fn settings_opens_plugins_and_escape_closes_it(cx: &mut TestAppContext) {
    let fx = with_packages(cx, catalogue());
    fx.keys(cx, "ctrl-,");
    // Settings search is fuzzy like the WebView's (`matchesSettingsQuery`), so
    // a bare "plugins" also lists rows whose long descriptions hold those
    // letters in order and pushes the link below the fold; the Plugins
    // section's own terms narrow it to the link.
    cx.simulate_input(fx.handle, "extensions packages");
    fx.settle(cx);
    click(cx, &fx, "settings-nav-plugins");
    assert!(dialog(cx, &fx).is_some());
    assert!(shows(cx, &fx, "settings-sidebar"), "in the same menu");
    let texts = fx.texts_in(cx, "settings");
    for want in ["Installed packages", "Install plugin\u{2026}"] {
        assert!(texts.contains(&want.to_string()), "{want} in {texts:?}");
    }
    fx.keys(cx, "escape");
    assert!(dialog(cx, &fx).is_none());
}

#[gpui_kit::test]
fn packages_list_with_their_version_and_where_their_interface_runs(cx: &mut TestAppContext) {
    let fx = with_packages(cx, catalogue());
    open(cx, &fx);
    let texts = fx.texts_in(cx, "settings");
    for want in [
        "Trace Explorer",
        "Version 1.4.2",
        "Markdown Tools",
        "Version 0.9.0",
        WEB_ONLY,
    ] {
        assert!(texts.contains(&want.to_string()), "{want} in {texts:?}");
    }
    // The filter narrows by name, description and version.
    cx.simulate_input(fx.handle, "0.9");
    fx.settle(cx);
    let texts = fx.texts_in(cx, "plugins-body");
    assert!(texts.contains(&"Markdown Tools".to_string()));
    assert!(!texts.contains(&"Trace Explorer".to_string()));
}

/// #2323: Settings' filter, from any section, finds an installed plugin.
#[gpui_kit::test]
fn the_settings_filter_finds_an_installed_plugin(cx: &mut TestAppContext) {
    let fx = with_packages(cx, catalogue());
    fx.keys(cx, "ctrl-,");
    cx.simulate_input(fx.handle, "trace explorer");
    fx.settle(cx);
    let found = fx.texts_in(cx, "plugins-body");
    assert!(found.contains(&"Version 1.4.2".to_string()), "{found:?}");
    assert!(!found.contains(&"Markdown Tools".to_string()), "{found:?}");
    assert!(shows(cx, &fx, "settings-nav-plugins"));
}

#[gpui_kit::test]
fn enable_disable_and_remove_reach_the_lifecycle(cx: &mut TestAppContext) {
    let packages = catalogue();
    let fx = with_packages(cx, packages.clone());
    open(cx, &fx);
    click(cx, &fx, "package-toggle-0");
    assert!(packages.0.lock().unwrap().packages[0].enabled);
    click(cx, &fx, "package-toggle-0");
    assert!(!packages.0.lock().unwrap().packages[0].enabled);
    click(cx, &fx, ("package-remove", 0usize));
    click(cx, &fx, ("package-remove", 0usize));
    assert!(packages.0.lock().unwrap().packages.is_empty());
    assert!(fx.texts_in(cx, "settings").contains(&EMPTY.to_string()));
    assert_eq!(
        packages.0.lock().unwrap().calls,
        [
            "enable xnmp.trace-explorer true",
            "enable xnmp.trace-explorer false",
            "uninstall xnmp.trace-explorer",
            "uninstall md.tools"
        ]
    );
}

#[gpui_kit::test]
fn a_start_failure_shows_on_its_row_until_the_package_is_disabled(cx: &mut TestAppContext) {
    let packages = catalogue();
    let failure = "Trace Explorer was installed but could not start: backend exited";
    packages
        .0
        .lock()
        .unwrap()
        .start_errors
        .insert("xnmp.trace-explorer".into(), failure.into());
    let fx = with_packages(cx, packages.clone());
    open(cx, &fx);
    click(cx, &fx, "package-toggle-0");
    assert!(fx
        .texts_in(cx, ("package-failure", 0usize))
        .contains(&failure.to_string()));
    // Disabling it clears the failure (#1597): it described that install.
    click(cx, &fx, "package-toggle-0");
    assert!(!fx.texts_in(cx, "settings").contains(&failure.to_string()));
    // Re-enabled cleanly, nothing stale comes back.
    packages.0.lock().unwrap().start_errors.clear();
    click(cx, &fx, "package-toggle-0");
    assert!(!fx.texts_in(cx, "settings").contains(&failure.to_string()));
}

/// A catalogue whose enable and disable wait until the test releases them,
/// as the platform's lifecycle does while it starts or stops a package.
/// Like the platform's, its work starts only when its reply is awaited.
#[derive(Clone)]
struct Held {
    inner: Memory,
    gates: std::sync::Arc<std::sync::Mutex<Vec<futures::channel::oneshot::Sender<()>>>>,
}

impl explorer_gpui::model::plugins::Packages for Held {
    fn list(&self) -> explorer_gpui::model::plugins::Reply<Vec<Package>> {
        self.inner.list()
    }
    fn install(&self, path: String) -> explorer_gpui::model::plugins::Reply<Package> {
        self.inner.install(path)
    }
    fn set_enabled(&self, id: String, enabled: bool) -> explorer_gpui::model::plugins::Reply<()> {
        let (tx, rx) = futures::channel::oneshot::channel();
        self.gates.lock().unwrap().push(tx);
        let inner = self.inner.clone();
        Box::pin(async move {
            rx.await.ok();
            inner.set_enabled(id, enabled).await
        })
    }
    fn uninstall(&self, id: String) -> explorer_gpui::model::plugins::Reply<()> {
        self.inner.uninstall(id)
    }
    fn invoke(
        &self,
        origin: String,
        package_id: String,
        method: String,
        params: serde_json::Value,
    ) -> explorer_gpui::model::plugins::Reply<serde_json::Value> {
        self.inner.invoke(origin, package_id, method, params)
    }
}

/// `f57df1adb` (#151): a second switch while the first is still applying
/// starts no second lifecycle change, so the two can never finish in the
/// wrong order and leave the package in the state the switch did not show.
#[gpui_kit::test]
fn a_switch_while_another_applies_starts_no_second_change(cx: &mut TestAppContext) {
    let packages = catalogue();
    let held = Held {
        inner: packages.clone(),
        gates: Default::default(),
    };
    let seam = held.clone();
    let fx = fixture(cx, Scripted::available(), &["notes.md"], &[], move |s| {
        s.packages = std::sync::Arc::new(seam)
    });
    open(cx, &fx);
    click(cx, &fx, "package-toggle-0");
    click(cx, &fx, "package-toggle-0");
    for gate in held.gates.lock().unwrap().drain(..) {
        gate.send(()).ok();
    }
    fx.settle(cx);
    assert_eq!(
        packages.0.lock().unwrap().calls,
        ["enable xnmp.trace-explorer true"],
        "one change ran"
    );
    assert!(packages.0.lock().unwrap().packages[0].enabled);
}

#[gpui_kit::test]
fn a_refused_enable_is_the_dialogs_error_and_the_package_stays_off(cx: &mut TestAppContext) {
    let packages = catalogue();
    let refusal = "Plugin services are unavailable: the profile is owned by process 42";
    packages
        .0
        .lock()
        .unwrap()
        .enable_errors
        .insert("xnmp.trace-explorer".into(), refusal.into());
    let fx = with_packages(cx, packages.clone());
    open(cx, &fx);
    click(cx, &fx, "package-toggle-0");
    assert_eq!(
        fx.texts_in(cx, "package-error"),
        [format!("Trace Explorer: {refusal}")]
    );
    assert!(!packages.0.lock().unwrap().packages[0].enabled);
}

#[gpui_kit::test]
fn install_plugin_picks_a_package_file_and_lists_it(cx: &mut TestAppContext) {
    let packages = Memory::default();
    let fx = with_packages(cx, packages.clone());
    let file = fx.root.join("demo.teplugin");
    std::fs::write(&file, "package").unwrap();
    packages.0.lock().unwrap().installable.push((
        explorer_gpui::domain::wire::to_wire(&file),
        package("demo.pkg", "Demo Package", "2.0.0", true),
    ));
    let before = cx.windows();
    fx.palette(cx, "Install Plugin");
    fx.keys(cx, "enter");
    // The app's own picker (`pick_file`), over package files only.
    let picker = *cx
        .windows()
        .iter()
        .find(|w| !before.contains(w))
        .expect("the picker opened");
    let ws = cx
        .update(|cx| explorer_gpui::ui::workspace_of(picker, cx))
        .unwrap();
    common::settle(cx, picker, 3);
    let listed = ws.read_with(cx, |ws, cx| {
        let state = &ws.active_pane().read(cx).state;
        (0..state.len())
            .map(|i| state.path_at(i))
            .collect::<Vec<_>>()
    });
    assert_eq!(
        listed,
        [fx.path("demo.teplugin")],
        "notes.md is not a package"
    );
    let row = format!("entry-{}", fx.path("demo.teplugin"));
    cx.update_window(picker, |_, w, cx| w.double_click(row, cx))
        .unwrap();
    fx.settle(cx);
    assert!(fx
        .texts_in(cx, "settings")
        .contains(&"Demo Package".to_string()));
    // A file that is not a package reports why.
    let other = fx.root.join("notes.md");
    dialog(cx, &fx)
        .unwrap()
        .update(cx, |v, cx| v.install_path(other, cx));
    fx.settle(cx);
    assert!(fx
        .texts_in(cx, "package-error")
        .contains(&"Not a plugin package".to_string()));
}

#[gpui_kit::test]
fn built_in_switches_and_ai_rename_settings_persist(cx: &mut TestAppContext) {
    let fx = with_packages(cx, Memory::default());
    open(cx, &fx);
    click(cx, &fx, "plugin-toggle-ai-columns");
    assert_eq!(
        cx.update(|cx| AppState::get(cx)
            .settings
            .plugins_enabled
            .get("ai-columns")
            .copied()),
        Some(false)
    );
    page(cx, &fx, "ai-rename");
    click(cx, &fx, "ai-rename-count-value");
    click(cx, &fx, ("ai-rename-count-option", 4usize));
    assert_eq!(fx.texts_in(cx, "ai-rename-count-value"), ["5"]);
    click(cx, &fx, "ai-rename-inline-toggle");
    let store = cx.update(|cx| AppState::get(cx).store.clone());
    assert_eq!(store.ai_rename_count, Some(5));
    assert_eq!(store.ai_rename_inline, Some(false));
    // Switching AI Rename off removes its menu action.
    click(cx, &fx, "plugin-toggle-ai-rename");
    fx.keys(cx, "escape");
    fx.right_click(cx, "notes.md");
    fx.menu_click(cx, "AI");
    assert_eq!(
        fx.texts_in(cx, "ai-submenu"),
        ["Suggest destination\u{2026}"]
    );
}

#[gpui_kit::test]
fn the_dialog_keeps_its_rows_inside_it_at_any_width(cx: &mut TestAppContext) {
    let fx = with_packages(cx, catalogue());
    open(cx, &fx);
    for width in [480.0f32, 900., 1600.] {
        let vcx = &mut gpui_kit::VisualTestContext::from_window(fx.handle, cx);
        vcx.simulate_resize(gpui_kit::size(gpui_kit::px(width), gpui_kit::px(800.)));
        fx.settle(cx);
        let s = fx.with_window(cx, |w, _| {
            let content = layout::Rect::of(w.find("plugins-body").bounds());
            layout::collect(
                w,
                "plugins dialog",
                &["plugins-body"],
                content,
                Axis::Y,
                |id| {
                    if id.starts_with("package-row") || id.starts_with("plugin-row") {
                        Some(Role::Item)
                    } else {
                        None
                    }
                },
            )
        });
        layout::assert_clean(&s, &format!("plugins dialog at {width}px"));
    }
}

/// `plugins-settings-menu.spec.ts` "Settings opens a separate Plugins menu
/// and changes persist there": the AI plugins' Gemini API Key rows ("AI /
/// Rename Suggestions", "AI / Destination Suggestions") store their key in
/// the plugin storage the WebView reads (`plugin.ai-organize.json`'s
/// `apiKey`), and reopening the dialog shows it stored. The field is
/// write-only: the key is never drawn.
#[gpui_kit::test]
fn the_ai_plugins_gemini_keys_save_to_their_plugin_storage(cx: &mut TestAppContext) {
    use explorer_gpui::model::image_jobs::{KeyedPlugin, MemoryKeys};
    let keys = MemoryKeys::default();
    let store = keys.clone();
    let fx = fixture(cx, Scripted::available(), &["notes.md"], &[], move |s| {
        s.plugin_keys = std::sync::Arc::new(store)
    });
    fx.keys(cx, "ctrl-,");
    cx.simulate_input(fx.handle, "Gemini API Key");
    fx.settle(cx);
    // The key rows find the Plugins section (the search is fuzzy, so other
    // rows match too: the link is the last section, scrolled to).
    fx.with_window(cx, |w, cx| {
        w.scroll(
            "settings-body",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(-4000.))),
            cx,
        )
    });
    fx.settle(cx);
    assert!(
        !fx.with_window(cx, |w, _| w.try_find("settings-nav-shortcuts").is_some()),
        "Keyboard Shortcuts is its own section and does not match"
    );
    assert!(
        shows(cx, &fx, "plugin-key-ai-organize"),
        "the search shows the row itself"
    );
    click(cx, &fx, "settings-nav-plugins");
    assert!(dialog(cx, &fx).is_some());
    page(cx, &fx, "ai-organize");
    assert!(fx
        .texts_in(cx, "plugin-keys")
        .contains(&"AI / Destination Suggestions".to_string()));
    assert_eq!(fx.texts_in(cx, "plugin-key-state-ai-organize"), ["Not set"]);
    click(cx, &fx, "plugin-key-field-ai-organize");
    cx.simulate_input(fx.handle, "settings-menu-test-key");
    fx.settle(cx);
    click(cx, &fx, "plugin-key-save-ai-organize");
    let stored = |p: KeyedPlugin| keys.0.lock().unwrap().get(&p).cloned();
    assert_eq!(
        stored(KeyedPlugin::AiOrganize).as_deref(),
        Some("settings-menu-test-key")
    );
    assert_eq!(stored(KeyedPlugin::AiRename), None, "only its own plugin");
    assert_eq!(stored(KeyedPlugin::NanoBanana), None);
    fx.keys(cx, "escape");
    assert!(dialog(cx, &fx).is_none());
    open(cx, &fx);
    page(cx, &fx, "ai-organize");
    assert_eq!(
        fx.texts_in(cx, "plugin-key-state-ai-organize"),
        ["Stored"],
        "the key persists"
    );
    let all = fx.with_window(cx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .map(|t| t.text().to_string())
            .collect::<Vec<_>>()
    });
    assert!(!all.iter().any(|t| t.contains("settings-menu-test-key")));
    // Clear removes it; the rename row is independent.
    click(cx, &fx, "plugin-key-clear-ai-organize");
    assert_eq!(stored(KeyedPlugin::AiOrganize).as_deref(), Some(""));
    fx.keys(cx, "escape");
    fx.keys(cx, "ctrl-,");
    assert!(fx.ws.read_with(cx, |ws, _| matches!(
        ws.overlay(),
        Some(Overlay::Settings(_))
    )));
}

/// Item 12: AI Organize, when it activates with no key of its own, takes
/// AI Rename's (`seedApiKeyFromAiRename`); while it is off, nothing is
/// copied.
#[gpui_kit::test]
fn ai_organize_takes_ai_renames_key_when_it_activates(cx: &mut TestAppContext) {
    use explorer_gpui::model::image_jobs::{KeyedPlugin, MemoryKeys};
    let keys = MemoryKeys::default();
    keys.0
        .lock()
        .unwrap()
        .insert(KeyedPlugin::AiRename, "rename-placeholder".into());
    let store = keys.clone();
    let fx = fixture(cx, Scripted::available(), &["notes.md"], &[], move |s| {
        s.plugin_keys = std::sync::Arc::new(store);
        s.settings
            .plugins_enabled
            .insert("ai-organize".into(), false);
    });
    let stored = |p: KeyedPlugin| keys.0.lock().unwrap().get(&p).cloned();
    assert_eq!(stored(KeyedPlugin::AiOrganize), None, "off: nothing copied");
    cx.update(|cx| explorer_gpui::ui::plugins::set_enabled("ai-organize", true, cx));
    fx.settle(cx);
    assert_eq!(
        stored(KeyedPlugin::AiOrganize).as_deref(),
        Some("rename-placeholder")
    );
}

/// Plugins starts with the installed packages and Install, the built-ins
/// under them.
#[gpui_kit::test]
fn packages_are_listed_before_built_ins(cx: &mut TestAppContext) {
    let fx = with_packages(cx, Memory::default());
    open(cx, &fx);
    let texts = fx.texts_in(cx, "plugins-body");
    let at = |want: &str| {
        texts
            .iter()
            .position(|t| t == want)
            .unwrap_or_else(|| panic!("{want} in {texts:?}"))
    };
    let first_builtin = explorer_gpui::ui::plugins::built_ins()[0].name;
    assert!(at("Installed packages") < at("Install plugin\u{2026}"));
    assert!(at("Install plugin\u{2026}") < at(EMPTY));
    assert!(
        at(EMPTY) < at(first_builtin),
        "packages before built-ins: {texts:?}"
    );
    assert!(!texts.contains(&"Built-in plugins".to_string()));
}

/// `PX3-N1`: each built-in's line is its own manifest's `description`
/// (`PluginSettings.svelte:20` renders `plugin.description`), word for
/// word, not a paraphrase (`demo/index.ts:57`, `ai-rename/index.ts:107-108`,
/// `ai-organize/index.ts:116-117`).
#[gpui_kit::test]
fn each_plugin_row_shows_its_manifest_description(cx: &mut TestAppContext) {
    let fx = with_packages(cx, Memory::default());
    open(cx, &fx);
    for (row, want) in [
        (
            "plugin-row-ai-rename",
            "AI-suggested filenames \u{2014} right-click a file and pick a better name, or press Tab in the rename box to accept the inline suggestion. Sends the filename (and, for text files, a short content preview) to the language model you set up in Settings → AI, only when you invoke the action.",
        ),
        (
            "plugin-row-ai-organize",
            "AI-suggested destinations \u{2014} right-click a file and pick where it belongs. Sends the filename, candidate folder paths (and, for text files, a short content preview) to the language model you set up in Settings → AI, only when you invoke the action.",
        ),
        (
            "plugin-row-ai-columns",
            "Details columns filled in by a folder agent: right-click a column header, choose Add AI column\u{2026} and describe what to show. A Claude Code or Codex connection reads only the files it needs, read-only, in the folder you are viewing.",
        ),
    ] {
        let texts = fx.texts_in(cx, row);
        assert!(
            texts.iter().any(|t| t == want),
            "{row}: {want:?} in {texts:?}"
        );
    }
}

/// `PX3-N2`: the Plugins section lists only the plugins and their
/// switches (`PluginSettings.svelte:13-28`); AI Rename's "Number of
/// suggestions" and "Inline rename autocomplete" are rows of its own
/// registered section, "AI / Rename Suggestions", under its API key
/// (`ai-rename/index.ts:147-171`, sections after the Plugins section,
/// `PluginSettings.svelte:31-32`), with that section's help text.
#[gpui_kit::test]
fn ai_renames_settings_rows_sit_in_its_own_section(cx: &mut TestAppContext) {
    let fx = with_packages(cx, Memory::default());
    open(cx, &fx);
    page(cx, &fx, "ai-rename");
    let texts = fx.texts_in(cx, "plugins-body");
    let at = |want: &str| {
        texts
            .iter()
            .position(|t| t == want)
            .unwrap_or_else(|| panic!("{want} in {texts:?}"))
    };
    let section = at("AI / Rename Suggestions");
    assert!(
        at("AI Rename") < section,
        "its switch comes first: {texts:?}"
    );
    assert!(section < at("Number of suggestions"), "{texts:?}");
    assert!(at("Number of suggestions") < at("Inline rename autocomplete"));
    assert!(texts.iter().any(|t| t == "How many names to propose."));
    assert!(texts.iter().any(|t| t
        == "Suggest a name in the rename box (press Tab to accept). Queries the model each time a rename starts."));
    // The Plugins section holds no settings rows.
    let plugin_rows = fx.texts_in(cx, "plugin-row-ai-rename");
    assert!(!plugin_rows.iter().any(|t| t == "Number of suggestions"));
}

/// FRAC-R2, FRAC-R3 (`PluginSettings.svelte:31-80`): each plugin's
/// registered section is a `.settings-section`: its `.section-title`
/// (14px semibold, 8px under it, then its divider and 8px) over
/// `.setting-row`s whose last has no divider, 24px between sections. A
/// key's `.text-input` is 220px wide (`box-sizing: border-box`, `padding:
/// 6px 8px`) and 33.5px tall (`font: inherit` keeps the 1.5 line); "Number of
/// suggestions" is a `select` of 1 to 5 in the row's control slot, 220px
/// wide and 40px tall (WebKit's menulist), not a stepper. Box sizes and
/// offsets are headless WebKit's (WPE) for this markup at 630px.
#[gpui_kit::test]
fn the_plugin_sections_are_settings_sections_with_their_controls(cx: &mut TestAppContext) {
    let fx = with_packages(cx, Memory::default());
    open(cx, &fx);
    let vcx = &mut gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_resize(gpui_kit::size(gpui_kit::px(1600.), gpui_kit::px(3000.)));
    fx.settle(cx);
    page(cx, &fx, "ai-rename");
    let b = |cx: &mut TestAppContext, id: &str| {
        let id = id.to_string();
        layout::Rect::of(fx.with_window(cx, |w, _| w.find(id).bounds()))
    };
    let near = |a: f32, want: f32| (a - want).abs() <= 0.5;
    let texts = fx.with_window(cx, |w, _| gpui_kit::base::test_support::texts(w));
    let title = texts
        .iter()
        .find(|t| t.text() == "AI / Rename Suggestions")
        .expect("the section title");
    assert_eq!(f32::from(title.font_size()), 14.);
    assert_eq!(title.font_weight(), gpui_kit::FontWeight::SEMIBOLD);
    let section = b(cx, "plugin-section-ai-rename");
    let key = b(cx, "plugin-key-ai-rename");
    // 21px line, 8px padding, 1px divider, 8px margin.
    assert!(near(key.y0 - section.y0, 38.), "{key:?} in {section:?}");
    let field = b(cx, "plugin-key-field-ai-rename");
    assert!(near(field.x1 - field.x0, 220.), "{field:?}");
    assert!((field.y1 - field.y0 - 27.7).abs() <= 1., "{field:?}");
    let count = b(cx, "ai-rename-count-value");
    assert!(near(count.x1 - count.x0, 220.), "{count:?}");
    assert!(near(count.y1 - count.y0, 40.), "{count:?}");
    let row = b(cx, "ai-rename-count");
    assert!(
        near(count.x1, row.x1),
        "the select ends the row: {count:?} {row:?}"
    );
    // The last row of a section, and the last plugin, draw no divider.
    let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
    let t = cx.read(|cx| explorer_gpui::ui::theme::Tokens::get(cx).t);
    let divider = explorer_gpui::ui::theme::hsla(t.divider.over(t.background));
    let divider_under = |r: layout::Rect| {
        let p = gpui_kit::point(r.x0 + 20., r.y1 - 0.25);
        matches!(common::paint::top_paint(&quads, scale, p),
            Some(common::paint::Paint::Solid(c)) if common::paint::same(c, divider))
    };
    assert!(divider_under(key), "a row before another keeps its divider");
    assert!(!divider_under(b(cx, "ai-rename-inline")));
    let last = explorer_gpui::ui::plugins::built_ins().last().unwrap().id;
    page(cx, &fx, last);
    let last = b(cx, &format!("plugin-row-{last}"));
    let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
    let p = gpui_kit::point(last.x0 + 20., last.y1 - 0.25);
    assert!(
        !matches!(common::paint::top_paint(&quads, scale, p),
            Some(common::paint::Paint::Solid(c)) if common::paint::same(c, divider)),
        "the last plugin draws no divider"
    );
    page(cx, &fx, "ai-rename");
    // The select picks 1 to 5.
    click(cx, &fx, "ai-rename-count-value");
    click(cx, &fx, ("ai-rename-count-option", 4usize));
    assert_eq!(fx.texts_in(cx, "ai-rename-count-value"), ["5"]);
    assert_eq!(
        cx.update(|cx| AppState::get(cx).store.ai_rename_count),
        Some(5)
    );
}

/// `PX3-N5`: the plugin list overflows its card, so WebKitGTK reserves its
/// 8px scrollbar gutter (11px at 140%) inside the body's 20px padding and
/// draws the theme's thumb in it (the WebView's x1268-1270 at 140%): the
/// rows end 20px + the gutter short of the body's right edge, not 20px.
#[gpui_kit::test]
fn the_plugin_list_scrolls_with_the_themed_thumb_in_its_gutter(cx: &mut TestAppContext) {
    let packages = Memory::default();
    packages.0.lock().unwrap().packages = (0..6)
        .map(|i| package(&format!("pkg.{i}"), &format!("Plugin {i}"), "1.0.0", true))
        .collect();
    let fx = with_packages(cx, packages);
    open(cx, &fx);
    let vcx = &mut gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_resize(gpui_kit::size(gpui_kit::px(1600.), gpui_kit::px(1000.)));
    for zoom in [100f32, 140.] {
        cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom as f64));
        fx.settle(cx);
        fx.settle(cx);
        let scale = zoom / 100.;
        let (body, row, bar) = fx.with_window(cx, |w, _| {
            (
                layout::Rect::of(w.find("settings-body").bounds()),
                layout::Rect::of(w.find("plugin-toggle-ai-rename").bounds()),
                w.find_all("settings-vbar").first().map(|b| b.bounds()),
            )
        });
        assert!(bar.is_some(), "{zoom}%: the list draws its scrollbar");
        let want = (24. + 8.) * scale;
        assert!(
            ((body.x1 - row.x1) - want).abs() <= 1.5,
            "{zoom}%: the rows stop 24px + the 8px gutter inside: {row:?} in {body:?}"
        );
    }
}

/// Batch FRAC review: the dialog's filter narrows the plugins' own
/// sections as the WebView's does (`PluginSettings.svelte:32-35`): a row
/// shows when the query matches its section title, label and help
/// (`matchesSettingsQuery`), a section when any row does; and a disabled
/// plugin's section is gone (sections are its contributions, disposed when
/// it deactivates: `plugins/api.ts:9-11`, `:542-545`).
#[gpui_kit::test]
fn the_filter_narrows_the_plugin_sections_and_a_disabled_plugin_has_none(cx: &mut TestAppContext) {
    let fx = with_packages(cx, Memory::default());
    open(cx, &fx);
    let shown = |cx: &mut TestAppContext, id: &str| {
        let id = id.to_string();
        fx.with_window(cx, |w, cx| {
            w.render_frame(cx);
            w.try_find(id).is_some()
        })
    };
    let rename = [
        "plugin-key-ai-rename",
        "ai-rename-count-value",
        "ai-rename-inline-toggle",
    ];
    // AI Columns' "folder agent" matches no plugin key section's row.
    cx.simulate_input(fx.handle, "folder agent");
    fx.settle(cx);
    assert!(fx
        .texts_in(cx, "plugins-body")
        .contains(&"AI Columns".to_string()));
    for id in rename.iter().chain(&["plugin-key-ai-organize"]) {
        assert!(!shown(cx, id), "{id} hides for \"folder agent\"");
    }
    assert!(
        !fx.texts_in(cx, "plugins-body")
            .contains(&"AI / Rename Suggestions".to_string()),
        "a section with no matching row hides its title"
    );
    // A row's own label matches; its section shows with only that row.
    fx.keys(cx, &format!("{} backspace", common::field_chord("ctrl-a")));
    cx.simulate_input(fx.handle, "how many names");
    fx.settle(cx);
    assert!(shown(cx, "ai-rename-count-value"));
    assert!(!shown(cx, "ai-rename-inline-toggle"));
    assert!(!shown(cx, "plugin-key-ai-rename"));
    assert!(fx
        .texts_in(cx, "plugins-body")
        .contains(&"AI / Rename Suggestions".to_string()));
    // The section title matches every row in it.
    fx.keys(cx, &format!("{} backspace", common::field_chord("ctrl-a")));
    cx.simulate_input(fx.handle, "rename suggestions");
    fx.settle(cx);
    for id in rename {
        assert!(shown(cx, id), "{id} shows for its section's title");
    }
    assert!(!shown(cx, "plugin-key-ai-organize"));
    // Off: its section goes.
    page(cx, &fx, "ai-organize");
    assert!(shown(cx, "plugin-key-ai-organize"));
    click(cx, &fx, "plugin-toggle-ai-organize");
    assert!(
        !shown(cx, "plugin-key-ai-organize"),
        "a disabled plugin has no section"
    );
    page(cx, &fx, "ai-rename");
    assert!(shown(cx, "plugin-key-ai-rename"));
}

/// USER-5b: the frame that opens an overflowing plugin list already
/// reserves its gutter (`overflow: auto` is decided as the body lays out).
/// The gutter was read from the scroller's last paint, so the first frame
/// drew the rows 20px short of the edge, and the correction asked for in
/// prepaint (where GPUI ignores a refresh) waited for an unrelated redraw.
#[gpui_kit::test]
fn an_overflowing_plugin_list_reserves_its_gutter_in_its_first_frame(cx: &mut TestAppContext) {
    let packages = Memory::default();
    packages.0.lock().unwrap().packages = (0..6)
        .map(|i| package(&format!("pkg.{i}"), &format!("Plugin {i}"), "1.0.0", true))
        .collect();
    let fx = with_packages(cx, packages);
    let vcx = &mut gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_resize(gpui_kit::size(gpui_kit::px(1600.), gpui_kit::px(1000.)));
    for zoom in [100f32, 140.] {
        cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom as f64));
        fx.settle(cx);
        let inset = |w: &gpui_kit::Window| {
            let body = layout::Rect::of(w.find("settings-body").bounds());
            let row = layout::Rect::of(w.find("plugin-toggle-ai-rename").bounds());
            body.x1 - row.x1
        };
        // The dialog opens and draws one frame inside the same update,
        // before anything after it (a focus change, a hover) redraws.
        let ws = fx.ws.clone();
        let first = fx.with_window(cx, |w, cx| {
            ws.update(cx, |ws, cx| {
                ws.run(
                    explorer_gpui::domain::commands::CommandId::OpenPlugins,
                    w,
                    cx,
                )
            });
            w.render_frame(cx);
            inset(w)
        });
        fx.settle(cx);
        let settled = fx.with_window(cx, |w, _| inset(w));
        let want = (24. + 8.) * zoom / 100.;
        assert!(
            (settled - want).abs() <= 1.5,
            "{zoom}%: settled with the gutter: {settled}"
        );
        assert_eq!(
            first, settled,
            "{zoom}%: the first frame's rows end where they settle"
        );
        fx.keys(cx, "escape");
        assert!(dialog(cx, &fx).is_none());
    }
}

/// `plugin-system.spec.ts` "Install Plugin command runs without an
/// installed plugin and reports picker failures": with the file picker
/// unable to open (the app's cap of 8 open pickers), the palette's Install
/// Plugin reports it as a toast, and the dialog's own Install button shows
/// the same reason in its `#package-error`.
#[gpui_kit::test]
fn a_picker_that_cannot_open_is_a_toast_from_the_palette_and_an_error_in_the_dialog(
    cx: &mut TestAppContext,
) {
    let fx = with_packages(cx, Memory::default());
    // Eight pickers open (each Install Plugin opens one), so the ninth fails.
    for _ in 0..8 {
        fx.palette(cx, "Install Plugin");
        fx.keys(cx, "enter");
        fx.keys(cx, "escape");
    }
    assert!(
        fx.toasts(cx).is_empty(),
        "no failure yet: {:?}",
        fx.toasts(cx)
    );
    fx.palette(cx, "Install Plugin");
    fx.keys(cx, "enter");
    let failure = "Too many file pickers are open";
    assert!(
        fx.toasts(cx).iter().any(|(_, m)| m.contains(failure)),
        "the palette command's toast: {:?}",
        fx.toasts(cx)
    );
    assert!(dialog(cx, &fx).is_some(), "the Plugins dialog is open");
    assert!(
        !fx.texts_in(cx, "package-error")
            .contains(&failure.to_string()),
        "the palette's failure is a toast, not the dialog's error"
    );
    click(cx, &fx, "install-plugin");
    assert_eq!(
        fx.texts_in(cx, "package-error"),
        [failure],
        "the dialog's Install button shows it in place"
    );
}

/// The names of the installed packages in the order the dialog lists them.
fn listed_packages(cx: &mut TestAppContext, fx: &Fixture, names: &[&str]) -> Vec<String> {
    fx.texts_in(cx, "plugins-body")
        .into_iter()
        .filter(|t| names.contains(&t.as_str()))
        .collect()
}

/// `plugin-system.spec.ts` "installed settings retain list order through
/// activation and re-enabling": enabling, disabling and re-enabling a
/// package, and removing some and installing another, never reorder the
/// dialog's list: the rest keep their places and a new package goes last.
#[gpui_kit::test]
fn installed_packages_keep_their_list_order_through_enabling_and_reenabling(
    cx: &mut TestAppContext,
) {
    let packages = Memory::default();
    packages.0.lock().unwrap().packages = vec![
        package("installed.alpha", "Installed Alpha", "1.0.0", false),
        package("installed.beta", "Installed Beta", "1.0.0", false),
        package("installed.gamma", "Installed Gamma", "1.0.0", false),
    ];
    let fx = with_packages(cx, packages.clone());
    let names = [
        "Installed Alpha",
        "Installed Beta",
        "Installed Gamma",
        "Installed Delta",
    ];
    open(cx, &fx);
    let original = ["Installed Alpha", "Installed Beta", "Installed Gamma"];
    assert_eq!(listed_packages(cx, &fx, &names), original);

    // Activate all three, in an order other than the list's.
    for i in [2usize, 0, 1] {
        click(cx, &fx, format!("package-toggle-{i}"));
    }
    assert_eq!(
        listed_packages(cx, &fx, &names),
        original,
        "after activation"
    );

    // Re-enable the first: off and on again.
    for _ in 0..2 {
        click(cx, &fx, "package-toggle-0");
    }
    assert!(packages.0.lock().unwrap().packages[0].enabled);
    assert_eq!(
        listed_packages(cx, &fx, &names),
        original,
        "after re-enabling"
    );

    // Remove Alpha and Beta (a package is switched off first), install
    // Delta: Gamma keeps its place ahead of it.
    for i in [0usize, 1] {
        click(cx, &fx, format!("package-toggle-{i}"));
    }
    for _ in 0..2 {
        click(cx, &fx, ("package-remove", 0usize));
    }
    let file = fx.root.join("delta.teplugin");
    std::fs::write(&file, "package").unwrap();
    packages.0.lock().unwrap().installable.push((
        explorer_gpui::domain::wire::to_wire(&file),
        package("installed.delta", "Installed Delta", "1.0.0", true),
    ));
    dialog(cx, &fx)
        .unwrap()
        .update(cx, |v, cx| v.install_path(file, cx));
    fx.settle(cx);
    let remaining = ["Installed Gamma", "Installed Delta"];
    assert_eq!(listed_packages(cx, &fx, &names), remaining, "after install");
    for _ in 0..2 {
        click(cx, &fx, "package-toggle-0");
    }
    assert_eq!(
        listed_packages(cx, &fx, &names),
        remaining,
        "after toggling Gamma"
    );
}

#[gpui_kit::test]
fn sdk_v4_package_registers_contributions_renders_surface_and_runs_effects(
    cx: &mut TestAppContext,
) {
    use explorer_gpui::ui::plugins_dialog::NATIVE_UI;
    use explorer_platform::installed_plugins::ui_protocol::*;
    use serde_json::json;
    use std::sync::{Arc, Mutex};

    let events = Arc::new(Mutex::new(Vec::<String>::new()));
    let events_cb = events.clone();

    let contributes: Contributes = serde_json::from_value(json!({
        "commands": [{
            "id": "plugin.acme.configure",
            "label": "Acme: Configure",
            "category": "Plugins",
            "action": { "kind": "openDialog", "dialogId": "acme.config" }
        }],
        "contextMenu": [{
            "id": "acme.process",
            "label": "Acme: Process image",
            "group": "ai",
            "when": { "minCount": 1, "maxCount": 1, "kinds": ["file"], "extensions": ["png"], "localOnly": true },
            "action": { "kind": "openDialog", "dialogId": "acme.config" }
        }],
        "settingsSections": [{
            "id": "acme-settings",
            "title": "AI / Acme",
            "actions": [{
                "id": "configure",
                "label": "Configure Acme",
                "description": "Manage Acme connections.",
                "action": { "kind": "openDialog", "dialogId": "acme.config" }
            }]
        }],
        "dialogs": [{
            "id": "acme.config",
            "title": "Acme connections",
            "surfaceId": "config",
            "width": 720.0
        }]
    }))
    .unwrap();

    let make_view = |banner: Option<&str>, secret_saved: bool| -> UiView {
        UiView {
            height: None,
            header_actions: vec![],
            title: "Acme connections".into(),
            subtitle: Some("Shared connections".into()),
            width: Some(720.0),
            busy: false,
            can_close: true,
            banners: banner
                .map(|t| {
                    vec![BannerNode {
                        tone: Tone::Info,
                        text: t.into(),
                        actions: vec![],
                    }]
                })
                .unwrap_or_default(),
            body: UiNode::SplitPane {
                left_width: Some(200.0),
                left_footer: None,
                left: Box::new(UiNode::List {
                    id: "profiles".into(),
                    items: vec![ListItem {
                        id: "p1".into(),
                        title: "Primary".into(),
                        subtitle: Some("HTTP".into()),
                        badge: Some(Badge {
                            label: "Default".into(),
                            tone: Tone::Accent,
                        }),
                        selected: true,
                        disabled: false,
                    }],
                    empty_text: None,
                }),
                right: Box::new(UiNode::Column {
                    gap: Some(10.0),
                    children: vec![
                        UiNode::TextInput {
                            id: "name".into(),
                            label: "Name".into(),
                            value: "Primary".into(),
                            placeholder: None,
                            help: None,
                            error: None,
                            masked: false,
                            write_only: false,
                            submit_label: None,
                            secondary_action: None,
                            disabled: false,
                            multiline: false,
                            compact: false,
                            autofocus: false,
                            toolbar: vec![],
                        },
                        UiNode::TextInput {
                            id: "api-key".into(),
                            label: "API key".into(),
                            value: String::new(),
                            placeholder: Some("Enter key".into()),
                            help: Some(if secret_saved {
                                "Key saved in OS store.".into()
                            } else {
                                "No key saved.".into()
                            }),
                            error: None,
                            masked: true,
                            write_only: true,
                            submit_label: Some("Save key".into()),
                            secondary_action: None,
                            disabled: false,
                            multiline: false,
                            compact: false,
                            autofocus: false,
                            toolbar: vec![],
                        },
                        UiNode::Button(ButtonNode {
                            id: "test".into(),
                            label: "Run check".into(),
                            variant: ButtonVariant::Primary,
                            busy: false,
                            disabled: false,
                        }),
                    ],
                }),
            },
            footer: Some(FooterNode {
                leading: vec![],
                status: Some(if secret_saved {
                    "Key stored".into()
                } else {
                    "Ready".into()
                }),
                dirty: false,
                actions: vec![ButtonNode {
                    id: "close".into(),
                    label: "Close".into(),
                    variant: ButtonVariant::Secondary,
                    busy: false,
                    disabled: false,
                }],
            }),
        }
    };

    let packages = Memory::default();
    {
        let mut inner = packages.0.lock().unwrap();
        inner.packages = vec![Package {
            id: "acme.demo-v4".into(),
            name: "Acme V4".into(),
            description: "Declarative SDK v4 test package".into(),
            version: "1.0.0".into(),
            enabled: true,
            sdk_version: 4,
            ui_protocol: Some(UI_PROTOCOL_VERSION),
            contributes: Some(contributes),
        }];
        let mv = make_view;
        inner.invoker = Some(Arc::new(move |_pkg, method, params| {
            events_cb.lock().unwrap().push(format!("{method}:{params}"));
            match method {
                "ui.open" => Ok(serde_json::to_value(UiReply {
                    view: Some(mv(None, false)),
                    effects: vec![],
                })
                .unwrap()),
                "ui.event" => {
                    let req: UiEventRequest = serde_json::from_value(params).unwrap();
                    match req.event {
                        UiEvent::Submit { ref id, .. } if id == "api-key" => {
                            Ok(serde_json::to_value(UiReply {
                                view: Some(mv(Some("Secret saved."), true)),
                                effects: vec![],
                            })
                            .unwrap())
                        }
                        UiEvent::Action { ref id, .. } if id == "test" => {
                            Ok(serde_json::to_value(UiReply {
                                view: Some(mv(Some("Check passed."), false)),
                                effects: vec![UiEffect::Toast {
                                    tone: Tone::Accent,
                                    message: "Acme check OK".into(),
                                }],
                            })
                            .unwrap())
                        }
                        UiEvent::Action { ref id, .. } if id == "close" => {
                            Ok(serde_json::to_value(UiReply {
                                view: None,
                                effects: vec![UiEffect::Close],
                            })
                            .unwrap())
                        }
                        UiEvent::CloseRequest => Ok(serde_json::to_value(UiReply {
                            view: None,
                            effects: vec![UiEffect::Close],
                        })
                        .unwrap()),
                        _ => Ok(serde_json::to_value(UiReply::default()).unwrap()),
                    }
                }
                "ui.close" => Ok(json!({})),
                other => Err(format!("unexpected {other}")),
            }
        }));
    }

    let fx = with_packages(cx, packages.clone());
    open(cx, &fx);
    // Row displays Native interface notice and renders the declared settings section.
    let texts = fx.texts_in(cx, "settings");
    assert!(texts.iter().any(|t| t == NATIVE_UI), "{texts:?}");
    page(cx, &fx, "acme.demo-v4");
    let texts = fx.texts_in(cx, "settings");
    assert!(texts.iter().any(|t| t == "AI / Acme"), "{texts:?}");

    // Registered palette command and context menu action respect SelectionPredicate.
    let cmds = cx.read(|cx| AppState::get(cx).plugins.commands());
    assert!(cmds.iter().any(|(k, _)| k == "plugin.acme.configure"));
    let png_menu = cx.read(|cx| {
        AppState::get(cx).plugins.menu_actions(
            explorer_gpui::domain::contributions::MenuGroup::Ai,
            &[("/a/x.png".into(), false)],
        )
    });
    assert!(png_menu.iter().any(|(_, l)| l == "Acme: Process image"));
    let txt_menu = cx.read(|cx| {
        AppState::get(cx).plugins.menu_actions(
            explorer_gpui::domain::contributions::MenuGroup::Ai,
            &[("/a/x.txt".into(), false)],
        )
    });
    assert!(!txt_menu.iter().any(|(_, l)| l == "Acme: Process image"));

    // Click the settings section action -> opens generic PluginSurfaceView via ui.open.
    click(cx, &fx, "pkg-action-acme-settings-configure");
    let surface = fx.ws.read_with(cx, |ws, _| match ws.overlay() {
        Some(Overlay::PluginSurface(v)) => Some(v.clone()),
        _ => None,
    });
    let surface = surface.expect("PluginSurface overlay opened");
    let session_id = surface.read_with(cx, |v, _| v.session_id().to_string());
    let drawn = fx.texts_in(cx, "plugin-surface");
    assert!(drawn.iter().any(|t| t == "Acme connections"), "{drawn:?}");
    assert!(drawn.iter().any(|t| t == "Primary"), "{drawn:?}");

    // Action button triggers ui.event + UiEffect::Toast + updated banner.
    click(cx, &fx, "ps-btn-test");
    let drawn = fx.texts_in(cx, "plugin-surface");
    assert!(drawn.iter().any(|t| t == "Check passed."), "{drawn:?}");
    assert!(fx.toasts(cx).iter().any(|(_, msg)| msg == "Acme check OK"));

    // Live async push via deliver_ui_update updates the open surface reactively.
    cx.update(|cx| {
        explorer_gpui::ui::plugins::deliver_ui_update(
            UiPushUpdate {
                session_id: session_id.clone(),
                view: Some(make_view(Some("Pushed live update."), true)),
                effects: vec![],
            },
            cx,
        );
    });
    fx.settle(cx);
    let drawn = fx.texts_in(cx, "plugin-surface");
    assert!(
        drawn.iter().any(|t| t == "Pushed live update."),
        "{drawn:?}"
    );

    // Escape sends CloseRequest -> backend returns UiEffect::Close -> surface closes.
    fx.keys(cx, "escape");
    fx.settle(cx);
    assert!(fx.ws.read_with(cx, |ws, _| ws.overlay().is_none()));
    assert!(events
        .lock()
        .unwrap()
        .iter()
        .any(|e| e.starts_with("ui.close:")));

    // Disabling the package disposes its commands and menu items immediately.
    open(cx, &fx);
    click(cx, &fx, "package-toggle-0");
    let cmds = cx.read(|cx| AppState::get(cx).plugins.commands());
    assert!(!cmds.iter().any(|(k, _)| k == "plugin.acme.configure"));
}

#[gpui_kit::test]
fn sdk_v4_stage2_surfaces_cover_multiline_stacked_dialogs_preview_info_and_editor_tool(
    cx: &mut TestAppContext,
) {
    use explorer_gpui::model::plugins::Package;
    use explorer_platform::installed_plugins::ui_protocol::*;
    use serde_json::json;
    use std::sync::{Arc, Mutex};

    let log: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let log_cb = log.clone();

    let parent_contributes = Contributes {
        commands: vec![CommandDecl {
            id: "plugin.alpha.edit".into(),
            label: "Alpha: Edit Image…".into(),
            category: "Plugins".into(),
            keywords: vec![],
            shortcut: Some("Ctrl+E".into()),
            hidden: false,
            when: None,
            action: CommandAction::OpenDialog {
                dialog_id: "alpha.create".into(),
                params: json!({}),
            },
        }],
        dialogs: vec![DialogDecl {
            id: "alpha.create".into(),
            title: "Alpha Create".into(),
            surface_id: "create".into(),
            width: Some(640.0),
            scope: DialogScope::Window,
        }],
        preview_info: vec![PreviewInfoDecl {
            id: "alpha.meta".into(),
            when: PreviewPredicate {
                kinds: vec![EntryKind::File],
                extensions: vec!["png".into()],
            },
            method: "alpha.preview_info".into(),
        }],
        image_editor_tools: vec![ImageEditorToolDecl {
            id: "alpha.ai-edit".into(),
            title: "AI edit".into(),
            formats: vec!["PNG".into(), "JPEG".into()],
            surface_id: "editor-tool".into(),
        }],
        ..Default::default()
    };

    let child_contributes = Contributes {
        dialogs: vec![DialogDecl {
            id: "beta.connections".into(),
            title: "Beta Connections".into(),
            surface_id: "connections".into(),
            width: Some(560.0),
            scope: DialogScope::Window,
        }],
        ..Default::default()
    };

    let packages = Memory::default();
    {
        let mut inner = packages.0.lock().unwrap();
        inner.packages = vec![
            Package {
                id: "acme.alpha".into(),
                name: "Alpha".into(),
                description: "Consumer plugin".into(),
                version: "1.0.0".into(),
                enabled: true,
                sdk_version: 4,
                ui_protocol: Some(UI_PROTOCOL_VERSION),
                contributes: Some(parent_contributes),
            },
            Package {
                id: "acme.beta".into(),
                name: "Beta".into(),
                description: "Provider plugin".into(),
                version: "1.0.0".into(),
                enabled: true,
                sdk_version: 4,
                ui_protocol: Some(UI_PROTOCOL_VERSION),
                contributes: Some(child_contributes),
            },
        ];
        inner.invoker = Some(Arc::new(move |pkg, method, params| {
            log_cb.lock().unwrap().push(format!("{pkg}:{method}"));
            match (pkg, method) {
                ("acme.alpha", "alpha.preview_info") => {
                    Ok(serde_json::to_value(PreviewInfoReply {
                        heading: "Alpha Trace".into(),
                        paragraphs: vec!["A mountain sunrise".into()],
                        rows: vec![PreviewInfoRow {
                            label: "Model".into(),
                            value: "gpt-image-1.5".into(),
                        }],
                        actions: vec![PreviewInfoAction {
                            id: "reopen".into(),
                            label: "Reopen Alpha".into(),
                            action: CommandAction::OpenDialog {
                                dialog_id: "alpha.create".into(),
                                params: json!({ "reopen": true }),
                            },
                        }],
                        ..Default::default()
                    })
                    .unwrap())
                }
                ("acme.alpha", "ui.open") => {
                    let req: UiOpenRequest = serde_json::from_value(params).unwrap();
                    let title = if req.surface_id == "editor-tool" {
                        format!(
                            "Editor AI for {}",
                            req.context
                                .image_editor
                                .as_ref()
                                .map(|e| e.format.as_str())
                                .unwrap_or("unknown")
                        )
                    } else {
                        "Alpha Create".into()
                    };
                    Ok(serde_json::to_value(UiReply {
                        view: Some(UiView {
                            title,
                            subtitle: None,
                            width: Some(640.0),
                            height: None,
                            header_actions: vec![],
                            busy: false,
                            can_close: true,
                            banners: vec![],
                            body: UiNode::Column {
                                gap: Some(8.0),
                                children: vec![
                                    UiNode::TextInput {
                                        id: "prompt".into(),
                                        label: "Prompt".into(),
                                        value: "Initial multiline prompt".into(),
                                        placeholder: Some("Describe edits…".into()),
                                        help: None,
                                        error: None,
                                        masked: false,
                                        write_only: false,
                                        submit_label: None,
                                        secondary_action: None,
                                        disabled: false,
                                        multiline: true,
                                        compact: false,
                                        autofocus: false,
                                        toolbar: vec![],
                                    },
                                    UiNode::Button(ButtonNode {
                                        id: "open-beta".into(),
                                        label: "Configure Beta".into(),
                                        variant: ButtonVariant::Secondary,
                                        busy: false,
                                        disabled: false,
                                    }),
                                    UiNode::Button(ButtonNode {
                                        id: "run-edit".into(),
                                        label: "Run AI edit".into(),
                                        variant: ButtonVariant::Primary,
                                        busy: false,
                                        disabled: false,
                                    }),
                                ],
                            },
                            footer: None,
                        }),
                        effects: vec![],
                    })
                    .unwrap())
                }
                ("acme.alpha", "ui.event") => {
                    let req: UiEventRequest = serde_json::from_value(params).unwrap();
                    match req.event {
                        UiEvent::Action { ref id, .. } if id == "open-beta" => {
                            Ok(serde_json::to_value(UiReply {
                                view: None,
                                effects: vec![UiEffect::OpenDialog {
                                    dialog_id: "beta.connections".into(),
                                    params: json!({}),
                                }],
                            })
                            .unwrap())
                        }
                        UiEvent::Action { ref id, .. } if id == "run-edit" => {
                            Ok(serde_json::to_value(UiReply {
                                view: None,
                                effects: vec![UiEffect::Toast {
                                    tone: Tone::Accent,
                                    message: "AI edit queued".into(),
                                }],
                            })
                            .unwrap())
                        }
                        UiEvent::Action { ref id, .. } if id == "__host.resume" => {
                            Ok(serde_json::to_value(UiReply {
                                view: Some(UiView {
                                    height: None,
                                    header_actions: vec![],
                                    title: "Alpha Create (Resumed)".into(),
                                    subtitle: None,
                                    width: Some(640.0),
                                    busy: false,
                                    can_close: true,
                                    banners: vec![],
                                    body: UiNode::Text {
                                        text: "Refreshed after Beta closed".into(),
                                        tone: Tone::Accent,
                                    },
                                    footer: None,
                                }),
                                effects: vec![],
                            })
                            .unwrap())
                        }
                        UiEvent::CloseRequest => Ok(serde_json::to_value(UiReply {
                            view: None,
                            effects: vec![UiEffect::Close],
                        })
                        .unwrap()),
                        _ => Ok(serde_json::to_value(UiReply::default()).unwrap()),
                    }
                }
                ("acme.beta", "ui.open") => Ok(serde_json::to_value(UiReply {
                    view: Some(UiView {
                        height: None,
                        header_actions: vec![],
                        title: "Beta Connections".into(),
                        subtitle: None,
                        width: Some(560.0),
                        busy: false,
                        can_close: true,
                        banners: vec![],
                        body: UiNode::Button(ButtonNode {
                            id: "done".into(),
                            label: "Done".into(),
                            variant: ButtonVariant::Primary,
                            busy: false,
                            disabled: false,
                        }),
                        footer: None,
                    }),
                    effects: vec![],
                })
                .unwrap()),
                ("acme.beta", "ui.event") => Ok(serde_json::to_value(UiReply {
                    view: None,
                    effects: vec![UiEffect::Close],
                })
                .unwrap()),
                (_, "ui.close") => Ok(json!({})),
                other => Err(format!("unexpected {other:?}")),
            }
        }));
    }

    let fx = with_packages(cx, packages);
    // Sync installed packages into AppState::plugins.
    open(cx, &fx);
    fx.keys(cx, "escape");
    fx.settle(cx);

    // 1. Pressing Ctrl+E fires the plugin's declared shortcut -> opens Alpha Create.
    fx.keys(cx, "ctrl-e");
    fx.settle(cx);
    let drawn = fx.texts_in(cx, "plugin-surface");
    assert!(drawn.iter().any(|t| t == "Alpha Create"), "{drawn:?}");

    click(cx, &fx, "ps-btn-open-beta");
    let drawn = fx.texts_in(cx, "plugin-surface");
    assert!(drawn.iter().any(|t| t == "Beta Connections"), "{drawn:?}");

    click(cx, &fx, "ps-btn-done");
    let drawn = fx.texts_in(cx, "plugin-surface");
    assert!(
        drawn.iter().any(|t| t == "Refreshed after Beta closed"),
        "{drawn:?}"
    );
    fx.keys(cx, "escape");
    fx.settle(cx);

    // 2. Open Image Editor with the contributed "alpha.ai-edit" tool tab and
    //    verify embedded PluginSurfaceView renders and emits UiEffect::Toast.
    let ws = fx.ws.clone();
    fx.with_window(cx, |w, cx| {
        ws.update(cx, |ws, cx| {
            ws.open_image_editor_for(
                Some("/tmp/demo.png".into()),
                Some("alpha.ai-edit".into()),
                w,
                cx,
            );
        });
    });
    fx.settle(cx);
    let editor_texts = fx.texts_in(cx, "image-editor");
    assert!(
        editor_texts.iter().any(|t| t == "AI edit"),
        "{editor_texts:?}"
    );
    assert!(
        editor_texts.iter().any(|t| t == "Run AI edit"),
        "{editor_texts:?}"
    );
    click(cx, &fx, "ps-btn-run-edit");
    assert!(
        fx.toasts(cx).iter().any(|(_, m)| m == "AI edit queued"),
        "{:?}",
        fx.toasts(cx)
    );
    fx.keys(cx, "escape");
    fx.settle(cx);

    // 3. PreviewInfo provider matches PNG files and not TXT files.
    let png_providers = cx
        .read(|cx| explorer_gpui::ui::plugins::preview_info_providers("/tmp/photo.png", false, cx));
    assert_eq!(png_providers.len(), 1);
    assert_eq!(png_providers[0].2.method, "alpha.preview_info");
    let txt_providers = cx
        .read(|cx| explorer_gpui::ui::plugins::preview_info_providers("/tmp/notes.txt", false, cx));
    assert!(txt_providers.is_empty());
}

/// A dialog whose backend is `reply(method, event)`, opened from Settings.
fn plugin_dialog(
    cx: &mut TestAppContext,
    reply: impl Fn(&str, &serde_json::Value) -> serde_json::Value + Send + Sync + 'static,
) -> Fixture {
    plugin_dialog_with(cx, Memory::default(), move |method, params| {
        Ok(reply(method, &params["event"]))
    })
}

fn plugin_dialog_with(
    cx: &mut TestAppContext,
    packages: Memory,
    reply: impl Fn(&str, &serde_json::Value) -> Result<serde_json::Value, String>
        + Send
        + Sync
        + 'static,
) -> Fixture {
    use explorer_platform::installed_plugins::ui_protocol::*;
    use serde_json::json;
    let contributes: Contributes = serde_json::from_value(json!({
        "settingsSections": [{ "id": "acme", "title": "Acme", "actions": [{
            "id": "configure", "label": "Configure", "description": "Edit.",
            "action": { "kind": "openDialog", "dialogId": "acme.edit" } }] }],
        "dialogs": [{ "id": "acme.edit", "title": "Edit", "surfaceId": "edit", "width": 720.0 }]
    }))
    .unwrap();
    {
        let mut inner = packages.0.lock().unwrap();
        inner.packages = vec![Package {
            sdk_version: 4,
            ui_protocol: Some(UI_PROTOCOL_VERSION),
            contributes: Some(contributes),
            ..package("acme.edit", "Acme", "1.0.0", true)
        }];
        inner.invoker = Some(std::sync::Arc::new(move |_, method, params| match method {
            "ui.close" => Ok(json!({})),
            _ => reply(method, &params),
        }));
    }
    let fx = with_packages(cx, packages);
    open(cx, &fx);
    page(cx, &fx, "acme.edit");
    click(cx, &fx, "pkg-action-acme-configure");
    fx
}

fn surface_shows(cx: &mut TestAppContext, fx: &Fixture, text: &str) -> bool {
    fx.texts_in(cx, "plugin-surface").iter().any(|t| t == text)
}

/// The backend owns a select's value: a pick reaches it, and its reply is
/// what shows, for the plain control and the grouped chip alike.
#[gpui_kit::test]
fn picking_a_plugin_select_option_sends_it_and_shows_the_backends_choice(cx: &mut TestAppContext) {
    use serde_json::json;
    for compact in [false, true] {
        let fx = plugin_dialog(cx, move |_, event| {
            let value = event["value"].as_str().unwrap_or("nano");
            json!({ "view": { "title": "Edit", "body": { "kind": "column", "children": [
                { "kind": "row", "children": [
                    { "kind": "select", "id": "model", "label": "Model", "value": value,
                      "compact": compact, "searchable": compact,
                      "options": [
                        { "value": "nano", "label": "Nano Banana 2.1", "group": "Nano Banana" },
                        { "value": "wave", "label": "Seedream 5.5", "group": "WaveSpeed" } ] },
                    { "kind": "button", "id": "configure", "label": "Configure" } ]},
                { "kind": "text", "text": format!("Using {value}") } ]}}})
        });
        assert!(surface_shows(cx, &fx, "Using nano"));
        click(cx, &fx, "ps-select-model");
        click(cx, &fx, "ps-opt-model-wave");
        assert!(surface_shows(cx, &fx, "Using wave"), "compact {compact}");
        assert!(surface_shows(cx, &fx, "Seedream 5.5"), "compact {compact}");
    }
}

/// Typing narrows a searchable select by option and by group; Enter takes
/// the first match and Escape closes the list, not the dialog.
#[gpui_kit::test]
fn a_searchable_select_filters_and_enter_takes_the_first_match(cx: &mut TestAppContext) {
    use serde_json::json;
    let fx = plugin_dialog(cx, |_, event| {
        let value = event["value"].as_str().unwrap_or("nano");
        json!({ "view": { "title": "Edit", "body":
            { "kind": "textInput", "id": "prompt", "label": "Prompt", "multiline": true, "compact": true, "toolbar": [
                { "kind": "select", "id": "model", "label": "Model", "value": value, "compact": true, "searchable": true,
                  "action": { "id": "manage", "label": "Manage connections" },
                  "options": [
                    { "value": "nano", "label": "Nano 2.1", "group": "Gemini" },
                    { "value": "pro", "label": "Gem Pro", "group": "Gemini" },
                    { "value": "sea", "label": "Seedream", "group": "WaveSpeed", "note": "Default" } ] } ] } }})
    });
    click(cx, &fx, "ps-select-model");
    assert!(surface_shows(cx, &fx, "Manage connections"));
    cx.simulate_input(fx.handle, "wavesp");
    fx.settle(cx);
    assert!(surface_shows(cx, &fx, "Seedream"));
    assert!(!surface_shows(cx, &fx, "Gem Pro"));
    fx.keys(cx, "enter");
    fx.settle(cx);
    assert!(
        surface_shows(cx, &fx, "Seedream"),
        "the chip shows the choice"
    );
    assert!(
        !surface_shows(cx, &fx, "Manage connections"),
        "the list closed"
    );

    click(cx, &fx, "ps-select-model");
    fx.keys(cx, "escape");
    fx.settle(cx);
    assert!(!surface_shows(cx, &fx, "Manage connections"));
    assert!(surface_shows(cx, &fx, "Edit"), "the dialog stays open");
}

/// A right-click on a chip lists its menu, not its options, and the choice is
/// an action; the chips keep clear of the prompt above them.
#[gpui_kit::test]
fn right_clicking_a_chip_offers_its_menu(cx: &mut TestAppContext) {
    use serde_json::json;
    let fx = plugin_dialog(cx, |_, event| {
        let hidden = event["kind"] == "action" && event["value"] == "hide";
        let mut chips = vec![
            json!({ "kind": "select", "id": "provider", "label": "Provider", "value": "a",
            "compact": true, "options": [{ "value": "a", "label": "Gemini" }] }),
        ];
        if !hidden {
            chips.push(json!({ "kind": "select", "id": "size", "label": "Size", "value": "1k", "compact": true,
                "options": [{ "value": "1k", "label": "1K" }, { "value": "2k", "label": "2K" }],
                "contextMenu": [{ "value": "hide", "label": "Hide size" }] }));
        }
        json!({ "view": { "title": "Edit", "body": { "kind": "textInput", "id": "prompt", "label": "Prompt",
            "multiline": true, "compact": true, "toolbar": chips } } })
    });
    let bounds = |cx: &mut TestAppContext, id: &'static str| {
        layout::Rect::of(fx.with_window(cx, |w, _| w.find(id).bounds()))
    };
    let (text, chip) = (bounds(cx, "ps-input-prompt"), bounds(cx, "ps-select-size"));
    assert!(chip.y0 - text.y1 >= 8., "{text:?} then {chip:?}");
    let right_click = |cx: &mut TestAppContext, id: &'static str| {
        fx.with_window(cx, |w, cx| w.right_click(id, cx));
        fx.settle(cx);
    };
    right_click(cx, "ps-select-provider");
    assert!(!shows(cx, &fx, "ps-select-list-provider"), "it has no menu");
    right_click(cx, "ps-select-size");
    assert!(surface_shows(cx, &fx, "Hide size"));
    assert!(!surface_shows(cx, &fx, "2K"));
    // A click still opens the options.
    fx.keys(cx, "escape");
    click(cx, &fx, "ps-select-size");
    assert!(surface_shows(cx, &fx, "2K"));
    assert!(!surface_shows(cx, &fx, "Hide size"));
    let list = bounds(cx, "ps-select-list-size");
    assert!(
        list.y0 >= chip.y1,
        "it opens under its chip: {list:?}, {chip:?}"
    );
    fx.keys(cx, "escape");
    right_click(cx, "ps-select-size");
    click(cx, &fx, "ps-opt-size-hide");
    assert!(!shows(cx, &fx, "ps-select-size"));
}

/// A dialog's title bar is no taller than its buttons need, and centres them.
#[gpui_kit::test]
fn the_title_bar_is_compact_and_centres_what_it_holds(cx: &mut TestAppContext) {
    use serde_json::json;
    let fx = plugin_dialog(cx, |_, _| {
        json!({ "view": { "title": "Edit image",
            "headerActions": [{ "id": "open-history", "label": "History", "variant": "ghost" }],
            "body": { "kind": "text", "text": "Body" } } })
    });
    let bounds = |cx: &mut TestAppContext, id: &'static str| {
        layout::Rect::of(fx.with_window(cx, |w, _| w.find(id).bounds()))
    };
    let (header, close) = (
        bounds(cx, "plugin-surface-header"),
        bounds(cx, "plugin-surface-close"),
    );
    assert!(header.y1 - header.y0 <= 48., "{header:?}");
    let off = (header.y0 + header.y1) / 2. - (close.y0 + close.y1) / 2.;
    assert!(off.abs() <= 1., "{header:?} {close:?}");
}

/// A menu's choice is an action carrying the option; a fixed-height split
/// dialog keeps its size when the choice swaps in a much taller pane.
#[gpui_kit::test]
fn a_menu_choice_is_an_action_and_a_fixed_height_dialog_keeps_its_size(cx: &mut TestAppContext) {
    use serde_json::json;
    let fx = plugin_dialog(cx, |_, event| {
        let added = event["kind"] == "action" && event["id"] == "add" && event["value"] == "wave";
        let rows = if added { 40 } else { 1 };
        json!({ "view": { "title": "Connections", "width": 760, "height": 420, "body": {
            "kind": "splitPane", "leftWidth": 250,
            "left": { "kind": "list", "id": "all", "items": [{ "id": "a", "title": "Nano Banana" }] },
            "leftFooter": { "kind": "menu", "id": "add", "label": "Add connection",
                "options": [{ "value": "wave", "label": "WaveSpeed", "note": "Second key" }] },
            "right": { "kind": "column", "children":
                (0..rows).map(|i| json!({ "kind": "text", "text": format!("Field {i}") })).collect::<Vec<_>>() }
        }, "footer": { "status": "Saved", "actions": [{ "id": "close", "label": "Done" }] } }})
    });
    let bounds =
        |cx: &mut TestAppContext, id: &'static str| fx.with_window(cx, |w, _| w.find(id).bounds());
    let before = bounds(cx, "plugin-surface");
    click(cx, &fx, "ps-select-add");
    click(cx, &fx, "ps-opt-add-wave");
    assert!(surface_shows(cx, &fx, "Field 39"));
    assert_eq!(bounds(cx, "plugin-surface"), before);
    let (menu, footer) = (
        bounds(cx, "ps-select-add"),
        bounds(cx, "plugin-surface-footer"),
    );
    assert!(
        menu.bottom() <= footer.top() && footer.bottom() <= before.bottom(),
        "{menu:?} {footer:?} {before:?}"
    );
}

/// Ctrl+Enter (Cmd on macOS) presses the primary footer button, and only while it is enabled.
#[gpui_kit::test]
fn ctrl_enter_presses_an_enabled_primary_button(cx: &mut TestAppContext) {
    use serde_json::json;
    let submit = common::field_chord("ctrl-enter");
    let fx = plugin_dialog(cx, |_, event| {
        let submitted = event["id"] == "submit";
        let typed = event["value"].as_str().unwrap_or("");
        json!({ "view": { "title": "Edit",
            "body": { "kind": "column", "children": [
                { "kind": "textInput", "id": "prompt", "label": "Prompt", "value": typed, "multiline": true, "compact": true },
                { "kind": "text", "text": if submitted { "Submitted" } else { "Waiting" } } ] },
            "footer": { "actions": [{ "id": "submit", "label": "Go", "variant": "primary", "disabled": typed.is_empty() }] } }})
    });
    click(cx, &fx, "ps-input-prompt");
    fx.keys(cx, &submit);
    fx.settle(cx);
    assert!(surface_shows(cx, &fx, "Waiting"));
    cx.simulate_input(fx.handle, "warm light");
    fx.settle(cx);
    fx.keys(cx, &submit);
    fx.settle(cx);
    assert!(surface_shows(cx, &fx, "Submitted"));
}

/// Image tiles: removing one asks the backend, and the add tile goes away at
/// the limit.
#[gpui_kit::test]
fn image_tiles_can_be_removed_and_stop_offering_more_at_the_limit(cx: &mut TestAppContext) {
    use serde_json::json;
    let fx = plugin_dialog(cx, |_, event| {
        let removed = event["kind"] == "removeFile" && event["path"] == "/nowhere/meadow.jpg";
        let paths = if removed {
            vec![]
        } else {
            vec!["/nowhere/meadow.jpg"]
        };
        json!({ "view": { "title": "Edit", "body": { "kind": "fileDropZone", "id": "inputs",
            "label": "Add image", "thumbnails": true, "maxFiles": 1, "paths": paths } }})
    });
    assert!(
        surface_shows(cx, &fx, "meadow.jpg"),
        "named while it has no picture"
    );
    assert!(!surface_shows(cx, &fx, "Add image"));
    click(cx, &fx, "ps-drop-rm-inputs-0");
    assert!(!surface_shows(cx, &fx, "meadow.jpg"));
    assert!(surface_shows(cx, &fx, "Add image"));
}

/// A job a dialog asks for starts through the host. The dialog stays open with
/// the reason when it is refused, and closes once it is accepted; a second
/// press meanwhile starts nothing.
#[gpui_kit::test]
fn a_dialog_job_starts_through_the_host(cx: &mut TestAppContext) {
    use serde_json::json;
    let packages = Memory::default();
    let starts = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = starts.clone();
    let fx = plugin_dialog_with(cx, packages, move |method, params| {
        if method == "jobs.start" {
            let mut seen = seen.lock().unwrap();
            seen.push(params.clone());
            return if seen.len() == 1 {
                Err("Connection was removed".into())
            } else {
                Ok(json!(7))
            };
        }
        let effects = match params["event"]["id"].as_str() {
            Some("go") => json!([{ "kind": "startJobs", "jobKind": "openai-image",
                "requests": [{ "prompt": "warm" }, { "prompt": "warm" }],
                "then": [{ "kind": "toast", "message": "Generating" }, { "kind": "close" }] }]),
            _ => json!([]),
        };
        Ok(json!({ "effects": effects, "view": {
            "title": "Edit", "canClose": true,
            "body": { "kind": "text", "text": "Ready" },
            "footer": { "actions": [{ "id": "go", "label": "Go", "variant": "primary" }] } }}))
    });
    click(cx, &fx, "ps-btn-go");
    assert!(surface_shows(cx, &fx, "Connection was removed"));
    click(cx, &fx, "ps-btn-go");
    fx.settle(cx);
    assert!(fx.texts_in(cx, "plugin-surface").is_empty());
    assert!(fx.toasts(cx).iter().any(|t| t.1.contains("Generating")));
    let starts = starts.lock().unwrap();
    assert_eq!(starts.len(), 3);
    assert_eq!(
        starts[1],
        json!({ "kind": "openai-image", "request": { "prompt": "warm" } })
    );
}

/// Closing a list hands the keyboard back to the dialog, however it closed.
#[gpui_kit::test]
fn the_dialog_takes_keys_again_after_a_searchable_list_closes(cx: &mut TestAppContext) {
    use serde_json::json;
    for close in ["enter", "click", "escape"] {
        let fx = plugin_dialog(cx, |_, event| {
            let effects = match event["kind"].as_str() {
                Some("closeRequest") => json!([{ "kind": "close" }]),
                _ => json!([]),
            };
            json!({ "effects": effects, "view": { "title": "Edit", "canClose": true, "body":
                { "kind": "select", "id": "model", "label": "Model", "value": "a",
                  "compact": true, "searchable": true,
                  "options": [{ "value": "a", "label": "First" }, { "value": "b", "label": "Other" }] } } })
        });
        click(cx, &fx, "ps-select-model");
        match close {
            "click" => click(cx, &fx, "ps-opt-model-b"),
            key => fx.keys(cx, key),
        }
        assert!(surface_shows(cx, &fx, "Edit"), "{close} closes the list");
        fx.keys(cx, "escape");
        fx.settle(cx);
        assert!(
            fx.texts_in(cx, "plugin-surface").is_empty(),
            "Escape reaches the dialog after {close}"
        );
    }
}

/// A dialog that closed while another covered it does not come back: it
/// would answer no key or button.
#[gpui_kit::test]
fn a_dialog_closed_while_covered_is_not_restored(cx: &mut TestAppContext) {
    use serde_json::json;
    let fx = plugin_dialog(cx, |_, event| {
        let effects = match (event["kind"].as_str(), event["id"].as_str()) {
            (_, Some("manage")) => json!([{ "kind": "openDialog", "dialogId": "acme.edit" }]),
            (Some("closeRequest"), _) => json!([{ "kind": "close" }]),
            _ => json!([]),
        };
        json!({ "effects": effects, "view": { "title": "Edit", "canClose": true,
            "body": { "kind": "button", "id": "manage", "label": "Manage" } } })
    });
    let shown = |cx: &mut TestAppContext| {
        fx.with_window(cx, |_, cx| match fx.ws.read(cx).overlay() {
            Some(Overlay::PluginSurface(v)) => Some(v.clone()),
            _ => None,
        })
    };
    let parent = shown(cx).expect("a dialog");
    click(cx, &fx, "ps-btn-manage");
    assert_ne!(shown(cx).as_ref(), Some(&parent), "a second dialog opened");
    fx.with_window(cx, |window, cx| {
        parent.update(cx, |v, cx| {
            let update = json!({ "sessionId": v.session_id(), "effects": [{ "kind": "close" }] });
            v.apply_push(serde_json::from_value(update).unwrap(), window, cx)
        })
    });
    fx.settle(cx);
    fx.keys(cx, "escape");
    fx.settle(cx);
    assert!(shown(cx).is_none());
}

/// `openFolder` shows the folder in the active pane. What is not a folder, or
/// a package that declares an older protocol, is reported and leaves the pane
/// where it was.
#[gpui_kit::test]
fn a_plugin_opens_a_folder_in_the_active_pane_or_says_why_not(cx: &mut TestAppContext) {
    use explorer_platform::installed_plugins::ui_protocol::{UiEffect, UI_PROTOCOL_VERSION};
    let packages = Memory::default();
    let named = |id: &str, protocol| Package {
        sdk_version: 4,
        ui_protocol: Some(protocol),
        contributes: Some(Default::default()),
        ..package(id, id, "1.0.0", true)
    };
    packages.0.lock().unwrap().packages = vec![named("new", UI_PROTOCOL_VERSION), named("old", 3)];
    let fx = with_packages(cx, packages);
    let start = path_of(&fx, cx);
    let other = tempfile::tempdir().unwrap();
    let folder = other.path().join("a folder");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("file"), "x").unwrap();
    let mut open = |package: &str, path: &str| {
        let effect = UiEffect::OpenFolder { path: path.into() };
        let ws = fx.ws.clone();
        fx.with_window(cx, |w, cx| {
            ws.update(cx, |ws, cx| {
                ws.apply_plugin_effects(package.into(), vec![effect], w, cx)
            })
        });
        fx.settle(cx);
        let said = fx.toasts(cx).last().map(|(_, text)| text.clone());
        (path_of(&fx, cx), said.unwrap_or_default())
    };
    let folder = folder.to_str().unwrap().to_string();

    let (now, said) = open("old", &folder);
    assert_eq!(now, start);
    assert!(said.contains("requires uiProtocol 4"), "{said}");
    for not_a_folder in [
        &format!("{folder}/file"),
        &format!("{folder}/gone"),
        "a",
        "",
    ] {
        let (now, said) = open("new", not_a_folder);
        assert_eq!(now, start, "{not_a_folder}");
        let expected = format!("{not_a_folder} is not a folder");
        assert!(said.contains(&expected), "{not_a_folder}: {said}");
    }
    let (now, _) = open("new", &format!("{folder}/"));
    assert_eq!(now, folder);
}

fn path_of(fx: &Fixture, cx: &mut TestAppContext) -> String {
    fx.ws.read_with(cx, |ws, cx| {
        ws.active_pane().read(cx).state.path().to_string()
    })
}

/// Only enabled packages that declare a startup method have it called.
#[gpui_kit::test]
fn startup_methods_of_enabled_packages_are_called(cx: &mut TestAppContext) {
    use explorer_platform::installed_plugins::ui_protocol::{Contributes, UI_PROTOCOL_VERSION};
    let packages = Memory::default();
    let named = |id: &str, enabled, method: Option<&str>| Package {
        sdk_version: 4,
        ui_protocol: Some(UI_PROTOCOL_VERSION),
        contributes: Some(Contributes {
            startup_method: method.map(Into::into),
            ..Default::default()
        }),
        ..package(id, id, "1.0.0", enabled)
    };
    packages.0.lock().unwrap().packages = vec![
        named("a", true, Some("begin")),
        named("b", false, Some("begin")),
        named("c", true, None),
    ];
    let fx = with_packages(cx, packages.clone());
    cx.update(explorer_gpui::ui::plugins::run_startup_methods);
    fx.settle(cx);
    assert_eq!(packages.0.lock().unwrap().calls, ["invoke a begin"]);
}
