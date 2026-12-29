//! Headless UI tests for the Images view (#2467): photos in their own
//! proportions in rows that fill the pane, under day headings while sorted
//! by date. Real photos in a real temp dir, some with the EXIF block a
//! camera writes.

use crate::common;

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, UNIX_EPOCH};

use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::domain::navigation::ViewMode;
use explorer_gpui::domain::paths::basename;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::workspace::WorkspaceView;
use explorer_platform::exif::fixture::with_exif;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    point, px, size, AnyWindowHandle, AppContext as _, Bounds, Entity, InputEvent as _, Modifiers,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, SharedString,
    TestAppContext, WindowBounds, WindowOptions,
};
use tempfile::TempDir;

struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    store: PathBuf,
    watcher: ManualWatcher,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
}

/// Noon UTC on a day of June 2024, seconds since 1970.
fn june(day: u64) -> u64 {
    1_717_243_200 + (day - 1) * 86_400
}

/// A photo stored `width` by `height`, last modified on `day` of June.
fn photo(path: &Path, (width, height): (u32, u32), exif: Option<(u16, Option<&str>)>, day: u64) {
    let shade = (path.as_os_str().len() * 37 % 200) as u8;
    let picture = image::RgbImage::from_pixel(width, height, image::Rgb([shade, 120, 200]));
    picture.save(path).unwrap();
    if let Some((orientation, taken)) = exif {
        let jpeg = fs::read(path).unwrap();
        fs::write(path, with_exif(&jpeg, orientation, taken)).unwrap();
    }
    let file = fs::File::options().write(true).open(path).unwrap();
    file.set_modified(UNIX_EPOCH + Duration::from_secs(june(day)))
        .unwrap();
}

/// trip/ with photos whose dates taken disagree with their modified dates,
/// as copied photos' do, and other/ without any.
fn trip(root: &Path) {
    let trip = root.join("trip");
    fs::create_dir_all(&trip).unwrap();
    fs::create_dir_all(root.join("other")).unwrap();
    let taken = |at| Some((1, Some(at)));
    photo(
        &trip.join("a.jpg"),
        (300, 200),
        taken("2024:06:03 10:00:00"),
        20,
    );
    photo(
        &trip.join("b.jpg"),
        (200, 300),
        taken("2024:06:03 12:00:00"),
        21,
    );
    // Stored on its side, as a phone held upright does.
    let turned = Some((6, Some("2024:06:02 09:00:00")));
    photo(&trip.join("c.jpg"), (300, 200), turned, 22);
    // No date taken: the modified one.
    photo(&trip.join("d.png"), (600, 200), None, 5);
    photo(&trip.join("e.jpg"), (300, 300), Some((1, None)), 1);
    fs::write(trip.join("notes.txt"), "x").unwrap();
}

/// Forty photos of five days, a panorama and a screenshot of a page among
/// them, and two files that are no picture at all.
fn many(root: &Path) {
    let trip = root.join("trip");
    fs::create_dir_all(&trip).unwrap();
    let sizes = [(900, 600), (600, 900), (900, 600), (900, 900), (960, 540)];
    for i in 0..40 {
        let size = match i {
            7 => (3600, 300),
            15 => (180, 2700),
            _ => sizes[i % 5],
        };
        let name = format!("p{i:02}.png");
        photo(&trip.join(name), size, None, 20 - (i as u64 / 8) * 2);
    }
    fs::write(trip.join("broken.jpg"), "not a picture").unwrap();
    fs::write(trip.join("drawing.svg"), "<svg/>").unwrap();
}

fn fixture(cx: &mut TestAppContext, prepare: impl FnOnce(&Path)) -> Fixture {
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let base = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    let root = base.join("Pictures");
    fs::create_dir_all(&root).unwrap();
    prepare(&root);
    let store = base.join("gpui-state.json");
    let watcher = ManualWatcher::default();
    let start = common::wire(&root.join("trip"));
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(Some(store.clone()));
        state.blocking = ui::app_state::BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(watcher.clone());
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
        store,
        watcher,
        handle,
        ws,
    };
    settle(cx, &fx);
    fx
}

fn settle(cx: &mut TestAppContext, fx: &Fixture) {
    common::settle(cx, fx.handle, 3);
}

/// Settles until `done`: pictures and the counts of folders are read by
/// workers [`settle`] does not wait for.
fn wait_for(
    cx: &mut TestAppContext,
    fx: &Fixture,
    what: &str,
    done: impl Fn(&mut TestAppContext) -> bool,
) {
    for _ in 0..2000 {
        if done(cx) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
        settle(cx, fx);
    }
    panic!("never: {what}");
}

fn run(cx: &mut TestAppContext, fx: &Fixture, id: CommandId) {
    cx.update_window(fx.handle, |_, w, cx| {
        w.dispatch_action(Box::new(Run::keys(id)), cx)
    })
    .unwrap();
    settle(cx, fx);
}

fn keys(cx: &mut TestAppContext, fx: &Fixture, keystrokes: &str) {
    cx.simulate_keystrokes(fx.handle, keystrokes);
    settle(cx, fx);
}

fn path(fx: &Fixture, name: &str) -> String {
    common::wire(&fx.root.join("trip").join(name))
}

fn base_names<'a>(paths: impl Iterator<Item = &'a str>) -> Vec<String> {
    paths.map(|p| basename(p).to_string()).collect()
}

/// The entries listed, in order.
fn names(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    fx.ws.read_with(cx, |ws, cx| {
        let state = &ws.active_pane().read(cx).state;
        let paths: Vec<String> = (0..state.len()).map(|i| state.path_at(i)).collect();
        base_names(paths.iter().map(String::as_str))
    })
}

fn selected(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    let mut names = fx.ws.read_with(cx, |ws, cx| {
        base_names(ws.active_pane().read(cx).state.selection.iter())
    });
    names.sort();
    names
}

fn view(cx: &mut TestAppContext, fx: &Fixture) -> ViewMode {
    fx.ws
        .read_with(cx, |ws, cx| ws.active_pane().read(cx).state.view)
}

fn find(cx: &mut TestAppContext, fx: &Fixture, id: impl Into<String>) -> Option<Bounds<Pixels>> {
    let id = SharedString::from(id.into());
    cx.update_window(fx.handle, |_, w, _| w.try_find(id).map(|e| e.bounds()))
        .unwrap()
}

