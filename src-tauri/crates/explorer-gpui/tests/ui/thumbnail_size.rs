//! Headless UI tests for the Tiles size setting (`e2e/thumbnail-size.spec.ts`)
//! and folder previews at the large sizes (`e2e/folder-thumbnails.spec.ts`):
//! real images in a real temp dir, made by the shared platform service into
//! a private cache. Each test asserts what the user sees: the Settings row,
//! the tile icon and grid sizes, the decoded thumbnail at each size, what
//! settings.json keeps, and a folder's composited photos.

use crate::common;

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::domain::settings::Settings;
use explorer_gpui::domain::thumbnails::{tile_layout, ThumbnailSize};
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::test::{TestEventExt as _, TestQueryExt as _, TestWindowExt};
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, Bounds, ElementId, Entity, InputEvent as _,
    Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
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
    watcher: ManualWatcher,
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

fn png(path: &Path, side: u32, rgb: [u8; 3]) {
    image::RgbImage::from_pixel(side, side, image::Rgb(rgb))
        .save(path)
        .unwrap();
}

const RED: [u8; 3] = [230, 20, 20];

/// root/{Documents/ (no images), vacation/ (two images), notes.txt,
/// photo.png (400px), z000.txt .. z029.txt}.
fn fixture(cx: &mut TestAppContext, settings: impl FnOnce(&mut Settings)) -> Fixture {
    fixture_with(cx, |_| {}, settings)
}

fn fixture_with(
    cx: &mut TestAppContext,
    prepare: impl FnOnce(&Path),
    settings: impl FnOnce(&mut Settings),
) -> Fixture {
    private_cache();
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let base = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    let root = base.join("Pictures");
    let config = base.join("config");
    fs::create_dir_all(root.join("Documents").join("sub")).unwrap();
    fs::write(root.join("Documents").join("report.txt"), "x").unwrap();
    fs::create_dir_all(root.join("vacation")).unwrap();
    png(&root.join("vacation").join("beach.png"), 64, [20, 120, 230]);
    png(
        &root.join("vacation").join("sunset.png"),
        64,
        [240, 150, 20],
    );
    fs::create_dir_all(&config).unwrap();
    fs::write(root.join("notes.txt"), "notes").unwrap();
    png(&root.join("photo.png"), 400, RED);
    for i in 0..30 {
        fs::write(root.join(format!("z{i:03}.txt")), "").unwrap();
    }
    prepare(&root);
    let start = wire(&root);
    let store = config.join("gpui-state.json");
    let watcher = ManualWatcher::default();
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(Some(store));
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(watcher.clone());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        state.settings.view_mode = "tiles".into();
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
        watcher,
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

fn id(text: impl Into<String>) -> SharedString {
    SharedString::from(text.into())
}

fn find(cx: &mut TestAppContext, fx: &Fixture, id: impl Into<ElementId>) -> Option<Bounds<Pixels>> {
    let id = id.into();
    cx.update_window(fx.handle, move |_, w, _| w.try_find(id).map(|e| e.bounds()))
        .unwrap()
}

fn tile(cx: &mut TestAppContext, fx: &Fixture, name: &str) -> Bounds<Pixels> {
    find(cx, fx, id(format!("entry-{}", path(fx, name))))
        .unwrap_or_else(|| panic!("{name}'s tile is drawn"))
}

fn icon(cx: &mut TestAppContext, fx: &Fixture, name: &str) -> Bounds<Pixels> {
    find(cx, fx, id(format!("icon-{}", path(fx, name))))
        .unwrap_or_else(|| panic!("{name}'s icon is drawn"))
}

/// The listed position of `name` (tile thumbnails are addressed by it).
fn pos(cx: &mut TestAppContext, fx: &Fixture, name: &str) -> usize {
    let want = path(fx, name);
    fx.ws.read_with(cx, |ws, cx| {
        let state = &ws.active_pane().read(cx).state;
        (0..state.len())
            .find(|&i| state.path_at(i) == want)
            .expect("listed")
    })
}

fn tile_thumb(cx: &mut TestAppContext, fx: &Fixture, name: &str) -> Option<Bounds<Pixels>> {
    let at = pos(cx, fx, name);
    find(cx, fx, ("tile-thumb", at))
}

fn list_bounds(cx: &mut TestAppContext, fx: &Fixture) -> Bounds<Pixels> {
    let pane = fx.ws.read_with(cx, |ws, cx| ws.active_pane().read(cx).id);
    find(cx, fx, id(format!("pane-{pane}"))).expect("the list")
}

fn keys(cx: &mut TestAppContext, fx: &Fixture, keystrokes: &str) {
    cx.simulate_keystrokes(fx.handle, keystrokes);
    settle(cx, fx);
}

fn click_id(cx: &mut TestAppContext, fx: &Fixture, target: &str) {
    let target = id(target);
    cx.update_window(fx.handle, |_, w, cx| w.click(target, cx))
        .unwrap();
    settle(cx, fx);
}

fn texts_in(cx: &mut TestAppContext, fx: &Fixture, container: &str) -> Vec<(String, f32)> {
    let want = ElementId::from(id(container));
    cx.update_window(fx.handle, |_, w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.path().contains(&want))
            .map(|t| (t.text().to_string(), f32::from(t.bounds().left())))
            .collect()
    })
    .unwrap()
}

