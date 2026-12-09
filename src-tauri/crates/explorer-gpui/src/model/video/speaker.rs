//! The real [`AudioSink`]: the default output device through cpal (ALSA on
//! Linux, Core Audio on macOS, WASAPI on Windows).
//!
//! A cpal stream is not `Send` on every platform, so each output owns a
//! thread that opens the device, asks for the sound in the device's own
//! rate and channel count, plays it and holds the stream until the output
//! is dropped. The callback never blocks: it reads what the source has,
//! applies the gain and fills the rest with silence. Only sound actually
//! played moves the clock ([`AudioOutput::played`]), so a stalled source
//! stalls the picture with it.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::{AudioOutput, AudioSink, OutputState, PcmFormat, PcmSource, Pull, SourceFactory};

/// The default output device.
pub struct Speaker;

struct Shared {
    /// Frames (samples per channel) played.
    frames: AtomicU64,
    rate: AtomicU32,
    /// `f32` bits.
    gain: AtomicU32,
    state: Mutex<OutputState>,
}

impl Shared {
    fn set(&self, state: OutputState) {
        let mut current = self.state.lock().unwrap();
        // A failure is final.
        if !matches!(*current, OutputState::Failed(_)) {
            *current = state;
        }
    }
}

struct Output {
    shared: Arc<Shared>,
    /// Dropped with the output: its thread then drops the stream.
    _stop: mpsc::Sender<()>,
}

impl AudioOutput for Output {
    fn played(&self) -> f64 {
        let rate = self.shared.rate.load(Ordering::SeqCst);
        if rate == 0 {
            return 0.0;
        }
        self.shared.frames.load(Ordering::SeqCst) as f64 / rate as f64
    }

    fn state(&self) -> OutputState {
        self.shared.state.lock().unwrap().clone()
    }

    fn set_gain(&self, gain: f32) {
        self.shared.gain.store(gain.to_bits(), Ordering::SeqCst);
    }
}

impl AudioSink for Speaker {
    fn open(&self, source: SourceFactory, gain: f32) -> Box<dyn AudioOutput> {
        let shared = Arc::new(Shared {
            frames: AtomicU64::new(0),
            rate: AtomicU32::new(0),
            gain: AtomicU32::new(gain.to_bits()),
            state: Mutex::new(OutputState::Starting),
        });
        let (stop, stopped) = mpsc::channel();
        let thread_shared = shared.clone();
        if let Err(e) = std::thread::Builder::new()
            .name("video-speaker".into())
            .spawn(move || run(source, &thread_shared, &stopped))
        {
            shared.set(OutputState::Failed(e.to_string()));
        }
        Box::new(Output {
            shared,
            _stop: stop,
        })
    }
}

fn run(source: SourceFactory, shared: &Arc<Shared>, stopped: &mpsc::Receiver<()>) {
    use cpal::traits::{DeviceTrait as _, HostTrait as _, StreamTrait as _};
    let host = cpal::default_host();
    let Some(device) = host.default_output_device() else {
        shared.set(OutputState::Failed("No audio output device".into()));
        return;
    };
    let config = match device.default_output_config() {
        Ok(config) => config,
        Err(e) => {
            shared.set(OutputState::Failed(e.to_string()));
            return;
        }
    };
    let format = PcmFormat {
        rate: config.sample_rate(),
        channels: config.channels(),
    };
    shared.rate.store(format.rate, Ordering::SeqCst);
    let source = source(format);
    let stream = match config.sample_format() {
        cpal::SampleFormat::F32 => build::<f32>(&device, config.into(), source, shared, format),
        cpal::SampleFormat::I16 => build::<i16>(&device, config.into(), source, shared, format),
        cpal::SampleFormat::U16 => build::<u16>(&device, config.into(), source, shared, format),
        cpal::SampleFormat::I32 => build::<i32>(&device, config.into(), source, shared, format),
        cpal::SampleFormat::U8 => build::<u8>(&device, config.into(), source, shared, format),
        cpal::SampleFormat::I8 => build::<i8>(&device, config.into(), source, shared, format),
        cpal::SampleFormat::F64 => build::<f64>(&device, config.into(), source, shared, format),
        other => Err(format!("Unsupported sample format {other}")),
    };
    let stream = match stream {
        Ok(stream) => stream,
        Err(e) => {
            shared.set(OutputState::Failed(e));
            return;
        }
    };
    if let Err(e) = stream.play() {
        shared.set(OutputState::Failed(e.to_string()));
        return;
    }
    // Held until the output is dropped (the sender goes away).
    let _ = stopped.recv();
    drop(stream);
}

fn build<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    mut source: Box<dyn PcmSource>,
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
            move |out: &mut [T], _| {
                scratch.resize(out.len(), 0.0);
                let gain = f32::from_bits(data.gain.load(Ordering::Relaxed));
                let (played, ended) = mix(&mut scratch, source.as_mut(), gain);
                for (o, s) in out.iter_mut().zip(&scratch) {
                    *o = T::from_sample(*s);
                }
                if played > 0 {
                    data.frames
                        .fetch_add(played as u64 / channels, Ordering::Relaxed);
                    data.set(OutputState::Playing);
                } else if let Some(failed) = ended {
                    data.set(if failed {
                        OutputState::Failed("The decoded audio could not be played".into())
                    } else {
                        OutputState::Drained
                    });
                }
            },
            move |error: cpal::Error| {
                // Under- and overruns are glitches, not failures.
                if !matches!(error.kind(), cpal::ErrorKind::Xrun) {
                    errors.set(OutputState::Failed(error.to_string()));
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
