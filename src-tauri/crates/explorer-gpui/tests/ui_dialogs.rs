//! The shared modal (`Modal.svelte` + `modal.css`, `ui::modal`) and the
//! confirmations built on it (`DeleteDialog.svelte`,
//! `ConflictDialog.svelte`): initial focus, Enter against a focused button,
//! Escape, the backdrop, focus coming back, window commands held while a
//! dialog is open, the wording the user reads, and the card's layout at
//! every width and zoom it can meet (`common/layout.rs`).

mod common;

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use common::layout::{self, Axis, Rect, Role};
use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::domain::dialog;
use explorer_gpui::model::mutations::{Answer, Conflict};
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::dialogs;
use explorer_gpui::ui::modal::{self, Callback};
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, Bounds, Entity, InputEvent as _, Modifiers, Pixels,
    Point, TestAppContext, VisualTestContext, Window, WindowBounds, WindowOptions,
};
use tempfile::TempDir;

struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
}

fn s(p: &Path) -> String {
    common::wire(p)
}

/// root/{alpha/, notes.txt, zeta.md}
fn fixture(cx: &mut TestAppContext) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    fs::create_dir(root.join("alpha")).unwrap();
    fs::write(root.join("notes.txt"), "notes").unwrap();
    fs::write(root.join("zeta.md"), "# zeta").unwrap();
    let start = s(&root);
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(ManualWatcher::default());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        ui::init(state, cx);
        cx.set_reduce_motion(true);
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(px(1200.), px(800.)),
            })),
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
    };
    settle(cx, &fx);
    fx
}

fn settle(cx: &mut TestAppContext, fx: &Fixture) {
    common::settle(cx, fx.handle, 3);
}

fn with_window<R>(
    cx: &mut TestAppContext,
    fx: &Fixture,
    f: impl FnOnce(&mut Window, &mut gpui_kit::App) -> R,
) -> R {
    cx.update_window(fx.handle, |_, w, cx| f(w, cx)).unwrap()
}

fn keys(cx: &mut TestAppContext, fx: &Fixture, keystrokes: &str) {
    cx.simulate_keystrokes(fx.handle, keystrokes);
    settle(cx, fx);
}

fn is_open(cx: &mut TestAppContext, fx: &Fixture) -> bool {
    with_window(cx, fx, |w, cx| modal::is_open(w, cx))
}

fn shown(cx: &mut TestAppContext, fx: &Fixture, id: &str) -> bool {
    let id = id.to_string();
    with_window(cx, fx, |w, _| w.try_find(id).is_some())
}

/// The texts painted inside an element whose id starts with `scope`, in
/// paint order.
fn texts_in(cx: &mut TestAppContext, fx: &Fixture, scope: &str) -> Vec<String> {
    let scope = scope.to_string();
    with_window(cx, fx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.visible() && t.path().iter().any(|p| p.to_string().starts_with(&scope)))
            .map(|t| t.text().to_string())
            .collect()
    })
}

/// A callback that counts its runs.
fn counter() -> (Rc<RefCell<usize>>, Callback) {
    let n = Rc::new(RefCell::new(0));
    let m = n.clone();
    (n, Rc::new(move |_, _| *m.borrow_mut() += 1))
}

/// Opens the delete dialog for `entries` with a counting confirm.
fn open_delete(
    cx: &mut TestAppContext,
    fx: &Fixture,
    entries: &[(String, bool)],
    permanent: bool,
) -> Rc<RefCell<usize>> {
    let (n, confirm) = counter();
    let content = dialog::delete_dialog(entries, permanent, false);
    with_window(cx, fx, |w, cx| {
        modal::open(dialogs::delete_dialog(content, confirm), w, cx)
    });
    settle(cx, fx);
    n
}

fn file(name: &str) -> Vec<(String, bool)> {
    vec![(format!("/tmp/{name}"), false)]
}

fn press_at(cx: &mut TestAppContext, fx: &Fixture, at: Point<Pixels>) {
    with_window(cx, fx, |w, cx| {
        for event in [
            gpui_kit::MouseDownEvent {
                button: gpui_kit::MouseButton::Left,
                position: at,
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            }
            .to_platform_input(),
            gpui_kit::MouseUpEvent {
                button: gpui_kit::MouseButton::Left,
                position: at,
                modifiers: Modifiers::default(),
                click_count: 1,
            }
            .to_platform_input(),
        ] {
            w.dispatch_event(event, cx);
        }
    });
    settle(cx, fx);
}

