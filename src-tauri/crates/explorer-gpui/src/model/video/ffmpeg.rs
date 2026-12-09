//! The real [`Decoder`]: `ffmpeg` children, found through the platform's
//! `thumbnails::ffmpeg_path` (the FFmpeg-path setting, PATH, then the
//! install locations, the Windows winget folders among them; C:a284dfade).
//!
//! - Probe: `ffmpeg -i FILE`, its description read from stderr
//!   (`domain::video_player::parse_probe`), killed at [`PROBE_DEADLINE`].
//! - Video: raw BGRA frames at the requested size and rate on stdout, read
//!   by a thread into a channel of [`VIDEO_RING`] frames. While the ring is
//!   full the thread stops reading and ffmpeg blocks on its pipe, so a
//!   paused or slow player holds a few frames, never the file (#970).
//! - Audio: `f32le` PCM in the output's format, read by a thread into a
//!   ring of [`AUDIO_RING_SECONDS`] of sound.
//!
//! Each child is started, read, killed and reaped by its reader thread; the
//! source's owner kills it through the same `Child` handle (never by
//! process id), and a source dropped before its child started stops it at
//! once. On Linux a child also dies with that reader thread
//! (`PR_SET_PDEATHSIG`); everywhere, a shell that dies closes the pipe, and
//! ffmpeg exits at its next write.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use super::{Decoder, Frame, FrameSource, PcmFormat, PcmSource, ProbeError, Pull, VideoRequest};
use crate::domain::video_player::{parse_probe, Probe};

/// How long a probe may take before its child is killed.
pub const PROBE_DEADLINE: Duration = Duration::from_secs(10);
/// The most stderr a probe reads.
const PROBE_TEXT_LIMIT: u64 = 256 * 1024;
/// Frames decoded ahead of the one on screen (in the channel; the reader
/// holds at most one more).
pub const VIDEO_RING: usize = 2;
/// Seconds of sound decoded ahead of the output.
pub const AUDIO_RING_SECONDS: f64 = 0.5;

/// ffmpeg as the decoder.
pub struct Ffmpeg {
    /// A fixed binary (tests); `None` asks the platform each time, so a
    /// changed FFmpeg-path setting applies to the next file.
    binary: Option<PathBuf>,
}

impl Ffmpeg {
    /// The binary the platform finds.
    pub fn platform() -> Self {
        Self { binary: None }
    }

    /// The binary at `path`.
    pub fn at(path: impl Into<PathBuf>) -> Self {
        Self {
            binary: Some(path.into()),
        }
    }

    fn binary(&self) -> Option<PathBuf> {
        self.binary
            .clone()
            .or_else(explorer_platform::thumbnails::ffmpeg_path)
    }
}

/// A command for `binary`: no console window, no stdin, and on Linux killed
/// with the thread that starts it.
fn command(binary: &Path) -> Command {
    use explorer_platform::process_ext::NoConsole as _;
    let mut command = Command::new(binary);
    command
        .args(["-hide_banner", "-nostdin"])
        .stdin(Stdio::null())
        .no_console();
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt as _;
        // SAFETY: async-signal-safe syscalls only, between fork and exec.
        unsafe {
            command.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0);
                Ok(())
            });
        }
    }
    command
}

/// Seconds as ffmpeg reads them.
fn seconds(t: f64) -> String {
    format!("{:.3}", if t.is_finite() { t.max(0.0) } else { 0.0 })
}

