//! Headless UI tests for thumbnails in Details and List rows (#1465,
//! `e2e/row-thumbnails.spec.ts`): real images in a real temp dir, made by
//! the shared platform service into a private cache. Each test asserts what
//! the user sees: the decoded picture in a 48px box, the icon fallback, the
//! taller rows on their pitch, and the keyboard cursor moving one row.

use crate::common;

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::domain::settings::Settings;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, Bounds, ElementId, Entity, Pixels, Point,
    RenderImage, SharedString, TestAppContext, WindowBounds, WindowOptions,
};
use serde_json::Value;
use tempfile::TempDir;

struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    config: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
}

/// The shared thumbnail service writes its disk cache under
/// `XDG_CACHE_HOME`: a private directory, so tests never touch the user's.
fn private_cache() {
    static HOME: std::sync::Once = std::sync::Once::new();
    HOME.call_once(|| {
        std::env::set_var(
            "XDG_CACHE_HOME",
            Path::new(env!("CARGO_TARGET_TMPDIR")).join("xdg-cache"),
        );
    });
}

fn png(path: &Path, rgb: [u8; 3]) {
    image::RgbImage::from_pixel(64, 64, image::Rgb(rgb))
        .save(path)
        .unwrap();
}

const RED: [u8; 3] = [230, 20, 20];
const GREEN: [u8; 3] = [20, 200, 20];
const BLUE: [u8; 3] = [20, 20, 230];

/// root/{vacation/, notes.txt, photo1.png, photo2.png, screenshot.png,
/// z000.txt .. z039.txt}: enough rows to scroll and to fill List columns.
fn fixture(cx: &mut TestAppContext, settings: impl FnOnce(&mut Settings)) -> Fixture {
    private_cache();
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let base = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    let root = base.join("Pictures");
    let config = base.join("config");
    fs::create_dir_all(root.join("vacation")).unwrap();
    fs::create_dir_all(&config).unwrap();
    // Not empty, so the folder is not ghosted.
    fs::write(root.join("vacation").join("beach.txt"), "x").unwrap();
    fs::write(root.join("notes.txt"), "notes").unwrap();
    png(&root.join("photo1.png"), RED);
    png(&root.join("photo2.png"), GREEN);
    png(&root.join("screenshot.png"), BLUE);
    for i in 0..40 {
        fs::write(root.join(format!("z{i:03}.txt")), "").unwrap();
    }
    let start = wire(&root);
    let store = config.join("gpui-state.json");
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(Some(store));
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(ManualWatcher::default());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        settings(&mut state.settings);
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
        config,
        handle,
        ws,
    };
    settle(cx, &fx);
    fx
}

fn settle(cx: &mut TestAppContext, fx: &Fixture) {
    common::settle(cx, fx.handle, 3);
}

