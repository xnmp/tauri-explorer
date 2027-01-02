//! Open with… (#822, `e2e/open-with.spec.ts`, native
//! `e2e-tauri/specs/open-with.spec.ts`): the file menu's chooser lists the
//! platform's installed applications for the file and launches the chosen
//! one. Discovery is real GIO over a private XDG data directory holding a
//! fixture `.desktop` entry; launching goes through a recording seam, so no
//! application is ever started.
#![cfg(target_os = "linux")]

use crate::common;

use common::layout::{self, Axis, Role};

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, Once};

use explorer_gpui::domain::open_with::Application;
use explorer_gpui::model::open_with::Apps;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::app_state::{AppState, BlockingPool};
use explorer_gpui::ui::workspace::{Overlay, WorkspaceView};
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, Bounds, ElementId, Entity, Point, SharedString,
    TestAppContext, WindowBounds, WindowOptions,
};

const FIXTURE_ID: &str = "explorer-test-alternate.desktop";
const FIXTURE_TWIN: &str = "explorer-test-a-twin.desktop";
const FIXTURE_NAME: &str = "Explorer Test Alternate Editor";
const FIXTURE_COMMENT: &str = "Edits nothing at all";

/// GIO reads the XDG directories once per process, so every test in this
/// binary shares one private profile, set before the first GIO call. The
/// system data dirs stay, for the shared MIME database.
fn private_xdg_profile() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let base = tempfile::tempdir().unwrap().keep();
        let apps = base.join("data/applications");
        fs::create_dir_all(&apps).unwrap();
        fs::create_dir_all(base.join("config")).unwrap();
        // Never launched: the launch seam records instead.
        let icons = base.join("data/icons/hicolor/64x64/apps");
        fs::create_dir_all(&icons).unwrap();
        image::RgbaImage::from_pixel(64, 64, image::Rgba([200, 30, 30, 255]))
            .save(icons.join("explorer-test.png"))
            .unwrap();
        fs::write(
            apps.join(FIXTURE_ID),
            format!(
                "[Desktop Entry]\nType=Application\nName={FIXTURE_NAME}\nComment={FIXTURE_COMMENT}\nIcon=explorer-test\nExec=true %f\nMimeType=text/plain;\n"
            ),
        )
        .unwrap();
        // The same program's second entry, as a hand-made one is.
        fs::write(
            apps.join(FIXTURE_TWIN),
            format!("[Desktop Entry]\nType=Application\nName={FIXTURE_NAME}\nExec=true %U\nMimeType=text/plain;\n"),
        )
        .unwrap();
        // GIO finds handlers for a type through the folder's MIME index
        // (what `update-desktop-database` writes), not the entries' keys.
        fs::write(
            apps.join("mimeinfo.cache"),
            format!("[MIME Cache]\ntext/plain={FIXTURE_TWIN};{FIXTURE_ID};\n"),
        )
        .unwrap();
        std::env::set_var("XDG_DATA_HOME", base.join("data"));
        std::env::set_var("XDG_CONFIG_HOME", base.join("config"));
        // Local files only: no GVfs daemon is contacted.
        std::env::set_var("GIO_USE_VFS", "local");
    });
}

type Launches = Arc<Mutex<Vec<(String, String)>>>;

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
    launches: Launches,
}

fn s(p: &Path) -> String {
    common::wire(p)
}

/// root/{notes.txt, docs/}; `launch` answers each recorded launch.
fn fixture(
    cx: &mut TestAppContext,
    launch: Result<(), String>,
    configure: impl FnOnce(&mut AppState),
) -> Fixture {
    private_xdg_profile();
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    fs::write(root.join("notes.txt"), "unchanged").unwrap();
    fs::create_dir(root.join("docs")).unwrap();
    let start = s(&root);
    let launches: Launches = Arc::default();
    cx.executor().allow_parking();
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.blocking = BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(ManualWatcher::default());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        let log = launches.clone();
        state.open_with = Apps {
            list: explorer_gpui::model::open_with::system_catalogue(),
            launch: Arc::new(move |path, id| {
                log.lock().unwrap().push((path, id));
                let answer = launch.clone();
                Box::pin(async move { answer })
            }),
            show_system_dialog: explorer_gpui::model::open_with::system_dialog(),
        };
        configure(&mut state);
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
        launches,
    };
    settle(cx, &fx);
    fx
}

