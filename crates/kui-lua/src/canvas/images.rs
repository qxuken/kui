//! Ownership of image registrations made from this Lua VM.
use super::{FrameUi, Pixel, bad, handle_arg};
use kui_core::{ImageId, SessionId, SharedResources};
use mlua::{Lua, LuaString, Table, Value};
use std::collections::HashMap;

// The VM may see handles owned by a host or another extension. Only
// registrations made through this VM can be changed or released here.
#[derive(Default)]
struct Images(HashMap<ImageId, (SessionId, SharedResources)>);

impl Images {
    fn owned(&self, value: Value, session: SessionId) -> mlua::Result<ImageId> {
        let id = ImageId::from_ffi(handle_arg(&value, "image id")?);
        if self.0.get(&id).is_none_or(|(s, _)| *s != session) {
            return Err(bad("image is not owned by this script in this session"));
        }
        Ok(id)
    }
}

impl Drop for Images {
    fn drop(&mut self) {
        for (id, (_, resources)) in self.0.drain() {
            resources.remove_image(id);
        }
    }
}

fn rgba(w: u32, h: u32, value: Value) -> mlua::Result<LuaString> {
    let Value::String(bytes) = value else {
        return Err(bad("expected a binary string of RGBA bytes"));
    };
    if w == 0
        || h == 0
        || w.checked_mul(h)
            .and_then(|n| n.checked_mul(4))
            .map(|n| n as usize)
            != Some(bytes.as_bytes().len())
    {
        return Err(bad(
            "expected positive width and height and width × height × 4 RGBA bytes",
        ));
    }
    Ok(bytes)
}

pub(crate) fn images(lua: &Lua, env: &Table, ui: FrameUi) -> mlua::Result<()> {
    // Reentrant component handles build separate env tables in the same VM.
    // The script owns its images across all of those handles.
    type Registry = std::rc::Rc<std::cell::RefCell<Images>>;
    let owned = if let Some(registry) = lua.app_data_ref::<Registry>() {
        Registry::clone(&registry)
    } else {
        let registry = Registry::default();
        lua.set_app_data(registry.clone());
        registry
    };
    let added = owned.clone();
    env.set(
        "add_image",
        lua.create_function(
            move |_, (Pixel(w), Pixel(h), pixels): (Pixel, Pixel, Value)| {
                let pixels = rgba(w, h, pixels)?;
                let mut frame = ui.borrow_mut()?;
                let core = frame.core();
                let id = core.resources.add_image(w, h, pixels.as_bytes().to_vec());
                added
                    .borrow_mut()
                    .0
                    .insert(id, (core.session().id(), core.resources.clone()));
                Ok(id.to_ffi())
            },
        )?,
    )?;
    let updated = owned.clone();
    env.set(
        "update_image",
        lua.create_function(
            move |_, (id, Pixel(w), Pixel(h), pixels): (Value, Pixel, Pixel, Value)| {
                let pixels = rgba(w, h, pixels)?;
                let mut frame = ui.borrow_mut()?;
                let core = frame.core();
                let id = updated.borrow().owned(id, core.session().id())?;
                let bytes = pixels.as_bytes();
                if !core.update_image_with(id, w, h, |dst| dst.copy_from_slice(&bytes)) {
                    return Err(bad("image is no longer registered"));
                }
                Ok(())
            },
        )?,
    )?;
    env.set(
        "remove_image",
        lua.create_function(move |_, id: Value| {
            let mut frame = ui.borrow_mut()?;
            let core = frame.core();
            let mut owned = owned.borrow_mut();
            let id = owned.owned(id, core.session().id())?;
            owned.0.remove(&id);
            core.remove_image(id);
            Ok(())
        })?,
    )
}
