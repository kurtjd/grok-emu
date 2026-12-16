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

struct SampleRateConverter {
    source_rate: u64,
    output_rate: u64,
    phase: u64,
    last_sample: f32,
}

impl SampleRateConverter {
    fn new(source_rate: u32, output_rate: u32) -> Self {
        Self {
            source_rate: u64::from(source_rate),
            output_rate: u64::from(output_rate),
            phase: u64::from(output_rate),
            last_sample: 0.0,
        }
    }

    fn next_sample(&mut self, input: &mut VecDeque<f32>) -> f32 {
        // Hold source levels on the device clock, retaining fractional phase across callbacks.
        while self.phase >= self.output_rate {
            self.last_sample = input.pop_front().unwrap_or(self.last_sample);
            self.phase -= self.output_rate;
        }
        self.phase += self.source_rate;
        self.last_sample
    }
}

fn build_stream<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    ring: Arc<Mutex<VecDeque<f32>>>,
    muted: Arc<AtomicBool>,
) -> Result<cpal::Stream, cpal::BuildStreamError>
where
    T: cpal::SizedSample + cpal::FromSample<f32>,
{
    let channels = config.channels as usize;
    let mut samples = SampleRateConverter::new(settings::SAMPLE_RATE, config.sample_rate.0);
    let dc_block_r = DC_BLOCK_R.powf(settings::SAMPLE_RATE as f32 / config.sample_rate.0 as f32);
    // Keep the DC-blocker state across callbacks and its cutoff stable across device rates.
    let mut last_in = 0.0f32;
    let mut last_out = 0.0f32;
    device.build_output_stream(
        config,
        move |out: &mut [T], _: &cpal::OutputCallbackInfo| {
            let mut ring = ring.lock().unwrap();
            let muted = muted.load(Ordering::Relaxed);
            for frame in out.chunks_mut(channels) {
                // Drain the ring even when muted so it stays in sync with the
                // emulator. On underrun, hold the last level rather than
                // jumping to 0.0.
                let x = samples.next_sample(&mut ring);

                // One-pole high-pass (DC blocker): y = x - x_prev + R*y_prev.
                // Removes the constant DC offset the beeper leaves during
                // silence so it decays to zero instead of clicking.
                let y = x - last_in + dc_block_r * last_out;
                last_in = x;
                last_out = y;

                let sample = T::from_sample(if muted { 0.0 } else { y });
                frame.fill(sample);
            }
        },
        |err| eprintln!("audio stream error: {err}"),
        None,
    )
}

/// Open the default output device and start streaming from the returned
/// `CpalAudio` sink. The `cpal::Stream` must be kept alive to keep playing.
/// The device's default format is used, resampling core-rate samples in the callback.
/// The returned `Arc<AtomicBool>` mutes the output when set; it lives in the output
/// stream (built once) so muting persists across emulator power cycles. The
/// returned `Arc<AtomicU32>` is the emulation speed factor (1 = normal); it lives
/// in the sink, so a power cycle must reattach it to the rebuilt `CpalAudio`.
pub fn init_audio() -> Result<(CpalAudio, cpal::Stream, Arc<AtomicBool>, Arc<AtomicU32>), String> {
    let ring = Arc::new(Mutex::new(VecDeque::new()));
    let muted = Arc::new(AtomicBool::new(false));
    let speed = Arc::new(AtomicU32::new(1));

    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .ok_or_else(|| "No output audio device available".to_owned())?;

    let default_cfg = device
        .default_output_config()
        .map_err(|error| format!("Failed to query default output audio configuration: {error}"))?;
    let config = default_cfg.config();

    let stream = match default_cfg.sample_format() {
        cpal::SampleFormat::I8 => build_stream::<i8>(&device, &config, ring.clone(), muted.clone()),
        cpal::SampleFormat::I16 => {
            build_stream::<i16>(&device, &config, ring.clone(), muted.clone())
        }
        cpal::SampleFormat::I24 => {
            build_stream::<cpal::I24>(&device, &config, ring.clone(), muted.clone())
        }
        cpal::SampleFormat::I32 => {
            build_stream::<i32>(&device, &config, ring.clone(), muted.clone())
        }
        cpal::SampleFormat::I64 => {
            build_stream::<i64>(&device, &config, ring.clone(), muted.clone())
        }
        cpal::SampleFormat::U8 => build_stream::<u8>(&device, &config, ring.clone(), muted.clone()),
        cpal::SampleFormat::U16 => {
            build_stream::<u16>(&device, &config, ring.clone(), muted.clone())
        }
        cpal::SampleFormat::U32 => {
            build_stream::<u32>(&device, &config, ring.clone(), muted.clone())
        }
        cpal::SampleFormat::U64 => {
            build_stream::<u64>(&device, &config, ring.clone(), muted.clone())
        }
        cpal::SampleFormat::F32 => {
            build_stream::<f32>(&device, &config, ring.clone(), muted.clone())
        }
        cpal::SampleFormat::F64 => {
            build_stream::<f64>(&device, &config, ring.clone(), muted.clone())
        }
        other => return Err(format!("Unsupported audio sample format: {other:?}")),
    }
    .map_err(|error| {
        format!(
            "Failed to build audio output stream at {} Hz ({:?}): {error}",
            config.sample_rate.0,
            default_cfg.sample_format()
        )
    })?;
    stream
        .play()
        .map_err(|error| format!("Failed to start audio output stream: {error}"))?;
    println!(
        "Audio output: {} Hz, {} channels, {:?}",
        config.sample_rate.0,
        config.channels,
        default_cfg.sample_format()
    );

    Ok((
        CpalAudio {
            ring,
            speed: speed.clone(),
        },
        stream,
        muted,
        speed,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_rate_output_preserves_samples_and_holds_during_underruns() {
        let mut samples = SampleRateConverter::new(44_100, 44_100);
        let mut input = VecDeque::new();
        assert_eq!(samples.next_sample(&mut input), 0.0);
        input.extend([0.25, -0.5, 0.5]);
        let output: Vec<_> = (0..3).map(|_| samples.next_sample(&mut input)).collect();
        assert_eq!(output, [0.25, -0.5, 0.5]);
        assert!(input.is_empty());
        assert_eq!(samples.next_sample(&mut input), 0.5);
        input.push_back(-0.25);
        assert_eq!(samples.next_sample(&mut input), -0.25);
    }

    #[test]
    fn device_rate_conversion_preserves_timing_across_callback_boundaries() {
        for output_rate in [48_000, 96_000, 22_050] {
            let mut samples = SampleRateConverter::new(settings::SAMPLE_RATE, output_rate);
            let mut input: VecDeque<_> = (0..settings::SAMPLE_RATE * 2)
                .map(|index| index as f32)
                .collect();
            let mut output_frame = 0u32;
            for frames in [137, output_rate - 137] {
                for _ in 0..frames {
                    let expected = (u64::from(output_frame) * u64::from(settings::SAMPLE_RATE)
                        / u64::from(output_rate)) as f32;
                    assert_eq!(
                        samples.next_sample(&mut input),
                        expected,
                        "{output_rate} Hz, output frame {output_frame}"
                    );
                    output_frame += 1;
                }
            }
            assert_eq!(
                samples.next_sample(&mut input),
                settings::SAMPLE_RATE as f32
            );
        }
    }

    #[test]
    #[ignore = "requires an actual default audio output device"]
    fn default_output_device_accepts_frontend_stream() {
        let (_audio, _stream, _muted, _speed) = init_audio().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(100));
    }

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
