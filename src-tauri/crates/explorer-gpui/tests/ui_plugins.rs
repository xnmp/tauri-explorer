//! The native plugin host (ADR 0033; `e2e/plugin-system.spec.ts`,
//! `command-palette-late-registration.spec.ts`,
//! `plugin-failure-isolation.spec.ts`, `ai-context-menu.spec.ts`,
//! `ai-rename.spec.ts`, `ai-organize.spec.ts`): built-in plugins add and
//! remove palette commands and file-menu actions as they are enabled, AI
//! actions share the `AI ›` submenu, a failing plugin is reported under its
//! own name without touching the others, and AI Rename / AI Organize act on
//! disk through the scripted text service (`common::ai`).

mod common;

use std::rc::Rc;

use common::ai::{fixture, Fixture, Scripted};
use explorer_gpui::domain::contributions::{Applies, MenuGroup, Owner};
use explorer_gpui::domain::toast::ToastKind;
use explorer_gpui::ui::ai::suggest::Phase;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::plugins::{self, Handler};
use explorer_gpui::ui::workspace::Overlay;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::TestAppContext;

fn notes(cx: &mut TestAppContext, ai: Scripted) -> Fixture {
    fixture(
        cx,
        ai,
        &["notes.md", "image.png"],
        &["project", "archive"],
        |_| {},
    )
}

fn set_enabled(cx: &mut TestAppContext, fx: &Fixture, id: &str, on: bool) {
    cx.update(|cx| plugins::set_enabled(id, on, cx));
    fx.settle(cx);
}

fn suggest_phase(cx: &mut TestAppContext, fx: &Fixture) -> Option<Phase> {
    fx.ws.read_with(cx, |ws, cx| match ws.overlay() {
        Some(Overlay::AiSuggest(v)) => Some(v.read(cx).phase().clone()),
        _ => None,
    })
}

#[gpui_kit::test]
fn a_plugin_command_appears_in_and_then_leaves_an_already_open_palette(cx: &mut TestAppContext) {
    let fx = notes(cx, Scripted::available());
    assert!(
        fx.palette(cx, "Demo: Hello").is_empty(),
        "the demo ships disabled"
    );
    set_enabled(cx, &fx, "demo", true);
    assert_eq!(
        fx.palette_rows(cx).first().map(String::as_str),
        Some("Demo: Hello"),
        "the open palette lists the late registration"
    );
    set_enabled(cx, &fx, "demo", false);
    assert!(fx.palette_rows(cx).is_empty());
    assert!(
        fx.ws.read_with(cx, |ws, _| ws.picker().is_some()),
        "it stays open"
    );
}

#[gpui_kit::test]
fn enabling_the_demo_offers_its_command_and_menu_item_and_disabling_removes_them(
    cx: &mut TestAppContext,
) {
    let fx = notes(cx, Scripted::available());
    set_enabled(cx, &fx, "demo", true);
    fx.palette(cx, "Demo: Hello");
    fx.keys(cx, "enter");
    assert!(fx
        .toasts(cx)
        .contains(&(ToastKind::Info, "Hello from the demo plugin".into())));
    fx.right_click(cx, "notes.md");
    fx.menu_click(cx, "Demo: Greet Selection");
    assert!(fx
        .toasts(cx)
        .contains(&(ToastKind::Info, "Demo greets: notes.md".into())));
    set_enabled(cx, &fx, "demo", false);
    fx.right_click(cx, "notes.md");
    assert!(!fx
        .texts_in(cx, "popup-menu")
        .contains(&"Demo: Greet Selection".to_string()));
    // The choice persists for the next start.
    assert_eq!(
        cx.update(|cx| AppState::get(cx)
            .settings
            .plugins_enabled
            .get("demo")
            .copied()),
        Some(false),
        "recorded off, as the WebView's setPluginEnabled records it"
    );
}

