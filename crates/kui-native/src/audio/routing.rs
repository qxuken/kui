//! Kira follows the system default after a disconnect, even if it was
//! given a specific endpoint. Keep that behaviour only for system routing.
//! Explicit selections fail in place instead of leaking audio to speakers.

use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use cpal::traits::{DeviceTrait, StreamTrait};
use kira::backend::{Backend, Renderer, cpal::cpal};

use super::{Direction, Error, ErrorKind, stream};

#[derive(Clone, Default, PartialEq)]
pub(super) enum Target {
    #[default]
    System,
    Device(String),
}

/// A validated selection waiting for the current UI sounds to finish.
#[derive(Clone, Default)]
pub struct OutputRoute(Arc<Mutex<Option<Target>>>);

impl OutputRoute {
    /// Validate now, apply when no playbacks are active. None restores
    /// system routing. A device lost before playback fails at open.
    pub fn set(&self, id: Option<&str>) -> Result<(), Error> {
        let target = match id {
            None => Target::System,
            Some(id) => {
                stream::resolve(Direction::Output, Some(id))?;
                Target::Device(id.to_owned())
            }
        };
        *self.0.lock().unwrap() = Some(target);
        Ok(())
    }

    pub(super) fn take(&self) -> Option<Target> {
        self.0.lock().unwrap().take()
    }
}

pub(super) enum Playback {
    System(kira::DefaultBackend),
    Opening(cpal::Device, cpal::SupportedStreamConfig),
    Selected {
        _stream: cpal::Stream,
        failed: Arc<OnceLock<Error>>,
    },
}

impl Playback {
    pub(super) fn failure(&self) -> Option<&Error> {
        match self {
            Self::Selected { failed, .. } => failed.get(),
            _ => None,
        }
    }
}

impl Backend for Playback {
    type Settings = Target;
    type Error = kira::backend::cpal::Error;

    fn setup(target: Target, buffer: usize) -> Result<(Self, u32), Self::Error> {
        match target {
            Target::System => {
                let (backend, rate) = kira::DefaultBackend::setup(Default::default(), buffer)?;
                Ok((Self::System(backend), rate))
            }
            Target::Device(id) => {
                let device = stream::resolve(Direction::Output, Some(&id))?;
                let config = device.default_output_config()?;
                Ok((Self::Opening(device, config), config.sample_rate()))
            }
        }
    }

    fn start(&mut self, mut renderer: Renderer) -> Result<(), Self::Error> {
        match self {
            Self::System(backend) => backend.start(renderer),
            Self::Opening(device, config) => {
                let failed = Arc::new(OnceLock::new());
                let report = failed.clone();
                let channels = config.channels();
                let on_error = move |e: Error| {
                    if !matches!(e.kind(), ErrorKind::Xrun | ErrorKind::RealtimeDenied) {
                        let _ = report.set(e);
                    }
                };
                let timeout = Some(Duration::from_secs(5));
                // Kira renders f32. Render directly into float hardware
                // buffers and convert other formats in preallocated blocks.
                macro_rules! build {
                    ($ty:ty) => {{
                        let mut scratch = vec![0.; 256 * channels as usize];
                        device.build_output_stream(
                            config.config(),
                            move |data: &mut [$ty], _| {
                                renderer.on_start_processing();
                                for block in data.chunks_mut(scratch.len()) {
                                    let samples = &mut scratch[..block.len()];
                                    renderer.process(samples, channels);
                                    for (out, &sample) in block.iter_mut().zip(samples.iter()) {
                                        *out = super::pcm::encode(sample);
                                    }
                                }
                            },
                            on_error,
                            timeout,
                        )?
                    }};
                }
                let stream = if config.sample_format() == cpal::SampleFormat::F32 {
                    device.build_output_stream(
                        config.config(),
                        move |data: &mut [f32], _| {
                            renderer.on_start_processing();
                            renderer.process(data, channels);
                        },
                        on_error,
                        timeout,
                    )?
                } else {
                    super::pcm::with_format!(config.sample_format(), build)
                };
                stream.play()?;
                *self = Self::Selected {
                    _stream: stream,
                    failed,
                };
                Ok(())
            }
            Self::Selected { .. } => unreachable!("Kira starts the backend once"),
        }
    }
}
