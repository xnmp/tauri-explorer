//! Headless tests for the video preview (`e2e/video-preview.spec.ts`,
//! `video-click-fullscreen.spec.ts`, `video-preview-resolution.spec.ts`,
//! `video-indicators.spec.ts`, native `video-preview.spec.ts`,
//! `video-preview-lifecycle.spec.ts`, `video-companion-audio.spec.ts`).
//!
//! The decoder, the sound output and the clock are the fakes of
//! `model::video::testing`: frames are solid red for the first three
//! seconds and blue after (as the checked-in fixture is), the clock moves
//! only when a test moves it, and no audio device opens. The player starts
//! no process, but the platform still runs its own: the Details view's
//! duration column probes media with ffmpeg (`media_duration`), and the
//! FFmpeg-path test runs a stand-in binary. `model::video::ffmpeg`'s own
//! tests decode the real fixture.

use crate::common;

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::domain::video_player::{Probe, VideoStream};
use explorer_gpui::model::video::testing::{FakeDecoder, FakeMedia, FakeSink, ManualClock};
use explorer_gpui::model::video::ProbeError;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::preview::video::{self, Control, VideoPlayer};
use explorer_gpui::ui::preview::PreviewView;
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    point, px, size, AnyWindowHandle, AppContext as _, Bounds, ElementId, Entity, InputEvent as _,
    Pixels, Point, TestAppContext, WindowBounds, WindowOptions,
};
use tempfile::TempDir;

const CLIP: &[u8] = include_bytes!("../../../../../src/lib/api/fixtures/video-preview.webm");
const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
    watcher: ManualWatcher,
    decoder: Arc<FakeDecoder>,
    sink: Arc<FakeSink>,
    clock: ManualClock,
    launched: Arc<Mutex<Vec<PathBuf>>>,
}

fn probe(width: u32, height: u32, audio: bool) -> Probe {
    Probe {
        duration: 6.0,
        video: Some(VideoStream {
            width,
            height,
            fps: 10.0,
        }),
        audio,
    }
}

/// root/{a-first.txt, broken.webm, clip.webm, gone.mp4, talk.webm,
/// z-last.txt}: clip is a silent 1920x1080 video, talk has sound, broken
/// probes but cannot decode, gone vanished after listing.
fn fixture(cx: &mut TestAppContext) -> Fixture {
    fixture_with(cx, explorer_gpui::ui::app_state::BlockingPool::Executor)
}