/// Picks a size in the Settings dialog, as a user does.
fn set_size(cx: &mut TestAppContext, fx: &Fixture, size: ThumbnailSize) {
    keys(cx, fx, "ctrl-,");
    // Search for the row: the Appearance section is taller than the window.
    cx.simulate_input(fx.handle, "thumbnail size");
    settle(cx, fx);
    // A dropdown, as the WebView's `<select>`: open it, then pick.
    click_id(cx, fx, "setting-select-thumbnail-size");
    click_id(
        cx,
        fx,
        &format!("setting-opt-thumbnail-size-{}", size.as_str()),
    );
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

fn thumbs(cx: &mut TestAppContext, p: &str) -> Vec<Arc<RenderImage>> {
    cx.update(|cx| ui::thumbnails::ready_for_path(p, cx))
}

fn width_of(image: &RenderImage) -> u32 {
    image.size(0).width.0 as u32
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

#[gpui_kit::test]
fn the_settings_row_offers_four_sizes_and_small_is_the_default(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_| {});
    keys(cx, &fx, "ctrl-,");
    cx.simulate_input(fx.handle, "thumbnail size");
    settle(cx, &fx);
    // A dropdown, as the WebView's `<select>`: its options list on open.
    click_id(cx, &fx, "setting-select-thumbnail-size");
    let mut options = texts_in(cx, &fx, "setting-options-thumbnail-size");
    options.sort_by(|a, b| a.1.total_cmp(&b.1));
    let labels: Vec<&str> = options.iter().map(|(t, _)| t.as_str()).collect();
    assert_eq!(labels, ["Small", "Medium", "Large", "Extra Large"]);
    assert!(texts_in(cx, &fx, "setting-thumbnail-size")
        .iter()
        .any(|(t, _)| t == "Thumbnail Size"));
    let size = fx
        .ws
        .read_with(cx, |_, cx| AppState::get(cx).settings.thumbnail_size());
    assert_eq!(size, ThumbnailSize::Small);
}

/// Each size resizes the tile icons and the grid's columns, and the choice
/// is written to settings.json for the next start.
#[gpui_kit::test]
fn each_size_resizes_tile_icons_and_grid_columns_and_persists(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_| {});
    // Small last: it is the default, so picking it first writes nothing.
    for size in [
        ThumbnailSize::Medium,
        ThumbnailSize::Large,
        ThumbnailSize::XLarge,
        ThumbnailSize::Small,
    ] {
        set_size(cx, &fx, size);
        let layout = tile_layout(size);
        let icon = icon(cx, &fx, "notes.txt");
        assert!(
            near(icon.size.width, layout.icon()) && near(icon.size.height, layout.icon()),
            "{size:?}: icon {icon:?}"
        );
        // Tracks share the row (`minmax(0, 1fr)`): at least the minimum,
        // and short of room for another column.
        let first = tile(cx, &fx, "notes.txt");
        let width = f32::from(first.size.width);
        assert!(
            width >= layout.min_width - 0.5 && width < 2.0 * layout.min_width + layout.gap,
            "{size:?}: tile width {first:?}"
        );
        // As many columns as fit the list at that width, each on its gap.
        let list = list_bounds(cx, &fx);
        let expected = ((f32::from(list.size.width) - 16.0 + layout.gap)
            / (layout.min_width + layout.gap))
            .floor() as usize;
        let names: Vec<String> = (0..30).map(|i| format!("z{i:03}.txt")).collect();
        let row_lefts: Vec<f32> = ["Documents", "vacation", "notes.txt", "photo.png"]
            .iter()
            .map(|n| n.to_string())
            .chain(names)
            .filter_map(|n| find(cx, &fx, id(format!("entry-{}", path(&fx, &n)))))
            .filter(|b| (b.top() - first.top()).abs() < px(0.5))
            .map(|b| f32::from(b.left()))
            .collect();
        assert_eq!(row_lefts.len(), expected, "{size:?}: columns in a row");
        for w in row_lefts.windows(2) {
            assert!(
                (w[1] - w[0] - width - layout.gap).abs() <= 1.0,
                "{size:?}: tiles sit a track + gap apart: {row_lefts:?}"
            );
        }
        assert_eq!(
            settings_file(&fx)["thumbnailSize"],
            Value::String(size.as_str().into())
        );
        let store = fx.config.join("gpui-state.json");
        assert_eq!(
            AppState::new(Some(store)).settings.thumbnail_size(),
            size,
            "survives a restart"
        );
    }
}

/// At Large and Extra Large an image tile's thumbnail fills the bigger
/// square, made anew at twice that size (not the small one scaled up).
#[gpui_kit::test]
fn image_thumbnails_render_at_large_and_extra_large(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_| {});
    let photo = path(&fx, "photo.png");
    for size in [ThumbnailSize::Large, ThumbnailSize::XLarge] {
        set_size(cx, &fx, size);
        let layout = tile_layout(size);
        wait_for(cx, &fx, &format!("the {size:?} thumbnail"), |cx| {
            thumbs(cx, &photo)
                .iter()
                .any(|i| width_of(i) == layout.tile.generate)
        });
        wait_for(cx, &fx, "the thumbnail drawn", |cx| {
            tile_thumb(cx, &fx, "photo.png").is_some()
        });
        let b = tile_thumb(cx, &fx, "photo.png").unwrap();
        assert!(
            near(b.size.width, layout.icon()) && near(b.size.height, layout.icon()),
            "{size:?}: the thumbnail fills the {}px square: {b:?}",
            layout.icon()
        );
        let tile = tile(cx, &fx, "photo.png");
        assert!(tile.contains(&b.origin), "inside its tile");
        assert!(thumbs(cx, &photo)
            .iter()
            .any(|i| near_rgb(centre_rgb(i), RED)));
    }
}

fn mouse(cx: &mut TestAppContext, fx: &Fixture, at: Point<Pixels>, down: bool) {
    cx.update_window(fx.handle, |_, w, cx| {
        let event = if down {
            MouseDownEvent {
                button: MouseButton::Left,
                position: at,
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            }
            .to_platform_input()
        } else {
            MouseUpEvent {
                button: MouseButton::Left,
                position: at,
                modifiers: Modifiers::default(),
                click_count: 1,
            }
            .to_platform_input()
        };
        w.dispatch_event(event, cx);
    })
    .unwrap();
}

/// A thumbnail that lands while the pointer is pressed on its tile does not
/// lose the press: the release selects the image and the preview shows it
/// (#846).
#[gpui_kit::test]
fn a_thumbnail_landing_during_a_press_keeps_the_selection_and_preview(cx: &mut TestAppContext) {
    let fx = fixture_with(
        cx,
        // Big enough that its thumbnail lands well after the press.
        |root| png(&root.join("big.png"), 2400, RED),
        |s| {
            s.view_mode = "details".into();
            s.thumbnail_size = "xlarge".into();
            s.show_preview_pane = true;
        },
    );
    let big = path(&fx, "big.png");
    // Tiles draw once (asking for the thumbnail) and the press lands at
    // once, before the platform has made it.
    cx.update_window(fx.handle, |_, w, cx| {
        w.dispatch_action(Box::new(Run::keys(CommandId::ViewTiles)), cx)
    })
    .unwrap();
    cx.update_window(fx.handle, |_, w, cx| w.render_frame(cx))
        .unwrap();
    let pressed = id(format!("icon-{big}"));
    let at = cx
        .update_window(fx.handle, |_, w, _| w.try_find(pressed).map(|e| e.bounds()))
        .unwrap()
        .expect("big.png's icon is drawn")
        .center();
    mouse(cx, &fx, at, true);
    assert!(tile_thumb(cx, &fx, "big.png").is_none(), "still the icon");
    wait_for(cx, &fx, "the thumbnail during the press", |cx| {
        tile_thumb(cx, &fx, "big.png").is_some()
    });
    mouse(cx, &fx, at, false);
    settle(cx, &fx);
    let cursor = fx.ws.read_with(cx, |ws, cx| {
        let state = &ws.active_pane().read(cx).state;
        (
            state.selection.cursor().map(str::to_string),
            state.selection.count(),
        )
    });
    assert_eq!(cursor, (Some(big.clone()), 1), "the image is selected");
    wait_for(cx, &fx, "the preview's image", |cx| {
        find(cx, &fx, "preview-image").is_some()
    });
    let named = cx
        .update_window(fx.handle, |_, w, _| {
            w.try_find_by_label("big.png").is_some()
        })
        .unwrap();
    assert!(named, "the preview names big.png");
}

// ── Folder previews (`e2e/folder-thumbnails.spec.ts`) ─────────────────────

fn folder_part(
    cx: &mut TestAppContext,
    fx: &Fixture,
    part: &str,
    name: &str,
) -> Option<Bounds<Pixels>> {
    find(cx, fx, id(format!("folder-{part}-{}", path(fx, name))))
}

fn photo(cx: &mut TestAppContext, fx: &Fixture, name: &str, i: usize) -> Option<Bounds<Pixels>> {
    find(cx, fx, id(format!("folder-photo-{}-{i}", path(fx, name))))
}

