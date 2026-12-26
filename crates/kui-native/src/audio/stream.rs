//! Explicit, independent hardware streams. CPAL owns the callbacks. The
//! caller only sees interleaved f32 samples and counts in whole frames.

use std::sync::{
    Arc, Mutex, OnceLock,
    atomic::{AtomicU64, Ordering},
};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Device, Host, SampleFormat, SupportedStreamConfig};
pub use cpal::{Error, ErrorKind};
use kira::backend::cpal::cpal;

use super::pcm;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Input,
    Output,
}

#[derive(Debug)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
    pub default: bool,
}

impl Direction {
    fn default_device(self, host: &Host) -> Option<Device> {
        match self {
            Self::Input => host.default_input_device(),
            Self::Output => host.default_output_device(),
        }
    }

    fn supports(self, device: &Device) -> bool {
        match self {
            Self::Input => device.supports_input(),
            Self::Output => device.supports_output(),
        }
    }
}

/// Fresh snapshot. IDs are opaque, names need not be unique.
pub fn devices(direction: Direction) -> Result<Vec<DeviceInfo>, Error> {
    let host = cpal::default_host();
    let default = direction.default_device(&host).and_then(|d| d.id().ok());
    Ok(host
        .devices()?
        .filter(|d| direction.supports(d))
        .filter_map(|d| {
            // A device may disappear during enumeration.
            let id = d.id().ok()?;
            Some(DeviceInfo {
                default: Some(&id) == default.as_ref(),
                id: id.to_string(),
                name: d.to_string(),
            })
        })
        .collect())
}

pub(super) fn resolve(direction: Direction, id: Option<&str>) -> Result<Device, Error> {
    let host = cpal::default_host();
    let Some(id) = id else {
        return direction
            .default_device(&host)
            .ok_or(ErrorKind::DeviceNotAvailable.into());
    };
    // Match only an advertised endpoint in this direction. Never fall
    // back to a different microphone or implicitly open a loopback device.
    host.devices()?
        .find(|d| {
            d.id().is_ok_and(|candidate| candidate.to_string() == id) && direction.supports(d)
        })
        .ok_or_else(|| {
            Error::with_message(
                ErrorKind::DeviceNotAvailable,
                format!("No {direction:?} device with id {id:?}"),
            )
        })
}

/// Selection for the runner's existing sounds. The latest request wins.
/// The outer Option is an outstanding request, the inner one the device.
#[derive(Clone, Default)]
pub struct OutputRoute(Arc<Mutex<Option<Option<String>>>>);

impl OutputRoute {
    /// Validate now, apply when no playbacks are active. None restores
    /// system routing. A device lost before playback fails at open.
    pub fn set(&self, id: Option<&str>) -> Result<(), Error> {
        if id.is_some() {
            resolve(Direction::Output, id)?;
        }
        *self.0.lock().unwrap() = Some(id.map(str::to_owned));
        Ok(())
    }

    pub(super) fn take(&self) -> Option<Option<String>> {
        self.0.lock().unwrap().take()
    }
}

#[derive(Default, Debug)]
pub struct StreamOptions {
    /// None selects the system default for this direction.
    pub device: Option<String>,
    /// Exact when specified. Defaults to the selected device's rate.
    pub sample_rate: Option<u32>,
    /// Exact when specified. Defaults to the selected device's channel count.
    pub channels: Option<u16>,
    /// Application queue, independent of the hardware callback size.
    pub capacity_frames: Option<usize>,
}

fn invalid(message: &'static str) -> Error {
    Error::with_message(ErrorKind::InvalidInput, message)
}