#[gpui_kit::test]
fn a_failing_plugin_action_is_reported_under_its_name_and_others_still_work(
    cx: &mut TestAppContext,
) {
    let fx = notes(cx, Scripted::available());
    set_enabled(cx, &fx, "demo", true);
    set_enabled(cx, &fx, "theme-from-image", false);
    cx.update(|cx| {
        let r = &mut cx.global_mut::<AppState>().plugins.registry;
        r.add_owner(Owner {
            id: "broken".into(),
            name: "Theme from Image".into(),
            position: 9,
        });
        let fail: Handler = Rc::new(|_, _, _| Err("palette service unavailable".into()));
        r.register(plugins::menu_action(
            "broken",
            "broken.go",
            "Create Theme from Image",
            MenuGroup::Ai,
            Applies::OneFile,
            fail,
        ))
        .unwrap();
    });
    fx.right_click(cx, "image.png");
    fx.menu_click(cx, "AI");
    fx.submenu_click(cx, "Create Theme from Image");
    assert!(fx.toasts(cx).contains(&(
        ToastKind::Error,
        "Theme from Image: palette service unavailable".into()
    )));
    // Another plugin's action still runs.
    fx.palette(cx, "Demo: Hello");
    fx.keys(cx, "enter");
    assert!(fx
        .toasts(cx)
        .contains(&(ToastKind::Info, "Hello from the demo plugin".into())));
}

#[gpui_kit::test]
fn ai_actions_share_one_submenu_and_none_sit_at_the_top_level(cx: &mut TestAppContext) {
    let fx = notes(cx, Scripted::available());
    fx.right_click(cx, "notes.md");
    let top = fx.texts_in(cx, "popup-menu");
    assert_eq!(top.iter().filter(|t| *t == "AI").count(), 1);
    assert!(!top.contains(&"Suggest destination\u{2026}".to_string()));
    fx.menu_click(cx, "AI");
    assert_eq!(
        fx.texts_in(cx, "ai-submenu"),
        ["Suggest rename\u{2026}", "Suggest destination\u{2026}"]
    );
    fx.keys(cx, "escape");
    fx.keys(cx, "escape");
    fx.right_click(cx, "notes.md");
    assert!(fx.texts_in(cx, "ai-submenu").is_empty(), "it opens closed");
    // Folders get no single-file AI actions, so no AI row.
    fx.keys(cx, "escape");
    fx.right_click(cx, "project");
    assert!(!fx.texts_in(cx, "popup-menu").contains(&"AI".to_string()));
}

/// `671c1abdc`: the file menu and its submenu always appear fully within
/// the window, however close to its right edge the right-click lands; a
/// submenu with no room on the right opens on the menu's left rather than
/// over it.
#[gpui_kit::test]
fn the_menu_and_its_submenu_stay_inside_the_window_at_its_corner(cx: &mut TestAppContext) {
    use gpui_kit::{
        point, px, InputEvent as _, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent,
    };
    let fx = notes(cx, Scripted::available());
    let row = fx.with_window(cx, |w, _| {
        w.try_find(format!("entry-{}", fx.path("notes.md")))
            .expect("notes.md listed")
            .bounds()
    });
    let window = fx.with_window(cx, |w, _| w.viewport_size());
    let at = point(window.width - px(6.), row.center().y);
    fx.with_window(cx, |w, cx| {
        w.dispatch_event(
            MouseDownEvent {
                button: MouseButton::Right,
                position: at,
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            }
            .to_platform_input(),
            cx,
        );
        w.dispatch_event(
            MouseUpEvent {
                button: MouseButton::Right,
                position: at,
                modifiers: Modifiers::default(),
                click_count: 1,
            }
            .to_platform_input(),
            cx,
        );
    });
    fx.settle(cx);
    // Up wraps to the last row, AI; Right opens its submenu.
    fx.keys(cx, "up");
    fx.keys(cx, "right");
    let bounds = |cx: &mut TestAppContext, id: &'static str| {
        fx.with_window(cx, |w, _| w.try_find(id).map(|e| e.bounds()))
            .unwrap_or_else(|| panic!("{id} open"))
    };
    let (menu, sub) = (bounds(cx, "popup-menu"), bounds(cx, "ai-submenu"));
    assert!(
        sub.right() <= menu.left() + px(12.) && sub.left() < menu.left(),
        "no room on the right: the submenu opens on the menu's left, not over it: {sub:?} {menu:?}"
    );
    for id in ["popup-menu", "ai-submenu"] {
        let b = bounds(cx, id);
        assert!(
            b.left() >= px(0.)
                && b.top() >= px(0.)
                && b.right() <= window.width
                && b.bottom() <= window.height,
            "{id} {b:?} inside the {window:?} window"
        );
    }
}

