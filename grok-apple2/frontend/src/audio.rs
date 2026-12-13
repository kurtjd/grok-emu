use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use grok_apple2_core::{Apple2, settings};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

/// The fully-assembled emulator.
pub type Machine = Apple2<'static>;

const SAMPLE_VOLUME: f32 = 0.5;
/// Cap the audio ring buffer so it can't grow unbounded if the output stream stalls.
const AUDIO_BUF_MAX: usize = settings::SAMPLE_RATE as usize / 4; // ~250ms of samples
/// One-pole DC-blocker feedback coefficient. The speaker emits an absolute
/// polarity level (±SAMPLE_VOLUME), so silence sits at a constant DC offset; a
/// real Apple II speaker is AC-coupled and can't hold that. This high-pass lets
/// a held level decay toward zero (cutoff ~35 Hz at 44.1 kHz), so silence is
/// truly silent and a momentary ring underrun can't step against a DC bias.
const DC_BLOCK_R: f32 = 0.995;

/// Pushes square-wave samples produced by the emulator into a ring buffer that
/// the cpal output stream drains on its own thread.
pub struct CpalAudio {
    ring: Arc<Mutex<VecDeque<f32>>>,
    // Emulation speed factor (1 = normal, N = Nx fast-forward), shared with the
    // app. At Nx the emulator produces N samples for every one the output
    // consumes, so `push_samples` keeps only every Nth: the ring fills at the
    // normal rate while spanning Nx the emulated time, giving sped-up "chipmunk"
    // playback instead of overrunning the ring.
    speed: Arc<AtomicU32>,
}

impl CpalAudio {
    /// Push a frame's worth of square-wave polarity samples into the ring buffer
    /// that the cpal output stream drains on its own thread.
    pub fn push_samples(&mut self, samples: &[bool]) {
        self.push_with_stride(samples, self.speed.load(Ordering::Relaxed).max(1) as usize);
    }

    pub fn push_step_samples(&mut self, samples: &[bool]) {
        self.push_with_stride(samples, 1);
    }

    pub fn clear(&mut self) {
        self.ring.lock().unwrap().clear();
    }

    fn push_with_stride(&mut self, samples: &[bool], stride: usize) {
        // Keep every `stride`th sample: at 1x that's all of them; at Nx it drops
        // the extra samples fast-forward produces so playback speeds up in pitch
        // rather than flooding the ring. A square-wave beeper doesn't care about
        // the sub-sample jitter this adds at frame boundaries.
        let mut ring = self.ring.lock().unwrap();
        let room = AUDIO_BUF_MAX.saturating_sub(ring.len());
        ring.extend(
            samples
                .iter()
                .step_by(stride)
                .take(room)
                .map(|&high| if high { SAMPLE_VOLUME } else { -SAMPLE_VOLUME }),
        );
    }
}

/// Tracks discarded samples in the core's cumulative, per-frame audio buffer.
#[derive(Default)]
pub struct FrameAudioCursor {
    skipped: usize,
}

impl FrameAudioCursor {
    pub fn discard_before(&mut self, frame_cycle: u16) {
        // The core resets the sample clock each frame and uses this integer clock divider.
        let cycles_per_sample = (settings::CPU_CLK_SPEED / settings::SAMPLE_RATE) as usize;
        self.skipped = usize::from(frame_cycle) / cycles_per_sample;
    }

    pub fn take_remaining<'a>(&mut self, samples: &'a [bool]) -> &'a [bool] {
        let start = std::mem::take(&mut self.skipped);
        samples
            .get(start..)
            .expect("audio cursor must remain within the frame's sample buffer")
    }
}

