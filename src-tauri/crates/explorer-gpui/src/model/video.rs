//! Video playback for the preview (`VideoPreview.svelte`, #970): the ports
//! the player plays through, and the engine that drives them.
//!
//! The shell never decodes untrusted media itself. Frames and sound come
//! from `ffmpeg` children writing raw BGRA frames and PCM to pipes
//! ([`ffmpeg::Ffmpeg`]), read into small bounded rings (a few frames, half a
//! second of sound), never the whole file. Sound plays through the default
//! output device ([`speaker::Speaker`], cpal). The audio clock is the master:
//! video frames are shown or dropped against the audio played; a silent
//! file (or one whose audio failed) runs on a monotonic clock.
//!
//! Seeking, pausing and resuming restart children: a seek restarts both
//! streams at the new time, a pause drops the audio stream (killing its
//! child) and holds the video stream, blocked on its full pipe, and a
//! resume starts the audio again where playback stands. The output device
//! stays open for the player's life: a new stream of sound replaces the
//! last on it, and a pause pauses it. Every child is
//! killed through its own `Child` handle before it is reaped, so a kill
//! never reaches a reused process id, and is reaped by the thread that
//! read it; a source dropped (superseded, the preview released, the window
//! closed) kills its child.
//!
//! `AppState` holds the three ports ([`Decoder`], [`AudioSink`],
//! [`MediaClock`]). `ui::run` installs ffmpeg, the speaker and a monotonic
//! clock; everywhere else the defaults decode nothing and open no device,
//! and tests install [`testing`]'s fakes, so no test opens an audio device.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use crate::domain::video_player::{self as vp, Master, Probe, Transport};

pub mod ffmpeg;
pub mod speaker;
#[cfg(any(test, feature = "test-support"))]
pub mod testing;

/// Why a file cannot be played.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeError {
    /// No ffmpeg (not installed, not on PATH, no FFmpeg-path setting).
    NoDecoder,
    /// The file is gone or unreadable.
    Unavailable,
    /// ffmpeg read it but found nothing it can play.
    Unsupported,
    /// The player went away before the probe finished.
    Cancelled,
}

/// One decoded picture, BGRA, `pts` seconds into the file.
#[derive(Clone, PartialEq)]
pub struct Frame {
    pub pts: f64,
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

impl std::fmt::Debug for Frame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Frame({:.3}s {}x{})", self.pts, self.width, self.height)
    }
}

impl Frame {
    /// The pixel at (x, y) as RGBA.
    pub fn rgba_at(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let i = ((y * self.width + x) * 4) as usize;
        let p = self.bgra.get(i..i + 4)?;
        Some([p[2], p[1], p[0], p[3]])
    }
}

/// What a stream has next.
#[derive(Debug, Clone, PartialEq)]
pub enum Pull<T> {
    Ready(T),
    /// Nothing yet: the child is still decoding.
    Waiting,
    /// The stream is over.
    Ended,
    /// The child failed before it produced anything.
    Failed,
}

/// Decoded frames, oldest first. Non-blocking. Dropping it kills its child.
pub trait FrameSource: Send {
    fn pull(&mut self) -> Pull<Frame>;
    /// Resolves once [`pull`](Self::pull) would give something other than
    /// `Waiting` (a frame, the end): a paused player waits on it instead of
    /// ticking.
    fn ready(&self) -> FrameReady;
}

/// See [`FrameSource::ready`].
pub type FrameReady = std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>;

/// A [`FrameReady`] that is ready now.
pub fn ready_now() -> FrameReady {
    Box::pin(std::future::ready(()))
}

/// Something sent between a reader and its source: how many messages went
/// in and came out, and who waits for the next. The reader counts a message
/// once it is in the channel, so a waiter that sees `sent > taken` can pull
/// it.
#[derive(Default)]
pub struct Arrivals {
    sent: std::sync::atomic::AtomicU64,
    taken: std::sync::atomic::AtomicU64,
    /// The reader is gone: nothing more will come.
    closed: AtomicBool,
    waker: futures::task::AtomicWaker,
}

impl Arrivals {
    /// A message went into the channel.
    pub fn sent(&self) {
        self.sent.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.waker.wake();
    }

    /// One came out.
    pub fn taken(&self) {
        self.taken.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    /// The reader is done.
    pub fn close(&self) {
        self.closed.store(true, std::sync::atomic::Ordering::SeqCst);
        self.waker.wake();
    }

    fn pending(&self) -> bool {
        use std::sync::atomic::Ordering::SeqCst;
        self.closed.load(SeqCst) || self.sent.load(SeqCst) > self.taken.load(SeqCst)
    }

    /// Resolves once a message waits (or the reader is gone).
    pub fn ready(self: &Arc<Self>) -> FrameReady {
        let this = self.clone();
        Box::pin(std::future::poll_fn(move |cx| {
            if this.pending() {
                return std::task::Poll::Ready(());
            }
            this.waker.register(cx.waker());
            // Checked again after registering: a message sent in between
            // woke nobody.
            if this.pending() {
                std::task::Poll::Ready(())
            } else {
                std::task::Poll::Pending
            }
        }))
    }
}

/// Interleaved PCM, `f32`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PcmFormat {
    pub rate: u32,
    pub channels: u16,
}

/// Decoded sound. Non-blocking (an audio callback reads it): `Ready(n)`
/// wrote `n` samples into `out`, which may be 0 while the child decodes.
/// Dropping it kills its child.
pub trait PcmSource: Send {
    fn read(&mut self, out: &mut [f32]) -> Pull<usize>;
}

/// Frames of a file from `start` seconds, at `width`x`height`, `fps` a
/// second.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VideoRequest {
    pub start: f64,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
}

/// Reads media files.
pub trait Decoder: Send + Sync {
    /// What the file holds. Blocking: run it off the UI thread. Once
    /// `cancelled` is set it stops (killing its child) with
    /// [`ProbeError::Cancelled`].
    fn probe(&self, path: &Path, cancelled: &AtomicBool) -> Result<Probe, ProbeError>;
    fn video(&self, path: &Path, request: VideoRequest) -> Box<dyn FrameSource>;
    /// The last frame the file can show at or before `request.start` (a
    /// stream from there had none: the end, or data that stops short of
    /// the duration its header claims), found without decoding the file up
    /// to it: at most one frame, then the end.
    fn last_frame(&self, path: &Path, request: VideoRequest) -> Box<dyn FrameSource>;
    fn audio(&self, path: &Path, start: f64, format: PcmFormat) -> Box<dyn PcmSource>;
}

/// Starts the sound in the format the output asks for.
pub type SourceFactory = Box<dyn FnOnce(PcmFormat) -> Box<dyn PcmSource> + Send>;

/// The state of the sound an output plays (since its last
/// [`AudioOutput::start`]), or of its device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutputState {
    /// Opening the device or waiting for the first sound.
    Starting,
    Playing,
    /// Its source ended and everything was played.
    Drained,
    /// Its source failed (the sound cannot be decoded from there): this
    /// sound only; the next start may play.
    SoundFailed,
    /// The device failed or there is none: final.
    Failed(String),
}

/// An open output device. A player keeps one for its life; dropping it
/// closes the device and drops its sound.
pub trait AudioOutput: Send {
    /// Plays what `source` makes from now, in place of (and dropping) what
    /// it played: [`played`](Self::played) starts again from 0 and the
    /// state from `Starting`. Never blocks.
    fn start(&self, source: SourceFactory);
    /// Drops the sound (killing its child) and pauses the device.
    fn stop(&self);
    /// Seconds of the current sound heard since it started: the master
    /// clock.
    fn played(&self) -> f64;
    /// Frames of the current sound handed to the device since it started:
    /// whether sound flows (unlike [`played`](Self::played), never moved by
    /// a change in the device's latency).
    fn progress(&self) -> u64;
    fn state(&self) -> OutputState;
    /// 0 (muted) to 1.
    fn set_gain(&self, gain: f32);
}

