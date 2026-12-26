//! One bounded single-producer/single-consumer queue per stream. Both ends
//! commit whole interleaved frames. Only the callback writes the meters.

use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
};
use std::time::Duration;

use cpal::Sample;
use kira::backend::cpal::cpal;
use rtrb::{Consumer, Producer, RingBuffer};

// Dispatch once when opening the device. Both Kira and raw streams
// support the same hardware formats.
macro_rules! with_format {
    ($format:expr, $build:ident) => {{
        use cpal::SampleFormat;
        match $format {
            SampleFormat::F32 => $build!(f32),
            SampleFormat::F64 => $build!(f64),
            SampleFormat::I8 => $build!(i8),
            SampleFormat::I16 => $build!(i16),
            SampleFormat::I24 => $build!(cpal::I24),
            SampleFormat::I32 => $build!(i32),
            SampleFormat::I64 => $build!(i64),
            SampleFormat::U8 => $build!(u8),
            SampleFormat::U16 => $build!(u16),
            SampleFormat::U24 => $build!(cpal::U24),
            SampleFormat::U32 => $build!(u32),
            SampleFormat::U64 => $build!(u64),
            _ => Err(Error::new(ErrorKind::UnsupportedConfig))?,
        }
    }};
}
pub(super) use with_format;

pub(super) fn encode<T: cpal::SizedSample + cpal::FromSample<f32>>(sample: f32) -> T {
    // dasp's integer conversions (especially I24) require [-1, 1).
    T::from_sample(if T::FORMAT.is_float() {
        sample
    } else {
        sample.min(1.0_f32.next_down())
    })
}

enum End {
    Input(Consumer<f32>),
    Output(Producer<f32>),
}

pub(super) struct Queue {
    end: End,
    stats: Arc<Stats>,
}

struct Stats {
    // Pack each peak/RMS pair into one atomic so the two readings agree.
    levels: Vec<AtomicU64>,
    frames: AtomicU64,
    missed: AtomicU64,
    playback_pending: AtomicBool,
}

impl Queue {
    pub(super) fn read(&mut self, dst: &mut [f32]) -> usize {
        let End::Input(rx) = &mut self.end else {
            return 0;
        };
        let channels = self.stats.levels.len();
        let n = dst.len() / channels * channels;
        rx.pop_partial_slice(&mut dst[..n]).0.len() / channels
    }

    pub(super) fn write(&mut self, src: &[f32]) -> usize {
        let End::Output(tx) = &mut self.end else {
            return 0;
        };
        let channels = self.stats.levels.len();
        let n = src.len() / channels * channels;
        tx.push_partial_slice(&src[..n]).0.len() / channels
    }

    pub(super) fn queued_frames(&self) -> usize {
        let samples = match &self.end {
            End::Input(rx) => rx.slots(),
            End::Output(tx) => tx.buffer().capacity() - tx.slots(),
        };
        samples / self.stats.levels.len()
    }

    pub(super) fn drained(&self) -> bool {
        self.queued_frames() == 0 && !self.stats.playback_pending.load(Relaxed)
    }

    pub(super) fn levels(&self) -> Vec<(f32, f32)> {
        self.stats
            .levels
            .iter()
            .map(|pair| {
                let bits = pair.load(Relaxed);
                (
                    f32::from_bits((bits >> 32) as u32),
                    f32::from_bits(bits as u32),
                )
            })
            .collect()
    }

    pub(super) fn frames(&self) -> u64 {
        self.stats.frames.load(Relaxed)
    }

    pub(super) fn dropped_frames(&self) -> u64 {
        match self.end {
            End::Input(_) => self.stats.missed.load(Relaxed),
            End::Output(_) => 0,
        }
    }

    pub(super) fn silent_frames(&self) -> u64 {
        match self.end {
            End::Output(_) => self.stats.missed.load(Relaxed),
            End::Input(_) => 0,
        }
    }
}

struct Meter {
    stats: Arc<Stats>,
    // Peak and sum of squares per channel for this callback.
    sums: Vec<(f32, f64)>,
}

