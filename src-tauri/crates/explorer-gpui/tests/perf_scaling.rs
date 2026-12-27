//! Frame and operation cost against folder size, on the real workspace drawn
//! headlessly. `perf_scaling` is a measuring tool, run in a release build:
//!
//! `cargo test --release --test perf_scaling -- --ignored --nocapture`

mod common;

use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use explorer_core::SortField;
use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::domain::navigation::ViewMode;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, Bounds, Entity, Point, TestAppContext,
    WindowBounds, WindowOptions,
};

fn open(cx: &mut TestAppContext, start: String) -> (AnyWindowHandle, Entity<WorkspaceView>) {
    let (h, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.blocking = ui::app_state::BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(ManualWatcher::default());
        state.launcher = Arc::new(|_: &std::path::Path, _: Option<u32>| Ok(()));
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
    common::settle(cx, h, 3);
    (h, ws)
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// Median milliseconds of `f` over `n` runs after one discarded run.
fn time(n: usize, mut f: impl FnMut()) -> f64 {
    f();
    median(
        (0..n)
            .map(|_| {
                let t = Instant::now();
                f();
                t.elapsed().as_secs_f64() * 1e3
            })
            .collect(),
    )
}

fn frame(cx: &mut TestAppContext, h: AnyWindowHandle, ws: &Entity<WorkspaceView>) {
    let pane = ws.read_with(cx, |ws, _| ws.active_pane());
    pane.update(cx, |_, cx| cx.notify());
    ws.update(cx, |_, cx| cx.notify());
    cx.update_window(h, |_, w, cx| w.render_frame(cx)).unwrap();
}

/// Every drawn row once gathered the whole selection for a drag that might
/// start, so selecting all of a big folder cost seconds a frame. Compared
/// with the same frame unselected, so the machine's speed cancels out.
#[gpui_kit::test]
fn a_frame_does_not_pay_for_the_selection_per_row(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    for i in 0..5000 {
        std::fs::write(dir.path().join(format!("file_{i:04}.txt")), "").unwrap();
    }
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    let (h, ws) = open(cx, common::wire(&root));
    let pane = ws.read_with(cx, |ws, _| ws.active_pane());
    for view in [
        CommandId::ViewDetails,
        CommandId::ViewList,
        CommandId::ViewTiles,
    ] {
        cx.dispatch_action(h, Run::keys(view));
        common::settle(cx, h, 3);
        pane.update(cx, |p, _| p.state.selection.reset());
        let plain = time(5, || frame(cx, h, &ws));
        pane.update(cx, |p, _| p.state.select_all());
        let selected = time(5, || frame(cx, h, &ws));
        assert_eq!(pane.read_with(cx, |p, _| p.state.selection.count()), 5000);
        assert!(
            selected < plain * 5.0,
            "{view:?}: {selected:.1} ms with all selected, {plain:.1} ms with none"
        );
    }
}

#[gpui_kit::test]
#[ignore = "a measuring tool"]
fn perf_scaling(cx: &mut TestAppContext) {
    let sizes: Vec<usize> = std::env::var("PERF_SIZES")
        .unwrap_or_else(|_| "100,1000,10000,50000".into())
        .split(',')
        .map(|s| s.parse().unwrap())
        .collect();
    println!(
        "{:>7} {:<8} {:<26} {:>9}",
        "entries", "view", "operation", "ms"
    );
    for n in sizes {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(root.join("aa_sub")).unwrap();
        for i in 0..n {
            std::fs::write(root.join(format!("file_{:06}.txt", (i * 7919) % n)), "x").unwrap();
        }
        let root = common::wire(&root);
        let (h, ws) = open(cx, root.clone());
        let pane = ws.read_with(cx, |ws, _| ws.active_pane());
        for view in [ViewMode::Details, ViewMode::List, ViewMode::Tiles] {
            let row = |op: &str, ms: f64| {
                println!("{n:>7} {:<8} {op:<26} {ms:>9.3}", format!("{view:?}"));
            };
            let set = match view {
                ViewMode::Details => CommandId::ViewDetails,
                ViewMode::List => CommandId::ViewList,
                ViewMode::Tiles => CommandId::ViewTiles,
                ViewMode::Images => CommandId::ViewImages,
            };
            cx.dispatch_action(h, Run::keys(set));
            common::settle(cx, h, 3);
            pane.update(cx, |p, _| p.state.selection.reset());
            row("frame, none selected", time(15, || frame(cx, h, &ws)));
            row(
                "arrow key + frame",
                time(15, || {
                    cx.simulate_keystrokes(h, "down");
                    frame(cx, h, &ws)
                }),
            );
            pane.update(cx, |p, _| p.state.select_all());
            row("frame, all selected", time(5, || frame(cx, h, &ws)));
            pane.update(cx, |p, _| p.state.selection.reset());
            if view == ViewMode::Details {
                row(
                    "sort click + frame",
                    time(5, || {
                        pane.update(cx, |p, cx| p.sort_by(SortField::Size, cx));
                        frame(cx, h, &ws)
                    }),
                );
                let mut on = false;
                row(
                    "filter keystroke + frame",
                    time(6, || {
                        on = !on;
                        let f = if on { "file_00" } else { "file_0" };
                        pane.update(cx, |p, cx| p.set_filter(f, cx));
                        frame(cx, h, &ws)
                    }),
                );
                pane.update(cx, |p, cx| p.set_filter("", cx));
                row(
                    "refresh (F5) + frame",
                    time(5, || {
                        pane.update(cx, |p, cx| p.refresh(cx));
                        common::settle(cx, h, 1);
                    }),
                );
                let t = Instant::now();
                std::hint::black_box(
                    explorer_gpui::model::pane::read_listing(&root)
                        .unwrap()
                        .len(),
                );
                row("scan alone", t.elapsed().as_secs_f64() * 1e3);
            }
        }
        cx.update_window(h, |_, w, _| w.remove_window()).unwrap();
        cx.run_until_parked();
    }
}
