//! The real [`Decoder`]: `ffmpeg` children, found through the platform's
//! `thumbnails::ffmpeg_path` (the FFmpeg-path setting, PATH, then the
//! install locations, the Windows winget folders among them; C:a284dfade).
//!
//! - Probe: `ffmpeg -i FILE`, its description read from stderr
//!   (`domain::video_player::parse_probe`), killed at [`PROBE_DEADLINE`].
//! - Video: raw BGRA frames at the requested size and rate on stdout, read
//!   by a thread into a channel of [`VIDEO_RING`] frames and one more. While
//!   it is full the thread stops reading and ffmpeg blocks on its pipe, so a
//!   paused or slow player holds a few frames, never the file (#970).
//! - Audio: `f32le` PCM in the output's format, read by a thread into a
//!   ring of [`AUDIO_RING_SECONDS`] of sound (at least two pipe reads). It
//!   stays on the file's timeline: `aresample=async=1:first_pts=0` fills a
//!   late start and any gap with silence, so a sample's place in the stream
//!   is its time from the start asked for.
//! - A decode from at or past the last frame writes no frame and exits
//!   cleanly: the stream ended there, not a failure.
//! - The last frame (End, or a seek past where a truncated file's data
//!   stops): first a decode from a moment before the position; if that has
//!   none, a packet scan (`-c copy -f framecrc`, nothing decoded) finds the
//!   last keyframes, and a decode from the newest of them gives the last
//!   frame. Its reader keeps only the newest frame and sends that alone, so
//!   the search costs one group of pictures, however long the file.
//!
//! Each child is started, read, killed and reaped by its reader thread; the
//! source's owner kills it through the same `Child` handle (never by
//! process id), and a source dropped before its child started stops it at
//! once. On Linux a child also dies with that reader thread
//! (`PR_SET_PDEATHSIG`); everywhere, a shell that dies closes the pipe, and
//! ffmpeg exits at its next write.

