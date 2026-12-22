//! The real [`AudioSink`]: the default output device through cpal (ALSA on
//! Linux, Core Audio on macOS, WASAPI on Windows).
//!
//! A cpal stream is not `Send` on every platform, so each output owns a
//! thread that opens the device once, in the device's own rate and channel
//! count, and holds the stream until the output is dropped. Sound comes and
//! goes through commands to that thread: a start builds the new source
//! there and plays the stream, a stop drops the source (killing its child)
//! and pauses it, so a seek or a resume never reopens the device.
//!
//! Each start or stop begins a new [`Session`] at once, on the caller's
//! thread, and marks the last one superseded: the callback plays no
//! superseded sound, so it goes silent before the thread drops it, and
//! [`AudioOutput::played`] restarts from 0 with the call. A period mixed
//! meanwhile counts on its own session, which nobody reads any more. The
//! callback never blocks: it reads what the source has, applies the gain and
//! fills the rest with silence. Only sound heard moves the clock: frames copied
//! to the device, less the device's latency (cpal's callback and playback
//! instants), so a stalled source stalls the picture with it.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use super::{AudioOutput, AudioSink, OutputState, PcmFormat, PcmSource, Pull, SourceFactory};
use crate::model::LockExt;

/// The default output device.
pub struct Speaker;

/// What one start or stop began: the sound's progress, written by the audio
/// callback alone.
#[derive(Default)]
struct Session {
    /// A later start or stop took its place: it is silent.
    superseded: AtomicBool,
    /// Frames (samples per channel) copied to the device.
    frames: AtomicU64,
    /// Its source ended and everything was played.
    drained: AtomicBool,
    failed: AtomicBool,
}

impl Session {
    /// Counts one period: `played` frames, and whether the sound is over
    /// (`Some(true)` when it failed).
    fn credit(&self, played: u64, ended: Option<bool>) {
        match ended {
            _ if played > 0 => {
                self.frames.fetch_add(played, Ordering::SeqCst);
            }
            Some(true) => self.failed.store(true, Ordering::SeqCst),
            Some(false) => self.drained.store(true, Ordering::SeqCst),
            None => {}
        }
    }

    fn state(&self) -> OutputState {
        if self.failed.load(Ordering::SeqCst) {
            OutputState::SoundFailed
        } else if self.drained.load(Ordering::SeqCst) {
            OutputState::Drained
        } else if self.frames.load(Ordering::SeqCst) > 0 {
            OutputState::Playing
        } else {
            OutputState::Starting
        }
    }
}

struct Sound {
    session: Arc<Session>,
    source: Box<dyn PcmSource>,
}

/// The open device, shared with its thread and callback.
struct Shared {
    rate: AtomicU32,
    /// The device's latency, seconds as `f64` bits.
    latency: AtomicU64,
    /// `f32` bits.
    gain: AtomicU32,
    /// Why the device is gone or unusable: final.
    failure: OnceLock<String>,
    sound: Mutex<Option<Sound>>,
}

impl Shared {
    fn fail(&self, reason: String) {
        let _ = self.failure.set(reason);
    }
}

/// Seconds heard of `frames` copied at `rate` with `latency` seconds still
/// between the copy and the speaker: never negative.
pub fn heard(frames: u64, rate: u32, latency: f64) -> f64 {
    if rate == 0 {
        return 0.0;
    }
    let latency = if latency.is_finite() {
        latency.max(0.0)
    } else {
        0.0
    };
    (frames as f64 / rate as f64 - latency).max(0.0)
}

enum Command {
    Start(Arc<Session>, SourceFactory),
    Stop,
}

struct Output {
    shared: Arc<Shared>,
    /// The current sound's, or the silence's since a stop.
    session: RefCell<Arc<Session>>,
    /// Dropped with the output: its thread then drops the stream.
    commands: mpsc::Sender<Command>,
}

