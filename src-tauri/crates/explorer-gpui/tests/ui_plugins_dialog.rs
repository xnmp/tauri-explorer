//! The Plugins dialog (`e2e/plugins-installed-packages.spec.ts`,
//! `plugins-settings-menu.spec.ts`, `plugin-system.spec.ts`): built-in
//! plugins switch on and off, AI Rename's settings persist, and installed
//! packages list, install, enable, disable and remove through the
//! `Packages` seam (an in-memory catalogue here; ADR 0033). A package
//! failure stays on its row only while the package is enabled (#1597).

mod common;

use common::ai::{Fixture, Scripted, fixture};
use common::layout::{self, Axis, Role};
use explorer_gpui::model::plugins::{Memory, Package};
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::plugins_dialog::{EMPTY, PluginsView, WEB_ONLY};
use explorer_gpui::ui::workspace::Overlay;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Entity, TestAppContext};

fn package(id: &str, name: &str, version: &str, enabled: bool) -> Package {
    Package {
        id: id.into(),
        name: name.into(),
        description: format!("{name} for tests"),
        version: version.into(),
        enabled,
        sdk_version: 3,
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
    fx.ws.read_with(cx, |ws, _| match ws.overlay() {
        Some(Overlay::Plugins(v)) => Some(v.clone()),
        _ => None,
    })
}

fn click(cx: &mut TestAppContext, fx: &Fixture, id: impl Into<gpui_kit::ElementId>) {
    let id = id.into();
    // The built-ins come first; scroll a package row's control into view.
    let past = fx.with_window(cx, |w, _| {
        let body = w.find_all("plugins-body").first().map(|b| b.bounds())?;
        Some(w.find(id.clone()).bounds().bottom() - body.bottom())
    });
    if let Some(past) = past.filter(|p| *p > gpui_kit::px(0.)) {
        fx.with_window(cx, |w, cx| {
            w.scroll(
                "plugins-body",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                    gpui_kit::px(0.),
                    -(past + gpui_kit::px(16.)),
                )),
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

#[gpui_kit::test]
fn settings_opens_plugins_and_escape_closes_it(cx: &mut TestAppContext) {
    let fx = with_packages(cx, catalogue());
    fx.keys(cx, "ctrl-,");
    // Settings search is fuzzy like the WebView's (`matchesSettingsQuery`), so
    // a bare "plugins" also lists rows whose long descriptions hold those
    // letters in order and pushes the link below the fold; the section's own
    // terms ("hotkeys" + "plugins") narrow it to the link.
    cx.simulate_input(fx.handle, "hotkeys plugins");
    fx.settle(cx);
    click(cx, &fx, "settings-open-plugins");
    assert!(dialog(cx, &fx).is_some());
    let texts = fx.texts_in(cx, "plugins-dialog");
    for want in [
        "Plugins",
        "Built-in plugins",
        "Installed packages",
        "Install plugin\u{2026}",
    ] {
        assert!(texts.contains(&want.to_string()), "{want} in {texts:?}");
    }
    fx.keys(cx, "escape");
    assert!(dialog(cx, &fx).is_none());
}

#[gpui_kit::test]
fn packages_list_with_their_version_and_where_their_interface_runs(cx: &mut TestAppContext) {
    let fx = with_packages(cx, catalogue());
    open(cx, &fx);
    let texts = fx.texts_in(cx, "plugins-dialog");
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
    assert!(
        fx.texts_in(cx, "plugins-dialog")
            .contains(&EMPTY.to_string())
    );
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
    assert!(
        fx.texts_in(cx, ("package-failure", 0usize))
            .contains(&failure.to_string())
    );
    // Disabling it clears the failure (#1597): it described that install.
    click(cx, &fx, "package-toggle-0");
    assert!(
        !fx.texts_in(cx, "plugins-dialog")
            .contains(&failure.to_string())
    );
    // Re-enabled cleanly, nothing stale comes back.
    packages.0.lock().unwrap().start_errors.clear();
    click(cx, &fx, "package-toggle-0");
    assert!(
        !fx.texts_in(cx, "plugins-dialog")
            .contains(&failure.to_string())
    );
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
    fx.palette(cx, "Install Plugin");
    fx.keys(cx, "enter");
    assert!(cx.did_prompt_for_paths(), "the picker opened");
    let picked = file.clone();
    cx.simulate_path_prompt_response(move |_| Some(vec![picked]));
    fx.settle(cx);
    assert!(
        fx.texts_in(cx, "plugins-dialog")
            .contains(&"Demo Package".to_string())
    );
    // A file that is not a package reports why.
    let other = fx.root.join("notes.md");
    dialog(cx, &fx)
        .unwrap()
        .update(cx, |v, cx| v.install_path(other, cx));
    fx.settle(cx);
    assert!(
        fx.texts_in(cx, "package-error")
            .contains(&"Not a plugin package".to_string())
    );
}

#[gpui_kit::test]
fn built_in_switches_and_ai_rename_settings_persist(cx: &mut TestAppContext) {
    let fx = with_packages(cx, Memory::default());
    open(cx, &fx);
    click(cx, &fx, "plugin-toggle-demo");
    assert_eq!(
        cx.update(|cx| AppState::get(cx).store.plugins.get("demo").copied()),
        Some(true)
    );
    fx.keys(cx, "escape");
    assert!(
        fx.palette(cx, "Demo: Hello")
            .contains(&"Demo: Hello".to_string())
    );
    fx.keys(cx, "escape");
    open(cx, &fx);
    click(cx, &fx, "ai-rename-count-more");
    click(cx, &fx, "ai-rename-count-more");
    click(cx, &fx, "ai-rename-count-more");
    assert_eq!(
        fx.texts_in(cx, "ai-rename-count-value"),
        ["5"],
        "capped at 5"
    );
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
