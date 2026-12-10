//! The video player (`VideoPreview.svelte`, #970): the picture on a solid
//! stage, under it the controls (play/pause, the speaker with its volume
//! popup, the time, fullscreen, the seek bar and the audio note).
//!
//! Decoding is the engine's (`model::video::Playback`): ffmpeg children
//! through `AppState::video_decoder`, sound through `AppState::audio_sink`.
//! The player probes the file off the UI thread, then opens playback paused
//! on its first frame once the stage has been measured, at the size the
//! stage shows it (#665). While playing a timer ticks the engine; paused
//! and awaiting a frame (a seek), the player wakes when the stream has it
//! (or once to say it is loading), never on a timer. Each shown frame
//! replaces the last, whose image
//! is dropped from the atlas at the next frame. Dropping the player (the
//! selection moved, the preview hid, the window closed) drops the engine,
//! which kills its children.
//!
//! Lengths are viewport units, as `pdf.rs`'s: design pixels docked,
//! unscaled pixels fullscreen.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::base::ElementExt as _;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::video_player::{
    self as vp, ClickTarget, CodecInfo, KeyTarget, Probe, VideoAction, VolumeLevel, VolumeState,
    VOLUME_STEP,
};
use crate::domain::wire;
use crate::model::video::{Frame, Playback, Ports, ProbeError};
use crate::ui::app_state::AppState;
use crate::ui::preview::fit;
use crate::ui::preview::pdf::ring;
use crate::ui::theme::Tokens;

/// How often a playing video is ticked: a 60 fps file shows every frame.
pub const TICK: Duration = Duration::from_millis(16);

/// A seek bar arrow key (`step="0.1"`).
const SEEK_KEY_STEP: f64 = 0.1;
/// A drag along the seek bar restarts the decoders at most this often.
const SCRUB_INTERVAL: f64 = 0.15;
/// `.volume-popup`: 36x120, its bottom 6px a hover bridge to the speaker.
const POPUP_WIDTH: f32 = 36.;
const POPUP_HEIGHT: f32 = 120.;
const POPUP_BRIDGE: f32 = 6.;
/// The upright slider's track length (`.volume-slider { width: 88px }`).
const VOLUME_TRACK: f32 = 88.;
/// A range input's box (its thumb is `vp::range_look`'s).
const RANGE_HEIGHT: f32 = 20.;

/// What the player asks of the preview around it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoEvent {
    ToggleFullscreen,
}

/// A focusable control.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    Play,
    Speaker,
    Fullscreen,
    Download,
    Open,
    Seek,
    Volume,
}

const CONTROLS: [Control; 7] = [
    Control::Play,
    Control::Speaker,
    Control::Fullscreen,
    Control::Download,
    Control::Open,
    Control::Seek,
    Control::Volume,
];

impl Control {
    fn index(self) -> usize {
        CONTROLS.iter().position(|c| *c == self).unwrap_or(0)
    }

    fn key_target(self) -> KeyTarget {
        match self {
            Control::Seek | Control::Volume => KeyTarget::Range,
            _ => KeyTarget::Button,
        }
    }
}

enum Status {
    Probing,
    /// Probed; playback opens once the stage is measured.
    Probed(Probe),
    Playing(Box<Playback>),
    /// Cannot be played: the message, and whether it is the unsupported
    /// one (which offers Download).
    Failed {
        message: String,
        unsupported: bool,
    },
}

/// The frame on screen.
struct Shown {
    pts: f64,
    size: (u32, u32),
    image: Arc<RenderImage>,
    /// Its centre pixel, RGBA (what tests read).
    center: [u8; 4],
}

/// The frame on screen and the frames leaving the atlas. Only a frame that
/// was drawn can be in the atlas: one replaced before any draw (a window
/// that is not drawing while the video plays) is dropped at once, so the
/// frames waiting for a draw never number more than one.
struct Frames<T> {
    shown: Option<T>,
    drawn: bool,
    retired: Vec<T>,
}

impl<T> Default for Frames<T> {
    fn default() -> Self {
        Self {
            shown: None,
            drawn: false,
            retired: Vec::new(),
        }
    }
}

impl<T> Frames<T> {
    fn show(&mut self, frame: T) {
        if let Some(old) = self.shown.replace(frame) {
            if self.drawn {
                self.retired.push(old);
            }
        }
        self.drawn = false;
    }

    fn shown(&self) -> Option<&T> {
        self.shown.as_ref()
    }

    /// A frame is being drawn: what it replaced may leave the atlas.
    fn draw(&mut self) -> Vec<T> {
        self.drawn = self.shown.is_some();
        std::mem::take(&mut self.retired)
    }

    /// The player goes: every frame that may be in the atlas leaves it.
    fn release(&mut self) -> Vec<T> {
        let mut all = std::mem::take(&mut self.retired);
        all.extend(self.shown.take());
        self.drawn = false;
        all
    }
}

/// Set when the player goes, so its probe stops (and kills its child) at
/// once instead of at its deadline.
struct CancelOnDrop(Arc<AtomicBool>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// What the stage measured in its last frame.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Stage {
    /// Window pixels.
    size: Size<Pixels>,
    /// Device pixels per window pixel.
    device: f32,
}

/// A slider being dragged.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Drag {
    Seek { last_seek: f64 },
    Volume,
}

/// The Download dialog: `pick_file({ mode: "save", title: "Save a copy of
/// video", filename })`, opening in the video's folder.
pub fn save_request(directory: PathBuf, name: &str) -> crate::model::save_dialog::SaveRequest {
    crate::model::save_dialog::SaveRequest {
        title: "Save a copy of video",
        directory,
        name: name.to_string(),
    }
}

pub struct VideoPlayer {
    /// Window pixels per CSS pixel of its chrome: the app zoom docked, 1
    /// fullscreen (the preview sets it before each frame).
    pub unit: f32,
    path: String,
    name: String,
    fullscreen: bool,
    status: Status,
    frames: Frames<Shown>,
    sound: VolumeState,
    last_audible: f32,
    stage: Rc<Cell<Stage>>,
    speaker_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    seek_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    volume_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    speaker_hovered: bool,
    popup_hovered: bool,
    /// Keyboard focus reached the speaker or its slider: the popup stays
    /// open while either holds focus (`:focus-visible`).
    volume_keyboard: bool,
    /// Escape collapsed the popup until the pointer or focus comes back.
    volume_dismissed: bool,
    /// The popup's opacity transition and its level in the last frame.
    popup_fade: Option<vp::Fade>,
    popup_level: f32,
    drag: Option<Drag>,
    /// Whether the current click sequence began in fullscreen (#2010).
    fullscreen_at_first_click: bool,
    save_error: Option<String>,
    probe_cancel: CancelOnDrop,
    probe_task: Option<Task<()>>,
    /// The 60 Hz tick loop while playing, or the wait for a paused
    /// frame (`ticking` says which).
    tick_task: Option<Task<()>>,
    ticking: bool,
    action_task: Option<Task<()>>,
    focus: FocusHandle,
    controls: Vec<FocusHandle>,
    _tab: Subscription,
}

