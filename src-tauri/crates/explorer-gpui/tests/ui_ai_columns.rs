//! AI Columns (`e2e/ai-generated-column.spec.ts`, #1884, #1886): right-click
//! the Details header, Add AI column…, describe the property; ONE
//! folder-agent job for the folder (the scripted service, never a CLI)
//! fills every row. Asserts what the user sees: the plugin's place in the
//! Plugins dialog, the new header and each row's value, the values
//! surviving the plugin's restart without a new job, the on-demand refresh,
//! removal, errors once per column, the settings fallback without an
//! agent, and the cancellations (refresh, removal, the window closing).

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::ai::{fixture, Fixture, Scripted};
use common::layout;
use explorer_gpui::domain::toast::ToastKind;
use explorer_gpui::model::ai::{agent_caller, AiError};
use explorer_gpui::model::image_jobs::MemoryKeys;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::workspace::Overlay;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::AppContext as _;
use gpui_kit::{
    point, px, Bounds, InputEvent as _, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent,
    Pixels, SharedString, TestAppContext,
};

const FILES: [&str; 4] = ["report.pdf", "notes.txt", "photo.JPG", "README"];
const DIRS: [&str; 1] = ["Archive"];
const REPLY: &str =
    r#"{"report.pdf":"PDF","notes.txt":"TXT","photo.JPG":"JPG","README":"NONE","Archive":"NONE"}"#;
const DESCRIPTION: &str = "file extension in caps";
const LABEL: &str = "File extension in caps";
const COLUMN: &str = "ai-columns.file-extension-in-caps:value";

fn columns_fixture(cx: &mut TestAppContext, ai: Scripted) -> (Fixture, MemoryKeys) {
    columns_fixture_with(cx, ai, serde_json::json!(null))
}

/// [`columns_fixture`] whose `plugin.ai-columns.json` holds `doc` at launch.
fn columns_fixture_with(
    cx: &mut TestAppContext,
    ai: Scripted,
    doc: serde_json::Value,
) -> (Fixture, MemoryKeys) {
    let keys = MemoryKeys::default();
    if let serde_json::Value::Object(doc) = doc {
        keys.1.lock().unwrap().insert("ai-columns".into(), doc);
    }
    let storage = keys.clone();
    let fx = fixture(cx, ai, &FILES, &DIRS, move |s| {
        s.plugin_keys = Arc::new(storage);
    });
    (fx, keys)
}

fn find(
    cx: &mut TestAppContext,
    fx: &Fixture,
    id: impl Into<gpui_kit::ElementId>,
) -> Option<Bounds<Pixels>> {
    let id = id.into();
    fx.with_window(cx, move |w, _| w.try_find(id).map(|e| e.bounds()))
}

fn press(cx: &mut TestAppContext, fx: &Fixture, at: gpui_kit::Point<Pixels>, button: MouseButton) {
    fx.with_window(cx, |w, cx| {
        let modifiers = Modifiers::default();
        w.dispatch_event(
            MouseDownEvent {
                button,
                position: at,
                modifiers,
                click_count: 1,
                first_mouse: false,
            }
            .to_platform_input(),
            cx,
        );
        w.dispatch_event(
            MouseUpEvent {
                button,
                position: at,
                modifiers,
                click_count: 1,
            }
            .to_platform_input(),
            cx,
        );
    });
    fx.settle(cx);
}

/// Right-clicks the Details header and returns the column menu's texts.
fn header_menu(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    let h = find(cx, fx, "details-header").expect("the Details header");
    press(
        cx,
        fx,
        point(h.left() + px(40.), h.center().y),
        MouseButton::Right,
    );
    assert!(
        find(cx, fx, "column-menu").is_some(),
        "the column menu opened"
    );
    fx.texts_in(cx, "column-menu")
}

/// Opens the header menu and chooses `label`.
fn choose(cx: &mut TestAppContext, fx: &Fixture, label: &str) {
    header_menu(cx, fx);
    let ix = fx.menu_row(cx, "column-menu", label);
    fx.with_window(cx, |w, cx| w.within("column-menu").click(ix, cx));
    fx.settle(cx);
}