/// DLG-10 (`modal.css`: `.btn.danger:active:not(:disabled) { background:
/// #8a1610; transform: scale(0.98) }`): while Delete is held its pressed
/// fill draws 1px in from its box, and its edge shows the card; released,
/// the whole box takes the fill again. Cancel (`.secondary`) keeps its box.
#[gpui_kit::test]
fn a_pressed_dialog_button_shrinks_to_98_percent(cx: &mut TestAppContext) {
    use common::paint::{painted_quads, same, top_paint, Paint};
    let fx = fixture(cx);
    open_delete(cx, &fx, &file("a.txt"), false);
    let ok = with_window(cx, &fx, |w, _| w.find("confirm-ok").bounds());
    let paint = |cx: &mut TestAppContext, x: Pixels, y: Pixels| {
        let (quads, scale) = painted_quads(cx, fx.handle);
        match top_paint(&quads, scale, gpui_kit::point(f32::from(x), f32::from(y))) {
            Some(Paint::Solid(c)) => c,
            other => panic!("{other:?} at {x:?},{y:?}"),
        }
    };
    let (edge, mid) = (ok.left() + px(0.5), ok.center().y);
    let rest = paint(cx, edge, mid);
    let rest_mid = paint(cx, ok.center().x, mid);
    assert!(same(rest, rest_mid), "at rest the fill reaches the edge");
    with_window(cx, &fx, |w, cx| {
        w.dispatch_event(
            gpui_kit::MouseDownEvent {
                button: gpui_kit::MouseButton::Left,
                position: ok.center(),
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            }
            .to_platform_input(),
            cx,
        );
        w.render_frame(cx);
    });
    let pressed = ui::theme::hsla(explorer_gpui::domain::theme::Rgba::hex(0x8a1610));
    let got = paint(cx, ok.center().x, mid);
    assert!(
        same(got, pressed),
        "the pressed fill: {:?} vs {:?}, rest {:?}",
        got.to_rgb(),
        pressed.to_rgb(),
        rest.to_rgb()
    );
    assert!(same(paint(cx, ok.left() + px(1.5), mid), pressed), "1px in");
    assert!(
        !same(paint(cx, edge, mid), pressed),
        "the edge shows the card"
    );
    assert!(!same(paint(cx, edge, mid), rest), "and not the rest fill");
    let face = with_window(cx, &fx, |w, _| {
        w.within("confirm-ok").find("button-press-face").bounds()
    });
    assert_eq!(
        face.size.width,
        ok.size.width - px(2.),
        "{face:?} in {ok:?}"
    );
    assert_eq!(face.center(), ok.center());
}

/// `DeleteDialog.svelte`: the dialog itself takes focus, so Enter
/// confirms; once Tab has moved focus to Cancel, Enter presses Cancel
/// ("unless a button has focus"). Shift+Tab from the dialog reaches Delete,
/// whose Enter confirms.
#[gpui_kit::test]
fn enter_confirms_the_delete_dialog_unless_a_button_has_focus(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let ran = open_delete(cx, &fx, &file("a.txt"), false);
    assert!(is_open(cx, &fx));
    keys(cx, &fx, "enter");
    assert_eq!(*ran.borrow(), 1, "Enter on the dialog confirms");
    assert!(!is_open(cx, &fx), "and closes it");

    let ran = open_delete(cx, &fx, &file("a.txt"), false);
    keys(cx, &fx, "tab enter");
    assert_eq!(*ran.borrow(), 0, "Enter on the focused Cancel cancels");
    assert!(!is_open(cx, &fx));

    let ran = open_delete(cx, &fx, &file("a.txt"), false);
    keys(cx, &fx, "tab tab enter");
    assert_eq!(*ran.borrow(), 1, "Tab wraps inside: Cancel, Delete");

    let ran = open_delete(cx, &fx, &file("a.txt"), false);
    keys(cx, &fx, "tab tab tab space");
    assert_eq!(
        *ran.borrow(),
        0,
        "the trap wraps back to Cancel; Space presses it"
    );
    assert!(!is_open(cx, &fx));

    let ran = open_delete(cx, &fx, &file("a.txt"), false);
    keys(cx, &fx, "tab shift-tab enter");
    assert_eq!(
        *ran.borrow(),
        1,
        "Shift+Tab from Cancel wraps back to Delete, not out of the dialog"
    );

    // RN-8 (`modal-focus-trap.spec.ts`): from the dialog itself, Shift+Tab
    // wraps to its last control, and an odd number of Tabs lands on Cancel.
    let ran = open_delete(cx, &fx, &file("a.txt"), false);
    keys(cx, &fx, "shift-tab enter");
    assert_eq!(*ran.borrow(), 1, "Shift+Tab from the dialog reaches Delete");
    let ran = open_delete(cx, &fx, &file("a.txt"), false);
    keys(cx, &fx, "tab tab tab tab tab");
    assert!(is_open(cx, &fx), "five Tabs stay inside");
    keys(cx, &fx, "enter");
    assert_eq!(*ran.borrow(), 0, "and land on Cancel");
}

