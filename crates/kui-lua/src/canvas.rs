//! Lua records directly into a core drawing. Only the immutable result
//! escapes the scope. A cached drawing has no dependency on the Lua VM.
use super::{FrameUi, bad, handle_arg};
mod images;
mod series;
pub(super) use images::images;
use kui_core::{Color, Drawing, ImageId, Recorder, Rect, Size, SpriteFrame, SpriteInstance, Vec2};
use kui_core::{SpriteBuffer, VertexShader};
use mlua::{Function, Lua, Table, UserData, UserDataMethods, Value};
pub(super) use series::SeriesRun;
use std::sync::Arc;
struct Buffer(Arc<SpriteBuffer>);
impl UserData for Buffer {}
struct Shader(VertexShader);
impl UserData for Shader {}
type BufferArgs = (
    Value,
    mlua::UserDataRef<Buffer>,
    Option<mlua::UserDataRef<Shader>>,
    Option<Table>,
);

struct Layer(Drawing);
impl UserData for Layer {}

#[derive(Default)]
struct Pen {
    recorder: Recorder,
    failed: bool,
}

// mlua ordinarily raises a bad argument before the method can see it.
// Carry the conversion result into the method to invalidate the pen.
struct Args<A>(mlua::Result<A>);

impl<A: mlua::FromLuaMulti> mlua::FromLuaMulti for Args<A> {
    fn from_lua_multi(values: mlua::MultiValue, lua: &Lua) -> mlua::Result<Self> {
        Ok(Self(A::from_lua_multi(values, lua)))
    }

    #[inline]
    unsafe fn from_stack_args(
        n: std::ffi::c_int,
        i: usize,
        to: Option<&str>,
        lua: &mlua::state::RawLua,
    ) -> mlua::Result<Self> {
        // SAFETY: forward mlua's unchanged argument range and stack.
        // Direct tuple decoding avoids allocating a MultiValue per command.
        Ok(Self(unsafe { A::from_stack_args(n, i, to, lua) }))
    }
}

// Sticky like a core recording error, even if Lua catches the exception
// inside the callback. Keep mlua's typed argument conversion on the hot path.
fn command<A: mlua::FromLuaMulti + 'static>(
    methods: &mut impl UserDataMethods<Pen>,
    name: &'static str,
    op: impl Fn(&Lua, &mut Recorder, A) -> mlua::Result<()> + 'static,
) {
    methods.add_method_mut(name, move |lua, pen, Args(args): Args<A>| {
        if pen.failed {
            return Err(bad("drawing already failed"));
        }
        let result = args.and_then(|args| op(lua, &mut pen.recorder, args));
        pen.failed = result.is_err();
        result
    });
}

type RectArgs = (f32, f32, f32, f32, u32, Option<f32>);
struct Rectangle(RectArgs);

impl mlua::FromLuaMulti for Rectangle {
    fn from_lua_multi(values: mlua::MultiValue, lua: &Lua) -> mlua::Result<Self> {
        RectArgs::from_lua_multi(values, lua).map(Self)
    }

    #[inline]
    unsafe fn from_stack_args(
        n: std::ffi::c_int,
        i: usize,
        to: Option<&str>,
        lua: &mlua::state::RawLua,
    ) -> mlua::Result<Self> {
        // A rect often crosses the Lua boundary thousands of times per
        // frame. Read and check each number in one Lua call. The same
        // recorder still validates geometry, radius and operation count.
        let read = || {
            let state = lua.state();
            let number = |offset| {
                let mut ok = 0;
                // SAFETY: for the two arities below, every offset is in
                // 0..n. Neither conversion changes the stack.
                let v = unsafe { mlua::ffi::lua_tonumberx(state, offset - n, &mut ok) };
                (ok != 0).then_some(v as f32)
            };
            let radius = match n {
                5 => None,
                6 => Some(number(5)?),
                _ => return None,
            };
            let mut ok = 0;
            // SAFETY: argument five exists in both forms.
            let rgba = unsafe { mlua::ffi::lua_tointegerx(state, 4 - n, &mut ok) };
            if ok == 0 {
                return None;
            }
            let color = u32::try_from(rgba).ok()?;
            Some(Self((
                number(0)?,
                number(1)?,
                number(2)?,
                number(3)?,
                color,
                radius,
            )))
        };
        if let Some(rect) = read() {
            return Ok(rect);
        }
        // Preserve mlua's optional nil, extra arguments and diagnostics.
        // SAFETY: the original argument range is untouched.
        unsafe { RectArgs::from_stack_args(n, i, to, lua).map(Self) }
    }
}

