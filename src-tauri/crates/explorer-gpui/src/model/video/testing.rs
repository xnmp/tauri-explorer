//! Fakes of the playback ports for tests: a scripted decoder that draws
//! solid frames and silent sound and counts its live streams, a sink that
//! "plays" sound against a manual clock and records its gain, and that
//! clock. Nothing here starts a process or opens a device.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use super::{
    AudioOutput, AudioSink, Decoder, Frame, FrameSource, MediaClock, OutputState, PcmFormat,
    PcmSource, ProbeError, Pull, SourceFactory, VideoRequest,
};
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
}

impl FakeMedia {
    pub fn colors(probe: Probe) -> Self {
        Self {
            probe: Ok(probe),
            color: fixture_color,
            fail_decode: false,
        }
    }

    pub fn error(error: ProbeError) -> Self {
        Self {
            probe: Err(error),
            color: fixture_color,
            fail_decode: false,
        }
    }

    pub fn failing_decode(mut self) -> Self {
        self.fail_decode = true;
        self
    }
}

#[derive(Default)]
struct Log {
    probes: Vec<String>,
    video: Vec<VideoRequest>,
    audio: Vec<f64>,
}

/// A scripted decoder. Unknown files probe as unsupported.
#[derive(Default)]
pub struct FakeDecoder {
    files: Mutex<HashMap<String, FakeMedia>>,
    log: Arc<Mutex<Log>>,
    live_video: Arc<AtomicUsize>,
    live_audio: Arc<AtomicUsize>,
    /// Frames wait until released (`hold_frames`).
    held: Arc<AtomicBool>,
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

    pub fn video_requests(&self) -> Vec<VideoRequest> {
        self.log.lock().unwrap().video.clone()
    }

    pub fn video_starts(&self) -> Vec<f64> {
        self.video_requests().iter().map(|r| r.start).collect()
    }

    pub fn audio_starts(&self) -> Vec<f64> {
        self.log.lock().unwrap().audio.clone()
    }

    /// While held, video streams have no frame ready (a slow decoder).
    pub fn hold_frames(&self, held: bool) {
        self.held.store(held, Ordering::SeqCst);
    }
}

impl Decoder for FakeDecoder {
    fn probe(&self, path: &Path) -> Result<Probe, ProbeError> {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string();
        self.log.lock().unwrap().probes.push(name);
        match self.media(path) {
            Some(media) => media.probe,
            None => Err(ProbeError::Unsupported),
        }
    }

    fn video(&self, path: &Path, request: VideoRequest) -> Box<dyn FrameSource> {
        self.log.lock().unwrap().video.push(request);
        self.live_video.fetch_add(1, Ordering::SeqCst);
        let media = self.media(path);
        Box::new(FakeFrames {
            duration: media
                .as_ref()
                .and_then(|m| m.probe.as_ref().ok())
                .map_or(0.0, |p| p.duration),
            fail: media.as_ref().is_none_or(|m| m.fail_decode),
            color: media.map_or(fixture_color, |m| m.color),
            request,
            index: 0,
            live: self.live_video.clone(),
            held: self.held.clone(),
        })
    }