impl Meter {
    fn new(channels: usize, end: End) -> (Queue, Self) {
        let stats = Arc::new(Stats {
            levels: (0..channels).map(|_| AtomicU64::new(0)).collect(),
            frames: AtomicU64::new(0),
            missed: AtomicU64::new(0),
            playback_pending: AtomicBool::new(false),
        });
        let queue = Queue {
            end,
            stats: stats.clone(),
        };
        (
            queue,
            Self {
                stats,
                sums: vec![(0., 0.); channels],
            },
        )
    }

    fn sample(&mut self, index: usize, x: f32) -> f32 {
        let channels = self.sums.len();
        let (peak, sum) = &mut self.sums[index % channels];
        *peak = peak.max(x.abs());
        *sum += f64::from(x) * f64::from(x);
        x
    }

    fn publish(&mut self, frames: usize, missed: usize) {
        if frames == 0 {
            return;
        }
        for (sum, pair) in self.sums.iter_mut().zip(&self.stats.levels) {
            let (peak, energy) = std::mem::take(sum);
            let rms = (energy / frames as f64).sqrt() as f32;
            pair.store(
                (u64::from(peak.to_bits()) << 32) | u64::from(rms.to_bits()),
                Relaxed,
            );
        }
        self.stats.frames.fetch_add(frames as u64, Relaxed);
        self.stats.missed.fetch_add(missed as u64, Relaxed);
    }
}

pub(super) fn input<T>(
    channels: usize,
    capacity_frames: usize,
) -> (
    Queue,
    impl FnMut(&[T], &cpal::InputCallbackInfo) + Send + 'static,
)
where
    T: Sample + 'static,
    f32: cpal::FromSample<T>,
{
    let (mut tx, rx) = RingBuffer::new(channels * capacity_frames);
    let (queue, mut meter) = Meter::new(channels, End::Input(rx));
    (queue, move |data, _| {
        let frames = data.len() / channels;
        let n = frames * channels;
        let mut samples = data[..n].iter().enumerate().map(|(i, &x)| {
            let x = f32::from_sample(x);
            meter.sample(i, if x.is_finite() { x } else { 0. })
        });
        let written = tx
            .write_chunk_uninit(n.min(tx.slots()))
            .map_or(0, |chunk| chunk.fill_from_iter(&mut samples));
        // A full queue must not freeze a level meter that never reads PCM.
        samples.for_each(drop);
        meter.publish(frames, frames - written / channels);
    })
}

