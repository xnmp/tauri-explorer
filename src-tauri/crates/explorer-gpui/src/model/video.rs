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
//! resume starts the audio again where playback stands. Every child is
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
use std::sync::Arc;

use crate::domain::video_player::{self as vp, Probe, Transport};

pub mod ffmpeg;
pub mod speaker;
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
    /// What the file holds. Blocking: run it off the UI thread.
    fn probe(&self, path: &Path) -> Result<Probe, ProbeError>;
    fn video(&self, path: &Path, request: VideoRequest) -> Box<dyn FrameSource>;
    fn audio(&self, path: &Path, start: f64, format: PcmFormat) -> Box<dyn PcmSource>;
}

/// Starts the sound in the format the output asks for.
pub type SourceFactory = Box<dyn FnOnce(PcmFormat) -> Box<dyn PcmSource> + Send>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutputState {
    /// Opening the device or waiting for the first sound.
    Starting,
    Playing,
    /// Its source ended and everything was played.
    Drained,
    Failed(String),
}

/// A playing stream of sound. Dropping it stops it and its source.
pub trait AudioOutput: Send {
    /// Seconds of sound played since it opened: the master clock.
    fn played(&self) -> f64;
    fn state(&self) -> OutputState;
    /// 0 (muted) to 1.
    fn set_gain(&self, gain: f32);
}

/// Where sound is played.
pub trait AudioSink: Send + Sync {
    /// Opens a stream that plays what `source` makes, at `gain`. Never
    /// blocks: a device that cannot open reports `Failed`.
    fn open(&self, source: SourceFactory, gain: f32) -> Box<dyn AudioOutput>;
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
    fn probe(&self, _: &Path) -> Result<Probe, ProbeError> {
        Err(ProbeError::NoDecoder)
    }

