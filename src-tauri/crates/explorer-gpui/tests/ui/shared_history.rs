//! PICK2-R2: Quick Open's recent files and the folder frecency live in the
//! shared SQLite history the WebView uses (`explorer_platform::shared_history`).
//! Each test drives the shell headlessly against a real temp database and
//! checks what the other shell would see by reading that file directly, as
//! the WebView's `shared_history_read` does.

use crate::common;

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::model::history;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::workspace::WorkspaceView;
use explorer_platform::shared_history::model::{Collection, Mutation, RecentEntry, Snapshot};
use explorer_platform::shared_history::store as db;
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, Bounds, Entity, Point, TestAppContext,
    WindowBounds, WindowOptions,
};
use tempfile::TempDir;

struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    db: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
}

fn s(p: &Path) -> String {
    common::wire(p)
}

/// A temp profile: root/{alpha/, notes.txt, zeta.md}, `gpui-state.json`
/// under `config/` (written by `prepare` first, if wanted) and the shared
/// database at `data/history.sqlite`.
fn fixture(cx: &mut TestAppContext, prepare: impl FnOnce(&Path, &Path, &Path)) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let base = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    let root = base.join("root");
    fs::create_dir_all(root.join("alpha")).unwrap();
    fs::write(root.join("notes.txt"), "notes").unwrap();
    fs::write(root.join("zeta.md"), "# zeta").unwrap();
    fs::create_dir_all(base.join("config")).unwrap();
    fs::create_dir_all(base.join("data")).unwrap();
    let state = base.join("config").join("gpui-state.json");
    let database = base.join("data").join("history.sqlite");
    prepare(&root, &state, &database);
    let (handle, ws) = open(cx, &root, &state, &database);
    let fx = Fixture {
        _dir: dir,
        root,
        db: database,
        handle,
        ws,
    };
    settle(cx, &fx);
    fx
}

fn open(
    cx: &mut TestAppContext,
    root: &Path,
    state: &Path,
    database: &Path,
) -> (AnyWindowHandle, Entity<WorkspaceView>) {
    let start = s(root);
    cx.update(|cx| {
        let mut app = AppState::new(Some(state.to_path_buf()));
        app.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        app.home = start.clone();
        app.watcher = Rc::new(ManualWatcher::default());
        app.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        app.history = Some(history::at(database.to_path_buf()));
        app.command_history = Some(history::commands_at(database.to_path_buf()));
        ui::init(app, cx);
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
    })
}

fn settle(cx: &mut TestAppContext, fx: &Fixture) {
    common::settle(cx, fx.handle, 3);
}

fn keys(cx: &mut TestAppContext, fx: &Fixture, keystrokes: &str) {
    cx.simulate_keystrokes(fx.handle, keystrokes);
    settle(cx, fx);
}

fn run(cx: &mut TestAppContext, fx: &Fixture, id: CommandId) {
    cx.dispatch_action(fx.handle, Run::keys(id));
    settle(cx, fx);
}

/// Opens the file whose name starts with `prefix` from the file list.
fn open_file(cx: &mut TestAppContext, fx: &Fixture, prefix: &str) {
    cx.executor().advance_clock(Duration::from_secs(1));
    keys(cx, fx, prefix);
    keys(cx, fx, "enter");
}

/// Quick Open's rows for an empty query: its recent list.
fn quick_open_recents(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    keys(cx, fx, "ctrl-p");
    let labels = fx.ws.read_with(cx, |ws, cx| {
        ws.picker()
            .map(|p| p.read(cx).item_labels())
            .unwrap_or_default()
    });
    keys(cx, fx, "escape");
    labels
}

/// The database as the WebView reads it.
fn webview_reads(database: &Path) -> Snapshot {
    db::access(database, None, None).unwrap()
}

fn recent_paths(snapshot: &Snapshot) -> Vec<String> {
    snapshot.recent.iter().map(|e| e.path.clone()).collect()
}

fn frecency_paths(snapshot: &Snapshot) -> Vec<String> {
    snapshot.frecency.iter().map(|e| e.path.clone()).collect()
}

