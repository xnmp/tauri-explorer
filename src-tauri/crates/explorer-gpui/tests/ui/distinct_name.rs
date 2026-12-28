//! Headless UI tests for distinct-name truncation (#2496): in Tiles at the
//! default size, names sharing a long prefix are drawn differently, and adding
//! a file changes only its neighbours' labels.

use crate::common;

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, Bounds, ElementId, Entity, Pixels, Point,
    SharedString, TestAppContext, WindowBounds, WindowOptions,
};
use tempfile::TempDir;

struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    handle: AnyWindowHandle,
    _ws: Entity<WorkspaceView>,
    watcher: ManualWatcher,
}

fn wire(p: &Path) -> String {
    common::wire(p)
}

fn fixture(cx: &mut TestAppContext, files: &[&str]) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    for name in files {
        fs::write(root.join(name), "").unwrap();
    }
    let start = wire(&root);
    let watcher = ManualWatcher::default();
    let w2 = watcher.clone();
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(w2);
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
        _ws: ws,
        watcher,
    };
    settle(cx, &fx);
    cx.dispatch_action(fx.handle, Run::keys(CommandId::ViewTiles));
    settle(cx, &fx);
    fx
}

fn settle(cx: &mut TestAppContext, fx: &Fixture) {
    common::settle(cx, fx.handle, 3);
}

fn tile_lines(cx: &mut TestAppContext, fx: &Fixture, name: &str) -> Vec<String> {
    let path = wire(&fx.root.join(name));
    let want = ElementId::from(SharedString::from(format!("tile-name-{path}")));
    cx.update_window(fx.handle, |_, w, _| {
        let mut lines: Vec<_> = gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.visible() && t.path().contains(&want))
            .map(|t| (t.bounds().top(), t.text().to_string()))
            .collect();
        lines.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
        lines.into_iter().map(|(_, text)| text).collect()
    })
    .unwrap()
}

fn tile_bounds(cx: &mut TestAppContext, fx: &Fixture, name: &str) -> Bounds<Pixels> {
    let path = wire(&fx.root.join(name));
    let id = ElementId::from(SharedString::from(format!("entry-{path}")));
    cx.update_window(fx.handle, |_, w, _| {
        w.try_find(id).expect("tile drawn").bounds()
    })
    .unwrap()
}

fn label_bounds(cx: &mut TestAppContext, fx: &Fixture, name: &str) -> Bounds<Pixels> {
    let path = wire(&fx.root.join(name));
    let id = ElementId::from(SharedString::from(format!("tile-name-{path}")));
    cx.update_window(fx.handle, |_, w, _| {
        w.try_find(id).expect("tile label drawn").bounds()
    })
    .unwrap()
}

#[gpui_kit::test]
fn tiles_distinguish_similar_names_and_adding_a_file_only_affects_neighbours(
    cx: &mut TestAppContext,
) {
    let april = "Acme Consulting - Invoice for services - April 2026.txt";
    let dec = "Acme Consulting - Invoice for services - December 2026.txt";
    let nov = "Acme Consulting - Invoice for services - November 2026.txt";
    let oct = "Acme Consulting - Invoice for services - October 2026.txt";
    let zeta = "Zeta unrelated very long filename that stays untouched.txt";

    let fx = fixture(cx, &[april, dec, nov, oct, zeta]);

    let dec_before = tile_lines(cx, &fx, dec);
    let nov_before = tile_lines(cx, &fx, nov);
    let oct_before = tile_lines(cx, &fx, oct);
    let april_before = tile_lines(cx, &fx, april);
    let zeta_before = tile_lines(cx, &fx, zeta);

    // The three Acme Consulting invoices are drawn differently at default Tiles size,
    // and each stays within its tile.
    assert_ne!(
        dec_before, nov_before,
        "December vs November: {dec_before:?}"
    );
    assert_ne!(
        nov_before, oct_before,
        "November vs October: {nov_before:?}"
    );
    assert_ne!(
        dec_before, oct_before,
        "December vs October: {dec_before:?}"
    );
    for (name, lines, month) in [
        (dec, &dec_before, "Dec"),
        (nov, &nov_before, "Nov"),
        (oct, &oct_before, "Oct"),
    ] {
        assert!(!lines.is_empty() && lines.len() <= 2, "{name}: {lines:?}");
        let joined = lines.join(" ");
        assert!(joined.starts_with("Acme…"), "{name}: {lines:?}");
        assert!(joined.contains(month), "{name}: {lines:?}");
        let tile = tile_bounds(cx, &fx, name);
        let label = label_bounds(cx, &fx, name);
        assert!(
            label.left() >= tile.left() && label.right() <= tile.right(),
            "{name}: label {label:?} inside tile {tile:?}"
        );
    }

    // Add a file sorted right beside November 2026.txt (between December and November).
    let nov_revised = "Acme Consulting - Invoice for services - November 2026 (revised).txt";
    fs::write(fx.root.join(nov_revised), "").unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(500));
    settle(cx, &fx);

    let april_after = tile_lines(cx, &fx, april);
    let dec_after = tile_lines(cx, &fx, dec);
    let nov_rev_after = tile_lines(cx, &fx, nov_revised);
    let nov_after = tile_lines(cx, &fx, nov);
    let oct_after = tile_lines(cx, &fx, oct);
    let zeta_after = tile_lines(cx, &fx, zeta);

    // The newly adjacent November files are distinguishable from each other.
    assert_ne!(
        nov_rev_after, nov_after,
        "revised vs original November: {nov_rev_after:?} vs {nov_after:?}"
    );
    // Non-neighbours are completely unchanged.
    assert_eq!(april_after, april_before, "April is not a neighbour");
    assert_eq!(oct_after, oct_before, "October is not a neighbour");
    assert_eq!(zeta_after, zeta_before, "Zeta is not a neighbour");
    assert_eq!(dec_after, dec_before, "December's diff point did not move");
}

/// The one-line views cut the same way, at the room each row has.
#[gpui_kit::test]
fn details_and_list_show_where_long_names_differ(cx: &mut TestAppContext) {
    let shared = "Acme Consulting - Invoice for services ".repeat(5);
    let names = ["October", "November"].map(|month| format!("{shared}- {month} 2026.txt"));
    let [october, november] = names.each_ref().map(String::as_str);
    let fx = fixture(cx, &[october, november, "Short one.txt", "Short two.txt"]);
    for folder in ["Project alpha", "Project beta"] {
        fs::create_dir(fx.root.join(folder)).unwrap();
    }
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(500));
    for view in [CommandId::ViewDetails, CommandId::ViewList] {
        cx.dispatch_action(fx.handle, Run::keys(view));
        settle(cx, &fx);
        let texts: Vec<String> = cx
            .update_window(fx.handle, |_, w, _| {
                (gpui_kit::base::test_support::texts(w).into_iter())
                    .map(|t| t.text().to_string())
                    .collect()
            })
            .unwrap();
        for month in ["October", "November"] {
            let cut =
                |t: &&String| t.starts_with("Acme…") && t.ends_with(&format!("{month} 2026.txt"));
            assert!(texts.iter().any(|t| cut(&t)), "{view:?} {month}: {texts:?}");
        }
        let short = |t: &String| t.starts_with("Short…") || t.starts_with("Project…");
        assert!(texts.contains(&"Project beta".into()));
        assert!(
            !texts.iter().any(short),
            "{view:?} cuts one that fits: {texts:?}"
        );
    }
}