/// Where sound is played.
pub trait AudioSink: Send + Sync {
    /// Opens the device, playing nothing until a [`AudioOutput::start`], at
    /// `gain`. Never blocks: a device that cannot open reports `Failed`.
    fn open(&self, gain: f32) -> Box<dyn AudioOutput>;
}

/// A monotonic clock, in seconds.
pub trait MediaClock: Send + Sync {
    fn now(&self) -> f64;
}

/// The real monotonic clock.
pub struct Monotonic(std::time::Instant);

impl Default for Monotonic {
    fn default() -> Self {
        Self(std::time::Instant::now())
    }
}

impl MediaClock for Monotonic {
    fn now(&self) -> f64 {
        self.0.elapsed().as_secs_f64()
    }
}

/// No decoder: every file reads as if ffmpeg were missing (the default
/// outside the app).
pub struct NoDecoder;

impl Decoder for NoDecoder {
    fn probe(&self, _: &Path, _: &AtomicBool) -> Result<Probe, ProbeError> {
        Err(ProbeError::NoDecoder)
    }

    fn video(&self, _: &Path, _: VideoRequest) -> Box<dyn FrameSource> {
        Box::new(Nothing)
    }

    fn last_frame(&self, _: &Path, _: VideoRequest) -> Box<dyn FrameSource> {
        Box::new(Nothing)
    }

    fn audio(&self, _: &Path, _: f64, _: PcmFormat) -> Box<dyn PcmSource> {
        Box::new(Nothing)
    }
}

struct Nothing;

impl FrameSource for Nothing {
    fn pull(&mut self) -> Pull<Frame> {
        Pull::Failed
    }

    fn ready(&self) -> FrameReady {
        ready_now()
    }
}

impl PcmSource for Nothing {
    fn read(&mut self, _: &mut [f32]) -> Pull<usize> {
        Pull::Failed
    }
}

/// No output device: every stream fails at once, so playback runs on the
/// monotonic clock (the default outside the app; it opens nothing).
pub struct NoSpeaker;

impl AudioSink for NoSpeaker {
    fn open(&self, _: f32) -> Box<dyn AudioOutput> {
        Box::new(Silent)
    }
}

struct Silent;

impl AudioOutput for Silent {
    fn start(&self, _: SourceFactory) {}

    fn stop(&self) {}

    fn played(&self) -> f64 {
        0.0
    }

    fn progress(&self) -> u64 {
        0
    }

    fn state(&self) -> OutputState {
        OutputState::Failed("No audio output in this build".into())
    }

    fn set_gain(&self, _: f32) {}
}

/// The three ports, as one player uses them.
#[derive(Clone)]
pub struct Ports {
    pub decoder: Arc<dyn Decoder>,
    pub audio: Arc<dyn AudioSink>,
    pub clock: Arc<dyn MediaClock>,
}

/// How long a started audio stream may play nothing before playback gives
/// it up and runs on the monotonic clock ("Audio unavailable"); also how
/// long playing sound may starve before the clock carries on without it
/// (until it flows again).
pub const AUDIO_START_GRACE: f64 = 3.0;

/// How long the file's first video stream may decode without a frame
/// before the file counts as unplayable (a decode that hangs). Later
/// streams (a seek, a new size) keep the last picture and wait.
pub const FIRST_FRAME_DEADLINE: f64 = 10.0;

/// How long a stream may decode without a frame before the player says
/// it is loading.
pub const LOADING_GRACE: f64 = 0.5;

/// One file's playback: the transport clock, the video stream and its next
/// frame, the output device and its sound. Dropping it kills every child
/// and closes the device.
pub struct Playback {
    path: PathBuf,
    probe: Probe,
    ports: Ports,
    transport: Transport,
    size: (u32, u32),
    video: Option<Box<dyn FrameSource>>,
    /// The video stream ended (or failed).
    video_done: bool,
    /// The first frame not yet due.
    next: Option<Frame>,
    /// Paused, the frame at the position is not shown yet (a seek, a new
    /// size, the first frame).
    awaiting: bool,
    /// A frame has been shown since the stream started.
    shown_any: bool,
    /// A frame has been shown since the file opened.
    ever_shown: bool,
    /// A seek's target, while its first frame is awaited: the clock waits
    /// there (as the WebView's does for data), unless sound leads it.
    seek_hold: Option<f64>,
    /// Where the video stream started, in the file and on the clock.
    stream_from: f64,
    stream_at: f64,
    /// The stream is a search for the last frame (a stream from at or past
    /// it had none): it shows what it finds once it ends.
    tail: bool,
    tail_frame: Option<Frame>,
    /// The device, opened the first time sound plays.
    output: Option<Box<dyn AudioOutput>>,
    /// Sound plays on it.
    sounding: bool,
    /// The frames the sound has handed to the device, and when that last
    /// grew (or the sound started).
    last_progress: u64,
    progress_at: f64,
    /// The device failed: final, playback runs on the monotonic clock.
    audio_failed: bool,
    /// The current sound failed; the next start tries again.
    sound_failed: bool,
    /// The sound played nothing for a while: the monotonic clock runs
    /// until it flows again.
    starved: bool,
    gain: f32,
    /// The video stream failed (or hung) before it showed anything.
    failed: bool,
}

impl Playback {
    /// Opens `path` (already probed) paused at its start, decoding its first
    /// frame at `size`.
    pub fn new(path: PathBuf, probe: Probe, ports: Ports, size: (u32, u32), gain: f32) -> Self {
        let mut this = Self {
            transport: Transport::new(probe.duration),
            path,
            probe,
            ports,
            size,
            video: None,
            video_done: true,
            next: None,
            awaiting: false,
            shown_any: false,
            ever_shown: false,
            seek_hold: None,
            stream_from: 0.0,
            stream_at: 0.0,
            tail: false,
            tail_frame: None,
            output: None,
            sounding: false,
            last_progress: 0,
            progress_at: 0.0,
            audio_failed: false,
            sound_failed: false,
            starved: false,
            gain,
            failed: false,
        };
        this.start_video(0.0);
        this
    }

    pub fn probe(&self) -> &Probe {
        &self.probe
    }

    pub fn duration(&self) -> f64 {
        self.transport.duration()
    }

    pub fn is_playing(&self) -> bool {
        self.transport.is_playing()
    }

    /// The size frames are decoded at.
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// Whether sound is unavailable now: no device, or the current sound
    /// failed or plays nothing ("Audio unavailable"). Only the device's
    /// failure is final.
    pub fn audio_unavailable(&self) -> bool {
        self.audio_failed || self.sound_failed || self.starved
    }

    /// Whether the device failed: sound never plays again in this player.
    pub fn audio_failed(&self) -> bool {
        self.audio_failed
    }

    /// Whether sound plays (or is starting).
    pub fn audio_open(&self) -> bool {
        self.sounding
    }

    /// Sound is starting but has played nothing yet ("Preparing audio…").
    pub fn audio_starting(&self) -> bool {
        self.sounding
            && !self.starved
            && self
                .output
                .as_ref()
                .is_some_and(|a| a.state() == OutputState::Starting)
    }

    /// The video stream failed (or hung) before showing a frame: the file
    /// cannot be played.
    pub fn failed(&self) -> bool {
        self.failed
    }