/// At Large a folder holding images shows them inside its folder glyph:
/// the first in front, the second behind, each a real decoded thumbnail,
/// between the glyph's back panel and front flap.
#[gpui_kit::test]
fn a_folder_with_images_shows_its_photos_at_large(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_| {});
    set_size(cx, &fx, ThumbnailSize::Large);
    wait_for(cx, &fx, "vacation's preview", |cx| {
        folder_part(cx, &fx, "thumb", "vacation").is_some()
    });
    let beach = path(&fx, "vacation/beach.png");
    wait_for(cx, &fx, "the front photo's thumbnail", |cx| {
        thumbs(cx, &beach)
            .iter()
            .any(|i| near_rgb(centre_rgb(i), [20, 120, 230]))
    });
    let square = folder_part(cx, &fx, "thumb", "vacation").unwrap();
    assert!(
        near(square.size.width, 96.) && near(square.size.height, 96.),
        "{square:?}"
    );
    for part in ["back", "front"] {
        let layer = folder_part(cx, &fx, part, "vacation").expect("the glyph's layers");
        assert_eq!(layer, square, "{part} covers the square");
    }
    let front = photo(cx, &fx, "vacation", 0).expect("the front photo");
    let back = photo(cx, &fx, "vacation", 1).expect("the photo behind");
    assert!(
        photo(cx, &fx, "vacation", 2).is_none(),
        "two images, two photos"
    );
    for b in [front, back] {
        assert!(
            square.contains(&b.origin)
                && b.right() <= square.right()
                && b.bottom() <= square.bottom(),
            "inside the folder: {b:?} in {square:?}"
        );
    }
    assert!(
        front.size.width > back.size.width,
        "the front photo is the larger"
    );
    let sunset = path(&fx, "vacation/sunset.png");
    wait_for(cx, &fx, "the back photo's thumbnail", |cx| {
        !thumbs(cx, &sunset).is_empty()
    });
}

/// AUD-7c, `FolderThumbnail.svelte` over `ThumbnailImage.svelte`: each
/// folder-preview photo, the turned back one too, draws its pixelated micro
/// thumbnail first and the full one fades in over it, so no photo is a
/// blank box; the micro layer is gone once the fade ends.
#[gpui_kit::test]
fn folder_photos_fade_in_over_their_micro_layer(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_| {});
    set_size(cx, &fx, ThumbnailSize::Large);
    cx.update(|cx| cx.set_reduce_motion(false));
    let folder = path(&fx, "vacation");
    let layer = |cx: &mut TestAppContext, i: usize, micro: bool| {
        let prefix = if micro { "micro-" } else { "" };
        find(
            cx,
            &fx,
            id(format!("{prefix}thumb-img-folder-{folder}-{i}")),
        )
        .is_some()
    };
    // Per frame, per photo: (micro drawn, full drawn).
    let mut seen: Vec<[(bool, bool); 2]> = Vec::new();
    for _ in 0..2000 {
        cx.executor().advance_clock(Duration::from_millis(8));
        cx.run_until_parked();
        cx.update_window(fx.handle, |_, w, cx| {
            w.simulate_next_frame(cx);
            w.render_frame(cx)
        })
        .unwrap();
        let frame = [0, 1].map(|i| (layer(cx, i, true), layer(cx, i, false)));
        if frame.iter().any(|p| p.0 || p.1) {
            seen.push(frame);
        }
        if frame.iter().all(|p| p.1) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    for i in 0..2 {
        let photo: Vec<(bool, bool)> = seen.iter().map(|f| f[i]).collect();
        let landed = photo
            .iter()
            .position(|p| p.1)
            .expect("the full photo lands");
        assert!(
            photo[landed..].first() == Some(&(true, true)),
            "photo {i}: the full one fades in over its micro layer: {photo:?}"
        );
        assert!(
            photo[..landed].iter().all(|p| p.0 && !p.1),
            "photo {i}: never a blank box before it: {photo:?}"
        );
    }
    cx.executor().advance_clock(Duration::from_millis(300));
    settle(cx, &fx);
    for i in 0..2 {
        assert!(layer(cx, i, false), "photo {i}: the full image stays");
        assert!(!layer(cx, i, true), "photo {i}: the micro layer is gone");
    }
}

/// `.back-photo.left`'s and `.right`'s `rotate(-6deg)` and `rotate(6deg)`
/// (RM-15): a folder with three images fans its back pair, each turned
/// about its box's centre with clear, antialiased corners, painted over
/// the turned bounds while the box itself stays put.
#[gpui_kit::test]
fn the_back_photos_fan_out_turned_six_degrees_each_way(cx: &mut TestAppContext) {
    let fx = fixture_with(
        cx,
        |root| {
            let fan = root.join("fan");
            fs::create_dir(&fan).unwrap();
            png(&fan.join("a.png"), 64, RED);
            png(&fan.join("b.png"), 64, [20, 200, 40]);
            png(&fan.join("c.png"), 64, [20, 120, 230]);
        },
        |_| {},
    );
    set_size(cx, &fx, ThumbnailSize::Large);
    let alpha = |bytes: &[u8], w: usize, x: usize, y: usize| bytes[(y * w + x) * 4 + 3];
    for (i, name, rgb, left) in [
        (1, "b.png", [20, 200, 40], true),
        (2, "c.png", [20, 120, 230], false),
    ] {
        let image = path(&fx, &format!("fan/{name}"));
        wait_for(cx, &fx, name, |cx| {
            !thumbs(cx, &image).is_empty()
                && find(
                    cx,
                    &fx,
                    id(format!("thumb-img-folder-{}-{i}", path(&fx, "fan"))),
                )
                .is_some()
        });
        let bitmap = thumbs(cx, &image).remove(0);
        let size = bitmap.size(0);
        let (w, h) = (size.width.0 as usize, size.height.0 as usize);
        assert_eq!(w, h, "{name}: square");
        let bytes = bitmap.as_bytes(0).unwrap();
        for (x, y) in [(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)] {
            assert_eq!(alpha(bytes, w, x, y), 0, "{name}: clear corner ({x}, {y})");
        }
        assert!(near_rgb(centre_rgb(&bitmap), rgb), "{name}: the photo");
        // The topmost opaque pixel: right of centre for the left photo
        // (turned anticlockwise), left of it for the right one.
        let top = (0..h)
            .find_map(|y| (0..w).find(|&x| alpha(bytes, w, x, y) > 200))
            .expect("painted");
        assert_eq!(
            top > w / 2,
            left,
            "{name}: turned the right way ({top} of {w})"
        );
        assert!(
            (0..h).any(|y| (1..200).contains(&alpha(bytes, w, w / 2, y))),
            "{name}: antialiased edge"
        );
        let photo_box = photo(cx, &fx, "fan", i).expect("the photo's box");
        let painted = find(
            cx,
            &fx,
            id(format!("thumb-img-folder-{}-{i}", path(&fx, "fan"))),
        )
        .unwrap();
        assert!(
            painted.size.width > photo_box.size.width * 1.09,
            "{name}: the turned bounds {painted:?} {photo_box:?}"
        );
        let gap = painted.center() - photo_box.center();
        assert!(
            gap.x.abs() < px(0.6) && gap.y.abs() < px(0.6),
            "{name}: centred on its box: {gap:?}"
        );
    }
    // The front photo stays upright.
    let front = thumbs(cx, &path(&fx, "fan/a.png")).remove(0);
    let bytes = front.as_bytes(0).unwrap();
    assert_eq!(bytes[3], 255, "the front photo is not turned");
}