/// A file opened in the shell is in the shared history as the WebView
/// records one: Quick Open's recent entry (name, kind, `directoryKey`) and
/// one access of its folder.
#[gpui_kit::test]
fn a_file_opened_in_the_shell_reaches_the_webviews_history(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_, _, _| {});
    open_file(cx, &fx, "n");
    let notes = s(&fx.root.join("notes.txt"));
    let snapshot = webview_reads(&fx.db);
    let entry = snapshot
        .recent
        .iter()
        .find(|e| e.path == notes)
        .unwrap_or_else(|| panic!("notes.txt recorded: {:?}", recent_paths(&snapshot)));
    assert_eq!(
        (entry.name.as_str(), entry.kind.as_str()),
        ("notes.txt", "file")
    );
    assert!(entry.timestamp > 0.0);
    let folder = snapshot
        .frecency
        .iter()
        .find(|e| e.path == s(&fx.root))
        .expect("its folder ranks");
    assert_eq!(folder.accesses.len(), 1);
    // The WebView keys rows by `directoryKey`: a trailing slash names the
    // same row.
    let removed = db::access(
        &fx.db,
        None,
        Some(Mutation::Remove {
            collection: Collection::Recent,
            keys: vec![history::key(&format!("{notes}/"))],
        }),
    )
    .unwrap();
    assert!(!recent_paths(&removed).contains(&notes));
}

/// What the WebView records (another process, straight into the database)
/// shows in the shell's Quick Open recent list once Quick Open opens, as the
/// WebView's own Quick Open refreshes the shared history.
#[gpui_kit::test]
fn a_recent_file_the_webview_recorded_shows_in_quick_open(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_, _, _| {});
    assert!(!quick_open_recents(cx, &fx).contains(&"zeta.md".to_string()));
    let zeta = s(&fx.root.join("zeta.md"));
    db::access(
        &fx.db,
        None,
        Some(Mutation::Recent {
            key: history::key(&zeta),
            entry: RecentEntry {
                name: "zeta.md".into(),
                path: zeta,
                kind: "file".into(),
                timestamp: 4_000_000_000_000.0,
                revision: 0,
            },
        }),
    )
    .unwrap();
    let recents = quick_open_recents(cx, &fx);
    assert_eq!(
        recents.first().map(String::as_str),
        Some("zeta.md"),
        "{recents:?}"
    );
}

/// KEYS-R2: "Clear Recent Files" empties the shared recent list (the
/// WebView's Quick Open too) and keeps the folder frecency the sidebar's
/// Recent ranks.
#[gpui_kit::test]
fn clear_recent_files_empties_the_shared_recents_and_keeps_frecency(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_, _, _| {});
    open_file(cx, &fx, "n");
    assert!(!webview_reads(&fx.db).recent.is_empty());
    run(cx, &fx, CommandId::ClearRecentFiles);
    let snapshot = webview_reads(&fx.db);
    assert!(snapshot.recent.is_empty(), "{:?}", recent_paths(&snapshot));
    assert_eq!(frecency_paths(&snapshot), [s(&fx.root)]);
    assert!(quick_open_recents(cx, &fx).is_empty());
}

/// A database that is not one (corrupt, or another program's file) never
/// stops the shell: recents work for the session, and the database file is
/// left as it was.
#[gpui_kit::test]
fn a_corrupt_database_leaves_the_history_in_the_session(cx: &mut TestAppContext) {
    let garbage = b"this is not an SQLite database, it is junk".repeat(64);
    let fx = fixture(cx, |_, _, database| fs::write(database, &garbage).unwrap());
    open_file(cx, &fx, "n");
    assert_eq!(quick_open_recents(cx, &fx), ["notes.txt", "root"]);
    assert_eq!(fs::read(&fx.db).unwrap(), garbage);
}

// PICK2-R1 (#2178): the palette's command history is the same database's
// `command_history` table, which the WebView's palette reads and records.

fn now_ms() -> i64 {
    AppState::now_ms()
}

/// Each command's uses as the WebView's `list_command_history` reads them.
fn webview_command_uses(database: &Path) -> Vec<(String, usize)> {
    db::list_command_history(database, Vec::new())
        .unwrap()
        .into_iter()
        .map(|e| (e.id, e.accesses.len()))
        .collect()
}

fn palette_labels(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    cx.read_entity(&fx.ws, |ws, cx| {
        ws.picker().expect("palette open").read(cx).item_labels()
    })
}

fn state_file(fx: &Fixture) -> serde_json::Value {
    let path = fx
        .root
        .parent()
        .unwrap()
        .join("config")
        .join("gpui-state.json");
    serde_json::from_slice(&fs::read(path).unwrap_or_default()).unwrap_or_default()
}

#[gpui_kit::test]
fn a_command_run_in_the_shell_reaches_the_webviews_command_history(cx: &mut TestAppContext) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let fx = fixture(cx, |_, _, _| {});
    // A:215: recording a use touches no database on the UI thread; the
    // request runs on the blocking pool afterwards.
    let calls = Arc::new(AtomicUsize::new(0));
    cx.update(|cx| {
        let inner = history::commands_at(fx.db.clone());
        let seen = calls.clone();
        cx.global_mut::<AppState>().command_history = Some(Arc::new(move |seed, records| {
            seen.fetch_add(1, Ordering::SeqCst);
            inner(seed, records)
        }));
        AppState::record_command(cx, "view.toggleHidden");
        assert_eq!(calls.load(Ordering::SeqCst), 0, "not during the run");
    });
    settle(cx, &fx);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    run(cx, &fx, CommandId::ToggleHidden);
    assert!(
        webview_command_uses(&fx.db).contains(&("view.toggleHidden".to_string(), 2)),
        "{:?}",
        webview_command_uses(&fx.db)
    );
    cx.update(|cx| AppState::update_store(cx, |_| {}));
    assert_eq!(
        state_file(&fx).get("commandFrecency"),
        None,
        "not this shell's file"
    );
}