impl EventEmitter<VideoEvent> for VideoPlayer {}

impl VideoPlayer {
    /// A player for the video at wire `path`, probing it at once.
    pub fn new(path: String, name: String, window: &Window, cx: &mut Context<Self>) -> Self {
        let controls: Vec<FocusHandle> = CONTROLS
            .iter()
            // The volume slider sits in a popup drawn over the window, so
            // GPUI would put it last in the tab order: Tab from the speaker
            // reaches it here instead (`tab`).
            .map(|c| cx.focus_handle().tab_stop(*c != Control::Volume))
            .collect();
        let handle = window.window_handle();
        let me = cx.entity().downgrade();
        let tab = cx.intercept_keystrokes(move |ev, window, cx| {
            let m = &ev.keystroke.modifiers;
            if window.window_handle() != handle
                || ev.keystroke.key != "tab"
                || m.control
                || m.alt
                || m.platform
            {
                return;
            }
            let Some(me) = me.upgrade() else { return };
            if me.update(cx, |p, cx| p.tab(m.shift, window, cx)) {
                cx.stop_propagation();
            }
        });
        let mut this = Self {
            unit: 1.0,
            path,
            name,
            fullscreen: false,
            status: Status::Probing,
            frames: Frames::default(),
            sound: VolumeState::default(),
            last_audible: 1.0,
            stage: Rc::default(),
            speaker_bounds: Rc::default(),
            seek_bounds: Rc::default(),
            volume_bounds: Rc::default(),
            speaker_hovered: false,
            popup_hovered: false,
            volume_keyboard: false,
            volume_dismissed: false,
            popup_fade: None,
            popup_level: 0.0,
            drag: None,
            fullscreen_at_first_click: false,
            save_error: None,
            probe_cancel: CancelOnDrop(Arc::default()),
            probe_task: None,
            tick_task: None,
            ticking: false,
            action_task: None,
            focus: cx.focus_handle().tab_stop(true),
            controls,
            _tab: tab,
        };
        // Its frames leave the GPU atlas with it, after the update that
        // dropped it (a window drawing then is not in the window list).
        cx.on_release(|this, cx| {
            let images: Vec<_> = this.frames.release().into_iter().map(|f| f.image).collect();
            cx.defer(move |cx| {
                for image in images {
                    cx.drop_image(image, None);
                }
            });
        })
        .detach();
        this.probe(cx);
        this
    }

    fn ports(cx: &App) -> Ports {
        let state = AppState::get(cx);
        Ports {
            decoder: state.video_decoder.clone(),
            audio: state.audio_sink.clone(),
            clock: state.media_clock.clone(),
        }
    }

