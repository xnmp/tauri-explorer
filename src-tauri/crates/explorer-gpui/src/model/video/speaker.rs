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
//! Each start or stop begins a new generation at once, on the caller's
//! thread: the callback plays and counts only the current generation's
//! sound, so a superseded source goes silent before the thread drops it,
//! and [`AudioOutput::played`] restarts from 0 with the call. The callback
//! never blocks: it reads what the source has, applies the gain and fills
//! the rest with silence. Only sound heard moves the clock: frames copied
//! to the device, less the device's latency (cpal's callback and playback
//! instants), so a stalled source stalls the picture with it.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::{AudioOutput, AudioSink, OutputState, PcmFormat, PcmSource, Pull, SourceFactory};
use crate::model::LockExt;

/// The default output device.
pub struct Speaker;

/// The sound a generation plays.
struct Sound {
    generation: u64,
    source: Box<dyn PcmSource>,
}

struct Shared {
    /// Bumped by every start and stop: only its sound is played.
    generation: AtomicU64,
    /// Frames (samples per channel) of the current sound copied to the
    /// device, tagged with their generation (see [`credit_frames`]).
    frames: AtomicU64,
    rate: AtomicU32,
    /// The device's latency, seconds as `f64` bits.
    latency: AtomicU64,
    /// `f32` bits.
    gain: AtomicU32,
    status: Mutex<Status>,
    sound: Mutex<Option<Sound>>,
}

/// The state of one generation's sound, or of the device.
struct Status {
    generation: u64,
    state: OutputState,
    /// A failed device is final; a failed sound ends with its generation.
    device_failed: bool,
}

/// Bits of the frame counter that tag its generation: a callback stale by
/// 2^24 generations is out of reach.
const FRAME_BITS: u32 = 40;
const FRAMES: u64 = (1 << FRAME_BITS) - 1;

fn tagged(generation: u64, frames: u64) -> u64 {
    (generation << FRAME_BITS) | (frames & FRAMES)
}

/// Adds `frames` to `counter` if it still counts `generation`: a period
/// mixed for a superseded sound never credits the new one's clock.
fn credit_frames(counter: &AtomicU64, generation: u64, frames: u64) -> bool {
    let tag = tagged(generation, 0) & !FRAMES;
    counter
        .try_update(Ordering::SeqCst, Ordering::SeqCst, |current| {
            // Saturates at 2^40 frames (eight months at 48 kHz) rather
            // than wrap into the tag.
            (current & !FRAMES == tag).then(|| {
                tagged(
                    generation,
                    (current & FRAMES).saturating_add(frames).min(FRAMES),
                )
            })
        })
        .is_ok()
}

impl Shared {
    fn new(gain: f32) -> Self {
        Self {
            generation: AtomicU64::new(0),
            frames: AtomicU64::new(0),
            rate: AtomicU32::new(0),
            latency: AtomicU64::new(0f64.to_bits()),
            gain: AtomicU32::new(gain.to_bits()),
            status: Mutex::new(Status {
                generation: 0,
                state: OutputState::Starting,
                device_failed: false,
            }),
            sound: Mutex::new(None),
        }
    }

    /// The device is gone or unusable: final.
    fn fail_device(&self, reason: String) {
        let mut status = self.status.lock_or_recover();
        status.device_failed = true;
        status.state = OutputState::Failed(reason);
    }

    /// A new generation: the current sound goes silent and the clock
    /// restarts.
    fn next_generation(&self) -> u64 {
        let mut status = self.status.lock_or_recover();
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        self.frames.store(tagged(generation, 0), Ordering::SeqCst);
        status.generation = generation;
        if !status.device_failed {
            status.state = OutputState::Starting;
        }
        generation
    }

    /// Credits one period mixed for `generation`'s sound: `played` frames,
    /// and whether the sound is over (`Some(true)` when it failed). A
    /// period of a superseded generation counts for nothing.
    fn credit(&self, generation: u64, played: u64, ended: Option<bool>) {
        let state = if played > 0 {
            if !credit_frames(&self.frames, generation, played) {
                return;
            }
            OutputState::Playing
        } else {
            match ended {
                Some(true) => OutputState::SoundFailed,
                Some(false) => OutputState::Drained,
                None => return,
            }
        };
        let mut status = self.status.lock_or_recover();
        if status.generation == generation && !status.device_failed {
            status.state = state;
        }
    }

    fn progress(&self) -> u64 {
        self.frames.load(Ordering::SeqCst) & FRAMES
    }

    fn played(&self) -> f64 {
        heard(
            self.progress(),
            self.rate.load(Ordering::SeqCst),
            f64::from_bits(self.latency.load(Ordering::SeqCst)),
        )
    }

    fn state(&self) -> OutputState {
        self.status.lock_or_recover().state.clone()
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
    Start(u64, SourceFactory),
    Stop,
}

struct Output {
    shared: Arc<Shared>,
    /// Dropped with the output: its thread then drops the stream.
    commands: mpsc::Sender<Command>,
}

impl AudioOutput for Output {
    fn start(&self, source: SourceFactory) {
        let generation = self.shared.next_generation();
        let _ = self.commands.send(Command::Start(generation, source));
    }