/// Element `id` drawn inside element `scope`.
#[cfg(unix)] // Its callers are unix-only.
fn holds(cx: &mut TestAppContext, fx: &Fixture, scope: &str, id: &str) -> usize {
    let scope = ElementId::from(SharedString::from(scope.to_string()));
    let id = ElementId::from(SharedString::from(id.to_string()));
    cx.update_window(fx.handle, |_, w, _| {
        gpui_kit::base::test_support::snapshots(w)
            .iter()
            .filter(|e| e.visible() && e.path().contains(&scope) && e.path().last() == Some(&id))
            .count()
    })
    .unwrap()
}

/// `FolderThumbnail.svelte`: a preview folder is drawn in the window's
/// icon pack (`data-icon-theme`: filled for Material and Classic, the
/// outline for Minimal and Catppuccin, `.outlined-folder`), and a repository's or a link's
/// preview keeps its emblem or arrow (`FolderDecoration`, thumbnail
/// surface), as its plain icon does.
#[cfg(unix)]
#[gpui_kit::test]
fn folder_previews_follow_the_icon_pack_and_keep_their_decoration(cx: &mut TestAppContext) {
    let fx = fixture_with(
        cx,
        |root| {
            let project = root.join("project");
            fs::create_dir(&project).unwrap();
            png(&project.join("shot.png"), 64, RED);
            let out = std::process::Command::new("git")
                .args(["init", "-q"])
                .current_dir(&project)
                .output()
                .expect("git");
            assert!(out.status.success(), "{out:?}");
            std::os::unix::fs::symlink(root.join("vacation"), root.join("album")).unwrap();
        },
        |_| {},
    );
    set_size(cx, &fx, ThumbnailSize::Large);
    let thumb = |name: &str| format!("folder-thumb-{}", path(&fx, name));
    for pack in ["material", "classic", "minimal", "catppuccin"] {
        cx.update(|cx| AppState::update_settings(cx, |s| s.icon_theme = pack.into()));
        wait_for(cx, &fx, "the three previews", |cx| {
            ["vacation", "project", "album"]
                .iter()
                .all(|name| folder_part(cx, &fx, "thumb", name).is_some())
        });
        let mark = format!("icon-{pack}");
        for (name, repo, linked) in [("vacation", 0, 0), ("project", 1, 0), ("album", 0, 1)] {
            assert_eq!(holds(cx, &fx, &thumb(name), &mark), 1, "{pack} {name}");
            assert_eq!(
                holds(cx, &fx, &thumb(name), "outlined-folder"),
                usize::from(matches!(pack, "minimal" | "catppuccin")),
                "{pack} {name}: outlined"
            );
            assert_eq!(
                holds(cx, &fx, &thumb(name), "git-repo-folder"),
                repo,
                "{pack} {name}: the repository's emblem"
            );
            assert_eq!(
                holds(cx, &fx, &thumb(name), "linked-folder"),
                linked,
                "{pack} {name}: the link's arrow"
            );
        }
    }
}

/// A folder without images keeps its plain folder icon, and that glyph is
/// the size of a preview folder's (#148).
#[gpui_kit::test]
fn an_imageless_folder_keeps_its_icon_at_the_preview_glyphs_size(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_| {});
    set_size(cx, &fx, ThumbnailSize::Large);
    wait_for(cx, &fx, "vacation's preview", |cx| {
        folder_part(cx, &fx, "thumb", "vacation").is_some()
    });
    assert!(
        folder_part(cx, &fx, "thumb", "Documents").is_none(),
        "no images, no preview"
    );
    let plain = icon(cx, &fx, "Documents");
    let glyph = folder_part(cx, &fx, "back", "vacation").unwrap();
    assert!(
        (plain.size.width - glyph.size.width).abs() < px(1.)
            && (plain.size.height - glyph.size.height).abs() < px(1.),
        "the same folder size: {plain:?} vs {glyph:?}"
    );
}

/// A preview follows changes inside its folder that its parent's listing
/// never shows (`FolderThumbnail.svelte` watches each visible folder): a
/// photo rewritten in place, and a first image added to an imageless folder.
#[gpui_kit::test]
fn folder_previews_follow_changes_inside_the_folder(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_| {});
    set_size(cx, &fx, ThumbnailSize::Large);
    let beach = path(&fx, "vacation/beach.png");
    wait_for(cx, &fx, "the blue front photo", |cx| {
        thumbs(cx, &beach)
            .iter()
            .any(|i| near_rgb(centre_rgb(i), [20, 120, 230]))
    });
    // Rewrite the photo in place; the folder's own mtime stays put, so the
    // parent listing has nothing new to report.
    let vacation = fx.root.join("vacation");
    let folder_mtime = fs::metadata(&vacation).unwrap().modified().unwrap();
    png(&vacation.join("beach.png"), 64, [20, 200, 40]);
    common::set_dir_mtime(&vacation, folder_mtime);
    assert_eq!(fx.watcher.changed(&vacation), 1, "the folder is watched");
    wait_for(cx, &fx, "the green rewrite", |cx| {
        thumbs(cx, &beach)
            .iter()
            .any(|i| near_rgb(centre_rgb(i), [20, 200, 40]))
    });
    // A first image in Documents gives it a preview.
    let documents = fx.root.join("Documents");
    assert!(folder_part(cx, &fx, "thumb", "Documents").is_none());
    png(&documents.join("first.png"), 64, RED);
    fx.watcher.changed(&documents);
    wait_for(cx, &fx, "Documents' first preview", |cx| {
        folder_part(cx, &fx, "thumb", "Documents").is_some()
    });
}

/// #2631: a folder that only wraps another shows that one's images, and
/// follows changes in it, which its own listing never shows.
#[gpui_kit::test]
fn a_folder_previews_its_only_subfolder_and_follows_it(cx: &mut TestAppContext) {
    let prepare = |root: &Path| {
        fs::create_dir_all(root.join("candidates/dawn")).unwrap();
        png(&root.join("candidates/dawn/a.png"), 64, [20, 120, 230]);
    };
    let fx = fixture_with(cx, prepare, |_| {});
    set_size(cx, &fx, ThumbnailSize::Large);
    let inner = path(&fx, "candidates/dawn/a.png");
    let shows = |cx: &mut TestAppContext, rgb: [u8; 3]| {
        (thumbs(cx, &inner).iter()).any(|i| near_rgb(centre_rgb(i), rgb))
    };
    wait_for(cx, &fx, "the inner photo", |cx| shows(cx, [20, 120, 230]));
    let dawn = fx.root.join("candidates/dawn");
    let mtime = fs::metadata(&dawn).unwrap().modified().unwrap();
    png(&dawn.join("a.png"), 64, [20, 200, 40]);
    common::set_dir_mtime(&dawn, mtime);
    assert_eq!(fx.watcher.changed(&dawn), 1, "the subfolder is watched");
    wait_for(cx, &fx, "the green rewrite", |cx| shows(cx, [20, 200, 40]));

    // With a second subfolder neither stands for the folder.
    fs::create_dir(fx.root.join("candidates/moon")).unwrap();
    fx.watcher.changed(&fx.root.join("candidates"));
    wait_for(cx, &fx, "the plain folder", |cx| {
        folder_part(cx, &fx, "thumb", "candidates").is_none()
    });
    assert_eq!(fx.watcher.changed(&dawn), 0, "no longer watched");
}