#[gpui_kit::test]
fn the_ai_submenu_opens_and_runs_from_the_keyboard(cx: &mut TestAppContext) {
    let ai = Scripted::available();
    ai.reply("meeting-notes.md\nweekly-sync.md");
    let fx = notes(cx, ai);
    fx.right_click(cx, "notes.md");
    // Up from the first row wraps to the last, the AI row; Right opens it
    // with its first item focused, Left closes it again.
    fx.keys(cx, "up");
    fx.keys(cx, "right");
    assert!(!fx.texts_in(cx, "ai-submenu").is_empty());
    fx.keys(cx, "left");
    assert!(fx.texts_in(cx, "ai-submenu").is_empty());
    fx.keys(cx, "right");
    assert!(!fx.texts_in(cx, "ai-submenu").is_empty());
    fx.keys(cx, "enter");
    assert!(matches!(suggest_phase(cx, &fx), Some(Phase::Ready(_))));
}

#[gpui_kit::test]
fn choosing_a_suggested_name_renames_the_file(cx: &mut TestAppContext) {
    let ai = Scripted::available();
    ai.reply("1. meeting-notes.md\n2. weekly-sync.md\n3. ../escape.md");
    let fx = notes(cx, ai);
    fx.right_click(cx, "notes.md");
    fx.menu_click(cx, "AI");
    fx.submenu_click(cx, "Suggest rename\u{2026}");
    let Some(Phase::Ready(list)) = suggest_phase(cx, &fx) else {
        panic!("suggestions listed");
    };
    assert_eq!(list[0], "meeting-notes.md");
    assert!(list.iter().all(|n| !n.contains('/')), "{list:?}");
    let sent = fx.ai.generated();
    assert_eq!(sent.len(), 1);
    assert!(sent[0]
        .request
        .instructions
        .starts_with("Suggest 3 concise"));
    assert_eq!(
        sent[0].request.input,
        "File name: notes.md\nIts content begins:\ncontents of notes.md"
    );
    fx.with_window(cx, |w, cx| w.click(("ai-suggestion", 0usize), cx));
    fx.settle(cx);
    assert!(fx.root.join("meeting-notes.md").exists());
    assert!(!fx.root.join("notes.md").exists());
    assert!(suggest_phase(cx, &fx).is_none(), "the dialog closes");
}

/// TEXT-O1: the suggestions are `<button class="suggestion">`s: the UA
/// stylesheet's `letter-spacing: normal`, not the body's -0.01em.
#[gpui_kit::test]
fn suggestion_buttons_have_form_control_tracking(cx: &mut TestAppContext) {
    let ai = Scripted::available();
    ai.reply("1. meeting-notes.md\n2. weekly-sync.md");
    let fx = notes(cx, ai);
    fx.right_click(cx, "notes.md");
    fx.menu_click(cx, "AI");
    fx.submenu_click(cx, "Suggest rename\u{2026}");
    let (painted, webkit) =
        common::form_control_text_widths(cx, fx.handle, |t| t == "meeting-notes.md");
    assert!(
        (painted - webkit).abs() < 0.01,
        "TEXT-O1 AI suggestion: {painted} vs WebKit's {webkit}"
    );
}

#[gpui_kit::test]
fn without_a_model_the_dialog_points_to_settings(cx: &mut TestAppContext) {
    let fx = notes(cx, Scripted::default());
    fx.right_click(cx, "notes.md");
    fx.menu_click(cx, "AI");
    fx.submenu_click(cx, "Suggest rename\u{2026}");
    assert_eq!(
        suggest_phase(cx, &fx),
        Some(Phase::NeedsModel(
            "AI Rename needs a language model. Set one up in Settings → AI.".into()
        ))
    );
    assert!(fx.ai.generated().is_empty(), "nothing is sent");
    fx.with_window(cx, |w, cx| w.click("ai-suggest-open-settings", cx));
    fx.settle(cx);
    assert!(fx.ws.read_with(cx, |ws, _| matches!(
        ws.overlay(),
        Some(Overlay::Settings(_))
    )));
}

