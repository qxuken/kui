//! Lua facilities for the embedded native and browser hosts.
use std::{
    io,
    path::{Path, PathBuf},
};

use mlua::{Function, IntoLuaMulti, Lua, MultiValue, Table, Value};

use crate::kit;

pub const ARGS_LUA: &str = include_str!("args.lua");
pub const WEB_APP_DIR: &str = "/app";

pub(crate) struct Metadata<'a> {
    pub name: &'a str,
    pub id: &'a str,
    pub version: &'a str,
    pub platform: &'a str,
    pub packed_hash: Option<&'a str>,
}

#[derive(Clone)]
pub(crate) struct Paths {
    pub app: PathBuf,
    data: PathBuf,
    cache: PathBuf,
}

impl Paths {
    pub fn new(
        app: impl Into<PathBuf>,
        data: impl Into<PathBuf>,
        cache: impl Into<PathBuf>,
    ) -> Self {
        Self {
            app: app.into(),
            data: data.into(),
            cache: cache.into(),
        }
    }

    fn resolve(&self, path: &str) -> io::Result<PathBuf> {
        let relative = Path::new(path);
        let full = self.app.join(relative);
        // WASI already confines and normalizes paths through its virtual mount.
        if cfg!(not(target_os = "wasi"))
            && (relative
                .components()
                .any(|part| part == std::path::Component::ParentDir)
                || ![&self.app, &self.data, &self.cache]
                    .iter()
                    .any(|root| full.starts_with(root)))
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "path is outside the packed app",
            ));
        }
        Ok(full)
    }
}

pub fn initialize(app: &kui_lua::LuaExtension) -> mlua::Result<Function> {
    let globals = app.lua().globals();
    if globals.get::<Value>("model")?.is_nil()
        && let Some(init) = globals.get::<Option<Function>>("init")?
    {
        globals.set("model", init.call::<Value>(())?)?;
    }
    globals.get("__kui_run_tasks")
}

/// Core automatically places only providers that export the root alone.
/// Apps with component exports need the same explicit root on each host.
pub struct AppRoot(bool);

impl AppRoot {
    /// Watched scripts can gain or lose component exports on any save.
    pub fn explicit() -> Self {
        Self(true)
    }

    pub fn new(app: &kui_lua::LuaExtension) -> Self {
        Self(!kui_core::Extension::components(app).is_empty())
    }

    pub fn place(&self, ui: &mut kui_core::Ui<'_>) {
        use kui_core::Value;
        if self.0 {
            // Kit's one-time seed changes the automatic key order.
            ui.component("app/root", &Value::map([("key", Value::str("app/root"))]));
        }
    }
}

/// A packaged frame drains once before layout. Check pending work after
/// event delivery, including tasks enqueued by the last root fill.
pub struct FrameTasks {
    root: AppRoot,
    drain: Function,
    pending: Function,
}
impl FrameTasks {
    /// Initialize before freezing exported component names in the host.
    pub fn mount(
        mut app: kui_lua::LuaExtension,
        extensions: &mut kui_core::Extensions,
    ) -> mlua::Result<Self> {
        let drain = initialize(&app)?;
        app.refresh_components()?;
        let tasks = Self::with_drain(&app, drain)?;
        extensions
            .push_as("app", Box::new(app))
            .map_err(mlua::Error::runtime)?;
        Ok(tasks)
    }

    /// For drivers that manage their own extension registration.
    pub fn new(app: &kui_lua::LuaExtension) -> mlua::Result<Self> {
        Self::with_drain(app, initialize(app)?)
    }

    fn with_drain(app: &kui_lua::LuaExtension, drain: Function) -> mlua::Result<Self> {
        Ok(Self {
            root: AppRoot::new(app),
            drain,
            pending: app.lua().globals().get("__kui_tasks_pending")?,
        })
    }
    pub fn view(&self, ui: &mut kui_core::Ui<'_>, kit: kui_core::OriginId) {
        crate::kit::seed(ui, kit);
        self.root.place(ui);
    }

