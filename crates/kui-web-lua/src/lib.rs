//! The prebuilt browser runner for projects shipped by `kui pack --format web`.
#![cfg(target_os = "wasi")]

use std::{
    cell::{OnceCell, RefCell},
    path::Path,
};

use kui_core::{DevtoolsDock as Dock, Extensions, Fill, Session, SvgFileUpdate, Ui};
use kui_lua::LuaExtension;
use kui_runner::{app, kit};
use kui_web::{App, Runner};
use serde_json::Value;

#[path = "../../kui-web/host.rs"]
mod host;
mod playground;

thread_local! {
    static APP: RefCell<Option<Extensions>> = const { RefCell::new(None) };
    static TASKS: OnceCell<(app::FrameTasks,kui_core::OriginId)> = const { OnceCell::new() };
}

struct AppModel;

impl App for AppModel {
    fn before_frame(&mut self, _core: &mut kui_core::Core) {
        TASKS.with(|t| t.get().unwrap().0.before_frame());
    }
    fn view(&mut self, ui: &mut Ui<'_>) {
        TASKS.with(|t| {
            let (tasks, origin) = t.get().unwrap();
            tasks.view(ui, *origin);
        });
    }
}

fn make_runner() -> Runner<AppModel> {
    let mut fonts = Vec::from(host::bundled_fonts());
    fonts.push(include_bytes!("../../kui-cli/assets/fonts/NotoSansMono-Regular.ttf").to_vec());
    let session = Session::with_fonts("en-US", fonts);
    session.set_svg_file_resolver(|path, previous| {
        // A packed asset has one revision for the lifetime of this instance.
        let path = Path::new(app::WEB_APP_DIR).join(path);
        if !path.starts_with(app::WEB_APP_DIR) {
            return SvgFileUpdate::Changed {
                stamp: None,
                data: Err(format!(
                    "{}: SVG files must be part of the packed app",
                    path.display()
                )),
            };
        }
        let stamp = Some((0, 0));
        if previous == stamp {
            SvgFileUpdate::Unchanged
        } else {
            SvgFileUpdate::Changed {
                stamp,
                data: std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display())),
            }
        }
    });
    let mut runner = Runner::new(AppModel, &session);
    runner.set_extensions(APP.with(|app| app.take().expect("a packed app is loaded")));
    let core = runner.core_mut();
    core.set_native_menus(false);
    core.set_native_menu_bar(false);
    core.set_devtools_dock_choices(&[Dock::Bottom, Dock::Off]);
    runner
}

#[unsafe(no_mangle)]
pub extern "C" fn select_app() -> usize {
    load().err().map_or(0, |error| {
        host::publish_browser_bytes(error.to_string().into_bytes())
    })
}

fn load() -> Result<(), Box<dyn std::error::Error>> {
    let manifest: Value = serde_json::from_str(&host::browser_text())?;
    if manifest["runner"].as_str() != Some(env!("CARGO_PKG_VERSION")) {
        return Err("the app bundle and its browser runner use different kui versions".into());
    }
    let entry = manifest["entry"]
        .as_str()
        .ok_or("web bundle has no entry")?;
    let name = manifest["name"].as_str().ok_or("web bundle has no name")?;
    let id = manifest["id"].as_str().ok_or("web bundle has no id")?;
    let version = manifest["version"]
        .as_str()
        .ok_or("web bundle has no version")?;
    let root = Path::new(app::WEB_APP_DIR);
    let entry = root.join(entry);
    let source =
        std::fs::read_to_string(&entry).map_err(|e| format!("{}: {e}", entry.display()))?;
    let editable = manifest["playground"].as_bool() == Some(true);
    if editable && source.len() > 128 * 1024 {
        return Err("Playground source is limited to 128 KiB".into());
    }
    let app = LuaExtension::from_source_with(format!("@{}", entry.display()), &source, |lua| {
        if editable {
            playground::install(lua)?;
        }
        app::install_web(lua, name, id, version)
    })?;

    let mut extensions = Extensions::new();
    let kit = kit::extension()?;
    kui_lua::set_script_dir(kit.lua(), root)?;
    if editable {
        playground::install(kit.lua())?;
    }
    let origin = extensions.add(kit::NAMESPACE, Box::new(kit))?;
    let frames = app::FrameTasks::mount(app, &mut extensions)?;
    TASKS.with(|tasks| {
        tasks
            .set((frames, origin))
            .map_err(|_| "packed app tasks already initialized")
    })?;
    APP.with_borrow_mut(|app| *app = Some(extensions));
    Ok(())
}

#[unsafe(no_mangle)]
pub extern "C" fn playground_reset_budget() {
    playground::reset();
}

/// View errors are normally drawn in the core and available in devtools.
/// Editable previews also surface them beside the source, without treating
/// ordinary layout/configuration warnings as failed Lua execution.
#[unsafe(no_mangle)]
pub extern "C" fn playground_error() -> usize {
    host::RUNNER.with_borrow_mut(|runner| {
        runner
            .core_mut()
            .take_warnings()
            .into_iter()
            .find(|warning| warning.code == kui_core::diag::EXTENSION_VIEW_ERROR)
            .map_or(0, |warning| {
                host::publish_browser_bytes(warning.message.into_bytes())
            })
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn next_frame_at() -> f64 {
    host::RUNNER.with_borrow(|runner| runner.next_frame_at().unwrap_or(0.0))
}

#[unsafe(no_mangle)]
pub extern "C" fn frame_for_gpu(width: f32, height: f32, scale: f32, time: f64) -> u32 {
    host::RUNNER.with_borrow_mut(|runner| {
        runner.frame_for_gpu(kui_core::Size::new(width, height), scale, time)
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn run_tasks() -> u32 {
    // Kept for the existing JS host ABI. Work runs before layout.
    TASKS.with(|tasks| u32::from(tasks.get().is_some_and(|(frames, _)| frames.pending())))
}

#[unsafe(no_mangle)]
pub extern "C" fn app_set_devtools(on: u32) {
    host::RUNNER.with_borrow_mut(|runner| runner.core_mut().set_devtools(on != 0));
}

#[unsafe(no_mangle)]
pub extern "C" fn app_devtools_height() -> f32 {
    host::RUNNER.with_borrow_mut(|runner| runner.core_mut().devtools_inset().h)
}