/// Escape and a press on the backdrop dismiss the delete dialog without
/// deleting; a press on the card does not; focus returns to the file list
/// it came from.
#[gpui_kit::test]
fn escape_and_the_backdrop_dismiss_and_focus_returns(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    with_window(cx, &fx, |w, cx| pane.update(cx, |p, cx| p.focus(w, cx)));
    settle(cx, &fx);
    let ran = open_delete(cx, &fx, &file("a.txt"), false);
    assert!(
        !with_window(cx, &fx, |w, cx| pane.read(cx).holds_focus(w, cx)),
        "the dialog has the keyboard"
    );
    keys(cx, &fx, "escape");
    assert!(!is_open(cx, &fx), "Escape closes");
    assert_eq!(*ran.borrow(), 0, "without deleting");
    assert!(
        with_window(cx, &fx, |w, cx| pane.read(cx).holds_focus(w, cx)),
        "focus is back on the list"
    );

    let ran = open_delete(cx, &fx, &file("a.txt"), false);
    let card = with_window(cx, &fx, |w, _| w.find("delete-dialog").bounds());
    press_at(cx, &fx, card.center());
    assert!(is_open(cx, &fx), "a press on the card keeps it");
    press_at(cx, &fx, Point::new(px(5.), px(5.)));
    assert!(!is_open(cx, &fx), "a press on the backdrop closes");
    assert_eq!(*ran.borrow(), 0);
}

/// An open dialog owns the keyboard: window commands (the palette's key)
/// do not run under it (`admitsCommandDestination`), and the list's own
/// keys do not reach the list.
#[gpui_kit::test]
fn window_commands_wait_while_a_dialog_is_open(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open_delete(cx, &fx, &file("a.txt"), false);
    cx.dispatch_action(fx.handle, Run::keys(CommandId::CommandPalette));
    settle(cx, &fx);
    assert!(
        fx.ws.read_with(cx, |ws, _| ws.picker().is_none()),
        "no palette over the dialog"
    );
    assert!(is_open(cx, &fx));
}

/// The real flow: Delete on a selected file asks first, in the WebView's
/// words, with the name in the message and no close button.
#[gpui_kit::test]
fn the_delete_key_asks_in_the_webviews_words(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let notes = fx.root.join("notes.txt");
    let id = format!("entry-{}", s(&notes));
    with_window(cx, &fx, |w, cx| w.click(id, cx));
    settle(cx, &fx);
    keys(cx, &fx, "delete");
    assert!(is_open(cx, &fx));
    assert_eq!(
        texts_in(cx, &fx, "delete-dialog"),
        [
            "Delete file?",
            "notes.txt will be moved to the Recycle Bin.",
            "Cancel",
            "Delete"
        ]
    );
    keys(cx, &fx, "escape");
    keys(cx, &fx, "shift-delete");
    assert_eq!(
        texts_in(cx, &fx, "delete-dialog")[..2],
        [
            "Permanently delete file?",
            "notes.txt will be permanently deleted. This cannot be undone."
        ]
    );
    keys(cx, &fx, "escape");
    assert!(notes.exists());
}

/// Several items: the count in the title and the Delete button, five
/// names listed, "and N more..." for the rest, and the folder note.
#[gpui_kit::test]
fn a_multiple_delete_counts_and_lists_its_items(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let entries: Vec<(String, bool)> = (1..=8)
        .map(|i| (format!("/tmp/item-{i}"), i == 3))
        .collect();
    open_delete(cx, &fx, &entries, false);
    let texts = texts_in(cx, &fx, "delete-dialog");
    assert_eq!(texts[0], "Delete 8 items?");
    assert_eq!(texts[1], "These 8 items will be moved to the Recycle Bin.");
    assert_eq!(texts[2], "Folders and all their contents are included.");
    assert_eq!(
        texts_in(cx, &fx, "modal-entries"),
        [
            "item-1",
            "item-2",
            "item-3",
            "item-4",
            "item-5",
            "and 3 more..."
        ]
    );
    assert_eq!(texts.last().unwrap(), "Delete (8)");
}

fn conflict(remaining: usize) -> Conflict {
    Conflict {
        file_name: "report.pdf".into(),
        source_path: "/src/report.pdf".into(),
        remaining,
        source_size: 2048,
        source_modified: String::new(),
        dest_size: 10,
        dest_modified: String::new(),
    }
}

fn open_conflict(
    cx: &mut TestAppContext,
    fx: &Fixture,
    remaining: usize,
) -> Rc<RefCell<Vec<Answer>>> {
    let answers: Rc<RefCell<Vec<Answer>>> = Rc::default();
    let log = answers.clone();
    let spec = dialogs::conflict_dialog(
        &conflict(remaining),
        0,
        Rc::new(move |a| log.borrow_mut().push(a)),
    );
    with_window(cx, fx, |w, cx| modal::open(spec, w, cx));
    settle(cx, fx);
    answers
}

/// `ConflictDialog.svelte`: Cancel is focused at open (the safe default),
/// so Enter cancels; Escape cancels; the backdrop does not close it
/// (`closeOnBackdrop={false}`); a button answers with its choice.
#[gpui_kit::test]
fn the_conflict_prompt_defaults_to_cancel(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let answers = open_conflict(cx, &fx, 0);
    keys(cx, &fx, "enter");
    assert_eq!(*answers.borrow(), [Answer::Cancel]);
    assert!(!is_open(cx, &fx));

    let answers = open_conflict(cx, &fx, 0);
    press_at(cx, &fx, Point::new(px(5.), px(5.)));
    assert!(is_open(cx, &fx), "the backdrop does not close it");
    keys(cx, &fx, "escape");
    assert_eq!(*answers.borrow(), [Answer::Cancel]);

    let answers = open_conflict(cx, &fx, 0);
    with_window(cx, &fx, |w, cx| w.click("conflict-replace", cx));
    settle(cx, &fx);
    assert_eq!(*answers.borrow(), [Answer::Replace { all: false }]);
}