fn settle(cx: &mut TestAppContext, fx: &Fixture) {
    common::settle(cx, fx.handle, 3);
}

/// Runs and draws without waiting on platform work (a catalogue the test
/// itself holds back).
fn pump(cx: &mut TestAppContext, fx: &Fixture) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update_window(fx.handle, |_, w, cx| w.render_frame(cx))
            .unwrap();
    }
}

fn with_window<R>(
    cx: &mut TestAppContext,
    fx: &Fixture,
    f: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App) -> R,
) -> R {
    cx.update_window(fx.handle, |_, w, cx| f(w, cx)).unwrap()
}

fn texts_in(cx: &mut TestAppContext, fx: &Fixture, id: &str) -> Vec<String> {
    let want = ElementId::from(SharedString::from(id.to_string()));
    with_window(cx, fx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.path().contains(&want))
            .map(|t| t.text().to_string())
            .collect()
    })
}

fn chooser_open(cx: &mut TestAppContext, fx: &Fixture) -> bool {
    fx.ws.read_with(cx, |ws, _| {
        matches!(ws.overlay(), Some(Overlay::OpenWith(_)))
    })
}

/// The listed applications, as the chooser holds them.
fn listed(cx: &mut TestAppContext, fx: &Fixture) -> Vec<Application> {
    fx.ws.read_with(cx, |ws, cx| match ws.overlay() {
        Some(Overlay::OpenWith(v)) => v.read(cx).chooser().applications().to_vec(),
        _ => panic!("the chooser is open"),
    })
}

/// Right-clicks `name` and picks "Open with…" (the second item).
fn open_chooser(cx: &mut TestAppContext, fx: &Fixture, name: &str) {
    let id = format!("entry-{}", s(&fx.root.join(name)));
    with_window(cx, fx, |w, cx| w.right_click(id, cx));
    settle(cx, fx);
    with_window(cx, fx, |w, cx| w.within("popup-menu").click(1usize, cx));
}

/// One key, dispatched as a key event (Tab included).
fn press(cx: &mut TestAppContext, fx: &Fixture, key: &str) {
    with_window(cx, fx, |w, cx| w.press(key, cx));
    settle(cx, fx);
}

fn keys(cx: &mut TestAppContext, fx: &Fixture, keystrokes: &str) {
    cx.simulate_keystrokes(fx.handle, keystrokes);
    settle(cx, fx);
}

/// TEXT-O1: the application rows are `<button class="application">`, so the
/// UA stylesheet's `letter-spacing: normal` applies, not the body's.
#[gpui_kit::test]
fn application_rows_have_form_control_tracking(cx: &mut TestAppContext) {
    let fx = fixture(cx, Ok(()), |_| {});
    open_chooser(cx, &fx, "notes.txt");
    settle(cx, &fx);
    let (painted, webkit) = common::form_control_text_widths(cx, fx.handle, |t| t == FIXTURE_NAME);
    assert!(
        (painted - webkit).abs() < 0.01,
        "TEXT-O1 open with rows: {painted} vs WebKit's {webkit}"
    );
}

