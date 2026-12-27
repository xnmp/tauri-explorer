//! Folder changes (USER-6): a folder seen before draws its last listing at
//! once from the pane's folder cache (`model::folders`) while its read
//! reconciles it, and never a listing known to be stale; and how fast a
//! change reaches the screen, from the input that asks for a folder to the
//! first frame that draws it, on 10, 1,000 and 10,000-entry folders, first
//! visit and revisit, in each view.
//!
//! `folder_change_timing_table` (ignored; run with `--ignored --nocapture`,
//! ideally `--release`) prints the stages; `revisit_draws_within_budget`
//! keeps a revisit under a generous budget so a regression fails CI.

use crate::common;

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
    watcher: ManualWatcher,
}

fn s(p: &Path) -> String {
    common::wire(p)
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
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    fs::create_dir(root.join("start")).unwrap();
    fs::write(root.join("start").join("a.txt"), "x").unwrap();
    for (name, n) in dirs {
        populate(&root.join(name), *n);
    }
    let start = s(&root.join("start"));
    let config_dir = tempfile::tempdir().unwrap();
    let config = explorer_gpui::domain::wire::canonicalize(config_dir.path()).unwrap();
    let watcher = ManualWatcher::default();
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(Some(config.join("gpui-state.json")));
        // The app's own pool: reads run on real threads while the test
        // thread plays the UI thread.
        state.home = start.clone();
        state.watcher = Rc::new(watcher.clone());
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
        watcher,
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

fn names(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    let pane = pane(cx, fx);
    pane.read_with(cx, |p, _| {
        (0..p.state.len())
            .map(|i| explorer_gpui::domain::paths::basename(&p.state.path_at(i)).to_string())
            .collect()
    })
}

/// `start` (alpha/, a.txt) → `alpha` (inside.txt, .dot), then Back to
/// `start`.
fn visited_alpha(cx: &mut TestAppContext) -> (Fixture, PathBuf) {
    let fx = fixture(cx, &[]);
    let alpha = fx.root.join("start").join("alpha");
    fs::create_dir(&alpha).unwrap();
    fs::write(alpha.join("inside.txt"), "x").unwrap();
    fs::write(alpha.join(".dot"), "x").unwrap();
    let pane = pane(cx, &fx);
    let target = s(&alpha);
    pane.update(cx, |p, cx| p.navigate_exact(&target, cx));
    common::settle(cx, fx.handle, 3);
    assert_eq!(names(cx, &fx), ["inside.txt"]);
    run(cx, &fx, CommandId::GoBack);
    common::settle(cx, fx.handle, 3);
    assert_eq!(names(cx, &fx), ["alpha", "a.txt"]);
    (fx, alpha)
}

/// Forward to `alpha` while its watch registration hangs, so its read
/// cannot start (the pane watches a folder before it reads it): what the
/// pane draws then is what it had before the read.
fn forward_with_read_held(cx: &mut TestAppContext, fx: &Fixture, alpha: &Path) {
    fx.watcher.stall(alpha);
    run(cx, fx, CommandId::GoForward);
    cx.run_until_parked();
    frame(cx, fx);
}

/// Back/Forward to a folder seen before draws its last listing in the first
/// frame, before its read lands; the read then reconciles a change made
/// while the pane was away (Explorer/Finder style, USER-6).
#[gpui_kit::test]
fn a_revisited_folder_draws_at_once_and_its_read_reconciles(cx: &mut TestAppContext) {
    let (fx, alpha) = visited_alpha(cx);
    // Changed while nobody watched it.
    fs::write(alpha.join("later.txt"), "x").unwrap();
    forward_with_read_held(cx, &fx, &alpha);
    assert!(shows(cx, &fx, &s(&alpha)), "drawn before its read");
    assert_eq!(names(cx, &fx), ["inside.txt"], "its last listing");
    let selected = pane(cx, &fx).read_with(cx, |p, _| p.state.selected_paths());
    assert_eq!(
        selected,
        [s(&alpha.join("inside.txt"))],
        "first entry selected"
    );
    fx.watcher.release(&alpha);
    common::settle(cx, fx.handle, 3);
    assert_eq!(names(cx, &fx), ["inside.txt", "later.txt"], "reconciled");
}

/// A cached draw projects the listing with the pane's current settings:
/// hidden files turned on while away show at once.
#[gpui_kit::test]
fn a_cached_draw_follows_the_hidden_files_setting(cx: &mut TestAppContext) {
    let (fx, alpha) = visited_alpha(cx);
    run(cx, &fx, CommandId::ToggleHidden);
    common::settle(cx, fx.handle, 3);
    forward_with_read_held(cx, &fx, &alpha);
    assert_eq!(names(cx, &fx), [".dot", "inside.txt"]);
    fx.watcher.release(&alpha);
    common::settle(cx, fx.handle, 3);
}

/// A folder this app changed while the pane was away (a move, a rename in
/// another pane: `AppState::dirs_changed`) is never drawn from its stale
/// listing: the pane waits for the read, as on a first visit.
#[gpui_kit::test]
fn a_folder_changed_by_the_app_while_away_is_not_drawn_stale(cx: &mut TestAppContext) {
    let (fx, alpha) = visited_alpha(cx);
    fs::remove_file(alpha.join("inside.txt")).unwrap();
    let changed = s(&alpha);
    cx.update(|cx| AppState::dirs_changed(cx, [changed]));
    common::settle(cx, fx.handle, 3);
    forward_with_read_held(cx, &fx, &alpha);
    assert!(!shows(cx, &fx, &s(&alpha)), "no stale draw");
    assert_eq!(
        names(cx, &fx),
        ["alpha", "a.txt"],
        "the folder before, until the read"
    );
    fx.watcher.release(&alpha);
    common::settle(cx, fx.handle, 3);
    assert!(shows(cx, &fx, &s(&alpha)));
    assert!(names(cx, &fx).is_empty());
}

/// The first press on a folder row reads it ahead, so opening it draws at
/// once (before its own read lands); a row never pressed is not read.
#[gpui_kit::test]
fn a_pressed_folder_opens_at_once(cx: &mut TestAppContext) {
    let fx = fixture(cx, &[]);
    let start = fx.root.join("start");
    let (alpha, beta) = (start.join("alpha"), start.join("beta"));
    for dir in [&alpha, &beta] {
        fs::create_dir(dir).unwrap();
        fs::write(dir.join("inside.txt"), "x").unwrap();
    }
    pane(cx, &fx).update(cx, |p, cx| p.refresh(cx));
    common::settle(cx, fx.handle, 3);
    let id = gpui_kit::SharedString::from(format!("entry-{}", s(&alpha)));
    let at = cx
        .update_window(fx.handle, |_, w, _| w.try_find(id).map(|e| e.bounds()))
        .unwrap()
        .expect("row drawn")
        .center();
    let mut vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_mouse_down(at, gpui_kit::MouseButton::Left, gpui_kit::Modifiers::none());
    vcx.simulate_mouse_up(at, gpui_kit::MouseButton::Left, gpui_kit::Modifiers::none());
    common::settle(cx, fx.handle, 3);
    for (dir, drawn) in [(&alpha, true), (&beta, false)] {
        fx.watcher.stall(dir);
        let target = s(dir);
        pane(cx, &fx).update(cx, |p, cx| p.navigate_exact(&target, cx));
        cx.run_until_parked();
        frame(cx, &fx);
        assert_eq!(shows(cx, &fx, &target), drawn, "{target}");
        fx.watcher.release(dir);
        common::settle(cx, fx.handle, 3);
        assert_eq!(names(cx, &fx), ["inside.txt"]);
        run(cx, &fx, CommandId::GoBack);
        common::settle(cx, fx.handle, 3);
    }
}

/// Up into a folder drawn from the cache selects the folder it came from in
/// that first frame, as the read would.
#[gpui_kit::test]
fn up_into_a_cached_folder_selects_the_folder_left(cx: &mut TestAppContext) {
    let (fx, alpha) = visited_alpha(cx);
    let start = fx.root.join("start");
    // A folder listed before alpha, so the first entry is not the answer.
    fs::create_dir(start.join("0first")).unwrap();
    pane(cx, &fx).update(cx, |p, cx| p.refresh(cx));
    common::settle(cx, fx.handle, 3);
    // Into alpha, then Up with the read held.
    run(cx, &fx, CommandId::GoForward);
    common::settle(cx, fx.handle, 3);
    fx.watcher.stall(&start);
    pane(cx, &fx).update(cx, |p, cx| p.up(cx));
    cx.run_until_parked();
    frame(cx, &fx);
    assert!(shows(cx, &fx, &s(&start)), "drawn before its read");
    let selected = pane(cx, &fx).read_with(cx, |p, _| p.state.selected_paths());
    assert_eq!(selected, [s(&alpha)]);
    fx.watcher.release(&start);
    common::settle(cx, fx.handle, 3);
    let selected = pane(cx, &fx).read_with(cx, |p, _| p.state.selected_paths());
    assert_eq!(selected, [s(&alpha)]);
}

fn texts(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    window_texts(cx, fx.handle)
}

fn window_texts(cx: &mut TestAppContext, handle: AnyWindowHandle) -> Vec<String> {
    cx.update_window(handle, |_, w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .map(|t| t.text().to_string())
            .collect()
    })
    .unwrap()
}