    fn played(&self) -> f64 {
        match &self.output {
            Some(output) if self.sounding => output.played(),
            _ => 0.0,
        }
    }

    pub fn position(&self) -> f64 {
        if let Some(target) = self.held_at() {
            return target;
        }
        self.transport
            .position(self.ports.clock.now(), self.played())
    }

    /// Where the clock waits for a seek's first frame, if it does: only
    /// while playing on the monotonic clock (sound, when it plays, leads).
    fn held_at(&self) -> Option<f64> {
        self.seek_hold
            .filter(|_| self.transport.is_playing() && self.transport.master() == Master::Monotonic)
    }

    /// The clock resumes from the seek's target, now.
    fn release_hold(&mut self, now: f64) {
        if let Some(target) = self.held_at() {
            self.transport.seek(target, now);
        }
        self.seek_hold = None;
    }

    /// Ticks are wanted while playing. A paused player awaiting a frame
    /// waits on [`frame_wait`](Self::frame_wait) instead.
    pub fn wants_ticks(&self) -> bool {
        !self.failed && self.transport.is_playing()
    }

    /// Paused and awaiting a frame: what resolves when the stream has
    /// something, and the seconds after which to tick anyway (the loading
    /// note, or the first open's deadline), if any.
    pub fn frame_wait(&self) -> Option<(FrameReady, Option<f64>)> {
        if self.failed || self.transport.is_playing() || !self.awaiting {
            return None;
        }
        let video = self.video.as_ref()?;
        let waited = self.ports.clock.now() - self.stream_at;
        let mut within: Option<f64> = None;
        if !self.shown_any && waited < LOADING_GRACE {
            within = Some(LOADING_GRACE - waited);
        }
        if !self.ever_shown && self.tail_frame.is_none() {
            let deadline = (FIRST_FRAME_DEADLINE - waited).max(0.0);
            within = Some(within.map_or(deadline, |w| w.min(deadline)));
        }
        Some((video.ready(), within))
    }

    /// A stream has decoded for a while without a frame to show: the
    /// player says it is loading (keeping the last picture).
    pub fn loading(&self) -> bool {
        !self.failed
            && self.awaiting
            && !self.shown_any
            && self.video.is_some()
            && self.ports.clock.now() - self.stream_at >= LOADING_GRACE
    }

    fn start_video(&mut self, at: f64) {
        // Dropping the old stream kills its child first.
        self.video = None;
        self.next = None;
        self.tail = false;
        self.tail_frame = None;
        self.shown_any = false;
        if self.probe.video.is_none() {
            self.video_done = true;
            self.awaiting = false;
            return;
        }
        self.open_video(at);
    }

    fn open_video(&mut self, at: f64) {
        let Some(stream) = self.probe.video.clone() else {
            return;
        };
        let request = VideoRequest {
            start: at,
            width: self.size.0,
            height: self.size.1,
            fps: stream.fps,
        };
        self.video = Some(self.ports.decoder.video(&self.path, request));
        self.video_done = false;
        self.awaiting = true;
        self.stream_from = at;
        self.stream_at = self.ports.clock.now();
    }

    /// The stream from `stream_from` had no frame (at or past the last):
    /// the decoder finds the last frame before it, the end of the data
    /// however far back that is, without decoding up to it.
    fn start_tail(&mut self) {
        let Some(stream) = self.probe.video.clone() else {
            return;
        };
        let request = VideoRequest {
            start: self.stream_from,
            width: self.size.0,
            height: self.size.1,
            fps: stream.fps,
        };
        self.video = Some(self.ports.decoder.last_frame(&self.path, request));
        self.video_done = false;
        self.awaiting = true;
        self.stream_at = self.ports.clock.now();
        self.tail = true;
        self.tail_frame = None;
    }

    fn start_audio(&mut self) {
        self.stop_audio();
        if !self.probe.audio || self.audio_failed {
            return;
        }
        let (decoder, path, start) = (
            self.ports.decoder.clone(),
            self.path.clone(),
            self.transport.position(self.ports.clock.now(), 0.0),
        );
        let factory: SourceFactory = Box::new(move |format| decoder.audio(&path, start, format));
        let (audio, gain) = (self.ports.audio.clone(), self.gain);
        self.output
            .get_or_insert_with(|| audio.open(gain))
            .start(factory);
        self.sounding = true;
        let now = self.ports.clock.now();
        self.last_progress = 0;
        self.progress_at = now;
    }

    /// Stops the sound (its child is killed); the device stays open.
    fn stop_audio(&mut self) {
        self.starved = false;
        self.sound_failed = false;
        if std::mem::take(&mut self.sounding) {
            if let Some(output) = &self.output {
                output.stop();
            }
        }
    }

    pub fn play(&mut self) {
        if self.transport.is_playing() || self.failed {
            return;
        }
        let now = self.ports.clock.now();
        if self.transport.at_end(now, 0.0) {
            // `play()` on an ended element starts over.
            self.transport.seek(0.0, now);
            self.start_video(0.0);
            self.seek_hold = Some(0.0);
        }
        self.start_audio();
        self.transport.play(now, self.sounding);
    }

    pub fn pause(&mut self) {
        if !self.transport.is_playing() {
            return;
        }
        let now = self.ports.clock.now();
        if let Some(target) = self.held_at() {
            // Paused where the clock waits.
            self.transport.seek(target, now);
        }
        self.transport.pause(now, self.played());
        // Its child is killed; a resume starts a new one where it stands.
        self.stop_audio();
    }

    pub fn toggle(&mut self) {
        if self.transport.is_playing() {
            self.pause();
        } else {
            self.play();
        }
    }

    pub fn seek(&mut self, time: f64) {
        let playing = self.transport.is_playing();
        let now = self.ports.clock.now();
        self.stop_audio();
        self.transport.seek(time, now);
        let at = self.transport.position(now, 0.0);
        self.start_video(at);
        self.seek_hold = self.video.is_some().then_some(at);
        if playing {
            self.start_audio();
            self.transport.play(now, self.sounding);
        }
    }

    /// Decodes at `size` from now on, when it differs enough from the
    /// current size (#665: a fullscreen stage wants larger frames).
    pub fn resize(&mut self, size: (u32, u32)) {
        if !vp::needs_new_size(self.size, size) {
            return;
        }
        self.size = size;
        let at = self.position();
        self.start_video(at);
    }

    pub fn set_gain(&mut self, gain: f32) {
        self.gain = gain;
        if let Some(output) = &self.output {
            output.set_gain(gain);
        }
    }

    /// The video stream cannot give a picture: unless one was shown since
    /// it started, the file cannot be played.
    fn video_failed(&mut self) {
        self.video = None;
        self.video_done = true;
        self.awaiting = false;
        if std::mem::take(&mut self.tail) {
            // The file played up to here; only its last frame is missing.
            self.tail_frame = None;
        } else if !self.shown_any {
            self.failed = true;
            self.pause();
        }
    }

