//! One viewer-provisioned guest. A local .kui file is a container here.
//! The ordinary runner's executable manifests are never evaluated on this path.
use crate::archive::{ZipReader, is_safe_name, sha256_hex};
use kui_lua::LuaExtension;
use mlua::{Lua, Table};
use serde::Deserialize;
use std::{
    cell::Cell,
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    format: u32,
    id: String,
    runtime: String,
    abi: Version,
    required: Vec<String>,
    optional: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Version {
    major: u32,
    minor: u32,
}

impl Manifest {
    fn check(&self, id: &str) -> Result<(), &'static str> {
        if self.format != 1 || self.id != id {
            return Err("Pack identity or format mismatch");
        }
        if !(self.runtime == "lua-source"
            || self.runtime == "lua-components"
            || self.runtime == "lua-reducer"
            || self.runtime == "lua-document"
            || cfg!(feature = "surface-wasm")
                && matches!(
                    self.runtime.as_str(),
                    "wasm32" | "wasm-components" | "wasm-reducer"
                ))
            || self.abi.major
                != if self.runtime == "lua-document" || self.runtime.ends_with("-reducer") {
                    3
                } else if self.runtime.ends_with("-components") {
                    2
                } else {
                    1
                }
            || self.abi.minor > 0
        {
            return Err("This pack needs a different runtime or surface ABI");
        }
        if self
            .required
            .iter()
            .any(|s| !matches!(s.as_str(), "input.pointer" | "assets.images"))
        {
            return Err("A required capability is unavailable");
        }
        Ok(())
    }
}

fn read(path: &Path, limit: usize) -> io::Result<Vec<u8>> {
    let mut b = Vec::new();
    fs::File::open(path)?
        .take(limit as u64 + 1)
        .read_to_end(&mut b)?;
    if b.len() > limit {
        return Err(io::Error::other("surface budget exceeded"));
    }
    Ok(b)
}

pub(super) enum Source {
    Folder(PathBuf),
    Pack(ZipReader, Arc<[u8]>),
}
impl Source {
    pub(super) fn open(path: &Path) -> io::Result<Self> {
        if path.is_dir() {
            return Ok(Self::Folder(path.to_owned()));
        }
        // Pin the exact bytes across inspection, approval and launch.
        let bytes = read(path, 8 << 20)?;
        Self::pack(bytes)
    }
    pub(super) fn pack(bytes: Vec<u8>) -> io::Result<Self> {
        let bytes: Arc<[u8]> = bytes.into();
        Ok(Self::Pack(ZipReader::open(bytes.clone())?, bytes))
    }
    pub(super) fn identity(&self) -> mlua::Result<(String, String)> {
        let m: Manifest = serde_json::from_slice(&self.member("surface.json", 8192)?)
            .map_err(mlua::Error::external)?;
        if !super::valid_client(&m.id) {
            return Err(mlua::Error::runtime("invalid pack id"));
        }
        m.check(&m.id).map_err(mlua::Error::runtime)?;
        Ok((m.id, m.runtime))
    }
    pub(super) fn wants_storage(&self) -> mlua::Result<bool> {
        let manifest: Manifest = serde_json::from_slice(&self.member("surface.json", 8192)?)
            .map_err(mlua::Error::external)?;
        Ok(manifest.optional.iter().any(|s| s == "storage.private"))
    }
    pub(super) fn member(&self, name: &str, limit: usize) -> io::Result<Vec<u8>> {
        if !is_safe_name(name) {
            return Err(io::Error::other("invalid asset name"));
        }
        match self {
            Self::Folder(dir) => {
                let file = dir.join(name).canonicalize()?;
                if !file.starts_with(dir) || !file.is_file() {
                    return Err(io::Error::other("invalid app asset"));
                }
                read(&file, limit)
            }
            Self::Pack(zip, _) => zip
                .get(&format!("app/{name}"))
                .filter(|e| !e.is_special() && !e.is_dir())
                .ok_or_else(|| io::Error::other("missing pack asset"))?
                .read_bounded(limit),
        }
    }
}

// Invalidate outstanding handles even if a guest retains a reference.
type Grant = Rc<Cell<bool>>;
fn check_grant(grant: &Grant) -> mlua::Result<()> {
    if grant.get() {
        Ok(())
    } else {
        Err(mlua::Error::runtime("save access ended"))
    }
}
fn storage(lua: &Lua, path: PathBuf, grant: Grant) -> mlua::Result<Table> {
    let slot = lua.create_table()?;
    let src = path.clone();
    let read_grant = grant.clone();
    slot.set(
        "read",
        lua.create_function(move |lua, ()| {
            check_grant(&read_grant)?;
            match read(&src, 1024) {
                Ok(data) => lua.create_string(data).map(Some),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(mlua::Error::external(e)),
            }
        })?,
    )?;
    slot.set(
        "write",
        lua.create_function(move |_, data: mlua::LuaString| {
            check_grant(&grant)?;
            if data.as_bytes().len() > 1024 {
                return Err(mlua::Error::runtime("save slot full"));
            }
            let dir = path.parent().unwrap();
            fs::create_dir_all(dir)?;
            let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
            tmp.write_all(&data.as_bytes())?;
            tmp.persist(&path).map_err(mlua::Error::external)?;
            Ok(())
        })?,
    )?;
    Ok(slot)
}

