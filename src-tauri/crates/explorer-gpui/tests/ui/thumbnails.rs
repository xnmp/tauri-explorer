//! Headless UI tests for tile thumbnails (`ThumbnailImage.svelte`): real
//! images in a real temp dir, thumbnails made by the shared platform service
//! into a private cache. Each test asserts what the user sees: the picture
//! drawn in the tile's icon square, and a fresh one after the file changes.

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
    RenderImage, SharedString, TestAppContext, WindowBounds, WindowOptions,
};
use tempfile::TempDir;

struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
    watcher: ManualWatcher,
}

/// The shared thumbnail service writes its disk cache under
/// `XDG_CACHE_HOME`: point it at a private directory before any test
/// reaches it, so tests never touch the user's cache.
fn private_cache() {
    // Under the target directory (`CARGO_TARGET_TMPDIR`), so runs do not
    // leave directories in /tmp; keys carry each fixture's own temp path.
    static HOME: std::sync::Once = std::sync::Once::new();
    HOME.call_once(|| {
        std::env::set_var(
            "XDG_CACHE_HOME",
            std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("xdg-cache"),
        );
    });
}

fn png(path: &Path, side: u32, rgb: [u8; 3]) {
    image::RgbImage::from_pixel(side, side, image::Rgb(rgb))
        .save(path)
        .unwrap();
}

