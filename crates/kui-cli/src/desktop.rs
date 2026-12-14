//! The desktop distribution uses the same binary, embedded inspector and
//! archive loader as the CLI. Only the default command and Windows subsystem
//! differ. The platform packages are assembled by scripts/pack-desktop.py.
use std::path::Path;

pub fn is_launcher() -> bool {
    std::env::args_os().next().is_some_and(|arg| {
        Path::new(&arg)
            .file_stem()
            .is_some_and(|s| s.eq_ignore_ascii_case("kui-desktop"))
    })
}

/// Prepare the native executable and icon in a fresh staging directory.
pub fn stage(dir: &Path) -> Result<i32, String> {
    use crate::icons;
    let write = |name: &str, bytes: &[u8]| {
        std::fs::write(dir.join(name), bytes).map_err(|e| format!("{name}: {e}"))
    };
    let source = std::env::current_exe().map_err(|e| e.to_string())?;
    let image = icons::default_icon();
    if cfg!(windows) {
        let mut exe = std::fs::read(source).map_err(|e| e.to_string())?;
        crate::pe::set_subsystem(&mut exe, true)?;
        write("kui-desktop.exe", &exe)?;
        write("kui.ico", &icons::ico(&image))?;
    } else {
        std::fs::copy(source, dir.join("kui-desktop")).map_err(|e| e.to_string())?;
        if cfg!(target_os = "macos") {
            write("kui.icns", &icons::icns(&image))?;
        } else {
            write("kui.png", &icons::png_of(&image, 256))?;
        }
    }
    Ok(0)
}
