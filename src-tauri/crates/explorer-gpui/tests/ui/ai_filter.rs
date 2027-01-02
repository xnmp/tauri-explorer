//! AI filter (#1506, #1522; `e2e/ai-filter.spec.ts`): Alt+Enter in the
//! filter box sends the folder's listing to the default text profile and
//! shows only the entries the model names. The text service is a scripted
//! fake (`common::ai`), so no provider, keyring or network is involved.

use crate::common;

use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use common::ai::Scripted;
use explorer_gpui::domain::toast::ToastKind;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::app_state::{AppState, BlockingPool};
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, Bounds, ElementId, Entity, Point, SharedString,
    TestAppContext, WindowBounds, WindowOptions,
};

/// The box's keys as its card lists them: each label, then its shortcut.
const HINTS: &str = if cfg!(target_os = "macos") {
    "Only resultsCmd+EnterAI filterAlt+Enter"
} else {
    "Only resultsCtrl+EnterAI filterAlt+Enter"
};

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
    ai: Scripted,
}

const FILES: [&str; 5] = [
    "Invoice-0142.pdf",
    "Invoice-0143.pdf",
    "Invoice-0098.pdf",
    "Quarterly report.docx",
    "holiday.jpg",
];

fn fixture(cx: &mut TestAppContext, ai: Scripted) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    for f in FILES {
        fs::write(root.join(f), "x").unwrap();
    }
    fs::create_dir(root.join("Receipts")).unwrap();
    let start = explorer_gpui::domain::wire::to_wire(&root);
    cx.executor().allow_parking();
    let service = ai.clone();
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.settings.new_tab_home = false;
        state.blocking = BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(ManualWatcher::default());
        state.ai = Arc::new(service);
        ui::init(state, cx);
        cx.set_reduce_motion(true);
        let bounds = Bounds {
            origin: Point::default(),
            size: size(px(1200.), px(800.)),
        };
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..Default::default()
        };
        gpui_kit::open_window(opts, cx, move |w, cx| {
            cx.new(|cx| WorkspaceView::new(start, w, cx))
        })
        .expect("window")
    });
    let fx = Fixture {
        _dir: dir,
        root,
        handle,
        ws,
        ai,
    };
    settle(cx, &fx);
    fx
}

fn settle(cx: &mut TestAppContext, fx: &Fixture) {
    common::settle(cx, fx.handle, 3);
}

fn keys(cx: &mut TestAppContext, fx: &Fixture, keystrokes: &str) {
    cx.simulate_keystrokes(fx.handle, keystrokes);
    settle(cx, fx);
}

fn shown(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    fx.ws.read_with(cx, |ws, cx| {
        let p = ws.active_pane();
        let st = &p.read(cx).state;
        (0..st.len())
            .map(|i| st.row(i).unwrap().name_wire().into_owned())
            .collect()
    })
}

fn selected(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    fx.ws.read_with(cx, |ws, cx| {
        let p = ws.active_pane();
        let st = &p.read(cx).state;
        st.selection.ordered(&st.rows())
    })
}

fn toasts(cx: &mut TestAppContext, fx: &Fixture) -> Vec<(ToastKind, String)> {
    fx.ws.read_with(cx, |ws, _| ws.toasts())
}

fn status(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    let want = ElementId::from(SharedString::from("filter-ai-status"));
    cx.update_window(fx.handle, |_, w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.path().contains(&want))
            .map(|t| t.text().to_string())
            .collect::<Vec<_>>()
    })
    .map(|parts| {
        if parts.is_empty() {
            parts
        } else {
            vec![parts.concat()]
        }
    })
    .unwrap()
}

/// Opens the filter box and types `query` into it.
fn filter(cx: &mut TestAppContext, fx: &Fixture, query: &str) {
    keys(cx, fx, "ctrl-f");
    cx.simulate_input(fx.handle, query);
    settle(cx, fx);
}

