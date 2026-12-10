//! PICK2-R2: Quick Open's recent files and the folder frecency live in the
//! shared SQLite history the WebView uses (`explorer_platform::shared_history`).
//! Each test drives the shell headlessly against a real temp database and
//! checks what the other shell would see by reading that file directly, as
//! the WebView's `shared_history_read` does.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::model::history;
use explorer_gpui::model::store::Store;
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
    state: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
}

fn s(p: &Path) -> String {
    explorer_gpui::domain::wire::to_wire(p)
}

/// A temp profile: root/{alpha/, notes.txt, zeta.md}, `gpui-state.json`
/// under `config/` (written by `prepare` first, if wanted) and the shared
/// database at `data/history.sqlite`.
fn fixture(cx: &mut TestAppContext, prepare: impl FnOnce(&Path, &Path, &Path)) -> Fixture {
    fixture_with(cx, prepare, history::at)
}

/// [`fixture`] with the shared history reached through `access` (given the
/// database path), for faults.
fn fixture_with(
    cx: &mut TestAppContext,
    prepare: impl FnOnce(&Path, &Path, &Path),
    access: impl FnOnce(PathBuf) -> history::Access,
) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let base = fs::canonicalize(dir.path()).unwrap();
    let root = base.join("root");
    fs::create_dir_all(root.join("alpha")).unwrap();
    fs::write(root.join("notes.txt"), "notes").unwrap();
    fs::write(root.join("zeta.md"), "# zeta").unwrap();
    fs::create_dir_all(base.join("config")).unwrap();
    fs::create_dir_all(base.join("data")).unwrap();
    let state = base.join("config").join("gpui-state.json");
    let database = base.join("data").join("history.sqlite");
    prepare(&root, &state, &database);
    let (handle, ws) = open(cx, &root, &state, access(database.clone()));
    let fx = Fixture {
        _dir: dir,
        root,
        db: database,
        state,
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
    access: history::Access,
) -> (AnyWindowHandle, Entity<WorkspaceView>) {
    let start = s(root);
    cx.update(|cx| {
        let mut app = AppState::new(Some(state.to_path_buf()));
        app.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        app.home = start.clone();
        app.watcher = Rc::new(ManualWatcher::default());
        app.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        app.history = Some(access);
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

/// An existing shell profile keeps its history: `gpui-state.json`'s recents
/// and frecency seed the database the first time. The file then keeps that
/// seed and is no longer the history: a restart does not seed again, so a
/// cleared list stays cleared.
#[gpui_kit::test]
fn the_shell_profile_seeds_the_shared_history_once(
    cx: &mut TestAppContext,
    restarted: &mut TestAppContext,
) {
    let fx = fixture(cx, |root, state, _| {
        let mut store = Store::default();
        store.add_recent(&s(&root.join("zeta.md")), false);
        store.add_recent(&s(&root.join("notes.txt")), false);
        store.record_access(&s(&root.join("alpha")), 1_000);
        store.save(state).unwrap();
    });
    let snapshot = webview_reads(&fx.db);
    // The window's start folder is a visit of its own, after the seed.
    assert_eq!(
        recent_paths(&snapshot),
        [
            s(&fx.root),
            s(&fx.root.join("notes.txt")),
            s(&fx.root.join("zeta.md"))
        ],
        "seeded in the shell's order"
    );
    assert_eq!(frecency_paths(&snapshot), [s(&fx.root.join("alpha"))]);
    let recents = quick_open_recents(cx, &fx);
    assert!(
        recents.contains(&"notes.txt".to_string()) && recents.contains(&"zeta.md".to_string()),
        "{recents:?}"
    );
    run(cx, &fx, CommandId::ClearRecentFiles);
    assert!(webview_reads(&fx.db).recent.is_empty());

    // The file keeps what it handed over, whatever else it saves since; a
    // restarted shell reads it as its seed, and the database, which has
    // history now, ignores it.
    let alpha = s(&fx.root.join("alpha"));
    cx.update(|cx| AppState::update_store(cx, |st| _ = st.add_bookmark(&alpha)));
    assert_eq!(Store::load(&fx.state).bookmarks, [alpha]);
    assert_eq!(
        Store::load(&fx.state)
            .recent
            .iter()
            .map(|e| e.path.clone())
            .collect::<Vec<_>>(),
        [s(&fx.root.join("notes.txt")), s(&fx.root.join("zeta.md"))]
    );
    let (handle, ws) = open(restarted, &fx.root, &fx.state, history::at(fx.db.clone()));
    common::settle(restarted, handle, 3);
    restarted.simulate_keystrokes(handle, "ctrl-p");
    common::settle(restarted, handle, 3);
    let labels = ws.read_with(restarted, |ws, cx| {
        ws.picker()
            .map(|p| p.read(cx).item_labels())
            .unwrap_or_default()
    });
    assert!(
        !labels.iter().any(|l| l == "notes.txt" || l == "zeta.md"),
        "no second seeding: {labels:?}"
    );
    assert_eq!(recent_paths(&webview_reads(&fx.db)), [s(&fx.root)]);
}

/// A database that is not one (corrupt, or another program's file) never
/// stops the shell: recents work for the session and `gpui-state.json`
/// keeps them, and the database file is left as it was.
#[gpui_kit::test]
fn a_corrupt_database_leaves_the_history_in_the_session(cx: &mut TestAppContext) {
    let garbage = b"this is not an SQLite database, it is junk".repeat(64);
    let fx = fixture(cx, |_, _, database| fs::write(database, &garbage).unwrap());
    open_file(cx, &fx, "n");
    assert_eq!(quick_open_recents(cx, &fx), ["notes.txt", "root"]);
    assert_eq!(
        Store::load(&fx.state)
            .recent
            .iter()
            .map(|e| e.path.clone())
            .collect::<Vec<_>>(),
        [s(&fx.root.join("notes.txt")), s(&fx.root)],
        "kept for the next start"
    );
    assert_eq!(fs::read(&fx.db).unwrap(), garbage);
}

/// The profile's seed rides on every request until one succeeds: when the
/// database is unavailable at startup and for the first of a file open's
/// two changes, the second, which creates the database, still imports the
/// `gpui-state.json` history.
#[gpui_kit::test]
fn a_failed_first_request_does_not_lose_the_profile_history(cx: &mut TestAppContext) {
    let fx = fixture_with(
        cx,
        |root, state, _| {
            let mut store = Store::default();
            store.add_recent(&s(&root.join("zeta.md")), false);
            store.save(state).unwrap();
        },
        |database| {
            // Locked until the first folder access has been refused.
            let locked = std::sync::Mutex::new(true);
            let real = history::at(database);
            Arc::new(move |seed, mutation| {
                let mut locked = locked.lock().unwrap();
                if *locked {
                    *locked = !matches!(mutation, Some(Mutation::Access { .. }));
                    return Err("database is locked".into());
                }
                real(seed, mutation)
            })
        },
    );
    assert!(!fx.db.exists() || webview_reads(&fx.db).recent.is_empty());
    open_file(cx, &fx, "n");
    let recent = recent_paths(&webview_reads(&fx.db));
    assert!(
        recent.contains(&s(&fx.root.join("zeta.md"))),
        "the profile's history was imported: {recent:?}"
    );
    assert!(
        recent.contains(&s(&fx.root.join("notes.txt"))),
        "{recent:?}"
    );
    assert!(quick_open_recents(cx, &fx).contains(&"zeta.md".to_string()));
}