/// A command the other shell ran leads the empty palette, and the palette
/// reads the history again each time it opens (`refreshCommandHistory`).
#[gpui_kit::test]
fn a_command_the_webview_ran_leads_the_palette(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_, _, database| {
        for i in 0..3 {
            db::record_command_access(database, "view.toggleHidden".into(), (now_ms() - i) as f64)
                .unwrap();
        }
    });
    run(cx, &fx, CommandId::CommandPalette);
    assert_eq!(palette_labels(cx, &fx)[0], "Toggle Hidden Files");
    keys(cx, &fx, "escape");
    for i in 0..6 {
        db::record_command_access(&fx.db, "view.zoomIn".into(), (now_ms() - i) as f64).unwrap();
    }
    // From a menu, which records no use: only the palette's own read on
    // open brings the new history.
    cx.dispatch_action(fx.handle, Run::menu(CommandId::CommandPalette));
    settle(cx, &fx);
    let labels = palette_labels(cx, &fx);
    assert_eq!(
        labels[..2],
        ["Zoom In", "Toggle Hidden Files"],
        "{labels:?}"
    );
}

/// The shell's old `commandFrecency` seeds an empty shared history once,
/// and `gpui-state.json` stops keeping it.
#[gpui_kit::test]
fn the_shells_old_command_history_seeds_the_shared_one_once(cx: &mut TestAppContext) {
    let now = now_ms();
    let fx = fixture(cx, |_, state, _| {
        let legacy = serde_json::json!({
            "bookmarks": [],
            "commandFrecency": [{"id": "view.zoomIn", "accesses": [now - 1000, now - 500]}],
        });
        fs::write(state, legacy.to_string()).unwrap();
    });
    assert_eq!(
        webview_command_uses(&fx.db),
        [("view.zoomIn".to_string(), 2)]
    );
    assert_eq!(
        state_file(&fx).get("commandFrecency"),
        None,
        "dropped once taken"
    );
    run(cx, &fx, CommandId::CommandPalette);
    assert_eq!(palette_labels(cx, &fx)[0], "Zoom In");
}

/// A history another shell already holds keeps its commands, and the
/// legacy commands it lacks are recorded into it; for a command both hold,
/// the shared accesses win. Then the legacy history goes.
#[gpui_kit::test]
fn an_existing_shared_command_history_gains_the_old_ones_other_commands(cx: &mut TestAppContext) {
    let now = now_ms();
    let fx = fixture(cx, |_, state, database| {
        db::record_command_access(database, "view.zoomOut".into(), now as f64).unwrap();
        let legacy = serde_json::json!({
            "commandFrecency": [
                {"id": "view.zoomIn", "accesses": [now - 1000]},
                {"id": "view.toggleHidden", "accesses": [now - 2000, now - 1500]},
                {"id": "view.zoomOut", "accesses": [now - 3000, now - 2500, now - 2000]},
            ],
        });
        fs::write(state, legacy.to_string()).unwrap();
    });
    assert_eq!(
        webview_command_uses(&fx.db),
        [
            ("view.toggleHidden".to_string(), 2),
            ("view.zoomIn".to_string(), 1),
            ("view.zoomOut".to_string(), 1),
        ]
    );
    assert_eq!(state_file(&fx).get("commandFrecency"), None);
}

/// Wraps the fixture's command history: each flush's record count, and
/// whether the next flush fails before touching the database.
fn counted_commands(
    cx: &mut TestAppContext,
    fx: &Fixture,
) -> (
    Arc<std::sync::Mutex<Vec<usize>>>,
    Arc<std::sync::atomic::AtomicBool>,
) {
    let flushes = Arc::new(std::sync::Mutex::new(Vec::new()));
    let fail = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let inner = history::commands_at(fx.db.clone());
    let (seen, failing) = (flushes.clone(), fail.clone());
    cx.update(|cx| {
        cx.global_mut::<AppState>().command_history = Some(Arc::new(move |seed, records| {
            seen.lock().unwrap().push(records.len());
            if failing.swap(false, std::sync::atomic::Ordering::SeqCst) {
                return Err((0, "database is locked".into()));
            }
            inner(seed, records)
        }));
    });
    (flushes, fail)
}

