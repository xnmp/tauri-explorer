//! Headless UI tests for tile thumbnails (`ThumbnailImage.svelte`): real
//! images in a real temp dir, thumbnails made by the shared platform service
//! into a private cache. Each test asserts what the user sees: the picture
//! drawn in the tile's icon square, and a fresh one after the file changes.

mod common;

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
    let root = fs::canonicalize(dir.path()).unwrap();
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
    explorer_gpui::domain::wire::to_wire(p)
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
        bounds(cx, &fx, ("tile-thumb", 1usize)).is_some()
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

const CLIP: &[u8] = include_bytes!("../../../../src/lib/api/fixtures/video-preview.webm");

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
const COVER: &[u8] = include_bytes!("fixtures/cover.flac");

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

/// The largest opacity of the images painted inside `id` this frame, after
/// moving the clock on `ms`.
fn image_alpha(cx: &mut TestAppContext, fx: &Fixture, id: impl Into<ElementId>, ms: u64) -> f32 {
    let id = id.into();
    cx.executor().advance_clock(Duration::from_millis(ms));
    cx.update_window(fx.handle, |_, w, cx| {
        w.render_frame(cx);
        let own = w.find(id).bounds();
        let scale = w.scale_factor();
        w.painted_images()
            .into_iter()
            .filter(|s| {
                let at = gpui_kit::point(
                    px(s.bounds.origin.x.0 / scale + 1.),
                    px(s.bounds.origin.y.0 / scale + 1.),
                );
                own.contains(&at)
            })
            .map(|s| s.opacity)
            .fold(0., f32::max)
    })
    .unwrap()
}

/// AUD-7b (`ThumbnailImage.svelte:270`, `.thumbnail-full { transition:
/// opacity 150ms ease }`): a thumbnail that has just loaded fades in; one
/// drawn again from the cache (a folder revisited) is whole at once, as
/// the WebView skips the fade for a cache hit (#259).
#[gpui_kit::test]
fn a_loaded_thumbnail_fades_in_and_a_cached_one_does_not(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.update(|cx| cx.set_reduce_motion(false));
    wait_for(cx, &fx, "the red thumbnail", |cx| {
        bounds(cx, &fx, ("tile-thumb", 1usize)).is_some()
    });
    let red = entry(&wire(&fx.root.join("red.png")));
    let thumb = || red.clone();
    let first = image_alpha(cx, &fx, thumb(), 0);
    let mid = image_alpha(cx, &fx, thumb(), 60);
    let whole = image_alpha(cx, &fx, thumb(), 300);
    assert!((whole - 1.).abs() < 1e-3, "{whole}");
    assert!(first < 0.05, "it starts unseen: {first}");
    assert!(mid > 0.3 && mid < 0.95, "on its way (ease): {mid}");
    // A revisit draws the cached bitmap whole on its first frame.
    let sub = fx.root.join("sub");
    fs::create_dir(&sub).unwrap();
    for path in [&sub, &fx.root] {
        let to = wire(path);
        fx.ws.update(cx, |ws, cx| {
            ws.active_pane().update(cx, |p, cx| p.navigate(&to, cx))
        });
        settle(cx, &fx);
    }
    assert_eq!(
        image_alpha(cx, &fx, thumb(), 0),
        1.,
        "no refade on a revisit"
    );
}