/// root/{notes.txt, red.png}: sorted by name, notes.txt is tile 0 and
/// red.png tile 1.
fn fixture(cx: &mut TestAppContext) -> Fixture {
    private_cache();
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    fs::write(root.join("notes.txt"), "notes").unwrap();
    png(&root.join("red.png"), 64, [255, 0, 0]);
    let start = explorer_gpui::domain::wire::to_wire(&root);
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
        ws,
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

fn bounds(
    cx: &mut TestAppContext,
    fx: &Fixture,
    id: impl Into<ElementId>,
) -> Option<Bounds<Pixels>> {
    let id = id.into();
    cx.update_window(fx.handle, |_, w, _| w.try_find(id).map(|e| e.bounds()))
        .unwrap()
}

fn wire(p: &Path) -> String {
    common::wire(p)
}

fn entry(path: &str) -> SharedString {
    SharedString::from(format!("entry-{path}"))
}

fn thumbs(cx: &mut TestAppContext, path: &str) -> Vec<Arc<RenderImage>> {
    cx.update(|cx| ui::thumbnails::ready_for_path(path, cx))
}

/// The centre pixel's RGB (the frame is BGRA).
fn centre_rgb(image: &RenderImage) -> [u8; 3] {
    let size = image.size(0);
    let (w, h) = (size.width.0 as usize, size.height.0 as usize);
    let bytes = image.as_bytes(0).expect("frame");
    let i = ((h / 2) * w + w / 2) * 4;
    [bytes[i + 2], bytes[i + 1], bytes[i]]
}

fn near(a: [u8; 3], b: [u8; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 24)
}

/// An image tile draws its picture in the 48px icon square; until it lands
/// (and for a file that is not an image) the tile keeps its file icon.
#[gpui_kit::test]
fn an_image_tile_shows_its_thumbnail_in_the_icon_square(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let red = wire(&fx.root.join("red.png"));
    wait_for(cx, &fx, "the red thumbnail", |cx| {
        // The micro thumbnail draws in the same square before the full one.
        !thumbs(cx, &red).is_empty() && bounds(cx, &fx, ("tile-thumb", 1usize)).is_some()
    });
    let b = bounds(cx, &fx, ("tile-thumb", 1usize)).unwrap();
    assert!(
        (b.size.width - px(48.)).abs() < px(0.5) && (b.size.height - px(48.)).abs() < px(0.5),
        "the thumbnail fills the 48px icon square: {b:?}"
    );
    let tile = bounds(cx, &fx, entry(&red)).expect("the tile");
    assert!(
        tile.contains(&b.origin) && tile.contains(&(b.origin + b.size.into())),
        "inside its tile: {b:?} in {tile:?}"
    );
    let ready = thumbs(cx, &red);
    assert_eq!(ready.len(), 1);
    assert!(
        near(centre_rgb(&ready[0]), [255, 0, 0]),
        "{:?}",
        centre_rgb(&ready[0])
    );
    assert!(
        bounds(cx, &fx, ("tile-thumb", 0usize)).is_none(),
        "a text file keeps its icon"
    );
}

/// `8ace34fc8` (#259), `d66fce459`: a thumbnail already in the cache paints whole on the
/// first frame its tile is drawn again, at full opacity, with no frame on
/// the file icon and no fade from a placeholder (the WebView's cached
/// `<img>` painted pixelated first). Leaving Tiles and coming back draws
/// the tile once, with no scheduler turn or real time in between.
#[gpui_kit::test]
fn a_cached_thumbnail_paints_whole_on_the_first_frame_back(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let red = wire(&fx.root.join("red.png"));
    wait_for(cx, &fx, "the red thumbnail", |cx| {
        !thumbs(cx, &red).is_empty() && bounds(cx, &fx, ("tile-thumb", 1usize)).is_some()
    });
    cx.dispatch_action(fx.handle, Run::keys(CommandId::ViewDetails));
    settle(cx, &fx);
    assert!(
        bounds(cx, &fx, ("tile-thumb", 1usize)).is_none(),
        "no tiles in Details"
    );
    // Coming back later than the 150ms a fresh load fades in for (AUD-7c).
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.dispatch_action(fx.handle, Run::keys(CommandId::ViewTiles));
    cx.update_window(fx.handle, |_, w, cx| w.render_frame(cx))
        .unwrap();
    let thumb = bounds(cx, &fx, ("tile-thumb", 1usize))
        .expect("the first frame back draws the picture, not the file icon");
    let (scale, painted) = cx
        .update_window(fx.handle, |_, w, _| (w.scale_factor(), w.painted_images()))
        .unwrap();
    let over: Vec<_> = painted
        .iter()
        .filter(|s| {
            let b = s.bounds;
            (b.origin.x.0 / scale - f32::from(thumb.origin.x)).abs() < 1.0
                && (b.origin.y.0 / scale - f32::from(thumb.origin.y)).abs() < 1.0
                && (b.size.width.0 / scale - f32::from(thumb.size.width)).abs() < 1.0
        })
        .collect();
    // `d66fce459`: the cached bitmap hydrates the tile; a reload would
    // draw the micro placeholder under a fresh fade.
    assert_eq!(over.len(), 1, "only the cached picture, no placeholder");
    let at = over[0];
    assert!(
        (at.opacity - 1.0).abs() < 1e-4,
        "painted whole, not faded in: {}",
        at.opacity
    );
}

/// A:025, `91d49e193`, `2390084e4` (#90): a watcher refresh after a
/// change elsewhere in the folder (here a new file) redraws an unchanged
/// image's tile from the cache: the same bitmap, whole on the first frame,
/// with no reload and no fade.
#[gpui_kit::test]
fn a_folder_refresh_keeps_an_unchanged_images_thumbnail(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let red = wire(&fx.root.join("red.png"));
    wait_for(cx, &fx, "the red thumbnail", |cx| {
        !thumbs(cx, &red).is_empty() && bounds(cx, &fx, ("tile-thumb", 1usize)).is_some()
    });
    cx.executor().advance_clock(Duration::from_millis(500));
    settle(cx, &fx);
    let before = thumbs(cx, &red);
    fs::write(fx.root.join("zz-new.txt"), "new").unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(250));
    settle(cx, &fx);
    let listed = fx
        .ws
        .read_with(cx, |ws, cx| ws.active_pane().read(cx).state.len());
    assert_eq!(listed, 3, "the refresh listed the new file");
    let after = thumbs(cx, &red);
    assert!(
        after.len() == 1 && Arc::ptr_eq(&before[0], &after[0]),
        "the same bitmap, not a reload"
    );
    let painted = painted_over(cx, &fx, 1);
    assert!(
        painted.last().is_some_and(|o| (o - 1.0).abs() < 1e-4),
        "drawn whole, not fading in: {painted:?}"
    );
}