use std::collections::VecDeque;
use std::io::{BufRead as _, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
#[cfg(any(test, feature = "test-support"))]
use std::sync::atomic::AtomicU64;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use futures::channel::mpsc;
use futures::executor::block_on;
use futures::stream::Peekable;
use futures::{FutureExt as _, SinkExt as _, StreamExt as _};

use super::{
    Decoder, Frame, FrameReady, FrameSource, PcmFormat, PcmSource, ProbeError, Pull, VideoRequest,
};
use crate::domain::video_player::{parse_probe, Probe};
use crate::model::LockExt;

/// How long a probe may take before its child is killed.
pub const PROBE_DEADLINE: Duration = Duration::from_secs(10);
/// How long a child whose output closed may take to exit before it is
/// killed (and counted as failed).
const EXIT_GRACE: Duration = Duration::from_secs(2);
/// The most stderr a probe reads.
const PROBE_TEXT_LIMIT: u64 = 256 * 1024;
/// Frames decoded ahead of the one on screen (the channel's buffer; its
/// sender's own place holds one more, and the reader waits there). A wait
/// that resolved holds the frame it found until the next pull takes it.
pub const VIDEO_RING: usize = 2;
/// Seconds of sound decoded ahead of the output.
pub const AUDIO_RING_SECONDS: f64 = 0.5;
/// The most one read of the sound pipe takes, in bytes.
const READ_BYTES: usize = 16 * 1024;
/// The fewest samples the sound ring holds: two reads, so a reader always
/// has room for what it read once the output plays some.
const MIN_RING_SAMPLES: usize = 2 * READ_BYTES / 4;
/// Keyframes a search for the last frame keeps from its scan, newest last:
/// tried newest first, since the very last group may be cut too short to
/// decode.
const TAIL_KEYFRAMES: usize = 3;

/// How far back of a position with no frame a search for the last one
/// first decodes: far enough to hold a frame or two.
fn tail_back(fps: f64) -> f64 {
    let frames = if fps.is_finite() && fps > 0.0 {
        2.0 / fps
    } else {
        1.0
    };
    frames.max(1.0)
}

/// ffmpeg as the decoder.
pub struct Ffmpeg {
    /// A fixed binary (tests); `None` asks the platform each time, so a
    /// changed FFmpeg-path setting applies to the next file.
    binary: Option<PathBuf>,
    /// Frames read from every child, shown or not.
    #[cfg(any(test, feature = "test-support"))]
    decoded: Arc<AtomicU64>,
}

impl Ffmpeg {
    /// The binary the platform finds.
    pub fn platform() -> Self {
        Self {
            binary: None,
            #[cfg(any(test, feature = "test-support"))]
            decoded: Arc::default(),
        }
    }

    /// The binary at `path`.
    #[cfg(any(test, feature = "test-support"))]
    pub fn at(path: impl Into<PathBuf>) -> Self {
        Self {
            binary: Some(path.into()),
            decoded: Arc::default(),
        }
    }

    /// Frames its children decoded so far, shown or not.
    #[cfg(any(test, feature = "test-support"))]
    pub fn frames_decoded(&self) -> u64 {
        self.decoded.load(Ordering::SeqCst)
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
    fn probe(&self, path: &Path, cancelled: &AtomicBool) -> Result<Probe, ProbeError> {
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
        let (tx, rx) = std::sync::mpsc::channel();
        let reader = std::thread::Builder::new()
            .name("video-probe".into())
            .spawn(move || {
                let mut text = String::new();
                if let Some(stderr) = stderr {
                    let _ = stderr.take(PROBE_TEXT_LIMIT).read_to_string(&mut text);
                }
                let _ = tx.send(text);
            });
        use std::sync::mpsc::RecvTimeoutError;
        let deadline = Instant::now() + PROBE_DEADLINE;
        let text = loop {
            match rx.recv_timeout(Duration::from_millis(25)) {
                Ok(text) => break Some(text),
                Err(RecvTimeoutError::Disconnected) => break None,
                // The player went away: its probe stops now.
                Err(RecvTimeoutError::Timeout) if cancelled.load(Ordering::SeqCst) => break None,
                Err(RecvTimeoutError::Timeout) if Instant::now() < deadline => {}
                Err(RecvTimeoutError::Timeout) => break None,
            }
        };
        // Killed by its handle before it is reaped: never another process.
        let _ = child.kill();
        let _ = child.wait();
        if let Ok(reader) = reader {
            let _ = reader.join();
        }
        if cancelled.load(Ordering::SeqCst) {
            return Err(ProbeError::Cancelled);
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
        Box::new(self.frames(path, request))
    }

    fn last_frame(&self, path: &Path, request: VideoRequest) -> Box<dyn FrameSource> {
        Box::new(self.last(path, request))
    }

    fn audio(&self, path: &Path, start: f64, format: PcmFormat) -> Box<dyn PcmSource> {
        Box::new(self.pcm(path, start, format))
    }
}

impl Ffmpeg {
    fn frames(&self, path: &Path, request: VideoRequest) -> Frames {
        self.stream(path, request, read_frames)
    }

    fn last(&self, path: &Path, request: VideoRequest) -> Frames {
        self.stream(path, request, read_last)
    }

    /// A source whose thread runs `read` with this binary.
    fn stream(&self, path: &Path, request: VideoRequest, read: ReadFn) -> Frames {
        let (tx, rx) = mpsc::channel(VIDEO_RING);
        let slot = Slot::new();
        let frames = Frames {
            rx: Arc::new(Mutex::new(rx.peekable())),
            slot: slot.clone(),
        };
        // Without a binary or a thread the sender drops here: the stream is
        // over.
        let Some(binary) = self.binary() else {
            return frames;
        };
        let reader = Reader {
            binary,
            path: path.to_path_buf(),
            slot,
            #[cfg(any(test, feature = "test-support"))]
            decoded: self.decoded.clone(),
        };
        let _ = std::thread::Builder::new()
            .name("video-frames".into())
            .spawn(move || read(&reader, request, tx));
        frames
    }

    fn pcm(&self, path: &Path, start: f64, format: PcmFormat) -> Pcm {
        let seconds_of_sound =
            (format.rate as f64 * format.channels as f64 * AUDIO_RING_SECONDS) as usize;
        let ring = Arc::new(Ring::new(seconds_of_sound.max(MIN_RING_SAMPLES)));
        let slot = Slot::new();
        let channels = usize::from(format.channels.max(1));
        let Some(binary) = self.binary() else {
            ring.finish(true);
            return Pcm {
                ring,
                slot,
                channels,
            };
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
                // On the stream's timeline from the start asked for: a late
                // start and gaps become silence.
                "-af",
                "aresample=async=1:first_pts=0",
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
            .spawn(move || read_pcm(cmd, start, &thread_slot, &thread_ring))
            .is_err()
        {
            ring.finish(true);
        }
        Pcm {
            ring,
            slot,
            channels,
        }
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
        let mut state = self.0.lock_or_recover();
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
        let mut state = self.0.lock_or_recover();
        state.cancelled = true;
        if let Some(child) = state.child.as_mut() {
            let _ = child.kill();
        }
    }

    /// The running child's process id.
    #[cfg(test)]
    fn pid(&self) -> Option<u32> {
        self.0.lock_or_recover().child.as_ref().map(Child::id)
    }

    fn is_cancelled(&self) -> bool {
        self.0.lock_or_recover().cancelled
    }

    /// The reader is done (its pipe closed): waits up to [`EXIT_GRACE`]
    /// for the child to exit, since ffmpeg closes its output a moment
    /// before it exits, then kills what is left and reaps it; whether it
    /// exited on its own with success. The owner letting go ends the wait
    /// (its cancel kills the child, still in the slot).
    fn reap(&self) -> bool {
        let deadline = Instant::now() + EXIT_GRACE;
        loop {
            let mut state = self.0.lock_or_recover();
            let Some(child) = state.child.as_mut() else {
                return false;
            };
            match child.try_wait() {
                Ok(Some(status)) => {
                    state.child = None;
                    return status.success();
                }
                Ok(None) if !state.cancelled && Instant::now() < deadline => {
                    drop(state);
                    std::thread::sleep(Duration::from_millis(2));
                }
                _ => {
                    let mut child = state.child.take().expect("checked above");
                    drop(state);
                    let _ = child.kill();
                    let _ = child.wait();
                    return false;
                }
            }
        }
    }
}

/// What a frame reader works with.
struct Reader {
    binary: PathBuf,
    path: PathBuf,
    slot: Slot,
    #[cfg(any(test, feature = "test-support"))]
    decoded: Arc<AtomicU64>,
}

/// Where a reader puts what [`Frames`] pulls. Dropping it ends the stream.
type FrameSender = mpsc::Sender<Pull<Frame>>;
type ReadFn = fn(&Reader, VideoRequest, FrameSender);

/// Sends `pull`, blocking while the channel is full; `false` once the owner
/// let go.
fn send(tx: &mut FrameSender, pull: Pull<Frame>) -> bool {
    block_on(tx.send(pull)).is_ok()
}

impl Reader {
    /// Frames of the file from `request.start` at its size and rate.
    fn decode(&self, request: VideoRequest) -> Command {
        let mut cmd = command(&self.binary);
        cmd.args(["-loglevel", "error", "-ss", &seconds(request.start), "-i"])
            .arg(&self.path)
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
        cmd
    }

    /// The video stream's packets as they are, one line each (time base,
    /// times, flags), nothing decoded.
    fn scan(&self) -> Command {
        let mut cmd = command(&self.binary);
        cmd.args(["-loglevel", "error", "-i"])
            .arg(&self.path)
            .args([
                "-map", "0:v:0", "-an", "-sn", "-dn", "-c", "copy", "-f", "framecrc", "pipe:1",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        cmd
    }

    /// Runs `cmd`, handing each frame it writes to `each` (which stops the
    /// read by returning `false`): how many it wrote, and whether it exited
    /// cleanly. `None` when it could not start or the owner let go.
    fn frames_of(
        &self,
        cmd: Command,
        request: VideoRequest,
        mut each: impl FnMut(Frame) -> bool,
    ) -> Option<(u64, bool)> {
        let mut stdout = self.slot.start(cmd)?;
        let bytes = request.width as usize * request.height as usize * 4;
        let mut index = 0u64;
        loop {
            let mut bgra = vec![0u8; bytes];
            if bytes == 0 || stdout.read_exact(&mut bgra).is_err() {
                break;
            }
            #[cfg(any(test, feature = "test-support"))]
            self.decoded.fetch_add(1, Ordering::SeqCst);
            let frame = Frame {
                pts: request.start + index as f64 / request.fps.max(1.0),
                width: request.width,
                height: request.height,
                bgra,
            };
            index += 1;
            if !each(frame) {
                break;
            }
        }
        drop(stdout);
        let cancelled = self.slot.is_cancelled();
        let clean = self.slot.reap();
        (!cancelled).then_some((index, clean))
    }

    /// The newest frame a decode from `request.start` writes; `None` when
    /// it writes none (or the owner let go).
    fn newest(&self, request: VideoRequest) -> Option<Frame> {
        let mut newest = None;
        self.frames_of(self.decode(request), request, |frame| {
            newest = Some(frame);
            true
        })?;
        newest
    }

    /// The times of the video stream's last [`TAIL_KEYFRAMES`] keyframes,
    /// from the stream's first packet, oldest first.
    fn last_keyframes(&self) -> Vec<f64> {
        let Some(stdout) = self.slot.start(self.scan()) else {
            return Vec::new();
        };
        let mut scan = KeyframeScan::default();
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            scan.line(&line);
        }
        self.slot.reap();
        scan.keyframes.into()
    }
}

/// A `framecrc` listing read line by line: its time base and the newest
/// keyframes' times.
#[derive(Default)]
struct KeyframeScan {
    time_base: Option<f64>,
    first: Option<i64>,
    keyframes: VecDeque<f64>,
}

impl KeyframeScan {
    fn line(&mut self, line: &str) {
        // `#tb 0: 1/1000`
        if let Some(base) = line.strip_prefix("#tb 0:") {
            let (num, den) = base.trim().split_once('/').unwrap_or(("", ""));
            if let (Ok(num), Ok(den)) = (num.parse::<f64>(), den.parse::<f64>()) {
                self.time_base = (den > 0.0).then_some(num / den);
            }
            return;
        }
        // `0, dts, pts, duration, size, crc[, F=0x0][, side data…]`: no
        // flags is a keyframe's packet.
        let fields: Vec<&str> = line.split(',').map(str::trim).collect();
        if line.starts_with('#') || fields.len() < 6 || fields[0] != "0" {
            return;
        }
        let Some(base) = self.time_base else { return };
        // A missing time is `AV_NOPTS_VALUE` (i64::MIN): an AVI's
        // reordered keyframes have no pts, and their dts places them.
        let time = |field: &str| field.parse::<i64>().ok().filter(|&t| t != i64::MIN);
        let Some(pts) = time(fields[2]).or_else(|| time(fields[1])) else {
            return;
        };
        let first = *self.first.get_or_insert(pts);
        let Some(since) = pts.checked_sub(first) else {
            return;
        };
        let key = fields[6..]
            .iter()
            .find_map(|f| f.strip_prefix("F=0x"))
            .is_none_or(|flags| u32::from_str_radix(flags, 16).is_ok_and(|f| f & 1 == 1));
        if key {
            if self.keyframes.len() == TAIL_KEYFRAMES {
                self.keyframes.pop_front();
            }
            self.keyframes.push_back((since as f64 * base).max(0.0));
        }
    }
}

fn read_frames(reader: &Reader, request: VideoRequest, mut tx: FrameSender) {
    let read = reader.frames_of(reader.decode(request), request, |frame| {
        send(&mut tx, Pull::Ready(frame))
    });
    let failed = match read {
        // From at or past the last frame ffmpeg writes none and exits
        // cleanly: the stream is over there. From the start, no frame is a
        // file it cannot play.
        Some((written, clean)) => written == 0 && !(clean && request.start > 0.0),
        None => !reader.slot.is_cancelled(),
    };
    if failed {
        send(&mut tx, Pull::Failed);
    }
}

/// The last frame at or before `request.start`, sent alone, then the end.
fn read_last(reader: &Reader, request: VideoRequest, mut tx: FrameSender) {
    let near = VideoRequest {
        start: (request.start - tail_back(request.fps)).max(0.0),
        ..request
    };
    let mut found = reader.newest(near);
    if found.is_none() {
        // Nothing near the position: the data stops earlier (a truncated
        // file). Decode only from the last keyframes the packets show.
        for keyframe in reader.last_keyframes().into_iter().rev() {
            if reader.slot.is_cancelled() {
                return;
            }
            if keyframe >= near.start {
                continue;
            }
            found = reader.newest(VideoRequest {
                start: keyframe,
                ..request
            });
            if found.is_some() {
                break;
            }
        }
    }
    if let Some(frame) = found {
        send(&mut tx, Pull::Ready(frame));
    }
}

struct Frames {
    /// Shared with the wait [`FrameSource::ready`] hands out.
    rx: Arc<Mutex<Peekable<mpsc::Receiver<Pull<Frame>>>>>,
    slot: Slot,
}

impl FrameSource for Frames {
    fn pull(&mut self) -> Pull<Frame> {
        match self.rx.lock_or_recover().next().now_or_never() {
            Some(pull) => pull.unwrap_or(Pull::Ended),
            None => Pull::Waiting,
        }
    }

    fn ready(&self) -> FrameReady {
        let rx = self.rx.clone();
        Box::pin(std::future::poll_fn(move |cx| {
            let mut rx = rx.lock_or_recover();
            std::pin::Pin::new(&mut *rx).poll_peek(cx).map(|_| ())
        }))
    }
}

impl Drop for Frames {
    fn drop(&mut self) {
        self.slot.cancel();
        // A wait still held must not keep the reader blocked on it.
        self.rx.lock_or_recover().get_mut().close();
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
        self.state.lock_or_recover().finished = Some(failed);
    }

    /// Appends as room frees up, so a push larger than the ring still goes
    /// through while the output plays; false once the owner let go.
    fn push(&self, mut samples: &[f32]) -> bool {
        let mut state = self.state.lock_or_recover();
        while !samples.is_empty() {
            if self.cancelled.load(Ordering::SeqCst) {
                return false;
            }
            let room = self.capacity.saturating_sub(state.samples.len());
            if room == 0 {
                state = self
                    .space
                    .wait_timeout(state, Duration::from_millis(50))
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .0;
                continue;
            }
            let (now, later) = samples.split_at(room.min(samples.len()));
            state.samples.extend(now);
            samples = later;
        }
        !self.cancelled.load(Ordering::SeqCst)
    }
}

fn read_pcm(cmd: Command, start: f64, slot: &Slot, ring: &Ring) {
    let Some(mut stdout) = slot.start(cmd) else {
        ring.finish(true);
        return;
    };
    let mut buffer = vec![0u8; READ_BYTES];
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
    let clean = slot.reap();
    // From past the sound's end (a track shorter than its video) ffmpeg
    // writes nothing and exits cleanly: the sound is over, not failed.
    ring.finish(!produced && !(clean && start > 0.0));
}

struct Pcm {
    ring: Arc<Ring>,
    slot: Slot,
    /// Samples per frame: reads hand out whole frames only, so an underrun
    /// never shifts the channels.
    channels: usize,
}

impl PcmSource for Pcm {
    fn read(&mut self, out: &mut [f32]) -> Pull<usize> {
        // Never blocks the audio callback: a busy ring reads as no sound
        // yet.
        let Ok(mut state) = self.ring.state.try_lock() else {
            return Pull::Ready(0);
        };
        let n = out.len().min(state.samples.len()) / self.channels * self.channels;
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
    /// Four seconds of 64x36 VP8; its Opus tone starts at 2s.
    const LATE_AUDIO: &[u8] = include_bytes!("../../../tests/fixtures/late-audio.mkv");
    /// An Opus tone at 8 kHz with no packets from 1.03s to 2.05s.
    const GAP: &[u8] = include_bytes!("../../../tests/fixtures/gap.mkv");
    /// Six seconds of 64x36 VP8 with three seconds of Opus sound.
    const SHORT_AUDIO: &[u8] = include_bytes!("../../../tests/fixtures/short-audio.mkv");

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
        let probe = ffmpeg.probe(&video, &AtomicBool::new(false)).unwrap();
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
        let probe = ffmpeg.probe(&tone, &AtomicBool::new(false)).unwrap();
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
            ffmpeg.probe(&dir.path().join("gone.webm"), &AtomicBool::new(false)),
            Err(ProbeError::Unavailable)
        );
        let invalid = write(dir.path(), "bad.webm", b"not a video container");
        assert_eq!(
            ffmpeg.probe(&invalid, &AtomicBool::new(false)),
            Err(ProbeError::Unsupported)
        );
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
            Ffmpeg::at(dir.path().join("no-ffmpeg")).probe(&fixture, &AtomicBool::new(false)),
            Err(ProbeError::NoDecoder)
        );
    }

    /// A stream nobody pulls (a paused player) stops decoding a few frames
    /// ahead, however long it is held (#970: no whole-file buffering), then
    /// gives every frame in order. A wait resolves once there is something
    /// to pull, the end included.
    #[test]
    fn a_held_stream_stays_a_few_frames_ahead_and_wakes_its_waiter() {
        let Some(ffmpeg) = ffmpeg() else { return };
        let dir = tempfile::tempdir().unwrap();
        let video = write(dir.path(), "v.webm", FIXTURE);
        let mut source = ffmpeg.video(
            &video,
            VideoRequest {
                start: 0.0,
                width: 320,
                height: 180,
                fps: 10.0,
            },
        );
        // As a paused player does: wait, then show the first frame.
        block_on(source.ready());
        let Pull::Ready(first) = source.pull() else {
            panic!("woken for nothing")
        };
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(ffmpeg.frames_decoded(), 1 + VIDEO_RING as u64 + 1);
        let mut times = vec![first.pts];
        loop {
            block_on(source.ready());
            match source.pull() {
                Pull::Ready(frame) => times.push(frame.pts),
                Pull::Ended => break,
                other => panic!("woken for {other:?}"),
            }
        }
        assert_eq!(times.len(), 60);
        assert!(times.is_sorted());
        block_on(source.ready());
        assert_eq!(source.pull(), Pull::Ended, "it stays over");
    }

    /// Decoded sound never piles up past the ring (#970: no whole-file
    /// buffering): a push waits for room, takes what fits, and gives up
    /// once its owner lets go.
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
        assert_eq!(ring.state.lock().unwrap().samples.len(), 1024);
    }

    /// Reads all of `pcm` into `out`, `chunk` samples at a time, each read
    /// `pace` after the last (an output device's period).
    fn read_all(pcm: &mut dyn PcmSource, chunk: usize, pace: Duration) -> (Vec<f32>, Pull<usize>) {
        let (mut samples, mut buffer) = (Vec::new(), vec![0f32; chunk]);
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            match pcm.read(&mut buffer) {
                Pull::Ready(n) => {
                    samples.extend_from_slice(&buffer[..n]);
                    if Instant::now() >= deadline {
                        return (samples, Pull::Waiting);
                    }
                    std::thread::sleep(if n == 0 {
                        Duration::from_millis(2)
                    } else {
                        pace
                    });
                }
                end => return (samples, end),
            }
        }
    }

    fn pcm_on(ring: Ring, channels: usize) -> Pcm {
        Pcm {
            ring: Arc::new(ring),
            slot: Slot::new(),
            channels,
        }
    }

    /// One pipe read can hold more than the ring (an 8 kHz mono output
    /// rings 4000 samples; a read takes up to 4096): it goes in piece by
    /// piece as the output plays, never wedging the sound.
    #[test]
    fn a_push_larger_than_the_ring_goes_in_as_the_output_plays() {
        let mut pcm = pcm_on(Ring::new(4000), 1);
        let ring = pcm.ring.clone();
        let feeder = std::thread::spawn(move || {
            let pushed = ring.push(&[0.25; 4096]);
            ring.finish(false);
            pushed
        });
        let (samples, end) = read_all(&mut pcm, 512, Duration::ZERO);
        // Let the feeder go if the reads gave up first.
        drop(pcm);
        assert!(feeder.join().unwrap(), "the whole read went in");
        assert_eq!((samples.len(), end), (4096, Pull::Ended));
    }

    /// The same through real ffmpeg: a slow 8 kHz mono output (a headset's
    /// hands-free profile) lets the pipe fill, so reads come back full.
    #[test]
    fn a_slow_8_khz_mono_output_plays_the_whole_tone() {
        let Some(ffmpeg) = ffmpeg() else { return };
        let dir = tempfile::tempdir().unwrap();
        let tone = write(dir.path(), "tone.webm", TONE);
        let format = PcmFormat {
            rate: 8000,
            channels: 1,
        };
        let mut pcm = ffmpeg.pcm(&tone, 0.0, format);
        // The output opens late: ffmpeg fills its pipe meanwhile.
        std::thread::sleep(Duration::from_millis(300));
        let (samples, end) = read_all(&mut pcm, 160, Duration::from_millis(1));
        assert_eq!(end, Pull::Ended, "after {} samples", samples.len());
        assert!((7000..=9000).contains(&samples.len()), "{}", samples.len());
    }

    /// Reads hand out whole frames: when the decoder has pushed part of a
    /// frame, the rest waits, so six channels never rotate after an
    /// underrun.
    #[test]
    fn reads_hand_out_whole_frames_so_channels_never_rotate() {
        let mut pcm = pcm_on(Ring::new(1024), 6);
        let frame = |i: usize| (0..6).map(move |c| (i * 10 + c) as f32);
        let first: Vec<f32> = (0..3).flat_map(frame).chain(frame(3).take(2)).collect();
        assert!(pcm.ring.push(&first));
        let mut out = [0f32; 60];
        assert_eq!(pcm.read(&mut out), Pull::Ready(18), "three frames, not 20");
        // The output pads its period with silence (an underrun); the rest
        // of the frame arrives.
        assert!(pcm.ring.push(&frame(3).skip(2).collect::<Vec<_>>()));
        assert_eq!(pcm.read(&mut out), Pull::Ready(6));
        assert_eq!(
            out[..6],
            [30.0, 31.0, 32.0, 33.0, 34.0, 35.0],
            "channel 0 first"
        );
        // A part frame left at the end is dropped, not played shifted.
        assert!(pcm.ring.push(&[1.0, 2.0]));
        pcm.ring.finish(false);
        assert_eq!(pcm.read(&mut out), Pull::Ended);
    }

    /// Where decoded sound is loud: its first loud sample, in seconds.
    fn first_loud(samples: &[f32], rate: f64) -> Option<f64> {
        samples
            .iter()
            .position(|s| s.abs() > 0.05)
            .map(|i| i as f64 / rate)
    }

    fn decode_sound(ffmpeg: &Ffmpeg, path: &Path, start: f64) -> Vec<f32> {
        let format = PcmFormat {
            rate: 8000,
            channels: 1,
        };
        let mut pcm = ffmpeg.pcm(path, start, format);
        let (samples, end) = read_all(&mut pcm, 4096, Duration::ZERO);
        assert_eq!(end, Pull::Ended);
        samples
    }

    /// Sound stays on the file's timeline. `late-audio.mkv`: four seconds,
    /// its tone from 2s to 4s; `gap.mkv`: a tone with no packets from 1.03s
    /// to 2.05s. Silence fills the late start and the gap, so the tone
    /// plays when the picture shows it, from the start or after a seek.
    #[test]
    fn sound_keeps_its_place_on_the_timeline() {
        let Some(ffmpeg) = ffmpeg() else { return };
        let dir = tempfile::tempdir().unwrap();
        let late = write(dir.path(), "late.mkv", LATE_AUDIO);
        let samples = decode_sound(&ffmpeg, &late, 0.0);
        let seconds = samples.len() as f64 / 8000.0;
        assert!((seconds - 4.0).abs() < 0.1, "{seconds}s of sound");
        let loud = first_loud(&samples, 8000.0).unwrap();
        assert!((loud - 2.0).abs() < 0.05, "the tone at {loud}s");
        let samples = decode_sound(&ffmpeg, &late, 1.0);
        let loud = first_loud(&samples, 8000.0).unwrap();
        assert!(
            (loud - 1.0).abs() < 0.05,
            "a second in: the tone at {loud}s"
        );
        let gap = write(dir.path(), "gap.mkv", GAP);
        let samples = decode_sound(&ffmpeg, &gap, 0.0);
        let seconds = samples.len() as f64 / 8000.0;
        assert!((seconds - 4.0).abs() < 0.1, "{seconds}s of sound");
        let hole = &samples[(1.2 * 8000.0) as usize..(1.8 * 8000.0) as usize];
        assert!(hole.iter().all(|s| s.abs() < 0.01), "silence in the gap");
        let after = &samples[(2.2 * 8000.0) as usize..(2.4 * 8000.0) as usize];
        assert!(first_loud(after, 8000.0).is_some(), "the tone after it");
    }

    /// A decode from at or past the last frame (End, a seek to the far
    /// right, a fullscreen switch after playback ended) writes no frame and
    /// exits cleanly: the stream ended there, it did not fail. From the
    /// start, no frame is a failure.
    #[test]
    fn a_decode_past_the_last_frame_ends_without_failing() {
        let Some(ffmpeg) = ffmpeg() else { return };
        let dir = tempfile::tempdir().unwrap();
        let video = write(dir.path(), "v.webm", FIXTURE);
        for start in [5.95, 6.0, 7.0] {
            let mut frames = ffmpeg.video(
                &video,
                VideoRequest {
                    start,
                    width: 32,
                    height: 18,
                    fps: 10.0,
                },
            );
            assert_eq!(
                pull_all(frames.as_mut()),
                (Vec::new(), Pull::Ended),
                "{start}"
            );
        }
    }

    /// A link named ffmpeg to the checked-in script `name` (never a script
    /// written here: a fresh executable can fail with ETXTBSY).
    #[cfg(unix)]
    fn stand_in(dir: &Path, name: &str) -> Ffmpeg {
        let link = dir.join(format!("{name}-ffmpeg"));
        let script = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name);
        std::os::unix::fs::symlink(&script, &link).unwrap();
        Ffmpeg::at(link)
    }

    /// ffmpeg closes its output a moment before it exits. A decode that
    /// wrote nothing from past its end waits for that exit: a clean one is
    /// the stream's end (video and sound alike), a failing one a failure,
    /// and from the start no output is a failure either way.
    #[cfg(unix)]
    #[test]
    fn a_decoder_closing_its_output_before_it_exits_is_judged_by_its_exit() {
        let dir = tempfile::tempdir().unwrap();
        let late = stand_in(dir.path(), "late-exit-decoder.sh");
        let at = |start| VideoRequest {
            start,
            width: 16,
            height: 16,
            fps: 10.0,
        };
        let sound = PcmFormat {
            rate: 8000,
            channels: 1,
        };
        let ok = dir.path().join("ok.webm");
        let bad = dir.path().join("fail.webm");
        let mut frames = late.video(&ok, at(6.0));
        assert_eq!(pull_all(frames.as_mut()), (Vec::new(), Pull::Ended));
        let mut frames = late.video(&bad, at(6.0));
        assert_eq!(pull_all(frames.as_mut()), (Vec::new(), Pull::Failed));
        let mut frames = late.video(&ok, at(0.0));
        assert_eq!(pull_all(frames.as_mut()), (Vec::new(), Pull::Failed));
        let mut pcm = late.audio(&ok, 4.0, sound);
        assert_eq!(
            read_all(pcm.as_mut(), 512, Duration::ZERO),
            (Vec::new(), Pull::Ended)
        );
        let mut pcm = late.audio(&bad, 4.0, sound);
        assert_eq!(
            read_all(pcm.as_mut(), 512, Duration::ZERO),
            (Vec::new(), Pull::Failed)
        );
        let mut pcm = late.audio(&ok, 0.0, sound);
        assert_eq!(
            read_all(pcm.as_mut(), 512, Duration::ZERO),
            (Vec::new(), Pull::Failed)
        );
    }

    /// Real ffmpeg from past the last frame, again and again (End pressed
    /// over and over): every decode ends, none fails. The race itself
    /// (output closed before the exit) is pinned deterministically by
    /// `a_decoder_closing_its_output_before_it_exits_is_judged_by_its_exit`;
    /// this keeps real ffmpeg in agreement at a cost the suite can carry.
    #[test]
    fn decodes_past_the_last_frame_always_end() {
        let Some(ffmpeg) = ffmpeg() else { return };
        let dir = tempfile::tempdir().unwrap();
        let video = write(dir.path(), "v.webm", FIXTURE);
        let ffmpeg = Arc::new(ffmpeg);
        let workers: Vec<_> = (0..2)
            .map(|_| {
                let (ffmpeg, video) = (ffmpeg.clone(), video.clone());
                std::thread::spawn(move || {
                    (0..25)
                        .filter(|_| {
                            let mut frames = ffmpeg.video(
                                &video,
                                VideoRequest {
                                    start: 6.0,
                                    width: 32,
                                    height: 18,
                                    fps: 10.0,
                                },
                            );
                            pull_all(frames.as_mut()) != (Vec::new(), Pull::Ended)
                        })
                        .count()
                })
            })
            .collect();
        let failed: usize = workers.into_iter().map(|w| w.join().unwrap()).sum();
        assert_eq!(failed, 0, "of 50 decodes from the end");
    }

    /// A seek past the end of a sound track shorter than its video
    /// (`short-audio.mkv`: six seconds of picture, three of sound) is the
    /// sound's end, not a failure that would silence the player.
    #[test]
    fn sound_from_past_its_end_drains() {
        let Some(ffmpeg) = ffmpeg() else { return };
        let dir = tempfile::tempdir().unwrap();
        let path = write(dir.path(), "short.mkv", SHORT_AUDIO);
        let format = PcmFormat {
            rate: 8000,
            channels: 1,
        };
        let mut pcm = ffmpeg.audio(&path, 4.0, format);
        assert_eq!(
            read_all(pcm.as_mut(), 512, Duration::ZERO),
            (Vec::new(), Pull::Ended)
        );
        let samples = decode_sound(&ffmpeg, &path, 0.0);
        let seconds = samples.len() as f64 / 8000.0;
        assert!(
            (seconds - 3.0).abs() < 0.1,
            "{seconds}s of sound from the start"
        );
    }

    /// A packet listing gives the newest keyframes' times from the first
    /// packet: flagless packets are keyframes, `F=0x0` ones are not.
    #[test]
    fn a_packet_scan_keeps_the_newest_keyframes() {
        let mut scan = KeyframeScan::default();
        for line in [
            "#tb 0: 1/1000",
            "#media_type 0: video",
            "0,        500,        500,      100,      916, 0x3f39d02f",
            "0,        600,        600,      100,      226, 0xf3c56ca7, F=0x0",
            "0,       1500,       1500,      100,      900, 0x00000000",
            "0,       2500,       2500,      100,      900, 0x00000000, F=0x1",
            "0,       3500,       3500,      100,      900, 0x00000000, S=1, 8",
            "0,       3600,       3600,      100,      900, 0x00000000, F=0x0",
            "1,       4500,       4500,      100,      900, 0x00000000",
            "garbage",
        ] {
            scan.line(line);
        }
        assert_eq!(Vec::from(scan.keyframes), vec![1.0, 2.0, 3.0]);
    }

    /// AVI packets carry no pts on keyframes when B-frames reorder them
    /// (framecrc prints `AV_NOPTS_VALUE`): their dts places them. A
    /// missing time after a real one never overflows.
    #[test]
    fn a_packet_scan_reads_missing_pts_by_dts() {
        let mut scan = KeyframeScan::default();
        for line in [
            "#tb 0: 1/10",
            "0,          0, -9223372036854775808,        1,     1195, 0x6f172319",
            "0,          1, -9223372036854775808,        1,      354, 0x176d9266, F=0x0",
            "0,          2,          2,        1,       55, 0x640816d2, F=0x0",
            "0,         10, -9223372036854775808,        1,     1100, 0x00000001",
            "0,         20, -9223372036854775808,        1,     1100, 0x00000002",
            "0,         21,         23,        1,       48, 0x45b31804, F=0x0",
        ] {
            scan.line(line);
        }
        assert_eq!(Vec::from(scan.keyframes), vec![0.0, 1.0, 2.0]);
        let mut scan = KeyframeScan::default();
        for line in [
            "#tb 0: 1/1000",
            "0,        500,        500,      100,      916, 0x3f39d02f",
            "0, -9223372036854775808, -9223372036854775808, 100, 900, 0x00000000",
            "0, -9223372036854775807, -9223372036854775807, 100, 900, 0x00000000",
            "0,       1500,       1500,      100,      900, 0x00000000",
        ] {
            scan.line(line);
        }
        assert_eq!(
            Vec::from(scan.keyframes),
            vec![0.0, 1.0],
            "no time, or one out of range, is no keyframe"
        );
    }

    /// Real ffmpeg on an AVI with B-frames cut in half: its keyframes have
    /// no pts, and the search still decodes only from the last of them.
    #[test]
    fn the_last_frame_of_a_cut_avi_costs_a_bounded_decode() {
        let Some(ffmpeg) = ffmpeg() else { return };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cut.avi");
        let made = Command::new(ffmpeg.binary().unwrap())
            .args(["-v", "error", "-nostdin", "-f", "lavfi", "-i"])
            .arg("testsrc=size=64x36:rate=10:duration=60")
            .args(["-c:v", "mpeg4", "-g", "10", "-bf", "2"])
            .arg(&path)
            .status()
            .is_ok_and(|s| s.success());
        if !made {
            eprintln!("skipped: this ffmpeg cannot make the file");
            return;
        }
        let bytes = std::fs::read(&path).unwrap();
        std::fs::write(&path, &bytes[..bytes.len() / 2]).unwrap();
        let before = ffmpeg.frames_decoded();
        let mut source = ffmpeg.last(
            &path,
            VideoRequest {
                start: 60.0,
                width: 16,
                height: 16,
                fps: 10.0,
            },
        );
        let (frames, end) = pull_all(&mut source);
        assert_eq!(end, Pull::Ended);
        let [frame] = frames.as_slice() else {
            panic!("one last frame: {frames:?}")
        };
        assert!(frame.pts > 20.0 && frame.pts < 40.0, "{frame:?}");
        let decoded = ffmpeg.frames_decoded() - before;
        assert!(decoded <= 25, "{decoded} frames decoded");
    }

    /// A search for the last frame dropped mid-way (a new seek) kills its
    /// child and starts no other.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_dropped_search_for_the_last_frame_kills_its_child() {
        let dir = tempfile::tempdir().unwrap();
        let stalled = stand_in(dir.path(), "stalled-decoder.sh");
        let video = write(dir.path(), "v.webm", FIXTURE);
        let source = stalled.last(
            &video,
            VideoRequest {
                start: 6.0,
                width: 16,
                height: 16,
                fps: 10.0,
            },
        );
        let slot = source.slot.clone();
        let pid = child_of(&slot);
        drop(source);
        wait_reaped(pid, "the search's child outlived it");
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(slot.pid(), None, "no further child");
    }

    /// The process id of `slot`'s child once it runs.
    fn child_of(slot: &Slot) -> u32 {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(pid) = slot.pid() {
                return pid;
            }
            assert!(Instant::now() < deadline, "the decoder never started");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Waits until `pid` is no longer this process's child (killed and
    /// reaped).
    #[cfg(target_os = "linux")]
    fn wait_reaped(pid: u32, why: &str) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while children().contains(&pid) {
            assert!(Instant::now() < deadline, "{why}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Children of dropped sources are gone: the source's own child, by
    /// its process id, is no longer this process's once the reader reaped
    /// it.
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
        let mut source = ffmpeg.frames(&video, request);
        // One frame read: the child runs, blocked on its full pipe.
        let deadline = Instant::now() + Duration::from_secs(20);
        while !matches!(source.pull(), Pull::Ready(_)) {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
        let pid = child_of(&source.slot);
        assert!(children().contains(&pid), "the decoder runs");
        // The player's wait can outlive the source for a moment; it must not
        // keep the reader (which reaps the child) blocked on a full channel.
        let _wait = source.ready();
        std::thread::sleep(Duration::from_millis(200));
        drop(source);
        wait_reaped(pid, "the child outlived its source");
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
        blocked_child_dies_with_its_source(|fifo| {
            let source = ffmpeg.frames(fifo, picture);
            (source.slot.clone(), Box::new(source))
        });
        blocked_child_dies_with_its_source(|fifo| {
            let source = ffmpeg.pcm(fifo, 0.0, sound);
            (source.slot.clone(), Box::new(source))
        });
    }

    /// A FIFO nobody writes, and a guard that lets its blocked reader go.
    #[cfg(target_os = "linux")]
    struct Fifo {
        path: PathBuf,
        _dir: tempfile::TempDir,
    }

    #[cfg(target_os = "linux")]
    impl Fifo {
        fn new() -> Self {
            use std::os::unix::ffi::OsStrExt as _;
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("never.webm");
            let name = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
            assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
            Self { path, _dir: dir }
        }
    }

    #[cfg(target_os = "linux")]
    impl Drop for Fifo {
        fn drop(&mut self) {
            use std::os::unix::fs::OpenOptionsExt as _;
            // Opening the write end lets a blocked reader see EOF.
            let _ = std::fs::OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&self.path);
        }
    }

    #[cfg(target_os = "linux")]
    fn blocked_child_dies_with_its_source(start: impl FnOnce(&Path) -> (Slot, Box<dyn Send>)) {
        let fifo = Fifo::new();
        let (slot, source) = start(&fifo.path);
        let pid = child_of(&slot);
        drop(source);
        wait_reaped(pid, "the blocked child outlived its source");
    }

    /// The process ids of this process's children (zombies included).
    #[cfg(target_os = "linux")]
    fn children() -> Vec<u32> {
        let mut found = Vec::new();
        for task in std::fs::read_dir("/proc/self/task")
            .into_iter()
            .flatten()
            .flatten()
        {
            let list = std::fs::read_to_string(task.path().join("children")).unwrap_or_default();
            found.extend(
                list.split_whitespace()
                    .filter_map(|p| p.parse::<u32>().ok()),
            );
        }
        found
    }

    const SHELL_FIFO: &str = "EXPLORER_GPUI_TEST_DECODER_FIFO";

    /// Not a test: the shell `a_decoder_dies_with_its_killed_shell` kills.
    /// It starts a decoder blocked on a FIFO, says its process id, and
    /// waits to be killed.
    #[test]
    #[ignore = "a helper process for a_decoder_dies_with_its_killed_shell"]
    fn a_shell_holding_a_blocked_decoder() {
        use std::io::Write as _;
        let Some(fifo) = std::env::var_os(SHELL_FIFO) else {
            return;
        };
        let Some(ffmpeg) = ffmpeg() else { return };
        let picture = VideoRequest {
            start: 0.0,
            width: 16,
            height: 16,
            fps: 10.0,
        };
        let source = ffmpeg.frames(Path::new(&fifo), picture);
        // On a line of its own: the harness has printed the test's name.
        println!("\nDECODER {}", child_of(&source.slot));
        let _ = std::io::stdout().flush();
        std::thread::sleep(Duration::from_secs(30));
    }

    /// A shell killed outright (SIGKILL: nothing of it runs again) takes
    /// its decoders with it, even one blocked on its input (a FIFO here,
    /// a stalled mount in life), which a closed pipe would never wake
    /// (`PR_SET_PDEATHSIG`).
    #[cfg(target_os = "linux")]
    #[test]
    fn a_decoder_dies_with_its_killed_shell() {
        use std::io::BufRead as _;
        if ffmpeg().is_none() {
            return;
        }
        struct Kill(Child);
        impl Drop for Kill {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let fifo = Fifo::new();
        let mut shell = Kill(
            Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "model::video::ffmpeg::tests::a_shell_holding_a_blocked_decoder",
                    "--ignored",
                    "--nocapture",
                    "--test-threads=1",
                ])
                .env(SHELL_FIFO, &fifo.path)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        let stdout = shell.0.stdout.take().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in std::io::BufReader::new(stdout)
                .lines()
                .map_while(Result::ok)
            {
                if let Some(pid) = line.strip_prefix("DECODER ") {
                    let _ = tx.send(pid.trim().parse::<u32>().unwrap());
                }
            }
        });
        let pid = rx
            .recv_timeout(Duration::from_secs(30))
            .expect("the shell started a decoder");
        let cmdline = |pid: u32| std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
        let ours = |pid: u32| {
            use std::os::unix::ffi::OsStrExt as _;
            let name = fifo.path.as_os_str().as_bytes();
            cmdline(pid).windows(name.len()).any(|w| w == name)
        };
        // Its command line can still be empty this early in its `exec` (#2580).
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !ours(pid) && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(ours(pid), "the decoder reads the FIFO");
        let _ = shell.0.kill();
        let _ = shell.0.wait();
        let alive = |pid: u32| {
            let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
            let state = stat
                .rsplit(')')
                .next()
                .and_then(|r| r.split_whitespace().next());
            ours(pid) && !matches!(state, None | Some("Z" | "X"))
        };
        let deadline = Instant::now() + Duration::from_secs(10);
        while alive(pid) {
            assert!(
                Instant::now() < deadline,
                "the blocked decoder outlived its killed shell"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// A probe stops when its player goes away, not at its deadline: its
    /// child is killed and reaped at once. The stand-in never finishes,
    /// like ffmpeg probing a file on a stalled mount.
    #[cfg(unix)]
    #[test]
    fn a_cancelled_probe_stops_at_once() {
        let dir = tempfile::tempdir().unwrap();
        // A link to the checked-in script, never a script written here
        // (a fresh executable can fail with ETXTBSY under parallel tests).
        let stand_in = dir.path().join("ffmpeg");
        let script =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/stalled-decoder.sh");
        std::os::unix::fs::symlink(&script, &stand_in).unwrap();
        let video = write(dir.path(), "v.webm", FIXTURE);
        let cancelled = Arc::new(AtomicBool::new(false));
        let player = Arc::clone(&cancelled);
        let leave = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            player.store(true, Ordering::SeqCst);
        });
        let started = Instant::now();
        let probed = Ffmpeg::at(&stand_in).probe(&video, &cancelled);
        leave.join().unwrap();
        assert_eq!(probed, Err(ProbeError::Cancelled));
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "stopped after {:?}, not at the deadline",
            started.elapsed()
        );
    }
}