impl Output {
    fn new(gain: f32) -> (Self, mpsc::Receiver<Command>) {
        let (commands, received) = mpsc::channel();
        let shared = Arc::new(Shared {
            rate: AtomicU32::new(0),
            latency: AtomicU64::new(0f64.to_bits()),
            gain: AtomicU32::new(gain.to_bits()),
            failure: OnceLock::new(),
            sound: Mutex::new(None),
        });
        let output = Self {
            shared,
            session: RefCell::default(),
            commands,
        };
        (output, received)
    }

    /// Begins a new session in place of the current one.
    fn supersede(&self) -> Arc<Session> {
        let session = Arc::<Session>::default();
        let old = self.session.replace(session.clone());
        old.superseded.store(true, Ordering::SeqCst);
        session
    }
}

impl AudioOutput for Output {
    fn start(&self, source: SourceFactory) {
        let _ = self.commands.send(Command::Start(self.supersede(), source));
    }

    fn stop(&self) {
        self.supersede();
        let _ = self.commands.send(Command::Stop);
    }

    fn played(&self) -> f64 {
        heard(
            self.progress(),
            self.shared.rate.load(Ordering::SeqCst),
            f64::from_bits(self.shared.latency.load(Ordering::SeqCst)),
        )
    }

    fn progress(&self) -> u64 {
        self.session.borrow().frames.load(Ordering::SeqCst)
    }

    fn state(&self) -> OutputState {
        match self.shared.failure.get() {
            Some(reason) => OutputState::Failed(reason.clone()),
            None => self.session.borrow().state(),
        }
    }

    fn set_gain(&self, gain: f32) {
        self.shared.gain.store(gain.to_bits(), Ordering::SeqCst);
    }
}

impl AudioSink for Speaker {
    fn open(&self, gain: f32) -> Box<dyn AudioOutput> {
        let (output, received) = Output::new(gain);
        let shared = output.shared.clone();
        if let Err(e) = std::thread::Builder::new()
            .name("video-speaker".into())
            .spawn(move || run(&shared, &received))
        {
            output.shared.fail(e.to_string());
        }
        Box::new(output)
    }
}

fn run(shared: &Arc<Shared>, commands: &mpsc::Receiver<Command>) {
    use cpal::traits::{DeviceTrait as _, HostTrait as _, StreamTrait as _};
    let host = cpal::default_host();
    let Some(device) = host.default_output_device() else {
        shared.fail("No audio output device".into());
        return;
    };
    let config = match device.default_output_config() {
        Ok(config) => config,
        Err(e) => {
            shared.fail(e.to_string());
            return;
        }
    };
    let format = PcmFormat {
        rate: config.sample_rate(),
        channels: config.channels(),
    };
    shared.rate.store(format.rate, Ordering::SeqCst);
    let stream = match config.sample_format() {
        cpal::SampleFormat::F32 => build::<f32>(&device, config.into(), shared, format),
        cpal::SampleFormat::I16 => build::<i16>(&device, config.into(), shared, format),
        cpal::SampleFormat::U16 => build::<u16>(&device, config.into(), shared, format),
        cpal::SampleFormat::I32 => build::<i32>(&device, config.into(), shared, format),
        cpal::SampleFormat::U8 => build::<u8>(&device, config.into(), shared, format),
        cpal::SampleFormat::I8 => build::<i8>(&device, config.into(), shared, format),
        cpal::SampleFormat::F64 => build::<f64>(&device, config.into(), shared, format),
        other => Err(format!("Unsupported sample format {other}")),
    };
    let stream = match stream {
        Ok(stream) => stream,
        Err(e) => {
            shared.fail(e);
            return;
        }
    };
    // Until the output is dropped (the sender goes away).
    while let Ok(command) = commands.recv() {
        match command {
            // Superseded before it ran: its source never starts.
            Command::Start(session, _) if session.superseded.load(Ordering::SeqCst) => {}
            Command::Start(session, source) => {
                let source = source(format);
                *shared.sound.lock_or_recover() = Some(Sound { session, source });
                if let Err(e) = stream.play() {
                    shared.fail(e.to_string());
                }
            }
            Command::Stop => {
                // Its child is killed here, off the audio callback.
                drop(shared.sound.lock_or_recover().take());
                let _ = stream.pause();
            }
        }
    }
    drop(stream);
    drop(shared.sound.lock_or_recover().take());
}