pub(super) fn output<T>(
    channels: usize,
    capacity_frames: usize,
    sample_rate: u32,
) -> (
    Queue,
    impl FnMut(&mut [T], &cpal::OutputCallbackInfo) + Send + 'static,
)
where
    T: cpal::SizedSample + cpal::FromSample<f32> + 'static,
{
    let (tx, mut rx) = RingBuffer::new(channels * capacity_frames);
    let (queue, mut meter) = Meter::new(channels, End::Output(tx));
    let mut playback_end = cpal::StreamInstant::ZERO;
    (queue, move |data, info| {
        let frames = data.len() / channels;
        let n = (frames * channels).min(rx.slots());
        let mut read = 0;
        if let Ok(chunk) = rx.read_chunk(n) {
            let time = info.timestamp();
            if n > 0 {
                // Only count the supplied frames, excluding underrun padding.
                let duration =
                    Duration::from_secs_f64((n / channels) as f64 / f64::from(sample_rate));
                let end = time.playback.checked_add(duration).unwrap_or(time.playback);
                playback_end = playback_end.max(end);
            }
            // Publish before releasing the chunk. A producer that sees an
            // empty queue via slots() also observes this pending flag.
            meter
                .stats
                .playback_pending
                .store(time.callback < playback_end, Relaxed);
            for (i, x) in chunk.into_iter().enumerate() {
                let sample = if x.is_finite() { x.clamp(-1., 1.) } else { 0. };
                data[i] = encode(meter.sample(i, sample));
            }
            read = n;
        }
        data[read..].fill(T::EQUILIBRIUM);
        meter.publish(frames, frames - read / channels);
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    const ZERO: cpal::StreamInstant = cpal::StreamInstant::ZERO;

    fn capture() -> cpal::InputCallbackInfo {
        cpal::InputCallbackInfo::new(cpal::InputStreamTimestamp {
            callback: ZERO,
            capture: ZERO,
        })
    }

    fn playback() -> cpal::OutputCallbackInfo {
        cpal::OutputCallbackInfo::new(cpal::OutputStreamTimestamp {
            callback: ZERO,
            playback: ZERO,
        })
    }

    #[test]
    fn input_meters_dropped_frames_and_preserves_stereo_order_on_wrap() {
        let (mut q, mut record) = input::<i16>(2, 3);
        record(&[0, 0, 0, 16384], &capture());
        assert!(!q.drained());
        assert_eq!(q.read(&mut [0.; 3]), 1);
        record(&[8192, 0, 0, -8192, i16::MIN, 0], &capture());
        assert_eq!(q.frames(), 5);
        assert_eq!(q.queued_frames(), 3);
        assert_eq!(q.dropped_frames(), 1);
        assert_eq!(q.silent_frames(), 0);
        let levels = q.levels();
        assert_eq!((levels[0].0, levels[1].0), (1., 0.25));
        assert!((levels[0].1 - (1.0625_f32 / 3.).sqrt()).abs() < 1e-6);
        let mut buf = [0.; 8];
        assert_eq!(q.read(&mut buf), 3);
        assert_eq!(&buf[..6], &[0., 0.5, 0.25, 0., 0., -0.25]);
        assert_eq!(q.read(&mut buf), 0);
        assert!(q.drained());
    }

    #[test]
    fn drain_waits_for_device_latency_and_last_pcm_frame_but_not_silence_padding() {
        let (mut q, mut play) = output::<f32>(2, 48, 48_000);
        let at = |ms| {
            cpal::OutputCallbackInfo::new(cpal::OutputStreamTimestamp {
                callback: cpal::StreamInstant::from_millis(ms),
                playback: cpal::StreamInstant::from_millis(ms + 10),
            })
        };
        let mut buf = [0.; 192];
        assert!(q.drained());
        assert_eq!(q.write(&[0.5; 96]), 48);
        assert!(!q.drained());
        play(&mut buf, &at(0));
        assert_eq!(q.queued_frames(), 0);
        assert!(!q.drained());
        play(&mut buf, &at(10));
        assert!(!q.drained());
        play(&mut buf, &at(11));
        assert!(q.drained());
        assert_eq!(q.write(&[0.; 96]), 48);
        play(&mut buf, &at(12));
        assert!(!q.drained());
        play(&mut buf, &at(23));
        assert!(q.drained());
    }

    #[test]
    fn output_meters_include_silence_and_unsigned_silence_is_midpoint() {
        let (mut q, mut play) = output::<u16>(2, 1, 48_000);
        assert_eq!(q.write(&[1., -0.5, 0., 0.]), 1);
        assert_eq!(q.queued_frames(), 1);
        let mut buf = [0; 4];
        play(&mut buf, &playback());
        assert_eq!(buf, [65535, 16384, 32768, 32768]);
        assert_eq!(q.frames(), 2);
        assert_eq!(q.dropped_frames(), 0);
        assert_eq!(q.silent_frames(), 1);
        assert_eq!(q.queued_frames(), 0);
        assert_eq!(q.levels(), [(1., 0.5_f32.sqrt()), (0.5, 0.125_f32.sqrt())]);
        play(&mut buf, &playback());
        assert_eq!(q.levels(), [(0., 0.); 2]);
    }

    #[test]
    fn invalid_samples_cannot_poison_the_output_or_meters() {
        let (mut q, mut play) = output::<f32>(1, 4, 48_000);
        q.write(&[f32::NAN, f32::INFINITY, -2., 2.]);
        let mut buf = [0.; 4];
        play(&mut buf, &playback());
        assert_eq!(buf, [0., 0., -1., 1.]);
        assert_eq!(q.levels(), [(1., 0.5_f32.sqrt())]);
    }
}
