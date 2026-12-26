//! Desktop audio. Lua strings hold binary f32le, never UTF-8 text.
//! No Lua state, app lock or task queue is touched by a device callback.

use kui_core::Value as Answer;
use kui_native::audio::{self, Direction, ErrorKind, PcmStream, StreamOptions};
use mlua::{AnyUserData, Lua, Table, UserData, UserDataMethods, Value};

use super::{coded, fail_as, shared, tried, try_fn};

fn code(e: &audio::Error) -> &'static str {
    match e.kind() {
        ErrorKind::InvalidInput
        | ErrorKind::UnsupportedConfig
        | ErrorKind::UnsupportedOperation => "invalid",
        ErrorKind::DeviceBusy => "in_use",
        ErrorKind::PermissionDenied => "denied",
        ErrorKind::DeviceNotAvailable
        | ErrorKind::HostUnavailable
        | ErrorKind::StreamInvalidated => "unavailable",
        _ => "failed",
    }
}

fn error(e: audio::Error) -> mlua::Error {
    fail_as(code(&e), e)
}

fn start(lua: &Lua, work: impl FnOnce() -> Result<Answer, audio::Error> + Send + 'static) -> u64 {
    let ops = &shared(lua).ops;
    let id = ops.id();
    crate::ops::run(ops, id, move || work().map_err(|e| coded(code(&e), e)));
    id
}

fn check_host(lua: &Lua) -> mlua::Result<()> {
    let state = shared(lua);
    if state.run.testing {
        return Err(fail_as(
            "unavailable",
            "kui test has no hardware audio devices",
        ));
    }
    if state.ops.closed() {
        return Err(fail_as("closed", "the app has stopped"));
    }
    Ok(())
}

fn options(table: Option<Table>) -> mlua::Result<StreamOptions> {
    let mut opts = StreamOptions::default();
    if let Some(t) = table {
        // Reject typos instead of silently opening the default microphone.
        for pair in t.pairs::<String, Value>() {
            let (key, value) = pair?;
            let invalid = || fail_as("invalid", format!("Invalid audio option {key:?}"));
            match (key.as_str(), value) {
                ("device", Value::String(id)) => opts.device = Some(id.to_str()?.to_string()),
                ("channels", Value::Integer(n)) => {
                    opts.channels = Some(n.try_into().map_err(|_| invalid())?)
                }
                ("sample_rate", Value::Integer(n)) => {
                    opts.sample_rate = Some(n.try_into().map_err(|_| invalid())?)
                }
                ("capacity_frames", Value::Integer(n)) => {
                    opts.capacity_frames = Some(n.try_into().map_err(|_| invalid())?)
                }
                _ => return Err(invalid()),
            }
        }
    }
    Ok(opts)
}

struct Stream(Option<PcmStream>);

impl Stream {
    fn stream(&mut self) -> mlua::Result<&mut PcmStream> {
        self.0
            .as_mut()
            .ok_or_else(|| fail_as("closed", "audio stream is closed"))
    }

    fn read(&mut self, lua: &Lua, max_frames: Option<i64>) -> mlua::Result<mlua::LuaString> {
        let stream = self.stream()?;
        let frames = match max_frames {
            Some(n) => stream.available_frames().min(
                usize::try_from(n)
                    .map_err(|_| fail_as("invalid", "max_frames must be nonnegative"))?,
            ),
            None => stream.available_frames(),
        };
        let mut samples = vec![0.; frames * stream.channels()];
        let read = stream.read(&mut samples).map_err(error)?;
        let bytes: Vec<u8> = samples[..read * stream.channels()]
            .iter()
            .flat_map(|x| x.to_le_bytes())
            .collect();
        lua.create_string(bytes)
    }

    fn write(&mut self, data: mlua::LuaString) -> mlua::Result<usize> {
        let stream = self.stream()?;
        let bytes = data.as_bytes();
        if !bytes.len().is_multiple_of(4 * stream.channels()) {
            return Err(fail_as(
                "invalid",
                "expected whole frames of interleaved f32le PCM",
            ));
        }
        let samples: Vec<f32> = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .take(stream.available_frames() * stream.channels())
            .map(|&s| f32::from_le_bytes(s))
            .collect();
        stream.write(&samples).map_err(error)
    }

    fn status(&mut self, lua: &Lua) -> mlua::Result<Table> {
        let s = self.stream()?.status();
        let t = lua.create_table()?;
        t.set(
            "direction",
            match s.direction {
                Direction::Input => "input",
                Direction::Output => "output",
            },
        )?;
        t.set("format", "f32le")?;
        t.set("device", s.device)?;
        t.set("name", s.name)?;
        t.set("sample_rate", s.sample_rate)?;
        t.set("channels", s.channels)?;
        t.set("capacity_frames", s.capacity_frames)?;
        t.set("queued_frames", s.queued_frames)?;
        t.set("drained", s.drained)?;
        t.set("free_frames", s.capacity_frames - s.queued_frames)?;
        t.set("frames", s.frames)?;
        t.set("dropped_frames", s.dropped_frames)?;
        t.set("silent_frames", s.silent_frames)?;
        t.set("xruns", s.xruns)?;
        t.set("error", s.error.map(ToString::to_string))?;
        let levels = lua.create_table_with_capacity(s.channels, 0)?;
        for (peak, rms) in s.levels {
            let level = lua.create_table()?;
            level.set("peak", peak)?;
            level.set("rms", rms)?;
            levels.push(level)?;
        }
        t.set("levels", levels)?;
        Ok(t)
    }
}

