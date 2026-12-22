//! Fakes of the playback ports for tests: a scripted decoder that draws
//! solid frames and silent sound and counts its live streams, a sink whose
//! devices "play" sound against a manual clock and record their gain, and
//! that clock. Nothing here starts a process or opens a device.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::{
    AudioOutput, AudioSink, Decoder, Frame, FrameReady, FrameSource, MediaClock, OutputState,
    PcmFormat, PcmSource, ProbeError, Pull, SourceFactory, VideoRequest,
};

/// Seconds between the fake files' keyframes: a search for the last frame
/// decodes from the last keyframe before it.
pub const FAKE_GOP: f64 = 2.0;

/// Frames held back (a slow decoder), and who waits for their release.
#[derive(Default)]
struct Hold {
    held: AtomicBool,
    waiting: Mutex<Vec<std::task::Waker>>,
}

impl Hold {
    fn is_held(&self) -> bool {
        self.held.load(Ordering::SeqCst)
    }

    fn set(&self, held: bool) {
        self.held.store(held, Ordering::SeqCst);
        if !held {
            for waker in self.waiting.lock().unwrap().drain(..) {
                waker.wake();
            }
        }
    }

    fn released(self: &Arc<Self>) -> FrameReady {
        let this = self.clone();
        Box::pin(std::future::poll_fn(move |cx| {
            if !this.is_held() {
                return std::task::Poll::Ready(());
            }
            this.waiting.lock().unwrap().push(cx.waker().clone());
            if this.is_held() {
                std::task::Poll::Pending
            } else {
                std::task::Poll::Ready(())
            }
        }))
    }
}
use crate::domain::video_player::Probe;

/// A clock the test moves.
#[derive(Clone, Default)]
pub struct ManualClock(Arc<Mutex<f64>>);

impl ManualClock {
    pub fn advance(&self, seconds: f64) {
        *self.0.lock().unwrap() += seconds;
    }
}

impl MediaClock for ManualClock {
    fn now(&self) -> f64 {
        *self.0.lock().unwrap()
    }
}

/// The fixture's colours (`src/lib/api/fixtures/video-preview.webm`): red
/// for the first three seconds, blue after.
pub fn fixture_color(pts: f64) -> [u8; 4] {
    if pts < 3.0 {
        [255, 0, 0, 255]
    } else {
        [0, 0, 255, 255]
    }
}

/// What the fake decoder knows about one file (matched by file name).
#[derive(Clone)]
pub struct FakeMedia {
    pub probe: Result<Probe, ProbeError>,
    pub color: fn(f64) -> [u8; 4],
    /// The video stream fails before its first frame (a codec ffmpeg
    /// lists but cannot decode).
    pub fail_decode: bool,
    /// The probe blocks until cancelled (ffmpeg on a stalled mount), at
    /// most five seconds.
    pub slow_probe: bool,
    /// Where the video data ends, before the probed duration (a truncated
    /// file).
    pub data_end: Option<f64>,
    /// Its sound fails to decode.
    pub fail_audio: bool,
}

impl FakeMedia {
    pub fn colors(probe: Probe) -> Self {
        Self {
            probe: Ok(probe),
            color: fixture_color,
            fail_decode: false,
            slow_probe: false,
            data_end: None,
            fail_audio: false,
        }
    }

    pub fn error(error: ProbeError) -> Self {
        Self {
            probe: Err(error),
            color: fixture_color,
            fail_decode: false,
            slow_probe: false,
            data_end: None,
            fail_audio: false,
        }
    }

    pub fn failing_decode(mut self) -> Self {
        self.fail_decode = true;
        self
    }

    pub fn slow_probe(mut self) -> Self {
        self.slow_probe = true;
        self
    }

    pub fn failing_audio(mut self) -> Self {
        self.fail_audio = true;
        self
    }

    pub fn truncated(mut self, data_end: f64) -> Self {
        self.data_end = Some(data_end);
        self
    }
}

#[derive(Default)]
struct Log {
    probes: Vec<String>,
    /// Probes that stopped because they were cancelled.
    cancelled_probes: usize,
    video: Vec<VideoRequest>,
    audio: Vec<f64>,
    /// Searches for the last frame, from where.
    tails: Vec<f64>,
}

/// A scripted decoder. Unknown files probe as unsupported.
#[derive(Default)]
pub struct FakeDecoder {
    files: Mutex<HashMap<String, FakeMedia>>,
    log: Arc<Mutex<Log>>,
    live_video: Arc<AtomicUsize>,
    live_audio: Arc<AtomicUsize>,
    /// Frames wait until released (`hold_frames`).
    held: Arc<Hold>,
    /// Every frame decoded, shown or not.
    decoded: Arc<AtomicU64>,
    /// Every pull of a video stream (a tick that asked for a frame).
    pulls: Arc<AtomicU64>,
}