/// Runs made while a flush is out go to the database together in the one
/// after it, not one request each.
#[gpui_kit::test]
fn command_runs_made_during_a_flush_go_in_one_following_flush(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_, _, _| {});
    let (flushes, _) = counted_commands(cx, &fx);
    cx.update(|cx| {
        for id in [
            "view.zoomIn",
            "view.zoomOut",
            "view.zoomIn",
            "view.toggleHidden",
        ] {
            AppState::record_command(cx, id);
        }
    });
    settle(cx, &fx);
    assert_eq!(*flushes.lock().unwrap(), [1, 3]);
    assert_eq!(
        webview_command_uses(&fx.db),
        [
            ("view.toggleHidden".to_string(), 1),
            ("view.zoomIn".to_string(), 2),
            ("view.zoomOut".to_string(), 1),
        ]
    );
}

/// A failed flush keeps its runs: they reach the database with the next.
#[gpui_kit::test]
fn command_runs_survive_a_failed_flush(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_, _, _| {});
    let (flushes, fail) = counted_commands(cx, &fx);
    fail.store(true, std::sync::atomic::Ordering::SeqCst);
    cx.update(|cx| AppState::record_command(cx, "view.zoomIn"));
    settle(cx, &fx);
    assert!(webview_command_uses(&fx.db).is_empty());
    cx.update(|cx| AppState::record_command(cx, "view.zoomOut"));
    settle(cx, &fx);
    assert_eq!(*flushes.lock().unwrap(), [1, 2]);
    assert_eq!(
        webview_command_uses(&fx.db),
        [
            ("view.zoomIn".to_string(), 1),
            ("view.zoomOut".to_string(), 1)
        ]
    );
}

/// Changes made together reach the database one at a time, in the order
/// they were made, and the reply to an earlier one, which lacks the later
/// ones, is never shown over them.
#[gpui_kit::test]
fn changes_made_together_are_sent_in_order_and_an_older_reply_never_shows(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_, _, _| {});
    let sent = Arc::new(std::sync::Mutex::new(Vec::new()));
    let (log, inner) = (sent.clone(), history::at(fx.db.clone()));
    let names = ["one", "two", "three"];
    cx.update(|cx| {
        cx.global_mut::<AppState>().history = Some(Arc::new(move |mutation| {
            if let Some(Mutation::Recent { entry, .. }) = &mutation {
                log.lock().unwrap().push(entry.name.clone());
            }
            inner(mutation)
        }));
        for name in names {
            let visit = history::Op::Visit {
                path: format!("/w/{name}"),
                is_dir: false,
            };
            AppState::update_history(cx, [visit]);
            // The database orders by millisecond.
            std::thread::sleep(Duration::from_millis(2));
        }
    });
    let newest = |cx: &mut TestAppContext| {
        cx.read(|cx| {
            let recent = &AppState::get(cx).store.recent;
            recent.iter().take(3).map(|e| e.path.clone()).collect()
        })
    };
    let expected: Vec<String> = ["/w/three", "/w/two", "/w/one"].map(String::from).into();
    let shown: Vec<String> = newest(cx);
    assert_eq!(shown, expected, "at once");
    while cx.executor().tick() {
        let shown: Vec<String> = newest(cx);
        assert_eq!(shown, expected);
    }
    settle(cx, &fx);
    assert_eq!(*sent.lock().unwrap(), names);
    assert_eq!(recent_paths(&webview_reads(&fx.db))[..3], expected);
}

/// Prunes asked for while one runs share one follow-up run (a probe can
/// hang with its mount), and each is answered by the run that served it.
#[gpui_kit::test]
fn prunes_asked_for_during_a_run_share_one_follow_up(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_, _, _| {});
    let reads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (count, inner) = (reads.clone(), history::at(fx.db.clone()));
    let answers: Vec<_> = cx.update(|cx| {
        AppState::update_history(
            cx,
            [history::Op::Visit {
                path: s(&fx.root.join("gone")),
                is_dir: true,
            }],
        );
        cx.global_mut::<AppState>().history = Some(Arc::new(move |mutation| {
            if mutation.is_none() {
                count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
            inner(mutation)
        }));
        (0..5).map(|_| AppState::prune_history(cx)).collect()
    });
    settle(cx, &fx);
    assert_eq!(reads.load(std::sync::atomic::Ordering::SeqCst), 2);
    let answers: Vec<bool> = answers
        .into_iter()
        .map(|a| {
            use futures::FutureExt as _;
            a.now_or_never().expect("answered")
        })
        .collect();
    assert_eq!(answers, [true, false, false, false, false]);
    let gone = s(&fx.root.join("gone"));
    assert!(!recent_paths(&webview_reads(&fx.db)).contains(&gone));
}