fn build_stream<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    ring: Arc<Mutex<VecDeque<f32>>>,
    muted: Arc<AtomicBool>,
) -> cpal::Stream
where
    T: cpal::SizedSample + cpal::FromSample<f32>,
{
    let channels = config.channels as usize;
    // DC-blocker state (x[n-1], y[n-1]) and the last popped sample, held across
    // callbacks. `last_popped` conceals a momentary ring underrun by repeating
    // the current level instead of snapping to 0.0 (which would click).
    let mut last_in = 0.0f32;
    let mut last_out = 0.0f32;
    let mut last_popped = 0.0f32;
    device
        .build_output_stream(
            config,
            move |out: &mut [T], _: &cpal::OutputCallbackInfo| {
                let mut ring = ring.lock().unwrap();
                let muted = muted.load(Ordering::Relaxed);
                for frame in out.chunks_mut(channels) {
                    // Drain the ring even when muted so it stays in sync with the
                    // emulator. On underrun, hold the last level rather than
                    // jumping to 0.0.
                    let x = ring.pop_front().unwrap_or(last_popped);
                    last_popped = x;

                    // One-pole high-pass (DC blocker): y = x - x_prev + R*y_prev.
                    // Removes the constant DC offset the beeper leaves during
                    // silence so it decays to zero instead of clicking.
                    let y = x - last_in + DC_BLOCK_R * last_out;
                    last_in = x;
                    last_out = y;

                    let sample = T::from_sample(if muted { 0.0 } else { y });
                    frame.fill(sample);
                }
            },
            |err| eprintln!("audio stream error: {err}"),
            None,
        )
        .expect("failed to build audio output stream")
}

/// Open the default output device and start streaming from the returned
/// `CpalAudio` sink. The `cpal::Stream` must be kept alive to keep playing. The
/// returned `Arc<AtomicBool>` mutes the output when set; it lives in the output
/// stream (built once) so muting persists across emulator power cycles. The
/// returned `Arc<AtomicU32>` is the emulation speed factor (1 = normal); it lives
/// in the sink, so a power cycle must reattach it to the rebuilt `CpalAudio`.
pub fn init_audio() -> (CpalAudio, cpal::Stream, Arc<AtomicBool>, Arc<AtomicU32>) {
    let ring = Arc::new(Mutex::new(VecDeque::new()));
    let muted = Arc::new(AtomicBool::new(false));
    let speed = Arc::new(AtomicU32::new(1));

    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .expect("no output audio device available");

    let default_cfg = device
        .default_output_config()
        .expect("no default output audio config");

    // Request the core's native sample rate. The device's default channel count
    // is kept so we don't fight the backend over channel layout.
    let config = cpal::StreamConfig {
        channels: default_cfg.channels(),
        sample_rate: cpal::SampleRate(settings::SAMPLE_RATE),
        buffer_size: cpal::BufferSize::Default,
    };

    let stream = match default_cfg.sample_format() {
        cpal::SampleFormat::F32 => {
            build_stream::<f32>(&device, &config, ring.clone(), muted.clone())
        }

        cpal::SampleFormat::I16 => {
            build_stream::<i16>(&device, &config, ring.clone(), muted.clone())
        }
        cpal::SampleFormat::U16 => {
            build_stream::<u16>(&device, &config, ring.clone(), muted.clone())
        }
        other => panic!("unsupported audio sample format: {other:?}"),
    };
    stream.play().expect("failed to start audio stream");

    (
        CpalAudio {
            ring,
            speed: speed.clone(),
        },
        stream,
        muted,
        speed,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_steps_discard_earlier_samples_without_replaying_them_on_frame_completion() {
        let mut machine = Apple2::new([0xea; 0x3000], [0; 0x800]);
        machine.reset();
        let mut cursor = FrameAudioCursor::default();
        let divider = settings::CPU_CLK_SPEED / settings::SAMPLE_RATE;
        for _ in 0..divider * 3 {
            machine.step_cycle();
        }
        cursor.discard_before(machine.frame_cycle());
        while !machine.step_cycle() {}
        let frame = machine.render_frame();
        assert_eq!(
            cursor.take_remaining(frame.audio).len(),
            frame.audio.len() - 3
        );
        while !machine.step_cycle() {}
        let frame = machine.render_frame();
        assert_eq!(cursor.take_remaining(frame.audio).len(), frame.audio.len());
        cursor.discard_before(100);
        cursor.discard_before(0);
        assert_eq!(cursor.take_remaining(frame.audio).len(), frame.audio.len());
    }

    #[test]
    fn frame_step_audio_is_not_fast_forwarded_and_pause_clears_queued_samples() {
        let ring = Arc::new(Mutex::new(VecDeque::new()));
        let mut audio = CpalAudio {
            ring: ring.clone(),
            speed: Arc::new(AtomicU32::new(4)),
        };
        let samples = [true, false, true, false, true, false, true, false];
        audio.push_samples(&samples);
        assert_eq!(ring.lock().unwrap().len(), 2);
        audio.clear();
        assert!(ring.lock().unwrap().is_empty());
        audio.push_step_samples(&samples);
        assert_eq!(ring.lock().unwrap().len(), samples.len());
    }
}