#[gpui_kit::test]
fn small_and_medium_tiles_never_show_folder_previews(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_| {});
    for size in [ThumbnailSize::Medium, ThumbnailSize::Small] {
        set_size(cx, &fx, size);
        std::thread::sleep(Duration::from_millis(100));
        settle(cx, &fx);
        assert!(
            folder_part(cx, &fx, "thumb", "vacation").is_none(),
            "{size:?}: the plain icon"
        );
        assert!(near(
            icon(cx, &fx, "vacation").size.width,
            tile_layout(size).icon()
        ));
    }
    set_size(cx, &fx, ThumbnailSize::XLarge);
    wait_for(cx, &fx, "the Extra Large preview", |cx| {
        photo(cx, &fx, "vacation", 0).is_some()
    });
    let square = folder_part(cx, &fx, "thumb", "vacation").unwrap();
    assert!(near(square.size.width, 128.), "{square:?}");
}

/// A previewed folder's watch registers on the blocking pool, never the UI
/// thread (PV-a2-W1): the tile draws while it hangs, and the folder is
/// heard once it lands.
#[gpui_kit::test]
fn a_hung_preview_folder_watch_registration_leaves_the_tiles_drawing(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_| {});
    let vacation = fx.root.join("vacation");
    fx.watcher.stall(&vacation);
    set_size(cx, &fx, ThumbnailSize::Large);
    wait_for(cx, &fx, "vacation's preview", |cx| {
        folder_part(cx, &fx, "thumb", "vacation").is_some()
    });
    assert_eq!(fx.watcher.changed(&vacation), 0, "not registered yet");
    fx.watcher.release(&vacation);
    settle(cx, &fx);
    assert_eq!(fx.watcher.changed(&vacation), 1, "the folder is watched");
}

/// A folder preview whose watch the platform refused is not asked for at
/// every redraw: it waits for the pane's listing to reload, as a refused
/// peek watch waits for its next update (PV-a2-W1).
#[gpui_kit::test]
fn a_refused_preview_folder_watch_is_tried_again(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_| {});
    let vacation = fx.root.join("vacation");
    fx.watcher.refuse(&vacation, true);
    set_size(cx, &fx, ThumbnailSize::Large);
    wait_for(cx, &fx, "vacation's preview", |cx| {
        folder_part(cx, &fx, "thumb", "vacation").is_some()
    });
    redraw(cx, &fx, 5);
    assert_eq!(fx.watcher.live(&vacation), 0);
    let asked = fx.watcher.asked(&vacation);
    fx.watcher.refuse(&vacation, false);
    redraw(cx, &fx, 20);
    assert_eq!(
        fx.watcher.asked(&vacation),
        asked,
        "redraws asked for the refused watch again"
    );
    // The listing reloads (the root's watch hears a change).
    assert_eq!(fx.watcher.changed(&fx.root), 1);
    cx.executor().advance_clock(Duration::from_millis(1000));
    wait_for(cx, &fx, "the refused watch asked for again", |cx| {
        redraw(cx, &fx, 1);
        fx.watcher.live(&vacation) == 1
    });
}

/// More folder previews than the watch cap the shell once had (DV2-R3).
const FORMER_PREVIEW_WATCH_CAP: usize = 12;

fn preview_epoch(cx: &mut TestAppContext, fx: &Fixture, name: &str) -> (u64, u64) {
    let p = path(fx, name);
    cx.update(|cx| explorer_gpui::ui::resolutions::empty_key(p, false, (None, 0), cx).epoch)
}

/// Draws `frames` frames of the same screen, as a hover or a caret blink
/// does, without waiting for anything to settle: bounded however the
/// watches behave.
fn redraw(cx: &mut TestAppContext, fx: &Fixture, frames: usize) {
    for _ in 0..frames {
        cx.run_until_parked();
        cx.update_window(fx.handle, |_, w, cx| w.render_frame(cx))
            .unwrap();
        std::thread::sleep(Duration::from_millis(10));
    }
    cx.run_until_parked();
}

/// Ends the test binary if the test that holds it outlives `limit`: a
/// repaint loop inside GPUI's scheduler never hands control back to the
/// test, so no assertion of its own could stop it.
struct Watchdog(Arc<std::sync::atomic::AtomicBool>);

impl Watchdog {
    fn new(what: &'static str, limit: Duration) -> Self {
        use std::sync::atomic::Ordering;
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = done.clone();
        std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + limit;
            while std::time::Instant::now() < deadline {
                if flag.load(Ordering::SeqCst) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            eprintln!("{what}: still running after {limit:?}, never settled");
            std::process::exit(101);
        });
        Self(done)
    }
}