    fn audio(&self, path: &Path, start: f64, format: PcmFormat) -> Box<dyn PcmSource> {
        self.log.lock().unwrap().audio.push(start);
        self.live_audio.fetch_add(1, Ordering::SeqCst);
        let duration = self
            .media(path)
            .and_then(|m| m.probe.ok())
            .map_or(0.0, |p| p.duration);
        let samples =
            ((duration - start).max(0.0) * format.rate as f64) as u64 * format.channels as u64;
        Box::new(FakePcm {
            remaining: samples,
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
    live: Arc<AtomicUsize>,
    held: Arc<AtomicBool>,
}

impl FrameSource for FakeFrames {
    fn pull(&mut self) -> Pull<Frame> {
        if self.fail {
            return Pull::Failed;
        }
        if self.held.load(Ordering::SeqCst) {
            return Pull::Waiting;
        }
        let pts = self.request.start + self.index as f64 / self.request.fps;
        if self.duration > 0.0 && pts >= self.duration - 1e-9 {
            return Pull::Ended;
        }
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
}

impl Drop for FakeFrames {
    fn drop(&mut self) {
        self.live.fetch_sub(1, Ordering::SeqCst);
    }
}

struct FakePcm {
    remaining: u64,
    live: Arc<AtomicUsize>,
}

impl PcmSource for FakePcm {
    fn read(&mut self, out: &mut [f32]) -> Pull<usize> {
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

/// What the test can see of one fake output.
struct OutputLog {
    gain: Mutex<f32>,
    open: AtomicBool,
}

/// A sink that plays sound in step with a [`ManualClock`]: each poll reads
/// as much sound as the clock moved (unless stalled), so its played time is
/// the master clock the engine sees.
pub struct FakeSink {
    clock: ManualClock,
    stalled: Arc<AtomicBool>,
    failing: Arc<AtomicBool>,
    outputs: Mutex<Vec<Arc<OutputLog>>>,
}

impl FakeSink {
    pub fn new(clock: ManualClock) -> Self {
        Self {
            clock,
            stalled: Arc::default(),
            failing: Arc::default(),
            outputs: Mutex::default(),
        }
    }

    /// A stalled device plays nothing (its clock stops).
    pub fn stall(&self, stalled: bool) {
        self.stalled.store(stalled, Ordering::SeqCst);
    }

    /// Outputs fail (no device).
    pub fn fail(&self, failing: bool) {
        self.failing.store(failing, Ordering::SeqCst);
    }

    /// The gain of each output open now.
    pub fn gains(&self) -> Vec<f32> {
        self.outputs
            .lock()
            .unwrap()
            .iter()
            .filter(|o| o.open.load(Ordering::SeqCst))
            .map(|o| *o.gain.lock().unwrap())
            .collect()
    }

    /// How many outputs were ever opened.
    pub fn opened(&self) -> usize {
        self.outputs.lock().unwrap().len()
    }

    /// How many are open now.
    pub fn open_now(&self) -> usize {
        self.gains().len()
    }
}

impl AudioSink for FakeSink {
    fn open(&self, source: SourceFactory, gain: f32) -> Box<dyn AudioOutput> {
        let log = Arc::new(OutputLog {
            gain: Mutex::new(gain),
            open: AtomicBool::new(true),
        });
        self.outputs.lock().unwrap().push(log.clone());
        Box::new(FakeOutput {
            state: Mutex::new(Playing {
                source: source(FAKE_FORMAT),
                last: self.clock.now(),
                played: 0.0,
                drained: false,
            }),
            clock: self.clock.clone(),
            stalled: self.stalled.clone(),
            failing: self.failing.clone(),
            log,
        })
    }
}

struct Playing {
    source: Box<dyn PcmSource>,
    last: f64,
    played: f64,
    drained: bool,
}

struct FakeOutput {
    state: Mutex<Playing>,
    clock: ManualClock,
    stalled: Arc<AtomicBool>,
    failing: Arc<AtomicBool>,
    log: Arc<OutputLog>,
}

impl FakeOutput {
    fn update(&self) -> (f64, bool) {
        let mut s = self.state.lock().unwrap();
        let now = self.clock.now();
        let delta = (now - s.last).max(0.0);
        s.last = now;
        if !self.stalled.load(Ordering::SeqCst)
            && !self.failing.load(Ordering::SeqCst)
            && !s.drained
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
                    Pull::Ended | Pull::Failed => {
                        s.drained = true;
                        break;
                    }
                    Pull::Waiting => break,
                }
            }
        }
        (s.played, s.drained)
    }
}

impl AudioOutput for FakeOutput {
    fn played(&self) -> f64 {
        self.update().0
    }

    fn state(&self) -> OutputState {
        if self.failing.load(Ordering::SeqCst) {
            return OutputState::Failed("No device".into());
        }
        match self.update() {
            (_, true) => OutputState::Drained,
            (played, _) if played > 0.0 => OutputState::Playing,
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
    }
}