/// Where the photo `name` is drawn.
fn cell(cx: &mut TestAppContext, fx: &Fixture, name: &str) -> Bounds<Pixels> {
    let id = format!("entry-{}", path(fx, name));
    find(cx, fx, id).unwrap_or_else(|| panic!("{name} is drawn"))
}

fn list(cx: &mut TestAppContext, fx: &Fixture) -> Bounds<Pixels> {
    let id = (fx.ws).read_with(cx, |ws, cx| ws.active_pane().read(cx).id);
    find(cx, fx, format!("pane-{id}")).expect("the list")
}

/// The texts drawn in the list, from the top, and where.
fn texts(cx: &mut TestAppContext, fx: &Fixture) -> Vec<(String, Bounds<Pixels>)> {
    let list = list(cx, fx);
    cx.update_window(fx.handle, |_, w, _| {
        let mut texts: Vec<_> = gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.visible() && list.contains(&t.bounds().center()))
            .map(|t| (t.text().to_string(), t.bounds()))
            .collect();
        let at = |v: Pixels| f32::from(v).round() as i32;
        texts.sort_by_key(|(_, b)| (at(b.top()), at(b.left())));
        texts
    })
    .unwrap()
}

fn headings(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    texts(cx, fx).into_iter().map(|(text, _)| text).collect()
}

fn input(cx: &mut TestAppContext, fx: &Fixture, event: gpui_kit::PlatformInput) {
    cx.update_window(fx.handle, |_, w, cx| {
        w.dispatch_event(event, cx);
    })
    .unwrap();
    settle(cx, fx);
}

fn hover(cx: &mut TestAppContext, fx: &Fixture, at: Point<Pixels>, held: bool) {
    let event = MouseMoveEvent {
        position: at,
        pressed_button: held.then_some(MouseButton::Left),
        modifiers: Modifiers::default(),
    };
    input(cx, fx, event.to_platform_input());
}

fn press(cx: &mut TestAppContext, fx: &Fixture, button: MouseButton, at: Point<Pixels>) {
    hover(cx, fx, at, false);
    let event = MouseDownEvent {
        button,
        position: at,
        modifiers: Modifiers::default(),
        click_count: 1,
        first_mouse: false,
    };
    input(cx, fx, event.to_platform_input());
}

fn release(cx: &mut TestAppContext, fx: &Fixture, button: MouseButton, at: Point<Pixels>) {
    let event = MouseUpEvent {
        button,
        position: at,
        modifiers: Modifiers::default(),
        click_count: 1,
    };
    input(cx, fx, event.to_platform_input());
}

fn click(cx: &mut TestAppContext, fx: &Fixture, at: Point<Pixels>) {
    press(cx, fx, MouseButton::Left, at);
    release(cx, fx, MouseButton::Left, at);
}

/// Chooses `label` from the menu of the list's empty foot.
fn choose(cx: &mut TestAppContext, fx: &Fixture, label: &str) {
    let list = list(cx, fx);
    let foot = point(list.center().x, list.bottom() - px(12.));
    press(cx, fx, MouseButton::Right, foot);
    release(cx, fx, MouseButton::Right, foot);
    let at = cx
        .update_window(fx.handle, |_, w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .find(|t| t.visible() && t.text() == label)
                .map(|t| t.bounds().center())
        })
        .unwrap()
        .unwrap_or_else(|| panic!("the menu offers {label}"));
    click(cx, fx, at);
}

fn ratio(b: &Bounds<Pixels>) -> f32 {
    b.size.width / b.size.height
}

fn near(a: f32, b: f32, by: f32) -> bool {
    (a - b).abs() <= by
}

#[gpui_kit::test]
fn photos_show_their_shapes_under_the_days_they_were_taken(cx: &mut TestAppContext) {
    let fx = fixture(cx, trip);
    run(cx, &fx, CommandId::ViewImages);
    assert_eq!(
        names(cx, &fx),
        ["d.png", "b.jpg", "a.jpg", "c.jpg", "e.jpg"],
        "newest first, by the date taken where there is one"
    );
    assert_eq!(
        headings(cx, &fx),
        [
            "Wed, 5 Jun 2024",
            "Mon, 3 Jun 2024",
            "Sun, 2 Jun 2024",
            "Sat, 1 Jun 2024"
        ],
    );
    for (name, shape) in [
        ("a.jpg", 1.5),
        ("b.jpg", 0.667),
        ("c.jpg", 0.667),
        ("d.png", 3.0),
        ("e.jpg", 1.0),
    ] {
        let cell = cell(cx, &fx, name);
        assert!(near(ratio(&cell), shape, 0.03), "{name}: {cell:?}");
    }
    // Each photo is under its own day's heading; none of a day all selected,
    // whose heading has a tick before it.
    let b = cell(cx, &fx, "b.jpg").center();
    click(cx, &fx, b);
    let days = texts(cx, &fx);
    for (name, day) in [("d.png", 0), ("b.jpg", 1), ("c.jpg", 2), ("e.jpg", 3)] {
        let (cell, heading) = (cell(cx, &fx, name), days[day].1);
        assert!(
            heading.bottom() <= cell.top(),
            "{name}: {cell:?} under {heading:?}"
        );
        assert!(
            near(heading.left().into(), cell.left().into(), 1.0),
            "{name}"
        );
    }
}

/// The menu's switch puts the photos in one run, by name, and the folder
/// remembers it, here and in the next session, apart from Details' sort.
#[gpui_kit::test]
fn ungrouped_photos_run_on_by_name_and_the_folder_remembers(cx: &mut TestAppContext) {
    let fx = fixture(cx, trip);
    run(cx, &fx, CommandId::ViewImages);
    choose(cx, &fx, "Group by Day");
    let by_name = ["a.jpg", "b.jpg", "c.jpg", "d.png", "e.jpg"];
    assert_eq!(names(cx, &fx), by_name);
    assert!(headings(cx, &fx).is_empty(), "no days");
    run(cx, &fx, CommandId::GoUp);
    assert_eq!(names(cx, &fx), ["other", "trip"], "folders stay by name");
    keys(cx, &fx, "enter");
    assert_eq!(names(cx, &fx), by_name);
    let kept = fs::read_to_string(&fx.store).unwrap();
    assert!(kept.contains("photoSortPrefs"), "{kept}");

    run(cx, &fx, CommandId::ViewDetails);
    run(cx, &fx, CommandId::SortByModified);
    run(cx, &fx, CommandId::ViewImages);
    assert_eq!(names(cx, &fx), by_name, "Details' sort is its own");
    choose(cx, &fx, "Group by Day");
    assert_eq!(names(cx, &fx)[0], "d.png");
    assert_eq!(headings(cx, &fx).len(), 4);
}