impl FakeDecoder {
    pub fn add(&self, name: &str, media: FakeMedia) {
        self.files.lock().unwrap().insert(name.to_string(), media);
    }

    fn media(&self, path: &Path) -> Option<FakeMedia> {
        let name = path.file_name()?.to_str()?;
        self.files.lock().unwrap().get(name).cloned()
    }

    /// Streams open now.
    pub fn live_video(&self) -> usize {
        self.live_video.load(Ordering::SeqCst)
    }

    pub fn live_audio(&self) -> usize {
        self.live_audio.load(Ordering::SeqCst)
    }

    /// Files probed, by name, oldest first.
    pub fn probes(&self) -> Vec<String> {
        self.log.lock().unwrap().probes.clone()
    }

    /// Slow probes that stopped because they were cancelled.
    pub fn cancelled_probes(&self) -> usize {
        self.log.lock().unwrap().cancelled_probes
    }

    pub fn video_requests(&self) -> Vec<VideoRequest> {
        self.log.lock().unwrap().video.clone()
    }

    pub fn video_starts(&self) -> Vec<f64> {
        self.video_requests().iter().map(|r| r.start).collect()
    }

    pub fn audio_starts(&self) -> Vec<f64> {
        self.log.lock().unwrap().audio.clone()
    }

    /// Where each search for the last frame started.
    pub fn tail_searches(&self) -> Vec<f64> {
        self.log.lock().unwrap().tails.clone()
    }

    /// Pulls of video streams so far: how often the player looked.
    pub fn pulls(&self) -> u64 {
        self.pulls.load(Ordering::SeqCst)
    }

    /// Frames decoded so far, by streams and searches alike.
    pub fn frames_decoded(&self) -> u64 {
        self.decoded.load(Ordering::SeqCst)
    }

    /// While held, video streams have no frame ready (a slow decoder).
    pub fn hold_frames(&self, held: bool) {
        self.held.set(held);
    }

    fn frames(&self, path: &Path, request: VideoRequest, tail: bool) -> Box<dyn FrameSource> {
        self.live_video.fetch_add(1, Ordering::SeqCst);
        let media = self.media(path);
        Box::new(FakeFrames {
            duration: media.as_ref().map_or(0.0, |m| {
                m.data_end
                    .or_else(|| m.probe.as_ref().ok().map(|p| p.duration))
                    .unwrap_or(0.0)
            }),
            fail: media.as_ref().is_none_or(|m| m.fail_decode),
            color: media.map_or(fixture_color, |m| m.color),
            request,
            index: 0,
            tail,
            live: self.live_video.clone(),
            held: self.held.clone(),
            decoded: self.decoded.clone(),
            pulls: self.pulls.clone(),
        })
    }
}

