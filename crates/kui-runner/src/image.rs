//! Decode once during app setup or on a worker. Lua's ordinary file
//! reader preserves app-relative paths, packaged mounts and test effects.
use mlua::{Lua, LuaString, Table};

#[cfg(not(target_os = "wasi"))]
use kui_native::decode_image;

// Same portable decoder as the book's browser host, without a window.
#[cfg(target_os = "wasi")]
#[allow(dead_code)]
#[path = "../../kui-native/src/decode.rs"]
mod decode;
#[cfg(target_os = "wasi")]
use decode::decode_image;

/// Install after the host has prepared its `kui.fs.read`.
pub fn install(lua: &Lua) -> mlua::Result<()> {
    let kui: Table = lua.globals().get("kui")?;
    let image = lua.create_table()?;
    image.set(
        "try_decode",
        crate::result::try_fn(lua, |lua, bytes: LuaString| {
            let pixels =
                decode_image(&bytes.as_bytes()).map_err(|e| crate::result::fail_as("parse", e))?;
            Ok((
                pixels.width,
                pixels.height,
                lua.create_string(&pixels.rgba)?,
            ))
        })?,
    )?;
    kui.set("images", image)?;
    lua.load(
        r#"
        local image = kui.images
        function image.try_load(path)
            local ok, bytes, code = kui.fs.try_read(path)
            if not ok then return false, bytes, code end
            return image.try_decode(bytes)
        end
        local function pixels(ok, w, h, rgba)
            -- load and decode tail-call this helper.
            if not ok then error(w, 2) end
            return w, h, rgba
        end
        function image.load(path) return pixels(image.try_load(path)) end
        function image.decode(bytes) return pixels(image.try_decode(bytes)) end
    "#,
    )
    .set_name("@kui:image")
    .exec()
}