/// The sort commands act on the photos while they show, a repeat the other
/// way round; by modified date the photos stay under days.
#[gpui_kit::test]
fn sort_commands_order_the_photos(cx: &mut TestAppContext) {
    let fx = fixture(cx, trip);
    run(cx, &fx, CommandId::SortByTaken);
    assert_eq!(
        view(cx, &fx),
        ViewMode::Images,
        "shows the photos so sorted"
    );
    assert_eq!(names(cx, &fx)[0], "d.png", "newest first");
    run(cx, &fx, CommandId::SortByTaken);
    let oldest = ["e.jpg", "c.jpg", "a.jpg", "b.jpg", "d.png"];
    assert_eq!(names(cx, &fx), oldest);
    run(cx, &fx, CommandId::SortByModified);
    let modified = ["c.jpg", "b.jpg", "a.jpg", "d.png", "e.jpg"];
    assert_eq!(names(cx, &fx), modified);
    assert_eq!(headings(cx, &fx)[0], "Sat, 22 Jun 2024");
    run(cx, &fx, CommandId::SortByType);
    assert_eq!(
        names(cx, &fx),
        ["a.jpg", "b.jpg", "c.jpg", "e.jpg", "d.png"]
    );
    assert!(headings(cx, &fx).is_empty());
}

#[gpui_kit::test]
fn arrow_keys_go_to_the_nearest_photo_across_days(cx: &mut TestAppContext) {
    let fx = fixture(cx, many);
    run(cx, &fx, CommandId::ViewImages);
    let order = names(cx, &fx);
    keys(cx, &fx, "home");
    keys(cx, &fx, "right");
    assert_eq!(selected(cx, &fx), [order[1].clone()]);
    let mut from = cell(cx, &fx, &order[1]);
    let mut rows = 0;
    // Down through every day to the last row, always in view.
    loop {
        let before = selected(cx, &fx);
        keys(cx, &fx, "down");
        let now = selected(cx, &fx);
        if now == before {
            break;
        }
        let (to, view) = (cell(cx, &fx, &now[0]), list(cx, &fx));
        assert!(
            to.top() >= view.top() && to.bottom() <= view.bottom(),
            "{now:?}"
        );
        // Under where it was, unless a day with few photos has none there.
        let overlaps = to.left() < from.right() && from.left() < to.right();
        let last_in_row = order
            .iter()
            .position(|n| *n == now[0])
            .and_then(|i| order.get(i + 1))
            .and_then(|next| find(cx, &fx, format!("entry-{}", path(&fx, next))))
            .is_none_or(|next| next.top() != to.top());
        assert!(overlaps || last_in_row, "{before:?} to {now:?}");
        (from, rows) = (to, rows + 1);
    }
    assert!(rows >= 5, "{rows}");
    keys(cx, &fx, "end");
    assert_eq!(selected(cx, &fx), [order.last().unwrap().clone()]);
    keys(cx, &fx, "home");
    assert_eq!(selected(cx, &fx), [order[0].clone()]);
    // The first day's heading shows with its first photo.
    assert!(!headings(cx, &fx).is_empty());
    keys(cx, &fx, "shift-right");
    assert_eq!(selected(cx, &fx).len(), 2);
}

/// A photo's tick adds it, a heading's takes its whole day and drops it
/// again, and a drag over the ground selects what it touches.
#[gpui_kit::test]
fn ticks_and_day_headings_select_and_a_band_does_too(cx: &mut TestAppContext) {
    let fx = fixture(cx, trip);
    run(cx, &fx, CommandId::ViewImages);
    let e = cell(cx, &fx, "e.jpg");
    click(cx, &fx, e.center());
    assert_eq!(selected(cx, &fx), ["e.jpg"]);

    let c = cell(cx, &fx, "c.jpg");
    let tick = |name: &str| format!("photo-tick-{}", path(&fx, name));
    assert!(
        find(cx, &fx, tick("c.jpg")).is_none(),
        "only under the pointer"
    );
    hover(cx, &fx, c.center(), false);
    let at = find(cx, &fx, tick("c.jpg")).expect("offered").center();
    click(cx, &fx, at);
    assert_eq!(selected(cx, &fx), ["c.jpg", "e.jpg"]);
    click(cx, &fx, at);
    assert_eq!(selected(cx, &fx), ["e.jpg"]);

    let day = texts(cx, &fx)[1].clone();
    assert_eq!(day.0, "Mon, 3 Jun 2024");
    click(cx, &fx, day.1.center());
    assert_eq!(selected(cx, &fx), ["a.jpg", "b.jpg", "e.jpg"]);
    assert!(
        find(cx, &fx, "photo-day-1").unwrap().right() < day.1.right() + px(40.),
        "only its name takes the press"
    );
    let day = texts(cx, &fx)[1].1.center();
    click(cx, &fx, day);
    assert_eq!(selected(cx, &fx), ["e.jpg"]);

    // From the ground below the photos up over the first one.
    let (d, list) = (cell(cx, &fx, "d.png"), list(cx, &fx));
    let from = point(d.left() + px(20.), list.bottom() - px(40.));
    press(cx, &fx, MouseButton::Left, from);
    hover(cx, &fx, point(from.x + px(20.), from.y - px(40.)), true);
    let over = point(d.left() + px(60.), d.bottom() - px(10.));
    hover(cx, &fx, over, true);
    release(cx, &fx, MouseButton::Left, over);
    assert_eq!(selected(cx, &fx), ["d.png"]);
}