/// The "All" pair shows as soon as another item follows this one, and
/// counts this one too (`remaining + 1`); with nothing after it, none.
#[gpui_kit::test]
fn the_conflict_prompt_offers_all_when_another_item_follows(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open_conflict(cx, &fx, 0);
    assert!(!shown(cx, &fx, "conflict-replace-all"));
    keys(cx, &fx, "escape");

    let answers = open_conflict(cx, &fx, 1);
    let texts = texts_in(cx, &fx, "modal-actions");
    assert_eq!(
        texts,
        [
            "Replace",
            "Skip",
            "Replace All (2)",
            "Skip All (2)",
            "Cancel"
        ]
    );
    assert_eq!(
        texts_in(cx, &fx, "conflict-dialog")[..2],
        [
            "File already exists",
            "report.pdf already exists in this folder."
        ]
    );
    let facts = texts_in(cx, &fx, "modal-facts");
    for side in ["Source", "2 KB", "Existing", "10 bytes"] {
        assert!(
            facts.iter().any(|t| t.contains(side)),
            "the comparison names {side}: {facts:?}"
        );
    }
    with_window(cx, &fx, |w, cx| w.click("conflict-skip-all", cx));
    settle(cx, &fx);
    assert_eq!(*answers.borrow(), [Answer::Skip { all: true }]);
}

/// PIX-2(r): the platform's conflict times are the listing's local
/// `%Y-%m-%dT%H:%M:%S` (`explorer-platform` `files::format_time`, no
/// offset), which the WebView's `formatDate` reads as local time: its
/// dialog-conflict capture shows "3w" beside each size; the shell showed
/// no age.
#[gpui_kit::test]
fn the_conflict_prompt_shows_each_sides_age_from_the_listing_time(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let now = chrono::Local::now();
    let then = (now - chrono::Duration::days(22))
        .format("%Y-%m-%dT%H:%M:%S")
        .to_string();
    let spec = dialogs::conflict_dialog(
        &Conflict {
            source_modified: then.clone(),
            dest_modified: then,
            ..conflict(0)
        },
        now.timestamp_millis(),
        Rc::new(|_| {}),
    );
    with_window(cx, &fx, |w, cx| modal::open(spec, w, cx));
    settle(cx, &fx);
    let facts = texts_in(cx, &fx, "modal-facts");
    assert_eq!(
        facts.iter().filter(|t| t.contains("3w")).count(),
        2,
        "both sides' age: {facts:?}"
    );
}

/// PIX-2(r): `.conflict-actions` wraps with `gap: 8px` and breaks rows
/// with a 0-height `width: 100%` `.separator`, a flex line of its own, so
/// a row of buttons starts 16px under the one above (the WebView's Cancel
/// sat 6px lower than the shell's, its dialog 6px taller).
#[gpui_kit::test]
fn the_conflict_prompts_button_rows_are_16px_apart(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    for (remaining, pairs) in [
        (0, vec![("conflict-replace", "conflict-cancel")]),
        (
            1,
            vec![
                ("conflict-replace", "conflict-replace-all"),
                ("conflict-replace-all", "conflict-cancel"),
            ],
        ),
    ] {
        open_conflict(cx, &fx, remaining);
        for (above, below) in pairs {
            let (a, b) = with_window(cx, &fx, |w, _| {
                (w.find(above).bounds(), w.find(below).bounds())
            });
            assert!(
                (f32::from(b.top() - a.bottom()) - 16.).abs() <= 0.5,
                "{remaining}: {below} 16px under {above}: {a:?} {b:?}"
            );
        }
        keys(cx, &fx, "escape");
    }
}

/// A confirmation over another (a refused trash re-asking while one is
/// open): only the top one is drawn and takes keys; closing it brings the
/// one under back with the keyboard.
#[gpui_kit::test]
fn stacked_confirmations_answer_top_first(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let first = open_delete(cx, &fx, &file("one.txt"), false);
    let second = open_delete(cx, &fx, &file("two.txt"), true);
    assert_eq!(
        texts_in(cx, &fx, "delete-dialog")[0],
        "Permanently delete file?"
    );
    keys(cx, &fx, "escape");
    assert!(is_open(cx, &fx), "the first is still open");
    assert_eq!(texts_in(cx, &fx, "delete-dialog")[0], "Delete file?");
    keys(cx, &fx, "enter");
    assert_eq!((*first.borrow(), *second.borrow()), (1, 0));
    assert!(!is_open(cx, &fx));
}