    pub fn before_frame(&self) {
        if let Err(error) = self.drain.call::<()>(()) {
            eprintln!("{error}");
        }
    }
    pub fn pending(&self) -> bool {
        self.pending.call::<bool>(()).unwrap_or_else(|error| {
            eprintln!("{error}");
            false
        })
    }
}

pub fn install_web(lua: &Lua, name: &str, id: &str, version: &str) -> mlua::Result<()> {
    install(
        lua,
        Metadata {
            name,
            id,
            version,
            platform: "web",
            packed_hash: None,
        },
        &Paths::new(WEB_APP_DIR, "/data", "/cache"),
    )
}

pub(crate) fn install(lua: &Lua, app: Metadata<'_>, paths: &Paths) -> mlua::Result<()> {
    kit::install_ui(lua)?;
    kui_lua::set_script_dir(lua, &paths.app)?;
    let kui = lua.create_table()?;
    let fs = lua.create_table()?;
    let root = paths.clone();
    fs.set(
        "exists",
        lua.create_function(move |_, path: String| {
            Ok(root.resolve(&path).is_ok_and(|path| path.exists()))
        })?,
    )?;
    let root = paths.clone();
    fs.set(
        "try_read",
        lua.create_function(move |lua, path: String| {
            let path = match root.resolve(&path) {
                Ok(path) => path,
                Err(error) => return file_failure(lua, Path::new(&path), error),
            };
            match std::fs::read(&path) {
                Ok(bytes) => (true, lua.create_string(bytes)?).into_lua_multi(lua),
                Err(error) => file_failure(lua, &path, error),
            }
        })?,
    )?;
    let root = paths.clone();
    fs.set(
        "try_write",
        lua.create_function(move |lua, (path, bytes): (String, mlua::LuaString)| {
            modify_file(lua, &root, &path, |path| write(path, &bytes.as_bytes()))
        })?,
    )?;
    let root = paths.clone();
    fs.set(
        "try_mkdir",
        lua.create_function(move |lua, path: String| {
            modify_file(lua, &root, &path, |path| std::fs::create_dir_all(path))
        })?,
    )?;
    let root = paths.clone();
    fs.set(
        "try_remove",
        lua.create_function(move |lua, path: String| {
            modify_file(lua, &root, &path, |path| {
                if path.is_dir() {
                    std::fs::remove_dir_all(path)
                } else {
                    std::fs::remove_file(path)
                }
            })
        })?,
    )?;
    crate::json::install(lua, &kui)?;
    kui.set("args", lua.create_table()?)?;
    kui.set("env", lua.create_table()?)?;
    kui.set(
        "__task_error",
        lua.create_function(|_, message: String| {
            eprintln!("{message}");
            Ok(())
        })?,
    )?;
    kui.set(
        "now",
        lua.create_function(|_, ()| {
            Ok(std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs_f64()
                * 1000.0)
        })?,
    )?;
    kui.set("name", app.name)?;
    kui.set("id", app.id)?;
    kui.set("app_version", app.version)?;
    kui.set("version", env!("CARGO_PKG_VERSION"))?;
    kui.set("platform", app.platform)?;
    kui.set("dir", paths.app.to_string_lossy().as_ref())?;
    kui.set("data_dir", paths.data.to_string_lossy().as_ref())?;
    kui.set("cache_dir", paths.cache.to_string_lossy().as_ref())?;
    let packed = lua.create_table()?;
    packed.set("runner", env!("CARGO_PKG_VERSION"))?;
    packed.set("bytecode", false)?;
    packed.set("hash", app.packed_hash)?;
    kui.set("packed", packed)?;
    kui.set("fs", fs)?;

    let globals = lua.globals();
    globals.set("kui", kui.clone())?;
    let package: Table = globals.get("package")?;
    let loaded: Table = package.get("loaded")?;
    loaded.set("kui", kui)?;
    let root = paths.app.to_string_lossy();
    let mut path = format!("{root}/?.lua;{root}/?/init.lua");
    if cfg!(target_os = "wasi") {
        path.push(';');
        path.push_str(&package.get::<String>("path")?);
    } else {
        // The app's file writes go through kui.fs on a native filesystem.
        for name in ["io", "os"] {
            globals.set(name, Value::Nil)?;
            loaded.set(name, Value::Nil)?;
        }
    }
    package.set("path", path)?;
    package.set("cpath", "")?;
    package.get::<Table>("searchers")?.set(3, Value::Nil)?;
    package.get::<Table>("searchers")?.set(4, Value::Nil)?;
    let paths = paths.clone();
    let loadfile = lua.create_function(move |lua, (path, env): (String, Option<Table>)| {
        let path = match paths.resolve(&path) {
            Ok(path) => path,
            Err(err) => return Ok((None, Some(format!("cannot open {path}: {err}")))),
        };
        Ok(crate::loader::load_file(lua, &path, env, false))
    })?;
    crate::loader::install(lua, loadfile, cfg!(target_os = "wasi"))?;
    lua.load(ARGS_LUA).set_name("@kui:args").exec()?;
    lua.load(include_str!("app.lua"))
        .set_name("@kui:app")
        .exec()?;
    crate::image::install(lua)
}

fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    std::fs::create_dir_all(dir)?;
    #[cfg(feature = "embedded")]
    {
        use std::io::Write;
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        temp.write_all(bytes)?;
        temp.as_file().sync_all()?;
        temp.persist(path)?;
        Ok(())
    }
    #[cfg(not(feature = "embedded"))]
    std::fs::write(path, bytes)
}

fn file_failure(lua: &Lua, path: &Path, error: io::Error) -> mlua::Result<MultiValue> {
    let code = crate::result::io_code(&error);
    (false, format!("{}: {error}", path.display()), code).into_lua_multi(lua)
}

fn modify_file(
    lua: &Lua,
    paths: &Paths,
    path: &str,
    modify: impl FnOnce(&Path) -> io::Result<()>,
) -> mlua::Result<MultiValue> {
    let file = match paths.resolve(path) {
        Ok(file) => file,
        Err(error) => return file_failure(lua, Path::new(path), error),
    };
    if file.starts_with(&paths.app) {
        let message = format!(
            "{path}: a packed app's own files are read-only — write under kui.data_dir ({})",
            paths.data.display(),
        );
        return (false, message, "denied").into_lua_multi(lua);
    }
    match modify(&file) {
        Ok(()) => true.into_lua_multi(lua),
        Err(error) => file_failure(lua, &file, error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_apps_load_source_and_reject_lua_bytecode() -> mlua::Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let lua = Lua::new();
        let source = "return 42";
        let bytecode = lua.load(source).into_function()?.dump(false);
        std::fs::write(dir.path().join("source.lua"), source).unwrap();
        std::fs::write(dir.path().join("compiled.lua"), &bytecode).unwrap();
        install(
            &lua,
            Metadata {
                name: "Test",
                id: "dev.kui.test",
                version: "1",
                platform: "test",
                packed_hash: Some("app-content-hash"),
            },
            &Paths::new(
                dir.path(),
                dir.path().join("data"),
                dir.path().join("cache"),
            ),
        )?;
        lua.globals()
            .set("compiled", lua.create_string(bytecode)?)?;
        lua.load(
            r#"
            assert(require("source") == 42)
            assert(kui.packed.hash == "app-content-hash")
            assert(load("return value", "source", "t", {value = 42})() == 42)
            assert(load(compiled, "compiled", "b") == nil)
            assert(not pcall(require, "compiled"))
            assert(loadfile == nil and dofile == nil)
            "#,
        )
        .exec()
    }
}