impl Drop for Watchdog {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

/// DV2 review: more folder previews on screen than the watch cap settle.
/// Sixteen picture folders, each holding one photo, at Large: more folder
/// previews on screen than the old watch cap.
fn many_preview_folders(cx: &mut TestAppContext) -> (Fixture, Vec<String>) {
    let names: Vec<String> = (0..16).map(|i| format!("a{i:02}")).collect();
    let fx = fixture_with(
        cx,
        |root| {
            for i in 0..16u8 {
                let d = root.join(format!("a{i:02}"));
                fs::create_dir_all(&d).unwrap();
                png(&d.join("p.png"), 32, [10 * i, 100, 200]);
            }
        },
        |_| {},
    );
    set_size(cx, &fx, ThumbnailSize::Large);
    (fx, names)
}

fn previews_shown(cx: &mut TestAppContext, fx: &Fixture, names: &[String]) -> Vec<String> {
    names
        .iter()
        .filter(|n| folder_part(cx, fx, "thumb", n).is_some())
        .cloned()
        .collect()
}

/// Each frame used to evict a watched folder still on screen for another,
/// whose registration landed, repainted the window and evicted again, for
/// ever. Redrawing the same screen now registers nothing and starts no new
/// preview epoch, and every folder on screen is watched (DV2-R3: no cap,
/// as `FolderThumbnail.svelte` watches every tile near the viewport).
#[gpui_kit::test]
fn many_folder_previews_on_screen_settle_without_registering_again(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::new(
        "many_folder_previews_on_screen_settle_without_registering_again",
        Duration::from_secs(60),
    );
    let started = std::time::Instant::now();
    let (fx, names) = many_preview_folders(cx);
    wait_for(cx, &fx, "more previews on screen than the old cap", |cx| {
        previews_shown(cx, &fx, &names).len() > FORMER_PREVIEW_WATCH_CAP
    });
    redraw(cx, &fx, 20);
    let dirs: Vec<PathBuf> = names.iter().map(|n| fx.root.join(n)).collect();
    let asked = |fx: &Fixture| dirs.iter().map(|d| fx.watcher.asked(d)).sum::<usize>();
    let epochs = |cx: &mut TestAppContext| -> Vec<(u64, u64)> {
        names.iter().map(|n| preview_epoch(cx, &fx, n)).collect()
    };
    let (asked_before, epochs_before) = (asked(&fx), epochs(cx));
    redraw(cx, &fx, 30);
    assert_eq!(
        asked(&fx),
        asked_before,
        "redrawing the same screen registered preview watches again"
    );
    assert_eq!(
        epochs(cx),
        epochs_before,
        "redrawing the same screen started new preview epochs"
    );
    let on_screen = previews_shown(cx, &fx, &names);
    let watched: Vec<&String> = names
        .iter()
        .zip(&dirs)
        .filter(|(_, d)| fx.watcher.live(d) > 0)
        .map(|(n, _)| n)
        .collect();
    assert_eq!(
        watched.len(),
        on_screen.len(),
        "every folder on screen is watched: {watched:?} of {on_screen:?}"
    );
    assert!(
        watched.iter().all(|n| on_screen.contains(n)),
        "only folders on screen are watched: {watched:?} of {on_screen:?}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(30),
        "{:?}",
        started.elapsed()
    );
}

/// DV2-R3: with more folder previews on screen than the old cap of 12, a
/// photo rewritten in place in any of them (which the parent's listing
/// does not show) is heard by that folder's own watch and its preview
/// redrawn. The thirteenth and later folders used to get no watch.
#[gpui_kit::test]
fn every_preview_on_a_crowded_screen_follows_a_rewritten_photo(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::new(
        "every_preview_on_a_crowded_screen_follows_a_rewritten_photo",
        Duration::from_secs(60),
    );
    let (fx, names) = many_preview_folders(cx);
    wait_for(cx, &fx, "more previews on screen than the old cap", |cx| {
        previews_shown(cx, &fx, &names).len() > FORMER_PREVIEW_WATCH_CAP
    });
    redraw(cx, &fx, 5);
    let on_screen = previews_shown(cx, &fx, &names);
    for name in &on_screen {
        let dir = fx.root.join(name);
        let photo = path(&fx, &format!("{name}/p.png"));
        wait_for(cx, &fx, "the photo's first thumbnail", |cx| {
            !thumbs(cx, &photo).is_empty()
        });
        let folder_mtime = fs::metadata(&dir).unwrap().modified().unwrap();
        png(&dir.join("p.png"), 64, [20, 200, 40]);
        common::set_dir_mtime(&dir, folder_mtime);
        assert_eq!(
            fx.watcher.changed(&dir),
            1,
            "{name}'s preview watch hears the rewrite ({} on screen)",
            on_screen.len()
        );
        wait_for(cx, &fx, "the green rewrite", |cx| {
            thumbs(cx, &photo)
                .iter()
                .any(|i| near_rgb(centre_rgb(i), [20, 200, 40]))
        });
    }
}

/// A preview folder's watch landing on a folder that did not change while
/// it registered reads it again but starts no new preview epoch: the
/// window is not repainted for nothing.
#[gpui_kit::test]
fn a_preview_watch_landing_on_an_unchanged_folder_starts_no_new_epoch(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_| {});
    let vacation = fx.root.join("vacation");
    fx.watcher.stall(&vacation);
    set_size(cx, &fx, ThumbnailSize::Large);
    wait_for(cx, &fx, "vacation's preview", |cx| {
        folder_part(cx, &fx, "thumb", "vacation").is_some()
    });
    let before = preview_epoch(cx, &fx, "vacation");
    fx.watcher.release(&vacation);
    settle(cx, &fx);
    assert_eq!(fx.watcher.live(&vacation), 1, "the folder is watched");
    assert_eq!(
        preview_epoch(cx, &fx, "vacation"),
        before,
        "an unchanged folder kept its preview epoch"
    );
}

/// A photo rewritten while its folder's preview watch registers shows once
/// the watch lands, though no watch heard the rewrite and the parent's
/// listing has nothing new (watch-before-list, `watch_slot::landed`).
#[gpui_kit::test]
fn a_photo_rewritten_while_its_preview_watch_registers_shows(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_| {});
    let vacation = fx.root.join("vacation");
    fx.watcher.stall(&vacation);
    set_size(cx, &fx, ThumbnailSize::Large);
    let beach = path(&fx, "vacation/beach.png");
    wait_for(cx, &fx, "the blue front photo", |cx| {
        thumbs(cx, &beach)
            .iter()
            .any(|i| near_rgb(centre_rgb(i), [20, 120, 230]))
    });
    let folder_mtime = fs::metadata(&vacation).unwrap().modified().unwrap();
    png(&vacation.join("beach.png"), 64, [20, 200, 40]);
    common::set_dir_mtime(&vacation, folder_mtime);
    assert_eq!(fx.watcher.changed(&vacation), 0, "nothing hears it yet");
    fx.watcher.release(&vacation);
    wait_for(cx, &fx, "the green rewrite", |cx| {
        thumbs(cx, &beach)
            .iter()
            .any(|i| near_rgb(centre_rgb(i), [20, 200, 40]))
    });
}

/// A first file added to an empty folder while its preview watch registers
/// lifts the folder's empty ghosting once the watch lands: its own modified
/// time changed though its preview (none) did not, and no watch heard it.
#[gpui_kit::test]
fn a_file_added_to_an_empty_folder_while_its_preview_watch_registers_unghosts_it(
    cx: &mut TestAppContext,
) {
    let fx = fixture_with(
        cx,
        |root| fs::create_dir(root.join("empty")).unwrap(),
        |_| {},
    );
    let empty = fx.root.join("empty");
    fx.watcher.stall(&empty);
    set_size(cx, &fx, ThumbnailSize::Large);
    let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    let p = path(&fx, "empty");
    let quiet = |cx: &mut TestAppContext| {
        pane.read_with(cx, |pane, cx| pane.ghost(&p, cx))
            .map(|g| g.quiet_name)
    };
    wait_for(cx, &fx, "the empty folder ghosted", |cx| {
        quiet(cx) == Some(true)
    });
    fs::write(empty.join("first.txt"), "x").unwrap();
    assert_eq!(fx.watcher.changed(&empty), 0, "nothing hears it yet");
    fx.watcher.release(&empty);
    wait_for(cx, &fx, "the folder no longer ghosted", |cx| {
        quiet(cx) == Some(false)
    });
}

/// A file added to an empty folder in the same modified-time tick as its
/// listing (a filesystem with coarse timestamps) still lifts the ghosting
/// once the watch lands: what is drawn is compared, not the time.
#[gpui_kit::test]
fn a_file_added_in_the_listed_mtime_tick_while_the_watch_registers_unghosts_the_folder(
    cx: &mut TestAppContext,
) {
    let fx = fixture_with(
        cx,
        |root| fs::create_dir(root.join("empty")).unwrap(),
        |_| {},
    );
    let empty = fx.root.join("empty");
    fx.watcher.stall(&empty);
    set_size(cx, &fx, ThumbnailSize::Large);
    let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    let p = path(&fx, "empty");
    let quiet = |cx: &mut TestAppContext| {
        pane.read_with(cx, |pane, cx| pane.ghost(&p, cx))
            .map(|g| g.quiet_name)
    };
    wait_for(cx, &fx, "the empty folder ghosted", |cx| {
        quiet(cx) == Some(true)
    });
    let listed = fs::metadata(&empty).unwrap().modified().unwrap();
    fs::write(empty.join("first.txt"), "x").unwrap();
    common::set_dir_mtime(&empty, listed);
    assert_eq!(
        fs::metadata(&empty).unwrap().modified().unwrap(),
        listed,
        "the folder's modified time is the listed one"
    );
    assert_eq!(fx.watcher.changed(&empty), 0, "nothing hears it yet");
    fx.watcher.release(&empty);
    wait_for(cx, &fx, "the folder no longer ghosted", |cx| {
        quiet(cx) == Some(false)
    });
}