impl UserData for Stream {
    fn add_fields<F: mlua::UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field_with(mlua::MetaMethod::Index, |lua| {
            lua.named_registry_value::<Table>("kui:audio:methods")
        });
    }

    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_method_mut("try_read", |lua, this, n| tried(lua, this.read(lua, n)));
        m.add_method_mut("try_write", |lua, this, data| tried(lua, this.write(data)));
        m.add_method_mut("try_status", |lua, this, ()| tried(lua, this.status(lua)));
        m.add_method_mut("close", |_, this, ()| {
            this.0 = None;
            Ok(())
        });
        m.add_meta_method_mut(mlua::MetaMethod::Close, |_, this, _: Value| {
            this.0 = None;
            Ok(())
        });
    }
}

// The state can outlive on_exit. Weak keys let Lua GC release a stream
// sooner, and dropping a worker's Lua state also drops all its streams.
const STREAMS: &str = "kui:audio:streams";

/// Release unreachable stream userdata promptly after a watch reload,
/// retaining streams still held by the live model or its closures.
pub fn after_reload(lua: &Lua) {
    if let Ok(streams) = lua.named_registry_value::<Table>(STREAMS)
        && !streams.is_empty()
    {
        let _ = lua.gc_collect();
    }
}

pub fn close_all(lua: &Lua) {
    if let Ok(streams) = lua.named_registry_value::<Table>(STREAMS) {
        let _ = streams.for_each(|stream: AnyUserData, _: bool| {
            stream.borrow_mut::<Stream>()?.0 = None;
            Ok(())
        });
    }
}

pub fn install(lua: &Lua, kui: &Table) -> mlua::Result<()> {
    let streams = lua.create_table()?;
    let meta = lua.create_table()?;
    meta.set("__mode", "k")?;
    streams.set_metatable(Some(meta))?;
    lua.set_named_registry_value(STREAMS, streams)?;
    let t = lua.create_table()?;
    let methods = lua.create_table()?;
    lua.set_named_registry_value("kui:audio:methods", methods.clone())?;
    t.set("__methods", methods)?;
    t.set(
        "__try_devices",
        try_fn(lua, |lua, kind: String| {
            let direction = match kind.as_str() {
                "input" => Direction::Input,
                "output" => Direction::Output,
                _ => return Err(fail_as("invalid", "expected 'input' or 'output'")),
            };
            check_host(lua)?;
            Ok(start(lua, move || {
                Ok(Answer::List(
                    audio::devices(direction)?
                        .into_iter()
                        .map(|device| {
                            Answer::map([
                                ("id", Answer::Str(device.id)),
                                ("name", Answer::Str(device.name)),
                                ("default", Answer::Bool(device.default)),
                            ])
                        })
                        .collect(),
                ))
            }))
        })?,
    )?;
    for (name, direction) in [
        ("__try_open_input", Direction::Input),
        ("__try_open_output", Direction::Output),
    ] {
        t.set(
            name,
            try_fn(lua, move |lua, table| {
                check_host(lua)?;
                let options = options(table)?;
                // Only the operation id crosses the Lua scheduler. The receiver
                // belongs to the waiting coroutine, so cancellation drops the
                // open stream even if its answer is never collected.
                let (send, receive) = std::sync::mpsc::sync_channel(1);
                let finish = lua.create_function(move |lua, ()| {
                    let stream = receive.try_recv().map_err(mlua::Error::external)?;
                    let handle = lua.create_userdata(Stream(Some(stream)))?;
                    lua.named_registry_value::<Table>(STREAMS)?
                        .raw_set(&handle, true)?;
                    Ok(handle)
                })?;
                let id = start(lua, move || {
                    let _ = send.send(PcmStream::open(direction, options)?);
                    Ok(Answer::Null)
                });
                Ok((id, finish))
            })?,
        )?;
    }
    t.set(
        "__try_set_output",
        try_fn(lua, |lua, id: Option<String>| {
            check_host(lua)?;
            let state = shared(lua);
            let route = state.audio_output.get().ok_or_else(|| {
                fail_as(
                    "unavailable",
                    "set_output requires a windowed app's main state",
                )
            })?;
            let route = route.clone();
            Ok(start(lua, move || {
                route.set(id.as_deref())?;
                Ok(Answer::Bool(true))
            }))
        })?,
    )?;
    kui.set("audio", t)
}