fn dialog_open(cx: &mut TestAppContext, fx: &Fixture) -> bool {
    fx.ws.read_with(cx, |ws, _| {
        matches!(ws.overlay(), Some(Overlay::AiColumn(_)))
    })
}

/// Add AI column… → describe → Add.
fn add_column(cx: &mut TestAppContext, fx: &Fixture, description: &str) {
    choose(cx, fx, "Add AI column\u{2026}");
    assert!(dialog_open(cx, fx), "the describe dialog opened");
    cx.simulate_input(fx.handle, description);
    fx.settle(cx);
    fx.with_window(cx, |w, cx| w.click("ai-column-add", cx));
    fx.settle(cx);
    assert!(!dialog_open(cx, fx), "Add closes the dialog");
}

/// The text of `name`'s cell in the AI column, or `None` without one.
fn cell(cx: &mut TestAppContext, fx: &Fixture, name: &str) -> Option<String> {
    let id = SharedString::from(format!("plugin-cell-{COLUMN}-{}", fx.path(name)));
    find(cx, fx, id.clone())?;
    Some(fx.texts_in(cx, id).concat())
}

fn header_shown(cx: &mut TestAppContext, fx: &Fixture) -> bool {
    find(cx, fx, SharedString::from(format!("col-{LABEL}"))).is_some()
}

fn expect_filled(cx: &mut TestAppContext, fx: &Fixture) {
    for (name, want) in [
        ("report.pdf", "PDF"),
        ("notes.txt", "TXT"),
        ("photo.JPG", "JPG"),
        ("README", "NONE"),
        ("Archive", "NONE"),
    ] {
        assert_eq!(cell(cx, fx, name).as_deref(), Some(want), "{name}'s cell");
    }
}

/// The names a job asked about: the JSON array closing its input.
fn asked(input: &str) -> Vec<String> {
    let mut names: Vec<String> = serde_json::from_str(input.rsplit('\n').next().unwrap()).unwrap();
    names.sort();
    names
}

fn stored(keys: &MemoryKeys) -> serde_json::Value {
    keys.1
        .lock()
        .unwrap()
        .get("ai-columns")
        .cloned()
        .map(serde_json::Value::Object)
        .unwrap_or_default()
}

fn set_enabled(cx: &mut TestAppContext, fx: &Fixture, on: bool) {
    cx.update(|cx| explorer_gpui::ui::plugins::set_enabled("ai-columns", on, cx));
    fx.settle(cx);
}

/// `registry.svelte.ts`' `BUILT_IN_PLUGINS`: AI Columns sits between AI
/// Organize and Theme from Image, in the Plugins dialog as in the list,
/// with its own manifest's description (`PX5-N1`, `PIX-1213b` (4)).
#[gpui_kit::test]
fn the_plugin_is_listed_in_the_webviews_order(cx: &mut TestAppContext) {
    let (fx, _) = columns_fixture(cx, Scripted::available());
    fx.palette(cx, "Plugins");
    fx.keys(cx, "enter");
    let texts = fx.texts_in(cx, "plugins-body");
    let webview = [
        "Demo Plugin",
        "Nano Banana",
        "AI Rename",
        "AI Organize",
        "AI Columns",
        "Theme from Image",
        "Upscale",
    ];
    let at: Vec<usize> = webview
        .iter()
        .map(|name| {
            texts
                .iter()
                .position(|t| t == name)
                .unwrap_or_else(|| panic!("{name} in {texts:?}"))
        })
        .collect();
    assert!(
        at.windows(2).all(|w| w[0] < w[1]),
        "{webview:?} in order: {texts:?}"
    );
    let row = fx.texts_in(cx, "plugin-row-ai-columns");
    assert!(
        row.iter().any(|t| t.starts_with("Details columns filled in by a folder agent: right-click a column header, choose Add AI column\u{2026}")),
        "its manifest description: {row:?}"
    );
}