/// A:135 (tauri-1rzt): only tiles drawn near the viewport ask for their
/// thumbnail; one far below the fold is never made.
#[gpui_kit::test]
fn only_drawn_tiles_load_their_thumbnails(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    for i in 0..300 {
        png(&fx.root.join(format!("p{i:03}.png")), 4, [0, 0, 255]);
    }
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(250));
    let first = wire(&fx.root.join("p000.png"));
    let last = wire(&fx.root.join("p299.png"));
    wait_for(cx, &fx, "the first tile's thumbnail", |cx| {
        !thumbs(cx, &first).is_empty()
    });
    // Time for any other queued load to land too.
    for _ in 0..50 {
        settle(cx, &fx);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        thumbs(cx, &last).is_empty(),
        "a tile never drawn loads no thumbnail"
    );
}

/// The opacities of the images painted over the thumbnail box at `pos`,
/// in paint order (empty when its box is not drawn).
fn painted_over(cx: &mut TestAppContext, fx: &Fixture, pos: usize) -> Vec<f32> {
    let Some(thumb) = bounds(cx, fx, ("tile-thumb", pos)) else {
        return Vec::new();
    };
    let (scale, painted) = cx
        .update_window(fx.handle, |_, w, _| (w.scale_factor(), w.painted_images()))
        .unwrap();
    painted
        .iter()
        .filter(|s| {
            let b = s.bounds;
            (b.origin.x.0 / scale - f32::from(thumb.origin.x)).abs() < 1.0
                && (b.origin.y.0 / scale - f32::from(thumb.origin.y)).abs() < 1.0
                && (b.size.width.0 / scale - f32::from(thumb.size.width)).abs() < 1.0
        })
        .map(|s| s.opacity)
        .collect()
}