/// [`fixture`], its blocking work (the probe) on `blocking`.
fn fixture_with(
    cx: &mut TestAppContext,
    blocking: explorer_gpui::ui::app_state::BlockingPool,
) -> Fixture {
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    fs::write(root.join("a-first.txt"), "first").unwrap();
    for name in ["broken.webm", "clip.webm", "gone.mp4", "talk.webm"] {
        fs::write(root.join(name), CLIP).unwrap();
    }
    fs::write(root.join("z-last.txt"), "last").unwrap();
    let decoder = Arc::new(FakeDecoder::default());
    decoder.add("clip.webm", FakeMedia::colors(probe(1920, 1080, false)));
    decoder.add("talk.webm", FakeMedia::colors(probe(1920, 1080, true)));
    decoder.add(
        "broken.webm",
        FakeMedia::colors(probe(320, 180, false)).failing_decode(),
    );
    decoder.add("gone.mp4", FakeMedia::error(ProbeError::Unavailable));
    let clock = ManualClock::default();
    let sink = Arc::new(FakeSink::new(clock.clone()));
    let launched = Arc::new(Mutex::new(Vec::new()));
    let watcher = ManualWatcher::default();
    let start = explorer_gpui::domain::wire::to_wire(&root);
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.settings.new_tab_home = false;
        state.blocking = blocking;
        state.home = start.clone();
        state.watcher = Rc::new(watcher.clone());
        let record = launched.clone();
        state.launcher = Arc::new(move |p: &Path, _: Option<u32>| {
            record.lock().unwrap().push(p.to_path_buf());
            Ok(())
        });
        state.video_decoder = Some(decoder.clone());
        state.audio_sink = Some(sink.clone());
        state.media_clock = Arc::new(clock.clone());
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
        decoder,
        sink,
        clock,
        launched,
    };
    // The start folder listed and watched: on the platform's blocking
    // threads, its listing (and so its watch) lands in real time, and a
    // change announced before it would go unheard.
    for _ in 0..500 {
        settle(cx, &fx);
        if fx.watcher.live(&fx.root) > 0 {
            return fx;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the start folder was never watched");
}

/// Runs the scheduler and draws until the preview and its player are idle
/// (the codec sniff runs on the platform runtime, in real time).
fn settle(cx: &mut TestAppContext, fx: &Fixture) {
    for _ in 0..500 {
        for _ in 0..3 {
            cx.run_until_parked();
            cx.update_window(fx.handle, |_, w, cx| w.render_frame(cx))
                .unwrap();
        }
        let busy = preview(cx, fx, |p| p.is_loading())
            || player(cx, fx).is_some_and(|v| !v.read_with(cx, |v, _| v.is_idle()));
        if !busy {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the preview never settled");
}

fn preview<R>(cx: &mut TestAppContext, fx: &Fixture, f: impl FnOnce(&PreviewView) -> R) -> R {
    fx.ws.read_with(cx, |ws, cx| f(ws.preview().read(cx)))
}

fn player(cx: &mut TestAppContext, fx: &Fixture) -> Option<Entity<VideoPlayer>> {
    preview(cx, fx, |p| p.video().cloned())
}

fn video<R>(cx: &mut TestAppContext, fx: &Fixture, f: impl FnOnce(&VideoPlayer) -> R) -> R {
    let v = player(cx, fx).expect("a video is shown");
    v.read_with(cx, |v, _| f(v))
}

fn with_window<R>(
    cx: &mut TestAppContext,
    fx: &Fixture,
    f: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App) -> R,
) -> R {
    cx.update_window(fx.handle, |_, w, cx| f(w, cx)).unwrap()
}

fn keys(cx: &mut TestAppContext, fx: &Fixture, keystrokes: &str) {
    cx.simulate_keystrokes(fx.handle, keystrokes);
    settle(cx, fx);
}

fn lapse(cx: &mut TestAppContext, fx: &Fixture) {
    cx.executor().advance_clock(Duration::from_secs(1));
    settle(cx, fx);
}

/// Plays `seconds` of media time: the clock moves, then the tick runs.
fn play_for(cx: &mut TestAppContext, fx: &Fixture, seconds: f64) {
    fx.clock.advance(seconds);
    cx.executor().advance_clock(video::TICK);
    settle(cx, fx);
}

fn run(cx: &mut TestAppContext, fx: &Fixture, id: CommandId) {
    cx.dispatch_action(fx.handle, Run::keys(id));
    settle(cx, fx);
}

fn update_settings(
    cx: &mut TestAppContext,
    fx: &Fixture,
    f: impl FnOnce(&mut explorer_gpui::domain::settings::Settings),
) {
    cx.update(|cx| AppState::update_settings(cx, f));
    settle(cx, fx);
}

fn select(cx: &mut TestAppContext, fx: &Fixture, prefix: &str) {
    lapse(cx, fx);
    let strokes: Vec<String> = prefix.chars().map(String::from).collect();
    keys(cx, fx, &strokes.join(" "));
    lapse(cx, fx);
}

/// Selects the file by `prefix` and shows the preview.
fn open(cx: &mut TestAppContext, fx: &Fixture, prefix: &str) {
    select(cx, fx, prefix);
    if !exists(cx, fx, "preview-pane") {
        keys(cx, fx, "space");
    }
    assert!(player(cx, fx).is_some(), "{prefix}: the player shows");
}

fn bounds(cx: &mut TestAppContext, fx: &Fixture, id: impl Into<ElementId>) -> Bounds<Pixels> {
    let id = id.into();
    with_window(cx, fx, |w, _| w.find(id).bounds())
}

fn exists(cx: &mut TestAppContext, fx: &Fixture, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    with_window(cx, fx, |w, _| w.try_find(id).is_some())
}

fn label(cx: &mut TestAppContext, fx: &Fixture, id: &'static str) -> String {
    with_window(cx, fx, |w, _| {
        w.find(id)
            .label()
            .map(|l| l.to_string())
            .unwrap_or_default()
    })
}

fn click(cx: &mut TestAppContext, fx: &Fixture, id: &'static str) {
    with_window(cx, fx, |w, cx| w.click(id, cx));
    settle(cx, fx);
}

/// Two presses at the centre of `id`, counted 1 and 2, each its own
/// platform event (as a real double click arrives): what the first does is
/// seen by the second.
fn double_click(cx: &mut TestAppContext, fx: &Fixture, id: &'static str) {
    let at = bounds(cx, fx, id).center();
    input(cx, fx, moved(at));
    for count in 1..=2 {
        input(
            cx,
            fx,
            gpui_kit::MouseDownEvent {
                button: gpui_kit::MouseButton::Left,
                position: at,
                modifiers: Default::default(),
                click_count: count,
                first_mouse: false,
            }
            .to_platform_input(),
        );
        input(
            cx,
            fx,
            gpui_kit::MouseUpEvent {
                button: gpui_kit::MouseButton::Left,
                position: at,
                modifiers: Default::default(),
                click_count: count,
            }
            .to_platform_input(),
        );
    }
}

fn hover(cx: &mut TestAppContext, fx: &Fixture, id: &'static str) {
    with_window(cx, fx, |w, cx| w.hover(id, cx));
    settle(cx, fx);
}

fn input(cx: &mut TestAppContext, fx: &Fixture, event: gpui_kit::PlatformInput) {
    cx.update_window(fx.handle, |_, w, cx| {
        w.dispatch_event(event, cx);
    })
    .unwrap();
    settle(cx, fx);
}

fn moved(at: Point<Pixels>) -> gpui_kit::PlatformInput {
    gpui_kit::MouseMoveEvent {
        position: at,
        pressed_button: None,
        modifiers: Default::default(),
    }
    .to_platform_input()
}

fn wheel(at: Point<Pixels>, dy: f32) -> gpui_kit::PlatformInput {
    gpui_kit::ScrollEvent {
        position: at,
        delta: gpui_kit::ScrollDelta::Pixels(point(px(0.), px(dy))),
        modifiers: Default::default(),
        touch_phase: gpui_kit::TouchPhase::Moved,
        source: Default::default(),
    }
    .to_platform_input()
}

fn fullscreen(cx: &mut TestAppContext, fx: &Fixture) -> bool {
    preview(cx, fx, |p| p.is_fullscreen())
}

fn colour(cx: &mut TestAppContext, fx: &Fixture) -> Option<[u8; 4]> {
    video(cx, fx, |v| v.shown_frame().map(|(_, _, c)| c))
}

fn playing(cx: &mut TestAppContext, fx: &Fixture) -> bool {
    video(cx, fx, |v| v.is_playing())
}

fn time(cx: &mut TestAppContext, fx: &Fixture) -> String {
    video(cx, fx, |v| v.time_label())
}

fn focus(cx: &mut TestAppContext, fx: &Fixture, control: Option<Control>) {
    let v = player(cx, fx).unwrap();
    with_window(cx, fx, |w, cx| {
        v.update(cx, |v, cx| match control {
            Some(c) => v.focus_control(c, w, cx),
            None => v.focus_player(w, cx),
        })
    });
    settle(cx, fx);
}

fn focused(cx: &mut TestAppContext, fx: &Fixture) -> Option<Control> {
    let v = player(cx, fx).unwrap();
    with_window(cx, fx, |w, cx| v.read(cx).focused_control(w))
}

fn inside(inner: Bounds<Pixels>, outer: Bounds<Pixels>) -> bool {
    let e = px(0.75);
    inner.left() >= outer.left() - e
        && inner.right() <= outer.right() + e
        && inner.top() >= outer.top() - e
        && inner.bottom() <= outer.bottom() + e
}

// ── The player (`video-preview.spec.ts`, native `video-preview.spec.ts`) ──

/// A video opens paused on its first frame, decoded at the stage's size
/// rather than the file's (#665: tiles ask for small frames, the preview
/// for its own), with its time, controls and badge.
#[gpui_kit::test]
fn a_video_opens_paused_on_its_first_frame_at_the_stage_size(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open(cx, &fx, "cl");
    assert_eq!(video(cx, &fx, |v| v.message()), None, "loaded");
    assert!(!playing(cx, &fx), "paused");
    assert_eq!(colour(cx, &fx), Some(RED), "the first frame shows");
    assert_eq!(time(cx, &fx), "0:00 / 0:06");
    let stage = bounds(cx, &fx, "video-stage");
    let scale = with_window(cx, &fx, |w, _| w.scale_factor());
    let (w, h) = video(cx, &fx, |v| v.frame_size()).unwrap();
    assert!(
        (w as f32) <= f32::from(stage.size.width) * scale + 2.
            && (h as f32) <= f32::from(stage.size.height) * scale + 2.,
        "frames fit the stage ({w}x{h} in {stage:?}), not 1920x1080"
    );
    assert!(w < 1920 && (w as f32 / h as f32 - 16. / 9.).abs() < 0.05);
    // The picture is contained and centred in the stage.
    let picture = bounds(cx, &fx, "video-picture");
    assert!(inside(picture, stage), "{picture:?} in {stage:?}");
    assert!(f32::from((picture.center() - stage.center()).x).abs() < 1.);
    assert_eq!(label(cx, &fx, "video-play"), "Play video");
    assert_eq!(label(cx, &fx, "video-speaker"), "Mute video");
    assert_eq!(label(cx, &fx, "video-fullscreen"), "View video fullscreen");
    assert_eq!(
        label(cx, &fx, "video-preview"),
        "Video player for clip.webm"
    );
    assert_eq!(
        label(cx, &fx, "preview-content"),
        "Preview of clip.webm (video)"
    );
    // Only the first frame was asked for, once, at the start.
    assert_eq!(fx.decoder.video_starts(), [0.0]);
    assert_eq!(fx.decoder.live_video(), 1);
    assert_eq!(fx.sink.opened(), 0, "a paused video opens no sound");
}

/// The badge (`video-indicators.spec.ts`): 8px inside the content's top
/// right docked, 52/12px fullscreen, also over a video that cannot play;
/// never over another file.
#[gpui_kit::test]
fn the_preview_badge_marks_videos_docked_and_fullscreen(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    for zoom in [100., 150.] {
        update_settings(cx, &fx, |s| s.zoom_level = zoom);
        open(cx, &fx, "cl");
        let z = zoom as f32 / 100.;
        let content = bounds(cx, &fx, "preview-content");
        let badge = bounds(cx, &fx, "video-preview-marker");
        assert!((f32::from(badge.top() - content.top()) - 8. * z).abs() < 1.);
        assert!((f32::from(content.right() - badge.right()) - 8. * z).abs() < 1.);
        assert!((f32::from(badge.size.width) - 20. * z).abs() < 1.);
        focus(cx, &fx, None);
        keys(cx, &fx, "f");
        assert!(fullscreen(cx, &fx));
        let window = with_window(cx, &fx, |w, _| w.viewport_size());
        let badge = bounds(cx, &fx, "video-preview-marker");
        assert!((f32::from(badge.top()) - 52.).abs() < 1., "{badge:?}");
        assert!((f32::from(window.width - badge.right()) - 12.).abs() < 1.);
        keys(cx, &fx, "escape");
        select(cx, &fx, "br");
        assert!(
            exists(cx, &fx, "video-preview-marker"),
            "a failed video keeps it"
        );
        select(cx, &fx, "a-");
        assert!(!exists(cx, &fx, "video-preview-marker"), "text has none");
    }
}

/// Play runs on the clock, frames change on time, the end pauses, and the
/// player's keys seek, play and mute (`videoKeyAction`).
#[gpui_kit::test]
fn play_follows_the_clock_and_the_keys_seek_play_and_mute(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open(cx, &fx, "cl");
    click(cx, &fx, "video-play");
    assert!(playing(cx, &fx));
    assert_eq!(label(cx, &fx, "video-play"), "Pause video");
    play_for(cx, &fx, 1.0);
    assert_eq!(time(cx, &fx), "0:01 / 0:06");
    assert_eq!(colour(cx, &fx), Some(RED));
    play_for(cx, &fx, 2.5);
    assert_eq!(colour(cx, &fx), Some(BLUE), "the frame due at 3.5s");
    play_for(cx, &fx, 5.0);
    assert!(!playing(cx, &fx), "the end pauses");
    assert_eq!(time(cx, &fx), "0:06 / 0:06");
    // Keys, with the keyboard on the player.
    focus(cx, &fx, None);
    keys(cx, &fx, "home");
    assert_eq!(time(cx, &fx), "0:00 / 0:06");
    assert_eq!(colour(cx, &fx), Some(RED));
    keys(cx, &fx, "l");
    assert_eq!(time(cx, &fx), "0:05 / 0:06");
    assert_eq!(colour(cx, &fx), Some(BLUE), "a seek shows its frame paused");
    keys(cx, &fx, "j");
    assert_eq!(time(cx, &fx), "0:00 / 0:06");
    keys(cx, &fx, "space");
    assert!(playing(cx, &fx), "Space plays");
    keys(cx, &fx, "k");
    assert!(!playing(cx, &fx), "K pauses");
    keys(cx, &fx, "m");
    assert_eq!(label(cx, &fx, "video-speaker"), "Unmute video");
    keys(cx, &fx, "down");
    assert!(video(cx, &fx, |v| v.sound().volume) < 1.0);
    assert_eq!(
        selected(cx, &fx),
        ["clip.webm"],
        "the keys stayed in the player"
    );
}

fn selected(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    fx.ws.read_with(cx, |ws, cx| {
        ws.active_pane()
            .read(cx)
            .state
            .selected_entries()
            .into_iter()
            .map(|(p, _)| explorer_gpui::domain::paths::basename(&p).to_string())
            .collect()
    })
}

/// #2706: Left and Right step to the previous and next file, and go on
/// stepping, from the player in the pane and filling the window.
#[gpui_kit::test]
fn arrows_step_to_the_next_file_not_through_the_video(cx: &mut TestAppContext) {
    for full in [false, true] {
        let fx = fixture(cx);
        open(cx, &fx, "cl");
        focus(cx, &fx, None);
        if full {
            keys(cx, &fx, "f");
        }
        for (key, name) in [
            ("right", "gone.mp4"),
            ("right", "talk.webm"),
            ("left", "gone.mp4"),
            ("left", "clip.webm"),
        ] {
            keys(cx, &fx, key);
            assert_eq!(selected(cx, &fx), [name], "{key}, fullscreen {full}");
            assert_eq!(fullscreen(cx, &fx), full, "{key}");
        }
        assert_eq!(time(cx, &fx), "0:00 / 0:06");
    }
}

/// A focused button takes Space and Enter for itself, once; a range keeps
/// every key (`KeyTarget`).
#[gpui_kit::test]
fn buttons_press_on_space_and_ranges_keep_their_keys(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open(cx, &fx, "cl");
    focus(cx, &fx, Some(Control::Speaker));
    type_key(cx, &fx, "space");
    assert_eq!(
        label(cx, &fx, "video-speaker"),
        "Unmute video",
        "Space pressed it"
    );
    assert!(!playing(cx, &fx), "and did not play");
    type_key(cx, &fx, "enter");
    assert_eq!(label(cx, &fx, "video-speaker"), "Mute video");
    focus(cx, &fx, Some(Control::Seek));
    keys(cx, &fx, "end");
    assert_eq!(time(cx, &fx), "0:06 / 0:06");
    keys(cx, &fx, "space");
    assert!(!playing(cx, &fx), "the seek bar keeps Space");
    for _ in 0..10 {
        keys(cx, &fx, "left");
    }
    let at = video(cx, &fx, |v| v.position());
    assert!((at - 5.0).abs() < 0.01, "ten 0.1s steps back: {at}");
}

/// A key pressed and released, as the platform sends it (`keys` only
/// presses).
fn type_key(cx: &mut TestAppContext, fx: &Fixture, key: &'static str) {
    keys(cx, fx, key);
    let keystroke = gpui_kit::Keystroke::parse(key).unwrap();
    input(
        cx,
        fx,
        gpui_kit::PlatformInput::KeyUp(gpui_kit::KeyUpEvent { keystroke }),
    );
}

/// One press and release of Space or Enter presses a focused button once:
/// neither its key's release nor the player's own keys press again.
#[gpui_kit::test]
fn a_released_key_presses_a_focused_button_once(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open(cx, &fx, "cl");
    focus(cx, &fx, Some(Control::Play));
    type_key(cx, &fx, "space");
    assert!(playing(cx, &fx), "Space plays");
    type_key(cx, &fx, "enter");
    assert!(!playing(cx, &fx), "Enter pauses");
    focus(cx, &fx, Some(Control::Speaker));
    type_key(cx, &fx, "space");
    assert_eq!(label(cx, &fx, "video-speaker"), "Unmute video");
    assert!(!playing(cx, &fx));
}

/// A press on the seek bar seeks to that point of the file.
#[gpui_kit::test]
fn the_seek_bar_seeks_where_it_is_pressed(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open(cx, &fx, "cl");
    let bar = bounds(cx, &fx, "video-seek");
    with_window(cx, &fx, |w, cx| {
        w.click_at(
            "video-seek",
            point(bar.size.width * 0.75, bar.size.height / 2.),
            cx,
        )
    });
    settle(cx, &fx);
    let at = video(cx, &fx, |v| v.position());
    assert!((at - 4.5).abs() < 0.3, "75% of 6s: {at}");
    assert_eq!(colour(cx, &fx), Some(BLUE));
    assert_eq!(focused(cx, &fx), Some(Control::Seek));
}

/// PV-b-P2: the seek thumb is the 20px circle WebKitGTK draws (the range
/// box's height), whole inside the bar at both ends and centred on the
/// position between them.
#[gpui_kit::test]
fn the_seek_thumb_is_a_20px_circle_at_the_position(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open(cx, &fx, "cl");
    let bar = bounds(cx, &fx, "video-seek");
    let thumb = bounds(cx, &fx, "video-seek-thumb");
    let side = bar.size.height;
    assert!(
        (thumb.size.width - side).abs() < px(0.5) && (thumb.size.height - side).abs() < px(0.5),
        "a thumb as tall as the 20px range: {thumb:?} in {bar:?}"
    );
    assert!(
        (thumb.left() - bar.left()).abs() < px(0.5),
        "at 0:00 it starts the bar"
    );
    assert!((thumb.center().y - bar.center().y).abs() < px(0.5));
    // Halfway: centred on the bar.
    with_window(cx, &fx, |w, cx| {
        w.click_at(
            "video-seek",
            point(bar.size.width / 2., bar.size.height / 2.),
            cx,
        )
    });
    settle(cx, &fx);
    let at = video(cx, &fx, |v| v.position());
    let thumb = bounds(cx, &fx, "video-seek-thumb");
    let travel = f32::from(bar.size.width - side);
    let expected = bar.left() + side / 2. + px(travel * (at / 6.0) as f32);
    assert!(
        (thumb.center().x - expected).abs() < px(1.),
        "{thumb:?} at {at}s of 6 along {bar:?}"
    );
    // The end: whole inside the bar's right edge.
    keys(cx, &fx, "end");
    let thumb = bounds(cx, &fx, "video-seek-thumb");
    assert!(
        (thumb.right() - bar.right()).abs() < px(0.5),
        "{thumb:?} ends {bar:?}"
    );
}

/// KIT-B-R8: both video ranges are the native range `ui::slider` draws:
/// the rail spans the whole range, along the seek bar and up the volume
/// slider (PIX-2 q, WebKitGTK's settings range), and the accent fill ends
/// under the thumb's centre; it was inset half a thumb at each end.
#[gpui_kit::test]
fn the_seek_and_volume_rails_span_their_ranges(cx: &mut TestAppContext) {
    use common::paint::same;
    let fx = fixture(cx);
    open(cx, &fx, "ta");
    hover(cx, &fx, "video-speaker");
    let t = cx.read(|cx| explorer_gpui::ui::theme::Tokens::get(cx).t);
    let p = explorer_gpui::ui::slider::paint(&t);
    let quads = |cx: &mut TestAppContext, c: explorer_gpui::domain::theme::Rgba| {
        let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
        let c = explorer_gpui::ui::theme::hsla(c);
        quads
            .iter()
            .filter(|q| q.background.as_solid().is_some_and(|b| same(b, c)))
            .map(|q| common::paint::f32_bounds_scaled(q.bounds, scale))
            .collect::<Vec<_>>()
    };
    let (rails, fills) = (quads(cx, p.track), quads(cx, p.fill));
    let near = |a: f32, b: f32| (a - b).abs() < 0.6;
    let seek = common::paint::f32_bounds(bounds(cx, &fx, "video-seek"));
    assert!(
        rails
            .iter()
            .any(|r| near(r.left(), seek.left()) && near(r.size.width, seek.size.width)),
        "a rail along the whole seek bar {seek:?}: {rails:?}"
    );
    // At 0:00 the fill runs to the thumb's centre, half a thumb in.
    assert!(
        fills
            .iter()
            .any(|f| near(f.left(), seek.left()) && near(f.size.width, 10.)),
        "the seek fill ends under the thumb: {fills:?}"
    );
    let volume = common::paint::f32_bounds(bounds(cx, &fx, "video-volume"));
    assert!(
        rails
            .iter()
            .any(|r| near(r.top(), volume.top()) && near(r.size.height, volume.size.height)),
        "a rail up the whole volume slider {volume:?}: {rails:?}"
    );
    // At full volume the fill runs from the bottom to the top thumb's centre.
    assert!(
        fills
            .iter()
            .any(|f| near(f.bottom(), volume.bottom())
                && near(f.size.height, volume.size.height - 10.)),
        "the volume fill ends under the thumb: {fills:?}"
    );
}

/// PV-b-R2: the buttons' hover titles name their keys and follow the
/// player (`title`); the tooltip itself is the coordinator's
/// real-compositor check (GPUI's test platform shows none).
#[gpui_kit::test]
fn the_buttons_name_their_keys_in_hover_titles(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open(cx, &fx, "ta");
    let title = |cx: &mut TestAppContext, c| video(cx, &fx, |v| v.title(c));
    assert_eq!(title(cx, Control::Play), Some("Play (Space)"));
    assert_eq!(title(cx, Control::Speaker), Some("Mute (M)"));
    assert_eq!(title(cx, Control::Fullscreen), Some("Fullscreen (F)"));
    assert_eq!(title(cx, Control::Seek), None, "ranges have none");
    click(cx, &fx, "video-play");
    assert_eq!(title(cx, Control::Play), Some("Pause (Space)"));
    click(cx, &fx, "video-speaker");
    assert_eq!(title(cx, Control::Speaker), Some("Unmute (M)"));
}

/// PV-b-R2: the volume popup fades in and out over 120ms ease-out
/// (`.volume-popup`'s opacity transition), and appears and goes at once
/// under reduced motion.
#[gpui_kit::test]
fn the_volume_popup_fades_in_and_out_over_120ms(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.update(|cx| cx.set_reduce_motion(false));
    open(cx, &fx, "ta");
    let opacity = |cx: &mut TestAppContext| video(cx, &fx, |v| v.volume_popup_opacity());
    input(cx, &fx, moved(point(px(5.), px(5.))));
    hover(cx, &fx, "video-speaker");
    assert!(video(cx, &fx, |v| v.volume_open()));
    assert_eq!(opacity(cx), 0.0, "it starts transparent");
    assert!(exists(cx, &fx, "video-volume-popup"), "but there to hover");
    fx.clock.advance(0.06);
    settle(cx, &fx);
    let half = opacity(cx);
    assert!(
        half > 0.5 && half < 1.0,
        "ease-out, ahead of linear: {half}"
    );
    assert!(exists(cx, &fx, "video-volume-popup"));
    fx.clock.advance(0.07);
    settle(cx, &fx);
    assert_eq!(opacity(cx), 1.0);
    // Leaving fades it out; it stays drawn until it is gone.
    input(cx, &fx, moved(point(px(5.), px(5.))));
    assert!(!video(cx, &fx, |v| v.volume_open()));
    assert!(exists(cx, &fx, "video-volume-popup"), "still fading");
    fx.clock.advance(0.06);
    settle(cx, &fx);
    let out = opacity(cx);
    assert!(out > 0.0 && out < 0.5, "{out}");
    fx.clock.advance(0.07);
    settle(cx, &fx);
    assert_eq!(opacity(cx), 0.0);
    assert!(!exists(cx, &fx, "video-volume-popup"));
    // Reduced motion: no transition either way.
    cx.update(|cx| cx.set_reduce_motion(true));
    hover(cx, &fx, "video-speaker");
    assert_eq!(opacity(cx), 1.0);
    input(cx, &fx, moved(point(px(5.), px(5.))));
    assert!(!exists(cx, &fx, "video-volume-popup"));
}

// ── Click and fullscreen (#1926, #2010, #2194) ───────────────────────────

/// Docked, a click on a picture that has not played enters fullscreen
/// without playing; in fullscreen a click plays and pauses; a double click
/// there leaves fullscreen with playback as it was. Once it has played, a
/// docked click plays and pauses (#2194), and a docked double click enters
/// fullscreen with playback as it was. F and the button toggle; Escape
/// leaves.
#[gpui_kit::test]
fn clicks_enter_fullscreen_and_toggle_play_and_a_double_click_leaves(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open(cx, &fx, "cl");
    click(cx, &fx, "video-stage");
    assert!(fullscreen(cx, &fx), "a docked click enters fullscreen");
    assert!(!playing(cx, &fx), "without playing");
    assert_eq!(label(cx, &fx, "video-fullscreen"), "Exit video fullscreen");
    click(cx, &fx, "video-stage");
    assert!(playing(cx, &fx), "a fullscreen click plays");
    click(cx, &fx, "video-stage");
    assert!(!playing(cx, &fx), "and pauses");
    double_click(cx, &fx, "video-stage");
    assert!(!fullscreen(cx, &fx), "a fullscreen double click leaves");
    assert!(!playing(cx, &fx), "its two clicks cancel out");
    click(cx, &fx, "video-stage");
    assert!(!fullscreen(cx, &fx), "a started video stays docked");
    assert!(playing(cx, &fx), "and a docked click plays it");
    click(cx, &fx, "video-stage");
    assert!(!playing(cx, &fx), "and pauses it");
    double_click(cx, &fx, "video-stage");
    assert!(
        fullscreen(cx, &fx),
        "a docked double click on a started video enters fullscreen"
    );
    assert!(!playing(cx, &fx), "its two clicks cancel out");
    keys(cx, &fx, "escape");
    assert!(!fullscreen(cx, &fx));
    click(cx, &fx, "video-fullscreen");
    assert!(fullscreen(cx, &fx), "the button enters");
    // Fullscreen, the player owns Space and its letters even with the
    // keyboard on the preview itself.
    keys(cx, &fx, "space");
    assert!(playing(cx, &fx), "Space plays fullscreen");
    keys(cx, &fx, "k");
    keys(cx, &fx, "l");
    assert_eq!(time(cx, &fx), "0:05 / 0:06", "L seeks");
    assert_eq!(selected(cx, &fx), ["clip.webm"]);
    keys(cx, &fx, "f");
    assert!(!fullscreen(cx, &fx), "F leaves");
}

/// A larger stage decodes larger frames (#665): fullscreen asks again at
/// its size, from where playback stands.
#[gpui_kit::test]
fn fullscreen_decodes_at_the_larger_size(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open(cx, &fx, "cl");
    let docked = video(cx, &fx, |v| v.frame_size()).unwrap();
    focus(cx, &fx, None);
    keys(cx, &fx, "l");
    keys(cx, &fx, "f");
    let full = video(cx, &fx, |v| v.frame_size()).unwrap();
    assert!(full.0 > docked.0, "{full:?} > {docked:?}");
    assert_eq!(video(cx, &fx, |v| v.shown_frame().unwrap().1), full);
    let last = *fx.decoder.video_requests().last().unwrap();
    assert_eq!((last.width, last.height), full);
    assert!((last.start - 5.0).abs() < 1e-6, "from where it stood");
    assert_eq!(fx.decoder.live_video(), 1, "the docked stream was killed");
}

/// End, Right near the end and a fullscreen switch after playback ended
/// all decode from at or past the last frame: the last frame shows, paused
/// at the end, never "not supported" (the WebView pauses on it).
#[gpui_kit::test]
fn the_end_shows_the_last_frame(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open(cx, &fx, "cl");
    focus(cx, &fx, None);
    let at_the_end = |cx: &mut TestAppContext, why: &str| {
        assert_eq!(video(cx, &fx, |v| v.message()), None, "{why}");
        assert!(video(cx, &fx, |v| v.is_ready()), "{why}: still playable");
        let (pts, size, centre) = video(cx, &fx, |v| v.shown_frame()).unwrap();
        assert!(pts > 5.5, "{why}: the last frame, not {pts}");
        assert_eq!(centre, [0, 0, 255, 255], "{why}");
        assert_eq!(time(cx, &fx), "0:06 / 0:06", "{why}");
        size
    };
    keys(cx, &fx, "end");
    at_the_end(cx, "End");
    keys(cx, &fx, "home");
    keys(cx, &fx, "l");
    assert!(video(cx, &fx, |v| v.shown_frame().unwrap().0) < 5.5);
    keys(cx, &fx, "l");
    let docked = at_the_end(cx, "L within five seconds of the end");
    keys(cx, &fx, "home");
    keys(cx, &fx, "space");
    play_for(cx, &fx, 6.5);
    assert!(!playing(cx, &fx), "ended");
    keys(cx, &fx, "f");
    assert!(fullscreen(cx, &fx));
    let full = at_the_end(cx, "fullscreen after the end");
    assert!(full.0 > docked.0, "decoded larger: {full:?}");
}

/// A frame leaves the GPU atlas with its player: when another file is
/// selected and when the preview is hidden, not when the window closes.
#[gpui_kit::test]
fn a_released_player_takes_its_frame_out_of_the_atlas(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    for leave in ["another file", "the preview hidden"] {
        open(cx, &fx, "cl");
        let image = video(cx, &fx, |v| v.shown_image()).unwrap();
        assert!(
            with_window(cx, &fx, |w, _| w.has_image_atlas_entry(&image)),
            "{leave}: drawn, in the atlas"
        );
        if leave == "another file" {
            select(cx, &fx, "z-");
        } else {
            run(cx, &fx, CommandId::TogglePreviewPane);
            assert!(!exists(cx, &fx, "preview-pane"));
        }
        assert!(player(cx, &fx).is_none(), "{leave}");
        assert!(
            !with_window(cx, &fx, |w, _| w.has_image_atlas_entry(&image)),
            "{leave}: the frame left the atlas"
        );
        if leave == "another file" {
            run(cx, &fx, CommandId::TogglePreviewPane);
            run(cx, &fx, CommandId::TogglePreviewPane);
        }
    }
}

/// Leaving a video while ffmpeg still probes it (a stalled mount) stops
/// the probe at once rather than at its deadline.
#[gpui_kit::test]
fn leaving_a_video_stops_its_probe(cx: &mut TestAppContext) {
    // The probe blocks, so it runs on the platform's blocking threads, as
    // in the app.
    let fx = fixture_with(cx, explorer_gpui::ui::app_state::BlockingPool::Platform);
    fs::write(fx.root.join("slow.webm"), CLIP).unwrap();
    fx.decoder.add(
        "slow.webm",
        FakeMedia::colors(probe(320, 180, false)).slow_probe(),
    );
    assert_eq!(
        fx.watcher.changed(&fx.root),
        1,
        "the folder's watch hears it"
    );
    // Its refresh waits out a debounce on the test clock and then runs on the
    // platform's blocking threads: typing before it lists the file would
    // select another.
    let row = format!(
        "entry-{}",
        explorer_gpui::domain::wire::to_wire(&fx.root.join("slow.webm"))
    );
    for _ in 0..500 {
        lapse(cx, &fx);
        if exists(cx, &fx, row.clone()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    select(cx, &fx, "sl");
    let selected: Vec<String> = fx.ws.read_with(cx, |ws, cx| {
        ws.active_pane()
            .read(cx)
            .state
            .selected_entries()
            .into_iter()
            .map(|(p, _)| explorer_gpui::domain::paths::basename(&p).to_string())
            .collect()
    });
    assert_eq!(selected, ["slow.webm"]);
    // Shown, without waiting for the probe.
    cx.simulate_keystrokes(fx.handle, "space");
    cx.run_until_parked();
    let probing = player(cx, &fx).expect("the player shows");
    assert!(!probing.read_with(cx, |v, _| v.is_idle()), "still probing");
    drop(probing);
    cx.simulate_keystrokes(fx.handle, "space");
    cx.run_until_parked();
    assert!(player(cx, &fx).is_none(), "the preview is hidden");
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while fx.decoder.cancelled_probes() == 0 {
        assert!(
            std::time::Instant::now() < deadline,
            "the probe ran on after its player went"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

// ── Sound (`video-companion-audio.spec.ts`, #1425) ───────────────────────

/// A video with sound plays it from where playback stands, on the sound's
/// clock; pausing drops the stream and a seek restarts it there.
#[gpui_kit::test]
fn sound_plays_from_the_position_and_drives_the_clock(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open(cx, &fx, "ta");
    focus(cx, &fx, None);
    keys(cx, &fx, "l");
    keys(cx, &fx, "space");
    assert_eq!(fx.decoder.audio_starts(), [5.0], "the sound starts at 0:05");
    assert_eq!(fx.sink.sounding(), 1);
    fx.sink.stall(true);
    play_for(cx, &fx, 0.5);
    assert_eq!(
        time(cx, &fx),
        "0:05 / 0:06",
        "a stalled device holds the picture"
    );
    assert_eq!(
        video(cx, &fx, |v| v.audio_note()),
        Some("Preparing audio\u{2026}")
    );
    fx.sink.stall(false);
    play_for(cx, &fx, 0.6);
    assert!(video(cx, &fx, |v| v.position()) > 5.4);
    assert_eq!(video(cx, &fx, |v| v.audio_note()), None);
    keys(cx, &fx, "k");
    assert_eq!(fx.sink.sounding(), 0, "pausing stops the sound");
    assert_eq!(fx.decoder.live_audio(), 0, "and kills its decoder");
    keys(cx, &fx, "home");
    keys(cx, &fx, "space");
    assert_eq!(fx.decoder.audio_starts(), [5.0, 0.0]);
    // Pause, seek and resume reuse the one device the player opened.
    keys(cx, &fx, "l");
    assert_eq!(fx.decoder.audio_starts(), [5.0, 0.0, 5.0]);
    assert_eq!((fx.sink.opened(), fx.sink.open_now()), (1, 1));
}

/// Paused on a seek whose decode hangs: the player keeps its picture,
/// says it is loading after a moment, and looks at the stream only when
/// woken (no 60 Hz ticks); the frame, once decoded, shows at once.
#[gpui_kit::test]
fn a_paused_hung_seek_waits_quietly_for_its_frame(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open(cx, &fx, "ta");
    assert_eq!(colour(cx, &fx), Some(RED));
    focus(cx, &fx, None);
    fx.decoder.hold_frames(true);
    keys(cx, &fx, "l");
    assert_eq!(colour(cx, &fx), Some(RED), "the last picture stays");
    let pulls = fx.decoder.pulls();
    fx.clock.advance(explorer_gpui::model::video::LOADING_GRACE);
    for _ in 0..600 {
        cx.executor().advance_clock(video::TICK);
        cx.run_until_parked();
    }
    assert!(video(cx, &fx, |v| v.loading()), "it says it is loading");
    assert!(exists(cx, &fx, "video-loading"));
    assert_eq!(colour(cx, &fx), Some(RED), "over the kept picture");
    let looked = fx.decoder.pulls() - pulls;
    assert!(looked <= 3, "{looked} looks in ten seconds of waiting");
    fx.decoder.hold_frames(false);
    settle(cx, &fx);
    assert_eq!(colour(cx, &fx), Some(BLUE), "the seek's frame, woken by it");
    assert!(!video(cx, &fx, |v| v.loading()));
    assert!(!exists(cx, &fx, "video-loading"));
}

/// A device that never plays is given up after the grace period: "Audio
/// unavailable", and the picture runs on without it. The sound stays
/// ready: once the device plays, the note goes and sound leads again.
#[gpui_kit::test]
fn silent_output_falls_back_to_the_monotonic_clock(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open(cx, &fx, "ta");
    fx.sink.stall(true);
    click(cx, &fx, "video-play");
    play_for(cx, &fx, 3.1);
    assert_eq!(
        video(cx, &fx, |v| v.audio_note()),
        Some("Audio unavailable")
    );
    play_for(cx, &fx, 1.0);
    assert!(video(cx, &fx, |v| v.position()) >= 0.9, "the picture moves");
    fx.sink.stall(false);
    // It flows: the sound restarts at the clock, then plays.
    play_for(cx, &fx, 0.5);
    play_for(cx, &fx, 0.1);
    assert_eq!(video(cx, &fx, |v| v.audio_note()), None);
    assert_eq!(fx.sink.sounding(), 1);
}

/// The speaker mutes and unmutes (#1425: back to the last audible level),
/// the volume reaches the output, the popup opens on hover and on keyboard
/// focus, Tab moves from the speaker into its slider, Escape collapses it,
/// and the wheel over the speaker steps the volume.
#[gpui_kit::test]
fn the_speaker_and_its_slider_set_the_sound(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open(cx, &fx, "ta");
    click(cx, &fx, "video-play");
    assert_eq!(fx.sink.gains(), [1.0]);
    click(cx, &fx, "video-speaker");
    assert_eq!(label(cx, &fx, "video-speaker"), "Unmute video");
    assert_eq!(fx.sink.gains(), [0.0], "muted at the output");
    click(cx, &fx, "video-speaker");
    assert_eq!(fx.sink.gains(), [1.0], "unmuted at its level");
    // Hover opens the popup above the speaker.
    input(cx, &fx, moved(point(px(5.), px(5.))));
    assert!(!exists(cx, &fx, "video-volume-popup"));
    hover(cx, &fx, "video-speaker");
    assert!(video(cx, &fx, |v| v.volume_open()));
    let speaker = bounds(cx, &fx, "video-speaker");
    let popup = bounds(cx, &fx, "video-volume-popup");
    assert!(
        popup.bottom() <= speaker.top() + px(1.),
        "{popup:?} above {speaker:?}"
    );
    assert!((f32::from(popup.center().x - speaker.center().x)).abs() < 1.);
    let slider = bounds(cx, &fx, "video-volume");
    // Press near the slider's bottom, just above where the 20px thumb's
    // centre stops: almost silent.
    with_window(cx, &fx, |w, cx| {
        w.click_at(
            "video-volume",
            point(slider.size.width / 2., slider.size.height - px(14.)),
            cx,
        )
    });
    settle(cx, &fx);
    let low = video(cx, &fx, |v| v.sound().volume);
    assert!(low < 0.1, "{low}");
    assert!((fx.sink.gains()[0] - low).abs() < 1e-6);
    // Unmute from zero restores the last audible volume (#1425).
    let v = player(cx, &fx).unwrap();
    v.update(cx, |v, cx| v.set_volume(0.0, cx));
    settle(cx, &fx);
    assert_eq!(label(cx, &fx, "video-speaker"), "Unmute video");
    click(cx, &fx, "video-speaker");
    assert!((video(cx, &fx, |v| v.sound().volume) - low).abs() < 1e-6);
    // The wheel over the speaker.
    let at = bounds(cx, &fx, "video-speaker").center();
    let before = video(cx, &fx, |v| v.sound().volume);
    // GPUI's delta is positive towards the top (a browser's deltaY < 0).
    input(cx, &fx, wheel(at, 10.));
    assert!(video(cx, &fx, |v| v.sound().volume) > before);
    // Keyboard: the popup opens on the focused speaker, Tab enters it,
    // Shift+Tab comes back, Escape collapses it on the speaker.
    input(cx, &fx, moved(point(px(5.), px(5.))));
    assert!(!video(cx, &fx, |v| v.volume_open()), "leaving closes it");
    focus(cx, &fx, Some(Control::Play));
    keys(cx, &fx, "tab");
    assert_eq!(focused(cx, &fx), Some(Control::Speaker));
    assert!(
        video(cx, &fx, |v| v.volume_open()),
        "keyboard focus opens it"
    );
    keys(cx, &fx, "tab");
    assert_eq!(
        focused(cx, &fx),
        Some(Control::Volume),
        "Tab enters the slider"
    );
    let before = video(cx, &fx, |v| v.sound().volume);
    keys(cx, &fx, "up");
    assert!(video(cx, &fx, |v| v.sound().volume) > before);
    keys(cx, &fx, "shift-tab");
    assert_eq!(focused(cx, &fx), Some(Control::Speaker));
    keys(cx, &fx, "tab");
    keys(cx, &fx, "escape");
    assert_eq!(
        focused(cx, &fx),
        Some(Control::Speaker),
        "Escape keeps the speaker"
    );
    assert!(
        !video(cx, &fx, |v| v.volume_open()),
        "and collapses the popup"
    );
    assert!(!fullscreen(cx, &fx));
    keys(cx, &fx, "tab");
    assert_eq!(
        focused(cx, &fx),
        Some(Control::Fullscreen),
        "collapsed, Tab skips it"
    );
}

// ── Failures (`video-preview.spec.ts` unsupported/unavailable) ───────────

/// A video that cannot be decoded shows the unsupported message naming its
/// codec, with Download and Open externally; one that vanished shows the
/// unavailable message with Open externally only. Open launches the file.
#[gpui_kit::test]
fn unplayable_videos_explain_and_offer_download_and_open(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open(cx, &fx, "br");
    let message = video(cx, &fx, |v| v.message()).unwrap();
    assert!(
        message.starts_with("This video format or codec is not supported by your system."),
        "{message}"
    );
    assert!(
        message.contains("VP8") || message.contains("vp8"),
        "the sniff names it: {message}"
    );
    assert!(exists(cx, &fx, "video-download"));
    assert_eq!(fx.decoder.live_video(), 0, "the failed stream is gone");
    // The failed stage keeps room for the message and its buttons (#972).
    let stage = bounds(cx, &fx, "video-stage");
    for id in ["video-download", "video-open"] {
        assert!(inside(bounds(cx, &fx, id), stage), "{id} inside {stage:?}");
    }
    assert_eq!(label(cx, &fx, "video-play"), "Play video");
    click(cx, &fx, "video-play");
    assert!(!playing(cx, &fx), "disabled");
    click(cx, &fx, "video-open");
    assert_eq!(
        *fx.launched.lock().unwrap(),
        [fx.root.join("broken.webm")],
        "opened externally"
    );
    // A copy that cannot be written (its folder vanished while the picker
    // was open) says so; the next attempt clears it.
    fs::create_dir(fx.root.join("zz-vanishing")).unwrap();
    let picker = download(cx, &fx);
    picker_open(cx, picker, &fx.root.join("zz-vanishing"));
    fs::remove_dir(fx.root.join("zz-vanishing")).unwrap();
    picker_click(cx, picker, "picker-confirm");
    for _ in 0..200 {
        settle(cx, &fx);
        if video(cx, &fx, |v| v.save_error().is_some()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let error = video(cx, &fx, |v| v.save_error().map(String::from)).unwrap();
    assert!(error.starts_with("Cannot save copy: "), "{error}");
    assert!(exists(cx, &fx, "video-save-error"));
    // Download: the picker, then a copy.
    fs::create_dir(fx.root.join("zz-copies")).unwrap();
    let picker = download(cx, &fx);
    picker_open(cx, picker, &fx.root.join("zz-copies"));
    picker_click(cx, picker, "picker-confirm");
    let target = fx.root.join("zz-copies").join("broken.webm");
    for _ in 0..200 {
        settle(cx, &fx);
        if target.exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(fs::read(&target).unwrap(), CLIP, "the copy is the file");
    assert_eq!(video(cx, &fx, |v| v.save_error().map(String::from)), None);

    select(cx, &fx, "go");
    assert_eq!(
        video(cx, &fx, |v| v.message()).as_deref(),
        Some("Cannot load this video. It may have changed or become unavailable.")
    );
    assert!(!exists(cx, &fx, "video-download"), "nothing to download");
    assert!(exists(cx, &fx, "video-open"));
}

/// Clicks Download and returns the save picker it opens.
fn download(cx: &mut TestAppContext, fx: &Fixture) -> AnyWindowHandle {
    let before = cx.windows();
    click(cx, fx, "video-download");
    let picker = *cx
        .windows()
        .iter()
        .find(|w| !before.contains(w))
        .expect("Download opens the save picker");
    picker_settle(cx, picker);
    picker
}

fn picker_settle(cx: &mut TestAppContext, picker: AnyWindowHandle) {
    for _ in 0..3 {
        cx.run_until_parked();
        let _ = cx.update_window(picker, |_, w, cx| w.render_frame(cx));
    }
}

fn picker_click(cx: &mut TestAppContext, picker: AnyWindowHandle, id: &'static str) {
    cx.update_window(picker, |_, w, cx| w.click(id, cx))
        .unwrap();
    picker_settle(cx, picker);
}

/// Opens folder `dir` from the picker's list.
fn picker_open(cx: &mut TestAppContext, picker: AnyWindowHandle, dir: &Path) {
    let row = format!("entry-{}", explorer_gpui::domain::wire::to_wire(dir));
    cx.update_window(picker, |_, w, cx| w.double_click(row, cx))
        .unwrap();
    picker_settle(cx, picker);
}

/// PV-b-R3: Download's picker is titled "Save a copy of video" on every
/// platform (`pick_file({ mode: "save", title, filename })`), opens in the
/// video's folder with its name, and Cancel saves nothing.
#[gpui_kit::test]
fn download_asks_where_with_the_titled_picker_and_cancel_saves_nothing(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open(cx, &fx, "br");
    let picker = download(cx, &fx);
    assert_eq!(
        gpui_kit::VisualTestContext::from_window(picker, cx).window_title(),
        Some("Save a copy of video".into())
    );
    let ws = cx.update(|cx| ui::workspace_of(picker, cx)).unwrap();
    let (folder, name) = ws.read_with(cx, |ws, cx| {
        (
            ws.active_pane().read(cx).state.path().to_string(),
            ws.picker_name(cx),
        )
    });
    assert_eq!(folder, explorer_gpui::domain::wire::to_wire(&fx.root));
    assert_eq!(name.as_deref(), Some("broken.webm"));
    let before: Vec<_> = fs::read_dir(&fx.root).unwrap().collect();
    picker_click(cx, picker, "picker-cancel");
    settle(cx, &fx);
    assert!(!cx.windows().contains(&picker));
    assert_eq!(fs::read_dir(&fx.root).unwrap().count(), before.len());
    assert_eq!(video(cx, &fx, |v| v.save_error().map(String::from)), None);
}

/// Review finding: the save outlives the player's next action. Open
/// pressed while the picker is up (or another Download, another file)
/// left the answer with nobody to act on it; `saveVideoCopy`'s promise
/// survives its component, so the copy is still saved.
#[gpui_kit::test]
fn a_download_still_saves_after_the_player_moves_on(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let copies = fx.root.join("zz-later");
    fs::create_dir(&copies).unwrap();
    open(cx, &fx, "br");
    let picker = download(cx, &fx);
    picker_open(cx, picker, &copies);
    click(cx, &fx, "video-open");
    picker_click(cx, picker, "picker-confirm");
    // The copy runs on the platform's own threads.
    for _ in 0..1000 {
        settle(cx, &fx);
        if copies.join("broken.webm").is_file() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the copy was never saved");
}

/// PV-b-P1: an unsupported video keeps the stage's full height above the
/// controls (`.video-stage { flex: 1 }`), its message and buttons centred
/// in it (`.video-message`), and the buttons are the player's borderless
/// ones (the pixel check holds their look).
#[gpui_kit::test]
fn an_unsupported_video_centres_its_message_in_a_full_height_stage(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open(cx, &fx, "br");
    let pane = bounds(cx, &fx, "preview-pane");
    let stage = bounds(cx, &fx, "video-stage");
    let controls = bounds(cx, &fx, "video-controls");
    assert!(
        (stage.bottom() - controls.top()).abs() < px(1.),
        "the controls sit under the stage: {stage:?} {controls:?}"
    );
    assert!(
        stage.size.height > pane.size.height * 0.4,
        "the stage keeps the player's height, not its message's: {stage:?} in {pane:?}"
    );
    let text = bounds(cx, &fx, "video-message-text");
    let last = bounds(cx, &fx, "video-open");
    let above = text.top() - stage.top();
    let below = stage.bottom() - last.bottom();
    assert!(
        (above - below).abs() < px(2.),
        "centred: {above:?} above, {below:?} below in {stage:?}"
    );
    assert!(above > px(40.), "not at the top: {above:?}");
}

/// Without a decoder (no ffmpeg), every video is unsupported.
#[gpui_kit::test]
fn without_ffmpeg_a_video_is_unsupported(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.update(|cx| cx.global_mut::<AppState>().video_decoder = None);
    open(cx, &fx, "cl");
    let message = video(cx, &fx, |v| v.message()).unwrap();
    assert!(message.contains("not supported"), "{message}");
    assert!(video(cx, &fx, |v| v.offers_download()));
}

// ── Lifecycle (`video-preview-lifecycle.spec.ts`) ─────────────────────────

/// Another file, a hidden preview or a closed window stops the video and
/// kills its decoders and sound at once.
#[gpui_kit::test]
fn leaving_a_video_stops_it_and_kills_its_decoders(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open(cx, &fx, "ta");
    click(cx, &fx, "video-play");
    assert_eq!((fx.decoder.live_video(), fx.decoder.live_audio()), (1, 1));
    select(cx, &fx, "z-");
    assert!(player(cx, &fx).is_none());
    assert_eq!(
        (
            fx.decoder.live_video(),
            fx.decoder.live_audio(),
            fx.sink.open_now()
        ),
        (0, 0, 0),
        "another file stops it"
    );
    select(cx, &fx, "ta");
    click(cx, &fx, "video-play");
    assert_eq!(fx.sink.open_now(), 1);
    run(cx, &fx, CommandId::TogglePreviewPane);
    assert!(!exists(cx, &fx, "preview-pane"));
    assert_eq!(
        (
            fx.decoder.live_video(),
            fx.decoder.live_audio(),
            fx.sink.open_now()
        ),
        (0, 0, 0),
        "hiding the preview stops it"
    );
    run(cx, &fx, CommandId::TogglePreviewPane);
    click(cx, &fx, "video-play");
    assert_eq!(fx.decoder.live_audio(), 1);
    let Fixture {
        handle,
        ws,
        decoder,
        sink,
        ..
    } = fx;
    drop(ws);
    cx.update(|cx| handle.update(cx, |_, w, _| w.remove_window()).unwrap());
    cx.run_until_parked();
    assert_eq!(
        (decoder.live_video(), decoder.live_audio(), sink.open_now()),
        (0, 0, 0),
        "closing the window stops it"
    );
}

/// A file changed on disk reloads into a new player from its start.
#[gpui_kit::test]
fn a_rewritten_video_reopens_from_its_start(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open(cx, &fx, "cl");
    focus(cx, &fx, None);
    keys(cx, &fx, "l");
    let first = player(cx, &fx).unwrap().entity_id();
    fs::write(fx.root.join("clip.webm"), [CLIP, b"x"].concat()).unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    lapse(cx, &fx);
    let second = player(cx, &fx).unwrap();
    assert_ne!(first, second.entity_id(), "a new player");
    drop(second);
    assert_eq!(time(cx, &fx), "0:00 / 0:06");
    assert_eq!(fx.decoder.live_video(), 1, "the old one's stream is gone");
}

// ── Layout (#972, `preview-containment.spec.ts`) ─────────────────────────

/// From 440px the transport, seek bar and note share one row; narrower,
/// the seek bar takes a second. Every control lies inside the bar.
#[gpui_kit::test]
fn the_controls_take_one_row_from_440px(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open(cx, &fx, "cl");
    for (width, one_row) in [(300., false), (520., true)] {
        update_settings(cx, &fx, |s| s.preview_pane_width = width);
        let bar = bounds(cx, &fx, "video-controls");
        let play = bounds(cx, &fx, "video-play");
        let seek = bounds(cx, &fx, "video-seek");
        let full = bounds(cx, &fx, "video-fullscreen");
        for b in [play, seek, full] {
            assert!(inside(b, bar), "{width}: {b:?} in {bar:?}");
        }
        let same_row = (f32::from(seek.center().y - play.center().y)).abs() < 4.;
        assert_eq!(same_row, one_row, "{width}px: {play:?} {seek:?}");
        assert!(seek.size.width > px(40.), "{width}: a usable seek bar");
    }
}

/// A video opened in a dock too narrow for one row (the parity scenes'
/// 280px) takes one row once fullscreen: the controls follow the stage the
/// fullscreen player measures, not the dock's (preview-video-fullscreen,
/// 2026-12-20: the seek bar stayed on a second row and lifted the picture,
/// as nothing redrew the player after its stage measured the fullscreen
/// width). `settle` draws every round, so only the parity scene sees a
/// missing redraw; this guards the rows the redraw lays out.
#[gpui_kit::test]
fn fullscreen_from_a_narrow_dock_puts_the_controls_in_one_row(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    update_settings(cx, &fx, |s| s.preview_pane_width = 280.);
    open(cx, &fx, "cl");
    let (play, seek) = (bounds(cx, &fx, "video-play"), bounds(cx, &fx, "video-seek"));
    assert!(
        seek.center().y - play.center().y > px(4.),
        "docked: two rows"
    );
    focus(cx, &fx, None);
    keys(cx, &fx, "f");
    assert!(fullscreen(cx, &fx));
    let (play, seek) = (bounds(cx, &fx, "video-play"), bounds(cx, &fx, "video-seek"));
    assert!(
        (f32::from(seek.center().y - play.center().y)).abs() < 4.,
        "fullscreen: one row, {play:?} {seek:?}"
    );
}

/// Every dock at its default and minimum size, at 80/100/150%, in a split
/// window: the pane stays in the window, the stage keeps a visible strip,
/// and Play, Seek and Fullscreen stay reachable by scrolling the player
/// (#972); a failed stage keeps its message and buttons whole.
#[gpui_kit::test]
fn a_video_is_contained_with_reachable_controls_in_every_dock(cx: &mut TestAppContext) {
    use common::layout;
    let fx = fixture(cx);
    gpui_kit::VisualTestContext::from_window(fx.handle, cx)
        .simulate_resize(size(px(1100.), px(720.)));
    settle(cx, &fx);
    run(cx, &fx, CommandId::SplitRight);
    open(cx, &fx, "cl");
    let window = with_window(cx, &fx, |w, _| w.viewport_size());
    for dock in [
        CommandId::PreviewPanePositionRight,
        CommandId::PreviewPanePositionBottom,
        CommandId::PreviewPanePositionTop,
    ] {
        for (size_name, width, height) in [("default", 0., 0.), ("minimum", 160., 120.)] {
            for zoom in [80u32, 100, 150] {
                update_settings(cx, &fx, |s| {
                    s.zoom_level = f64::from(zoom);
                    s.preview_pane_width = width;
                    s.preview_pane_height = height;
                });
                run(cx, &fx, dock);
                let z = zoom as f32 / 100.;
                for file in ["cl", "br"] {
                    select(cx, &fx, file);
                    let at = format!("{file} in a {size_name} {dock:?} dock at {zoom}%");
                    let pane = bounds(cx, &fx, "preview-pane");
                    assert!(
                        pane.right() <= window.width + px(1.)
                            && pane.bottom() <= window.height + px(1.),
                        "{at}: pane {pane:?} in {window:?}"
                    );
                    let stage = bounds(cx, &fx, "video-stage");
                    let floor = if file == "br" { 96. } else { 24. };
                    assert!(
                        stage.size.height >= px(floor * z - 1.),
                        "{at}: a visible stage ({stage:?})"
                    );
                    let player = bounds(cx, &fx, "video-preview");
                    // The spec's oracle: Play and Seek usable. The transport
                    // may run past a narrow player, which then scrolls
                    // sideways, as `.video-preview { overflow: auto }` does.
                    for id in ["video-play", "video-seek"] {
                        let b = bounds(cx, &fx, id);
                        assert!(
                            b.size.width > px(0.)
                                && b.left() >= player.left() - px(1.)
                                && b.right() <= player.right() + px(1.),
                            "{at}: {id} {b:?} across {player:?}"
                        );
                    }
                    if file == "br" {
                        for id in ["video-download", "video-open"] {
                            assert!(inside(bounds(cx, &fx, id), stage), "{at}: {id} whole");
                        }
                    }
                    let pane_rect = layout::Rect::of(pane);
                    let surface =
                        with_window(cx, &fx, |w, _| layout::preview_surface(w, pane_rect, &at));
                    layout::assert_clean(&surface, &at);
                }
                // The player scrolls its controls into reach.
                select(cx, &fx, "cl");
                let player = bounds(cx, &fx, "video-preview");
                input(cx, &fx, wheel(player.center(), 400.));
                let fs = bounds(cx, &fx, "video-fullscreen");
                let at = format!("scrolled, {size_name} {dock:?} at {zoom}%");
                assert!(
                    fs.top() >= player.top() - px(1.) && fs.bottom() <= player.bottom() + px(1.),
                    "{at}: fullscreen {fs:?} reachable in {player:?}"
                );
            }
        }
    }
}

/// The FFmpeg-path setting reaches the platform the decoder asks
/// (`a284dfade`): a binary named there is the one used, and clearing it
/// goes back to finding one.
#[cfg(unix)]
#[gpui_kit::test]
fn the_ffmpeg_path_setting_names_the_decoder(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    // A binary that runs (`-version` succeeds) without being ffmpeg.
    let Some(stand_in) = ["/usr/bin/true", "/bin/true"]
        .into_iter()
        .map(PathBuf::from)
        .find(|p| p.exists())
    else {
        return;
    };
    let named = fx.root.join("my-ffmpeg");
    std::os::unix::fs::symlink(&stand_in, &named).unwrap();
    cx.update(video::follow_ffmpeg_setting);
    let wire = explorer_gpui::domain::wire::to_wire(&named);
    update_settings(cx, &fx, |s| s.ffmpeg_path = wire);
    let found = explorer_platform::thumbnails::ffmpeg_path();
    update_settings(cx, &fx, |s| s.ffmpeg_path = String::new());
    assert_eq!(found, Some(named.clone()), "the named binary");
    assert_ne!(
        explorer_platform::thumbnails::ffmpeg_path(),
        Some(named),
        "cleared, the platform finds its own"
    );
}