/// Settles until `done` holds, for up to 10 s of real time: thumbnails are
/// made on the platform runtime, off GPUI's test scheduler.
fn wait_for(
    cx: &mut TestAppContext,
    fx: &Fixture,
    what: &str,
    mut done: impl FnMut(&mut TestAppContext) -> bool,
) {
    for _ in 0..1000 {
        settle(cx, fx);
        if done(cx) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("timed out waiting for {what}");
}

fn wire(p: &Path) -> String {
    common::wire(p)
}

fn path(fx: &Fixture, name: &str) -> String {
    wire(&fx.root.join(name))
}

fn find(cx: &mut TestAppContext, fx: &Fixture, id: impl Into<ElementId>) -> Option<Bounds<Pixels>> {
    let id = id.into();
    cx.update_window(fx.handle, move |_, w, _| w.try_find(id).map(|e| e.bounds()))
        .unwrap()
}

fn entry(fx: &Fixture, name: &str) -> SharedString {
    SharedString::from(format!("entry-{}", path(fx, name)))
}

fn row(cx: &mut TestAppContext, fx: &Fixture, name: &str) -> Bounds<Pixels> {
    find(cx, fx, entry(fx, name)).unwrap_or_else(|| panic!("{name}'s row is drawn"))
}

/// The listed position of `name` (row thumbnails are addressed by it).
fn pos(cx: &mut TestAppContext, fx: &Fixture, name: &str) -> usize {
    let want = path(fx, name);
    fx.ws.read_with(cx, |ws, cx| {
        let state = &ws.active_pane().read(cx).state;
        (0..state.len())
            .find(|&i| state.path_at(i) == want)
            .expect("listed")
    })
}

fn thumb(cx: &mut TestAppContext, fx: &Fixture, name: &str) -> Option<Bounds<Pixels>> {
    let at = pos(cx, fx, name);
    find(cx, fx, ("row-thumb", at))
}

fn list_bounds(cx: &mut TestAppContext, fx: &Fixture) -> Bounds<Pixels> {
    let id = fx.ws.read_with(cx, |ws, cx| ws.active_pane().read(cx).id);
    find(cx, fx, SharedString::from(format!("pane-{id}"))).expect("the list")
}

fn cursor(cx: &mut TestAppContext, fx: &Fixture) -> Option<String> {
    fx.ws.read_with(cx, |ws, cx| {
        ws.active_pane()
            .read(cx)
            .state
            .selection
            .cursor()
            .map(str::to_string)
    })
}

fn keys(cx: &mut TestAppContext, fx: &Fixture, keystrokes: &str) {
    cx.simulate_keystrokes(fx.handle, keystrokes);
    settle(cx, fx);
}

fn click_id(cx: &mut TestAppContext, fx: &Fixture, id: &str) {
    let id = SharedString::from(id.to_string());
    cx.update_window(fx.handle, |_, w, cx| w.click(id, cx))
        .unwrap();
    settle(cx, fx);
}

/// Turns the setting on or off through the Settings dialog, as a user does.
fn set_row_thumbnails(cx: &mut TestAppContext, fx: &Fixture, on: bool) {
    keys(cx, fx, "ctrl-,");
    // Search for the row: the Appearance section is taller than the window.
    cx.simulate_input(fx.handle, "thumbnails in details");
    settle(cx, fx);
    let now = fx
        .ws
        .read_with(cx, |_, cx| AppState::get(cx).settings.row_thumbnails);
    if now != on {
        click_id(cx, fx, "setting-toggle-row-thumbnails");
    }
    // The first Escape clears the search, the second closes Settings.
    keys(cx, fx, "escape");
    keys(cx, fx, "escape");
    assert!(
        fx.ws.read_with(cx, |ws, _| ws.overlay().is_none()),
        "Settings closed"
    );
}

fn settings_file(fx: &Fixture) -> Value {
    serde_json::from_slice(&fs::read(fx.config.join("settings.json")).unwrap()).unwrap()
}

fn thumbs(cx: &mut TestAppContext, fx: &Fixture, name: &str) -> Vec<Arc<RenderImage>> {
    let p = path(fx, name);
    cx.update(|cx| ui::thumbnails::ready_for_path(&p, cx))
}

/// The centre pixel's RGB (the frame is BGRA).
fn centre_rgb(image: &RenderImage) -> [u8; 3] {
    let size = image.size(0);
    let (w, h) = (size.width.0 as usize, size.height.0 as usize);
    let bytes = image.as_bytes(0).expect("frame");
    let i = ((h / 2) * w + w / 2) * 4;
    [bytes[i + 2], bytes[i + 1], bytes[i]]
}

fn near_rgb(a: [u8; 3], b: [u8; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 24)
}

fn near(a: Pixels, b: f32) -> bool {
    (f32::from(a) - b).abs() < 0.5
}

/// `name`'s row shows its decoded picture in a 48px box inside the row.
fn expect_decoded(cx: &mut TestAppContext, fx: &Fixture, name: &str, rgb: [u8; 3]) {
    wait_for(cx, fx, &format!("{name}'s thumbnail"), |cx| {
        thumb(cx, fx, name).is_some()
    });
    let b = thumb(cx, fx, name).unwrap();
    assert!(
        near(b.size.width, 48.) && near(b.size.height, 48.),
        "{name}: a 48px thumbnail box: {b:?}"
    );
    let r = row(cx, fx, name);
    assert!(
        r.contains(&b.origin)
            && r.contains(&(b.origin + b.size.into() - Point::new(px(1.), px(1.)))),
        "{name}: inside its row: {b:?} in {r:?}"
    );
    // The micro layer can show first; the decoded picture lands over it.
    wait_for(cx, fx, &format!("{name}: the decoded picture"), |cx| {
        thumbs(cx, fx, name)
            .iter()
            .any(|i| near_rgb(centre_rgb(i), rgb))
    });
}

/// The first `n` rows from `names`: each `height` tall, laid out `pitch`
/// apart, spanning at least `span` of the list's width.
fn expect_pitch(
    cx: &mut TestAppContext,
    fx: &Fixture,
    names: &[&str],
    height: f32,
    pitch: f32,
    span: f32,
) {
    let list = list_bounds(cx, fx);
    let mut tops = Vec::new();
    for name in names {
        let r = row(cx, fx, name);
        assert!(
            near(r.size.height, height),
            "{name}: {height}px tall: {r:?}"
        );
        assert!(
            f32::from(r.size.width) >= f32::from(list.size.width) * span,
            "{name} spans its container: {r:?} in {list:?}"
        );
        // Details rows may run past a narrow pane (the grid scrolls
        // sideways); they never start outside it.
        assert!(
            r.left() >= list.left() - px(1.),
            "{name} starts in the list"
        );
        tops.push(f32::from(r.top()));
    }
    tops.sort_by(f32::total_cmp);
    for w in tops.windows(2) {
        assert!(
            (w[1] - w[0] - pitch).abs() < 0.5,
            "rows sit on a {pitch}px pitch: {tops:?}"
        );
    }
}

#[gpui_kit::test]
fn details_rows_show_thumbnails_at_58px_and_turning_it_off_restores_32px(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_| {});
    let names = ["notes.txt", "photo1.png", "photo2.png", "screenshot.png"];
    assert!(thumb(cx, &fx, "photo1.png").is_none());
    expect_pitch(cx, &fx, &names, 32., 32., 0.9);

    set_row_thumbnails(cx, &fx, true);
    assert_eq!(settings_file(&fx)["rowThumbnails"], Value::Bool(true));
    expect_decoded(cx, &fx, "photo1.png", RED);
    expect_decoded(cx, &fx, "photo2.png", GREEN);
    expect_decoded(cx, &fx, "screenshot.png", BLUE);
    // A folder and a text file keep their icon, enlarged to the box; they
    // never ask for a thumbnail.
    for name in ["vacation", "notes.txt"] {
        assert!(thumb(cx, &fx, name).is_none(), "{name} has no thumbnail");
        let icon = find(
            cx,
            &fx,
            SharedString::from(format!("icon-{}", path(&fx, name))),
        )
        .expect("its icon box");
        assert!(
            near(icon.size.width, 48.) && near(icon.size.height, 48.),
            "{name}: icon box {icon:?}"
        );
    }
    // Every row is one taller height on that pitch, so the cursor, marquee
    // and virtual rows (index × height) stay exact.
    expect_pitch(cx, &fx, &names, 58., 58., 0.9);

    // Columns stay aligned with the header: the Date cell sits under it.
    let header = find(cx, &fx, "col-cell-1").expect("the Date header");
    let date = find(
        cx,
        &fx,
        SharedString::from(format!("date-{}", path(&fx, "photo1.png"))),
    )
    .expect("photo1's Date cell");
    assert!(
        (f32::from(date.left()) - f32::from(header.left())).abs() < 20.,
        "{date:?} under {header:?}"
    );

    // The keyboard cursor still moves one row at a time.
    click_id(cx, &fx, &entry(&fx, "photo1.png"));
    keys(cx, &fx, "down");
    assert_eq!(cursor(cx, &fx), Some(path(&fx, "photo2.png")));
    // And the list scrolls on the new pitch: the last row is revealed.
    keys(cx, &fx, "ctrl-end");
    assert_eq!(cursor(cx, &fx), Some(path(&fx, "z039.txt")));
    let last = row(cx, &fx, "z039.txt");
    let list = list_bounds(cx, &fx);
    assert!(
        last.top() >= list.top() && last.bottom() <= list.bottom() + px(1.),
        "the last row is on screen: {last:?} in {list:?}"
    );
    keys(cx, &fx, "ctrl-home");

    set_row_thumbnails(cx, &fx, false);
    assert_eq!(settings_file(&fx)["rowThumbnails"], Value::Bool(false));
    assert!(thumb(cx, &fx, "photo1.png").is_none());
    expect_pitch(cx, &fx, &names, 32., 32., 0.9);
}