    /// Advances playback: the newest frame now due (later ones wait, earlier
    /// ones are dropped), if any.
    pub fn tick(&mut self) -> Option<Frame> {
        let now = self.ports.clock.now();
        self.check_audio(now);
        if let Some(target) = self.held_at() {
            // Still waiting for the seek's picture: the clock stays there.
            self.transport.seek(target, now);
        }
        let playing = self.transport.is_playing();
        let position = self.position();
        let mut shown = None;
        loop {
            if self.next.is_none() {
                let Some(video) = self.video.as_mut() else {
                    break;
                };
                match video.pull() {
                    // Searching for the last frame: keep the newest.
                    Pull::Ready(frame) if self.tail => {
                        self.tail_frame = Some(frame);
                        continue;
                    }
                    Pull::Ready(frame) => self.next = Some(frame),
                    Pull::Waiting => {
                        let first_overdue = !self.ever_shown
                            && self.tail_frame.is_none()
                            && now - self.stream_at >= FIRST_FRAME_DEADLINE;
                        if first_overdue {
                            self.video_failed();
                        }
                        break;
                    }
                    Pull::Ended => {
                        self.video = None;
                        self.video_done = true;
                        if std::mem::take(&mut self.tail) {
                            shown = self.tail_frame.take();
                            self.awaiting = false;
                        } else if self.awaiting && !self.shown_any && self.stream_from > 0.0 {
                            // From at or past the last frame: none to show
                            // there, so show the last one.
                            self.start_tail();
                            continue;
                        } else {
                            self.awaiting = false;
                        }
                        break;
                    }
                    Pull::Failed => {
                        self.video_failed();
                        break;
                    }
                }
            }
            let Some(frame) = self.next.as_ref() else {
                break;
            };
            if !playing && self.awaiting {
                // Paused: the first frame from the position is its picture.
                shown = self.next.take();
                self.awaiting = false;
                break;
            }
            if !vp::due(frame.pts, position) {
                break;
            }
            shown = self.next.take();
            self.awaiting = false;
        }
        if shown.is_some() {
            self.shown_any = true;
            self.ever_shown = true;
        }
        if self.seek_hold.is_some() && (self.next.is_some() || shown.is_some() || !self.awaiting) {
            self.release_hold(now);
        }
        if playing {
            let played = self.played();
            let open_ended = self.transport.duration() <= 0.0
                && self.video_done
                && self.next.is_none()
                && !self.sounding;
            if self.transport.at_end(now, played) || open_ended {
                self.transport.end();
                self.stop_audio();
            }
        }
        shown
    }

    /// The monotonic clock takes over from the sound where it stood. A
    /// seek still awaiting its picture holds there, never back at its
    /// target: the sound had already moved the clock on.
    fn lose_audio(&mut self, now: f64, played: f64) {
        self.transport.audio_lost(now, played);
        if self.seek_hold.is_some() {
            self.seek_hold = Some(self.transport.position(now, played));
        }
    }