/// The dialog as a layout surface: the card inside the window, its parts
/// inside the card, its texts inside their parts, buttons apart.
fn dialog_surface(window: &Window, card: &str) -> layout::Surface {
    let vp = window.viewport_size();
    let content = Rect::new(0., 0., f32::from(vp.width), f32::from(vp.height));
    layout::collect(window, "dialog", &[card], content, Axis::Y, |id| {
        if id == card
            || id == "modal-body"
            || id == "modal-actions"
            || id.starts_with("modal-entries")
        {
            Some(Role::Container)
        } else if id.starts_with("modal-")
            || id.starts_with("confirm-")
            || id.starts_with("conflict-")
        {
            Some(Role::Item)
        } else {
            None
        }
    })
}

/// Every confirmation keeps its card in the window and its text in the
/// card at 360-1920px and 50-150% zoom, with a long unbroken file name and
/// a 200-character one (`word-break: break-all`): the name wraps inside
/// the card instead of running out of it.
#[gpui_kit::test]
fn dialogs_keep_long_names_inside_the_card_at_every_width_and_zoom(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let unbroken = "starry-sky-desert-rocks-3840x2160.png".to_string();
    let long: String = "a".repeat(196) + ".txt";
    let mut many: Vec<(String, bool)> = vec![
        (format!("/tmp/{unbroken}"), false),
        (format!("/tmp/{long}"), false),
    ];
    many.extend((0..6).map(|i| (format!("/tmp/f{i}"), i == 0)));
    for zoom in [50u32, 100, 150] {
        cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom as f64));
        for width in [360.0f32, 480., 900., 1920.] {
            VisualTestContext::from_window(fx.handle, cx)
                .simulate_resize(size(px(width), px(900.)));
            settle(cx, &fx);
            for name in ["unbroken", "long", "many", "conflict"] {
                match name {
                    "unbroken" => drop(open_delete(cx, &fx, &file(&unbroken), true)),
                    "long" => drop(open_delete(cx, &fx, &file(&long), false)),
                    "many" => drop(open_delete(cx, &fx, &many, false)),
                    _ => drop(open_conflict(cx, &fx, 3)),
                }
                let card = if name == "conflict" {
                    "conflict-dialog"
                } else {
                    "delete-dialog"
                };
                let context = format!("{name} at {width}px, zoom {zoom}%");
                let (surface, card_box, message) = with_window(cx, &fx, |w, _| {
                    (
                        dialog_surface(w, card),
                        Rect::of(w.find(card).bounds()),
                        Rect::of(w.find(("modal-message", 0usize)).bounds()),
                    )
                });
                layout::assert_clean(&surface, &context);
                assert!(
                    card_box.x0 >= -0.5 && card_box.x1 <= width + 0.5,
                    "{context}: card {card_box:?} in the window"
                );
                if name == "long" {
                    // 200 characters cannot sit on one line of a card at
                    // most 420 wide: the name wrapped.
                    let line = 14. * 1.5 * zoom as f32 / 100.;
                    assert!(
                        message.height() > line * 1.5,
                        "{context}: the long name wraps ({message:?})"
                    );
                }
                keys(cx, &fx, "escape");
                assert!(!is_open(cx, &fx), "{context}: closed");
            }
        }
    }
}

fn mouse(cx: &mut TestAppContext, fx: &Fixture, down: Point<Pixels>, up: Point<Pixels>) {
    with_window(cx, fx, |w, cx| {
        w.dispatch_event(
            gpui_kit::MouseDownEvent {
                button: gpui_kit::MouseButton::Left,
                position: down,
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            }
            .to_platform_input(),
            cx,
        );
        w.dispatch_event(
            gpui_kit::MouseMoveEvent {
                position: up,
                pressed_button: Some(gpui_kit::MouseButton::Left),
                modifiers: Modifiers::default(),
            }
            .to_platform_input(),
            cx,
        );
        w.dispatch_event(
            gpui_kit::MouseUpEvent {
                button: gpui_kit::MouseButton::Left,
                position: up,
                modifiers: Modifiers::default(),
                click_count: 1,
            }
            .to_platform_input(),
            cx,
        );
    });
    settle(cx, fx);
}

fn palette_opens(cx: &mut TestAppContext, fx: &Fixture) -> bool {
    keys(cx, fx, "ctrl-shift-p");
    fx.ws.read_with(cx, |ws, _| ws.picker().is_some())
}

/// A focus handle the test owns, focused in the window: an opener the
/// test can drop (a context menu that closed meanwhile).
fn focus_opener(cx: &mut TestAppContext, fx: &Fixture) -> gpui_kit::FocusHandle {
    let h = with_window(cx, fx, |w, cx| {
        let h = cx.focus_handle();
        w.focus(&h, cx);
        h
    });
    settle(cx, fx);
    h
}