fn build<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    shared: &Arc<Shared>,
    format: PcmFormat,
) -> Result<cpal::Stream, String>
where
    T: cpal::SizedSample + cpal::FromSample<f32>,
{
    use cpal::traits::DeviceTrait as _;
    let (data, errors) = (shared.clone(), shared.clone());
    let mut scratch: Vec<f32> = Vec::new();
    let channels = format.channels.max(1) as u64;
    device
        .build_output_stream::<T, _, _>(
            config,
            move |out: &mut [T], info: &cpal::OutputCallbackInfo| {
                scratch.resize(out.len(), 0.0);
                scratch.fill(0.0);
                let gain = f32::from_bits(data.gain.load(Ordering::Relaxed));
                let stamp = info.timestamp();
                let latency = stamp.playback.duration_since(stamp.callback);
                data.latency
                    .store(latency.as_secs_f64().to_bits(), Ordering::Relaxed);
                // A busy lock (the thread swapping the sound) is a period
                // of silence, never a wait.
                if let Ok(mut sound) = data.sound.try_lock() {
                    let sound = sound.as_mut();
                    if let Some(Sound { session, source }) =
                        sound.filter(|s| !s.session.superseded.load(Ordering::SeqCst))
                    {
                        let (played, ended) = mix(&mut scratch, source.as_mut(), gain);
                        session.credit(played as u64 / channels, ended);
                    }
                }
                for (o, s) in out.iter_mut().zip(&scratch) {
                    *o = T::from_sample(*s);
                }
            },
            move |error: cpal::Error| {
                // Under- and overruns are glitches, not failures.
                if !matches!(error.kind(), cpal::ErrorKind::Xrun) {
                    errors.fail(error.to_string());
                }
            },
            Some(Duration::from_secs(2)),
        )
        .map_err(|e| e.to_string())
}