/// USER-3b: a Tiles folder with a preview drags as the preview: the ghost
/// draws the folder's back panel, its photos (real thumbnails) and its
/// front flap in the tile's icon square, not the plain folder icon.
#[gpui_kit::test]
fn a_tiles_folder_preview_drags_as_the_preview(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_| {});
    set_size(cx, &fx, ThumbnailSize::Large);
    wait_for(cx, &fx, "vacation's preview", |cx| {
        folder_part(cx, &fx, "thumb", "vacation").is_some()
    });
    let beach = path(&fx, "vacation/beach.png");
    wait_for(cx, &fx, "the front photo's thumbnail", |cx| {
        thumbs(cx, &beach)
            .iter()
            .any(|i| near_rgb(centre_rgb(i), [20, 120, 230]))
    });
    let from = tile(cx, &fx, "vacation").center();
    let to = from + gpui_kit::point(px(40.), px(30.));
    let send = |cx: &mut TestAppContext, e: gpui_kit::PlatformInput| {
        cx.update_window(fx.handle, |_, w, cx| {
            w.dispatch_event(e, cx);
        })
        .unwrap();
    };
    let moved = |at, held: bool| {
        MouseMoveEvent {
            position: at,
            pressed_button: held.then_some(MouseButton::Left),
            modifiers: Modifiers::default(),
        }
        .to_platform_input()
    };
    send(cx, moved(from, false));
    mouse(cx, &fx, from, true);
    for step in 1..=3 {
        let f = step as f32 / 3.;
        let at = gpui_kit::point(from.x + (to.x - from.x) * f, from.y + (to.y - from.y) * f);
        send(cx, moved(at, true));
    }
    settle(cx, &fx);
    let ghost_part = |cx: &mut TestAppContext, part: String| {
        cx.update_window(fx.handle, move |_, w, _| {
            w.within("drag-ghost").try_find(part).map(|e| e.bounds())
        })
        .unwrap()
    };
    let name = path(&fx, "vacation");
    let square = ghost_part(cx, format!("drag-ghost-folder-thumb-{name}"))
        .expect("the ghost draws the folder preview");
    assert!(
        near(square.size.width, 96.) && near(square.size.height, 96.),
        "{square:?}"
    );
    for part in ["back", "front"] {
        let layer = ghost_part(cx, format!("drag-ghost-folder-{part}-{name}"))
            .unwrap_or_else(|| panic!("the ghost's {part} layer"));
        assert_eq!(layer, square, "{part} covers the square");
    }
    let front = ghost_part(cx, format!("drag-ghost-folder-photo-{name}-0")).expect("front photo");
    assert!(
        square.contains(&front.origin) && front.right() <= square.right(),
        "{front:?} in {square:?}"
    );
    cx.update_window(fx.handle, |_, w, cx| cx.stop_active_drag(w))
        .unwrap();
}

/// USER-3b: a multi-drag starting from a Tiles folder with a preview paints
/// the composited folder preview (its photos between the back and front
/// flaps) into the rotated fanned copies, not just the plain folder icon.
#[gpui_kit::test]
fn a_tiles_folder_preview_multi_drag_turns_the_preview_into_the_fanned_copies(
    cx: &mut TestAppContext,
) {
    let fx = fixture(cx, |_| {});
    set_size(cx, &fx, ThumbnailSize::Large);
    wait_for(cx, &fx, "vacation's preview", |cx| {
        folder_part(cx, &fx, "thumb", "vacation").is_some()
    });
    let beach = path(&fx, "vacation/beach.png");
    wait_for(cx, &fx, "the front photo's thumbnail", |cx| {
        thumbs(cx, &beach)
            .iter()
            .any(|i| near_rgb(centre_rgb(i), [20, 120, 230]))
    });
    // Select both `vacation` and another entry, then drag from `vacation`.
    let other = tile(cx, &fx, "Documents").center();
    let from = tile(cx, &fx, "vacation").center();
    let to = from + gpui_kit::point(px(40.), px(30.));
    let send = |cx: &mut TestAppContext, e: gpui_kit::PlatformInput| {
        cx.update_window(fx.handle, |_, w, cx| {
            w.dispatch_event(e, cx);
        })
        .unwrap();
    };
    let moved = |at, held: bool| {
        MouseMoveEvent {
            position: at,
            pressed_button: held.then_some(MouseButton::Left),
            modifiers: Modifiers::default(),
        }
        .to_platform_input()
    };
    mouse(cx, &fx, other, true);
    mouse(cx, &fx, other, false);
    // Ctrl-click `vacation` and drag past the threshold.
    let secondary = cx.update(|cx| Modifiers::secondary_key(cx));
    send(cx, moved(from, false));
    send(
        cx,
        gpui_kit::MouseDownEvent {
            button: MouseButton::Left,
            position: from,
            modifiers: secondary,
            click_count: 1,
            first_mouse: false,
        }
        .to_platform_input(),
    );
    for step in 1..=3 {
        let f = step as f32 / 3.;
        let at = gpui_kit::point(from.x + (to.x - from.x) * f, from.y + (to.y - from.y) * f);
        send(cx, moved(at, true));
    }
    settle(cx, &fx);
    let has_stack = cx
        .update_window(fx.handle, |_, w, _| {
            w.within("drag-ghost")
                .try_find("drag-ghost-stack")
                .is_some()
        })
        .unwrap();
    assert!(has_stack, "multi-drag shows the fanned stack");
    let copies = cx.update(|cx| explorer_gpui::ui::pane::drag_ghost::rotated_copies(cx));
    assert!(
        !copies.is_empty(),
        "multi-drag produces rotated copies in the ghost stack"
    );
    // Each rotated copy holds blue pixels from `vacation/beach.png`
    // ([20, 120, 230] RGB -> [230, 120, 20] BGRA).
    let has_beach_blue = |img: &gpui_kit::RenderImage| {
        img.as_bytes(0).is_some_and(|bytes| {
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .any(|p| p[3] > 200 && near_rgb([p[2], p[1], p[0]], [20, 120, 230]))
        })
    };
    assert!(
        copies.iter().all(|c| has_beach_blue(c)),
        "rotated copies carry the folder preview's photo, not just the plain folder icon"
    );
    cx.update_window(fx.handle, |_, w, cx| cx.stop_active_drag(w))
        .unwrap();
}

fn texts_all(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    cx.update_window(fx.handle, |_, w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .map(|t| t.text().to_string())
            .collect()
    })
    .unwrap()
}

fn has_name_row(cx: &mut TestAppContext, fx: &Fixture, name: &str) -> bool {
    find(cx, fx, id(format!("tile-name-{}", path(fx, name)))).is_some()
}