/// "Open with offers installed applications": the platform's catalogue for
/// the file's content type includes the installed fixture entry, and
/// choosing it hands exactly that desktop ID and the file to the launcher;
/// the chooser then closes. The file is untouched.
#[gpui_kit::test]
fn the_chooser_lists_installed_applications_and_launches_the_chosen_one(cx: &mut TestAppContext) {
    let fx = fixture(cx, Ok(()), |_| {});
    open_chooser(cx, &fx, "notes.txt");
    settle(cx, &fx);
    assert!(chooser_open(cx, &fx));
    assert_eq!(texts_in(cx, &fx, "open-with-file"), ["notes.txt"]);
    let apps = listed(cx, &fx);
    let ix = apps
        .iter()
        .position(|a| a.id == FIXTURE_ID)
        .unwrap_or_else(|| panic!("the installed fixture is offered: {apps:?}"));
    assert!(
        texts_in(cx, &fx, "open-with-apps").contains(&FIXTURE_NAME.to_string()),
        "shown by name"
    );
    assert!(
        fx.launches.lock().unwrap().is_empty(),
        "nothing launched yet"
    );
    // Rows span the list, one under another.
    let (list, rows) = with_window(cx, &fx, |w, _| {
        let list = w.find("open-with-apps").bounds();
        let rows: Vec<_> = (0..apps.len())
            .map(|i| w.find(("open-with-app", i)).bounds())
            .collect();
        (list, rows)
    });
    for pair in rows.windows(2) {
        assert!(pair[1].top() >= pair[0].bottom(), "{pair:?}");
    }
    for row in &rows {
        assert_eq!(
            (row.left(), row.right()),
            (list.left(), list.right()),
            "{row:?} in {list:?}"
        );
    }

    with_window(cx, &fx, |w, cx| w.click(("open-with-app", ix), cx));
    settle(cx, &fx);
    assert_eq!(
        *fx.launches.lock().unwrap(),
        [(s(&fx.root.join("notes.txt")), FIXTURE_ID.to_string())]
    );
    assert!(!chooser_open(cx, &fx), "a successful launch closes it");
    let notes = s(&fx.root.join("notes.txt"));
    assert!(
        cx.read(|cx| AppState::get(cx).open_history.last_opened(&notes))
            .is_some(),
        "the launch is an open (Date opened)"
    );
    assert_eq!(
        fs::read_to_string(fx.root.join("notes.txt")).unwrap(),
        "unchanged"
    );
}

/// #2709: an application shows its own icon and what it says it is, and one
/// with two entries for the same command is listed once, by the fuller one.
#[gpui_kit::test]
fn an_application_is_listed_once_with_its_icon_and_description(cx: &mut TestAppContext) {
    use explorer_gpui::ui::icons::{rasterise, Artwork};
    let fx = fixture(cx, Ok(()), |_| {});
    open_chooser(cx, &fx, "notes.txt");
    settle(cx, &fx);
    let apps: Vec<_> = (listed(cx, &fx).into_iter())
        .filter(|a| a.name == FIXTURE_NAME)
        .collect();
    let [app] = &apps[..] else {
        panic!("listed once: {apps:?}");
    };
    assert_eq!(app.id, FIXTURE_ID);
    assert!(texts_in(cx, &fx, "open-with-apps").contains(&FIXTURE_COMMENT.to_string()));
    let icon = Artwork::Plugin(app.icon.clone().expect("its icon"));
    let drawn = cx.update(|cx| rasterise(&icon, 28, cx)).expect("drawn");
    let pixel = &drawn.as_bytes(0).unwrap()[(14 * 28 + 14) * 4..][..4];
    assert_eq!(pixel, [30, 30, 200, 255], "the icon's red, as BGRA");
}

/// "keyboard chooses the alternate app": Cancel has the keyboard first,
/// Shift+Tab walks back into the applications and Enter launches the one
/// lit. Cancel and Escape launch nothing.
#[gpui_kit::test]
fn the_keyboard_chooses_an_application_and_cancel_launches_nothing(cx: &mut TestAppContext) {
    let fx = fixture(cx, Ok(()), |_| {});
    open_chooser(cx, &fx, "notes.txt");
    settle(cx, &fx);
    with_window(cx, &fx, |w, cx| w.click("open-with-cancel", cx));
    settle(cx, &fx);
    assert!(!chooser_open(cx, &fx), "Cancel closes");
    open_chooser(cx, &fx, "notes.txt");
    settle(cx, &fx);
    keys(cx, &fx, "escape");
    assert!(!chooser_open(cx, &fx), "Escape closes");
    assert!(fx.launches.lock().unwrap().is_empty(), "nothing launched");

    open_chooser(cx, &fx, "notes.txt");
    settle(cx, &fx);
    let apps = listed(cx, &fx);
    let ix = apps.iter().position(|a| a.id == FIXTURE_ID).unwrap();
    // From Cancel, Shift+Tab reaches the last application first.
    for _ in 0..apps.len() - ix {
        press(cx, &fx, "shift-tab");
    }
    press(cx, &fx, "enter");
    assert_eq!(
        *fx.launches.lock().unwrap(),
        [(s(&fx.root.join("notes.txt")), FIXTURE_ID.to_string())]
    );
    assert!(!chooser_open(cx, &fx));
}