/// Fills `out` from `source` at `gain`, silence past what it has: the
/// samples it played, and whether the source is over (`Some(true)` when
/// it failed). Never blocks.
pub fn mix(out: &mut [f32], source: &mut dyn PcmSource, gain: f32) -> (usize, Option<bool>) {
    let gain = if gain.is_finite() {
        gain.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let mut filled = 0;
    let mut ended = None;
    while filled < out.len() {
        match source.read(&mut out[filled..]) {
            Pull::Ready(0) | Pull::Waiting => break,
            Pull::Ready(n) => filled += n,
            Pull::Ended => {
                ended = Some(false);
                break;
            }
            Pull::Failed => {
                ended = Some(true);
                break;
            }
        }
    }
    for sample in &mut out[..filled] {
        *sample = if sample.is_finite() {
            (*sample * gain).clamp(-1.0, 1.0)
        } else {
            0.0
        };
    }
    out[filled..].fill(0.0);
    (filled, ended)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Script(Vec<Pull<Vec<f32>>>);

    impl PcmSource for Script {
        fn read(&mut self, out: &mut [f32]) -> Pull<usize> {
            if self.0.is_empty() {
                return Pull::Waiting;
            }
            match self.0.remove(0) {
                Pull::Ready(samples) => {
                    let n = samples.len().min(out.len());
                    out[..n].copy_from_slice(&samples[..n]);
                    Pull::Ready(n)
                }
                Pull::Waiting => Pull::Waiting,
                Pull::Ended => Pull::Ended,
                Pull::Failed => Pull::Failed,
            }
        }
    }

    /// Sound counts once heard: what was copied to the device less what
    /// it still holds, never below zero.
    #[test]
    fn sound_counts_once_the_device_plays_it() {
        assert_eq!(heard(48_000, 48_000, 0.0), 1.0);
        assert_eq!(heard(48_000, 48_000, 0.25), 0.75);
        assert_eq!(heard(4_800, 48_000, 0.25), 0.0, "not heard yet");
        assert_eq!(heard(48_000, 0, 0.0), 0.0, "no device rate yet");
        assert_eq!(heard(48_000, 48_000, f64::NAN), 1.0);
    }

    /// A period mixed for a sound that a seek or stop superseded while it
    /// mixed counts for nothing: not on the new clock, not as its state.
    #[test]
    fn a_stale_period_never_credits_the_new_sound() {
        let (output, _commands) = Output::new(1.0);
        output.shared.rate.store(1000, Ordering::SeqCst);
        let old = output.supersede();
        old.credit(500, None);
        assert_eq!(output.played(), 0.5);
        let new = output.supersede();
        assert!(old.superseded.load(Ordering::SeqCst), "silent at once");
        assert_eq!(output.played(), 0.0, "a new sound starts its clock at 0");
        old.credit(500, None);
        assert_eq!(output.played(), 0.0, "the stale period is not heard");
        assert_eq!(output.state(), OutputState::Starting);
        old.credit(0, Some(false));
        assert_eq!(output.state(), OutputState::Starting, "no stale Drained");
        old.credit(0, Some(true));
        assert_eq!(output.state(), OutputState::Starting, "no stale Failed");
        new.credit(250, None);
        assert_eq!(output.played(), 0.25);
        assert_eq!(output.state(), OutputState::Playing);
        new.credit(50, Some(false));
        assert_eq!(output.state(), OutputState::Playing, "its last period");
        new.credit(0, Some(false));
        assert_eq!(output.state(), OutputState::Drained);
        output.stop();
        assert_eq!((output.played(), output.progress()), (0.0, 0));
    }

    /// A sound that fails ends with its session; a failed device is final.
    #[test]
    fn a_failed_sound_leaves_the_device_usable() {
        let (output, _commands) = Output::new(1.0);
        output.supersede().credit(0, Some(true));
        assert_eq!(output.state(), OutputState::SoundFailed);
        let second = output.supersede();
        assert_eq!(output.state(), OutputState::Starting);
        second.credit(100, None);
        assert_eq!(output.state(), OutputState::Playing);
        output.shared.fail("unplugged".into());
        output.supersede().credit(100, None);
        assert_eq!(output.state(), OutputState::Failed("unplugged".into()));
    }

    #[test]
    fn the_callback_plays_what_there_is_at_the_gain_and_pads_with_silence() {
        let mut source = Script(vec![
            Pull::Ready(vec![0.5, -0.5]),
            Pull::Ready(vec![2.0, f32::NAN]),
        ]);
        let mut out = [9.0f32; 6];
        assert_eq!(mix(&mut out, &mut source, 0.5), (4, None));
        assert_eq!(out, [0.25, -0.25, 1.0, 0.0, 0.0, 0.0]);
        // Muted: the clock still moves, nothing is heard.
        let mut source = Script(vec![Pull::Ready(vec![0.5; 4])]);
        let mut out = [1.0f32; 4];
        assert_eq!(mix(&mut out, &mut source, 0.0), (4, None));
        assert_eq!(out, [0.0; 4]);
        // An over source reports it once empty; a starving one is silence.
        let mut source = Script(vec![Pull::Ready(vec![0.1]), Pull::Ended]);
        let mut out = [1.0f32; 3];
        assert_eq!(mix(&mut out, &mut source, 1.0), (1, Some(false)));
        let mut source = Script(vec![Pull::Failed]);
        assert_eq!(mix(&mut out, &mut source, 1.0), (0, Some(true)));
        let mut source = Script(vec![]);
        assert_eq!(mix(&mut out, &mut source, f32::NAN), (0, None));
        assert_eq!(out, [0.0; 3]);
    }
}