/// AUD-7c, `ThumbnailImage.svelte`'s progressive load: a fresh image draws
/// its pixelated micro thumbnail first; the full one, asked for once the
/// micro settles (a warm disk cache hit, so often by the next frame),
/// fades in over it for 150ms. Every frame from the first picture on has
/// the micro whole underneath (never a blank box), and the fade ends on
/// the full bitmap whole with the micro layer gone.
#[gpui_kit::test]
fn a_fresh_thumbnail_fades_in_over_its_pixelated_micro_layer(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.update(|cx| cx.set_reduce_motion(false));
    // A new image, so its loads start now.
    png(&fx.root.join("zz.png"), 64, [0, 0, 255]);
    fx.watcher.changed(&fx.root);
    let micro = SharedString::from("micro-thumb-img-2");
    let full = ("thumb-img", 2usize);
    let mut frames: Vec<(bool, Vec<f32>)> = Vec::new();
    cx.executor().allow_parking();
    for _ in 0..2000 {
        // One 8ms frame at a time: the loads land on the platform runtime.
        cx.executor().advance_clock(Duration::from_millis(8));
        cx.run_until_parked();
        cx.update_window(fx.handle, |_, w, cx| {
            w.simulate_next_frame(cx);
            w.render_frame(cx)
        })
        .unwrap();
        let drawn = (
            bounds(cx, &fx, micro.clone()).is_some(),
            painted_over(cx, &fx, 2),
        );
        let has_full = bounds(cx, &fx, full).is_some();
        if drawn.0 || has_full {
            frames.push(drawn);
        }
        if has_full {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    // Every frame with a picture has the micro thumbnail whole at the
    // bottom: the full one never shows before it, nor fades from a blank.
    assert!(!frames.is_empty(), "a picture was drawn");
    for (micro_drawn, painted) in &frames {
        assert!(
            *micro_drawn && painted.first() == Some(&1.0),
            "never a blank box: {frames:?}"
        );
    }
    let (_, landing) = frames.last().unwrap();
    assert_eq!(
        landing.len(),
        2,
        "the full image over the micro: {landing:?}"
    );
    assert!(
        landing[1] < 0.5,
        "the full image starts its fade: {landing:?}"
    );
    cx.executor().advance_clock(Duration::from_millis(60));
    cx.update_window(fx.handle, |_, w, cx| w.render_frame(cx))
        .unwrap();
    let mid = painted_over(cx, &fx, 2);
    assert!(
        mid.len() == 2 && mid[1] > landing[1] && mid[1] < 1.0,
        "fading: {mid:?}"
    );
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    assert_eq!(
        painted_over(cx, &fx, 2),
        [1.0],
        "the full image whole, alone"
    );
    assert!(
        bounds(cx, &fx, micro.clone()).is_none(),
        "the micro layer is gone"
    );
}

/// Editing an image gives its tile a new picture once the listing sees the
/// change (#1937): the old bitmap is never shown for the new content.
#[gpui_kit::test]
fn an_edited_image_gets_a_fresh_thumbnail(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let path = fx.root.join("red.png");
    let red = wire(&path);
    wait_for(cx, &fx, "the red thumbnail", |cx| {
        !thumbs(cx, &red).is_empty()
    });
    // A different size changes the version even within the same second.
    png(&path, 80, [0, 0, 255]);
    assert_eq!(fx.watcher.changed(&fx.root), 1);
    // The rescan waits out the watcher debounce.
    cx.executor().advance_clock(Duration::from_millis(200));
    wait_for(cx, &fx, "the blue thumbnail", |cx| {
        thumbs(cx, &red)
            .iter()
            .any(|image| near(centre_rgb(image), [0, 0, 255]))
    });
    assert!(bounds(cx, &fx, ("tile-thumb", 1usize)).is_some());
}

/// A file named like an image that cannot be decoded keeps its icon.
#[gpui_kit::test]
fn an_undecodable_image_keeps_its_icon(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fs::write(fx.root.join("broken.png"), b"not a png").unwrap();
    assert_eq!(fx.watcher.changed(&fx.root), 1);
    // The rescan waits out the watcher debounce.
    cx.executor().advance_clock(Duration::from_millis(200));
    // broken.png sorts first; red.png is now tile 2.
    wait_for(cx, &fx, "the red thumbnail", |cx| {
        bounds(cx, &fx, ("tile-thumb", 2usize)).is_some()
    });
    std::thread::sleep(Duration::from_millis(200));
    settle(cx, &fx);
    assert!(bounds(cx, &fx, ("tile-thumb", 0usize)).is_none());
    let broken = wire(&fx.root.join("broken.png"));
    assert!(
        bounds(cx, &fx, entry(&broken)).is_some(),
        "its tile is drawn"
    );
}

/// An uncompressed bitmap: the same side gives the same file length.
fn bmp(path: &Path, side: u32, rgb: [u8; 3]) {
    image::RgbImage::from_pixel(side, side, image::Rgb(rgb))
        .save_with_format(path, image::ImageFormat::Bmp)
        .unwrap();
}

fn set_mtime(path: &Path, at: std::time::SystemTime) {
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(at)
        .unwrap();
}

/// A rewrite within the same second that keeps the file's length (an
/// editor's save then re-save) still gets a fresh thumbnail (#2046): the
/// key carries the modified time's nanoseconds, not only whole seconds.
#[gpui_kit::test]
fn a_same_second_same_size_rewrite_gets_a_fresh_thumbnail(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let path = fx.root.join("pic.bmp");
    let pic = wire(&path);
    let second = std::time::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    bmp(&path, 64, [0, 200, 0]);
    set_mtime(&path, second + Duration::from_millis(100));
    assert_eq!(fx.watcher.changed(&fx.root), 1);
    cx.executor().advance_clock(Duration::from_millis(200));
    wait_for(cx, &fx, "the green thumbnail", |cx| {
        thumbs(cx, &pic)
            .iter()
            .any(|image| near(centre_rgb(image), [0, 200, 0]))
    });
    let before = fs::metadata(&path).unwrap();

    bmp(&path, 64, [0, 0, 255]);
    set_mtime(&path, second + Duration::from_millis(600));
    let after = fs::metadata(&path).unwrap();
    assert_eq!(after.len(), before.len(), "the same length");
    let secs = |m: &fs::Metadata| {
        m.modified()
            .unwrap()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
    };
    assert_eq!(secs(&after), secs(&before), "within the same second");
    assert_eq!(fx.watcher.changed(&fx.root), 1);
    // A second rescan waits out the refresh cadence's minimum interval.
    cx.executor()
        .advance_clock(explorer_gpui::domain::refresh::MIN_INTERVAL);
    wait_for(cx, &fx, "the blue thumbnail", |cx| {
        thumbs(cx, &pic)
            .iter()
            .any(|image| near(centre_rgb(image), [0, 0, 255]))
    });
}

fn rect_png(path: &Path, w: u32, h: u32, rgb: [u8; 3]) {
    image::RgbImage::from_pixel(w, h, image::Rgb(rgb))
        .save(path)
        .unwrap();
}

/// The parity report's worst content defect: a portrait photo (800x1920)
/// drew at its natural aspect, ~67x160 at 140%, down over its label and
/// into the next row. `.thumbnail-container img` is `object-fit: cover`
/// in an `overflow: hidden` square, so every picture is cropped to the
/// square, portrait and landscape alike, at every zoom.
#[gpui_kit::test]
fn a_portrait_or_landscape_thumbnail_is_cropped_to_its_square(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    // notes.txt, red.png, tall.png, wide.png: tiles 0..3.
    rect_png(&fx.root.join("tall.png"), 40, 96, [0, 160, 0]);
    rect_png(&fx.root.join("wide.png"), 96, 40, [0, 0, 160]);
    assert_eq!(fx.watcher.changed(&fx.root), 1);
    cx.executor().advance_clock(Duration::from_millis(200));
    for zoom in [100u32, 140] {
        cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom as f64));
        wait_for(cx, &fx, "both thumbnails", |cx| {
            bounds(cx, &fx, ("thumb-img", 2usize)).is_some()
                && bounds(cx, &fx, ("thumb-img", 3usize)).is_some()
        });
        for pos in [2usize, 3] {
            let frame = bounds(cx, &fx, ("tile-thumb", pos)).expect("the square");
            let pic = bounds(cx, &fx, ("thumb-img", pos)).expect("the picture");
            let side = 48.0 * zoom as f32 / 100.0;
            assert!(
                (frame.size.width - px(side)).abs() < px(1.)
                    && (frame.size.height - px(side)).abs() < px(1.),
                "the square is {side}px at {zoom}%: {frame:?}"
            );
            assert!(
                (pic.origin.x - frame.origin.x).abs() < px(0.5)
                    && (pic.origin.y - frame.origin.y).abs() < px(0.5)
                    && (pic.size.width - frame.size.width).abs() < px(0.5)
                    && (pic.size.height - frame.size.height).abs() < px(0.5),
                "tile {pos} at {zoom}%: the picture {pic:?} is cropped to its square {frame:?}"
            );
        }
        // And the layout invariants agree (`Rule::Image`).
        let pane = fx.ws.read_with(cx, |ws, _| {
            let id = ws.workspace().active_tab().panes()[0];
            ws.pane(id).cloned().expect("the pane")
        });
        let surface = cx
            .update_window(fx.handle, |_, w, cx| {
                common::layout::pane_surface(w, pane.read(cx), cx)
            })
            .unwrap();
        common::layout::assert_clean(&surface, &format!("tiles at {zoom}%"));
    }
}