    fn video(&self, _: &Path, _: VideoRequest) -> Box<dyn FrameSource> {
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
    fn open(&self, _: SourceFactory, _: f32) -> Box<dyn AudioOutput> {
        Box::new(Silent)
    }
}

struct Silent;

impl AudioOutput for Silent {
    fn played(&self) -> f64 {
        0.0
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
/// it up and runs on the monotonic clock ("Audio unavailable").
pub const AUDIO_START_GRACE: f64 = 3.0;

/// One file's playback: the transport clock, the video stream and its next
/// frame, the audio stream. Dropping it kills both children.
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
    audio: Option<Box<dyn AudioOutput>>,
    audio_opened_at: f64,
    /// The audio failed; playback runs on the monotonic clock.
    audio_failed: bool,
    gain: f32,
    /// The video stream failed before it showed anything.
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
            audio: None,
            audio_opened_at: 0.0,
            audio_failed: false,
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

    /// Whether the audio failed (or no device could play it).
    pub fn audio_failed(&self) -> bool {
        self.audio_failed
    }

    /// Whether an audio stream is open (playing, or starting).
    pub fn audio_open(&self) -> bool {
        self.audio.is_some()
    }

    /// An audio stream is open but has played nothing yet ("Preparing
    /// audio…").
    pub fn audio_starting(&self) -> bool {
        self.audio
            .as_ref()
            .is_some_and(|a| a.state() == OutputState::Starting)
    }

    /// The video stream failed before showing a frame: the file cannot be
    /// played.
    pub fn failed(&self) -> bool {
        self.failed
    }

    fn played(&self) -> f64 {
        self.audio.as_ref().map_or(0.0, |a| a.played())
    }

    pub fn position(&self) -> f64 {
        self.transport
            .position(self.ports.clock.now(), self.played())
    }

    /// Ticks are wanted while playing, or while a paused frame is awaited.
    pub fn wants_ticks(&self) -> bool {
        !self.failed && (self.transport.is_playing() || self.awaiting)
    }

    fn start_video(&mut self, at: f64) {
        // Dropping the old stream kills its child first.
        self.video = None;
        self.next = None;
        self.shown_any = false;
        let Some(stream) = self.probe.video.clone() else {
            self.video_done = true;
            self.awaiting = false;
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
    }

    fn start_audio(&mut self) {
        self.audio = None;
        if !self.probe.audio || self.audio_failed {
            return;
        }
        let (decoder, path, start) = (
            self.ports.decoder.clone(),
            self.path.clone(),
            self.transport.position(self.ports.clock.now(), 0.0),
        );
        let factory: SourceFactory = Box::new(move |format| decoder.audio(&path, start, format));
        self.audio = Some(self.ports.audio.open(factory, self.gain));
        self.audio_opened_at = self.ports.clock.now();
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
        }
        self.start_audio();
        self.transport.play(now, self.audio.is_some());
    }

    pub fn pause(&mut self) {
        if !self.transport.is_playing() {
            return;
        }
        self.transport.pause(self.ports.clock.now(), self.played());
        // Its child is killed; a resume starts a new one where it stands.
        self.audio = None;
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
        self.audio = None;
        self.transport.seek(time, now);
        let at = self.transport.position(now, 0.0);
        self.start_video(at);
        if playing {
            self.start_audio();
            self.transport.play(now, self.audio.is_some());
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
        if let Some(audio) = &self.audio {
            audio.set_gain(gain);
        }
    }

    /// Advances playback: the newest frame now due (later ones wait, earlier
    /// ones are dropped), if any.
    pub fn tick(&mut self) -> Option<Frame> {
        let now = self.ports.clock.now();
        self.check_audio(now);
        let playing = self.transport.is_playing();
        let position = self.position();
        let mut shown = None;
        loop {
            if self.next.is_none() {
                let Some(video) = self.video.as_mut() else {
                    break;
                };
                match video.pull() {
                    Pull::Ready(frame) => self.next = Some(frame),
                    Pull::Waiting => break,
                    Pull::Ended => {
                        self.video = None;
                        self.video_done = true;
                        self.awaiting = false;
                        break;
                    }
                    Pull::Failed => {
                        self.video = None;
                        self.video_done = true;
                        self.awaiting = false;
                        if !self.shown_any {
                            self.failed = true;
                            self.pause();
                        }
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
        }
        if playing {
            let played = self.played();
            let open_ended = self.transport.duration() <= 0.0
                && self.video_done
                && self.next.is_none()
                && self.audio.is_none();
            if self.transport.at_end(now, played) || open_ended {
                self.transport.end();
                self.audio = None;
            }
        }
        shown
    }

    /// Hands the master to the monotonic clock when the audio drained,
    /// failed or never started.
    fn check_audio(&mut self, now: f64) {
        let Some(audio) = &self.audio else {
            return;
        };
        let played = audio.played();
        let lost = match audio.state() {
            OutputState::Failed(_) => Some(true),
            OutputState::Drained => Some(false),
            OutputState::Starting if played <= 0.0 => {
                (now - self.audio_opened_at >= AUDIO_START_GRACE).then_some(true)
            }
            _ => None,
        };
        if let Some(failed) = lost {
            self.transport.audio_lost(now, played);
            self.audio = None;
            self.audio_failed |= failed;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{FakeDecoder, FakeMedia, FakeSink, ManualClock};
    use super::*;
    use crate::domain::video_player::VideoStream;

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
            self.decoder
                .add("v.webm", FakeMedia::colors(probe(duration, audio)));
            let ports = Ports {
                decoder: self.decoder.clone(),
                audio: self.sink.clone(),
                clock: Arc::new(self.clock.clone()),
            };
            Playback::new(
                PathBuf::from("/x/v.webm"),
                probe(duration, audio),
                ports,
                (32, 18),
                1.0,
            )
        }
    }

    #[test]
    fn a_paused_player_shows_its_first_frame_and_holds() {
        let rig = Rig::new();
        let mut p = rig.playback(6.0, false);
        assert!(p.wants_ticks());
        let first = p.tick().expect("the first frame");
        assert_eq!(first.pts, 0.0);
        assert!(!p.wants_ticks(), "paused and shown: no more ticks");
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
        assert!(p.wants_ticks());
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
        assert!(p.audio_failed());
        rig.clock.advance(1.0);
        assert!((p.position() - 1.0).abs() < 1e-6);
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
        assert!(!p.wants_ticks());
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