fn shows_loading(cx: &mut TestAppContext, fx: &Fixture) -> bool {
    texts(cx, fx).iter().any(|t| t.starts_with("Loading"))
}

/// A window's folder read while the window was being made is in its first
/// frame, before the watched read, which then adds what changed since.
#[gpui_kit::test]
fn a_folder_listed_ahead_is_in_its_windows_first_frame(cx: &mut TestAppContext) {
    let (fx, alpha) = visited_alpha(cx);
    let start = s(&alpha);
    cx.update(|cx| AppState::list_ahead(&start, cx));
    common::settle(cx, fx.handle, 3);
    fs::write(alpha.join("later.txt"), "x").unwrap();
    fx.watcher.stall(&alpha);
    let (handle, ws) = cx.update(|cx| {
        gpui_kit::open_window(WindowOptions::default(), cx, move |w, cx| {
            cx.new(|cx| WorkspaceView::new(start, w, cx))
        })
        .expect("window")
    });
    let listed = |cx: &mut TestAppContext| {
        let pane = ws.read_with(cx, |ws, _| ws.active_pane());
        pane.read_with(cx, |p, _| {
            (0..p.state.len())
                .map(|i| p.state.row(i).unwrap().name_wire().into_owned())
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(listed(cx), ["inside.txt"]);
    fx.watcher.release(&alpha);
    common::settle(cx, handle, 3);
    assert_eq!(listed(cx), ["inside.txt", "later.txt"]);
}

/// Back into a folder seen before draws its last listing in the very first
/// frame while its read is held, in every view (USER-6): an outcome a
/// reverted cache fails however fast the disk is.
#[gpui_kit::test]
fn back_draws_the_cached_listing_in_its_first_frame(cx: &mut TestAppContext) {
    let (fx, _alpha) = visited_alpha(cx);
    let start = fx.root.join("start");
    for mode in MODES {
        run(cx, &fx, view_command(mode));
        common::settle(cx, fx.handle, 3);
        run(cx, &fx, CommandId::GoForward);
        common::settle(cx, fx.handle, 3);
        fx.watcher.stall(&start);
        pane(cx, &fx).update(cx, |p, cx| p.back(cx));
        frame(cx, &fx);
        let drawn = texts(cx, &fx);
        assert!(
            drawn.iter().any(|t| t == "a.txt") && drawn.iter().any(|t| t == "alpha"),
            "{mode:?}: {drawn:?}"
        );
        fx.watcher.release(&start);
        common::settle(cx, fx.handle, 3);
    }
}

/// A cached draw whose read hangs (a dead mount) shows the loading message
/// once the read counts as stuck (`folder_peek::STUCK_LOAD`, the WebView's
/// slow-load threshold), rather than passing the old listing off as
/// current; a folder never seen shows it after 150 ms.
#[gpui_kit::test]
fn a_cached_draw_whose_read_hangs_shows_loading(cx: &mut TestAppContext) {
    let (fx, alpha) = visited_alpha(cx);
    forward_with_read_held(cx, &fx, &alpha);
    cx.executor().advance_clock(Duration::from_secs(5));
    cx.run_until_parked();
    frame(cx, &fx);
    assert!(shows_loading(cx, &fx), "cached draw, read hung");
    fx.watcher.release(&alpha);
    common::settle(cx, fx.handle, 3);
    assert!(!shows_loading(cx, &fx));
    assert_eq!(names(cx, &fx), ["inside.txt"]);
    // The same as a folder never seen.
    run(cx, &fx, CommandId::GoBack);
    common::settle(cx, fx.handle, 3);
    let beta = fx.root.join("start").join("beta");
    fs::create_dir(&beta).unwrap();
    fx.watcher.stall(&beta);
    let b = s(&beta);
    pane(cx, &fx).update(cx, |p, cx| p.navigate_exact(&b, cx));
    cx.executor().advance_clock(Duration::from_secs(5));
    cx.run_until_parked();
    frame(cx, &fx);
    assert!(shows_loading(cx, &fx), "never seen, read hung");
    fx.watcher.release(&beta);
    common::settle(cx, fx.handle, 3);
}

/// A first visit left before its read lands blocks no later read of that
/// folder: its peek lists it (the pane's cancelled read once held the
/// folder "Loading" forever).
#[gpui_kit::test]
fn a_peek_of_a_folder_left_mid_read_lists_it(cx: &mut TestAppContext) {
    let fx = fixture(cx, &[]);
    let alpha = fx.root.join("start").join("alpha");
    fs::create_dir(&alpha).unwrap();
    fs::write(alpha.join("inside.txt"), "x").unwrap();
    pane(cx, &fx).update(cx, |p, cx| p.refresh(cx));
    common::settle(cx, fx.handle, 3);
    fx.watcher.stall(&alpha);
    let target = s(&alpha);
    pane(cx, &fx).update(cx, |p, cx| p.navigate_exact(&target, cx));
    cx.run_until_parked();
    run(cx, &fx, CommandId::GoBack);
    common::settle(cx, fx.handle, 3);
    fx.watcher.release(&alpha);
    common::settle(cx, fx.handle, 3);
    pane(cx, &fx).update(cx, |p, cx| p.toggle_peek(&target, cx));
    cx.executor().advance_clock(Duration::from_secs(1));
    common::settle(cx, fx.handle, 3);
    let listed = names(cx, &fx);
    assert!(listed.iter().any(|n| n == "inside.txt"), "{listed:?}");
}

/// DV2-R2: a folder whose first watch registration is stuck in the kernel
/// (a hard mount that never answers, since replaced at that path) lists
/// when the pane comes back to it: a stuck registration holds only its own
/// thread, never a later registration of the same path.
#[gpui_kit::test]
fn a_folder_whose_first_registration_is_stuck_lists_when_revisited(cx: &mut TestAppContext) {
    let fx = fixture(cx, &[]);
    let alpha = fx.root.join("start").join("alpha");
    fs::create_dir(&alpha).unwrap();
    fs::write(alpha.join("inside.txt"), "x").unwrap();
    pane(cx, &fx).update(cx, |p, cx| p.refresh(cx));
    common::settle(cx, fx.handle, 3);
    fx.watcher.hang(&alpha);
    let target = s(&alpha);
    pane(cx, &fx).update(cx, |p, cx| p.navigate_exact(&target, cx));
    common::settle(cx, fx.handle, 3);
    assert!(!shows(cx, &fx, &target), "its registration is stuck");
    run(cx, &fx, CommandId::GoBack);
    common::settle(cx, fx.handle, 3);
    pane(cx, &fx).update(cx, |p, cx| p.navigate_exact(&target, cx));
    common::settle(cx, fx.handle, 3);
    let listed = shows(cx, &fx, &target);
    fx.watcher.release(&alpha);
    assert!(listed, "the revisit lists the folder");
    assert_eq!(names(cx, &fx), ["inside.txt"]);
}

/// A folder renamed (or moved, or trashed) by this app while the pane was
/// away is not drawn from its old listing: the app reports the parent
/// changed, which takes the folders inside it from the cache.
#[gpui_kit::test]
fn a_folder_renamed_by_the_app_while_away_is_not_drawn(cx: &mut TestAppContext) {
    let (fx, alpha) = visited_alpha(cx);
    fs::rename(&alpha, fx.root.join("start").join("alpha2")).unwrap();
    let parent = s(&fx.root.join("start"));
    cx.update(|cx| AppState::dirs_changed(cx, [parent]));
    common::settle(cx, fx.handle, 3);
    forward_with_read_held(cx, &fx, &alpha);
    assert!(!shows(cx, &fx, &s(&alpha)), "drawn at a path that is gone");
    fx.watcher.release(&alpha);
    common::settle(cx, fx.handle, 3);
}

/// DV2-R2 for a peek that stays open. Its first watch
/// registration is stuck in the kernel (a hard mount, since replaced at
/// that path); F5 reads the open peeks again. The pane's own folder
/// recovers on F5 (its load registers again), but the peek's read awaits a
/// slot that never lands and that F5 does not replace.
#[gpui_kit::test]
fn an_open_peek_whose_first_registration_is_stuck_lists_after_f5(cx: &mut TestAppContext) {
    let fx = fixture(cx, &[]);
    let alpha = fx.root.join("start").join("alpha");
    fs::create_dir(&alpha).unwrap();
    fs::write(alpha.join("inside.txt"), "x").unwrap();
    pane(cx, &fx).update(cx, |p, cx| p.refresh(cx));
    common::settle(cx, fx.handle, 3);
    fx.watcher.hang(&alpha);
    let target = s(&alpha);
    pane(cx, &fx).update(cx, |p, cx| p.toggle_peek(&target, cx));
    cx.executor().advance_clock(Duration::from_secs(1));
    common::settle(cx, fx.handle, 3);
    let before = names(cx, &fx);
    // The mount answers again at that path; the user presses F5.
    pane(cx, &fx).update(cx, |p, cx| p.refresh(cx));
    for _ in 0..5 {
        cx.executor().advance_clock(Duration::from_secs(1));
        common::settle(cx, fx.handle, 3);
    }
    let after = names(cx, &fx);
    fx.watcher.release(&alpha);
    common::settle(cx, fx.handle, 3);
    assert!(
        after.iter().any(|n| n == "inside.txt"),
        "before F5: {before:?}; after F5: {after:?}"
    );
}

/// WATCH-1: F5, and not a mutation's reload, registers every watch the pane
/// holds anew, its folder's and an open peek's included, so a watch whose path now leads elsewhere (a
/// retargeted symlink, a mount replaced there) follows the path rather than
/// keeping the directory it registered on.
#[gpui_kit::test]
fn f5_registers_the_folders_and_open_peeks_watches_anew(cx: &mut TestAppContext) {
    let fx = fixture(cx, &[]);
    let start = fx.root.join("start");
    let alpha = start.join("alpha");
    fs::create_dir(&alpha).unwrap();
    pane(cx, &fx).update(cx, |p, cx| p.refresh(cx));
    common::settle(cx, fx.handle, 3);
    let target = s(&alpha);
    pane(cx, &fx).update(cx, |p, cx| p.toggle_peek(&target, cx));
    common::settle(cx, fx.handle, 3);
    let asked = |fx: &Fixture| (fx.watcher.asked(&start), fx.watcher.asked(&alpha));
    let before = asked(&fx);
    assert!(
        before.0 > 0 && before.1 > 0,
        "both watched first: {before:?}"
    );
    // A mutation's reload keeps the registrations it has.
    pane(cx, &fx).update(cx, |p, cx| p.refresh(cx));
    common::settle(cx, fx.handle, 3);
    assert_eq!(
        asked(&fx),
        before,
        "a mutation's reload re-registers nothing"
    );
    run(cx, &fx, CommandId::Refresh);
    common::settle(cx, fx.handle, 3);
    let after = asked(&fx);
    assert!(
        after.0 > before.0 && after.1 > before.1,
        "registrations asked before F5 {before:?}, after {after:?}"
    );
}

/// Control: the same peek closed and reopened lists (a new slot).
#[gpui_kit::test]
fn a_peek_whose_first_registration_is_stuck_lists_when_reopened(cx: &mut TestAppContext) {
    let fx = fixture(cx, &[]);
    let alpha = fx.root.join("start").join("alpha");
    fs::create_dir(&alpha).unwrap();
    fs::write(alpha.join("inside.txt"), "x").unwrap();
    pane(cx, &fx).update(cx, |p, cx| p.refresh(cx));
    common::settle(cx, fx.handle, 3);
    fx.watcher.hang(&alpha);
    let target = s(&alpha);
    pane(cx, &fx).update(cx, |p, cx| p.toggle_peek(&target, cx));
    cx.executor().advance_clock(Duration::from_secs(1));
    common::settle(cx, fx.handle, 3);
    pane(cx, &fx).update(cx, |p, cx| p.toggle_peek(&target, cx));
    common::settle(cx, fx.handle, 3);
    pane(cx, &fx).update(cx, |p, cx| p.toggle_peek(&target, cx));
    for _ in 0..5 {
        cx.executor().advance_clock(Duration::from_secs(1));
        common::settle(cx, fx.handle, 3);
    }
    let after = names(cx, &fx);
    fx.watcher.release(&alpha);
    common::settle(cx, fx.handle, 3);
    assert!(after.iter().any(|n| n == "inside.txt"), "{after:?}");
}

/// USER-6: a folder pressed before its peek opens (a
/// caretless double-click, a row-click toggle) was being read since the
/// press. A read slower than the press-to-toggle gap must not be thrown
/// away and started again when the peek opens: the peek lists when the
/// press's read lands. A file made after that read began, before the
/// peek's watch, shows too: the watch reads again when it lands.
#[gpui_kit::test]
fn a_peek_opened_after_a_press_lists_when_the_press_read_lands(cx: &mut TestAppContext) {
    let fx = fixture(cx, &[]);
    let alpha = fx.root.join("start").join("alpha");
    fs::create_dir(&alpha).unwrap();
    fs::write(alpha.join("inside.txt"), "x").unwrap();
    pane(cx, &fx).update(cx, |p, cx| p.refresh(cx));
    common::settle(cx, fx.handle, 3);
    // Every listing takes 300 ms (a slow folder or mount).
    cx.update(|cx| cx.global_mut::<AppState>().listing_latency = Duration::from_millis(300));
    let id = gpui_kit::SharedString::from(format!("entry-{}", s(&alpha)));
    let at = cx
        .update_window(fx.handle, |_, w, _| w.try_find(id).map(|e| e.bounds()))
        .unwrap()
        .expect("row drawn")
        .center();
    let mut vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_mouse_down(at, gpui_kit::MouseButton::Left, gpui_kit::Modifiers::none());
    vcx.simulate_mouse_up(at, gpui_kit::MouseButton::Left, gpui_kit::Modifiers::none());
    common::settle(cx, fx.handle, 3);
    cx.executor().advance_clock(Duration::from_millis(100));
    common::settle(cx, fx.handle, 3);
    fs::write(alpha.join("late.txt"), "x").unwrap();
    let target = s(&alpha);
    pane(cx, &fx).update(cx, |p, cx| p.toggle_peek(&target, cx));
    common::settle(cx, fx.handle, 3);
    // 320 ms after the press: the press's read has landed.
    cx.executor().advance_clock(Duration::from_millis(220));
    common::settle(cx, fx.handle, 3);
    let listed = names(cx, &fx);
    cx.executor().advance_clock(Duration::from_secs(2));
    common::settle(cx, fx.handle, 3);
    let later = names(cx, &fx);
    assert!(
        listed.iter().any(|n| n == "inside.txt"),
        "at +320 ms: {listed:?}; at +2.3 s: {later:?}"
    );
    assert!(later.iter().any(|n| n == "late.txt"), "{later:?}");
}

/// The folder-load spinner's box (`FileList.svelte`'s `.status .spinner`),
/// when one is drawn.
fn folder_spinner(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
) -> Option<Bounds<gpui_kit::Pixels>> {
    let id = gpui_kit::SharedString::from("folder-loading-spinner");
    cx.update_window(handle, |_, w, _| w.try_find(id).map(|e| e.bounds()))
        .unwrap()
}

fn advance(cx: &mut TestAppContext, ms: u64) {
    cx.executor().advance_clock(Duration::from_millis(ms));
    cx.run_until_parked();
}

/// AUD-8b (`FileList.svelte:84-90,513-518`): a folder never seen draws
/// nothing for its first 150 ms (a first window's pane is blank, a pane
/// leaving a folder keeps it), then the 24px spinner over "Loading...";
/// a revisit drawn from the folder cache keeps its listing while a slow
/// read reconciles it, never flashing the spinner.
#[gpui_kit::test]
fn the_folder_spinner_turns_only_for_a_slow_first_visit(cx: &mut TestAppContext) {
    let (fx, alpha) = visited_alpha(cx);
    // A revisit whose read takes a second: the cached listing throughout.
    forward_with_read_held(cx, &fx, &alpha);
    for _ in 0..10 {
        advance(cx, 100);
        frame(cx, &fx);
        let drawn = texts(cx, &fx);
        assert!(drawn.iter().any(|t| t == "inside.txt"), "{drawn:?}");
        assert!(
            !shows_loading(cx, &fx),
            "a revisit flashed Loading: {drawn:?}"
        );
        assert_eq!(folder_spinner(cx, fx.handle), None);
    }
    fx.watcher.release(&alpha);
    common::settle(cx, fx.handle, 3);
    run(cx, &fx, CommandId::GoBack);
    common::settle(cx, fx.handle, 3);
    // A folder never seen: the old folder for 150 ms, then the spinner.
    let beta = fx.root.join("start").join("beta");
    fs::create_dir(&beta).unwrap();
    fs::write(beta.join("b.txt"), "x").unwrap();
    fx.watcher.stall(&beta);
    let b = s(&beta);
    pane(cx, &fx).update(cx, |p, cx| p.navigate_exact(&b, cx));
    advance(cx, 100);
    frame(cx, &fx);
    assert!(!shows_loading(cx, &fx));
    assert_eq!(folder_spinner(cx, fx.handle), None);
    advance(cx, 100);
    frame(cx, &fx);
    assert!(shows_loading(cx, &fx), "{:?}", texts(cx, &fx));
    let spinner = folder_spinner(cx, fx.handle).expect("the spinner turns");
    assert_eq!(
        (spinner.size.width, spinner.size.height),
        (px(24.), px(24.))
    );
    fx.watcher.release(&beta);
    common::settle(cx, fx.handle, 3);
    assert!(!shows_loading(cx, &fx));
    assert_eq!(folder_spinner(cx, fx.handle), None);
    assert_eq!(names(cx, &fx), ["b.txt"]);
    // A new window's first folder: blank, then the spinner.
    let gamma = fx.root.join("gamma");
    fs::create_dir(&gamma).unwrap();
    fx.watcher.stall(&gamma);
    let g = s(&gamma);
    let (second, _) = cx.update(|cx| {
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(px(1280.), px(800.)),
            })),
            ..Default::default()
        };
        gpui_kit::open_window(opts, cx, move |w, cx| {
            cx.new(|cx| WorkspaceView::new(g, w, cx))
        })
        .expect("window")
    });
    advance(cx, 100);
    cx.update_window(second, |_, w, cx| w.render_frame(cx))
        .unwrap();
    let drawn = window_texts(cx, second);
    assert!(!drawn.iter().any(|t| t == "Loading..."), "{drawn:?}");
    assert_eq!(folder_spinner(cx, second), None);
    advance(cx, 100);
    cx.update_window(second, |_, w, cx| w.render_frame(cx))
        .unwrap();
    let drawn = window_texts(cx, second);
    assert!(drawn.iter().any(|t| t == "Loading..."), "{drawn:?}");
    assert!(folder_spinner(cx, second).is_some());
    fx.watcher.release(&gamma);
    common::settle(cx, second, 3);
}