fn prepare(lua: &Lua, path: &Path, id: &str, isolated: bool) -> mlua::Result<()> {
    let source = Rc::new(Source::open(path)?);
    let globals = lua.globals();
    let pointer = match &*source {
        Source::Folder(_) => true, // Legacy, explicitly mapped local tree.
        Source::Pack(_, bytes) => {
            let digest = sha256_hex(bytes);
            let manifest: Manifest = serde_json::from_slice(&source.member("surface.json", 8192)?)
                .map_err(mlua::Error::external)?;
            manifest.check(id).map_err(mlua::Error::runtime)?;
            if manifest.runtime == "lua-document" {
                return Err(mlua::Error::runtime(
                    "document pack needs the document viewer",
                ));
            }
            if manifest.runtime.ends_with("-components") || manifest.runtime.ends_with("-reducer") {
                return super::components::install(
                    lua,
                    &source,
                    &digest,
                    &manifest.runtime,
                    manifest.optional.iter().any(|s| s == "network.sync"),
                );
            }
            if manifest.runtime == "wasm32" && !isolated {
                return Err(mlua::Error::runtime("Wasm requires worker"));
            }
            globals.set("wasm_guest", manifest.runtime == "wasm32")?;
            globals.set("pack_id", &digest[..12])?;
            if manifest.optional.iter().any(|s| s == "storage.private")
                && let Some(dir) = std::env::var_os("KUI_DEMO_SAVES")
            {
                let file = PathBuf::from(dir).join(digest);
                globals.set(
                    "new_save",
                    lua.create_function(move |lua, ()| {
                        let grant = Rc::new(Cell::new(true));
                        let slot = storage(lua, file.clone(), grant.clone())?;
                        let revoke = lua.create_function(move |_, ()| {
                            grant.set(false);
                            Ok(())
                        })?;
                        Ok((slot, revoke))
                    })?,
                )?;
            }
            let pointer = manifest.required.iter().any(|s| s == "input.pointer");
            if isolated {
                globals.set("needs_pointer", pointer)?;
                super::worker::install(lua, bytes.clone())?;
                return Ok(());
            }
            pointer
        }
    };
    globals.set("needs_pointer", pointer)?;
    runtime(lua, source)
}

pub(super) fn runtime(lua: &Lua, source: Rc<Source>) -> mlua::Result<()> {
    let globals = lua.globals();
    let kui = lua.create_table()?;
    kui.set("args", lua.create_table()?)?;
    globals.set("kui", kui.clone())?;
    {
        let assets = source.clone();
        let fs = lua.create_table()?;
        fs.set(
            "try_read",
            lua.create_function(move |lua, name: String| {
                if !name.ends_with(".png") {
                    return Err(mlua::Error::runtime("expected a bundled PNG"));
                }
                let bytes = assets.member(&name, 2 << 20)?;
                Ok((true, lua.create_string(bytes)?))
            })?,
        )?;
        kui.set("fs", fs)?;
        kui_runner::image::install(lua)?;
    }
    globals.set(
        "start_guest",
        lua.create_function(move |lua: &Lua, env: Table| {
            lua.load(source.member("main.lua", 256 << 10)?)
                .set_mode(mlua::chunk::ChunkMode::Text)
                .set_environment(env)
                .set_name("@surface/main.lua")
                .exec()
        })?,
    )
}

pub(super) fn extension(id: &str, path: &Path, stats: bool) -> mlua::Result<LuaExtension> {
    configured(
        id,
        path,
        stats,
        std::env::var_os("KUI_DEMO_INLINE").is_none(),
    )
}
pub(super) fn configured(
    id: &str,
    path: &Path,
    stats: bool,
    isolated: bool,
) -> mlua::Result<LuaExtension> {
    LuaExtension::from_source_with("surface", include_str!("surface.lua"), |lua| {
        lua.globals().set("surface_stats", stats)?;
        lua.globals().set(
            "can_restart",
            std::env::var_os("KUI_DEMO_RESTART").is_some(),
        )?;
        if let Err(err) = prepare(lua, path, id, isolated) {
            eprintln!("kui surface: {err}");
            lua.globals()
                .set("unavailable", "Installed pack unavailable or incompatible")?;
        }
        Ok(())
    })
}