/// The entry a folder opens on is the first photo as they are ordered, and
/// is dropped once the user picks others: they never chose it.
#[gpui_kit::test]
fn the_photo_nobody_picked_is_the_first_and_yields_to_a_tick(cx: &mut TestAppContext) {
    let fx = fixture(cx, trip);
    run(cx, &fx, CommandId::ViewDetails);
    assert_eq!(selected(cx, &fx), ["a.jpg"]);
    run(cx, &fx, CommandId::ViewImages);
    assert_eq!(selected(cx, &fx), ["d.png"]);
    run(cx, &fx, CommandId::SortByTaken);
    assert_eq!(selected(cx, &fx), ["e.jpg"], "oldest first");
    run(cx, &fx, CommandId::SortByTaken);

    let c = cell(cx, &fx, "c.jpg");
    hover(cx, &fx, c.center(), false);
    let tick = format!("photo-tick-{}", path(&fx, "c.jpg"));
    let at = find(cx, &fx, tick).expect("offered").center();
    click(cx, &fx, at);
    assert_eq!(selected(cx, &fx), ["c.jpg"]);
    run(cx, &fx, CommandId::SortByName);
    assert_eq!(selected(cx, &fx), ["c.jpg"], "a picked one stays");

    // The same for a day's heading, in a folder opened anew.
    run(cx, &fx, CommandId::SortByTaken);
    run(cx, &fx, CommandId::GoUp);
    keys(cx, &fx, "home");
    keys(cx, &fx, "end");
    keys(cx, &fx, "enter");
    assert_eq!(selected(cx, &fx), ["d.png"]);
    let day = texts(cx, &fx)[1].clone();
    assert_eq!(day.0, "Mon, 3 Jun 2024");
    click(cx, &fx, day.1.center());
    assert_eq!(selected(cx, &fx), ["a.jpg", "b.jpg"]);
}

#[gpui_kit::test]
fn page_keys_and_typing_a_name_reach_photos_out_of_view(cx: &mut TestAppContext) {
    let fx = fixture(cx, many);
    run(cx, &fx, CommandId::ViewImages);
    keys(cx, &fx, "home");
    let order = names(cx, &fx);
    let at = |name: &str| order.iter().position(|n| n == name).unwrap();
    let shown = |cx: &mut TestAppContext| {
        let name = selected(cx, &fx).remove(0);
        let (cell, list) = (cell(cx, &fx, &name), list(cx, &fx));
        assert!(
            cell.top() >= list.top() && cell.bottom() <= list.bottom(),
            "{name}"
        );
        name
    };
    keys(cx, &fx, "pagedown");
    let down = at(&shown(cx));
    assert!(down > 3, "{down}");
    keys(cx, &fx, "pageup");
    assert!(at(&shown(cx)) < down);
    keys(cx, &fx, "p 3 8");
    assert_eq!(shown(cx), "p38.png");
}

/// Photos that arrive above the ones being looked at do not move them.
#[gpui_kit::test]
fn photos_in_view_stay_put_when_newer_ones_arrive(cx: &mut TestAppContext) {
    let fx = fixture(cx, many);
    run(cx, &fx, CommandId::ViewImages);
    keys(cx, &fx, "end");
    let last = names(cx, &fx).pop().unwrap();
    let before = cell(cx, &fx, &last);
    let trip = fx.root.join("trip");
    for i in 0..12 {
        photo(&trip.join(format!("new{i:02}.png")), (300, 200), None, 28);
    }
    fx.watcher.changed(&trip);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    // After the two files dated today that are no picture.
    assert!(names(cx, &fx)[2].starts_with("new"));
    let after = cell(cx, &fx, &last);
    assert!(
        near(before.top().into(), after.top().into(), 1.),
        "{before:?} to {after:?}"
    );
}

/// A photo that lands in the folder joins its day, and one that changes
/// takes its new shape, without the view starting over.
#[gpui_kit::test]
fn new_and_changed_photos_take_their_place(cx: &mut TestAppContext) {
    let fx = fixture(cx, trip);
    run(cx, &fx, CommandId::ViewImages);
    let trip = fx.root.join("trip");
    let taken = Some((1, Some("2024:06:04 10:00:00")));
    photo(&trip.join("new.jpg"), (200, 300), taken, 28);
    photo(&trip.join("e.jpg"), (400, 200), Some((1, None)), 1);
    fx.watcher.changed(&trip);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    assert_eq!(
        names(cx, &fx),
        ["d.png", "new.jpg", "b.jpg", "a.jpg", "c.jpg", "e.jpg"]
    );
    assert_eq!(headings(cx, &fx)[1], "Tue, 4 Jun 2024");
    let e = cell(cx, &fx, "e.jpg");
    assert!(near(ratio(&e), 2.0, 0.03), "{e:?}");
}

/// trip/ with folders beside its photos.
fn trip_with_folders(root: &Path) {
    trip(root);
    let trip = root.join("trip");
    fs::create_dir(trip.join("raw")).unwrap();
    fs::create_dir(trip.join("Edited")).unwrap();
    photo(&trip.join("raw").join("r.png"), (300, 200), None, 3);
}

fn with_folders(photos: [&str; 5]) -> Vec<String> {
    let names = ["Edited", "raw"].into_iter().chain(photos);
    names.map(String::from).collect()
}