/// Add AI column… makes the column; one job for the folder, asked about
/// every listed name by the window's agent caller, fills every row; the
/// definition and the answers reach the storage the WebView reads.
#[gpui_kit::test]
fn adding_a_column_fills_it_from_one_folder_job(cx: &mut TestAppContext) {
    let ai = Scripted::available();
    ai.reply(REPLY);
    let (fx, keys) = columns_fixture(cx, ai);
    let menu = header_menu(cx, &fx);
    assert!(
        menu.contains(&"Add AI column\u{2026}".to_string()),
        "{menu:?}"
    );
    fx.keys(cx, "escape");
    assert!(!header_shown(cx, &fx), "no AI column before one is added");

    add_column(cx, &fx, DESCRIPTION);
    assert!(header_shown(cx, &fx), "the new column's header");
    let header = fx.texts_in(cx, SharedString::from(format!("col-{LABEL}")));
    assert_eq!(header, vec![LABEL.to_uppercase()]);
    expect_filled(cx, &fx);

    let ran = fx.ai.ran();
    assert_eq!(ran.len(), 1, "one agent job for the whole folder");
    let job = &ran[0];
    let folder = explorer_gpui::domain::wire::to_wire(&fx.root);
    assert_eq!(job.request.folder, folder, "the pane's folder");
    assert_eq!(job.caller, agent_caller(fx.handle.window_id().as_u64()));
    assert!(job
        .request
        .input
        .starts_with("Property: file extension in caps\n"));
    assert_eq!(
        job.request.input.lines().count(),
        3,
        "property, names header and the name array, no file content: {}",
        job.request.input
    );
    let mut want: Vec<String> = FILES.iter().chain(&DIRS).map(|s| s.to_string()).collect();
    want.sort();
    assert_eq!(asked(&job.request.input), want);

    // Definitions are written at once, answers on their debounce.
    let doc = stored(&keys);
    assert_eq!(doc["columns"][0]["label"], LABEL);
    assert!(
        !doc["values"].to_string().contains("PDF"),
        "values wait: {doc}"
    );
    cx.executor().advance_clock(Duration::from_secs(2));
    fx.settle(cx);
    let doc = stored(&keys);
    assert_eq!(doc["version"], 1);
    assert!(
        doc["values"]["file-extension-in-caps"]
            .to_string()
            .contains("\"PDF\""),
        "{doc}"
    );

    // An empty folder shows its empty state: no column, no job.
    let archive = fx.path("Archive");
    fx.ws.update(cx, |ws, cx| ws.navigate_active(&archive, cx));
    fx.settle(cx);
    assert!(!header_shown(cx, &fx), "no AI column in an empty folder");
    assert_eq!(fx.ai.ran().len(), 1, "an empty folder starts no job");
    let root = explorer_gpui::domain::wire::to_wire(&fx.root);
    fx.ws.update(cx, |ws, cx| ws.navigate_active(&root, cx));
    fx.settle(cx);
    assert!(
        header_shown(cx, &fx),
        "back in the folder, the column returns"
    );

    // The menu now toggles the column and offers its removal; Refresh is on.
    let menu = header_menu(cx, &fx);
    for item in [
        LABEL,
        "Refresh AI columns in this folder",
        "Remove AI column: File extension in caps",
    ] {
        assert!(menu.contains(&item.to_string()), "{item} in {menu:?}");
    }
    let ix = fx.menu_row(cx, "column-menu", LABEL);
    fx.with_window(cx, |w, cx| w.within("column-menu").click(ix, cx));
    fx.settle(cx);
    assert!(!header_shown(cx, &fx), "its toggle hides it");
    assert_eq!(cell(cx, &fx, "report.pdf"), None);
    let hidden = cx.update(|cx| AppState::get(cx).settings.plugin_column_visibility.clone());
    assert_eq!(
        hidden.get(COLUMN),
        Some(&false),
        "kept as the WebView's setting"
    );
}