/// `Modal.svelte`'s overlay covers the window: a press on it never reaches
/// a context menu under it. And when the surface that had focus at open is
/// gone by the time the dialog closes, focus does not fall to nothing
/// (where no window binding runs) but to the active pane, so the palette's
/// key still works.
#[gpui_kit::test]
fn the_backdrop_covers_a_menu_and_a_gone_opener_falls_back_to_the_pane(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    with_window(cx, &fx, |w, cx| pane.update(cx, |p, cx| p.focus(w, cx)));
    settle(cx, &fx);
    let id = format!("entry-{}", s(&fx.root.join("notes.txt")));
    with_window(cx, &fx, |w, cx| w.right_click(id, cx));
    settle(cx, &fx);
    assert!(shown(cx, &fx, "popup-menu"), "the context menu opened");
    let answers = open_conflict(cx, &fx, 0);
    press_at(cx, &fx, Point::new(px(5.), px(5.)));
    assert!(
        shown(cx, &fx, "popup-menu"),
        "a press on the backdrop does not reach the menu under it"
    );
    keys(cx, &fx, "escape");
    assert_eq!(*answers.borrow(), [Answer::Cancel]);
    assert!(
        with_window(cx, &fx, |w, cx| w.focused(cx).is_some()),
        "focus came back somewhere"
    );

    let opener = focus_opener(cx, &fx);
    let ran = open_delete(cx, &fx, &file("a.txt"), false);
    drop(opener);
    settle(cx, &fx);
    keys(cx, &fx, "escape");
    assert_eq!(*ran.borrow(), 0);
    assert!(!is_open(cx, &fx));
    assert!(
        with_window(cx, &fx, |w, cx| pane.read(cx).holds_focus(w, cx)),
        "the opener is gone: focus falls back to the active pane"
    );
    assert!(palette_opens(cx, &fx), "window bindings still run");
}

/// A lower confirmation closed while another sits above it (its transfer
/// was cancelled): the one above was opened from it, so it inherits where
/// focus goes back to.
#[gpui_kit::test]
fn closing_a_lower_confirmation_hands_its_opener_up(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let opener = focus_opener(cx, &fx);
    let spec = dialogs::conflict_dialog(&conflict(0), 0, Rc::new(|_| {}));
    let lower = with_window(cx, &fx, |w, cx| modal::open(spec, w, cx));
    settle(cx, &fx);
    open_delete(cx, &fx, &file("a.txt"), false);
    with_window(cx, &fx, |w, cx| modal::close(lower, w, cx));
    settle(cx, &fx);
    assert!(is_open(cx, &fx), "the top one stays");
    keys(cx, &fx, "escape");
    assert!(!is_open(cx, &fx));
    assert!(
        with_window(cx, &fx, |w, _| opener.is_focused(w)),
        "focus returns to where the lower one was opened from"
    );
}

/// `Modal.svelte` dismisses on a click whose press and release are both on
/// the backdrop: a drag from the backdrop onto the card, or from the card
/// onto the backdrop, keeps the dialog.
#[gpui_kit::test]
fn a_drag_between_backdrop_and_card_does_not_dismiss(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let ran = open_delete(cx, &fx, &file("a.txt"), false);
    let card = with_window(cx, &fx, |w, _| w.find("delete-dialog").bounds());
    let corner = Point::new(px(5.), px(5.));
    mouse(cx, &fx, corner, card.center());
    assert!(is_open(cx, &fx), "backdrop to card keeps it");
    mouse(cx, &fx, card.center(), corner);
    assert!(is_open(cx, &fx), "card to backdrop keeps it");
    mouse(cx, &fx, corner, corner);
    assert!(!is_open(cx, &fx), "a click on the backdrop closes");
    assert_eq!(*ran.borrow(), 0);
}

fn named_conflict(name: &str) -> Conflict {
    Conflict {
        file_name: name.into(),
        source_path: format!("/src/{name}"),
        ..conflict(0)
    }
}

/// `conflict-resolver.svelte.ts` queues prompts first in, first out: the
/// first is shown, the next once it is answered.
#[gpui_kit::test]
fn concurrent_conflict_prompts_answer_in_arrival_order(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let (tx1, mut rx1) = futures::channel::oneshot::channel();
    let (tx2, mut rx2) = futures::channel::oneshot::channel();
    with_window(cx, &fx, |w, cx| {
        dialogs::ask_conflict(&named_conflict("first.pdf"), tx1, w, cx);
        dialogs::ask_conflict(&named_conflict("second.pdf"), tx2, w, cx);
    });
    settle(cx, &fx);
    assert_eq!(
        texts_in(cx, &fx, "conflict-dialog")[1],
        "first.pdf already exists in this folder."
    );
    with_window(cx, &fx, |w, cx| w.click("conflict-skip", cx));
    settle(cx, &fx);
    assert_eq!(rx1.try_recv().unwrap(), Some(Answer::Skip { all: false }));
    assert_eq!(
        texts_in(cx, &fx, "conflict-dialog")[1],
        "second.pdf already exists in this folder."
    );
    keys(cx, &fx, "tab enter");
    assert!(!is_open(cx, &fx));
    assert!(rx2.try_recv().unwrap().is_some(), "the second was answered");
}

