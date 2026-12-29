//! Inline surface experiment. One explicitly installed, trusted Lua guest
//! per viewer, with a separate VM and the same local frame driver and GPU.
//! No guest loader is exposed through the document's component vocabulary.
use kui_lua::LuaExtension;
use mlua::{Lua, Table};
use std::path::Path;

pub(super) fn extension(dir: &Path, stats: bool) -> mlua::Result<LuaExtension> {
    LuaExtension::from_source_with("surface", include_str!("surface.lua"), |lua| {
        let globals = lua.globals();
        let kui = lua.create_table()?;
        kui.set("args", lua.create_table()?)?;
        let fs = lua.create_table()?;
        let root = dir.to_owned();
        fs.set(
            "try_read",
            lua.create_function(move |lua, name: String| {
                let path = root
                    .join(name)
                    .canonicalize()
                    .map_err(mlua::Error::external)?;
                if !path.starts_with(&root) {
                    return Err(mlua::Error::runtime("asset outside installed app"));
                }
                let bytes = std::fs::read(path).map_err(mlua::Error::external)?;
                Ok((true, lua.create_string(bytes)?))
            })?,
        )?;
        kui.set("fs", fs)?;
        globals.set("kui", kui)?;
        kui_runner::image::install(lua)?;
        globals.set("surface_stats", stats)?;
        globals.set(
            "can_restart",
            std::env::var_os("KUI_DEMO_RESTART").is_some(),
        )?;
        let main = dir.join("main.lua");
        globals.set(
            "start_guest",
            lua.create_function(move |lua: &Lua, env: Table| {
                let (f, err) = kui_runner::loader::load_file(lua, &main, Some(env), false);
                f.ok_or_else(|| mlua::Error::runtime(err.unwrap_or_default()))?
                    .call::<()>(())
            })?,
        )
    })
}
