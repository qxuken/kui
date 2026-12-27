use super::*;
use crate::platform::{self, ALL};

pub(super) fn bundle(partial: bool) -> Result<()> {
    let pack = Path::new(PACK);
    let mut packs = vec![];
    let mut missing = vec![];
    for core in [false, true] {
        for p in ALL {
            let name = p.ffi_pack(core);
            if pack.join(&name).is_dir() {
                packs.push((core, p, pack.join(name)));
            } else {
                missing.push(name);
            }
        }
    }
    ensure!(!packs.is_empty(), "no packs in {PACK}");
    ensure!(
        partial || missing.is_empty(),
        "missing {}. Build both variants or pass --partial",
        missing.join(", ")
    );
    let release = pack.join("release");
    reset_dir(&release)?;
    for (core, p, src) in packs {
        let name = p.ffi_bundle(core);
        let tmp = tempfile::tempdir_in(&release)?;
        let dir = tmp.path().join(&name);
        let lib = dir.join("lib").join(p.name());
        for file in files(src.join("lib"))? {
            let shared = matches!(
                file.file_name().unwrap().to_str(),
                Some("libkui_ffi.so" | "libkui_ffi.dylib" | "kui_ffi.dll" | "kui_ffi.dll.lib")
            );
            if shared || !core {
                copy_into(file, lib.join(if shared { "shared" } else { "static" }))?;
            }
        }
        for file in libraries(p) {
            ensure!(
                src.join("lib").join(file).is_file(),
                "missing {file} in {}",
                src.display()
            );
        }
        if !core {
            copy_into(src.join("link.txt"), lib.join("static"))?;
        }
        copy_into(src.join("BUILD.txt"), &lib)?;
        if p != Win32X64 {
            pkg_config(&lib, core)?;
        }
        copy_into(src.join("include"), &dir)?;
        copy_into("packages/odin/kui", &dir)?;
        link_odin(&dir.join("kui/c/kui_c.odin"), &lib, p, core)?;
        copy_into("LICENSE", &dir)?;
        let template = if core {
            include_str!("../../templates/ffi-core.md")
        } else {
            include_str!("../../templates/ffi.md")
        };
        fs::write(
            dir.join("README.md"),
            template
                .replace("{version}", VERSION)
                .replace("{platform}", p.name()),
        )?;
        platform::archive(
            tmp.path(),
            &[&name],
            &release.join(format!("{name}.{}", p.extension())),
        )?;
    }
    platform::sums(&release, "")
}

fn pkg_config(lib: &Path, core: bool) -> Result<()> {
    let dir = lib.join("pkgconfig");
    fs::create_dir_all(&dir)?;
    for &(kind, name) in linkages(core) {
        let flags = if kind == "static" {
            link_line(&lib.join("static"))?
        } else {
            "-Wl,-rpath,${libdir}".into()
        };
        let text = format!(
            "prefix=${{pcfiledir}}/../../..\nincludedir=${{prefix}}/include\nlibdir=${{pcfiledir}}/../{kind}\n\nName: {name}\nDescription: kui C library ({kind})\nVersion: {VERSION}\nCflags: -I${{includedir}}\nLibs: -L${{libdir}} -lkui_ffi {flags}\n"
        );
        fs::write(dir.join(format!("{name}.pc")), text)?;
    }
    Ok(())
}