impl Decoder for FakeDecoder {
    fn probe(&self, path: &Path, cancelled: &AtomicBool) -> Result<Probe, ProbeError> {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string();
        self.log.lock().unwrap().probes.push(name);
        let media = self.media(path);
        if media.as_ref().is_some_and(|m| m.slow_probe) {
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                if cancelled.load(Ordering::SeqCst) {
                    self.log.lock().unwrap().cancelled_probes += 1;
                    return Err(ProbeError::Cancelled);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        match media {
            Some(media) => media.probe,
            None => Err(ProbeError::Unsupported),
        }
    }

    fn video(&self, path: &Path, request: VideoRequest) -> Box<dyn FrameSource> {
        self.log.lock().unwrap().video.push(request);
        self.frames(path, request, false)
    }

    fn last_frame(&self, path: &Path, request: VideoRequest) -> Box<dyn FrameSource> {
        self.log.lock().unwrap().tails.push(request.start);
        self.frames(path, request, true)
    }

    fn audio(&self, path: &Path, start: f64, format: PcmFormat) -> Box<dyn PcmSource> {
        self.log.lock().unwrap().audio.push(start);
        self.live_audio.fetch_add(1, Ordering::SeqCst);
        let media = self.media(path);
        let fail = media.as_ref().is_some_and(|m| m.fail_audio);
        let duration = media.and_then(|m| m.probe.ok()).map_or(0.0, |p| p.duration);
        let samples =
            ((duration - start).max(0.0) * format.rate as f64) as u64 * format.channels as u64;
        Box::new(FakePcm {
            remaining: samples,
            fail,
            live: self.live_audio.clone(),
        })
    }
}

struct FakeFrames {
    duration: f64,
    fail: bool,
    color: fn(f64) -> [u8; 4],
    request: VideoRequest,
    index: u64,
    /// A search for the last frame: that frame alone, decoded from the
    /// keyframe before it.
    tail: bool,
    live: Arc<AtomicUsize>,
    held: Arc<Hold>,
    decoded: Arc<AtomicU64>,
    pulls: Arc<AtomicU64>,
}

impl FakeFrames {
    /// The last frame at or before `at`, on the stream's frame grid.
    fn last_at(&self, at: f64) -> f64 {
        let fps = self.request.fps;
        let end = if self.duration > 0.0 {
            at.min(self.duration - 1.0 / fps)
        } else {
            at
        };
        ((end * fps + 1e-6).floor() / fps).max(0.0)
    }
}

impl FrameSource for FakeFrames {
    fn pull(&mut self) -> Pull<Frame> {
        self.pulls.fetch_add(1, Ordering::SeqCst);
        if self.fail {
            return Pull::Failed;
        }
        if self.held.is_held() {
            return Pull::Waiting;
        }
        let fps = self.request.fps;
        let pts = if self.tail {
            if self.index > 0 {
                return Pull::Ended;
            }
            let last = self.last_at(self.request.start);
            let keyframe = (last / FAKE_GOP).floor() * FAKE_GOP;
            let span = ((last - keyframe) * fps).round() as u64;
            self.decoded.fetch_add(span, Ordering::SeqCst);
            last
        } else {
            let pts = self.request.start + self.index as f64 / fps;
            // The last frame starts a frame before the end, as ffmpeg's
            // do: a stream from past it has none.
            let last = self.duration - 1.0 / fps;
            if self.duration > 0.0 && pts > last + 1e-9 {
                return Pull::Ended;
            }
            pts
        };
        self.decoded.fetch_add(1, Ordering::SeqCst);
        self.index += 1;
        let [r, g, b, a] = (self.color)(pts);
        let (w, h) = (self.request.width, self.request.height);
        let bgra = [b, g, r, a].repeat((w * h) as usize);
        Pull::Ready(Frame {
            pts,
            width: w,
            height: h,
            bgra,
        })
    }

    fn ready(&self) -> FrameReady {
        self.ready_impl()
    }
}

impl FakeFrames {
    fn ready_impl(&self) -> FrameReady {
        if !self.fail && self.held.is_held() {
            self.held.released()
        } else {
            Box::pin(std::future::ready(()))
        }
    }
}

impl Drop for FakeFrames {
    fn drop(&mut self) {
        self.live.fetch_sub(1, Ordering::SeqCst);
    }
}

struct FakePcm {
    remaining: u64,
    fail: bool,
    live: Arc<AtomicUsize>,
}

impl PcmSource for FakePcm {
    fn read(&mut self, out: &mut [f32]) -> Pull<usize> {
        if self.fail {
            return Pull::Failed;
        }
        if self.remaining == 0 {
            return Pull::Ended;
        }
        let n = (out.len() as u64).min(self.remaining) as usize;
        out[..n].fill(0.0);
        self.remaining -= n as u64;
        Pull::Ready(n)
    }
}

impl Drop for FakePcm {
    fn drop(&mut self) {
        self.live.fetch_sub(1, Ordering::SeqCst);
    }
}

/// The format the fake sink asks for.
pub const FAKE_FORMAT: PcmFormat = PcmFormat {
    rate: 1000,
    channels: 2,
};

/// What the test can see of one fake device.
struct OutputLog {
    gain: Mutex<f32>,
    open: AtomicBool,
    sounding: AtomicBool,
}

/// A sink whose devices play sound in step with a [`ManualClock`]: each
/// poll reads as much sound as the clock moved (unless stalled), so the
/// played time is the master clock the engine sees.
pub struct FakeSink {
    clock: ManualClock,
    stalled: Arc<AtomicBool>,
    failing: Arc<AtomicBool>,
    drifting: Arc<AtomicBool>,
    outputs: Mutex<Vec<Arc<OutputLog>>>,
}

impl FakeSink {
    pub fn new(clock: ManualClock) -> Self {
        Self {
            clock,
            stalled: Arc::default(),
            failing: Arc::default(),
            drifting: Arc::default(),
            outputs: Mutex::default(),
        }
    }

    /// A stalled device plays nothing (its clock stops).
    pub fn stall(&self, stalled: bool) {
        self.stalled.store(stalled, Ordering::SeqCst);
    }

    /// The device's latency shrinks a little at every reading: the played
    /// time creeps up with no sound handed over.
    pub fn drift(&self, drifting: bool) {
        self.drifting.store(drifting, Ordering::SeqCst);
    }

    /// Devices fail (no device).
    pub fn fail(&self, failing: bool) {
        self.failing.store(failing, Ordering::SeqCst);
    }

    fn open_logs(&self) -> Vec<Arc<OutputLog>> {
        self.outputs
            .lock()
            .unwrap()
            .iter()
            .filter(|o| o.open.load(Ordering::SeqCst))
            .cloned()
            .collect()
    }

    /// The gain of each device open now.
    pub fn gains(&self) -> Vec<f32> {
        self.open_logs()
            .iter()
            .map(|o| *o.gain.lock().unwrap())
            .collect()
    }

    /// How many devices were ever opened.
    pub fn opened(&self) -> usize {
        self.outputs.lock().unwrap().len()
    }

    /// How many devices are open now.
    pub fn open_now(&self) -> usize {
        self.open_logs().len()
    }

    /// How many open devices play sound now.
    pub fn sounding(&self) -> usize {
        self.open_logs()
            .iter()
            .filter(|o| o.sounding.load(Ordering::SeqCst))
            .count()
    }
}

impl AudioSink for FakeSink {
    fn open(&self, gain: f32) -> Box<dyn AudioOutput> {
        let log = Arc::new(OutputLog {
            gain: Mutex::new(gain),
            open: AtomicBool::new(true),
            sounding: AtomicBool::new(false),
        });
        self.outputs.lock().unwrap().push(log.clone());
        Box::new(FakeOutput {
            sound: Mutex::new(None),
            clock: self.clock.clone(),
            stalled: self.stalled.clone(),
            failing: self.failing.clone(),
            drifting: self.drifting.clone(),
            drift: Mutex::new(0.0),
            log,
        })
    }
}

struct Playing {
    source: Box<dyn PcmSource>,
    last: f64,
    played: f64,
    /// The sound is over: `Some(true)` when its source failed.
    over: Option<bool>,
}

struct FakeOutput {
    sound: Mutex<Option<Playing>>,
    clock: ManualClock,
    stalled: Arc<AtomicBool>,
    failing: Arc<AtomicBool>,
    drifting: Arc<AtomicBool>,
    drift: Mutex<f64>,
    log: Arc<OutputLog>,
}

impl FakeOutput {
    /// Plays what the clock moved: the sound's played time, and whether it
    /// is over (failed); `None` while nothing plays.
    fn update(&self) -> Option<(f64, Option<bool>)> {
        let mut sound = self.sound.lock().unwrap();
        let s = sound.as_mut()?;
        let now = self.clock.now();
        let delta = (now - s.last).max(0.0);
        s.last = now;
        if !self.stalled.load(Ordering::SeqCst)
            && !self.failing.load(Ordering::SeqCst)
            && s.over.is_none()
        {
            let per_second = FAKE_FORMAT.rate as f64 * FAKE_FORMAT.channels as f64;
            let mut want = (delta * per_second).round() as usize;
            let mut buffer = [0f32; 256];
            while want > 0 {
                let n = want.min(buffer.len());
                match s.source.read(&mut buffer[..n]) {
                    Pull::Ready(got) => {
                        s.played += got as f64 / per_second;
                        want -= got.min(want);
                        if got == 0 {
                            break;
                        }
                    }
                    Pull::Ended => {
                        s.over = Some(false);
                        break;
                    }
                    Pull::Failed => {
                        s.over = Some(true);
                        break;
                    }
                    Pull::Waiting => break,
                }
            }
        }
        Some((s.played, s.over))
    }
}

impl AudioOutput for FakeOutput {
    fn start(&self, source: SourceFactory) {
        let playing = Playing {
            source: source(FAKE_FORMAT),
            last: self.clock.now(),
            played: 0.0,
            over: None,
        };
        // The last sound (and its source) goes.
        *self.sound.lock().unwrap() = Some(playing);
        self.log.sounding.store(true, Ordering::SeqCst);
    }

    fn stop(&self) {
        self.sound.lock().unwrap().take();
        self.log.sounding.store(false, Ordering::SeqCst);
    }

    fn played(&self) -> f64 {
        let mut drift = self.drift.lock().unwrap();
        if self.drifting.load(Ordering::SeqCst) {
            *drift += 1e-4;
        }
        self.update().map_or(0.0, |(played, _)| played + *drift)
    }

    fn progress(&self) -> u64 {
        // The fake plays in step with the clock: its frames are its time.
        self.update().map_or(0, |(played, _)| {
            (played * FAKE_FORMAT.rate as f64).round() as u64
        })
    }

    fn state(&self) -> OutputState {
        if self.failing.load(Ordering::SeqCst) {
            return OutputState::Failed("No device".into());
        }
        match self.update() {
            Some((_, Some(true))) => OutputState::SoundFailed,
            Some((_, Some(false))) => OutputState::Drained,
            Some((played, _)) if played > 0.0 => OutputState::Playing,
            _ => OutputState::Starting,
        }
    }

    fn set_gain(&self, gain: f32) {
        *self.log.gain.lock().unwrap() = gain;
    }
}

impl Drop for FakeOutput {
    fn drop(&mut self) {
        self.log.open.store(false, Ordering::SeqCst);
        self.log.sounding.store(false, Ordering::SeqCst);
    }
}