    fn stop(&self) {
        self.shared.next_generation();
        let _ = self.commands.send(Command::Stop);
    }

    fn played(&self) -> f64 {
        self.shared.played()
    }

    fn progress(&self) -> u64 {
        self.shared.progress()
    }

    fn state(&self) -> OutputState {
        self.shared.state()
    }

    fn set_gain(&self, gain: f32) {
        self.shared.gain.store(gain.to_bits(), Ordering::SeqCst);
    }
}

impl AudioSink for Speaker {
    fn open(&self, gain: f32) -> Box<dyn AudioOutput> {
        let shared = Arc::new(Shared::new(gain));
        let (commands, received) = mpsc::channel();
        let thread_shared = shared.clone();
        if let Err(e) = std::thread::Builder::new()
            .name("video-speaker".into())
            .spawn(move || run(&thread_shared, &received))
        {
            shared.fail_device(e.to_string());
        }
        Box::new(Output { shared, commands })
    }
}

fn run(shared: &Arc<Shared>, commands: &mpsc::Receiver<Command>) {
    use cpal::traits::{DeviceTrait as _, HostTrait as _, StreamTrait as _};
    let host = cpal::default_host();
    let Some(device) = host.default_output_device() else {
        shared.fail_device("No audio output device".into());
        return;
    };
    let config = match device.default_output_config() {
        Ok(config) => config,
        Err(e) => {
            shared.fail_device(e.to_string());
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
            shared.fail_device(e);
            return;
        }
    };
    // Until the output is dropped (the sender goes away).
    while let Ok(command) = commands.recv() {
        let current = shared.generation.load(Ordering::SeqCst);
        match command {
            // Superseded before it ran: its source never starts.
            Command::Start(generation, _) if generation != current => {}
            Command::Start(generation, source) => {
                let source = source(format);
                *shared.sound.lock_or_recover() = Some(Sound { generation, source });
                if let Err(e) = stream.play() {
                    shared.fail_device(e.to_string());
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
                    let current = data.generation.load(Ordering::SeqCst);
                    if let Some(sound) = sound.as_mut().filter(|s| s.generation == current) {
                        let (played, ended) = mix(&mut scratch, sound.source.as_mut(), gain);
                        // Credited to the generation it was mixed for: a
                        // stop or seek during the mix voids it.
                        data.credit(sound.generation, played as u64 / channels, ended);
                    }
                }
                for (o, s) in out.iter_mut().zip(&scratch) {
                    *o = T::from_sample(*s);
                }
            },
            move |error: cpal::Error| {
                // Under- and overruns are glitches, not failures.
                if !matches!(error.kind(), cpal::ErrorKind::Xrun) {
                    errors.fail_device(error.to_string());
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

    fn playing(shared: &Shared) -> f64 {
        shared.rate.store(1000, Ordering::SeqCst);
        shared.played()
    }

    /// A period mixed for a sound that a seek or stop superseded while it
    /// mixed counts for nothing: not on the new clock, not as its state.
    #[test]
    fn a_stale_period_never_credits_the_new_sound() {
        let shared = Shared::new(1.0);
        let old = shared.next_generation();
        shared.credit(old, 500, None);
        assert_eq!(playing(&shared), 0.5);
        let new = shared.next_generation();
        assert_eq!(playing(&shared), 0.0, "a new sound starts its clock at 0");
        shared.credit(old, 500, None);
        assert_eq!(playing(&shared), 0.0, "the stale period is not heard");
        assert_eq!(shared.state(), OutputState::Starting);
        shared.credit(old, 0, Some(false));
        assert_eq!(shared.state(), OutputState::Starting, "no stale Drained");
        shared.credit(old, 0, Some(true));
        assert_eq!(shared.state(), OutputState::Starting, "no stale Failed");
        shared.credit(new, 250, None);
        assert_eq!(playing(&shared), 0.25);
        assert_eq!(shared.state(), OutputState::Playing);
    }

    /// The frame count saturates; it never carries into the generation.
    #[test]
    fn the_frame_count_saturates_below_its_tag() {
        let counter = AtomicU64::new(tagged(7, FRAMES - 5));
        assert!(credit_frames(&counter, 7, 10));
        assert_eq!(counter.load(Ordering::SeqCst), tagged(7, FRAMES));
        assert!(credit_frames(&counter, 7, 1), "still its generation's");
        assert!(!credit_frames(&counter, 8, 1));
    }

    /// A sound that fails ends with its generation; a failed device is
    /// final.
    #[test]
    fn a_failed_sound_leaves_the_device_usable() {
        let shared = Shared::new(1.0);
        let first = shared.next_generation();
        shared.credit(first, 0, Some(true));
        assert_eq!(shared.state(), OutputState::SoundFailed);
        let second = shared.next_generation();
        assert_eq!(shared.state(), OutputState::Starting);
        shared.credit(second, 100, None);
        assert_eq!(shared.state(), OutputState::Playing);
        shared.fail_device("unplugged".into());
        let third = shared.next_generation();
        shared.credit(third, 100, None);
        assert_eq!(shared.state(), OutputState::Failed("unplugged".into()));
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