/// `focusOwnedSurface`: focus moved out of an open dialog by other code
/// comes back to it, so Escape and Enter still reach it.
#[gpui_kit::test]
fn focus_moved_out_of_a_dialog_comes_back(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    // Focus and blur reach their listeners only in an active window.
    with_window(cx, &fx, |w, _| w.activate_window());
    let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    let ran = open_delete(cx, &fx, &file("a.txt"), false);
    with_window(cx, &fx, |w, cx| pane.update(cx, |p, cx| p.focus(w, cx)));
    settle(cx, &fx);
    keys(cx, &fx, "escape");
    assert!(!is_open(cx, &fx), "Escape still dismisses");
    assert_eq!(*ran.borrow(), 0);

    let ran = open_delete(cx, &fx, &file("a.txt"), false);
    with_window(cx, &fx, |w, cx| w.blur(cx));
    settle(cx, &fx);
    keys(cx, &fx, "enter");
    assert_eq!(*ran.borrow(), 1, "Enter still confirms");

    // Moved while the window was in the background: taken back when it
    // comes to the front.
    let ran = open_delete(cx, &fx, &file("a.txt"), false);
    VisualTestContext::from_window(fx.handle, cx).deactivate_window();
    settle(cx, &fx);
    with_window(cx, &fx, |w, cx| pane.update(cx, |p, cx| p.focus(w, cx)));
    settle(cx, &fx);
    with_window(cx, &fx, |w, _| w.activate_window());
    settle(cx, &fx);
    keys(cx, &fx, "escape");
    assert!(!is_open(cx, &fx), "Escape dismisses after coming back");
    assert_eq!(*ran.borrow(), 0);
}

/// The card `id`'s box in this frame and the clip its card quads paint in
/// (window pixels; `None`: nothing of it is painted), and whether the
/// window-wide backdrop is painted whole and unclipped.
fn card_frame(
    cx: &mut TestAppContext,
    fx: &Fixture,
    id: &'static str,
) -> (Bounds<Pixels>, Option<Bounds<f32>>, bool) {
    with_window(cx, fx, |w, cx| {
        w.render_frame(cx);
        let card = w.find(id).bounds();
        let scale = w.scale_factor();
        let viewport = w.viewport_size();
        let to = |b: Bounds<gpui_kit::ScaledPixels>| {
            Bounds::new(
                gpui_kit::point(b.origin.x.0 / scale, b.origin.y.0 / scale),
                size(b.size.width.0 / scale, b.size.height.0 / scale),
            )
        };
        let near = |a: f32, b: Pixels| (a - f32::from(b)).abs() < 0.5;
        let quads = w.painted_quads();
        // GPUI paints a rounded box as pieces of one quad, each masked to
        // its part: the card's clip is their union.
        let clip = quads
            .iter()
            .filter(|q| {
                let b = to(q.bounds);
                near(b.origin.x, card.origin.x)
                    && near(b.origin.y, card.origin.y)
                    && near(b.size.width, card.size.width)
                    && near(b.size.height, card.size.height)
            })
            .map(|q| to(q.content_mask.bounds))
            .reduce(|a, b| a.union(&b));
        let dim = ui::theme::modal_backdrop(ui::theme::Tokens::get(cx).t.dark);
        let backdrop = quads.iter().any(|q| {
            let (b, m) = (to(q.bounds), to(q.content_mask.bounds));
            q.background
                .as_solid()
                .is_some_and(|c| common::paint::same(c, dim))
                && near(b.size.width, viewport.width)
                && near(b.size.height, viewport.height)
                && near(m.size.height, viewport.height)
        });
        (card, clip, backdrop)
    })
}