/// Folders show by name above the photos, whichever way those are sorted,
/// and open, rename, take drops and answer the arrow keys as elsewhere.
#[gpui_kit::test]
fn folders_show_above_the_photos_and_work_as_folders(cx: &mut TestAppContext) {
    let fx = fixture(cx, trip_with_folders);
    run(cx, &fx, CommandId::ViewImages);
    let by_date = ["d.png", "b.jpg", "a.jpg", "c.jpg", "e.jpg"];
    assert_eq!(names(cx, &fx), with_folders(by_date));
    let days = [
        "Edited",
        "Empty",
        "raw",
        "1",
        "Wed, 5 Jun 2024",
        "Mon, 3 Jun 2024",
        "Sun, 2 Jun 2024",
        "Sat, 1 Jun 2024",
    ];
    wait_for(cx, &fx, "the folders' counts", |cx| {
        headings(cx, &fx).len() == days.len()
    });
    assert_eq!(headings(cx, &fx), days);
    let (edited, raw) = (cell(cx, &fx, "Edited"), cell(cx, &fx, "raw"));
    assert_eq!((edited.top(), edited.bottom()), (raw.top(), raw.bottom()));
    assert!(
        near(ratio(&edited), ratio(&raw), 0.02),
        "{edited:?} {raw:?}"
    );
    let first_day = texts(cx, &fx)[4].1;
    assert!(edited.bottom() < first_day.top());

    // A heading takes its own photos, though folders come before them.
    let monday = texts(cx, &fx)[5].1.center();
    click(cx, &fx, monday);
    assert_eq!(selected(cx, &fx), ["a.jpg", "b.jpg"]);

    // Between the folders and the photos under them.
    click(cx, &fx, raw.center());
    assert_eq!(selected(cx, &fx), ["raw"]);
    keys(cx, &fx, "down");
    let below = selected(cx, &fx);
    assert!(by_date.contains(&below[0].as_str()), "{below:?}");
    keys(cx, &fx, "home");
    assert_eq!(selected(cx, &fx), ["Edited"]);
    keys(cx, &fx, "right right");
    assert_eq!(selected(cx, &fx), ["d.png"]);

    run(cx, &fx, CommandId::SortByName);
    let by_name = ["a.jpg", "b.jpg", "c.jpg", "d.png", "e.jpg"];
    assert_eq!(names(cx, &fx), with_folders(by_name));
    run(cx, &fx, CommandId::SortByName);
    let backwards = ["e.jpg", "d.png", "c.jpg", "b.jpg", "a.jpg"];
    assert_eq!(names(cx, &fx), with_folders(backwards));

    // Its name is edited on its front.
    let edited = cell(cx, &fx, "Edited");
    click(cx, &fx, edited.center());
    keys(cx, &fx, "f2");
    let editor = find(cx, &fx, "rename-anchor").expect("a box over the name");
    assert!(editor.left() > edited.left() && editor.right() <= edited.right());
    assert!(edited.contains(&editor.center()));
    keys(cx, &fx, "x enter");
    assert!(fx.root.join("trip/x").is_dir(), "renamed");
    fx.watcher.changed(&fx.root.join("trip"));
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    assert_eq!(names(cx, &fx)[..2], ["raw", "x"]);

    // A photo dropped on a folder moves into it.
    let (from, to) = (cell(cx, &fx, "e.jpg"), cell(cx, &fx, "x"));
    cx.update_window(fx.handle, |_, w, cx| {
        w.drag(from.center(), to.center(), cx);
    })
    .unwrap();
    settle(cx, &fx);
    assert!(fx.root.join("trip/x/e.jpg").exists(), "moved");

    let raw = cell(cx, &fx, "raw");
    click(cx, &fx, raw.center());
    keys(cx, &fx, "enter");
    assert_eq!(names(cx, &fx), ["r.png"], "opened");
}

/// trip/ with twelve folders of photos beside its own, the third one empty.
fn trip_with_many_folders(root: &Path) {
    trip(root);
    for i in 1..=12 {
        let dir = root.join(format!("trip/f{i:02}"));
        fs::create_dir(&dir).unwrap();
        for photos in 0..(if i == 3 { 0 } else { i }) {
            photo(&dir.join(format!("{photos}.png")), (300, 200), None, 3);
        }
    }
}

/// The folders drawn, by name.
fn folders_drawn(cx: &mut TestAppContext, fx: &Fixture) -> usize {
    let names: Vec<String> = (1..=12).map(|i| format!("f{i:02}")).collect();
    (names.iter())
        .filter(|name| find(cx, fx, format!("entry-{}", path(fx, name))).is_some())
        .count()
}

/// Folders past one row wait behind its last tile, which a press opens and
/// the button under them all closes.
#[gpui_kit::test]
fn many_folders_keep_to_one_row_until_all_are_asked_for(cx: &mut TestAppContext) {
    let fx = fixture(cx, trip_with_many_folders);
    run(cx, &fx, CommandId::ViewImages);
    let shown = folders_drawn(cx, &fx);
    assert!((2..11).contains(&shown), "{shown}");
    let more = find(cx, &fx, "folders-more").expect("a tile for the rest");
    let (first, photo) = (cell(cx, &fx, "f01"), cell(cx, &fx, "d.png"));
    assert_eq!((more.top(), more.size), (first.top(), first.size));
    let told = |cx: &mut TestAppContext, text: &str| texts(cx, &fx).iter().any(|(t, _)| t == text);
    assert!(told(cx, &format!("{} more", 12 - shown)));
    wait_for(cx, &fx, "each folder's count", |cx| {
        told(cx, "f02") && told(cx, "2") && told(cx, "Empty")
    });
    assert!(!told(cx, "f12"));

    click(cx, &fx, more.center());
    assert_eq!(folders_drawn(cx, &fx), 12);
    assert!(find(cx, &fx, "folders-more").is_none());
    assert_eq!(selected(cx, &fx), ["f01"], "a press on it selects nothing");
    let last = cell(cx, &fx, "f12");
    assert!(last.top() > first.bottom() && last.size == first.size);
    assert!(cell(cx, &fx, "d.png").top() > last.bottom());

    // A hidden folder is not left selected.
    click(cx, &fx, last.center());
    let fewer = find(cx, &fx, "folders-fewer").expect("a way back");
    click(cx, &fx, fewer.center());
    assert_eq!(folders_drawn(cx, &fx), shown);
    assert_eq!(selected(cx, &fx), Vec::<String>::new());
    assert_eq!(cell(cx, &fx, "d.png"), photo);
}

/// The tiles, and the way to the rest, stay inside the pane and clear of
/// what is around them at every width, zoom and size.
#[gpui_kit::test]
fn folders_keep_clear_of_the_photos_at_every_width_and_zoom(cx: &mut TestAppContext) {
    let fx = fixture(cx, trip_with_many_folders);
    run(cx, &fx, CommandId::ViewImages);
    for (width, zoom, icon) in [
        (1200., 100., "small"),
        (1900., 140., "large"),
        (640., 150., "medium"),
        (900., 200., "xlarge"),
    ] {
        cx.update(|cx| {
            AppState::update_settings(cx, |s| {
                s.zoom_level = zoom;
                s.thumbnail_size = icon.into();
            })
        });
        cx.simulate_window_resize(fx.handle, size(px(width), px(800.)));
        settle(cx, &fx);
        keys(cx, &fx, "home");
        for (press, all) in [("folders-more", true), ("folders-fewer", false)] {
            let context = format!("{width} at {zoom}%, {icon}, before {press}");
            cx.update_window(fx.handle, |_, w, cx| {
                let pane = fx.ws.read(cx).active_pane().clone();
                let surface = common::layout::pane_surface(w, pane.read(cx), cx);
                common::layout::assert_clean(&surface, &context);
            })
            .unwrap();
            if all {
                let more = find(cx, &fx, press).expect("one row at first");
                let first = cell(cx, &fx, "f01");
                assert_eq!((more.top(), more.bottom()), (first.top(), first.bottom()));
                assert!(more.right() <= list(cx, &fx).right(), "{context}");
                click(cx, &fx, more.center());
            }
        }
        // One row again, wherever the button for it is.
        run(cx, &fx, CommandId::ViewDetails);
        run(cx, &fx, CommandId::ViewImages);
    }
}

