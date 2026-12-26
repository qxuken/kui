//! Channel projection bindings shared by native lines and recorded areas.
use super::{List, bad, charge};
use kui_channel::lua::LuaChannel;
use kui_core::channel::{Channel, SeriesCache, SeriesWindow, SeriesX};
use kui_core::{Size, Vec2};
use mlua::{Function, Lua, Table, UserData, UserDataMethods, Value};

// Native points stay out of Lua tables. A line borrows the slice and a
// recording takes its own copy with the requested horizontal translation.
pub(crate) struct SeriesRun(pub Vec<Vec2>);
impl UserData for SeriesRun {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(mlua::MetaMethod::Len, |_, run, ()| Ok(run.0.len()));
    }
}

fn series_column(channel: &Channel, name: &str) -> mlua::Result<usize> {
    channel
        .col(name)
        .ok_or_else(|| bad(format!("series: no column {name:?}")))
}

fn series_runs(lua: &Lua, collect: &Function, runs: Vec<Vec<Vec2>>) -> mlua::Result<Table> {
    let bytes = runs.iter().map(|r| r.capacity() * size_of::<Vec2>()).sum();
    charge(lua, collect, bytes)?;
    lua.create_sequence_from(runs.into_iter().map(SeriesRun))
}

fn x_bounds(opts: &Table) -> mlua::Result<std::ops::Range<SeriesX>> {
    let bound = |name: &str| match opts.get::<Value>(name)? {
        Value::Integer(v) => Ok(SeriesX::Integer(v)),
        Value::Number(v) => Ok(SeriesX::Float(v)),
        _ => Err(bad(format!("expected a numeric {name}"))),
    };
    Ok(bound("x_min")?..bound("x_max")?)
}

struct Cache {
    data: SeriesCache,
    collect: Function,
}
impl UserData for Cache {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method_mut("update", |lua, cache, (ch, opts): (Value, Value)| {
            // Do not expose an earlier update if a Lua argument fails
            // before the core sees it. Republish only on success.
            let mut data = std::mem::take(&mut cache.data);
            let ch: mlua::UserDataRef<LuaChannel> = lua.unpack(ch)?;
            let opts: Table = lua.unpack(opts)?;
            let x = series_column(&ch.0, &opts.get::<String>("x")?)?;
            let List(names, n) = opts
                .get("fields")
                .map_err(|e| bad(format!("series fields: {e}")))?;
            let fields = (1..=n)
                .map(|i| series_column(&ch.0, &names.raw_get::<String>(i)?))
                .collect::<mlua::Result<Vec<_>>>()?;
            let from = opts.get("from")?;
            let to = opts.get("to")?;
            let first = opts.get::<Option<usize>>("drawn_from")?.unwrap_or(from);
            let last = opts.get::<Option<usize>>("drawn_to")?.unwrap_or(to);
            let prior = data.allocated_bytes();
            let bounds = data
                .update(&ch.0, x, &fields, from..to, first..last, opts.get("width")?)
                .map_err(mlua::Error::external)?;
            charge(
                lua,
                &cache.collect,
                data.allocated_bytes().saturating_sub(prior),
            )?;
            cache.data = data;
            Ok(bounds)
        });
        methods.add_method("runs", |lua, cache, (field, axes): (usize, Table)| {
            let index = field
                .checked_sub(1)
                .ok_or_else(|| bad("series indices start at 1"))?;
            let runs = cache
                .data
                .runs(
                    index,
                    x_bounds(&axes)?,
                    axes.get("y_min")?..axes.get("y_max")?,
                    axes.get("height")?,
                )
                .map_err(mlua::Error::external)?;
            series_runs(lua, &cache.collect, runs)
        });
    }
}

struct Window {
    projection: SeriesWindow,
    collect: Function,
}
impl UserData for Window {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("runs", |lua, window, field: String| {
            let column = series_column(window.projection.channel(), &field)?;
            let runs = window
                .projection
                .runs(column)
                .map_err(mlua::Error::external)?;
            series_runs(lua, &window.collect, runs)
        });
    }
}

pub(super) fn register(lua: &Lua, collect: &Function) -> mlua::Result<()> {
    let gc = collect.clone();
    lua.globals().set(
        "series_cache",
        lua.create_function(move |_, ()| {
            Ok(Cache {
                data: SeriesCache::default(),
                collect: gc.clone(),
            })
        })?,
    )?;
    let gc = collect.clone();
    lua.globals().set(
        "series_window",
        lua.create_function(
            move |_, (ch, opts): (mlua::UserDataRef<LuaChannel>, Table)| {
                let x = series_column(&ch.0, &opts.get::<String>("x")?)?;
                let size = Size::new(opts.get("width")?, opts.get("height")?);
                let projection = SeriesWindow::new(
                    &ch.0,
                    x,
                    opts.get("from")?..opts.get("to")?,
                    x_bounds(&opts)?,
                    opts.get("y_min")?..opts.get("y_max")?,
                    size,
                )
                .map_err(mlua::Error::external)?;
                Ok(Window {
                    projection,
                    collect: gc.clone(),
                })
            },
        )?,
    )?;
    Ok(())
}