/// "open_file_with_application failure is useful and does not report
/// success": the error shows in the chooser, which stays open until Escape.
#[gpui_kit::test]
fn a_failed_launch_shows_its_error_and_keeps_the_chooser(cx: &mut TestAppContext) {
    let fx = fixture(cx, Err("Application test permission denied".into()), |_| {});
    open_chooser(cx, &fx, "notes.txt");
    settle(cx, &fx);
    let ix = listed(cx, &fx)
        .iter()
        .position(|a| a.id == FIXTURE_ID)
        .unwrap();
    with_window(cx, &fx, |w, cx| w.click(("open-with-app", ix), cx));
    settle(cx, &fx);
    assert!(chooser_open(cx, &fx));
    assert_eq!(
        texts_in(cx, &fx, "open-with-error"),
        ["Application test permission denied"]
    );
    keys(cx, &fx, "escape");
    assert!(!chooser_open(cx, &fx));
}

/// Native spec "a deleted selected file returns an error and launches no
/// application": the platform refuses a file that is gone.
#[gpui_kit::test]
fn a_deleted_file_reports_not_found_and_offers_nothing(cx: &mut TestAppContext) {
    let fx = fixture(cx, Ok(()), |_| {});
    let id = format!("entry-{}", s(&fx.root.join("notes.txt")));
    with_window(cx, &fx, |w, cx| w.right_click(id, cx));
    settle(cx, &fx);
    fs::remove_file(fx.root.join("notes.txt")).unwrap();
    with_window(cx, &fx, |w, cx| w.within("popup-menu").click(1usize, cx));
    settle(cx, &fx);
    let error = texts_in(cx, &fx, "open-with-error").join(" ");
    assert!(error.contains("not found"), "{error:?}");
    assert!(listed(cx, &fx).is_empty());
    assert!(fx.launches.lock().unwrap().is_empty());
}

/// L:822: a catalogue that answers after the chooser was cancelled never
/// reopens it, and a launch is never dispatched from it.
#[gpui_kit::test]
fn a_catalogue_answering_after_cancel_reopens_nothing(cx: &mut TestAppContext) {
    let (tx, rx) = futures::channel::oneshot::channel::<Vec<Application>>();
    let rx = Arc::new(Mutex::new(Some(rx)));
    let fx = fixture(cx, Ok(()), move |state| {
        state.open_with.list = Arc::new(move |_| {
            let rx = rx.lock().unwrap().take().expect("asked once");
            Box::pin(async move { rx.await.map_err(|e| e.to_string()) })
        });
    });
    let id = format!("entry-{}", s(&fx.root.join("notes.txt")));
    with_window(cx, &fx, |w, cx| w.right_click(id, cx));
    settle(cx, &fx);
    with_window(cx, &fx, |w, cx| w.within("popup-menu").click(1usize, cx));
    pump(cx, &fx);
    assert!(chooser_open(cx, &fx));
    assert_eq!(
        texts_in(cx, &fx, "open-with-status"),
        ["Finding installed applications\u{2026}"]
    );
    cx.simulate_keystrokes(fx.handle, "escape");
    pump(cx, &fx);
    assert!(!chooser_open(cx, &fx), "cancellable while loading");

    tx.send(vec![Application {
        id: FIXTURE_ID.into(),
        name: FIXTURE_NAME.into(),
        ..Default::default()
    }])
    .unwrap();
    settle(cx, &fx);
    assert!(!chooser_open(cx, &fx), "the late catalogue reopens nothing");
    assert!(texts_in(cx, &fx, "open-with").is_empty());
    assert!(fx.launches.lock().unwrap().is_empty());
}