/// KIT-A-R3 (`.filter-ai-status`): the hint floats 6px below the filter box,
/// right-aligned with it, so showing it never moves the box or the toolbar.
#[gpui_kit::test]
fn the_ai_status_floats_under_the_filter_box(cx: &mut TestAppContext) {
    let fx = fixture(cx, Scripted::available());
    use gpui_kit::test::TestWindowExt as _;
    let rect = |cx: &mut TestAppContext, id: &'static str| {
        cx.update_window(fx.handle, |_, w, _| w.try_find(id).map(|e| e.bounds()))
            .unwrap()
    };
    keys(cx, &fx, "ctrl-f");
    settle(cx, &fx);
    let bar = rect(cx, "filter-bar").expect("the filter box");
    let hint = rect(cx, "filter-ai-status").expect("the hint");
    assert!(
        (hint.top() - bar.bottom() - px(6.)).abs() <= px(1.5),
        "6px below: {hint:?} under {bar:?}"
    );
    assert!(
        (hint.right() - bar.right()).abs() <= px(1.5),
        "{hint:?} {bar:?}"
    );
}

#[gpui_kit::test]
fn alt_enter_shows_only_the_models_matches_and_escape_restores_the_folder(cx: &mut TestAppContext) {
    let ai = Scripted::available();
    ai.reply(r#"{"names":["Invoice-0142.pdf","invented.pdf","invoice-0143.PDF"]}"#);
    let fx = fixture(cx, ai);
    filter(cx, &fx, "invoices from last 3 days");
    assert_eq!(status(cx, &fx), [HINTS], "the hint shows");
    assert!(
        shown(cx, &fx).is_empty(),
        "the substring filter matches nothing"
    );
    keys(cx, &fx, "alt-enter");
    assert_eq!(shown(cx, &fx), ["Invoice-0142.pdf", "Invoice-0143.pdf"]);
    assert_eq!(status(cx, &fx), ["2 items match · Esc to clear"]);
    let root = explorer_gpui::domain::wire::to_wire(&fx.root);
    assert_eq!(
        selected(cx, &fx),
        [explorer_gpui::domain::paths::join(
            &root,
            "Invoice-0142.pdf"
        )]
    );
    let sent = fx.ai.generated();
    assert_eq!(sent.len(), 1);
    let input = &sent[0].request.input;
    assert!(input.starts_with("Request: invoices from last 3 days\nCurrent time: "));
    assert!(input.contains(&format!("Folder: {root}\n")));
    assert!(input.contains("\tInvoice-0098.pdf\tpdf\t1\t"));
    assert!(input.contains("d\tReceipts\t\t-\t"));
    assert_eq!(sent[0].request.expected_revision, Some(3));
    assert_eq!(sent[0].request.max_output_tokens, 4096);
    assert!(sent[0].caller.starts_with("window:"));
    keys(cx, &fx, "escape");
    assert_eq!(shown(cx, &fx).len(), 6);
    assert!(
        toasts(cx, &fx).is_empty(),
        "a non-empty result needs no toast"
    );
}

/// #2696: F5 asks the model again, about the folder as it is now.
#[gpui_kit::test]
fn f5_runs_an_applied_ai_filter_again(cx: &mut TestAppContext) {
    let ai = Scripted::available();
    ai.reply(r#"{"names":["Invoice-0142.pdf"]}"#);
    ai.reply(r#"{"names":["Invoice-0142.pdf","Invoice-0200.pdf"]}"#);
    let fx = fixture(cx, ai);
    filter(cx, &fx, "invoices");
    keys(cx, &fx, "f5");
    assert!(
        fx.ai.generated().is_empty(),
        "the plain filter never asks the model"
    );
    keys(cx, &fx, "alt-enter");
    assert_eq!(shown(cx, &fx), ["Invoice-0142.pdf"]);
    std::fs::write(fx.root.join("Invoice-0200.pdf"), "").unwrap();
    keys(cx, &fx, "f5");
    settle(cx, &fx);
    assert_eq!(shown(cx, &fx), ["Invoice-0142.pdf", "Invoice-0200.pdf"]);
    let sent = fx.ai.generated();
    assert_eq!(sent.len(), 2);
    assert!(sent[1].request.input.contains("Invoice-0200.pdf"));
}

fn texts_under(cx: &mut TestAppContext, fx: &Fixture, id: &str) -> Vec<String> {
    let want = ElementId::from(SharedString::from(id.to_string()));
    cx.update_window(fx.handle, |_, w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.path().contains(&want))
            .map(|t| t.text().to_string())
            .collect()
    })
    .unwrap()
}

fn painted(
    cx: &mut TestAppContext,
    fx: &Fixture,
    id: &'static str,
) -> Option<Bounds<gpui_kit::Pixels>> {
    use gpui_kit::test::TestWindowExt as _;
    cx.update_window(fx.handle, |_, w, _| w.try_find(id).map(|e| e.bounds()))
        .unwrap()
}

/// AUD-8, KIT-A-R3 (`FilterBar.svelte:80-84,172-198`): while the request
/// runs, an accent "AI" chip with a 9px spinner replaces the search icon in
/// a 280px pill; once applied the spinner is gone and the chip counts the
/// matches; Escape clears it.
#[gpui_kit::test]
fn the_ai_chip_spins_while_the_request_runs_then_counts_the_matches(cx: &mut TestAppContext) {
    let ai = Scripted::available();
    ai.lock().hold = true;
    let fx = fixture(cx, ai);
    filter(cx, &fx, "invoices");
    assert_eq!(painted(cx, &fx, "filter-ai-chip"), None, "idle: the icon");
    let idle = painted(cx, &fx, "filter-bar").unwrap();
    assert_eq!(idle.size.width, px(220.));

    keys(cx, &fx, "alt-enter");
    assert_eq!(texts_under(cx, &fx, "filter-ai-chip"), ["AI"]);
    let spinner = painted(cx, &fx, "filter-ai-spinner").expect("spinning");
    assert_eq!(spinner.size, size(px(9.), px(9.)));
    let chip = painted(cx, &fx, "filter-ai-chip").unwrap();
    assert_eq!(chip.size.height, px(20.));
    let pill = painted(cx, &fx, "filter-bar").unwrap();
    assert_eq!(pill.size.width, px(280.));
    assert!(
        (chip.left() - pill.left() - px(5.)).abs() < px(0.5),
        "4px inset inside the 1px border: {chip:?} in {pill:?}"
    );

    fx.ai
        .release(Ok(r#"["Invoice-0142.pdf","Invoice-0143.pdf"]"#.into()));
    settle(cx, &fx);
    assert_eq!(shown(cx, &fx).len(), 2);
    assert_eq!(painted(cx, &fx, "filter-ai-spinner"), None, "done spinning");
    assert_eq!(texts_under(cx, &fx, "filter-ai-chip"), ["AI", "2"]);

    keys(cx, &fx, "escape");
    assert_eq!(painted(cx, &fx, "filter-ai-chip"), None, "cleared");
}

#[gpui_kit::test]
fn editing_the_query_returns_to_the_substring_filter(cx: &mut TestAppContext) {
    let ai = Scripted::available();
    ai.reply(r#"["holiday.jpg"]"#);
    let fx = fixture(cx, ai);
    filter(cx, &fx, "pictures");
    keys(cx, &fx, "alt-enter");
    assert_eq!(shown(cx, &fx), ["holiday.jpg"]);
    keys(
        cx,
        &fx,
        "backspace backspace backspace backspace backspace backspace backspace backspace",
    );
    cx.simulate_input(fx.handle, "Invoice");
    settle(cx, &fx);
    assert_eq!(shown(cx, &fx).len(), 3);
    assert_eq!(status(cx, &fx), [HINTS]);
}

#[gpui_kit::test]
fn a_pending_request_shows_the_folder_and_escape_cancels_it(cx: &mut TestAppContext) {
    let ai = Scripted::available();
    ai.lock().hold = true;
    let fx = fixture(cx, ai);
    filter(cx, &fx, "invoices");
    keys(cx, &fx, "alt-enter");
    assert_eq!(
        shown(cx, &fx).len(),
        6,
        "a pending request shows everything"
    );
    assert_eq!(status(cx, &fx), ["AI filtering… Esc to cancel"]);
    keys(cx, &fx, "escape");
    let id = fx.ai.generated()[0].request.request_id.clone();
    assert!(
        fx.ai.lock().cancelled.iter().any(|(_, r)| *r == id),
        "Escape cancels the request"
    );
    // A late reply changes nothing.
    fx.ai.release(Ok(r#"["holiday.jpg"]"#.into()));
    settle(cx, &fx);
    assert_eq!(shown(cx, &fx).len(), 6);
    assert!(toasts(cx, &fx).is_empty());
}

#[gpui_kit::test]
fn an_empty_request_and_a_model_that_matches_nothing_both_say_so(cx: &mut TestAppContext) {
    let ai = Scripted::available();
    ai.reply(r#"{"names":[]}"#);
    let fx = fixture(cx, ai);
    keys(cx, &fx, "ctrl-f");
    keys(cx, &fx, "alt-enter");
    assert_eq!(
        toasts(cx, &fx),
        [(
            ToastKind::Info,
            "Type what you are looking for, then press Alt+Enter for an AI filter.".into()
        )]
    );
    assert!(fx.ai.generated().is_empty());
    cx.simulate_input(fx.handle, "replays");
    settle(cx, &fx);
    keys(cx, &fx, "alt-enter");
    assert!(shown(cx, &fx).is_empty());
    assert!(toasts(cx, &fx).contains(&(
        ToastKind::Info,
        "AI filter: no items match \"replays\"".into()
    )));
}

#[gpui_kit::test]
fn without_a_language_model_alt_enter_explains_and_sends_nothing(cx: &mut TestAppContext) {
    let ai = Scripted::default();
    let fx = fixture(cx, ai);
    filter(cx, &fx, "Invoice");
    let hint = status(cx, &fx).concat();
    assert!(!hint.contains("AI"), "no AI hint without a model: {hint}");
    keys(cx, &fx, "alt-enter");
    let message = "AI filter needs a language model. Set one up in Settings → AI.";
    assert_eq!(toasts(cx, &fx), [(ToastKind::Error, message.into())]);
    assert_eq!(status(cx, &fx), [message]);
    assert!(fx.ai.generated().is_empty());
    assert_eq!(shown(cx, &fx).len(), 3, "the substring filter still works");
}

#[gpui_kit::test]
fn a_backend_failure_or_malformed_reply_is_reported(cx: &mut TestAppContext) {
    let ai = Scripted::available();
    ai.fail("rate_limited", "Provider is rate limited");
    ai.reply("I could not decide.");
    let fx = fixture(cx, ai);
    filter(cx, &fx, "invoices");
    keys(cx, &fx, "alt-enter");
    assert!(toasts(cx, &fx).contains(&(
        ToastKind::Error,
        "AI filter failed: Provider is rate limited".into()
    )));
    keys(cx, &fx, "alt-enter");
    assert!(toasts(cx, &fx).contains(&(
        ToastKind::Error,
        "The language model did not return a list of matching items.".into()
    )));
}

#[gpui_kit::test]
fn closing_the_window_cancels_its_requests_and_trips_their_owner_check(cx: &mut TestAppContext) {
    let ai = Scripted::available();
    ai.lock().hold = true;
    let fx = fixture(cx, ai);
    filter(cx, &fx, "invoices");
    keys(cx, &fx, "alt-enter");
    let owner = fx.ai.generated()[0].owner.clone();
    let caller = fx.ai.generated()[0].caller.clone();
    assert!(!owner(), "the window is open");
    cx.update_window(fx.handle, |_, w, _| w.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert!(owner(), "the owner check reports the closed window");
    assert!(fx.ai.lock().cancelled_callers.contains(&caller));
}

#[gpui_kit::test]
fn activating_another_pane_ends_the_ai_filter_of_the_pane_it_leaves(cx: &mut TestAppContext) {
    use explorer_gpui::domain::commands::CommandId;
    use explorer_gpui::ui::pane::PaneEvent;
    let ai = Scripted::available();
    ai.lock().hold = true;
    let fx = fixture(cx, ai);
    let first = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    cx.update_window(fx.handle, |_, w, cx| {
        fx.ws
            .update(cx, |ws, cx| ws.run(CommandId::SplitRight, w, cx))
    })
    .unwrap();
    settle(cx, &fx);
    first.update(cx, |_, cx| cx.emit(PaneEvent::Activated));
    settle(cx, &fx);
    filter(cx, &fx, "invoices");
    keys(cx, &fx, "alt-enter");
    let id = fx.ai.generated()[0].request.request_id.clone();
    let second = fx.ws.read_with(cx, |ws, _| {
        let first_id = first.entity_id();
        ws.workspace()
            .active_tab()
            .panes()
            .into_iter()
            .filter_map(|id| ws.pane(id).cloned())
            .find(|p| p.entity_id() != first_id)
            .unwrap()
    });
    second.update(cx, |_, cx| cx.emit(PaneEvent::Activated));
    settle(cx, &fx);
    assert!(
        fx.ai.lock().cancelled.iter().any(|(_, r)| *r == id),
        "the left pane's request is cancelled"
    );
    fx.ai.release(Ok(r#"["holiday.jpg"]"#.into()));
    settle(cx, &fx);
    let left = first.read_with(cx, |p, _| p.state.len());
    assert_eq!(left, 6, "the pane it left shows its whole folder");
}

#[gpui_kit::test]
fn a_keyboard_pane_switch_ends_the_ai_filter_of_the_pane_it_leaves(cx: &mut TestAppContext) {
    use explorer_gpui::domain::commands::CommandId;
    let ai = Scripted::available();
    ai.lock().hold = true;
    let fx = fixture(cx, ai);
    let run = |cx: &mut TestAppContext, id: CommandId| {
        cx.update_window(fx.handle, |_, w, cx| {
            fx.ws.update(cx, |ws, cx| ws.run(id, w, cx))
        })
        .unwrap();
        settle(cx, &fx);
    };
    run(cx, CommandId::SplitRight);
    run(cx, CommandId::FocusPaneLeft);
    let left = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    filter(cx, &fx, "pictures");
    keys(cx, &fx, "alt-enter");
    let id = fx.ai.generated()[0].request.request_id.clone();
    run(cx, CommandId::FocusPaneRight);
    assert!(fx.ai.lock().cancelled.iter().any(|(_, r)| *r == id));
    fx.ai.release(Ok(r#"["holiday.jpg"]"#.into()));
    settle(cx, &fx);
    assert_eq!(left.read_with(cx, |p, _| p.state.len()), 6);
    assert!(status(cx, &fx).is_empty(), "the bar closed with its pane");
}

/// KIT-A-R3 (`FilterBar.svelte`: `status && (focused || state != applied)`,
/// the hint only while focused): the popup follows the box's focus. The hint
/// and a settled result go when focus leaves; a request still running (or
/// failed) keeps its line.
#[gpui_kit::test]
fn the_status_popup_follows_the_boxs_focus(cx: &mut TestAppContext) {
    let ai = Scripted::available();
    ai.reply(r#"{"names":["Invoice-0142.pdf"]}"#);
    let fx = fixture(cx, ai);
    let blur = |cx: &mut TestAppContext| {
        cx.update_window(fx.handle, |_, w, cx| w.blur(cx)).unwrap();
        settle(cx, &fx);
    };
    filter(cx, &fx, "invoices");
    assert_eq!(status(cx, &fx), [HINTS]);
    blur(cx);
    assert!(status(cx, &fx).is_empty(), "the hint needs focus");

    let ai = Scripted::available();
    ai.reply(r#"{"names":["Invoice-0142.pdf"]}"#);
    let fx = fixture(cx, ai);
    filter(cx, &fx, "invoices");
    keys(cx, &fx, "alt-enter");
    assert_eq!(status(cx, &fx), ["1 item matches \u{b7} Esc to clear"]);
    cx.update_window(fx.handle, |_, w, cx| w.blur(cx)).unwrap();
    settle(cx, &fx);
    assert!(
        status(cx, &fx).is_empty(),
        "an applied result hides when focus leaves"
    );
}
