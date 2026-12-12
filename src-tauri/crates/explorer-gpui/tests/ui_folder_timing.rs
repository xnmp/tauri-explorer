//! How fast a folder change reaches the screen (USER-6): from the input
//! that asks for a folder to the first frame that draws it, on 10, 1,000
//! and 10,000-entry folders, first visit and revisit, in each view.
//!
//! `folder_change_timing_table` (ignored; run with `--ignored --nocapture`,
//! ideally `--release`) prints the stages; `revisit_draws_within_budget`
//! keeps a revisit under a generous budget so a regression fails CI.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use explorer_core::{OsVfs, PaneModel, ScanMode, ScanOptions, SortSpec, Vfs};
use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::domain::navigation::ViewMode;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::pane::PaneView;
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, Bounds, Entity, Point, TestAppContext,
    WindowBounds, WindowOptions,
};
use tempfile::TempDir;

const SIZES: [usize; 3] = [10, 1_000, 10_000];
const MODES: [ViewMode; 3] = [ViewMode::Details, ViewMode::List, ViewMode::Tiles];

struct Fixture {
    _dir: TempDir,
    _config_dir: TempDir,
    root: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
}

fn s(p: &Path) -> String {
    explorer_gpui::domain::wire::to_wire(p)
}

/// A folder of `count` entries: one in twenty a small PNG (Tiles draws
/// its thumbnail), one in fifty a folder, the rest Markdown files.
fn populate(dir: &Path, count: usize) {
    fs::create_dir_all(dir).unwrap();
    let png = {
        let img = image::RgbImage::from_pixel(32, 32, image::Rgb([200, 80, 40]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    };
    for i in 0..count {
        if i % 50 == 1 {
            fs::create_dir(dir.join(format!("sub-{i:05}"))).unwrap();
        } else if i % 20 == 0 {
            fs::write(dir.join(format!("img-{i:05}.png")), &png).unwrap();
        } else {
            fs::write(dir.join(format!("file-{i:05}.md")), "x").unwrap();
        }
    }
}

/// A window on `start`, beside folders `dirs` (name, entry count).
fn fixture(cx: &mut TestAppContext, dirs: &[(String, usize)]) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(dir.path()).unwrap();
    fs::create_dir(root.join("start")).unwrap();
    fs::write(root.join("start").join("a.txt"), "x").unwrap();
    for (name, n) in dirs {
        populate(&root.join(name), *n);
    }
    let start = s(&root.join("start"));
    let config_dir = tempfile::tempdir().unwrap();
    let config = fs::canonicalize(config_dir.path()).unwrap();
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(Some(config.join("gpui-state.json")));
        // The app's own pool: reads run on real threads while the test
        // thread plays the UI thread.
        state.home = start.clone();
        state.watcher = Rc::new(ManualWatcher::default());
        state.config_watcher =
            Rc::new(explorer_gpui::model::config_watch::ManualConfigWatcher::default());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        ui::init(state, cx);
        cx.set_reduce_motion(true);
        let bounds = Bounds {
            origin: Point::default(),
            size: size(px(1280.), px(800.)),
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
        _config_dir: config_dir,
        root,
        handle,
        ws,
    };
    common::settle(cx, fx.handle, 3);
    fx
}

fn pane(cx: &mut TestAppContext, fx: &Fixture) -> Entity<PaneView> {
    fx.ws.read_with(cx, |ws, _| ws.active_pane())
}

fn shows(cx: &mut TestAppContext, fx: &Fixture, path: &str) -> bool {
    let pane = pane(cx, fx);
    pane.read_with(cx, |p, _| {
        p.state.listing().is_some_and(|l| l.path_wire() == path)
    })
}

fn frame(cx: &mut TestAppContext, fx: &Fixture) {
    cx.update_window(fx.handle, |_, w, cx| w.render_frame(cx))
        .unwrap();
}

/// One folder change, timed from the input to the first frame drawing
/// `target`'s listing.
#[derive(Debug, Clone, Copy, Default)]
struct Change {
    /// The input's own handling, up to the pane asking for the folder.
    input: Duration,
    /// From then until the listing is the pane's (read, stat, sort).
    listed: Duration,
    /// The frame that draws it (layout, prepaint, paint).
    frame: Duration,
    /// Click to that frame.
    total: Duration,
}

/// Runs `input`, then the scheduler one task at a time until the pane
/// lists `target` (work queued behind that is not counted: the app runs it
/// after the frame), then draws a frame.
fn timed(
    cx: &mut TestAppContext,
    fx: &Fixture,
    target: &Path,
    input: impl FnOnce(&mut TestAppContext),
) -> Change {
    let target = s(target);
    let t0 = Instant::now();
    input(cx);
    let t_input = t0.elapsed();
    let mut rounds = 0;
    while !shows(cx, fx, &target) {
        rounds += 1;
        assert!(rounds < 100_000, "the folder never listed");
        if !cx.executor().tick() {
            // The UI thread idles until a read on the pool lands.
            std::thread::sleep(Duration::from_micros(20));
        }
    }
    let listed = t0.elapsed();
    let t1 = Instant::now();
    frame(cx, fx);
    let frame_t = t1.elapsed();
    Change {
        input: t_input,
        listed: listed - t_input,
        frame: frame_t,
        total: t0.elapsed(),
    }
}

fn run(cx: &mut TestAppContext, fx: &Fixture, id: CommandId) {
    cx.dispatch_action(fx.handle, Run::keys(id));
}

fn view_command(mode: ViewMode) -> CommandId {
    match mode {
        ViewMode::Details => CommandId::ViewDetails,
        ViewMode::List => CommandId::ViewList,
        ViewMode::Tiles => CommandId::ViewTiles,
    }
}

/// A first visit (navigate), Back to the start, and a revisit (Forward),
/// each timed; the pane settles between them.
fn visit_and_revisit(
    cx: &mut TestAppContext,
    fx: &Fixture,
    mode: ViewMode,
    dir: &Path,
) -> (Change, Change) {
    run(cx, fx, view_command(mode));
    common::settle(cx, fx.handle, 3);
    let pane = pane(cx, fx);
    let target = s(dir);
    let first = timed(cx, fx, dir, |cx| {
        pane.update(cx, |p, cx| p.navigate_exact(&target, cx));
    });
    common::settle(cx, fx.handle, 3);
    run(cx, fx, CommandId::GoBack);
    common::settle(cx, fx.handle, 3);
    // Both inputs reach the pane as its handlers call it; a dispatched
    // action would run the scheduler before returning.
    let revisit = timed(cx, fx, dir, |cx| pane.update(cx, |p, cx| p.forward(cx)));
    common::settle(cx, fx.handle, 3);
    run(cx, fx, CommandId::GoBack);
    common::settle(cx, fx.handle, 3);
    (first, revisit)
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

/// The stages a listing passes through off the UI: the directory read
/// (`getdents`), the per-entry stat, the sort and filter, and the icon
/// lookup for every row.
fn stages(dir: &Path) -> [Duration; 4] {
    let wire = s(dir);
    let best = |f: &dyn Fn() -> Duration| (0..5).map(|_| f()).min().unwrap();
    let read = best(&|| {
        let t = Instant::now();
        let options = ScanOptions {
            mode: ScanMode::LazyName,
            ..ScanOptions::default()
        };
        OsVfs.scan_dir(&wire, &options).unwrap();
        t.elapsed()
    });
    let full = best(&|| {
        let t = Instant::now();
        OsVfs.scan_dir(&wire, &ScanOptions::default()).unwrap();
        t.elapsed()
    });
    let (arena, _) = OsVfs.scan_dir(&wire, &ScanOptions::default()).unwrap();
    let arena = Arc::new(arena);
    let sort = best(&|| {
        let t = Instant::now();
        PaneModel::new(
            Arc::clone(&arena),
            SortSpec::default(),
            false,
            String::new(),
        );
        t.elapsed()
    });
    let names: Vec<String> = (0..arena.len() as u32)
        .filter_map(|i| arena.row(i))
        .map(|r| explorer_gpui::domain::wire::display(&r.name_wire()))
        .collect();
    let icons = best(&|| {
        let t = Instant::now();
        for name in &names {
            let id = explorer_gpui::domain::file_icons::file_identity(name);
            std::hint::black_box(explorer_gpui::domain::file_icons::material_svg(id));
        }
        t.elapsed()
    });
    [read, full.saturating_sub(read), sort, icons]
}

/// The table in `docs/handoffs/gpui-2026-12-13/user6-notes.md`.
#[gpui_kit::test]
#[ignore = "measurement; run with --ignored --nocapture"]
fn folder_change_timing_table(cx: &mut TestAppContext) {
    // A first visit must be one: each view gets its own folders, and a
    // warm-up set primes GPUI's text and sprite caches.
    let mut dirs = Vec::new();
    for n in SIZES {
        dirs.push((format!("warm{n}"), n));
        for mode in MODES {
            dirs.push((format!("{mode:?}{n}"), n));
        }
    }
    let fx = fixture(cx, &dirs);
    let profile = if cfg!(debug_assertions) {
        "dev"
    } else {
        "release"
    };
    println!("profile: {profile}");
    println!("entries | read | stat | sort | icons  (ms, best of 5)");
    for n in SIZES {
        let [read, stat, sort, icons] = stages(&fx.root.join(format!("warm{n}")));
        println!(
            "{n:>6} | {:.2} | {:.2} | {:.2} | {:.2}",
            ms(read),
            ms(stat),
            ms(sort),
            ms(icons)
        );
    }
    println!("view    | entries | visit  | input | listed | frame | total || revisit input | listed | frame | total  (ms)");
    for mode in MODES {
        for n in SIZES {
            visit_and_revisit(cx, &fx, mode, &fx.root.join(format!("warm{n}")));
            let dir = fx.root.join(format!("{mode:?}{n}"));
            let (first, revisit) = visit_and_revisit(cx, &fx, mode, &dir);
            println!(
                "{:<7} | {n:>7} | {:.2} | {:.2} | {:.2} | {:.2} || {:.2} | {:.2} | {:.2} | {:.2}",
                format!("{mode:?}"),
                ms(first.input),
                ms(first.listed),
                ms(first.frame),
                ms(first.total),
                ms(revisit.input),
                ms(revisit.listed),
                ms(revisit.frame),
                ms(revisit.total),
            );
        }
    }
}

/// Click to the first frame of a revisited 10,000-entry folder, in each
/// view, stays within a budget generous enough for a loaded CI runner in
/// the dev profile (measured: about 20 ms there, 15 ms in release; notes
/// in `docs/handoffs/gpui-2026-12-13/user6-notes.md`). The best of three
/// revisits counts, so one descheduled run does not fail it.
#[gpui_kit::test]
fn revisit_draws_within_budget(cx: &mut TestAppContext) {
    const BUDGET: Duration = Duration::from_millis(300);
    let fx = fixture(cx, &[("big".to_string(), 10_000)]);
    let dir = fx.root.join("big");
    for mode in MODES {
        let best = (0..3)
            .map(|_| visit_and_revisit(cx, &fx, mode, &dir).1.total)
            .min()
            .unwrap();
        assert!(
            best < BUDGET,
            "{mode:?}: a revisit took {best:?} from the click to its frame"
        );
    }
}