impl Decoder for Ffmpeg {
    fn probe(&self, path: &Path) -> Result<Probe, ProbeError> {
        if !std::fs::metadata(path).is_ok_and(|m| m.is_file()) {
            return Err(ProbeError::Unavailable);
        }
        let binary = self.binary().ok_or(ProbeError::NoDecoder)?;
        let mut child = command(&binary)
            .arg("-i")
            .arg(path)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|_| ProbeError::NoDecoder)?;
        let stderr = child.stderr.take();
        let (tx, rx) = mpsc::channel();
        let reader = std::thread::Builder::new()
            .name("video-probe".into())
            .spawn(move || {
                let mut text = String::new();
                if let Some(stderr) = stderr {
                    let _ = stderr.take(PROBE_TEXT_LIMIT).read_to_string(&mut text);
                }
                let _ = tx.send(text);
            });
        let deadline = Instant::now() + PROBE_DEADLINE;
        let text = loop {
            match rx.recv_timeout(Duration::from_millis(25)) {
                Ok(text) => break Some(text),
                Err(mpsc::RecvTimeoutError::Disconnected) => break None,
                Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() < deadline => {}
                Err(mpsc::RecvTimeoutError::Timeout) => break None,
            }
        };
        // Killed by its handle before it is reaped: never another process.
        let _ = child.kill();
        let _ = child.wait();
        if let Ok(reader) = reader {
            let _ = reader.join();
        }
        let probe = text.as_deref().and_then(parse_probe);
        match probe {
            Some(probe) if probe.video.is_some() || probe.audio => Ok(probe),
            _ if !std::fs::metadata(path).is_ok_and(|m| m.is_file()) => {
                Err(ProbeError::Unavailable)
            }
            _ => Err(ProbeError::Unsupported),
        }
    }

    fn video(&self, path: &Path, request: VideoRequest) -> Box<dyn FrameSource> {
        let (tx, rx) = mpsc::sync_channel(VIDEO_RING);
        let slot = Slot::new();
        let Some(binary) = self.binary() else {
            return Box::new(Frames {
                rx,
                slot,
                done: true,
            });
        };
        let mut cmd = command(&binary);
        cmd.args(["-loglevel", "error", "-ss", &seconds(request.start), "-i"])
            .arg(path)
            .args([
                "-map",
                "0:v:0",
                "-an",
                "-sn",
                "-dn",
                "-vf",
                &format!(
                    "fps={:.6},scale={}:{}:flags=bilinear",
                    request.fps, request.width, request.height
                ),
                "-pix_fmt",
                "bgra",
                "-f",
                "rawvideo",
                "pipe:1",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let thread_slot = slot.clone();
        let spawned = std::thread::Builder::new()
            .name("video-frames".into())
            .spawn(move || read_frames(cmd, request, &thread_slot, &tx));
        Box::new(Frames {
            rx,
            slot,
            done: spawned.is_err(),
        })
    }

    fn audio(&self, path: &Path, start: f64, format: PcmFormat) -> Box<dyn PcmSource> {
        let ring = Arc::new(Ring::new(
            (format.rate as f64 * format.channels as f64 * AUDIO_RING_SECONDS) as usize,
        ));
        let slot = Slot::new();
        let Some(binary) = self.binary() else {
            ring.finish(true);
            return Box::new(Pcm { ring, slot });
        };
        let mut cmd = command(&binary);
        cmd.args(["-loglevel", "error", "-ss", &seconds(start), "-i"])
            .arg(path)
            .args([
                "-map",
                "0:a:0",
                "-vn",
                "-sn",
                "-dn",
                "-ac",
                &format.channels.to_string(),
                "-ar",
                &format.rate.to_string(),
                "-f",
                "f32le",
                "pipe:1",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let (thread_slot, thread_ring) = (slot.clone(), ring.clone());
        if std::thread::Builder::new()
            .name("video-audio".into())
            .spawn(move || read_pcm(cmd, &thread_slot, &thread_ring))
            .is_err()
        {
            ring.finish(true);
        }
        Box::new(Pcm { ring, slot })
    }
}

/// A child shared by its reader thread and its source's owner.
#[derive(Clone)]
struct Slot(Arc<Mutex<SlotState>>);

#[derive(Default)]
struct SlotState {
    child: Option<Child>,
    /// The owner let go: no child may run.
    cancelled: bool,
}

impl Slot {
    fn new() -> Self {
        Self(Arc::default())
    }

    /// Starts `cmd` unless the owner already let go; its stdout.
    fn start(&self, mut cmd: Command) -> Option<std::process::ChildStdout> {
        let mut state = self.0.lock().unwrap();
        if state.cancelled {
            return None;
        }
        let mut child = cmd.spawn().ok()?;
        let stdout = child.stdout.take();
        state.child = Some(child);
        stdout
    }

    /// The owner lets go: kill the child (still unreaped, so its id is
    /// still its own).
    fn cancel(&self) {
        let mut state = self.0.lock().unwrap();
        state.cancelled = true;
        if let Some(child) = state.child.as_mut() {
            let _ = child.kill();
        }
    }

    fn is_cancelled(&self) -> bool {
        self.0.lock().unwrap().cancelled
    }

    /// The reader is done: kill and reap; whether it exited on its own with
    /// success.
    fn reap(&self) -> bool {
        let child = self.0.lock().unwrap().child.take();
        let Some(mut child) = child else {
            return false;
        };
        let clean = matches!(child.try_wait(), Ok(Some(status)) if status.success());
        let _ = child.kill();
        let _ = child.wait();
        clean
    }
}

enum Message {
    Frame(Frame),
    Ended,
    Failed,
}

fn read_frames(cmd: Command, request: VideoRequest, slot: &Slot, tx: &SyncSender<Message>) {
    let Some(mut stdout) = slot.start(cmd) else {
        let _ = tx.send(Message::Failed);
        return;
    };
    let bytes = request.width as usize * request.height as usize * 4;
    let mut index = 0u64;
    loop {
        let mut bgra = vec![0u8; bytes];
        if bytes == 0 || stdout.read_exact(&mut bgra).is_err() {
            break;
        }
        let frame = Frame {
            pts: request.start + index as f64 / request.fps.max(1.0),
            width: request.width,
            height: request.height,
            bgra,
        };
        index += 1;
        // Blocks while the ring is full; fails once the owner let go.
        if tx.send(Message::Frame(frame)).is_err() {
            break;
        }
    }
    drop(stdout);
    let cancelled = slot.is_cancelled();
    slot.reap();
    if !cancelled {
        let _ = tx.send(if index > 0 {
            Message::Ended
        } else {
            Message::Failed
        });
    }
}

struct Frames {
    rx: Receiver<Message>,
    slot: Slot,
    done: bool,
}

impl FrameSource for Frames {
    fn pull(&mut self) -> Pull<Frame> {
        if self.done {
            return Pull::Ended;
        }
        match self.rx.try_recv() {
            Ok(Message::Frame(frame)) => Pull::Ready(frame),
            Ok(Message::Ended) => {
                self.done = true;
                Pull::Ended
            }
            Ok(Message::Failed) => {
                self.done = true;
                Pull::Failed
            }
            Err(TryRecvError::Empty) => Pull::Waiting,
            Err(TryRecvError::Disconnected) => {
                self.done = true;
                Pull::Ended
            }
        }
    }
}

impl Drop for Frames {
    fn drop(&mut self) {
        self.slot.cancel();
    }
}

/// Decoded sound waiting for the output, bounded.
struct Ring {
    state: Mutex<RingState>,
    space: Condvar,
    capacity: usize,
    cancelled: AtomicBool,
}

#[derive(Default)]
struct RingState {
    samples: std::collections::VecDeque<f32>,
    /// The child is done: `Some(true)` when it never produced sound.
    finished: Option<bool>,
}

impl Ring {
    fn new(capacity: usize) -> Self {
        Self {
            state: Mutex::default(),
            space: Condvar::new(),
            capacity: capacity.max(1024),
            cancelled: AtomicBool::new(false),
        }
    }

    fn finish(&self, failed: bool) {
        self.state.lock().unwrap().finished = Some(failed);
    }

    /// Waits for room, then appends; false once the owner let go.
    fn push(&self, samples: &[f32]) -> bool {
        let mut state = self.state.lock().unwrap();
        while state.samples.len() + samples.len() > self.capacity {
            if self.cancelled.load(Ordering::SeqCst) {
                return false;
            }
            state = self
                .space
                .wait_timeout(state, Duration::from_millis(50))
                .unwrap()
                .0;
        }
        state.samples.extend(samples);
        !self.cancelled.load(Ordering::SeqCst)
    }
}

fn read_pcm(cmd: Command, slot: &Slot, ring: &Ring) {
    let Some(mut stdout) = slot.start(cmd) else {
        ring.finish(true);
        return;
    };
    let mut buffer = vec![0u8; 16 * 1024];
    let mut carry = Vec::with_capacity(4);
    let mut samples = Vec::with_capacity(buffer.len() / 4 + 1);
    let mut produced = false;
    loop {
        let n = match stdout.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        carry.extend_from_slice(&buffer[..n]);
        let whole = carry.len() / 4 * 4;
        samples.clear();
        samples.extend(
            carry[..whole]
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| f32::from_le_bytes(*b)),
        );
        carry.drain(..whole);
        produced |= !samples.is_empty();
        if !ring.push(&samples) {
            break;
        }
    }
    drop(stdout);
    slot.reap();
    ring.finish(!produced);
}

struct Pcm {
    ring: Arc<Ring>,
    slot: Slot,
}

impl PcmSource for Pcm {
    fn read(&mut self, out: &mut [f32]) -> Pull<usize> {
        // Never blocks the audio callback: a busy ring reads as no sound
        // yet.
        let Ok(mut state) = self.ring.state.try_lock() else {
            return Pull::Ready(0);
        };
        let n = out.len().min(state.samples.len());
        for (slot, sample) in out.iter_mut().zip(state.samples.drain(..n)) {
            *slot = sample;
        }
        let finished = state.finished;
        drop(state);
        self.ring.space.notify_one();
        match (n, finished) {
            (0, Some(true)) => Pull::Failed,
            (0, Some(false)) => Pull::Ended,
            (n, _) => Pull::Ready(n),
        }
    }
}

impl Drop for Pcm {
    fn drop(&mut self) {
        self.ring.cancelled.store(true, Ordering::SeqCst);
        self.ring.space.notify_all();
        self.slot.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The fixture `e2e/video-preview.spec.ts` decodes: 320x180, 10 fps,
    /// six seconds, red for three then blue, no sound.
    const FIXTURE: &[u8] =
        include_bytes!("../../../../../../src/lib/api/fixtures/video-preview.webm");
    /// One second of 64x36 VP8 at 10 fps with a 440 Hz Opus tone.
    const TONE: &[u8] = include_bytes!("../../../tests/fixtures/tone.webm");

    fn ffmpeg() -> Option<Ffmpeg> {
        let found = explorer_platform::thumbnails::ffmpeg_path();
        if found.is_none() {
            eprintln!("skipped: no ffmpeg on this host");
        }
        found.map(Ffmpeg::at)
    }

    fn write(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn pull_all(source: &mut dyn FrameSource) -> (Vec<Frame>, Pull<Frame>) {
        let mut frames = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            match source.pull() {
                Pull::Ready(frame) => frames.push(frame),
                Pull::Waiting if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(2))
                }
                end => return (frames, end),
            }
        }
    }

    #[test]
    fn real_ffmpeg_probes_and_decodes_the_fixture_to_sized_frames() {
        let Some(ffmpeg) = ffmpeg() else { return };
        let dir = tempfile::tempdir().unwrap();
        let video = write(dir.path(), "v.webm", FIXTURE);
        let probe = ffmpeg.probe(&video).unwrap();
        assert_eq!(probe.duration, 6.0);
        assert!(!probe.audio);
        let stream = probe.video.unwrap();
        assert_eq!((stream.width, stream.height, stream.fps), (320, 180, 10.0));
        let mut frames = ffmpeg.video(
            &video,
            VideoRequest {
                start: 0.0,
                width: 160,
                height: 90,
                fps: stream.fps,
            },
        );
        let (frames, end) = pull_all(frames.as_mut());
        assert_eq!(end, Pull::Ended);
        assert_eq!(frames.len(), 60, "six seconds at 10 fps");
        assert!(frames.iter().all(|f| (f.width, f.height) == (160, 90)));
        assert!(frames.iter().all(|f| f.bgra.len() == 160 * 90 * 4));
        let red = frames[5].rgba_at(80, 45).unwrap();
        let blue = frames[45].rgba_at(80, 45).unwrap();
        assert!(red[0] > 220 && red[2] < 40, "{red:?}");
        assert!(blue[2] > 220 && blue[0] < 40, "{blue:?}");
        assert!((frames[45].pts - 4.5).abs() < 1e-9);
        // A seek starts at its time: blue at once.
        let mut seeked = ffmpeg.video(
            &video,
            VideoRequest {
                start: 4.0,
                width: 32,
                height: 18,
                fps: 10.0,
            },
        );
        let (frames, _) = pull_all(seeked.as_mut());
        assert_eq!(frames.len(), 20);
        assert_eq!(frames[0].pts, 4.0);
        assert!(frames[0].rgba_at(16, 9).unwrap()[2] > 220);
    }

    #[test]
    fn real_ffmpeg_decodes_sound_and_reports_failures() {
        let Some(ffmpeg) = ffmpeg() else { return };
        let dir = tempfile::tempdir().unwrap();
        let tone = write(dir.path(), "tone.webm", TONE);
        let probe = ffmpeg.probe(&tone).unwrap();
        assert!(probe.audio);
        assert!((probe.duration - 1.0).abs() < 0.1, "{probe:?}");
        let format = PcmFormat {
            rate: 8000,
            channels: 1,
        };
        let mut pcm = ffmpeg.audio(&tone, 0.0, format);
        let (mut samples, mut buffer) = (Vec::new(), [0f32; 512]);
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            match pcm.read(&mut buffer) {
                Pull::Ready(n) => {
                    samples.extend_from_slice(&buffer[..n]);
                    if n == 0 {
                        assert!(Instant::now() < deadline, "no sound");
                        std::thread::sleep(Duration::from_millis(2));
                    }
                }
                Pull::Ended => break,
                other => panic!("{other:?}"),
            }
        }
        // About a second at 8 kHz, and a tone, not silence.
        assert!((7000..=9000).contains(&samples.len()), "{}", samples.len());
        let rms = (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt();
        assert!(rms > 0.05, "{rms}");
        // Missing, invalid and silent files.
        assert_eq!(
            ffmpeg.probe(&dir.path().join("gone.webm")),
            Err(ProbeError::Unavailable)
        );
        let invalid = write(dir.path(), "bad.webm", b"not a video container");
        assert_eq!(ffmpeg.probe(&invalid), Err(ProbeError::Unsupported));
        let fixture = write(dir.path(), "v.webm", FIXTURE);
        let mut none = ffmpeg.audio(&fixture, 0.0, format);
        let end = loop {
            match none.read(&mut buffer) {
                Pull::Ready(0) => std::thread::sleep(Duration::from_millis(2)),
                other => break other,
            }
        };
        assert_eq!(end, Pull::Failed, "a silent file has no sound to play");
        let mut broken = ffmpeg.video(
            &invalid,
            VideoRequest {
                start: 0.0,
                width: 16,
                height: 16,
                fps: 10.0,
            },
        );
        assert_eq!(pull_all(broken.as_mut()), (Vec::new(), Pull::Failed));
        assert_eq!(
            Ffmpeg::at(dir.path().join("no-ffmpeg")).probe(&fixture),
            Err(ProbeError::NoDecoder)
        );
    }

    /// Decoded sound never piles up past the ring (#970: no whole-file
    /// buffering): a push that does not fit waits for room, and gives up
    /// without adding anything once its owner lets go.
    #[test]
    fn the_sound_ring_holds_no_more_than_its_capacity() {
        let ring = Arc::new(Ring::new(1024));
        assert!(ring.push(&[0.0; 1000]));
        let owner = Arc::clone(&ring);
        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            owner.cancelled.store(true, Ordering::SeqCst);
        });
        assert!(!ring.push(&[0.0; 100]), "a full ring takes no more");
        release.join().unwrap();
        assert_eq!(ring.state.lock().unwrap().samples.len(), 1000);
    }

    /// Children of dropped sources are gone: their pid no longer names a
    /// live ffmpeg once the reader reaped it.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_dropped_source_kills_and_reaps_its_child() {
        let Some(ffmpeg) = ffmpeg() else { return };
        let dir = tempfile::tempdir().unwrap();
        let video = write(dir.path(), "v.webm", FIXTURE);
        let request = VideoRequest {
            start: 0.0,
            width: 320,
            height: 180,
            fps: 10.0,
        };
        let mut source = ffmpeg.video(&video, request);
        // One frame read: the child runs, blocked on its full pipe.
        let deadline = Instant::now() + Duration::from_secs(20);
        while !matches!(source.pull(), Pull::Ready(_)) {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
        let pids = children_named("ffmpeg");
        assert!(!pids.is_empty(), "the decoder runs");
        drop(source);
        let deadline = Instant::now() + Duration::from_secs(10);
        while pids.iter().any(|p| children_named("ffmpeg").contains(p)) {
            assert!(Instant::now() < deadline, "the child outlived its source");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// A source dropped before its child wrote anything kills it too: the
    /// reader is blocked reading the pipe, not sending, so only the
    /// source's own kill reaches the child. The input is a FIFO nobody
    /// writes, on which ffmpeg blocks; the guard writes to it on the way
    /// out, so a failing run leaves no child behind.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_source_dropped_before_any_frame_kills_its_child() {
        let Some(ffmpeg) = ffmpeg() else { return };
        let picture = VideoRequest {
            start: 0.0,
            width: 16,
            height: 16,
            fps: 10.0,
        };
        let sound = PcmFormat {
            rate: 8000,
            channels: 1,
        };
        blocked_child_dies_with_its_source(|fifo| Box::new(ffmpeg.video(fifo, picture)));
        blocked_child_dies_with_its_source(|fifo| Box::new(ffmpeg.audio(fifo, 0.0, sound)));
    }

    #[cfg(target_os = "linux")]
    fn blocked_child_dies_with_its_source(start: impl FnOnce(&Path) -> Box<dyn Send>) {
        use std::os::unix::ffi::OsStrExt as _;
        use std::os::unix::fs::OpenOptionsExt as _;
        struct Unblock(PathBuf);
        impl Drop for Unblock {
            fn drop(&mut self) {
                // Opening the write end lets a blocked reader see EOF.
                let _ = std::fs::OpenOptions::new()
                    .write(true)
                    .custom_flags(libc::O_NONBLOCK)
                    .open(&self.0);
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let fifo = dir.path().join("never.webm");
        let name = std::ffi::CString::new(fifo.as_os_str().as_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        let _unblock = Unblock(fifo.clone());
        let before = children_named("ffmpeg");
        let source = start(&fifo);
        let deadline = Instant::now() + Duration::from_secs(10);
        let pids = loop {
            let now: Vec<u32> = children_named("ffmpeg")
                .into_iter()
                .filter(|p| !before.contains(p))
                .collect();
            if !now.is_empty() {
                break now;
            }
            assert!(Instant::now() < deadline, "the decoder never started");
            std::thread::sleep(Duration::from_millis(5));
        };
        drop(source);
        let deadline = Instant::now() + Duration::from_secs(10);
        while pids.iter().any(|p| children_named("ffmpeg").contains(p)) {
            assert!(
                Instant::now() < deadline,
                "the blocked child outlived its source"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// This process's children (zombies included) whose name is `name`.
    #[cfg(target_os = "linux")]
    fn children_named(name: &str) -> Vec<u32> {
        let mut found = Vec::new();
        for task in std::fs::read_dir("/proc/self/task")
            .into_iter()
            .flatten()
            .flatten()
        {
            let list = std::fs::read_to_string(task.path().join("children")).unwrap_or_default();
            for pid in list
                .split_whitespace()
                .filter_map(|p| p.parse::<u32>().ok())
            {
                let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
                let comm = stat.split(['(', ')']).nth(1).unwrap_or_default();
                if comm == name {
                    found.push(pid);
                }
            }
        }
        found
    }
}