    fn probe(&mut self, cx: &mut Context<Self>) {
        let decoder = AppState::get(cx).video_decoder.clone();
        let native = wire::native(&self.path);
        let cancelled = self.probe_cancel.0.clone();
        let probed = AppState::spawn_blocking(cx, move || decoder.probe(&native, &cancelled));
        self.probe_task = Some(cx.spawn(async move |this, cx| {
            let probed = probed.await;
            this.update(cx, |this, cx| {
                this.probe_task = None;
                match probed {
                    Ok(probe) => {
                        this.status = Status::Probed(probe);
                        this.sync(cx);
                    }
                    Err(ProbeError::Unavailable) => this.fail(vp::UNAVAILABLE.into(), false, cx),
                    Err(ProbeError::NoDecoder | ProbeError::Unsupported) => {
                        this.unsupported(cx);
                    }
                    Err(ProbeError::Cancelled) => {}
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn fail(&mut self, message: String, unsupported: bool, cx: &mut Context<Self>) {
        // Dropping the engine kills its children.
        self.status = Status::Failed {
            message,
            unsupported,
        };
        self.tick_task = None;
        self.drag = None;
        cx.notify();
    }

    /// `mediaFailed`: the unsupported message at once, naming the codec once
    /// the platform's sniff finds it.
    fn unsupported(&mut self, cx: &mut Context<Self>) {
        self.fail(vp::unsupported_message(None), true, cx);
        let sniff = crate::model::platform::spawn(
            explorer_platform::files::video_info::probe_video_codec(self.path.clone()),
        );
        self.probe_task = Some(cx.spawn(async move |this, cx| {
            let info = sniff.await;
            this.update(cx, |this, cx| {
                this.probe_task = None;
                if let Status::Failed {
                    message,
                    unsupported: true,
                } = &mut this.status
                {
                    *message = vp::unsupported_message(Some(&CodecInfo {
                        container: info.container,
                        video_codec: info.video_codec,
                        audio_codec: info.audio_codec,
                    }));
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    // ── What it shows (also what tests read) ─────────────────────────────

    pub fn path(&self) -> &str {
        &self.path
    }

    /// Nothing is being probed or sniffed.
    pub fn is_idle(&self) -> bool {
        self.probe_task.is_none()
    }

    /// Probed, playable and not failed: the controls work.
    pub fn is_ready(&self) -> bool {
        matches!(self.status, Status::Playing(_))
    }

    pub fn is_playing(&self) -> bool {
        self.playback().is_some_and(|p| p.is_playing())
    }

    /// A stream decodes without a frame to show yet (a slow seek): the
    /// stage keeps its picture and says it is loading.
    pub fn loading(&self) -> bool {
        self.playback().is_some_and(|p| p.loading())
    }

    /// The message over the stage: loading, or why it cannot play.
    pub fn message(&self) -> Option<String> {
        match &self.status {
            Status::Probing | Status::Probed(_) => Some("Loading video\u{2026}".into()),
            Status::Failed { message, .. } => Some(message.clone()),
            Status::Playing(_) => None,
        }
    }

    pub fn save_error(&self) -> Option<&str> {
        self.save_error.as_deref()
    }

    /// Whether the unsupported state offers Download.
    pub fn offers_download(&self) -> bool {
        matches!(
            self.status,
            Status::Failed {
                unsupported: true,
                ..
            }
        )
    }

    pub fn position(&self) -> f64 {
        self.playback().map_or(0.0, |p| p.position())
    }

    pub fn duration(&self) -> f64 {
        match &self.status {
            Status::Playing(p) => p.duration(),
            Status::Probed(probe) => probe.duration,
            _ => 0.0,
        }
    }

    pub fn time_label(&self) -> String {
        vp::time_label(self.position(), self.duration())
    }

    pub fn sound(&self) -> VolumeState {
        self.sound
    }

    /// The size frames are decoded at.
    pub fn frame_size(&self) -> Option<(u32, u32)> {
        self.playback().map(|p| p.size())
    }

    /// The frame shown: its time, size and centre pixel (RGBA).
    pub fn shown_frame(&self) -> Option<(f64, (u32, u32), [u8; 4])> {
        self.frames.shown().map(|s| (s.pts, s.size, s.center))
    }

    /// The picture of the frame on screen (what the GPU atlas holds).
    pub fn shown_image(&self) -> Option<Arc<RenderImage>> {
        self.frames.shown().map(|s| s.image.clone())
    }

    /// "Preparing audio…" or "Audio unavailable".
    pub fn audio_note(&self) -> Option<&'static str> {
        let playback = self.playback()?;
        if playback.audio_unavailable() {
            Some("Audio unavailable")
        } else if playback.audio_starting() {
            Some("Preparing audio\u{2026}")
        } else {
            None
        }
    }

    /// A button's hover title (`title`): Play/Pause and Mute/Unmute follow
    /// the player and name their keys.
    pub fn title(&self, control: Control) -> Option<&'static str> {
        match control {
            Control::Play if self.is_playing() => Some("Pause (Space)"),
            Control::Play => Some("Play (Space)"),
            Control::Speaker if vp::volume_level(self.sound) == VolumeLevel::Muted => {
                Some("Unmute (M)")
            }
            Control::Speaker => Some("Mute (M)"),
            Control::Fullscreen => Some("Fullscreen (F)"),
            _ => None,
        }
    }

    /// The volume popup's opacity in the last frame (0 when not drawn).
    pub fn volume_popup_opacity(&self) -> f32 {
        self.popup_level
    }

    /// Whether the volume popup is open.
    pub fn volume_open(&self) -> bool {
        self.is_ready()
            && (self.speaker_hovered || self.popup_hovered || self.volume_keyboard)
            && !self.volume_dismissed
    }

    pub fn set_fullscreen(&mut self, on: bool) {
        self.fullscreen = on;
    }

    pub fn focus_player(&self, window: &mut Window, cx: &mut App) {
        self.focus.focus(window, cx);
    }

    pub fn focus_control(&self, control: Control, window: &mut Window, cx: &mut App) {
        self.controls[control.index()].focus(window, cx);
    }

    pub fn focused_control(&self, window: &Window) -> Option<Control> {
        CONTROLS
            .iter()
            .copied()
            .find(|c| self.controls[c.index()].is_focused(window))
    }

    /// Whether the keyboard is in the player (itself or a control).
    pub fn contains_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus.contains_focused(window, cx)
    }

    fn playback(&self) -> Option<&Playback> {
        match &self.status {
            Status::Playing(p) => Some(p),
            _ => None,
        }
    }

    // ── Playback ─────────────────────────────────────────────────────────

    /// Opens playback once probed and measured; follows the stage's size.
    fn sync(&mut self, cx: &mut Context<Self>) {
        let stage = self.stage.get();
        let area = (
            f32::from(stage.size.width) * stage.device,
            f32::from(stage.size.height) * stage.device,
        );
        if area.0 <= 0.0 || area.1 <= 0.0 {
            return;
        }
        match &mut self.status {
            Status::Probed(probe) => {
                let picture = probe.video.as_ref().map_or((2, 2), |v| (v.width, v.height));
                let size = vp::frame_size(picture, area);
                let probe = probe.clone();
                let playback = Playback::new(
                    wire::native(&self.path),
                    probe,
                    Self::ports(cx),
                    size,
                    vp::audible_volume(self.sound),
                );
                self.status = Status::Playing(Box::new(playback));
                self.advance(cx);
                cx.notify();
            }
            Status::Playing(playback) => {
                let picture = playback
                    .probe()
                    .video
                    .as_ref()
                    .map_or((2, 2), |v| (v.width, v.height));
                let size = vp::frame_size(picture, area);
                if vp::needs_new_size(playback.size(), size) {
                    playback.resize(size);
                    self.advance(cx);
                }
            }
            _ => {}
        }
    }

    /// Ticks the engine: shows the frame now due, and keeps ticking while
    /// it wants to.
    fn advance(&mut self, cx: &mut Context<Self>) {
        let Status::Playing(playback) = &mut self.status else {
            self.tick_task = None;
            return;
        };
        let frame = playback.tick();
        let (failed, wants) = (playback.failed(), playback.wants_ticks());
        let wait = if wants { None } else { playback.frame_wait() };
        if let Some(frame) = frame {
            self.show_frame(frame);
        }
        if failed {
            self.unsupported(cx);
            return;
        }
        cx.notify();
        if let Some((ready, within)) = wait {
            // Paused, awaiting a frame: woken by its arrival (or once for
            // the loading note or the deadline), never by a timer loop.
            let timer = within.map(|w| {
                cx.background_executor()
                    .timer(Duration::from_secs_f64(w.max(0.0)))
            });
            self.ticking = false;
            self.tick_task = Some(cx.spawn(async move |this, cx| {
                match timer {
                    Some(timer) => {
                        futures::future::select(ready, Box::pin(timer)).await;
                    }
                    None => ready.await,
                }
                let _ = this.update(cx, |this, cx| {
                    let _this_task = this.tick_task.take();
                    this.advance(cx);
                });
            }));
            return;
        }
        if !wants {
            self.tick_task = None;
            return;
        }
        if self.tick_task.is_some() && self.ticking {
            return;
        }
        self.ticking = true;
        self.tick_task = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(TICK).await;
            let more = this
                .update(cx, |this, cx| {
                    // `advance` keeps this task while ticks are wanted.
                    let task = this.tick_task.take();
                    this.advance(cx);
                    let more = this.tick_task.is_none() && this.ticking && this.wants_ticks();
                    if more {
                        this.tick_task = task;
                    }
                    more
                })
                .unwrap_or(false);
            if !more {
                break;
            }
        }));
    }

    fn wants_ticks(&self) -> bool {
        self.playback().is_some_and(|p| p.wants_ticks())
    }

    fn show_frame(&mut self, frame: Frame) {
        let (w, h) = (frame.width, frame.height);
        let center = frame.rgba_at(w / 2, h / 2).unwrap_or_default();
        let Some(buffer) = image::RgbaImage::from_raw(w, h, frame.bgra) else {
            return;
        };
        let image = Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]));
        self.frames.show(Shown {
            pts: frame.pts,
            size: (w, h),
            image,
            center,
        });
    }

    fn with_playback(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Playback)) {
        if let Status::Playing(playback) = &mut self.status {
            f(playback);
            self.advance(cx);
        }
    }

    pub fn toggle_play(&mut self, cx: &mut Context<Self>) {
        self.with_playback(cx, |p| p.toggle());
    }

    pub fn seek(&mut self, time: f64, cx: &mut Context<Self>) {
        let duration = self.duration();
        self.with_playback(cx, |p| p.seek(vp::seek_time(time, duration)));
    }

    fn change_sound(
        &mut self,
        change: impl FnOnce(VolumeState) -> VolumeState,
        cx: &mut Context<Self>,
    ) {
        self.last_audible = vp::remember_audible(self.last_audible, self.sound);
        self.sound = change(self.sound);
        self.last_audible = vp::remember_audible(self.last_audible, self.sound);
        let gain = vp::audible_volume(self.sound);
        if let Status::Playing(playback) = &mut self.status {
            playback.set_gain(gain);
        }
        cx.notify();
    }

    pub fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        let last = self.last_audible;
        self.change_sound(|s| vp::toggle_muted(s, last), cx);
    }

    pub fn set_volume(&mut self, value: f32, cx: &mut Context<Self>) {
        self.change_sound(|s| vp::set_volume_to(s, value), cx);
    }

    fn perform(&mut self, action: VideoAction, cx: &mut Context<Self>) {
        if action == VideoAction::Fullscreen {
            cx.emit(VideoEvent::ToggleFullscreen);
            return;
        }
        if !self.is_ready() {
            return;
        }
        let now = self.position();
        match action {
            VideoAction::Consume | VideoAction::Fullscreen => {}
            VideoAction::TogglePlay => self.toggle_play(cx),
            VideoAction::SeekBack => self.seek(now - vp::SEEK_STEP, cx),
            VideoAction::SeekForward => self.seek(now + vp::SEEK_STEP, cx),
            VideoAction::Start => self.seek(0.0, cx),
            VideoAction::End => self.seek(self.duration(), cx),
            VideoAction::VolumeUp => self.change_sound(|s| vp::step_volume(s, VOLUME_STEP), cx),
            VideoAction::VolumeDown => self.change_sound(|s| vp::step_volume(s, -VOLUME_STEP), cx),
            VideoAction::Mute => self.toggle_mute(cx),
        }
    }

    // ── Input ────────────────────────────────────────────────────────────

    /// A key for the player with the keyboard on `target` (`onKey`): true
    /// when the player owns it.
    pub fn key(
        &mut self,
        ks: &Keystroke,
        target: KeyTarget,
        repeat: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let m = &ks.modifiers;
        let Some(action) = vp::key_action(&ks.key, m.control, m.alt, m.platform, target, repeat)
        else {
            return false;
        };
        self.perform(action, cx);
        true
    }

    fn activate(&mut self, control: Control, window: &mut Window, cx: &mut Context<Self>) {
        match control {
            Control::Play => self.toggle_play(cx),
            Control::Speaker => self.toggle_mute(cx),
            Control::Fullscreen => cx.emit(VideoEvent::ToggleFullscreen),
            Control::Download => self.download(window, cx),
            Control::Open => self.open_externally(cx),
            Control::Seek | Control::Volume => {}
        }
    }

    fn enabled(&self, control: Control) -> bool {
        match control {
            Control::Play | Control::Speaker | Control::Volume => self.is_ready(),
            Control::Seek => self.is_ready() && self.duration() > 0.0,
            Control::Fullscreen | Control::Download | Control::Open => true,
        }
    }

    fn range_key(&mut self, control: Control, key: &str, cx: &mut Context<Self>) -> bool {
        if !self.enabled(control) {
            return false;
        }
        match control {
            Control::Seek => {
                let (now, duration) = (self.position(), self.duration());
                let to = match key {
                    "left" | "down" => now - SEEK_KEY_STEP,
                    "right" | "up" => now + SEEK_KEY_STEP,
                    "pagedown" => now - duration / 10.0,
                    "pageup" => now + duration / 10.0,
                    "home" => 0.0,
                    "end" => duration,
                    _ => return false,
                };
                self.seek(to, cx);
            }
            Control::Volume => {
                let volume = vp::audible_volume(self.sound);
                let to = match key {
                    "left" | "down" => volume - VOLUME_STEP,
                    "right" | "up" => volume + VOLUME_STEP,
                    "pagedown" => volume - 0.1,
                    "pageup" => volume + 0.1,
                    "home" => 0.0,
                    "end" => 1.0,
                    _ => return false,
                };
                self.set_volume((to / VOLUME_STEP).round() * VOLUME_STEP, cx);
            }
            _ => return false,
        }
        true
    }

    fn root_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &e.keystroke;
        let focused = self.focused_control(window);
        if ks.key == "escape" && matches!(focused, Some(Control::Speaker | Control::Volume)) {
            // `volumeKey`: collapse the revealed slider, keeping the
            // keyboard on its speaker.
            if self.volume_open() {
                cx.stop_propagation();
                self.volume_dismissed = true;
                self.volume_keyboard = false;
                self.focus_control(Control::Speaker, window, cx);
                cx.notify();
            }
            return;
        }
        let target = focused.map_or(KeyTarget::Surface, Control::key_target);
        if let Some(control) = focused {
            let m = &ks.modifiers;
            let plain = !(m.control || m.alt || m.platform);
            if target == KeyTarget::Range {
                if plain && self.range_key(control, &ks.key, cx) {
                    cx.stop_propagation();
                }
                return;
            }
            if plain && matches!(ks.key.as_str(), "enter" | "space") {
                // A focused button activates on Enter or Space, once.
                cx.stop_propagation();
                if !e.is_held && self.enabled(control) {
                    self.activate(control, window, cx);
                }
                return;
            }
        }
        if self.key(ks, target, e.is_held, cx) {
            cx.stop_propagation();
        }
    }

    /// Tab between the speaker and its popup's slider: true when handled.
    fn tab(&mut self, shift: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match self.focused_control(window) {
            Some(Control::Speaker) if !shift && self.volume_open() => {
                self.focus_control(Control::Volume, window, cx);
            }
            Some(Control::Volume) if shift => self.focus_control(Control::Speaker, window, cx),
            Some(Control::Volume) => self.focus_control(Control::Fullscreen, window, cx),
            _ => return false,
        }
        cx.notify();
        true
    }

    fn stage_click(&mut self, e: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        let count = e.click_count();
        if count <= 1 {
            self.fullscreen_at_first_click = self.fullscreen;
        }
        if let Some(action) = vp::click_action(ClickTarget::Surface, self.fullscreen) {
            self.perform(action, cx);
        }
        if count == 2 {
            if let Some(action) =
                vp::double_click_action(ClickTarget::Surface, self.fullscreen_at_first_click)
            {
                self.perform(action, cx);
            }
        }
    }

    /// A slider press or drag at `x`/`y` window pixels.
    fn slide(&mut self, control: Control, at: Point<Pixels>, cx: &mut Context<Self>) {
        match control {
            Control::Seek => {
                let Some(bounds) = self.seek_bounds.get() else {
                    return;
                };
                let inset = px(vp::RANGE_THUMB * self.unit / 2.0);
                let width = (bounds.size.width - inset * 2.0).max(px(1.0));
                let fraction = f32::from(at.x - bounds.origin.x - inset) / f32::from(width);
                let time = fraction.clamp(0.0, 1.0) as f64 * self.duration();
                let clock = AppState::get(cx).media_clock.now();
                let due = match self.drag {
                    Some(Drag::Seek { last_seek }) => clock - last_seek >= SCRUB_INTERVAL,
                    _ => true,
                };
                if due {
                    self.drag = Some(Drag::Seek { last_seek: clock });
                    self.seek(time, cx);
                }
            }
            Control::Volume => {
                let Some(bounds) = self.volume_bounds.get() else {
                    return;
                };
                let inset = px(vp::RANGE_THUMB * self.unit / 2.0);
                let height = (bounds.size.height - inset * 2.0).max(px(1.0));
                let fraction = f32::from(bounds.origin.y + bounds.size.height - inset - at.y)
                    / f32::from(height);
                self.drag = Some(Drag::Volume);
                let value = (fraction.clamp(0.0, 1.0) / VOLUME_STEP).round() * VOLUME_STEP;
                self.set_volume(value, cx);
            }
            _ => {}
        }
    }

    fn open_externally(&mut self, cx: &mut Context<Self>) {
        let launch = AppState::get(cx).launcher.clone();
        let native = wire::native(&self.path);
        let task = AppState::spawn_blocking(cx, move || launch(&native, None));
        self.action_task = Some(cx.spawn(async move |this, cx| {
            if let Err(error) = task.await {
                this.update(cx, |this, cx| {
                    let unsupported = this.offers_download();
                    this.fail(format!("Cannot open video: {error}"), unsupported, cx);
                })
                .ok();
            }
        }));
    }

    /// `saveVideoCopy`: a save dialog named after the file, then the
    /// platform's copy.
    fn download(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.save_error = None;
        let native = wire::native(&self.path);
        let directory = native
            .parent()
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/"));
        let chosen = crate::model::save_dialog::prompt(
            &AppState::get(cx).save_dialog.clone(),
            save_request(directory, &self.name),
            window,
            cx,
        );
        let source = self.path.clone();
        self.action_task = Some(cx.spawn(async move |this, cx| {
            let destination = match chosen.await {
                Ok(Some(destination)) => destination,
                Ok(None) => return,
                Err(error) => {
                    this.update(cx, |this, cx| {
                        this.save_error = Some(format!("Cannot save copy: {error}"));
                        cx.notify();
                    })
                    .ok();
                    return;
                }
            };
            let saved = crate::model::platform::spawn(
                explorer_platform::files::video_info::save_file_copy(
                    source,
                    wire::to_wire(&destination),
                ),
            )
            .await;
            if let Err(error) = saved {
                this.update(cx, |this, cx| {
                    this.save_error = Some(format!("Cannot save copy: {error}"));
                    cx.notify();
                })
                .ok();
            }
        }));
    }

    // ── Drawing ──────────────────────────────────────────────────────────

    fn button(
        &self,
        control: Control,
        label: &'static str,
        glyph: AnyElement,
        extra: impl FnOnce(Stateful<Div>) -> Stateful<Div>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tk = Tokens::get(cx);
        let unit = self.unit;
        let u = move |v: f32| px(v * unit);
        let enabled = self.enabled(control);
        let title = self.title(control);
        let focused =
            self.controls[control.index()].is_focused(window) && window.last_input_was_keyboard();
        let id: &'static str = match control {
            Control::Play => "video-play",
            Control::Speaker => "video-speaker",
            Control::Fullscreen => "video-fullscreen",
            Control::Download => "video-download",
            Control::Open => "video-open",
            Control::Seek => "video-seek",
            Control::Volume => "video-volume",
        };
        // `button`: min 28x28, `0 6px`, radius 4, caption text.
        extra(div().id(id))
            .test_support()
            .aria_label(label)
            .track_focus(&self.controls[control.index()])
            .relative()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .min_w(u(28.))
            .min_h(u(28.))
            .px(u(6.))
            .rounded(u(4.))
            .text_size(u(11.))
            .text_color(tk.c(|t| t.text_secondary))
            .when(!enabled, |d| d.opacity(0.4))
            .when(enabled, |d| {
                d.cursor_pointer()
                    .hover(|s| s.bg(tk.c(|t| t.hover)).text_color(tk.c(|t| t.text_primary)))
            })
            .when(focused, |d| {
                d.child(ring(u(2.), u(4.), tk.c(|t| t.focus_stroke)))
            })
            .when_some(title, |d, title| {
                d.tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(title).build(window, cx)
                })
            })
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                if this.enabled(control) {
                    this.activate(control, window, cx);
                }
            }))
            .child(glyph)
            .into_any_element()
    }

    /// A range input as WebKitGTK draws it (`vp::range_look`): a 4px
    /// track filled to `fraction` in the accent and a 20px white thumb
    /// ringed in grey; upright for the volume slider.
    fn range(
        &self,
        control: Control,
        fraction: f32,
        label: String,
        value_text: String,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tk = Tokens::get(cx);
        let unit = self.unit;
        let u = move |v: f32| px(v * unit);
        let enabled = self.enabled(control);
        let upright = control == Control::Volume;
        let fraction = if fraction.is_finite() {
            fraction.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let focused =
            self.controls[control.index()].is_focused(window) && window.last_input_was_keyboard();
        let look = vp::range_look(tk.t.dark);
        let colour =
            |[r, g, b, a]: [u8; 4]| crate::ui::theme::hsla(crate::domain::theme::Rgba(r, g, b, a));
        let accent = tk.c(|t| t.accent);
        let rail = colour(look.track_fill);
        let bounds = if upright {
            self.volume_bounds.clone()
        } else {
            self.seek_bounds.clone()
        };
        let (id, thumb_id) = if upright {
            ("video-volume", "video-volume-thumb")
        } else {
            ("video-seek", "video-seek-thumb")
        };
        let thumb_side = look.thumb;
        let track = canvas(
            |_, _, _| {},
            move |b, _, window, _| {
                let inset = px(thumb_side * unit / 2.0);
                let thick = px(look.track * unit);
                let (rail_box, fill_box) = if upright {
                    let x = b.origin.x + (b.size.width - thick) / 2.0;
                    let top = b.origin.y + inset;
                    let len = (b.size.height - inset * 2.0).max(px(0.));
                    let filled = len * fraction;
                    (
                        Bounds::new(point(x, top), size(thick, len)),
                        Bounds::new(point(x, top + len - filled), size(thick, filled)),
                    )
                } else {
                    let y = b.origin.y + (b.size.height - thick) / 2.0;
                    let left = b.origin.x + inset;
                    let len = (b.size.width - inset * 2.0).max(px(0.));
                    let filled = len * fraction;
                    (
                        Bounds::new(point(left, y), size(len, thick)),
                        Bounds::new(point(left, y), size(filled, thick)),
                    )
                };
                window.paint_quad(fill(rail_box, rail).corner_radii(thick / 2.0));
                window.paint_quad(fill(fill_box, accent).corner_radii(thick / 2.0));
            },
        )
        .absolute()
        .size_full();
        // The thumb travels a box one thumb shorter than the range, so it
        // sits whole inside at both ends (`fraction` of the way along).
        let thumb = div()
            .id(thumb_id)
            .test_support()
            .absolute()
            .size(u(thumb_side))
            .rounded_full()
            .bg(colour(look.thumb_fill))
            .border(u(look.thumb_border))
            .border_color(colour(look.thumb_stroke))
            .map(|d| {
                if upright {
                    d.left_0().top(relative(1.0 - fraction))
                } else {
                    d.top_0().left(relative(fraction))
                }
            });
        let travel = div()
            .absolute()
            .map(|d| {
                if upright {
                    d.left_0().right_0().top_0().bottom(u(thumb_side))
                } else {
                    d.top_0().bottom_0().left_0().right(u(thumb_side))
                }
            })
            .child(thumb);
        div()
            .id(id)
            .test_support()
            .aria_label(label)
            .test_text(value_text)
            .track_focus(&self.controls[control.index()])
            .relative()
            .when(upright, |d| d.w(u(RANGE_HEIGHT)).h(u(VOLUME_TRACK)))
            .when(!upright, |d| d.h(u(RANGE_HEIGHT)).min_w_0().flex_1())
            .when(!enabled, |d| d.opacity(0.4))
            .when(enabled, |d| d.cursor_pointer())
            .on_prepaint(move |b, _, _| bounds.set(Some(b)))
            .child(track)
            .child(travel)
            .when(focused, |d| {
                d.child(ring(u(2.), u(4.), tk.c(|t| t.focus_stroke)))
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    if !this.enabled(control) {
                        return;
                    }
                    window.prevent_default();
                    this.focus_control(control, window, cx);
                    this.drag = None;
                    this.slide(control, e.position, cx);
                }),
            )
            .on_click(|_, _, cx| cx.stop_propagation())
            .into_any_element()
    }

    fn speaker_glyph(level: VolumeLevel, color: Hsla, unit: f32) -> AnyElement {
        // The 16px speaker of `VideoPreview.svelte`: the cone, then a cross
        // when muted, else one or two waves.
        canvas(
            |_, _, _| {},
            move |b, _, window, _| {
                let s = unit;
                let at = |x: f32, y: f32| {
                    b.origin
                        + point(px((x - 8.0) * s), px((y - 8.0) * s))
                        + point(b.size.width / 2.0, b.size.height / 2.0)
                };
                let mut cone = PathBuilder::fill();
                cone.move_to(at(2.5, 6.0));
                cone.line_to(at(4.7, 6.0));
                cone.line_to(at(8.0, 3.2));
                cone.line_to(at(8.0, 12.8));
                cone.line_to(at(4.7, 10.0));
                cone.line_to(at(2.5, 10.0));
                cone.close();
                if let Ok(p) = cone.build() {
                    window.paint_path(p, color);
                }
                let stroke = |points: &[(f32, f32)], window: &mut Window| {
                    let mut line = PathBuilder::stroke(px(1.5 * s));
                    line.move_to(at(points[0].0, points[0].1));
                    for &(x, y) in &points[1..] {
                        line.line_to(at(x, y));
                    }
                    if let Ok(p) = line.build() {
                        window.paint_path(p, color);
                    }
                };
                match level {
                    VolumeLevel::Muted => {
                        stroke(&[(10.6, 6.1), (14.4, 9.9)], window);
                        stroke(&[(14.4, 6.1), (10.6, 9.9)], window);
                    }
                    VolumeLevel::Low | VolumeLevel::High => {
                        stroke(&[(10.4, 6.1), (11.4, 8.0), (10.4, 9.9)], window);
                        if level == VolumeLevel::High {
                            stroke(&[(12.3, 4.2), (14.0, 8.0), (12.3, 11.8)], window);
                        }
                    }
                }
            },
        )
        .w(px(16. * unit))
        .h(px(16. * unit))
        .into_any_element()
    }

    /// The popup over the speaker, drawn over the window so the player's
    /// scrolling box never clips it (`position: fixed`).
    fn volume_popup(
        &self,
        unit: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        // Drawn while wanted (transparent as its fade begins, but there to
        // hover) and while it fades out.
        let level = self.popup_level;
        if !self.popup_fade.is_some_and(|f| f.open) && level <= 0.0 {
            return None;
        }
        let speaker = self.speaker_bounds.get()?;
        let tk = Tokens::get(cx);
        let u = move |v: f32| px(v * unit);
        let flyout = BoxShadow {
            color: hsla(0., 0., 0., if tk.t.dark { 0.4 } else { 0.14 }),
            offset: point(px(0.), u(8.)),
            blur_radius: u(16.),
            spread_radius: px(0.),
            inset: false,
        };
        let at = point(
            speaker.origin.x + speaker.size.width / 2.0 - u(POPUP_WIDTH / 2.0),
            speaker.origin.y - u(POPUP_HEIGHT),
        );
        let slider = self.range(
            Control::Volume,
            vp::audible_volume(self.sound),
            "Video volume".into(),
            vp::volume_text(self.sound),
            window,
            cx,
        );
        Some(
            deferred(
                anchored().position(at).snap_to_window().child(
                    div()
                        .id("video-volume-popup")
                        .test_support()
                        .occlude()
                        .opacity(level)
                        .w(u(POPUP_WIDTH))
                        .h(u(POPUP_HEIGHT))
                        .pb(u(POPUP_BRIDGE))
                        .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                            this.popup_hovered = *hovered;
                            if *hovered {
                                this.volume_dismissed = false;
                            }
                            cx.notify();
                        }))
                        .on_scroll(cx.listener(Self::volume_wheel))
                        .child(
                            div()
                                .size_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(u(6.))
                                .border_1()
                                .border_color(tk.c(|t| t.surface_stroke.over(t.background)))
                                .bg(tk.c(|t| {
                                    let crate::domain::theme::Rgba(r, g, b, _) = t.background;
                                    crate::domain::theme::Rgba(r, g, b, 255)
                                }))
                                .shadow(vec![flyout])
                                .child(slider),
                        ),
                ),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    fn volume_wheel(&mut self, e: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let delta = e.delta.pixel_delta(px(16.));
        let step = vp::wheel_volume_delta(-f32::from(delta.y));
        if step == 0.0 || !self.is_ready() {
            return;
        }
        cx.stop_propagation();
        self.change_sound(|s| vp::step_volume(s, step), cx);
    }

    fn render_stage(
        &mut self,
        unit: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tk = Tokens::get(cx);
        let u = move |v: f32| px(v * unit);
        let failed = matches!(self.status, Status::Failed { .. });
        let measured = self.stage.clone();
        let weak = cx.entity().downgrade();
        let device = window.scale_factor();
        let image = self
            .frames
            .shown()
            .filter(|_| !failed)
            .map(|s| s.image.clone());
        let aspect = match &self.status {
            Status::Playing(p) => p.probe().video.as_ref().map(|v| (v.width, v.height)),
            _ => None,
        }
        .or(self.frames.shown().map(|s| s.size));
        let name = self.name.clone();
        let picture = fit::fit_to_bounds(move |bounds, _, cx| {
            let now = Stage {
                size: bounds.size,
                device,
            };
            if measured.get() != now {
                measured.set(now);
                cx.defer(move |cx| {
                    weak.update(cx, |this, cx| this.sync(cx)).ok();
                });
            }
            let (Some(image), Some((pw, ph))) = (image, aspect) else {
                return (bounds.origin, div().into_any_element());
            };
            // `object-fit: contain`, centred.
            let (bw, bh) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            let scale = (bw / pw.max(1) as f32).min(bh / ph.max(1) as f32);
            let (w, h) = (pw as f32 * scale, ph as f32 * scale);
            let at = bounds.origin + point(px((bw - w) / 2.0), px((bh - h) / 2.0));
            (
                at,
                div()
                    .id("video-picture")
                    .test_support()
                    .aria_label(format!("Video preview of {name}"))
                    .w(px(w))
                    .h(px(h))
                    .child(
                        img(ImageSource::Render(image))
                            .object_fit(ObjectFit::Fill)
                            .size_full(),
                    )
                    .into_any_element(),
            )
        })
        .absolute()
        .size_full();
        let message = self.message().map(|text| {
            // `.video-message`: a column of the text, the save error and
            // the buttons.
            let buttons: Vec<AnyElement> = match &self.status {
                Status::Failed { unsupported, .. } => {
                    // The player's borderless `button`s.
                    let download = unsupported.then(|| {
                        self.button(
                            Control::Download,
                            "Download",
                            "Download".into_any_element(),
                            |d| d,
                            window,
                            cx,
                        )
                    });
                    let open = self.button(
                        Control::Open,
                        "Open externally",
                        "Open externally".into_any_element(),
                        |d| d,
                        window,
                        cx,
                    );
                    download.into_iter().chain([open]).collect()
                }
                _ => Vec::new(),
            };
            div()
                .id("video-message")
                .test_support()
                .aria_label(text.clone())
                .map(|d| {
                    if failed {
                        // In flow, filling the stage: centred in it while
                        // it fits, else the stage grows to hold the whole
                        // message and its buttons and the player scrolls
                        // to them (#972; `justify-content: safe center`).
                        d.w_full().flex_grow(1.).flex_shrink_0()
                    } else {
                        d.absolute().top_0().left_0().size_full()
                    }
                })
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(u(8.))
                .p(u(12.))
                .overflow_hidden()
                .bg(solid(&tk))
                .text_center()
                .text_size(u(12.))
                .text_color(tk.c(|t| t.text_secondary))
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .id("video-message-text")
                        .test_support()
                        .w_full()
                        .child(text),
                )
                .when_some(self.save_error.clone(), |d, error| {
                    d.child(
                        div()
                            .id("video-save-error")
                            .test_support()
                            .aria_label(error.clone())
                            .text_color(tk.c(|t| t.critical))
                            .child(error),
                    )
                })
                .children(buttons)
        });
        div()
            .id("video-stage")
            .test_support()
            .relative()
            .overflow_hidden()
            .bg(solid(&tk))
            .map(|d| {
                if failed {
                    // `flex: 1; flex-shrink: 0`: the stage keeps the
                    // player's height above the controls, never less than
                    // its message.
                    d.flex_grow(1.)
                        .flex_shrink_0()
                        .flex()
                        .flex_col()
                        .min_h(u(vp::FAILED_STAGE_MIN_HEIGHT))
                } else {
                    d.flex_1().min_h(u(vp::STAGE_MIN_HEIGHT))
                }
            })
            .on_click(cx.listener(Self::stage_click))
            .child(picture)
            .when(message.is_none() && self.loading(), |d| {
                // A quiet note over the kept picture, in `.video-message`'s
                // type.
                d.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .id("video-loading")
                                .test_support()
                                .aria_label("Loading video\u{2026}")
                                .px(u(8.))
                                .py(u(4.))
                                .rounded(u(4.))
                                .bg(solid(&tk))
                                .text_size(u(12.))
                                .text_color(tk.c(|t| t.text_secondary))
                                .child("Loading video\u{2026}"),
                        ),
                )
            })
            .children(message)
            .into_any_element()
    }

    /// The player, with chrome at `unit` window pixels per CSS pixel.
    pub fn render_with(
        &mut self,
        unit: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        for old in self.frames.draw() {
            cx.drop_image(old.image, Some(window));
        }
        // Keyboard focus on the speaker or its slider holds the popup open;
        // a click there leaves it to hover (`volumeFocusIn`).
        let in_volume = matches!(
            self.focused_control(window),
            Some(Control::Speaker | Control::Volume)
        );
        if !in_volume {
            self.volume_keyboard = false;
        } else if window.last_input_was_keyboard()
            && !self.volume_keyboard
            && !self.volume_dismissed
        {
            self.volume_keyboard = true;
        }
        let tk = Tokens::get(cx);
        let u = move |v: f32| px(v * unit);
        let playing = self.is_playing();
        let level = vp::volume_level(self.sound);
        let secondary = tk.c(|t| t.text_secondary);
        let play = self.button(
            Control::Play,
            if playing { "Pause video" } else { "Play video" },
            if playing { "\u{2161}" } else { "\u{25b6}" }.into_any_element(),
            |d| d,
            window,
            cx,
        );
        let speaker_bounds = self.speaker_bounds.clone();
        let hover = cx.listener(|this, hovered: &bool, _, cx| {
            this.speaker_hovered = *hovered;
            if *hovered {
                this.volume_dismissed = false;
            }
            cx.notify();
        });
        let wheel = cx.listener(Self::volume_wheel);
        let speaker = self.button(
            Control::Speaker,
            if level == VolumeLevel::Muted {
                "Unmute video"
            } else {
                "Mute video"
            },
            Self::speaker_glyph(level, secondary, unit),
            move |d| {
                d.on_prepaint(move |b, _, _| speaker_bounds.set(Some(b)))
                    .on_hover(hover)
                    .on_scroll(wheel)
            },
            window,
            cx,
        );
        let time = self.time_label();
        let time = div()
            .id("video-time")
            .test_support()
            .aria_label("Video time")
            .test_text(time.clone())
            .flex_none()
            .whitespace_nowrap()
            .text_size(u(12.))
            .text_color(tk.c(|t| t.text_primary))
            .child(time);
        let fullscreen = self.button(
            Control::Fullscreen,
            if self.fullscreen {
                "Exit video fullscreen"
            } else {
                "View video fullscreen"
            },
            "\u{26f6}".into_any_element(),
            |d| d.ml_auto(),
            window,
            cx,
        );
        let transport = div()
            .flex()
            .items_center()
            .gap(u(8.))
            .min_w_0()
            .child(play)
            .child(speaker)
            .child(time)
            .child(fullscreen);
        let (position, duration) = (self.position(), self.duration());
        let seek = self.range(
            Control::Seek,
            if duration > 0.0 {
                (position / duration) as f32
            } else {
                0.0
            },
            "Seek video".into(),
            format!(
                "{} of {}",
                vp::media_time(position),
                vp::media_time(duration)
            ),
            window,
            cx,
        );
        let note = self.audio_note().map(|note| {
            div()
                .id("video-audio-note")
                .test_support()
                .aria_label(note)
                .whitespace_nowrap()
                .text_size(u(12.))
                .text_color(secondary)
                .child(note)
        });
        let sound = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(u(4.))
            .children(note);
        let width = self.stage.get().size.width;
        let one_row = vp::controls_in_one_row(f32::from(width) / unit.max(0.01));
        // `.video-controls`: `minmax(0,1fr) auto` with the transport across
        // the first row; one row from 440px.
        let controls = div()
            .id("video-controls")
            .test_support()
            .flex_none()
            .flex()
            .px(u(8.))
            .py(u(4.))
            .border_t_1()
            .border_color(tk.c(|t| t.divider))
            .bg(solid(&tk))
            .on_click(|_, _, cx| cx.stop_propagation())
            .map(|d| {
                if one_row {
                    d.flex_row()
                        .items_center()
                        .gap(u(8.))
                        .child(transport.flex_none())
                        .child(seek)
                        .child(sound)
                } else {
                    d.flex_col().gap(u(4.)).child(transport).child(
                        div()
                            .flex()
                            .items_center()
                            .gap(u(8.))
                            .min_w_0()
                            .child(seek)
                            .child(sound),
                    )
                }
            });
        let focused = self.focus.is_focused(window) && window.last_input_was_keyboard();
        // `.volume-popup`'s 120ms opacity transition, both ways (none under
        // reduced motion), on the media clock.
        let now = AppState::get(cx).media_clock.now();
        let still = cx.reduce_motion();
        let fade = vp::Fade::toward(self.popup_fade, self.volume_open(), now, still);
        self.popup_fade = Some(fade);
        self.popup_level = fade.level(now, still);
        if !fade.settled(now, still) {
            window.request_animation_frame();
        }
        let popup = self.volume_popup(unit, window, cx);
        let stage = self.render_stage(unit, window, cx);
        div()
            .id("video-preview")
            .test_support()
            .aria_label(format!("Video player for {}", self.name))
            .track_focus(&self.focus)
            .key_context("VideoPlayer")
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .size_full()
            .min_w_0()
            .min_h_0()
            // `overflow: auto`: a constrained player scrolls (#972).
            .overflow_scroll()
            .on_key_down(cx.listener(Self::root_key))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                let Some(drag) = this.drag else { return };
                if e.pressed_button != Some(MouseButton::Left) {
                    this.drag = None;
                    return;
                }
                let control = match drag {
                    Drag::Seek { .. } => Control::Seek,
                    Drag::Volume => Control::Volume,
                };
                this.slide(control, e.position, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, e: &MouseUpEvent, _, cx| this.end_drag(e.position, cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, e: &MouseUpEvent, _, cx| this.end_drag(e.position, cx)),
            )
            // Every click in the player is its own: the preview's double click
            // toggles fullscreen only through `double_click_action` (#2010).
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(stage)
            .child(controls)
            .children(popup)
            .when(focused, |d| {
                d.child(ring(u(2.), px(0.), tk.c(|t| t.focus_stroke)))
            })
            .into_any_element()
    }

    /// A drag ends where it was released: a seek lands there.
    fn end_drag(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        if let Some(Drag::Seek { .. }) = self.drag.take() {
            self.drag = Some(Drag::Seek {
                last_seek: f64::NEG_INFINITY,
            });
            self.slide(Control::Seek, at, cx);
        }
        self.drag = None;
    }
}