// Pixel counts must be numbers. Unlike ordinary Lua numeric arguments,
// they reject numeric strings as well as fractional or out-of-range values.
struct Pixel(u32);
impl mlua::FromLua for Pixel {
    fn from_lua(value: Value, _: &Lua) -> mlua::Result<Self> {
        let n = match value {
            Value::Integer(i) => u32::try_from(i).ok(),
            Value::Number(n) => uint(n).ok(),
            _ => None,
        };
        n.map(Self)
            .ok_or_else(|| bad("expected a nonnegative integer pixel count"))
    }
}

type Sprite = (Value, Pixel, Pixel, Pixel, Pixel, f32, f32, f32, f32);

// raw_len can stop before a sparse tail. The caller checks every value
// from 1 through len, so the only remaining question is whether there
// are extra keys. Count without converting every key into an mlua Value.
fn check_count(lua: &Lua, table: &Table, len: usize, name: &str) -> mlua::Result<()> {
    use mlua::ffi;
    let mut count = 0;
    // SAFETY: exec_raw supplies the table and room for a key and value.
    // Keep each key for lua_next, discard its value, then clear the stack
    // on both normal completion and early exit. No metamethods run.
    unsafe {
        lua.exec_raw::<()>(table, |state| {
            ffi::lua_pushnil(state);
            while count <= len && ffi::lua_next(state, -2) != 0 {
                count += 1;
                ffi::lua_pop(state, 1);
            }
            ffi::lua_settop(state, 0);
        })?;
    }
    if count != len {
        return Err(bad(format!("{name} must be a dense array")));
    }
    Ok(())
}

// The fixed-size scratch row avoids a Lua table or allocation per sprite.
// Read values by index after counting keys, preserving Lua array order.
fn rows<const N: usize, T>(
    lua: &Lua,
    table: Table,
    name: &str,
    convert: impl Fn([f64; N]) -> mlua::Result<T>,
) -> mlua::Result<Vec<T>> {
    let len = table.raw_len();
    if !len.is_multiple_of(N) || len / N > Recorder::LIMIT {
        return Err(bad(format!(
            "sprites: expected up to {} {name} rows of {N} numbers",
            Recorder::LIMIT
        )));
    }
    check_count(lua, &table, len, name)?;
    let mut out = Vec::with_capacity(len / N);
    // Read one row per stack reset. lua_tonumberx accepts numbers and
    // numeric strings like mlua's f64 conversion and flags holes explicitly.
    use mlua::ffi;
    let mut result = Ok(());
    // SAFETY: exec_raw puts the table at index 1. Reserve N slots once,
    // rawgeti pushes one value per field without invoking metamethods,
    // and clear the whole stack on success and on either error path.
    unsafe {
        lua.exec_raw::<()>(table, |state| {
            result = (|| {
                if ffi::lua_checkstack(state, N as i32) == 0 {
                    return Err(mlua::Error::StackError);
                }
                for base in (0..len).step_by(N) {
                    let mut row = [0.; N];
                    for (i, field) in row.iter_mut().enumerate() {
                        let index = base + i + 1;
                        ffi::lua_rawgeti(state, 1, index as _);
                        let mut numeric = 0;
                        *field = ffi::lua_tonumberx(state, -1, &mut numeric);
                        if numeric == 0 {
                            return Err(bad(format!(
                                "sprites: expected a number at {name}[{index}]"
                            )));
                        }
                    }
                    ffi::lua_settop(state, 1);
                    out.push(convert(row)?);
                }
                Ok(())
            })();
            ffi::lua_settop(state, 0);
        })?;
    }
    result?;
    Ok(out)
}

fn uint(n: f64) -> mlua::Result<u32> {
    if n.fract() == 0. && (0.0..=u32::MAX as f64).contains(&n) {
        Ok(n as u32)
    } else {
        Err(bad("sprites: expected a nonnegative integer"))
    }
}

// Preserve the low bits of Lua integers until after translation. The two
// parts sort lexicographically, including across mixed float/integer pairs.
#[derive(Clone, Copy, Default, PartialEq, PartialOrd)]
struct AreaCoordinate {
    high: f64,
    low: f64,
}

