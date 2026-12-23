//! Scar-tissue verification tests closing remaining untested native specs:
//! - `LN:directory-listing-errors` (`e2e-tauri/specs/directory-listing-errors.spec.ts`)
//! - `LN:hostile-filenames` (`e2e-tauri/specs/hostile-filenames.spec.ts`, #198)

// Both suites need Unix permissions and filenames (chmod, hostile bytes).
#![cfg(target_os = "linux")]

use crate::common;

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::app_state::{AppState, BlockingPool};
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, Bounds, Entity, Point, TestAppContext,
    WindowBounds, WindowOptions,
};
use tempfile::TempDir;

struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
}

fn fixture_in(cx: &mut TestAppContext, dir: TempDir) -> Fixture {
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    let start = explorer_gpui::domain::wire::to_wire(&root);
    cx.executor().allow_parking();
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.blocking = BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(ManualWatcher::default());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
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
    };
    settle(cx, &fx);
    fx
}

fn settle(cx: &mut TestAppContext, fx: &Fixture) {
    common::settle(cx, fx.handle, 3);
}

fn texts(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    cx.update_window(fx.handle, |_, w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .map(|t| t.text().to_string())
            .collect()
    })
    .unwrap()
}

/// `LN:directory-listing-errors`: chmod 0o000 permission denial reaches
/// "Unable to access folder" and recovers once permissions are restored and
/// the pane reloads.
#[cfg(target_os = "linux")]
#[gpui_kit::test]
fn permission_denied_directory_shows_error_and_recovers_after_chmod(cx: &mut TestAppContext) {
    use std::os::unix::fs::PermissionsExt as _;

    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("starting-location.txt"), "accessible").unwrap();
    let restricted = dir.path().join("permission-denied");
    fs::create_dir(&restricted).unwrap();
    fs::write(restricted.join("permission-restored-marker.txt"), "ok").unwrap();

    fs::set_permissions(&restricted, fs::Permissions::from_mode(0o000)).unwrap();
    let bypassed = fs::read_dir(&restricted).is_ok();
    if bypassed {
        let _ = fs::set_permissions(&restricted, fs::Permissions::from_mode(0o700));
        eprintln!("skipped: runner can read a chmod 000 directory");
        return;
    }

    let fx = fixture_in(cx, dir);
    let restricted_wire = explorer_gpui::domain::wire::to_wire(&fx.root.join("permission-denied"));
    let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    pane.update(cx, |p, cx| p.navigate(&restricted_wire, cx));
    settle(cx, &fx);

    let err_texts = texts(cx, &fx);
    assert!(
        err_texts.iter().any(|t| t == "Unable to access folder"),
        "restricted folder must show Unable to access folder: {err_texts:?}"
    );

    // Restore permissions and reload (F5 / Refresh) -> marker file lists.
    fs::set_permissions(
        fx.root.join("permission-denied"),
        fs::Permissions::from_mode(0o700),
    )
    .unwrap();
    cx.update_window(fx.handle, |_, w, cx| {
        fx.ws.update(cx, |ws, cx| ws.run(CommandId::Refresh, w, cx));
    })
    .unwrap();
    settle(cx, &fx);

    let recovered = texts(cx, &fx);
    assert!(
        recovered
            .iter()
            .any(|t| t == "permission-restored-marker.txt"),
        "restoring permissions and refreshing must list the folder: {recovered:?}"
    );
}

/// `LN:hostile-filenames` (#198): adversarial names carrying quotes, double
/// spaces, emoji, RTL override, URL-hostile punctuation, backslashes, and
/// newlines list verbatim, rename cleanly, and delete cleanly.
#[cfg(target_os = "linux")]
#[gpui_kit::test]
fn hostile_filenames_list_rename_and_delete_cleanly(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let long_name = format!("long-{}.txt", "x".repeat(180));
    let hostile: Vec<String> = vec![
        "with spaces and  double  spaces.txt".into(),
        "single'quote.txt".into(),
        "emoji-\u{1F34C}\u{1F680}.txt".into(),
        "rtl-\u{202E}gnp.txt".into(),
        "url-hostile-#%&+=@!.txt".into(),
        "dots...and...more.txt".into(),
        long_name,
        "double\"quote.txt".into(),
        "back\\slash.txt".into(),
        "newline\nname.txt".into(),
    ];
    for name in &hostile {
        fs::write(dir.path().join(name), "payload\n").unwrap();
    }

    let fx = fixture_in(cx, dir);
    let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    let listed: Vec<String> = pane.read_with(cx, |p, _| {
        let arena = p.state.listing().expect("listing loaded").arena();
        (0..arena.len())
            .map(|i| {
                explorer_gpui::domain::wire::display(
                    arena.row_unchecked(i as u32).name_wire().as_ref(),
                )
            })
            .collect()
    });
    for name in &hostile {
        assert!(
            listed.contains(name),
            "hostile filename missing from listing: {name:?} in {listed:?}"
        );
    }

    // Rename quoted+emoji name to another hostile name via the shared platform mutation layer.
    let from = fx.root.join("emoji-\u{1F34C}\u{1F680}.txt");
    let from_wire = explorer_gpui::domain::wire::to_wire(&from);
    let to_name = "renamed 'quote' \u{1F3AF} #tag.txt";
    let to = fx.root.join(to_name);
    let mutations = cx.read(|cx| AppState::get(cx).mutations.clone());
    let client = fx.ws.read_with(cx, |ws, _| ws.client_id());
    let plan = explorer_platform::files::entry_plan::EntryPlan::rename(from_wire, to_name.into())
        .expect("valid rename plan");
    let (rename_tx, rename_rx) = std::sync::mpsc::channel();
    cx.update(|cx| {
        let work = mutations.entry(client, plan);
        cx.spawn(async move |_| {
            let _ = rename_tx.send(work.await);
        })
        .detach();
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let rename_outcome = loop {
        settle(cx, &fx);
        if let Ok(outcome) = rename_rx.try_recv() {
            break outcome;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "rename did not finish within 5s"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    assert!(
        rename_outcome.result.is_ok(),
        "rename failed: {:?}",
        rename_outcome.result
    );
    assert!(to.is_file() && !from.exists());
    assert_eq!(fs::read_to_string(&to).unwrap(), "payload\n");

    // Permanently delete URL-hostile name (keeps host XDG trash untouched).
    let victim = fx.root.join("url-hostile-#%&+=@!.txt");
    let victim_wire = explorer_gpui::domain::wire::to_wire(&victim);
    let (delete_tx, delete_rx) = std::sync::mpsc::channel();
    cx.update(|cx| {
        let work = mutations.delete(client, vec![victim_wire], true);
        cx.spawn(async move |_| {
            let _ = delete_tx.send(work.await);
        })
        .detach();
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let delete_outcome = loop {
        settle(cx, &fx);
        if let Ok(outcome) = delete_rx.try_recv() {
            break outcome;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "delete did not finish within 5s"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    assert!(
        delete_outcome.result.is_ok(),
        "delete failed: {:?}",
        delete_outcome.result
    );
    assert!(!victim.exists(), "hostile URL filename must be deleted");
}