/// The FFmpeg-path setting (`ffmpegPath`, `a284dfade`): handed to the
/// platform at start and whenever it changes, so video previews, frames and
/// cover art use the binary it names (empty: PATH, then the install
/// locations the platform knows, winget's included).
pub fn follow_ffmpeg_setting(cx: &mut App) {
    let mut applied: Option<String> = None;
    let mut apply = move |cx: &mut App| {
        let wanted = AppState::get(cx).settings.ffmpeg_path.clone();
        if applied.as_ref() != Some(&wanted) {
            applied = Some(wanted.clone());
            // It only swaps the platform's override; nothing to wait for.
            futures::executor::block_on(explorer_platform::thumbnails::set_ffmpeg_path(wanted));
        }
    };
    apply(cx);
    cx.observe_global::<AppState>(apply).detach();
}

/// `--background-solid`: the theme background, opaque.
fn solid(tk: &Tokens) -> Hsla {
    tk.c(|t| {
        let crate::domain::theme::Rgba(r, g, b, _) = t.background;
        crate::domain::theme::Rgba(r, g, b, 255)
    })
}

/// `VideoIndicator.svelte`: the passive video badge, 20px with a 12px play
/// triangle, white on slate.
pub fn indicator(id: impl Into<ElementId>, unit: f32) -> AnyElement {
    let u = move |v: f32| px(v * unit);
    div()
        .id(id)
        .test_support()
        .aria_label("Video")
        .flex()
        .items_center()
        .justify_center()
        .size(u(20.))
        .rounded(u(5.))
        .bg(rgba(0x0f172ad9))
        .border_1()
        .border_color(hsla(0., 0., 1., 0.65))
        .child(
            canvas(
                |_, _, _| {},
                move |b, _, window, _| {
                    // `M5 3.5L12 8L5 12.5V3.5Z` in a 16 box drawn at 12px.
                    let s = 12.0 / 16.0 * unit;
                    let o = b.origin;
                    let at = |x: f32, y: f32| o + point(px(x * s), px(y * s));
                    let mut path = PathBuilder::fill();
                    path.move_to(at(5.0, 3.5));
                    path.line_to(at(12.0, 8.0));
                    path.line_to(at(5.0, 12.5));
                    path.close();
                    if let Ok(p) = path.build() {
                        window.paint_path(p, gpui_kit::white());
                    }
                },
            )
            .size(u(12.)),
        )
        .into_any_element()
}

impl Render for VideoPlayer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let unit = self.unit;
        self.render_with(unit, window, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::Frames;

    #[test]
    fn only_drawn_frames_wait_to_leave_the_atlas() {
        let mut frames = Frames::default();
        assert!(frames.draw().is_empty());
        // A window that is not drawing: twenty frames, none kept.
        for i in 0..20 {
            frames.show(i);
        }
        assert_eq!(frames.shown(), Some(&19));
        assert!(frames.retired.is_empty(), "never drawn, never in the atlas");
        assert!(frames.draw().is_empty());
        // Drawn, then replaced: that one leaves at the next draw, once.
        frames.show(20);
        frames.show(21);
        assert_eq!(frames.draw(), [19]);
        assert!(frames.draw().is_empty());
        frames.show(22);
        assert_eq!(frames.draw(), [21]);
    }
}