const CLIP: &[u8] = include_bytes!("../../../../../src/lib/api/fixtures/video-preview.webm");

/// Video tiles (#823, `video-indicators.spec.ts`): a video's tile draws a
/// frame made by the backend's ffmpeg in the icon square, with the video
/// badge 2px inside its bottom right; an audio file (cover art, here none)
/// gets no badge, and a row thumbnail shows the frame too. Without ffmpeg
/// the frame is skipped and the badge still marks the video.
#[gpui_kit::test]
fn a_video_tile_shows_a_frame_and_the_video_badge(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    // Sorted: clip.webm (0), notes.txt (1), red.png (2), song.mp3 (3).
    fs::write(fx.root.join("clip.webm"), CLIP).unwrap();
    fs::write(fx.root.join("song.mp3"), b"not really audio").unwrap();
    assert_eq!(fx.watcher.changed(&fx.root), 1);
    cx.executor().advance_clock(Duration::from_millis(200));
    let clip = wire(&fx.root.join("clip.webm"));
    let song = wire(&fx.root.join("song.mp3"));
    wait_for(cx, &fx, "the red thumbnail", |cx| {
        bounds(cx, &fx, ("tile-thumb", 2usize)).is_some()
    });
    let badge = SharedString::from(format!("video-thumbnail-marker-{clip}"));
    let icon = bounds(cx, &fx, SharedString::from(format!("icon-{clip}"))).expect("its icon");
    let mark = bounds(cx, &fx, badge.clone()).expect("the video badge");
    assert!(
        (f32::from(icon.right() - mark.right()) - 2.).abs() < 0.75
            && (f32::from(icon.bottom() - mark.bottom()) - 2.).abs() < 0.75,
        "2px inside the icon square's corner: {mark:?} in {icon:?}"
    );
    assert!((f32::from(mark.size.width) - 20.).abs() < 0.5);
    let song_badge = SharedString::from(format!("video-thumbnail-marker-{song}"));
    assert!(bounds(cx, &fx, song_badge).is_none(), "audio has no badge");
    if explorer_platform::thumbnails::ffmpeg_path().is_none() {
        eprintln!("ffmpeg not found: the frame half of this test is skipped");
        return;
    }
    wait_for(cx, &fx, "the video frame", |cx| {
        bounds(cx, &fx, ("tile-thumb", 0usize)).is_some()
    });
    let frame = thumbs(cx, &clip);
    assert_eq!(frame.len(), 1);
    assert!(
        near(centre_rgb(&frame[0]), [255, 0, 0]),
        "the fixture's first seconds are red: {:?}",
        centre_rgb(&frame[0])
    );
    std::thread::sleep(Duration::from_millis(300));
    settle(cx, &fx);
    assert!(
        bounds(cx, &fx, ("tile-thumb", 3usize)).is_none(),
        "audio without cover art keeps its icon"
    );
    // Details rows with row thumbnails show the frame as well.
    cx.update(|cx| AppState::update_settings(cx, |s| s.row_thumbnails = true));
    cx.dispatch_action(fx.handle, Run::keys(CommandId::ViewDetails));
    wait_for(cx, &fx, "the row frame", |cx| {
        bounds(cx, &fx, ("row-thumb", 0usize)).is_some()
    });
}

