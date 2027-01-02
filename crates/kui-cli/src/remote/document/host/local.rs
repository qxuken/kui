//! Mount a locally installed, text-only Lua pack on the same document host.
//! No runner filesystem or module search path crosses into the guest.
use super::{Body, Request, Snapshot, State};
use crate::remote::{MAX_INPUT, document::surface::Source, read_packet};
use mlua::{Function, Lua, LuaSerdeExt, Table};
use std::{
    io::{Read, Write},
    time::{SystemTime, UNIX_EPOCH},
};

fn environment(lua: &Lua, pack: Source) -> mlua::Result<Table> {
    crate::kit::install_ui(lua)?;
    let g = lua.globals();
    let env = lua.create_table()?;
    for name in [
        "row",
        "column",
        "text",
        "component",
        "menu_bar",
        "string",
        "table",
        "math",
        "utf8",
        "ipairs",
        "pairs",
        "next",
        "tostring",
        "tonumber",
        "type",
        "error",
        "pcall",
        "assert",
        "select",
    ] {
        env.set(name, g.get::<mlua::Value>(name)?)?;
    }
    let os = lua.create_table()?;
    os.set("date", g.get::<Table>("os")?.get::<Function>("date")?)?;
    env.set("os", os)?;
    let modules = lua.create_table()?;
    modules.set(
        "kit.ui",
        g.get::<Function>("require")?.call::<Table>("kit.ui")?,
    )?;
    let storage = pack.wants_storage()?;
    let scope = env.clone();
    env.set(
        "require",
        lua.create_function(move |lua, name: String| {
            if let Some(m) = modules.get::<Option<mlua::Value>>(name.as_str())? {
                return Ok(m);
            }
            if !super::super::valid_client(&name) {
                return Err(mlua::Error::runtime("unknown module"));
            }
            let file = format!("{name}.lua");
            let value = lua
                .load(pack.member(&file, 512 << 10)?)
                .set_name(file)
                .set_mode(mlua::chunk::ChunkMode::Text)
                .set_environment(scope.clone())
                .eval::<mlua::Value>()?;
            let value = if value.is_nil() {
                mlua::Value::Boolean(true)
            } else {
                value
            };
            modules.set(name, value.clone())?;
            Ok(value)
        })?,
    )?;

    // The launcher can grant one private settings slot. No guest-selected path.
    let path = std::env::var_os("KUI_DOCUMENT_CONFIG")
        .filter(|_| storage)
        .map(std::path::PathBuf::from);
    let api = lua.create_table()?;
    api.set(
        "now",
        lua.create_function(|_, ()| {
            Ok(SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64)
        })?,
    )?;
    api.set(
        "encode",
        lua.create_function(|lua, v| {
            toml::to_string(&lua.from_value::<toml::Value>(v)?).map_err(mlua::Error::external)
        })?,
    )?;
    api.set(
        "decode",
        lua.create_function(|lua, s: String| {
            lua.to_value(&toml::from_str::<toml::Value>(&s).map_err(mlua::Error::external)?)
        })?,
    )?;
    let mut contents = match &path {
        Some(p) if p.is_file() => Some(std::fs::read_to_string(p)?),
        _ => None,
    };
    api.set(
        "slot",
        lua.create_function_mut(move |_, new: Option<String>| {
            if let Some(s) = new {
                if s.len() > 65536 {
                    return Err(mlua::Error::runtime("settings slot full"));
                }
                let p = path
                    .as_ref()
                    .ok_or_else(|| mlua::Error::runtime("Private storage unavailable"))?;
                std::fs::write(p, &s)?;
                contents = Some(s);
            }
            Ok(contents.clone())
        })?,
    )?;
    lua.load(
        r#"
        local api = ...
        local file = "settings.toml"
        boot = {config=file}
        kui = {
          env={}, now=api.now,
          toml={encode=api.encode, try_decode=function(s) return pcall(api.decode,s) end},
          fs={
            exists=function(p) return p==file and api.slot()~=nil end,
            try_read=function(p) if p==file then return true,api.slot() end return false end,
            write=function(p,s) assert(p==file) api.slot(s) end,
          },
        }
        require("main")
        model=init()
    "#,
    )
    .set_environment(env.clone())
    .call::<()>(api)?;
    Ok(env)
}

pub(in crate::remote::document) fn run(
    pack: Source,
    mut input: impl Read,
    mut output: impl Write,
) -> mlua::Result<()> {
    let ext = kui_lua::LuaExtension::from_source("local", "")?;
    let lua = ext.lua();
    lua.set_memory_limit(32 << 20)?;
    let env = environment(lua, pack)?;
    let mut state = State::default();
    let session = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_micros() as u64;
    let mut id = 0;
    loop {
        let bytes = match read_packet(&mut input, MAX_INPUT) {
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(()),
            result => result?,
        };
        let mut last_rejected = None;
        let (ack, stamp) = match Request::decode(&bytes)? {
            Request::FollowSlots if id == 0 => (0, 0),
            Request::Invoke {
                id: action,
                data,
                seq,
                stamp,
            } if id != 0 => {
                if let Some(msg) = state.message(action, data) {
                    env.get::<Function>("update")?
                        .call::<()>(lua.to_value(&msg)?)?;
                } else {
                    last_rejected = Some(seq);
                }
                (seq, stamp)
            }
            _ => return Err(mlua::Error::runtime("invalid worker request")),
        };
        let old = state.root.take();
        state.capture(lua, env.get::<Function>("view")?.call::<Table>(())?)?;
        let root = Body::next(old.as_ref(), state.root.as_ref().unwrap(), id, true);
        id += 1;
        output.write_all(
            &Snapshot {
                revision: None,
                session,
                id,
                ack,
                last_rejected,
                stamp,
                offer: None,
                root,
            }
            .binary(false)?,
        )?;
        output.flush()?;
    }
}