/// #2226: with "Show File Names in Tiles" off a tile is its icon block
/// alone, in rows shorter than a named tile's and columns narrower; the
/// status bar says "Names hidden" and clicking it brings the names back.
#[gpui_kit::test]
fn hidden_names_leave_icon_only_tiles_and_the_status_bar_offers_them_back(cx: &mut TestAppContext) {
    let named = fixture(cx, |_| {});
    assert!(has_name_row(cx, &named, "notes.txt"));
    assert!(!texts_all(cx, &named).iter().any(|t| t == "Names hidden"));
    let (shown_icon, shown) = (icon(cx, &named, "notes.txt"), tile(cx, &named, "notes.txt"));
    let columns = |cx: &mut TestAppContext, fx: &Fixture| {
        let first = tile(cx, fx, "Documents").top();
        let names: Vec<String> = (0..30).map(|i| format!("z{i:03}.txt")).collect();
        ["Documents", "vacation", "notes.txt", "photo.png"]
            .iter()
            .map(|n| n.to_string())
            .chain(names)
            .filter_map(|n| find(cx, fx, id(format!("entry-{}", path(fx, &n)))))
            .filter(|b| (b.top() - first).abs() < px(0.5))
            .count()
    };
    let named_columns = columns(cx, &named);
    let fx = fixture(cx, |s| s.tile_names = false);
    assert!(!has_name_row(cx, &fx, "notes.txt"), "no name row");
    assert!(
        icon(cx, &fx, "notes.txt").size == shown_icon.size,
        "same icon"
    );
    assert!(
        columns(cx, &fx) > named_columns,
        "narrower columns fit more tiles per row"
    );
    let hidden = tile(cx, &fx, "notes.txt");
    assert!(
        hidden.size.height < shown.size.height,
        "shorter tiles: {hidden:?} vs {shown:?}"
    );
    assert!(
        find(cx, &fx, id("status-names-hidden")).is_some(),
        "the ? hint sits in the status bar (#2262)"
    );
    click_id(cx, &fx, "status-names-hidden");
    assert!(texts_all(cx, &fx)
        .iter()
        .any(|t| t == "File names are hidden"));
    click_id(cx, &fx, "status-names-show");
    assert!(has_name_row(cx, &fx, "notes.txt"), "names are back");
    assert!(find(cx, &fx, id("status-names-hidden")).is_none());
    assert!(cx.read(|cx| AppState::get(cx).settings.tile_names));

    // #2262: a folder with no images or videos keeps its names even when the
    // setting is off, and shows no hidden-names hint.
    let no_media = tempfile::tempdir().unwrap();
    let no_media_root = explorer_gpui::domain::wire::canonicalize(no_media.path()).unwrap();
    std::fs::write(no_media_root.join("readme.txt"), "hi").unwrap();
    cx.update(|cx| AppState::update_settings(cx, |s| s.tile_names = false));
    let dest = explorer_gpui::domain::wire::to_wire(&no_media_root);
    fx.ws.update(cx, |ws, cx| ws.navigate_active(&dest, cx));
    settle(cx, &fx);
    assert!(
        find(
            cx,
            &fx,
            id(format!(
                "tile-name-{}",
                explorer_gpui::domain::wire::to_wire(&no_media_root.join("readme.txt"))
            ))
        )
        .is_some(),
        "folder without media keeps tile names (#2262)"
    );
    assert!(
        find(cx, &fx, id("status-names-hidden")).is_none(),
        "no hidden-names hint when names are shown"
    );
}

/// #2226: inline rename edits a tile's visible name, so a Tiles pane with
/// names hidden opens no editor; a notice says why, with a "Show names"
/// action. Details rows keep their names, so rename works there.
#[gpui_kit::test]
fn renaming_in_tiles_without_names_explains_itself_and_can_show_them(cx: &mut TestAppContext) {
    let fx = fixture(cx, |s| s.tile_names = false);
    click_id(cx, &fx, &format!("entry-{}", path(&fx, "notes.txt")));
    keys(cx, &fx, "f2");
    let editing = |cx: &mut TestAppContext| {
        fx.ws
            .read_with(cx, |ws, cx| ws.active_pane().read(cx).state.edit.is_some())
    };
    assert!(!editing(cx), "no editor over a name nobody sees");
    let toasts = fx.ws.read_with(cx, |ws, _| ws.toasts());
    assert!(
        toasts
            .iter()
            .any(|(_, m)| m == "File names are hidden in Tiles view. Show them to rename."),
        "{toasts:?}"
    );
    let texts = texts_all(cx, &fx);
    assert!(texts.iter().any(|t| t == "Show names"), "{texts:?}");
    click_id(cx, &fx, "toast-action");
    assert!(has_name_row(cx, &fx, "notes.txt"), "the action shows names");
    assert!(
        !fx.ws.read_with(cx, |ws, _| ws
            .toasts()
            .iter()
            .any(|(_, m)| m.starts_with("File names"))),
        "the notice goes with the click"
    );
    click_id(cx, &fx, &format!("entry-{}", path(&fx, "notes.txt")));
    keys(cx, &fx, "f2");
    assert!(editing(cx), "rename works once names show");
    keys(cx, &fx, "escape");

    // Details always shows names: rename is unaffected there.
    let fx = fixture(cx, |s| {
        s.tile_names = false;
        s.view_mode = "details".into();
    });
    click_id(cx, &fx, &format!("entry-{}", path(&fx, "notes.txt")));
    keys(cx, &fx, "f2");
    assert!(fx
        .ws
        .read_with(cx, |ws, cx| ws.active_pane().read(cx).state.edit.is_some()));
}

/// AUD-5: the image the OS carries for a multi-drag shows the front entry's
/// picture (a thumbnail, or a folder's composited preview) in its own
/// colours at the ghost's 0.6 opacity, clear outside the turned copies.
#[gpui_kit::test]
fn a_multi_drags_os_image_shows_the_thumbnail_and_the_folder_preview(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_| {});
    set_size(cx, &fx, ThumbnailSize::Large);
    cx.set_start_external_drag_result(fx.handle, true);
    let blue = [20, 120, 230];
    for (name, picture, rgb) in [
        ("photo.png", "photo.png", RED),
        ("vacation", "vacation/beach.png", blue),
    ] {
        let shown = path(&fx, picture);
        wait_for(cx, &fx, picture, |cx| {
            thumbs(cx, &shown)
                .iter()
                .any(|i| near_rgb(centre_rgb(i), rgb))
        });
        let entry = |name: &str| id(format!("entry-{}", path(&fx, name)));
        let (front, other) = (entry(name), entry("notes.txt"));
        let from = tile(cx, &fx, name).center();
        cx.update_window(fx.handle, |_, w, cx| {
            let secondary = Modifiers::secondary_key(cx);
            w.click(front, cx);
            w.click_with_modifiers(other, secondary, cx);
            w.pointer_move(from, None, cx);
            w.pointer_down(from, MouseButton::Left, cx);
            for to in [
                from + gpui_kit::point(px(20.), px(0.)),
                gpui_kit::point(px(-40.), from.y),
            ] {
                w.pointer_move(to, Some(MouseButton::Left), cx);
            }
        })
        .unwrap();
        settle(cx, &fx);
        let drags = cx.external_drags(fx.handle);
        let image = drags.last().and_then(|d| d.image()).expect("a drag image");
        let pixels = image.bgra.as_chunks::<4>().0;
        let count = |shows: &dyn Fn(&[u8; 4]) -> bool| pixels.iter().filter(|p| shows(p)).count();
        let own = count(&|p| p[3].abs_diff(153) <= 2 && near_rgb([p[2], p[1], p[0]], rgb));
        assert!(own * 5 > pixels.len(), "{name}: {own} of {}", pixels.len());
        assert_eq!(count(&|p| p[3] > 154), 0, "{name}: no more than 0.6");
        assert_eq!(pixels[pixels.len() - 1][3], 0, "{name}: a clear corner");
    }
}