fn static_imports(lib: &Path, base: &str, windows: bool) -> Result<String> {
    let archive = if windows {
        "kui_ffi.lib"
    } else {
        "libkui_ffi.a"
    };
    let mut imports = vec![format!("{base}/static/{archive}")];
    let mut flags = vec!["/NODEFAULTLIB:libcmt"];
    let line = link_line(&lib.join("static"))?;
    let mut tokens = line.split_whitespace();
    while let Some(t) = tokens.next() {
        let import = if t == "-framework" {
            format!(
                "system:{}.framework",
                tokens.next().context("framework name")?
            )
        } else if let Some(name) = t.strip_prefix("-l") {
            format!("system:{name}")
        } else if t.ends_with(".lib") {
            if lib.join("static").join(t).exists() {
                format!("{base}/static/{t}")
            } else {
                format!("system:{t}")
            }
        } else {
            if windows && t.starts_with('/') && !flags.contains(&t) {
                flags.push(t);
            }
            continue;
        };
        if !imports.contains(&import) {
            imports.push(import);
        }
    }
    let mut out = if windows {
        format!("\t\t@(extra_linker_flags=\"{}\")\n", flags.join(" "))
    } else {
        String::new()
    };
    out += "\t\tforeign import lib {\n";
    for item in imports {
        out += &format!("\t\t\t\"{item}\",\n");
    }
    Ok(out + "\t\t}\n")
}

fn link_odin(path: &Path, lib: &Path, p: Platform, core: bool) -> Result<()> {
    let text = read(path)?;
    let (before, rest) = text
        .split_once("// -- link:")
        .context("missing Odin link marker")?;
    let end = rest
        .find("// -- end link")
        .context("missing Odin end marker")?;
    let (os, arch) = match p {
        LinuxX64 => ("Linux", "amd64"),
        LinuxArm64 => ("Linux", "arm64"),
        DarwinArm64 => ("Darwin", "arm64"),
        Win32X64 => ("Windows", "amd64"),
    };
    let base = format!("../../lib/{}", p.name());
    let shared = if p == Win32X64 {
        "kui_ffi.dll.lib"
    } else {
        libraries(p)[0]
    };
    let shared = format!("\t\tforeign import lib {{\n\t\t\t\"{base}/shared/{shared}\",\n\t\t}}\n");
    let branch = if core {
        format!("\twhen true {{\n{shared}\t}}\n")
    } else {
        let imports = static_imports(lib, &base, p == Win32X64)?;
        format!(
            "\twhen KUI_CORE {{\n\t\t#assert(!KUI_CORE, \"use the kui-ffi-core archive for KUI_CORE\")\n{shared}\t}} else when KUI_PLUGIN || KUI_SHARED {{\n{shared}\t}} else {{\n{imports}\t}}\n"
        )
    };
    let block = format!(
        r#"// -- link: archive libraries selected by cargo xtask pack-ffi bundle
KUI_SHARED :: #config(KUI_SHARED, {core})
KUI_CORE :: #config(KUI_CORE, {core})
KUI_LIB :: #config(KUI_LIB, "system:kui_ffi.dll.lib" when ODIN_OS == .Windows else "system:kui_ffi")
KUI_PLUGIN :: #config(KUI_PLUGIN, false)

when KUI_PLUGIN && ODIN_OS == .Darwin {{
    foreign import lib "system:System"
}} else when KUI_PLUGIN && ODIN_OS != .Windows {{
    foreign import lib "system:c"
}} else when ODIN_OS == .{os} && ODIN_ARCH == .{arch} {{
{branch}}} else {{
    foreign import lib {{ KUI_LIB }}
}}
"#
    );
    fs::write(path, format!("{before}{block}{}", &rest[end..]))?;
    Ok(())
}

#[test]
fn static_link_keeps_frameworks_and_bundled_imports() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path().join("static");
    fs::create_dir(&dir)?;
    fs::write(
        dir.join("link.txt"),
        "# from rustc\n-lc -framework Metal -lc windows.1.lib kernel32.lib /FLAG",
    )?;
    fs::write(dir.join("windows.1.lib"), "")?;
    let line = static_imports(tmp.path(), "../../lib/test", true)?;
    assert!(
        line.contains("system:Metal.framework")
            && line.contains("/static/windows.1.lib")
            && line.contains("system:kernel32.lib")
            && line.contains("/FLAG")
    );
    assert_eq!(line.matches("system:c").count(), 1);
    Ok(())
}