/// RN-10 (`modal-opening.spec.ts`; `modal.css`'s `modal-card-in`): the
/// overlay is there, dimmed, from the dialog's first frame, while its card
/// opens downward from its top edge and drops 6px into place: 250ms for a
/// `.modal-card` (the delete confirmation), 150ms for `.settings-dialog`.
/// A card with no entrance (the conflict prompt) and every card under
/// reduced motion is whole at once.
#[gpui_kit::test]
fn a_dialog_card_reveals_downward_over_a_backdrop_there_at_once(cx: &mut TestAppContext) {
    use std::time::Duration;
    let fx = fixture(cx);
    type Open<'a> = &'a dyn Fn(&mut TestAppContext);
    let cases: [(&str, Duration, Open); 2] = [
        ("delete-dialog", Duration::from_millis(250), &|cx| {
            open_delete(cx, &fx, &file("a.txt"), false);
        }),
        ("settings", Duration::from_millis(150), &|cx| {
            keys(cx, &fx, "ctrl-,")
        }),
    ];
    for (id, duration, open) in cases {
        cx.update(|cx| cx.set_reduce_motion(true));
        open(cx);
        let (settled, clip, _) = card_frame(cx, &fx, id);
        let whole = clip.unwrap_or_else(|| panic!("{id}: reduced motion paints it at once"));
        keys(cx, &fx, "escape");
        assert!(!is_open(cx, &fx), "{id} closed");

        cx.update(|cx| cx.set_reduce_motion(false));
        open(cx);
        let (start, clip, backdrop) = card_frame(cx, &fx, id);
        assert!(backdrop, "{id}: the overlay is whole in the first frame");
        assert_eq!(
            start.top(),
            settled.top() - px(6.),
            "{id}: it starts 6px up"
        );
        assert_eq!(
            clip, None,
            "{id}: nothing of the card shows in its first frame"
        );
        cx.executor().advance_clock(duration / 25);
        let (mid, clip, backdrop) = card_frame(cx, &fx, id);
        assert!(backdrop, "{id}: the overlay stays whole");
        let clip = clip.unwrap_or_else(|| panic!("{id}: part of the card shows"));
        assert!(
            mid.top() > start.top() && mid.top() < settled.top(),
            "{id}: dropping, {mid:?}"
        );
        assert!(
            clip.top() <= f32::from(mid.top()) + 0.5
                && clip.bottom() > f32::from(mid.top()) + 1.
                && clip.bottom() < f32::from(mid.bottom()) - 1.,
            "{id}: the top of {mid:?} shows: {clip:?}"
        );
        cx.executor().advance_clock(duration);
        let (end, clip, _) = card_frame(cx, &fx, id);
        assert_eq!(end, settled, "{id}: in place");
        assert_eq!(clip, Some(whole), "{id}: the whole card shows");
        keys(cx, &fx, "escape");
    }
    // `ConflictDialog.svelte` has no entrance.
    open_conflict(cx, &fx, 0);
    let (_, clip, backdrop) = card_frame(cx, &fx, "conflict-dialog");
    assert!(
        backdrop && clip.is_some(),
        "the conflict prompt is whole at once"
    );
}

/// PS-15 (`Modal.svelte`'s `.modal-overlay { backdrop-filter: blur(4px) }`):
/// an overlay dialog blurs what is under its backdrop, with 4px of standard
/// deviation (scaled by zoom), over the whole window. The blur is drawn over
/// the content and the dim, and before the card, which stays sharp.
#[gpui_kit::test]
fn an_overlay_dialog_blurs_the_window_under_its_card(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let frame = |cx: &mut TestAppContext| {
        with_window(cx, &fx, |w, cx| {
            w.render_frame(cx);
            (
                w.painted_backdrop_blurs(),
                w.painted_quads(),
                w.scale_factor(),
                w.viewport_size(),
            )
        })
    };
    assert!(
        frame(cx).0.is_empty(),
        "nothing is blurred without a dialog"
    );

    for zoom in [100u32, 150] {
        cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom as f64));
        for (id, open) in [
            (
                "delete-dialog",
                &(|cx: &mut TestAppContext| {
                    open_delete(cx, &fx, &file("a.txt"), false);
                }) as &dyn Fn(&mut TestAppContext),
            ),
            ("settings", &|cx| keys(cx, &fx, "ctrl-,")),
        ] {
            open(cx);
            let card = with_window(cx, &fx, |w, _| w.find(id).bounds());
            let (blurs, quads, scale, viewport) = frame(cx);
            let context = format!("{id} at {zoom}%");
            let [blur] = blurs.as_slice() else {
                panic!("{context}: one blur, got {}", blurs.len());
            };
            let expected = 4.0 * scale * zoom as f32 / 100.0;
            assert!(
                (blur.sigma.0 - expected).abs() < 0.01,
                "{context}: 4px at the zoom: {} != {expected}",
                blur.sigma.0
            );
            assert_eq!(
                (blur.bounds.size.width.0, blur.bounds.size.height.0),
                (
                    f32::from(viewport.width) * scale,
                    f32::from(viewport.height) * scale
                ),
                "{context}: the whole window"
            );
            let near = |a: f32, b: Pixels| (a / scale - f32::from(b)).abs() < 0.5;
            let card_quad = quads
                .iter()
                .find(|q| {
                    near(q.bounds.origin.x.0, card.origin.x)
                        && near(q.bounds.origin.y.0, card.origin.y)
                        && near(q.bounds.size.width.0, card.size.width)
                })
                .unwrap_or_else(|| panic!("{context}: the card is painted"));
            let dim = ui::theme::modal_backdrop(cx.update(|cx| ui::theme::Tokens::get(cx).t.dark));
            let dim_quad = quads
                .iter()
                .find(|q| {
                    q.background
                        .as_solid()
                        .is_some_and(|c| common::paint::same(c, dim))
                        && near(q.bounds.size.width.0, viewport.width)
                })
                .unwrap_or_else(|| panic!("{context}: the dim is painted"));
            assert!(
                blur.order > dim_quad.order && blur.order <= card_quad.order,
                "{context}: dim {} < blur {} <= card {} (a blur draws first in its order)",
                dim_quad.order,
                blur.order,
                card_quad.order
            );
            keys(cx, &fx, "escape");
            assert!(
                frame(cx).0.is_empty(),
                "{context}: closing the dialog drops the blur"
            );
        }
    }
}