    /// Hands the master to the monotonic clock when the sound drained,
    /// failed, or plays nothing for [`AUDIO_START_GRACE`] (never started,
    /// or starved); sound that flows again restarts where the clock stands
    /// and takes the master back. Only a failed device is final.
    fn check_audio(&mut self, now: f64) {
        let Some(output) = self.output.as_ref().filter(|_| self.sounding) else {
            return;
        };
        let (played, progress) = (output.played(), output.progress());
        // Judged by frames handed over, never by `played`, which a change
        // in the device's latency moves.
        let flowed = progress > self.last_progress;
        if flowed {
            self.last_progress = progress;
            self.progress_at = now;
        }
        match output.state() {
            OutputState::Failed(_) => {
                self.lose_audio(now, played);
                self.stop_audio();
                self.audio_failed = true;
            }
            OutputState::SoundFailed => {
                self.lose_audio(now, played);
                self.stop_audio();
                self.sound_failed = true;
            }
            OutputState::Drained => {
                self.lose_audio(now, played);
                self.stop_audio();
            }
            _ if self.starved => {
                if flowed {
                    // In step again: the sound restarts at the clock.
                    self.transport.pause(now, played);
                    self.start_audio();
                    self.transport.play(now, self.sounding);
                }
            }
            // Nothing heard for as long (not started, or starving): the
            // picture must not freeze with it.
            _ => {
                if now - self.progress_at >= AUDIO_START_GRACE {
                    self.lose_audio(now, played);
                    self.starved = true;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{FakeDecoder, FakeMedia, FakeSink, ManualClock, FAKE_GOP};
    use super::*;
    use crate::domain::video_player::VideoStream;
    use std::sync::atomic::AtomicBool;

    fn probe(duration: f64, audio: bool) -> Probe {
        Probe {
            duration,
            video: Some(VideoStream {
                width: 320,
                height: 180,
                fps: 10.0,
            }),
            audio,
        }
    }

    struct Rig {
        clock: ManualClock,
        decoder: Arc<FakeDecoder>,
        sink: Arc<FakeSink>,
    }

    impl Rig {
        fn new() -> Self {
            let clock = ManualClock::default();
            Self {
                decoder: Arc::new(FakeDecoder::default()),
                sink: Arc::new(FakeSink::new(clock.clone())),
                clock,
            }
        }

        fn playback(&self, duration: f64, audio: bool) -> Playback {
            self.playback_of(FakeMedia::colors(probe(duration, audio)))
        }

        fn playback_of(&self, media: FakeMedia) -> Playback {
            let probe = media.probe.clone().unwrap();
            self.decoder.add("v.webm", media);
            let ports = Ports {
                decoder: self.decoder.clone(),
                audio: self.sink.clone(),
                clock: Arc::new(self.clock.clone()),
            };
            Playback::new(PathBuf::from("/x/v.webm"), probe, ports, (32, 18), 1.0)
        }
    }

    #[test]
    fn a_paused_player_shows_its_first_frame_and_holds() {
        let rig = Rig::new();
        let mut p = rig.playback(6.0, false);
        assert!(p.frame_wait().is_some(), "awaits its first frame");
        let first = p.tick().expect("the first frame");
        assert_eq!(first.pts, 0.0);
        assert!(
            !p.wants_ticks() && p.frame_wait().is_none(),
            "paused and shown: nothing to wait for"
        );
        rig.clock.advance(2.0);
        assert_eq!(p.tick(), None, "paused holds the picture");
        assert_eq!(p.position(), 0.0);
        assert_eq!(rig.decoder.live_video(), 1, "one held stream");
    }

    #[test]
    fn playback_shows_due_frames_and_drops_late_ones_on_the_monotonic_clock() {
        let rig = Rig::new();
        let mut p = rig.playback(6.0, false);
        p.tick();
        p.play();
        rig.clock.advance(0.05);
        assert_eq!(p.tick(), None, "the 0.1s frame is not due yet");
        rig.clock.advance(0.05);
        assert_eq!(p.tick().map(|f| f.pts), Some(0.1));
        // A stall: the frames in between are dropped, the newest due shown.
        rig.clock.advance(1.0);
        let shown = p.tick().unwrap();
        assert!((shown.pts - 1.1).abs() < 1e-9, "{shown:?}");
        assert_eq!(rig.decoder.live_audio(), 0, "silent: no audio stream");
    }

    #[test]
    fn the_audio_clock_is_the_master_and_a_stalled_device_holds_the_picture() {
        let rig = Rig::new();
        let mut p = rig.playback(6.0, true);
        p.tick();
        rig.sink.stall(true);
        p.play();
        assert_eq!(rig.decoder.audio_starts(), vec![0.0]);
        rig.clock.advance(1.0);
        assert_eq!(p.tick(), None, "no sound played: video waits for it");
        assert_eq!(p.position(), 0.0);
        rig.sink.stall(false);
        rig.clock.advance(0.5);
        assert!((p.position() - 0.5).abs() < 1e-6);
        assert_eq!(p.tick().map(|f| f.pts), Some(0.5));
    }

    #[test]
    fn pause_kills_the_audio_child_and_resume_restarts_it_where_it_stands() {
        let rig = Rig::new();
        let mut p = rig.playback(6.0, true);
        p.tick();
        p.play();
        rig.clock.advance(1.5);
        p.tick();
        p.pause();
        assert_eq!(rig.decoder.live_audio(), 0, "paused: its child is gone");
        assert!((p.position() - 1.5).abs() < 1e-6);
        rig.clock.advance(10.0);
        assert!((p.position() - 1.5).abs() < 1e-6, "paused holds");
        p.play();
        assert_eq!(rig.decoder.live_audio(), 1);
        let starts = rig.decoder.audio_starts();
        assert!((starts[1] - 1.5).abs() < 1e-6, "{starts:?}");
    }

    #[test]
    fn a_seek_restarts_both_streams_and_shows_the_new_picture_paused() {
        let rig = Rig::new();
        let mut p = rig.playback(6.0, true);
        p.tick();
        p.seek(4.0);
        assert!(p.frame_wait().is_some());
        let frame = p.tick().unwrap();
        assert!((frame.pts - 4.0).abs() < 1e-9);
        assert_eq!(frame.rgba_at(0, 0), Some([0, 0, 255, 255]), "blue from 4s");
        assert_eq!(rig.decoder.video_starts(), vec![0.0, 4.0]);
        assert_eq!(rig.decoder.live_video(), 1, "the old stream was killed");
        // Playing, a seek restarts the audio at the new time too.
        p.play();
        p.seek(1.0);
        assert_eq!(rig.decoder.live_audio(), 1);
        assert_eq!(rig.decoder.audio_starts().last().copied(), Some(1.0));
        assert!(p.is_playing());
    }

    #[test]
    fn playback_ends_at_the_end_and_play_starts_over() {
        let rig = Rig::new();
        let mut p = rig.playback(1.0, true);
        p.tick();
        p.play();
        // The fake's sound drains at 1s: the monotonic clock carries on.
        for _ in 0..30 {
            rig.clock.advance(0.1);
            p.tick();
        }
        assert!(!p.is_playing(), "ended");
        assert!(!p.audio_failed(), "drained is not a failure");
        assert_eq!(p.position(), 1.0);
        p.play();
        assert!(p.is_playing());
        assert!(p.position() < 0.01, "starts over");
    }

    #[test]
    fn a_failed_device_falls_back_to_the_monotonic_clock() {
        let rig = Rig::new();
        rig.sink.fail(true);
        let mut p = rig.playback(6.0, true);
        p.tick();
        p.play();
        rig.clock.advance(1.0);
        p.tick();
        assert!(p.audio_failed());
        assert!(!p.audio_open());
        rig.clock.advance(1.0);
        assert!(
            (p.position() - 1.0).abs() < 1e-6,
            "monotonic from the failure"
        );
        // A later resume does not try the dead device again.
        p.pause();
        p.play();
        assert!(!p.audio_open());
    }

    #[test]
    fn sound_that_never_starts_is_given_up_after_a_grace() {
        let rig = Rig::new();
        rig.sink.stall(true);
        let mut p = rig.playback(6.0, true);
        p.tick();
        p.play();
        rig.clock.advance(AUDIO_START_GRACE + 0.1);
        p.tick();
        assert!(p.audio_unavailable() && !p.audio_failed());
        assert!(!p.audio_starting(), "not \"Preparing\" once given up");
        rig.clock.advance(1.0);
        assert!((p.position() - 1.0).abs() < 1e-6);
        // It starts late after all: it restarts at the clock and leads.
        rig.sink.stall(false);
        rig.clock.advance(0.1);
        p.tick();
        let starts = rig.decoder.audio_starts();
        assert_eq!(starts.len(), 2, "{starts:?}");
        assert!((starts[1] - 1.1).abs() < 1e-6, "{starts:?}");
        assert!(!p.audio_unavailable());
    }

    /// Sound that starves, flows, and then restarts too slowly falls back
    /// again, never for good: once it flows it leads again.
    #[test]
    fn oscillating_starvation_keeps_sound_recoverable() {
        let rig = Rig::new();
        let mut p = rig.playback(60.0, true);
        p.tick();
        p.play();
        rig.clock.advance(1.0);
        p.tick();
        for round in 0..3 {
            rig.sink.stall(true);
            rig.clock.advance(AUDIO_START_GRACE + 0.1);
            p.tick();
            assert!(p.audio_unavailable(), "{round}: falls back");
            // A moment of sound: the restart at the clock...
            rig.sink.stall(false);
            rig.clock.advance(0.05);
            p.tick();
            // ...that then cannot start within the grace.
            rig.sink.stall(true);
            rig.clock.advance(AUDIO_START_GRACE + 0.1);
            p.tick();
            assert!(p.audio_unavailable() && !p.audio_failed(), "{round}");
            rig.sink.stall(false);
            rig.clock.advance(0.05);
            p.tick();
        }
        rig.clock.advance(0.5);
        p.tick();
        let at = p.position();
        rig.clock.advance(0.5);
        p.tick();
        assert!(!p.audio_unavailable(), "sound again");
        assert!((p.position() - at - 0.5).abs() < 1e-6, "and it leads");
        assert!(p.audio_open());
    }

    /// Sound that fails to decode falls back for that sound only: the
    /// next play tries again (only a failed device is final).
    #[test]
    fn a_failed_sound_is_tried_again_at_the_next_play() {
        let rig = Rig::new();
        let mut p = rig.playback_of(FakeMedia::colors(probe(6.0, true)).failing_audio());
        p.tick();
        p.play();
        rig.clock.advance(0.1);
        p.tick();
        assert!(p.audio_unavailable() && !p.audio_failed());
        assert!(!p.audio_open());
        p.pause();
        p.play();
        assert_eq!(rig.decoder.audio_starts().len(), 2, "tried again");
        assert!(p.audio_open());
    }

    /// A device whose latency changes while nothing plays has not
    /// recovered: flow is judged by frames handed over.
    #[test]
    fn latency_changes_are_not_sound() {
        let rig = Rig::new();
        let mut p = rig.playback(6.0, true);
        p.tick();
        p.play();
        rig.clock.advance(1.0);
        p.tick();
        rig.sink.stall(true);
        rig.sink.drift(true);
        for _ in 0..40 {
            rig.clock.advance(0.1);
            p.tick();
        }
        assert!(p.audio_unavailable(), "starved despite the drift");
        assert_eq!(rig.decoder.audio_starts().len(), 1, "no restart");
    }

    #[test]
    fn a_stream_that_fails_before_a_frame_fails_the_file() {
        let rig = Rig::new();
        rig.decoder.add(
            "v.webm",
            FakeMedia::colors(probe(6.0, false)).failing_decode(),
        );
        let ports = Ports {
            decoder: rig.decoder.clone(),
            audio: rig.sink.clone(),
            clock: Arc::new(rig.clock.clone()),
        };
        let mut p = Playback::new("/x/v.webm".into(), probe(6.0, false), ports, (32, 18), 1.0);
        assert_eq!(p.tick(), None);
        assert!(p.failed());
        assert!(!p.wants_ticks() && p.frame_wait().is_none());
        p.play();
        assert!(!p.is_playing());
    }

    #[test]
    fn a_new_size_restarts_the_video_where_it_stands_and_dropping_kills_all() {
        let rig = Rig::new();
        let mut p = rig.playback(6.0, true);
        p.tick();
        p.seek(2.0);
        p.tick();
        p.resize((33, 19));
        assert_eq!(
            rig.decoder.video_starts().len(),
            2,
            "a small change keeps it"
        );
        p.resize((320, 180));
        let last = *rig.decoder.video_requests().last().unwrap();
        assert_eq!((last.start, last.width, last.height), (2.0, 320, 180));
        assert_eq!(p.tick().unwrap().width, 320);
        p.play();
        assert_eq!((rig.decoder.live_video(), rig.decoder.live_audio()), (1, 1));
        drop(p);
        assert_eq!((rig.decoder.live_video(), rig.decoder.live_audio()), (0, 0));
    }

    /// End, a seek to the far right or Right near the end decode from at
    /// or past the last frame, where there is none: the last frame shows,
    /// paused at the end, and the file stays playable.
    #[test]
    fn the_end_shows_the_last_frame_and_never_fails() {
        let rig = Rig::new();
        let mut p = rig.playback(6.0, false);
        p.tick();
        for at in [6.0, 5.95] {
            p.seek(at);
            let frame = (0..10)
                .find_map(|_| p.tick())
                .expect("a picture at the end");
            assert!((frame.pts - 5.9).abs() < 0.11, "{at}: {frame:?}");
            assert_eq!(frame.rgba_at(0, 0), Some([0, 0, 255, 255]));
            assert!(!p.failed(), "{at}");
            assert!(p.frame_wait().is_none(), "{at}: shown and paused");
            assert_eq!(p.position(), at);
        }
        assert_eq!(rig.decoder.live_video(), 0, "the search ended");
    }

    /// Playback that ended, then a new size (a fullscreen switch): the
    /// last frame again, at the new size.
    #[test]
    fn a_new_size_after_the_end_shows_the_last_frame() {
        let rig = Rig::new();
        let mut p = rig.playback(1.0, false);
        p.tick();
        p.play();
        for _ in 0..15 {
            rig.clock.advance(0.1);
            p.tick();
        }
        assert!(!p.is_playing(), "ended");
        p.resize((320, 180));
        let frame = (0..10).find_map(|_| p.tick()).expect("the last frame");
        assert_eq!((frame.width, frame.height), (320, 180));
        assert!((frame.pts - 0.9).abs() < 1e-9, "{frame:?}");
        assert!(!p.failed());
    }

    /// The same against real ffmpeg, which writes no frame past the last
    /// and exits cleanly.
    #[test]
    fn real_ffmpeg_shows_the_last_frame_at_the_end() {
        let Some(binary) = explorer_platform::thumbnails::ffmpeg_path() else {
            eprintln!("skipped: no ffmpeg on this host");
            return;
        };
        const FIXTURE: &[u8] =
            include_bytes!("../../../../../src/lib/api/fixtures/video-preview.webm");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v.webm");
        std::fs::write(&path, FIXTURE).unwrap();
        let decoder = Arc::new(ffmpeg::Ffmpeg::at(binary));
        let probe = decoder.probe(&path, &AtomicBool::new(false)).unwrap();
        let clock = ManualClock::default();
        let ports = Ports {
            decoder,
            audio: Arc::new(FakeSink::new(clock.clone())),
            clock: Arc::new(clock.clone()),
        };
        let mut p = Playback::new(path, probe, ports, (32, 18), 1.0);
        let picture = |p: &mut Playback| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
            loop {
                if let Some(frame) = p.tick() {
                    return frame;
                }
                assert!(!p.failed(), "marked unplayable");
                assert!(std::time::Instant::now() < deadline, "no picture");
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        assert!(picture(&mut p).pts < 0.01);
        for at in [6.0, 5.95] {
            p.seek(at);
            let frame = picture(&mut p);
            assert!(frame.pts > 5.0, "{at}: {frame:?}");
            assert!(frame.rgba_at(16, 9).unwrap()[2] > 220, "{at}: blue");
        }
        // Played to the end, then a new size.
        p.seek(5.5);
        picture(&mut p);
        p.play();
        clock.advance(1.0);
        p.tick();
        assert!(!p.is_playing(), "ended");
        p.resize((64, 36));
        let frame = picture(&mut p);
        assert_eq!((frame.width, frame.height), (64, 36));
        assert!(!p.failed());
    }

    /// Real ffmpeg on a checked-in fixture, its sound on a fake device:
    /// `None` without ffmpeg on this host.
    fn real_playback(
        fixture: &[u8],
        name: &str,
        clock: &ManualClock,
    ) -> Option<(Playback, tempfile::TempDir)> {
        let Some(binary) = explorer_platform::thumbnails::ffmpeg_path() else {
            eprintln!("skipped: no ffmpeg on this host");
            return None;
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(name);
        std::fs::write(&path, fixture).unwrap();
        let decoder = Arc::new(ffmpeg::Ffmpeg::at(binary));
        let probe = decoder.probe(&path, &AtomicBool::new(false)).unwrap();
        let ports = Ports {
            decoder,
            audio: Arc::new(FakeSink::new(clock.clone())),
            clock: Arc::new(clock.clone()),
        };
        Some((Playback::new(path, probe, ports, (32, 18), 1.0), dir))
    }

    /// Ticks until a picture shows, in real time (ffmpeg decodes it).
    fn real_picture(p: &mut Playback) -> Frame {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        loop {
            if let Some(frame) = p.tick() {
                return frame;
            }
            assert!(!p.failed(), "marked unplayable");
            assert!(std::time::Instant::now() < deadline, "no picture");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// A WebM cut in half: its header says 6 s, its frames end at 2.8 s.
    /// A seek past them shows the last one there is.
    #[test]
    fn real_ffmpeg_shows_a_truncated_files_last_frame() {
        let clock = ManualClock::default();
        let Some((mut p, _dir)) = real_playback(
            include_bytes!("../../tests/fixtures/truncated.webm"),
            "truncated.webm",
            &clock,
        ) else {
            return;
        };
        assert_eq!(p.duration(), 6.0);
        real_picture(&mut p);
        for at in [4.5, 6.0] {
            p.seek(at);
            let frame = real_picture(&mut p);
            assert!(frame.pts > 2.0 && frame.pts < 3.0, "{at}: {frame:?}");
            assert_eq!(p.position(), at);
        }
    }

    /// A half-hour file cut in half, made here by ffmpeg (a keyframe every
    /// five seconds): End shows the last frame there is within seconds,
    /// decoding about one group of pictures, never the stretch between.
    #[test]
    fn real_ffmpeg_finds_a_long_cut_files_last_frame_quickly() {
        let Some(binary) = explorer_platform::thumbnails::ffmpeg_path() else {
            eprintln!("skipped: no ffmpeg on this host");
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("long.mkv");
        let made = std::process::Command::new(&binary)
            .args(["-v", "error", "-nostdin", "-f", "lavfi", "-i"])
            .arg("testsrc=size=64x36:rate=5:duration=1800")
            .args(["-c:v", "mpeg4", "-g", "25", "-q:v", "20"])
            .arg(&path)
            .status()
            .is_ok_and(|s| s.success());
        if !made {
            eprintln!("skipped: this ffmpeg cannot make the file");
            return;
        }
        let bytes = std::fs::read(&path).unwrap();
        std::fs::write(&path, &bytes[..bytes.len() / 2]).unwrap();
        let decoder = Arc::new(ffmpeg::Ffmpeg::at(binary));
        let probe = decoder.probe(&path, &AtomicBool::new(false)).unwrap();
        assert!(probe.duration > 1700.0, "the header keeps its claim");
        let (frame, decoded, took) = time_the_end(decoder, &path, probe);
        assert!(frame.pts > 700.0 && frame.pts < 1000.0, "{frame:?}");
        assert!(decoded <= 60, "{decoded} frames decoded");
        assert!(took < std::time::Duration::from_secs(15), "{took:?}");
    }

    /// End on a real file named by `EXPLORER_GPUI_CUT_VIDEO` (a long video
    /// truncated by hand), timed: skipped without it.
    #[test]
    fn real_ffmpeg_finds_a_named_cut_files_last_frame_quickly() {
        let (Some(binary), Some(path)) = (
            explorer_platform::thumbnails::ffmpeg_path(),
            std::env::var_os("EXPLORER_GPUI_CUT_VIDEO").map(PathBuf::from),
        ) else {
            return;
        };
        let decoder = Arc::new(ffmpeg::Ffmpeg::at(binary));
        let probe = decoder.probe(&path, &AtomicBool::new(false)).unwrap();
        let (frame, decoded, took) = time_the_end(decoder, &path, probe);
        eprintln!(
            "the last frame at {:.2}s: {decoded} frames in {took:?}",
            frame.pts
        );
        assert!(took < std::time::Duration::from_secs(10), "{took:?}");
    }

    /// Opens `path`, presses End and waits for the picture: the frame, the
    /// frames decoded for it and the time it took.
    fn time_the_end(
        decoder: Arc<ffmpeg::Ffmpeg>,
        path: &Path,
        probe: Probe,
    ) -> (Frame, u64, std::time::Duration) {
        let clock = ManualClock::default();
        let ports = Ports {
            decoder: decoder.clone(),
            audio: Arc::new(FakeSink::new(clock.clone())),
            clock: Arc::new(clock.clone()),
        };
        let mut p = Playback::new(path.to_path_buf(), probe, ports, (320, 180), 1.0);
        real_picture(&mut p);
        let (before, started) = (decoder.frames_decoded(), std::time::Instant::now());
        p.seek(p.duration());
        let frame = real_picture(&mut p);
        (frame, decoder.frames_decoded() - before, started.elapsed())
    }

    /// Ticks (in real time, the fake device in step) until `until` holds.
    fn real_ticks(p: &mut Playback, clock: &ManualClock, until: impl Fn(&Playback) -> bool) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !until(p) {
            assert!(std::time::Instant::now() < deadline, "never happened");
            std::thread::sleep(std::time::Duration::from_millis(10));
            clock.advance(0.01);
            p.tick();
        }
    }

    /// Sound shorter than the picture (6 s of video, 3 s of audio): a
    /// seek past the sound's end while playing drains it, not fails it,
    /// so Home and Play have sound again.
    #[test]
    fn a_seek_past_shorter_sound_keeps_the_sound() {
        let clock = ManualClock::default();
        let Some((mut p, _dir)) = real_playback(
            include_bytes!("../../tests/fixtures/short-audio.mkv"),
            "short.mkv",
            &clock,
        ) else {
            return;
        };
        real_picture(&mut p);
        p.play();
        real_ticks(&mut p, &clock, |p| p.position() > 0.2);
        p.seek(4.0);
        real_ticks(&mut p, &clock, |p| !p.audio_open());
        assert!(!p.audio_failed(), "drained, not failed");
        p.pause();
        p.seek(0.0);
        p.play();
        assert!(p.audio_open(), "the sound starts again");
        let from = p.position();
        real_ticks(&mut p, &clock, |p| p.position() > from + 0.2);
        assert!(p.audio_open() && !p.audio_failed(), "and plays");
    }

    /// A decode that never gives a first frame (a stalled mount) stops
    /// ticking at the deadline and marks the file unplayable.
    #[test]
    fn a_decode_that_never_yields_fails_at_the_deadline() {
        let rig = Rig::new();
        rig.decoder.hold_frames(true);
        let mut p = rig.playback(6.0, false);
        assert_eq!(p.tick(), None);
        rig.clock.advance(FIRST_FRAME_DEADLINE - 0.1);
        assert_eq!(p.tick(), None);
        let within = p.frame_wait().expect("still waiting").1;
        assert!(!p.failed());
        assert!(
            within.is_some_and(|w| (w - 0.1).abs() < 1e-6),
            "a paused player wakes for the deadline: {within:?}"
        );
        rig.clock.advance(0.2);
        p.tick();
        assert!(p.failed());
        assert!(p.frame_wait().is_none(), "nothing more to wait for");
        assert_eq!(rig.decoder.live_video(), 0, "its child is killed");
    }

    /// Sound that starves while playing (a wedged decoder, a device that
    /// stopped taking it) hands the clock back after the grace, so the
    /// picture never freezes with it; once it flows again it restarts
    /// where the clock stands and is the master again.
    #[test]
    fn sound_that_starves_while_playing_hands_back_the_clock() {
        let rig = Rig::new();
        let mut p = rig.playback(6.0, true);
        p.tick();
        p.play();
        rig.clock.advance(1.0);
        p.tick();
        assert!((p.position() - 1.0).abs() < 1e-6);
        rig.sink.stall(true);
        rig.clock.advance(AUDIO_START_GRACE - 0.5);
        p.tick();
        assert!((p.position() - 1.0).abs() < 1e-6, "a short stall holds");
        rig.clock.advance(0.6);
        p.tick();
        rig.clock.advance(1.0);
        p.tick();
        assert!(
            (p.position() - 2.0).abs() < 1e-6,
            "monotonic from where the sound stopped: {}",
            p.position()
        );
        assert!(!p.audio_failed(), "a stall is not a failure");
        rig.sink.stall(false);
        rig.clock.advance(0.1);
        p.tick();
        let starts = rig.decoder.audio_starts();
        assert_eq!(starts.len(), 2, "{starts:?}");
        assert!(
            (starts[1] - 2.1).abs() < 1e-6,
            "restarts at the clock: {starts:?}"
        );
        assert!(p.audio_open() && !p.audio_failed());
        rig.clock.advance(0.5);
        p.tick();
        assert!(
            (p.position() - 2.6).abs() < 1e-6,
            "the sound is the clock again: {}",
            p.position()
        );
        rig.sink.stall(true);
        rig.clock.advance(1.0);
        p.tick();
        assert!(
            (p.position() - 2.6).abs() < 1e-6,
            "its stalls hold the picture again: {}",
            p.position()
        );
    }

    /// A device that fails while sound is starved is gone for good.
    #[test]
    fn a_device_that_fails_while_starved_stays_failed() {
        let rig = Rig::new();
        let mut p = rig.playback(6.0, true);
        p.tick();
        p.play();
        rig.clock.advance(1.0);
        p.tick();
        rig.sink.stall(true);
        rig.clock.advance(AUDIO_START_GRACE + 0.1);
        p.tick();
        rig.sink.fail(true);
        rig.clock.advance(0.1);
        p.tick();
        assert!(p.audio_failed());
        rig.sink.fail(false);
        rig.sink.stall(false);
        p.pause();
        p.play();
        assert_eq!(rig.decoder.audio_starts(), vec![0.0], "no sound again");
    }

    fn is_ready(ready: &mut FrameReady) -> bool {
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        ready.as_mut().poll(&mut cx).is_ready()
    }

    /// Paused on a seek whose decode hangs: no ticks are wanted; the
    /// player waits for the stream (and wakes once to say it is loading),
    /// keeping its picture.
    #[test]
    fn a_paused_hung_seek_waits_for_its_frame_without_ticking() {
        let rig = Rig::new();
        let mut p = rig.playback(6.0, false);
        p.tick().expect("the first frame");
        rig.decoder.hold_frames(true);
        p.seek(3.0);
        assert_eq!(p.tick(), None);
        assert!(!p.wants_ticks(), "no ticks while paused and waiting");
        let (mut ready, within) = p.frame_wait().expect("it waits for the frame");
        assert!(!is_ready(&mut ready));
        assert_eq!(within, Some(LOADING_GRACE), "wakes once for the note");
        assert!(!p.loading());
        rig.clock.advance(LOADING_GRACE);
        assert!(p.loading(), "loading after the grace");
        let (mut ready, within) = p.frame_wait().unwrap();
        assert_eq!(within, None, "then only the frame wakes it");
        rig.clock.advance(60.0);
        assert_eq!(p.tick(), None);
        assert!(!p.failed());
        rig.decoder.hold_frames(false);
        assert!(is_ready(&mut ready), "the frame wakes it");
        let frame = p.tick().expect("the picture at the seek");
        assert!((frame.pts - 3.0).abs() < 1e-9);
        assert!(!p.loading() && p.frame_wait().is_none());
    }

    /// Playing without sound, a seek whose decode hangs holds the clock at
    /// its target until the first frame comes, then runs from there.
    #[test]
    fn a_hung_seek_while_playing_holds_the_clock() {
        let rig = Rig::new();
        let mut p = rig.playback(60.0, false);
        p.tick();
        p.play();
        rig.clock.advance(1.0);
        p.tick();
        rig.decoder.hold_frames(true);
        p.seek(30.0);
        for _ in 0..50 {
            rig.clock.advance(0.1);
            assert_eq!(p.tick(), None);
            assert_eq!(p.position(), 30.0, "the clock waits at the target");
        }
        rig.clock.advance(0.5);
        assert_eq!(p.position(), 30.0, "between ticks too");
        assert!(p.loading() && p.is_playing());
        rig.decoder.hold_frames(false);
        let frame = p.tick().expect("the seek's picture");
        assert!((frame.pts - 30.0).abs() < 1e-9);
        rig.clock.advance(1.0);
        p.tick();
        assert!((p.position() - 31.0).abs() < 1e-6, "{}", p.position());
        assert!(!p.loading());
        // Near the end, a long wait never runs the clock out.
        rig.decoder.hold_frames(true);
        p.seek(59.5);
        for _ in 0..20 {
            rig.clock.advance(0.5);
            p.tick();
        }
        assert!(p.is_playing(), "still waiting at 59.5, not ended");
        assert_eq!(p.position(), 59.5);
        rig.clock.advance(0.3);
        p.pause();
        assert_eq!(p.position(), 59.5, "paused where it waits");
    }

    /// A seek whose picture hangs while sound leads, then the sound lets
    /// go (starves, or its device fails): the clock carries on from where
    /// the sound had it, never back to the seek's target.
    #[test]
    fn a_held_seek_never_moves_the_clock_back_when_sound_lets_go() {
        for device_fails in [false, true] {
            let rig = Rig::new();
            let mut p = rig.playback(60.0, true);
            p.tick();
            p.play();
            rig.clock.advance(1.0);
            p.tick();
            rig.decoder.hold_frames(true);
            p.seek(10.0);
            let mut last = p.position();
            let mut step = |p: &mut Playback, why: &str| {
                rig.clock.advance(0.1);
                p.tick();
                let now = p.position();
                assert!(now >= last - 1e-9, "{device_fails} {why}: {last} -> {now}");
                last = now;
                now
            };
            let mut at = 0.0;
            for _ in 0..20 {
                at = step(&mut p, "sound leads");
            }
            assert!(at > 11.5, "the sound moved the clock: {at}");
            if device_fails {
                rig.sink.fail(true);
            } else {
                rig.sink.stall(true);
            }
            for _ in 0..50 {
                step(&mut p, "sound let go");
            }
            assert!(p.audio_unavailable());
            rig.sink.stall(false);
            for _ in 0..5 {
                step(&mut p, "sound back");
            }
            if !device_fails {
                let starts = rig.decoder.audio_starts();
                let restart = *starts.last().unwrap();
                assert!(restart > 11.5, "no replay from the target: {starts:?}");
            }
        }
    }

    /// After a picture, a slow seek or new size keeps it and waits: the
    /// first-frame deadline is the first open's only.
    #[test]
    fn a_slow_seek_after_a_picture_waits() {
        let rig = Rig::new();
        let mut p = rig.playback(6.0, false);
        p.tick().expect("the first frame");
        rig.decoder.hold_frames(true);
        p.seek(3.0);
        rig.clock.advance(FIRST_FRAME_DEADLINE + 1.0);
        assert_eq!(p.tick(), None);
        p.resize((320, 180));
        rig.clock.advance(FIRST_FRAME_DEADLINE + 1.0);
        assert_eq!(p.tick(), None);
        assert!(!p.failed() && p.frame_wait().is_some(), "still waiting");
        rig.decoder.hold_frames(false);
        let frame = p.tick().expect("the picture at the seek");
        assert!((frame.pts - 3.0).abs() < 1e-9, "{frame:?}");
    }

    /// A long file cut short (two hours claimed, one held): End finds the
    /// last frame in one search that decodes from the keyframe before it,
    /// never the stretch between.
    #[test]
    fn the_last_frame_of_a_long_cut_file_costs_a_bounded_decode() {
        let rig = Rig::new();
        let mut p = rig.playback_of(FakeMedia::colors(probe(7200.0, false)).truncated(3600.0));
        p.tick();
        let before = rig.decoder.frames_decoded();
        p.seek(7200.0);
        let frame = (0..3)
            .find_map(|_| p.tick())
            .expect("the last frame, at once");
        assert!((frame.pts - 3599.9).abs() < 1e-6, "{frame:?}");
        let decoded = rig.decoder.frames_decoded() - before;
        assert!(
            decoded <= (FAKE_GOP * 10.0) as u64 + 1,
            "{decoded} frames decoded"
        );
        assert_eq!(rig.decoder.tail_searches(), vec![7200.0], "one search");
    }

    /// A truncated file (its header promises more than its data holds):
    /// a seek past the data shows the last frame there is.
    #[test]
    fn a_seek_past_a_truncated_files_data_shows_its_last_frame() {
        let rig = Rig::new();
        let mut p = rig.playback_of(FakeMedia::colors(probe(30.0, false)).truncated(15.0));
        p.tick();
        for at in [21.0, 30.0, 15.5] {
            p.seek(at);
            let frame = (0..40)
                .find_map(|_| p.tick())
                .unwrap_or_else(|| panic!("{at}: a picture"));
            assert!((frame.pts - 14.9).abs() < 1e-6, "{at}: {frame:?}");
            assert!(!p.failed(), "{at}");
            assert_eq!(p.position(), at);
        }
        assert_eq!(rig.decoder.live_video(), 0, "the search ended");
    }

    /// Pause, seek and resume reuse the device the player opened: each
    /// starts new sound on it, none opens another.
    #[test]
    fn one_device_serves_every_seek_and_resume() {
        let rig = Rig::new();
        let mut p = rig.playback(6.0, true);
        p.tick();
        p.play();
        p.seek(2.0);
        p.pause();
        assert_eq!((rig.sink.open_now(), rig.sink.sounding()), (1, 0));
        p.play();
        assert_eq!(rig.decoder.audio_starts(), vec![0.0, 2.0, 2.0]);
        assert_eq!(rig.sink.opened(), 1);
        assert_eq!(rig.decoder.live_audio(), 1);
        drop(p);
        assert_eq!(rig.sink.open_now(), 0, "closed with the player");
    }

    #[test]
    fn gain_reaches_the_open_stream_and_the_next_one() {
        let rig = Rig::new();
        let mut p = rig.playback(6.0, true);
        p.play();
        p.set_gain(0.25);
        assert_eq!(rig.sink.gains(), vec![0.25]);
        p.pause();
        p.set_gain(0.0);
        p.play();
        assert_eq!(rig.sink.gains(), vec![0.0]);
    }
}