/// 0.2s of FLAC with a 96x64 red PNG as its cover art.
const COVER: &[u8] = include_bytes!("../fixtures/cover.flac");

/// Audio with cover art (`video-indicators.spec.ts`: `cover.mp3`): its
/// tile draws the art without the video badge, and its preview shows the
/// art as a picture (`audio-cover`, the platform's 1024px frame).
#[gpui_kit::test]
fn an_audio_file_previews_its_cover_art(cx: &mut TestAppContext) {
    if explorer_platform::thumbnails::ffmpeg_path().is_none() {
        eprintln!("skipped: no ffmpeg on this host");
        return;
    }
    let fx = fixture(cx);
    // Sorted: notes.txt (0), red.png (1), song.flac (2).
    fs::write(fx.root.join("song.flac"), COVER).unwrap();
    assert_eq!(fx.watcher.changed(&fx.root), 1);
    cx.executor().advance_clock(Duration::from_millis(200));
    let song = wire(&fx.root.join("song.flac"));
    wait_for(cx, &fx, "the cover tile", |cx| {
        bounds(cx, &fx, ("tile-thumb", 2usize)).is_some()
    });
    assert!(near(centre_rgb(&thumbs(cx, &song)[0]), [255, 0, 0]));
    let badge = SharedString::from(format!("video-thumbnail-marker-{song}"));
    assert!(bounds(cx, &fx, badge).is_none(), "audio has no video badge");
    cx.dispatch_action(fx.handle, Run::keys(CommandId::TogglePreviewPane));
    settle(cx, &fx);
    // Type-ahead selects it once the last keystroke's window has passed.
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.simulate_keystrokes(fx.handle, "s");
    settle(cx, &fx);
    wait_for(cx, &fx, "the cover in the preview", |cx| {
        bounds(cx, &fx, "preview-image").is_some()
    });
    let drawn = wait_drawn(cx, &fx, &song);
    let size = drawn.size(0);
    // The platform's frame at the WebView's 1024px edge, the art's 3:2
    // kept.
    assert_eq!((size.width.0, size.height.0), (1024, 683));
    assert!(near(centre_rgb(&drawn), [255, 0, 0]));
    // Audio without art says so, as the WebView does.
    fs::write(fx.root.join("voice.mp3"), b"not really audio").unwrap();
    assert_eq!(fx.watcher.changed(&fx.root), 1);
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.simulate_keystrokes(fx.handle, "v");
    wait_for(cx, &fx, "the no-art message", |cx| {
        fx.ws.read_with(cx, |ws, cx| {
            ws.preview().read(cx).content()
                == &explorer_gpui::model::preview::PreviewContent::Error(
                    "Cannot preview video".into(),
                )
        })
    });
}