/// `LN:local-mutation-lifetime`: a folder created in A while the pane is
/// already heading for B settles with A (it exists, and A lists it when
/// revisited), never in B's listing or selection, and B's own watch still
/// hears external writes.
#[gpui_kit::test]
fn a_create_settling_after_leaving_its_folder_stays_with_that_folder(cx: &mut TestAppContext) {
    let fx = fixture(cx, &[]);
    let (a, b) = (fx.root.join("start"), fx.root.join("beta"));
    fs::create_dir(&b).unwrap();
    fs::write(b.join("b.txt"), "x").unwrap();

    run(cx, &fx, CommandId::NewFolder);
    common::settle(cx, fx.handle, 3);
    cx.update_window(fx.handle, |_, w, cx| {
        w.input("made", cx);
        w.press("enter", cx);
    })
    .unwrap();
    // Away at once: the create has not settled yet.
    fx.ws.update(cx, |ws, cx| ws.navigate_active(&s(&b), cx));
    for _ in 0..500 {
        common::settle(cx, fx.handle, 3);
        if a.join("made").is_dir() && shows(cx, &fx, &s(&b)) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(a.join("made").is_dir(), "the folder was created in A");
    assert!(!b.join("made").exists());
    assert_eq!(names(cx, &fx), ["b.txt"], "B's listing is B's own");
    let selected = pane(cx, &fx).read_with(cx, |p, _| p.state.selected_entries());
    assert!(
        selected.iter().all(|(path, _)| !path.ends_with("/made")),
        "A's new folder is not selected in B: {selected:?}"
    );

    fs::write(b.join("c.txt"), "x").unwrap();
    fx.watcher.changed(&b);
    cx.executor().advance_clock(Duration::from_secs(1));
    common::settle(cx, fx.handle, 3);
    assert_eq!(
        names(cx, &fx),
        ["b.txt", "c.txt"],
        "B still hears external writes"
    );

    fx.ws.update(cx, |ws, cx| ws.navigate_active(&s(&a), cx));
    common::settle(cx, fx.handle, 3);
    assert!(
        names(cx, &fx).contains(&"made".to_string()),
        "A lists what was created in it: {:?}",
        names(cx, &fx)
    );
}