impl StreamOptions {
    fn config(
        &self,
        device: &Device,
        direction: Direction,
    ) -> Result<SupportedStreamConfig, Error> {
        let default = match direction {
            Direction::Input => device.default_input_config()?,
            Direction::Output => device.default_output_config()?,
        };
        let channels = self.channels.unwrap_or(default.channels());
        let rate = self.sample_rate.unwrap_or(default.sample_rate());
        if channels == default.channels() && rate == default.sample_rate() {
            return Ok(default);
        }
        let ranges: Box<dyn Iterator<Item = cpal::SupportedStreamConfigRange>> = match direction {
            Direction::Input => Box::new(device.supported_input_configs()?),
            Direction::Output => Box::new(device.supported_output_configs()?),
        };
        ranges
            .filter(|r| r.channels() == channels)
            .filter_map(|r| r.try_with_sample_rate(rate))
            .max_by_key(|c| {
                (
                    c.sample_format() == default.sample_format(),
                    c.sample_format().is_float(),
                )
            })
            .ok_or_else(|| {
                Error::with_message(
                    ErrorKind::UnsupportedConfig,
                    format!("Unsupported {direction:?} format ({channels} channels at {rate} Hz)"),
                )
            })
    }

    fn capacity(&self, channels: usize) -> Result<usize, Error> {
        let frames = self.capacity_frames.unwrap_or(8192);
        // At most 16 MiB of samples per stream, even for untrusted sizes.
        if channels == 0 || frames == 0 || frames > (4 * 1024 * 1024) / channels {
            return Err(invalid(
                "capacity_frames must be positive and fit 4194304 samples",
            ));
        }
        Ok(frames)
    }
}

#[derive(Default)]
struct Health {
    failed: OnceLock<Error>,
    xruns: AtomicU64,
}

impl Health {
    fn report(&self, error: Error) {
        match error.kind() {
            ErrorKind::DeviceChanged | ErrorKind::RealtimeDenied => {}
            ErrorKind::Xrun => {
                self.xruns.fetch_add(1, Ordering::Relaxed);
            }
            _ => {
                let _ = self.failed.set(error);
            }
        }
    }
}

/// One direction of live PCM. Drop to stop and release the device.
pub struct PcmStream {
    _stream: cpal::Stream,
    queue: pcm::Queue,
    health: Arc<Health>,
    direction: Direction,
    device: String,
    name: String,
    channels: usize,
    sample_rate: u32,
    capacity_frames: usize,
}

#[derive(Debug)]
pub struct StreamStatus<'a> {
    pub direction: Direction,
    /// Device at the time of opening.
    pub device: &'a str,
    pub name: &'a str,
    pub channels: usize,
    pub sample_rate: u32,
    pub capacity_frames: usize,
    pub queued_frames: usize,
    /// Total hardware frames, including missed frames.
    pub frames: u64,
    pub dropped_frames: u64,
    pub silent_frames: u64,
    pub xruns: u64,
    pub error: Option<&'a Error>,
    /// One linear (peak, RMS) pair per channel from the last callback.
    pub levels: Vec<(f32, f32)>,
}

impl PcmStream {
    /// Opens and starts a device synchronously. Only opening an input
    /// stream requests microphone access.
    pub fn open(direction: Direction, options: StreamOptions) -> Result<Self, Error> {
        if options.channels == Some(0) || options.sample_rate == Some(0) {
            return Err(invalid("channels and sample_rate must be positive"));
        }
        options.capacity(options.channels.unwrap_or(1) as usize)?;
        let device = resolve(direction, options.device.as_deref())?;
        let id = device.id()?.to_string();
        let name = device.to_string();
        let supported = options.config(&device, direction)?;
        let config = supported.config();
        let channels = config.channels as usize;
        let capacity = options.capacity(channels)?;
        let health = Arc::new(Health::default());
        let report = {
            let health = health.clone();
            move |error| health.report(error)
        };
        let timeout = Some(Duration::from_secs(5));
        macro_rules! build {
            ($ty:ty) => {{
                match direction {
                    Direction::Input => {
                        let (q, callback) = pcm::input::<$ty>(channels, capacity);
                        (
                            q,
                            device.build_input_stream(config, callback, report, timeout)?,
                        )
                    }
                    Direction::Output => {
                        let (q, callback) = pcm::output::<$ty>(channels, capacity);
                        (
                            q,
                            device.build_output_stream(config, callback, report, timeout)?,
                        )
                    }
                }
            }};
        }
        let (queue, stream) = match supported.sample_format() {
            SampleFormat::F32 => build!(f32),
            SampleFormat::F64 => build!(f64),
            SampleFormat::I8 => build!(i8),
            SampleFormat::I16 => build!(i16),
            SampleFormat::I24 => build!(cpal::I24),
            SampleFormat::I32 => build!(i32),
            SampleFormat::I64 => build!(i64),
            SampleFormat::U8 => build!(u8),
            SampleFormat::U16 => build!(u16),
            SampleFormat::U24 => build!(cpal::U24),
            SampleFormat::U32 => build!(u32),
            SampleFormat::U64 => build!(u64),
            _ => return Err(ErrorKind::UnsupportedConfig.into()),
        };
        stream.play()?;
        Ok(Self {
            _stream: stream,
            queue,
            health,
            direction,
            device: id,
            name,
            channels,
            sample_rate: supported.sample_rate(),
            capacity_frames: capacity,
        })
    }