/// The preview's decoded picture of `path` (wire), once its load lands.
fn wait_drawn(cx: &mut TestAppContext, fx: &Fixture, path: &str) -> Arc<RenderImage> {
    use explorer_gpui::ui::preview::picture::PreviewPicture;
    for _ in 0..1000 {
        settle(cx, fx);
        let drawn = cx.update(|cx| cx.fetch_asset::<PreviewPicture>(&path.to_string()));
        if let Some(drawn) = drawn {
            return drawn.expect("the cover decodes");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the cover never drew");
}

/// Scrolls the Tiles list by `dy` pixels (down when positive) at the pane's
/// centre, with no wait for loads.
fn scroll_by(cx: &mut TestAppContext, fx: &Fixture, dy: f32) {
    let pane = bounds(cx, fx, "explorer-pane").expect("the pane is drawn");
    let mut vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_event(gpui_kit::ScrollEvent {
        position: pane.center(),
        delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-dy))),
        modifiers: gpui_kit::Modifiers::default(),
        touch_phase: gpui_kit::TouchPhase::Moved,
        source: Default::default(),
    });
    settle(cx, fx);
}

/// `LB:thumbnail-loads`: scrolling a tile away and back while its load is
/// in flight, and closing and reopening a Folder Peek panel over the same
/// images, never starts a second load for any thumbnail key.
#[gpui_kit::test]
fn scrolling_away_and_back_mid_load_loads_each_thumbnail_once(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    for i in 0..120 {
        png(&fx.root.join(format!("p{i:03}.png")), 8, [0, 0, 255]);
    }
    let sub = fx.root.join("zsub");
    fs::create_dir(&sub).unwrap();
    for i in 0..4 {
        png(&sub.join(format!("q{i}.png")), 8, [0, 255, 0]);
    }
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(250));
    settle(cx, &fx);
    let first = wire(&fx.root.join("p000.png"));
    // Away and back with no wait: the first screenful's loads are in flight.
    scroll_by(cx, &fx, 3000.);
    scroll_by(cx, &fx, -6000.);
    // Open the peek panel, close it, open it again, all mid-load.
    let panel = wire(&sub);
    for _ in 0..3 {
        fx.ws.update(cx, |ws, cx| {
            ws.active_pane()
                .update(cx, |p, cx| p.toggle_peek(&panel, cx))
        });
        settle(cx, &fx);
    }
    wait_for(cx, &fx, "the first tile's thumbnail", |cx| {
        !thumbs(cx, &first).is_empty()
    });
    for _ in 0..50 {
        settle(cx, &fx);
        std::thread::sleep(Duration::from_millis(10));
    }
    let started = cx.update(|cx| ui::thumbnails::loads_started(cx));
    assert!(
        started.iter().any(|(k, _)| k.path == first),
        "the first tile loaded"
    );
    assert!(
        started
            .iter()
            .any(|(k, _)| k.path.starts_with(&panel) && k.path != panel),
        "the panel's images loaded"
    );
    let twice: Vec<_> = started.iter().filter(|(_, n)| *n != 1).collect();
    assert!(twice.is_empty(), "loaded more than once: {twice:?}");
}