/// "accepted launch retains input ownership through Escape and a second
/// activation": while the launch runs, Escape, the palette shortcut and a
/// second click change nothing; one launch is dispatched, and the chooser
/// closes when it succeeds.
#[gpui_kit::test]
fn a_running_launch_keeps_the_chooser_and_its_input(cx: &mut TestAppContext) {
    let (tx, rx) = futures::channel::oneshot::channel::<()>();
    let rx = Arc::new(Mutex::new(Some(rx)));
    let launches: Launches = Arc::default();
    let log = launches.clone();
    let fx = fixture(cx, Ok(()), move |state| {
        state.open_with.launch = Arc::new(move |path, id| {
            log.lock().unwrap().push((path, id));
            let rx = rx.lock().unwrap().take();
            Box::pin(async move {
                match rx {
                    Some(rx) => rx.await.map_err(|e| e.to_string()),
                    None => Ok(()),
                }
            })
        });
    });
    open_chooser(cx, &fx, "notes.txt");
    settle(cx, &fx);
    let ix = listed(cx, &fx)
        .iter()
        .position(|a| a.id == FIXTURE_ID)
        .unwrap();
    with_window(cx, &fx, |w, cx| w.click(("open-with-app", ix), cx));
    pump(cx, &fx);
    assert_eq!(
        texts_in(cx, &fx, "open-with-launching"),
        ["Opening file\u{2026}"]
    );
    cx.simulate_keystrokes(fx.handle, "escape");
    cx.simulate_keystrokes(fx.handle, "ctrl-shift-p");
    pump(cx, &fx);
    with_window(cx, &fx, |w, cx| w.click(("open-with-app", ix), cx));
    pump(cx, &fx);
    assert!(chooser_open(cx, &fx), "Escape does not cancel a launch");
    assert!(
        fx.ws.read_with(cx, |ws, _| ws.picker().is_none()),
        "no palette over the chooser"
    );
    assert_eq!(launches.lock().unwrap().len(), 1, "one launch");

    tx.send(()).unwrap();
    settle(cx, &fx);
    assert!(!chooser_open(cx, &fx), "closes once the launch succeeds");
    assert_eq!(launches.lock().unwrap().len(), 1);
}

/// "folders and multiple selection show an explained disabled action": a
/// click on it opens nothing.
#[gpui_kit::test]
fn a_folder_cannot_be_opened_with_an_application(cx: &mut TestAppContext) {
    let fx = fixture(cx, Ok(()), |_| {});
    let id = format!("entry-{}", s(&fx.root.join("docs")));
    with_window(cx, &fx, |w, cx| w.right_click(id, cx));
    settle(cx, &fx);
    // A folder's 4×2 grid keeps Open with disabled at slot 1.
    with_window(cx, &fx, |w, cx| w.within("popup-menu").click(1usize, cx));
    settle(cx, &fx);
    assert!(!chooser_open(cx, &fx));
    assert!(
        with_window(cx, &fx, |w, _| w.try_find("popup-menu").is_some()),
        "the disabled item leaves the menu open"
    );
}

/// "an empty catalogue explains unavailable applications and cancellation
/// stays inert".
#[gpui_kit::test]
fn an_empty_catalogue_says_so_and_cancel_launches_nothing(cx: &mut TestAppContext) {
    let fx = fixture(cx, Ok(()), |state| {
        state.open_with.list = Arc::new(|_| Box::pin(async { Ok(Vec::new()) }));
    });
    open_chooser(cx, &fx, "notes.txt");
    settle(cx, &fx);
    assert_eq!(
        texts_in(cx, &fx, "open-with-status"),
        ["No installed application is registered for this file type."]
    );
    keys(cx, &fx, "enter");
    assert!(!chooser_open(cx, &fx), "Enter on Cancel closes");
    assert!(fx.launches.lock().unwrap().is_empty());
}