#[gpui_kit::test]
fn a_suggested_destination_moves_the_file(cx: &mut TestAppContext) {
    let ai = Scripted::available();
    let fx = notes(cx, ai);
    let project = fx.path("project");
    fx.ai.reply(&format!("- {project}\nnowhere"));
    fx.right_click(cx, "notes.md");
    fx.menu_click(cx, "AI");
    fx.submenu_click(cx, "Suggest destination\u{2026}");
    assert_eq!(
        suggest_phase(cx, &fx),
        Some(Phase::Ready(vec![project.clone()]))
    );
    let input = fx.ai.generated()[0].request.input.clone();
    assert!(input.contains(&format!("- {project}")), "{input}");
    assert!(
        input.contains(&format!("- {}", fx.path("archive"))),
        "{input}"
    );
    fx.with_window(cx, |w, cx| w.click(("ai-suggestion", 0usize), cx));
    fx.settle(cx);
    assert!(fx.root.join("project/notes.md").exists());
    assert!(!fx.root.join("notes.md").exists());
    assert!(suggest_phase(cx, &fx).is_none());
}

#[gpui_kit::test]
fn a_failed_move_stays_visible_with_retry(cx: &mut TestAppContext) {
    let fx = notes(cx, Scripted::available());
    let project = fx.path("project");
    fx.ai.reply(&project);
    fx.right_click(cx, "notes.md");
    fx.menu_click(cx, "AI");
    fx.submenu_click(cx, "Suggest destination\u{2026}");
    std::fs::remove_file(fx.root.join("notes.md")).unwrap();
    fx.with_window(cx, |w, cx| w.click(("ai-suggestion", 0usize), cx));
    fx.settle(cx);
    let warning = fx.ws.read_with(cx, |ws, cx| match ws.overlay() {
        Some(Overlay::AiSuggest(v)) => v.read(cx).warning().map(str::to_string),
        _ => None,
    });
    assert!(warning.is_some(), "the failure stays in the dialog");
    assert!(fx
        .texts_in(cx, "ai-suggest-warning-row")
        .contains(&"Retry".to_string()));
}

#[gpui_kit::test]
fn closing_the_dialog_cancels_its_request(cx: &mut TestAppContext) {
    let ai = Scripted::available();
    ai.lock().hold = true;
    let fx = notes(cx, ai);
    fx.right_click(cx, "notes.md");
    fx.menu_click(cx, "AI");
    fx.submenu_click(cx, "Suggest rename\u{2026}");
    assert_eq!(suggest_phase(cx, &fx), Some(Phase::Loading));
    fx.keys(cx, "escape");
    let id = fx.ai.generated()[0].request.request_id.clone();
    assert!(fx.ai.lock().cancelled.iter().any(|(_, r)| *r == id));
    fx.ai.release(Ok("late.md".into()));
    fx.settle(cx);
    assert!(
        fx.root.join("notes.md").exists(),
        "a late reply renames nothing"
    );
}

/// Selects `name` and opens its rename editor with F2.
fn rename(cx: &mut TestAppContext, fx: &Fixture, name: &str) {
    let id = format!("entry-{}", fx.path(name));
    fx.with_window(cx, |w, cx| w.click(id, cx));
    fx.settle(cx);
    fx.keys(cx, "f2");
}

#[gpui_kit::test]
fn tab_takes_the_rename_suggestion_and_enter_renames(cx: &mut TestAppContext) {
    let ai = Scripted::available();
    ai.reply("meeting-notes.md");
    let fx = notes(cx, ai);
    rename(cx, &fx, "notes.md");
    assert_eq!(
        fx.texts_in(cx, "rename-suggestion"),
        ["\u{2726} meeting-notes.md"]
    );
    let sent = fx.ai.generated();
    assert!(sent[0].request.instructions.starts_with("Suggest 1 "));
    fx.keys(cx, "tab");
    assert!(fx.texts_in(cx, "rename-suggestion").is_empty(), "taken");
    fx.keys(cx, "enter");
    assert!(fx.root.join("meeting-notes.md").exists());
}

#[gpui_kit::test]
fn clicking_the_suggestion_fills_the_field_without_committing(cx: &mut TestAppContext) {
    let ai = Scripted::available();
    ai.reply("meeting-notes.md");
    let fx = notes(cx, ai);
    rename(cx, &fx, "notes.md");
    fx.with_window(cx, |w, cx| w.click("rename-suggestion", cx));
    fx.settle(cx);
    assert!(fx.texts_in(cx, "rename-suggestion").is_empty());
    assert!(fx.root.join("notes.md").exists(), "nothing committed yet");
    fx.keys(cx, "escape");
    assert!(fx.root.join("notes.md").exists());
    assert!(!fx.root.join("meeting-notes.md").exists());
}