    pub fn status(&self) -> StreamStatus<'_> {
        StreamStatus {
            direction: self.direction,
            device: &self.device,
            name: &self.name,
            channels: self.channels,
            sample_rate: self.sample_rate,
            capacity_frames: self.capacity_frames,
            queued_frames: self.queue.queued_frames(),
            frames: self.queue.frames(),
            dropped_frames: self.queue.dropped_frames(),
            silent_frames: self.queue.silent_frames(),
            xruns: self.health.xruns.load(Ordering::Relaxed),
            error: self.health.failed.get(),
            levels: self.queue.levels(),
        }
    }

    pub fn channels(&self) -> usize {
        self.channels
    }

    /// Frames that can be read or written without blocking.
    pub fn available_frames(&self) -> usize {
        match self.direction {
            Direction::Input => self.queue.queued_frames(),
            Direction::Output => self.capacity_frames - self.queue.queued_frames(),
        }
    }

    fn check(&self, direction: Direction, samples: usize) -> Result<(), Error> {
        if self.direction != direction {
            return Err(invalid("wrong stream direction"));
        }
        if !samples.is_multiple_of(self.channels) {
            return Err(invalid("PCM requires whole interleaved frames"));
        }
        if let Some(e) = self.health.failed.get() {
            return Err(e.clone());
        }
        Ok(())
    }

    /// Read at most dst.len()/channels frames and return the frame count.
    pub fn read(&mut self, dst: &mut [f32]) -> Result<usize, Error> {
        self.check(Direction::Input, dst.len())?;
        Ok(self.queue.read(dst))
    }

    /// Queue as many whole frames as fit and return the frame count.
    pub fn write(&mut self, src: &[f32]) -> Result<usize, Error> {
        self.check(Direction::Output, src.len())?;
        Ok(self.queue.write(src))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_size_is_bounded_in_samples_before_opening() {
        let mut opts = StreamOptions::default();
        assert_eq!(opts.capacity(2).unwrap(), 8192);
        opts.capacity_frames = Some(usize::MAX);
        assert_eq!(
            opts.capacity(2).unwrap_err().kind(),
            ErrorKind::InvalidInput
        );
        opts.capacity_frames = Some(4 * 1024 * 1024);
        assert!(opts.capacity(1).is_ok());
        assert!(opts.capacity(2).is_err());
        opts.capacity_frames = Some(0);
        assert!(opts.capacity(1).is_err());
    }

    #[test]
    fn a_reroute_or_xrun_does_not_mask_a_lost_device() {
        let h = Health::default();
        for kind in [
            ErrorKind::Xrun,
            ErrorKind::DeviceChanged,
            ErrorKind::RealtimeDenied,
        ] {
            h.report(kind.into());
        }
        assert_eq!(h.xruns.load(Ordering::Relaxed), 1);
        assert!(h.failed.get().is_none());
        h.report(ErrorKind::DeviceNotAvailable.into());
        h.report(ErrorKind::StreamInvalidated.into());
        assert_eq!(
            h.failed.get().unwrap().kind(),
            ErrorKind::DeviceNotAvailable
        );
    }
}