/// `LB:open-with` layout: at narrow and wide windows, at 100% and 150%
/// zoom and in a light and a dark theme, the chooser's card stays inside
/// the window, its application rows sit inside its body without
/// overlapping, and each row spans the list's width.
#[gpui_kit::test]
fn the_chooser_stays_laid_out_when_narrow_scaled_or_themed(cx: &mut TestAppContext) {
    let fx = fixture(cx, Ok(()), |_| {});
    open_chooser(cx, &fx, "notes.txt");
    settle(cx, &fx);
    for (width, zoom, theme) in [
        (1200., 100., "dark"),
        (420., 100., "light"),
        (420., 150., "dark"),
        (320., 100., "light"),
    ] {
        cx.update(|cx| {
            AppState::update_settings(cx, |s| {
                s.zoom_level = zoom;
                s.theme = theme.into();
            })
        });
        let vcx = &mut gpui_kit::VisualTestContext::from_window(fx.handle, cx);
        vcx.simulate_resize(size(px(width), px(800.)));
        settle(cx, &fx);
        let at = format!("{width}px at {zoom}% ({theme})");
        let (card, apps, s) = with_window(cx, &fx, |w, _| {
            let body = w.find("open-with").bounds();
            let s = layout::collect(
                w,
                "open-with",
                &["open-with"],
                layout::Rect::of(body),
                Axis::Y,
                |id| {
                    if id.starts_with("open-with-app-") {
                        Some(Role::Item)
                    } else {
                        None
                    }
                },
            );
            (
                w.find("open-with").bounds(),
                w.find("open-with-apps").bounds(),
                s,
            )
        });
        let win = Bounds {
            origin: Point::default(),
            size: size(px(width), px(800.)),
        };
        assert!(
            card.left() >= win.left() && card.right() <= win.right(),
            "{at}: the card {card:?} is inside the window"
        );
        let rows = listed(cx, &fx).len();
        assert!(rows > 0, "{at}: the fixture application is listed");
        for ix in 0..rows {
            let row = with_window(cx, &fx, |w, _| w.find(("open-with-app", ix)).bounds());
            assert!(
                (row.size.width - apps.size.width).abs() < px(1.),
                "{at}: row {ix} {row:?} spans the list {apps:?}"
            );
        }
        layout::assert_clean(&s, &format!("open with at {at}"));
        assert!(chooser_open(cx, &fx), "{at}: still open");
    }
}

/// A Date opened save that fails keeps its opens for the next one, and a
/// save merges over what the other shell stored meanwhile.
#[gpui_kit::test]
fn a_failed_date_opened_save_keeps_its_opens_for_the_next(cx: &mut TestAppContext) {
    use explorer_gpui::model::open_history::Persistence;
    let (memory, stored) = Persistence::memory();
    let fails = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let (write, failing) = (memory.write.clone(), fails.clone());
    let file = Persistence {
        read: memory.read,
        write: Arc::new(move |document| {
            if failing.load(std::sync::atomic::Ordering::SeqCst) {
                Box::pin(async { Err("disk full".into()) })
            } else {
                write(document)
            }
        }),
    };
    let fx = fixture(cx, Ok(()), |state| state.open_history_file = file);
    cx.update(|cx| ui::opened::record("/w/first", cx));
    let save = |cx: &mut TestAppContext| {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(600));
        settle(cx, &fx);
    };
    save(cx);
    assert_eq!(*stored.lock().unwrap(), "", "the save failed");
    fails.store(false, std::sync::atomic::Ordering::SeqCst);
    *stored.lock().unwrap() = r#"{"version":1,"entries":{"/w/theirs":5}}"#.into();
    cx.update(|cx| ui::opened::record("/w/second", cx));
    save(cx);
    let saved: serde_json::Value = serde_json::from_str(&stored.lock().unwrap()).unwrap();
    for path in ["/w/first", "/w/second", "/w/theirs"] {
        assert!(saved["entries"][path].is_i64(), "{path}: {saved}");
    }
}

/// `tests/state/open-with-windows.test.ts` (#2199): on Windows, Open with…
/// calls Windows' own chooser without opening the Linux dialog or recording
/// open history, and toasts an error if it fails.
#[gpui_kit::test]
fn windows_open_with_calls_system_chooser_without_recording_history(cx: &mut TestAppContext) {
    let shown: Arc<Mutex<Vec<String>>> = Arc::default();
    let log = shown.clone();
    let fx = fixture(cx, Ok(()), |state| {
        state.window_os = explorer_gpui::domain::titlebar::WindowOs::Windows;
        state.open_with.show_system_dialog = Arc::new(move |path, _owner| {
            log.lock().unwrap().push(path);
            Box::pin(async { Ok(()) })
        });
    });
    let file = s(&fx.root.join("notes.txt"));
    cx.update_window(fx.handle, |_, w, cx| {
        w.dispatch_action(
            Box::new(explorer_gpui::ui::menus::OpenWith(file.clone())),
            cx,
        );
    })
    .unwrap();
    settle(cx, &fx);
    assert!(!chooser_open(cx, &fx), "no Linux chooser on Windows");
    assert_eq!(*shown.lock().unwrap(), vec![file.clone()]);
    assert!(
        cx.read(|cx| AppState::get(cx).open_history.last_opened(&file).is_none()),
        "Windows does not report cancellation, so nothing is recorded"
    );
}