/// No folder is acted on unseen: the arrows, Select All and coming back
/// from one show them all.
#[gpui_kit::test]
fn a_hidden_folder_shows_once_it_is_selected(cx: &mut TestAppContext) {
    let fx = fixture(cx, trip_with_many_folders);
    run(cx, &fx, CommandId::ViewImages);
    let shown = folders_drawn(cx, &fx);
    let last = cell(cx, &fx, &format!("f{shown:02}"));
    click(cx, &fx, last.center());
    assert_eq!(folders_drawn(cx, &fx), shown);
    keys(cx, &fx, "right");
    let next = format!("f{:02}", shown + 1);
    assert_eq!(selected(cx, &fx), [next.as_str()]);
    assert_eq!(folders_drawn(cx, &fx), 12);

    keys(cx, &fx, "enter");
    assert_eq!(names(cx, &fx).len(), shown + 1, "in it");
    run(cx, &fx, CommandId::GoUp);
    assert_eq!(selected(cx, &fx), [next.as_str()]);
    assert_eq!(folders_drawn(cx, &fx), 12, "back from it");

    let fewer = find(cx, &fx, "folders-fewer").unwrap();
    click(cx, &fx, fewer.center());
    assert_eq!(folders_drawn(cx, &fx), shown);
    keys(cx, &fx, "ctrl-a");
    assert_eq!(selected(cx, &fx).len(), 17);
    assert_eq!(folders_drawn(cx, &fx), 12);
}