#[gpui_kit::test]
fn column_flow_list_shows_thumbnails_in_62px_slots(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_| {});
    cx.dispatch_action(fx.handle, Run::keys(CommandId::ViewList));
    settle(cx, &fx);
    let names = ["notes.txt", "photo1.png", "photo2.png", "screenshot.png"];
    expect_pitch(cx, &fx, &names, 26., 30., 0.0);

    set_row_thumbnails(cx, &fx, true);
    expect_decoded(cx, &fx, "photo1.png", RED);
    expect_decoded(cx, &fx, "screenshot.png", BLUE);
    expect_pitch(cx, &fx, &names, 58., 62., 0.0);
    // Columns hold as many 62px slots as fit: no drawn entry runs past the
    // list's bottom edge.
    let list = list_bounds(cx, &fx);
    for i in 0..40 {
        if let Some(r) = find(cx, &fx, entry(&fx, &format!("z{i:03}.txt"))) {
            assert!(
                r.bottom() <= list.bottom(),
                "z{i:03}.txt fits its column: {r:?} in {list:?}"
            );
        }
    }

    click_id(cx, &fx, &entry(&fx, "photo1.png"));
    keys(cx, &fx, "down");
    assert_eq!(cursor(cx, &fx), Some(path(&fx, "photo2.png")));
}

#[gpui_kit::test]
fn classic_list_shows_thumbnails_on_a_62px_pitch(cx: &mut TestAppContext) {
    let fx = fixture(cx, |s| {
        s.folder_peek = false;
        s.view_mode = "list".into();
        s.list_view_columns = 1;
        s.row_thumbnails = true;
    });
    expect_decoded(cx, &fx, "photo1.png", RED);
    let names = ["notes.txt", "photo1.png", "photo2.png", "screenshot.png"];
    expect_pitch(cx, &fx, &names, 58., 62., 0.9);
    click_id(cx, &fx, &entry(&fx, "photo1.png"));
    keys(cx, &fx, "down");
    assert_eq!(cursor(cx, &fx), Some(path(&fx, "photo2.png")));
}