/// A Folder Peek child is not asked from the pane's folder (the agent reads
/// only the folder it runs in), nor marked as asked: once its own folder is
/// opened, its rows are asked.
#[gpui_kit::test]
fn a_peeked_folders_rows_are_asked_once_it_is_opened(cx: &mut TestAppContext) {
    let ai = Scripted::available();
    ai.reply(REPLY);
    ai.reply(r#"{"inside.txt":"TXT"}"#);
    let (fx, _) = columns_fixture(cx, ai);
    std::fs::write(fx.root.join("Archive/inside.txt"), "x").unwrap();
    add_column(cx, &fx, DESCRIPTION);
    expect_filled(cx, &fx);
    let caret = SharedString::from(format!("caret-{}", fx.path("Archive")));
    fx.with_window(cx, |w, cx| w.click(caret, cx));
    fx.settle(cx);
    assert_eq!(cell(cx, &fx, "Archive/inside.txt").as_deref(), Some(""));
    assert_eq!(fx.ai.ran().len(), 1, "a peeked folder starts no job");

    let archive = fx.path("Archive");
    fx.ws.update(cx, |ws, cx| ws.navigate_active(&archive, cx));
    fx.settle(cx);
    let ran = fx.ai.ran();
    assert_eq!(ran.len(), 2, "opened, its rows are asked");
    assert_eq!(asked(&ran[1].request.input), ["inside.txt"]);
    assert_eq!(ran[1].request.folder, archive);
    assert_eq!(cell(cx, &fx, "Archive/inside.txt").as_deref(), Some("TXT"));
}

/// More columns than the agent service runs and queues for a window: the
/// jobs take turns rather than be refused, and every column fills.
#[gpui_kit::test]
fn columns_beyond_the_agent_quota_take_turns(cx: &mut TestAppContext) {
    let ai = Scripted::available();
    ai.lock().hold = true;
    let columns: Vec<serde_json::Value> = (0..7)
        .map(|n| serde_json::json!({"id": format!("c{n}"), "label": format!("C{n}"), "description": format!("property {n}")}))
        .collect();
    let doc = serde_json::json!({"version": 1, "columns": columns, "values": {}});
    let (fx, _) = columns_fixture_with(cx, ai, doc);
    let vcx = &mut gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_resize(gpui_kit::size(px(2600.), px(800.)));
    fx.settle(cx);
    for _ in 0..20 {
        if fx.ai.lock().held.is_empty() {
            break;
        }
        fx.ai.release(Ok(REPLY.into()));
        fx.settle(cx);
    }
    assert_eq!(fx.ai.ran().len(), 7, "one job per column");
    assert!(
        fx.toasts(cx).iter().all(|(k, _)| *k != ToastKind::Error),
        "{:?}",
        fx.toasts(cx)
    );
    for n in 0..7 {
        let id = format!(
            "plugin-cell-ai-columns.c{n}:value-{}",
            fx.path("report.pdf")
        );
        assert_eq!(
            fx.texts_in(cx, SharedString::from(id)).concat(),
            "PDF",
            "column c{n} filled"
        );
    }
}

/// Switching the plugin off takes its column away; on again, the stored
/// column and answers return without a job (a relaunch's path). Refresh
/// asks again; Remove takes the column and its storage away.
#[gpui_kit::test]
fn stored_columns_return_without_a_job_and_refresh_asks_again(cx: &mut TestAppContext) {
    let ai = Scripted::available();
    ai.reply(REPLY);
    ai.reply(&REPLY.replace("PDF", "Pdf"));
    let (fx, keys) = columns_fixture(cx, ai);
    // Without a column, Refresh is listed but does nothing.
    choose(cx, &fx, "Refresh AI columns in this folder");
    assert!(
        find(cx, &fx, "column-menu").is_some(),
        "a disabled item keeps the menu"
    );
    fx.keys(cx, "escape");
    add_column(cx, &fx, DESCRIPTION);
    expect_filled(cx, &fx);
    cx.executor().advance_clock(Duration::from_secs(2));
    fx.settle(cx);

    set_enabled(cx, &fx, false);
    assert!(!header_shown(cx, &fx), "the plugin's column goes with it");
    let menu = header_menu(cx, &fx);
    assert!(!menu.iter().any(|t| t.contains("AI column")), "{menu:?}");
    fx.keys(cx, "escape");

    set_enabled(cx, &fx, true);
    assert!(header_shown(cx, &fx), "the stored column returns");
    expect_filled(cx, &fx);
    assert_eq!(fx.ai.ran().len(), 1, "answers come from storage, not a job");

    choose(cx, &fx, "Refresh AI columns in this folder");
    assert_eq!(fx.ai.ran().len(), 2, "Refresh reruns the folder's job");
    assert_eq!(cell(cx, &fx, "report.pdf").as_deref(), Some("Pdf"));

    choose(cx, &fx, "Remove AI column: File extension in caps");
    assert!(!header_shown(cx, &fx));
    assert_eq!(cell(cx, &fx, "report.pdf"), None);
    let menu = header_menu(cx, &fx);
    assert!(
        !menu.iter().any(|t| t.starts_with("Remove AI column")),
        "{menu:?}"
    );
    assert_eq!(stored(&keys)["columns"], serde_json::json!([]));
}

/// `plugin.ai-columns.json` is shared with the WebView: a write from here
/// keeps the other shell's columns and answers, and a column added here
/// whose id the other shell took meanwhile moves to its own id rather than
/// adopt that column and its answers (`column-store.ts`' rename).
#[gpui_kit::test]
fn the_other_shells_columns_survive_and_a_taken_id_moves(cx: &mut TestAppContext) {
    let ai = Scripted::available();
    ai.reply(REPLY);
    ai.reply(REPLY);
    let (fx, keys) = columns_fixture(cx, ai);
    // The WebView wrote after this window read the file.
    let theirs = serde_json::json!({
        "version": 1,
        "columns": [
            {"id": "file-extension-in-caps", "label": "Extension?", "description": "File extension in CAPS?"},
            {"id": "colour", "label": "Colour", "description": "colour"}
        ],
        "values": {
            "file-extension-in-caps": {"1|t|/elsewhere/x": "THEIRS"},
            "colour": {"1|t|/elsewhere/y": "red"}
        }
    });
    keys.1
        .lock()
        .unwrap()
        .insert("ai-columns".into(), theirs.as_object().unwrap().clone());
    add_column(cx, &fx, DESCRIPTION);
    cx.executor().advance_clock(Duration::from_secs(2));
    fx.settle(cx);

    let moved = format!(
        "plugin-cell-ai-columns.file-extension-in-caps-2:value-{}",
        fx.path("report.pdf")
    );
    assert_eq!(fx.texts_in(cx, SharedString::from(moved)).concat(), "PDF");
    let doc = stored(&keys);
    let columns: Vec<(&str, &str)> = doc["columns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["id"].as_str().unwrap(),
                c["description"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        columns,
        [
            ("file-extension-in-caps", "File extension in CAPS?"),
            ("colour", "colour"),
            ("file-extension-in-caps-2", "file extension in caps")
        ]
    );
    assert_eq!(
        doc["values"]["file-extension-in-caps"],
        theirs["values"]["file-extension-in-caps"]
    );
    assert_eq!(doc["values"]["colour"], theirs["values"]["colour"]);
    assert!(
        doc["values"]["file-extension-in-caps-2"]
            .to_string()
            .contains("\"PDF\""),
        "{doc}"
    );
}

/// A failed job leaves the cells empty and says why once per column; its
/// names are not asked again until Refresh. An unreadable reply says so.
#[gpui_kit::test]
fn a_failed_job_reports_once_and_leaves_the_cells_empty(cx: &mut TestAppContext) {
    let ai = Scripted::available();
    ai.fail("unavailable", "Claude Code is not installed");
    ai.reply("Sorry, I cannot help with that.");
    let (fx, _) = columns_fixture(cx, ai);
    add_column(cx, &fx, DESCRIPTION);
    assert_eq!(cell(cx, &fx, "report.pdf").as_deref(), Some(""));
    let errors = |cx: &mut TestAppContext| {
        fx.toasts(cx)
            .into_iter()
            .filter(|(k, _)| *k == ToastKind::Error)
            .map(|(_, m)| m)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        errors(cx),
        vec!["AI column \"File extension in caps\": Claude Code is not installed".to_string()]
    );
    fx.with_window(cx, |w, _| w.refresh());
    fx.settle(cx);
    assert_eq!(fx.ai.ran().len(), 1, "no retry loop");

    choose(cx, &fx, "Refresh AI columns in this folder");
    assert_eq!(fx.ai.ran().len(), 2);
    assert_eq!(cell(cx, &fx, "report.pdf").as_deref(), Some(""));
    assert!(
        errors(cx).contains(
            &"AI column \"File extension in caps\": the agent's reply could not be read"
                .to_string()
        ),
        "{:?}",
        errors(cx)
    );
}

/// A saved AI connection may answer where the old one failed: the failed
/// folder is asked again without a Refresh (`ctx.text.subscribe`).
#[gpui_kit::test]
fn a_changed_connection_asks_failed_folders_again(cx: &mut TestAppContext) {
    let ai = Scripted::available();
    ai.fail("unavailable", "Claude Code is not installed");
    ai.reply(REPLY);
    let (fx, _) = columns_fixture(cx, ai);
    add_column(cx, &fx, DESCRIPTION);
    assert_eq!(cell(cx, &fx, "report.pdf").as_deref(), Some(""));
    let vcx = &mut gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_resize(gpui_kit::size(px(1400.), px(3000.)));
    fx.keys(cx, "ctrl-,");
    fx.settle(cx);
    // #2271: Save appears once the AI draft has a change to save.
    fx.with_window(cx, |w, cx| w.click("lm-allow-http", cx));
    fx.settle(cx);
    fx.with_window(cx, |w, cx| w.click("lm-save", cx));
    fx.settle(cx);
    assert_eq!(fx.ai.lock().saves.len(), 1, "the connection was saved");
    fx.with_window(cx, |w, cx| w.click("settings-close", cx));
    fx.settle(cx);
    assert_eq!(fx.ai.ran().len(), 2, "the failed folder is asked again");
    expect_filled(cx, &fx);
}

/// Without a folder-agent connection, Add AI column… opens Settings, where
/// the Language models section lives, and no dialog or job.
#[gpui_kit::test]
fn without_an_agent_add_opens_the_settings(cx: &mut TestAppContext) {
    let ai = Scripted::available();
    ai.lock().agent_available = false;
    let (fx, _) = columns_fixture(cx, ai);
    choose(cx, &fx, "Add AI column\u{2026}");
    assert!(!dialog_open(cx, &fx));
    assert!(fx.ws.read_with(cx, |ws, _| matches!(
        ws.overlay(),
        Some(Overlay::Settings(_))
    )));
    assert!(fx.toasts(cx).contains(&(
        ToastKind::Info,
        "AI columns need a Claude Code or Codex connection".into()
    )));
    assert!(fx.ai.ran().is_empty());
}

/// The dialog's Add waits for a description; Escape and Cancel close it
/// without a column.
#[gpui_kit::test]
fn the_dialog_adds_only_a_described_column(cx: &mut TestAppContext) {
    let (fx, keys) = columns_fixture(cx, Scripted::available());
    choose(cx, &fx, "Add AI column\u{2026}");
    fx.with_window(cx, |w, cx| w.click("ai-column-add", cx));
    fx.settle(cx);
    assert!(dialog_open(cx, &fx), "an empty description adds nothing");
    cx.simulate_input(fx.handle, "   ");
    fx.with_window(cx, |w, cx| w.click("ai-column-add", cx));
    fx.settle(cx);
    assert!(dialog_open(cx, &fx), "blank is empty");
    fx.with_window(cx, |w, cx| w.click("ai-column-cancel", cx));
    fx.settle(cx);
    assert!(!dialog_open(cx, &fx));
    choose(cx, &fx, "Add AI column\u{2026}");
    cx.simulate_input(fx.handle, DESCRIPTION);
    fx.keys(cx, "escape");
    assert!(!dialog_open(cx, &fx));
    assert!(!header_shown(cx, &fx));
    assert_eq!(stored(&keys), serde_json::Value::Null);
}

/// A refresh cancels the folder's running job and ignores its late reply;
/// removing the column cancels the next one.
#[gpui_kit::test]
fn refresh_and_removal_cancel_the_running_job(cx: &mut TestAppContext) {
    let ai = Scripted::available();
    ai.lock().hold = true;
    let (fx, _) = columns_fixture(cx, ai);
    add_column(cx, &fx, DESCRIPTION);
    let first = fx.ai.ran()[0].clone();
    choose(cx, &fx, "Refresh AI columns in this folder");
    assert!(fx
        .ai
        .lock()
        .cancelled
        .contains(&(first.caller.clone(), first.request.request_id.clone())));
    // The late reply of the cancelled job fills nothing.
    fx.ai.release(Ok(REPLY.into()));
    fx.settle(cx);
    assert_eq!(cell(cx, &fx, "report.pdf").as_deref(), Some(""));
    let ran = fx.ai.ran();
    assert_eq!(ran.len(), 2, "the refreshed rows ask again");
    let second = ran[1].clone();

    choose(cx, &fx, "Remove AI column: File extension in caps");
    assert!(fx
        .ai
        .lock()
        .cancelled
        .contains(&(second.caller.clone(), second.request.request_id.clone())));
    fx.ai.release(Err(AiError::new("cancelled", "Cancelled")));
    fx.settle(cx);
    assert!(
        fx.toasts(cx).iter().all(|(k, _)| *k != ToastKind::Error),
        "a cancel says nothing"
    );
}

/// Closing the window cancels its agent jobs and trips their owner check.
#[gpui_kit::test]
fn closing_the_window_cancels_its_jobs(cx: &mut TestAppContext) {
    let ai = Scripted::available();
    ai.lock().hold = true;
    let (fx, _) = columns_fixture(cx, ai);
    add_column(cx, &fx, DESCRIPTION);
    let job = fx.ai.ran()[0].clone();
    assert!(!(job.owner)(), "the window is open");
    cx.update_window(fx.handle, |_, w, _| w.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert!((job.owner)(), "the owner check reports the closed window");
    assert!(fx.ai.lock().cancelled_callers.contains(&job.caller));
}

/// The column's header cell and every row's cell share one box across
/// widths and zooms, and the rows stay clean (span the grid, no overlap).
#[gpui_kit::test]
fn the_ai_column_lines_up_under_its_header(cx: &mut TestAppContext) {
    let ai = Scripted::available();
    ai.reply(REPLY);
    let (fx, _) = columns_fixture(cx, ai);
    add_column(cx, &fx, DESCRIPTION);
    for zoom in [100f32, 140.] {
        cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom as f64));
        for (w, h) in [(1200f32, 800f32), (700., 500.)] {
            let vcx = &mut gpui_kit::VisualTestContext::from_window(fx.handle, cx);
            vcx.simulate_resize(gpui_kit::size(px(w), px(h)));
            fx.settle(cx);
            let context = format!("{w}x{h} at {zoom}%");
            let header = find(
                cx,
                &fx,
                SharedString::from(format!(
                    "col-cell-{}",
                    explorer_gpui::ui::pane::COLUMN_COUNT
                )),
            )
            .expect("the AI column's header cell");
            let scale = zoom / 100.;
            let mut checked = 0;
            for name in FILES.iter().chain(&DIRS) {
                let id = SharedString::from(format!("plugin-cell-{COLUMN}-{}", fx.path(name)));
                let Some(c) = find(cx, &fx, id) else { continue };
                checked += 1;
                let (l, r) = (f32::from(c.left()), f32::from(c.right()));
                // Rows add their 3px selection border before the cells.
                let hl = f32::from(header.left()) + 3. * scale;
                assert!(
                    (l - hl).abs() <= 1.5,
                    "{context}: {name} starts under its header: {l} vs {hl}"
                );
                assert!(
                    (r - l - f32::from(header.size.width)).abs() <= 1.5,
                    "{context}: {name} is the header's width"
                );
            }
            assert!(checked >= 3, "{context}: rows drawn with the column");
            let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane().clone());
            let surface =
                fx.with_window(cx, |win, cx| layout::pane_surface(win, pane.read(cx), cx));
            layout::assert_clean(&surface, &context);
        }
    }
}