/// A folder just made is shown, though it is listed past the row, without
/// another frame having to be asked for.
#[gpui_kit::test]
fn a_new_folder_shows_past_the_row(cx: &mut TestAppContext) {
    let fx = fixture(cx, trip_with_many_folders);
    run(cx, &fx, CommandId::ViewImages);
    run(cx, &fx, CommandId::NewFolder);
    cx.simulate_input(fx.handle, "zz");
    cx.simulate_keystrokes(fx.handle, "enter");
    // As long as `settle` waits: the folder is made on a real disk.
    for _ in 0..2000 {
        common::platform_frames(cx, fx.handle, 4);
        let settled = cx.update(|cx| ui::mutations::settled(cx));
        if settled && selected(cx, &fx) == ["zz"] {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(selected(cx, &fx), ["zz"]);
    let (tile, list) = (cell(cx, &fx, "zz"), list(cx, &fx));
    assert!(tile.bottom() <= list.bottom(), "{tile:?} in {list:?}");
}

/// A folder's tile is drawn of the photos in it, and again when they change.
#[gpui_kit::test]
fn a_folder_shows_the_photos_in_it(cx: &mut TestAppContext) {
    let red = |path: &Path| {
        let picture = image::RgbImage::from_pixel(300, 200, image::Rgb([230, 20, 20]));
        picture.save(path).unwrap();
    };
    let fx = fixture(cx, |root| {
        trip_with_folders(root);
        red(&root.join("trip/raw/r.png"));
    });
    run(cx, &fx, CommandId::ViewImages);
    let raw = path(&fx, "raw");
    let art = |cx: &mut TestAppContext| {
        let id = format!("folder-art-{raw}");
        assert_eq!(find(cx, &fx, id), Some(cell(cx, &fx, "raw")), "all over");
        cx.read(|cx| {
            let images = ui::thumbnails::ready_for_path(&raw, cx);
            (images.iter())
                .map(|image| {
                    let (width, bytes) = (image.size(0).width.0 as usize, image.as_bytes(0));
                    let at =
                        |x: usize, y: usize| bytes.unwrap()[(y * width + x) * 4..][..4].to_vec();
                    (at(width / 2, 60), at(width - 4, 2)[3])
                })
                .collect::<Vec<_>>()
        })
    };
    wait_for(cx, &fx, "its picture", |cx| {
        find(cx, &fx, format!("folder-art-{raw}")).is_some()
    });
    let drawn = art(cx);
    let [b, g, r, a] = drawn[0].0[..] else {
        unreachable!()
    };
    assert!(r > 200 && g < 60 && b < 60 && a == 255, "{drawn:?}");
    assert_eq!(drawn[0].1, 0, "cut to the outline beside the tab");
    let id = format!("folder-art-{}", path(&fx, "Edited"));
    assert!(
        find(cx, &fx, id).is_none(),
        "nothing to draw of an empty one"
    );

    photo(&fx.root.join("trip/raw/a.png"), (300, 200), None, 3);
    let told = fx.watcher.changed(&fx.root.join("trip/raw"));
    assert_eq!(told, 1, "the folder is watched");
    cx.executor().advance_clock(Duration::from_millis(400));
    settle(cx, &fx);
    wait_for(cx, &fx, "drawn again", |cx| art(cx).len() == 2);
    wait_for(cx, &fx, "and counted", |cx| {
        headings(cx, &fx).contains(&"2".to_string())
    });
}

/// A photo is drawn at one size, selected or not, and on the clipboard it
/// carries a badge inside its corner, clear of its tick.
#[gpui_kit::test]
fn a_selected_photo_keeps_its_size_and_a_copied_one_has_a_badge(cx: &mut TestAppContext) {
    let fx = fixture(cx, trip);
    run(cx, &fx, CommandId::ViewImages);
    let picture = |name: &str| format!("icon-{}", path(&fx, name));
    let before = find(cx, &fx, picture("b.jpg")).unwrap();
    let b = cell(cx, &fx, "b.jpg");
    assert_eq!(before, b, "the picture fills its cell");
    click(cx, &fx, b.center());
    assert_eq!(selected(cx, &fx), ["b.jpg"]);
    assert_eq!(find(cx, &fx, picture("b.jpg")).unwrap(), before);

    let badge = |name: &str| format!("clipboard-badge-{}", path(&fx, name));
    assert!(find(cx, &fx, badge("b.jpg")).is_none());
    keys(cx, &fx, "ctrl-c");
    let at = find(cx, &fx, badge("b.jpg")).expect("copied");
    assert!(b.contains(&at.origin) && b.contains(&at.bottom_right()));
    let tick = find(cx, &fx, format!("photo-tick-{}", path(&fx, "b.jpg"))).unwrap();
    assert!(!tick.intersects(&at), "{tick:?} {at:?}");
    assert!(
        find(cx, &fx, badge("a.jpg")).is_none(),
        "only the copied one"
    );
    let mark = format!("copied-{}", path(&fx, "b.jpg"));
    assert!(
        find(cx, &fx, mark).is_none(),
        "no outline over the selection"
    );
}

/// A strip of text, wide and low, and an icon.
fn small_pictures(root: &Path) {
    let trip = root.join("trip");
    fs::create_dir_all(&trip).unwrap();
    photo(&trip.join("strip.png"), (400, 104), None, 9);
    photo(&trip.join("icon.png"), (24, 24), None, 5);
    photo(&trip.join("wide.png"), (2400, 600), None, 1);
}

/// #2592: no picture is drawn larger than it is, by the pane's width or the
/// Icon Size, and a wide one's thumbnail is as large as it is drawn: one of
/// the usual size was blurred to more than twice that.
#[gpui_kit::test]
fn a_picture_is_never_blown_up(cx: &mut TestAppContext) {
    let fx = fixture(cx, small_pictures);
    run(cx, &fx, CommandId::ViewImages);
    let thumb = |cx: &mut TestAppContext, name: &str| {
        find(cx, &fx, format!("thumb-{}", path(&fx, name))).expect("a thumbnail")
    };
    for icon in ["small", "xlarge"] {
        cx.update(|cx| AppState::update_settings(cx, |s| s.thumbnail_size = icon.into()));
        settle(cx, &fx);
        for sort in [CommandId::SortByName, CommandId::SortByTaken] {
            run(cx, &fx, sort);
            wait_for(cx, &fx, "thumbnails", |cx| {
                (["strip.png", "icon.png", "wide.png"].iter())
                    .all(|n| find(cx, &fx, format!("thumb-{}", path(&fx, n))).is_some())
            });
            let context = format!("{icon}, {sort:?}");
            for (name, own) in [("strip.png", (400., 104.)), ("icon.png", (24., 24.))] {
                let (drawn, cell) = (thumb(cx, name), cell(cx, &fx, name));
                let (w, h) = (f32::from(drawn.size.width), f32::from(drawn.size.height));
                // Its row may be a little lower, to fill the width.
                let whole = w > own.0 * 0.9 && h > own.1 * 0.9;
                let larger = w > own.0 + 1. || h > own.1 + 1.;
                assert!(whole && !larger, "{context}: {name} {w}x{h}");
                assert!(cell.contains(&drawn.center()));
                assert!(near(drawn.center().x.into(), cell.center().x.into(), 1.));
                assert!(near(drawn.center().y.into(), cell.center().y.into(), 1.));
            }
            let wide = f32::from(thumb(cx, "wide.png").size.width);
            let made = cx.update(|cx| {
                (ui::thumbnails::loads_started(cx).into_iter())
                    .filter(|(key, _)| key.path == path(&fx, "wide.png"))
                    .map(|(key, _)| key.size.generate)
                    .max()
            });
            assert!(
                made.unwrap() as f32 * 1.25 >= wide,
                "{context}: {made:?} at {wide}"
            );
        }
    }
}

/// Rows fill the pane, line up and keep inside it at every width, zoom and
/// size, with days and without, scrolled or not.
#[gpui_kit::test]
fn rows_fill_the_pane_at_every_width_and_zoom(cx: &mut TestAppContext) {
    let fx = fixture(cx, many);
    run(cx, &fx, CommandId::ViewImages);
    for (width, zoom, icon) in [
        (1200., 100., "small"),
        (1200., 140., "large"),
        (1900., 90., "xlarge"),
        (640., 150., "medium"),
        (900., 200., "xlarge"),
    ] {
        cx.update(|cx| {
            AppState::update_settings(cx, |s| {
                s.zoom_level = zoom;
                s.thumbnail_size = icon.into();
            })
        });
        cx.simulate_window_resize(fx.handle, size(px(width), px(800.)));
        settle(cx, &fx);
        for sort in [CommandId::SortByName, CommandId::SortByTaken] {
            run(cx, &fx, sort);
            for key in ["home", "end"] {
                keys(cx, &fx, key);
                let context = format!("{width} at {zoom}%, {icon}, {sort:?}, {key}");
                let bar = cx.update_window(fx.handle, |_, w, cx| {
                    let pane = fx.ws.read(cx).active_pane().clone();
                    let surface = common::layout::pane_surface(w, pane.read(cx), cx);
                    common::layout::assert_clean(&surface, &context);
                    surface.bars.iter().map(|b| b.x0).reduce(f32::min)
                });
                let wall = sort == CommandId::SortByName;
                full_rows(cx, &fx, wall, bar.unwrap(), &context);
            }
        }
    }
}

/// Every row but the last ends at the same edge, 8 design px from the list
/// (and its scrollbar), and begins 8 from the left.
fn full_rows(cx: &mut TestAppContext, fx: &Fixture, wall: bool, bar: Option<f32>, context: &str) {
    let zoom = cx.read(|cx| AppState::get(cx).settings.zoom_level) as f32 / 100.;
    let list = list(cx, fx);
    let edge = bar.unwrap_or(list.right().into());
    let names = names(cx, fx);
    let mut rows: Vec<Vec<Bounds<Pixels>>> = Vec::new();
    for name in &names {
        let Some(cell) = find(cx, fx, format!("entry-{}", path(fx, name))) else {
            continue;
        };
        match rows.last_mut().filter(|row| row[0].top() == cell.top()) {
            Some(row) => row.push(cell),
            None => rows.push(vec![cell]),
        }
    }
    assert!(!rows.is_empty(), "{context}");
    for row in &rows {
        let left = f32::from(row[0].left() - list.left());
        assert!(near(left, 8. * zoom, 1.), "{context}: starts at {left}");
        let heights: Vec<f32> = row.iter().map(|c| c.size.height.into()).collect();
        assert!(heights.iter().all(|h| *h == heights[0]), "{context}");
    }
    if wall {
        let drawn_last = find(cx, fx, format!("entry-{}", path(fx, names.last().unwrap())));
        let full = rows.len() - usize::from(drawn_last.is_some());
        for row in &rows[..full] {
            let right = edge - f32::from(row.last().unwrap().right());
            assert!(near(right, 8. * zoom, 2.), "{context}: ends {right} short");
        }
    }
}

/// trip/ of photos and little else, and other/ of a few among documents.
fn photo_folder(root: &Path) {
    many(root);
    let other = root.join("other");
    fs::create_dir_all(&other).unwrap();
    for i in 0..5 {
        photo(&other.join(format!("p{i}.png")), (300, 200), None, 1);
        fs::write(other.join(format!("n{i}.txt")), "x").unwrap();
    }
}

fn go(cx: &mut TestAppContext, fx: &Fixture, folder: &str) {
    let folder = common::wire(&fx.root.join(folder));
    let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane().clone());
    pane.update(cx, |p, cx| p.navigate(&folder, cx));
    settle(cx, fx);
}

/// #2493: a folder of photos opens in Images, from its first listing on; a
/// mixed one shows the pane's own view, before and after.
#[gpui_kit::test]
fn a_folder_of_photos_opens_in_the_images_view(cx: &mut TestAppContext) {
    let fx = fixture(cx, photo_folder);
    assert_eq!(view(cx, &fx), ViewMode::Images, "the window's first folder");
    let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane().clone());
    let shown = Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen = shown.clone();
    let _watching = cx.update(|cx| {
        cx.observe(&pane, move |pane, cx| {
            let state = &pane.read(cx).state;
            let folder = state.drawn_folder().map(|f| basename(f).to_string());
            seen.borrow_mut()
                .push((folder.unwrap_or_default(), state.view));
        })
    });
    go(cx, &fx, "other");
    go(cx, &fx, "trip");
    go(cx, &fx, "other");
    let mut shown = shown.take();
    shown.dedup();
    let trip = ("trip".to_string(), ViewMode::Images);
    let other = ("other".to_string(), ViewMode::Details);
    let turns = [trip.clone(), other.clone(), trip, other];
    assert!(turns.ends_with(&shown), "no other view between: {shown:?}");
    assert!(shown.len() >= 3, "{shown:?}");
}