impl mlua::FromLua for AreaCoordinate {
    fn from_lua(value: Value, lua: &Lua) -> mlua::Result<Self> {
        if let Value::Integer(n) = value {
            let high = n as f64;
            let low = (i128::from(n) - high as i128) as f64;
            return Ok(Self { high, low });
        }
        let high = f64::from_lua(value, lua)?;
        if !(high as f32).is_finite() {
            return Err(bad("area: expected a finite coordinate"));
        }
        Ok(Self { high, low: 0. })
    }
}

impl AreaCoordinate {
    fn shifted(self, by: Self) -> f32 {
        ((self.high + by.high) + (self.low + by.low)) as f32
    }
}

impl UserData for Pen {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        command(
            methods,
            "area",
            |lua,
             pen,
             (points, baseline, fill, dx, dy): (
                Value,
                f32,
                Value,
                Option<AreaCoordinate>,
                Option<AreaCoordinate>,
            )| {
                // Resolve references while the component's tokens are in scope.
                // A stored drawing retains only the resulting colour.
                let color = if let Some(name) = super::reference(&fill)? {
                    FrameUi
                        .borrow_mut()?
                        .token_color(&name)
                        .unwrap_or(Color::TRANSPARENT)
                } else if let Value::Integer(_) | Value::Number(_) = fill {
                    let Pixel(rgba) = lua
                        .unpack(fill)
                        .map_err(|_| bad("area: expected a 32-bit RGBA color"))?;
                    Color::hex(rgba)
                } else {
                    super::parse_color_value(&fill)?
                };
                let dx = dx.unwrap_or_default();
                let dy = dy.unwrap_or_default();
                let points = match points {
                    Value::UserData(ud) => {
                        let run = ud.borrow::<SeriesRun>()?;
                        let shifted = run
                            .0
                            .iter()
                            .map(|p| Vec2::new(p.x + dx.high as f32, p.y + dy.high as f32))
                            .collect::<Vec<_>>();
                        pen.area(shifted, baseline, color);
                        return Ok(());
                    }
                    Value::Table(t) => t,
                    _ => return Err(bad("area: expected point pairs or a series run")),
                };
                let n = points.raw_len();
                if n > Recorder::LIMIT {
                    return Err(bad("area: too many points"));
                }
                check_count(lua, &points, n, "area points")?;
                let mut run = Vec::with_capacity(n);
                let mut previous = None;
                points.for_each_value::<Table>(|pair| {
                    check_count(lua, &pair, 2, "area point")?;
                    let x = pair.raw_get::<AreaCoordinate>(1)?;
                    if previous.is_some_and(|prev| x < prev) {
                        return Err(bad("area: expected nondecreasing x coordinates"));
                    }
                    previous = Some(x);
                    let y = pair.raw_get::<AreaCoordinate>(2)?;
                    run.push(Vec2::new(x.shifted(dx), y.shifted(dy)));
                    Ok(())
                })?;
                if run.len() != n {
                    return Err(bad("area: expected a dense array of {x, y} points"));
                }
                pen.area(run, baseline, color);
                Ok(())
            },
        );
        command(
            methods,
            "rect",
            |_, pen, Rectangle((x, y, w, h, rgba, radius))| {
                pen.rounded_rect(
                    Rect::new(x, y, w, h),
                    Color::hex(rgba),
                    radius.unwrap_or(0.),
                );
                Ok(())
            },
        );
        command(
            methods,
            "segment",
            |_, pen, (x, y, u, v, width, rgba): (f32, f32, f32, f32, f32, u32)| {
                pen.segment(Vec2::new(x, y), Vec2::new(u, v), width, Color::hex(rgba));
                Ok(())
            },
        );
        command(
            methods,
            "sprite",
            |_, pen, (id, sx, sy, sw, sh, x, y, w, h): Sprite| {
                let id = ImageId::from_ffi(handle_arg(&id, "sprite image")?);
                pen.sprite(id, [sx.0, sy.0, sw.0, sh.0], Rect::new(x, y, w, h));
                Ok(())
            },
        );
        command(
            methods,
            "sprites",
            |lua, pen, (id, frames, instances): (Value, Table, Table)| {
                let id = ImageId::from_ffi(handle_arg(&id, "sprite image")?);
                let (frames, instances) = sprite_data(lua, frames, instances)?;
                pen.sprites(id, frames, instances);
                Ok(())
            },
        );
        command(
            methods,
            "buffer",
            |lua, pen, (id, buffer, shader, values): BufferArgs| {
                let id = ImageId::from_ffi(handle_arg(&id, "sprite image")?);
                let mut params = kui_core::vertex::SpriteParams::default();
                if let Some(values) = values {
                    let n = values.raw_len();
                    if n > params.len() {
                        return Err(bad("expected at most 16 sprite parameters"));
                    }
                    check_count(lua, &values, n, "sprite parameters")?;
                    for (i, v) in params[..n].iter_mut().enumerate() {
                        *v = values.raw_get(i + 1)?;
                    }
                }
                pen.buffer(
                    id,
                    buffer.0.clone(),
                    shader.map(|s| s.0.clone()).unwrap_or_default(),
                    params,
                );
                Ok(())
            },
        );
    }
}