#[gpui_kit::test]
fn no_model_or_the_setting_off_means_no_suggestion_and_rename_still_works(cx: &mut TestAppContext) {
    let fx = notes(cx, Scripted::default());
    rename(cx, &fx, "notes.md");
    assert!(fx.texts_in(cx, "rename-suggestion").is_empty());
    assert!(fx.ai.generated().is_empty());
    // The stem is selected: typing replaces it.
    cx.simulate_input(fx.handle, "plain");
    fx.settle(cx);
    fx.keys(cx, "enter");
    assert!(fx.root.join("plain.md").exists());
    let ai = Scripted::available();
    let off = fixture(cx, ai, &["a.md"], &[], |s| {
        s.store.ai_rename_inline = Some(false)
    });
    rename(cx, &off, "a.md");
    assert!(off.ai.generated().is_empty(), "the inline setting is off");
}

#[gpui_kit::test]
fn the_rename_suggestion_request_stops_when_its_window_closes(cx: &mut TestAppContext) {
    use gpui_kit::AppContext as _;
    let ai = Scripted::available();
    ai.lock().hold = true;
    let fx = notes(cx, ai);
    rename(cx, &fx, "notes.md");
    let owner = fx.ai.generated()[0].owner.clone();
    assert!(!owner());
    // The fixture still holds the view: only the window's close can trip it.
    cx.update_window(fx.handle, |_, w, _| w.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert!(owner(), "the window's close trips the hint's owner check");
}

fn selected(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    fx.ws.read_with(cx, |ws, cx| {
        let st = &ws.active_pane().read(cx).state;
        st.selection.ordered(&st.rows())
    })
}

fn tab_count(cx: &mut TestAppContext, fx: &Fixture) -> usize {
    fx.ws.read_with(cx, |ws, _| ws.workspace().tabs().len())
}

fn overlay_open(cx: &mut TestAppContext, fx: &Fixture) -> bool {
    fx.ws.read_with(cx, |ws, _| ws.overlay().is_some())
}

/// `modal-input-ownership.spec.ts` `assertInputBlockedThenResumes`: while
/// the dialog is open, ArrowUp and Ctrl+T reach neither the file list nor
/// the window; after Escape closes it, both work again.
fn input_is_blocked_then_resumes(cx: &mut TestAppContext, fx: &Fixture) {
    assert!(overlay_open(cx, fx));
    let before = selected(cx, fx);
    let tabs = tab_count(cx, fx);
    fx.keys(cx, "up");
    assert_eq!(selected(cx, fx), before, "the list keeps its selection");
    fx.keys(cx, "ctrl-t");
    assert_eq!(tab_count(cx, fx), tabs, "no tab opens behind the dialog");
    assert_eq!(selected(cx, fx), before, "the list keeps its selection");
    fx.keys(cx, "escape");
    assert!(!overlay_open(cx, fx), "Escape closes the dialog");
    fx.keys(cx, "ctrl-t");
    assert_eq!(tab_count(cx, fx), tabs + 1);
    fx.keys(cx, "ctrl-w");
    assert_eq!(tab_count(cx, fx), tabs);
    fx.keys(cx, "up");
    assert_ne!(selected(cx, fx), before, "the list moves again");
}

fn select_notes(cx: &mut TestAppContext, fx: &Fixture) {
    let id = format!("entry-{}", fx.path("notes.md"));
    fx.with_window(cx, |w, cx| w.click(id, cx));
    fx.settle(cx);
    assert_eq!(selected(cx, fx), vec![fx.path("notes.md")]);
}

#[gpui_kit::test]
fn a_plugin_dialog_blocks_file_navigation_and_app_shortcuts_until_closed(cx: &mut TestAppContext) {
    let ai = Scripted::available();
    ai.reply("1. meeting-notes.md\n2. weekly-sync.md");
    let fx = notes(cx, ai);
    select_notes(cx, &fx);
    assert!(fx
        .palette(cx, "AI: Suggest Rename")
        .iter()
        .any(|r| r.starts_with("AI: Suggest Rename")));
    fx.keys(cx, "enter");
    assert!(suggest_phase(cx, &fx).is_some(), "the dialog opens");
    input_is_blocked_then_resumes(cx, &fx);
}

#[gpui_kit::test]
fn shortcut_help_blocks_file_navigation_and_app_shortcuts_until_closed(cx: &mut TestAppContext) {
    let fx = notes(cx, Scripted::available());
    select_notes(cx, &fx);
    fx.keys(cx, "ctrl-/");
    assert!(fx.ws.read_with(cx, |ws, _| matches!(
        ws.overlay(),
        Some(Overlay::Cheatsheet(_))
    )));
    input_is_blocked_then_resumes(cx, &fx);
}

/// LB:plugin-file-icons-columns: opening the demo's `subfolder` in its
/// virtual folder lists what the plugin lists there (`listDemo`), as the
/// WebView's provider does; Back returns to `demo://`.
#[gpui_kit::test]
fn opening_a_demo_subfolder_lists_the_plugins_nested_files(cx: &mut TestAppContext) {
    let fx = notes(cx, Scripted::available());
    set_enabled(cx, &fx, "demo", true);
    fx.palette(cx, "Demo: Open Virtual Folder");
    fx.keys(cx, "enter");
    fx.keys(cx, "s u b");
    fx.keys(cx, "enter");
    let listed = |cx: &mut TestAppContext| {
        fx.ws.read_with(cx, |ws, cx| {
            let state = &ws.active_pane().read(cx).state;
            (
                state.path().to_string(),
                (0..state.len())
                    .map(|i| state.path_at(i))
                    .collect::<Vec<_>>(),
            )
        })
    };
    let (path, mut names) = listed(cx);
    names.sort();
    assert_eq!(path, "demo://subfolder");
    assert_eq!(
        names,
        [
            "demo://subfolder/nested-data.json",
            "demo://subfolder/nested-note.txt"
        ]
    );
    fx.keys(cx, "ctrl-alt-left");
    assert_eq!(listed(cx).0, "demo://", "Back returns to the folder's root");
}

/// The demo's "Open Virtual Folder" lists its fixed tree in the active
/// pane, and its Matchup and Map columns show the recordings' values for
/// `.demorec` rows only (with the plugin's Length, `lengthSeconds`); none is
/// offered where no recording is listed.
#[gpui_kit::test]
fn the_demo_opens_its_virtual_folder_with_recording_columns(cx: &mut TestAppContext) {
    let fx = notes(cx, Scripted::available());
    set_enabled(cx, &fx, "demo", true);
    assert!(
        fx.ws.read_with(cx, |ws, cx| ws
            .active_pane()
            .read(cx)
            .plugin_columns()
            .is_empty()),
        "no recording listed, no column offered"
    );
    fx.palette(cx, "Demo: Open Virtual Folder");
    fx.keys(cx, "enter");
    let (path, names, columns) = fx.ws.read_with(cx, |ws, cx| {
        let pane = ws.active_pane().read(cx);
        let state = &pane.state;
        (
            state.path().to_string(),
            (0..state.len())
                .map(|i| state.path_at(i))
                .collect::<Vec<_>>(),
            pane.plugin_columns()
                .iter()
                .map(|c| c.label.clone())
                .collect::<Vec<_>>(),
        )
    });
    assert_eq!(path, "demo://");
    assert_eq!(names.len(), 6);
    assert!(names.contains(&"demo://final-game.demorec".to_string()));
    let mut columns = columns;
    columns.sort();
    assert_eq!(columns, ["Map", "Matchup"]);
    for (row, cells) in [
        ("final-game.demorec", ["PvZ", "Fighting Spirit", "12:14"]),
        ("practice.demorec", ["TvT", "Circuit Breaker", "21:01"]),
    ] {
        let shown = fx.texts_in(cx, format!("entry-demo://{row}"));
        for cell in cells {
            assert!(
                shown.contains(&cell.to_string()),
                "{row}: {cell} in {shown:?}"
            );
        }
    }
    let plain = fx.texts_in(cx, "entry-demo://hello.txt");
    assert!(!plain.iter().any(|t| t == "PvZ" || t == "TvT"));
    assert!(
        !plain.iter().any(|t| t.contains(':') && t.len() <= 5),
        "no Length for a file without one: {plain:?}"
    );
}