/// A view chosen by hand in a folder of photos stays that folder's, here
/// and in the next session, and does not follow the pane elsewhere.
#[gpui_kit::test]
fn a_view_chosen_for_a_folder_of_photos_is_remembered(cx: &mut TestAppContext) {
    let fx = fixture(cx, photo_folder);
    run(cx, &fx, CommandId::ViewTiles);
    go(cx, &fx, "other");
    assert_eq!(view(cx, &fx), ViewMode::Details, "the pane's own view");
    run(cx, &fx, CommandId::ViewList);
    go(cx, &fx, "trip");
    assert_eq!(view(cx, &fx), ViewMode::Tiles);
    go(cx, &fx, "other");
    assert_eq!(view(cx, &fx), ViewMode::List);

    let kept = AppState::new(Some(fx.store.clone())).folder_views;
    assert_eq!(
        kept.view(&common::wire(&fx.root.join("trip"))),
        Some(ViewMode::Tiles)
    );
    assert_eq!(kept.view(&common::wire(&fx.root.join("other"))), None);

    go(cx, &fx, "trip");
    run(cx, &fx, CommandId::ViewImages);
    go(cx, &fx, "other");
    go(cx, &fx, "trip");
    assert_eq!(view(cx, &fx), ViewMode::Images, "changed back");
}

/// #2579: Images chosen by hand in a mixed folder stays there. The next
/// folder shows the pane's own view, though it has pictures too.
#[gpui_kit::test]
fn images_chosen_by_hand_does_not_follow_the_pane(cx: &mut TestAppContext) {
    let fx = fixture(cx, |root| {
        photo_folder(root);
        let mixed = root.join("mixed");
        fs::create_dir(&mixed).unwrap();
        photo(&mixed.join("one.png"), (60, 40), None, 1);
        for i in 0..9 {
            fs::write(mixed.join(format!("t{i}.txt")), "x").unwrap();
        }
    });
    go(cx, &fx, "other");
    run(cx, &fx, CommandId::ViewList);
    run(cx, &fx, CommandId::ViewImages);
    assert_eq!(view(cx, &fx), ViewMode::Images);
    go(cx, &fx, "mixed");
    assert_eq!(view(cx, &fx), ViewMode::List, "the pane's own view");
    go(cx, &fx, "other");
    assert_eq!(view(cx, &fx), ViewMode::Images, "remembered where chosen");
    run(cx, &fx, CommandId::ViewDetails);
    go(cx, &fx, "mixed");
    go(cx, &fx, "other");
    assert_eq!(view(cx, &fx), ViewMode::Details, "until changed there");
}

/// Files that come and go change nothing about a folder being looked at.
#[gpui_kit::test]
fn the_view_stays_while_the_folder_is_open(cx: &mut TestAppContext) {
    let fx = fixture(cx, photo_folder);
    let change = |cx: &mut TestAppContext, folder: &Path| {
        fx.watcher.changed(folder);
        cx.executor().advance_clock(Duration::from_secs(3));
        settle(cx, &fx);
    };
    let (trip, other) = (fx.root.join("trip"), fx.root.join("other"));
    for i in 0..30 {
        fs::write(trip.join(format!("n{i}.txt")), "x").unwrap();
    }
    change(cx, &trip);
    assert_eq!(view(cx, &fx), ViewMode::Images);
    go(cx, &fx, "other");
    for i in 0..5 {
        fs::remove_file(other.join(format!("n{i}.txt"))).unwrap();
    }
    change(cx, &other);
    assert_eq!(names(cx, &fx).len(), 5, "only the photos are left");
    assert_eq!(view(cx, &fx), ViewMode::Details);
    go(cx, &fx, "trip");
    assert_eq!(view(cx, &fx), ViewMode::Details, "mixed when opened again");
    go(cx, &fx, "other");
    assert_eq!(view(cx, &fx), ViewMode::Images, "photos when opened again");
}

/// A pane split off a folder of photos, and a new tab there, show it alike
/// and take the pane's own view to the next folder.
#[gpui_kit::test]
fn a_pane_split_off_a_folder_of_photos_keeps_its_own_view(cx: &mut TestAppContext) {
    let fx = fixture(cx, photo_folder);
    cx.update(|cx| AppState::update_settings(cx, |s| s.new_tab_home = false));
    for open in [CommandId::SplitRight, CommandId::NewTab] {
        run(cx, &fx, open);
        assert_eq!(view(cx, &fx), ViewMode::Images, "{open:?}");
        go(cx, &fx, "other");
        assert_eq!(view(cx, &fx), ViewMode::Details, "{open:?}");
        go(cx, &fx, "trip");
    }
}