fn sprite_data(
    lua: &Lua,
    frames: Table,
    instances: Table,
) -> mlua::Result<(Vec<SpriteFrame>, Vec<SpriteInstance>)> {
    let frames = rows(lua, frames, "frame", |[x, y, w, h, dw, dh]| {
        Ok(SpriteFrame {
            src: [uint(x)?, uint(y)?, uint(w)?, uint(h)?],
            size: Size::new(dw as f32, dh as f32),
        })
    })?;
    let instances = rows(lua, instances, "instance", |[index, x, y]| {
        Ok(SpriteInstance {
            frame: uint(index)?
                .checked_sub(1)
                .ok_or_else(|| bad("sprite frames start at 1"))?,
            position: Vec2::new(x as f32, y as f32),
        })
    })?;
    Ok((frames, instances))
}

fn charge(lua: &Lua, collect: &Function, bytes: usize) -> mlua::Result<()> {
    // Lua performs at most one incremental step per call, even
    // for a multi-megabyte allocation. Split large buffers so
    // the collector keeps up with a fresh layer every frame.
    const CHUNK: usize = 256 * 1024;
    if bytes > 0 && lua.gc_is_running() {
        for start in (0..bytes).step_by(CHUNK) {
            collect.call::<()>(("step", (bytes - start).min(CHUNK)))?;
        }
    }
    Ok(())
}

pub(super) fn register(lua: &Lua) -> mlua::Result<()> {
    // Lua counts only the small userdata. Charge the command storage once
    // when it is allocated, never again on placement or replay. Lua 5.5
    // takes a byte count for "step". Respect an explicitly stopped GC.
    let collect: Function = lua.globals().get("collectgarbage")?;
    series::register(lua, &collect)?;
    let gc = collect.clone();
    lua.globals().set(
        "sprite_buffer",
        lua.create_function(move |lua, (frames, instances): (Table, Table)| {
            let (frames, instances) = sprite_data(lua, frames, instances)?;
            let data = SpriteBuffer::new(frames, instances).map_err(mlua::Error::external)?;
            charge(lua, &gc, data.allocated_bytes())?;
            Ok(Buffer(Arc::new(data)))
        })?,
    )?;
    lua.globals().set(
        "vertex_shader",
        lua.create_function(|_, source: String| {
            VertexShader::new(&source).map(Shader).map_err(bad)
        })?,
    )?;
    lua.globals().set(
        "drawing",
        lua.create_function(move |lua, draw: Function| {
            let mut pen = Pen::default();
            lua.scope(|scope| draw.call::<()>(scope.create_userdata_ref_mut(&mut pen)?))?;
            if pen.failed {
                return Err(bad("drawing command failed"));
            }
            let drawing = pen.recorder.finish().map_err(mlua::Error::external)?;
            charge(lua, &collect, drawing.allocated_bytes())?;
            Ok(Layer(drawing))
        })?,
    )
}

// Named lists must also reject sparse tails. Reading each index with
// raw_get below catches holes, including when an extra key masks one.
struct List(Table, usize);

impl mlua::FromLua for List {
    fn from_lua(value: Value, lua: &Lua) -> mlua::Result<Self> {
        let table = Table::from_lua(value, lua)?;
        let len = table.raw_len();
        check_count(lua, &table, len, "list")?;
        Ok(Self(table, len))
    }
}

pub(super) fn layers(node: &Table) -> mlua::Result<Vec<Drawing>> {
    let List(layers, n) = node
        .get("layers")
        .map_err(|e| bad(format!("canvas layers: {e}")))?;
    let mut out = Vec::with_capacity(n);
    for i in 1..=n {
        let layer = layers
            .raw_get::<mlua::AnyUserData>(i)
            .and_then(|ud| Ok(ud.borrow::<Layer>()?.0.clone()))
            .map_err(|_| bad(format!("canvas layer {i} must be a drawing")))?;
        out.push(layer);
    }
    Ok(out)
}
