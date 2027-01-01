#!/usr/bin/env python3
"""Package the native runner as Kui Desktop on the current release host."""
import argparse
import os
from pathlib import Path
import plistlib
import shutil
import subprocess
import sys
import tarfile
import tempfile

ROOT = Path(__file__).resolve().parents[1]
FILES = ROOT / "packaging" / "desktop"


def run(*args):
    subprocess.run(args, check=True)


def mac_info(version):
    docs, types = [], []
    for ext, name, parent in [
        ("kuitrace", "Kui performance trace", "public.data"),
        ("kui", "Kui application archive", "public.zip-archive"),
    ]:
        uti = "dev.qxuken.kui." + ext
        docs.append(dict(CFBundleTypeName=name, CFBundleTypeRole="Viewer",
                         LSHandlerRank="Owner", LSItemContentTypes=[uti]))
        types.append(dict(UTTypeIdentifier=uti, UTTypeDescription=name,
                          UTTypeConformsTo=[parent],
                          UTTypeTagSpecification={"public.filename-extension": [ext]}))
    numeric, _, suffix = version.partition("-")
    return dict(CFBundleName="Kui", CFBundleDisplayName="Kui",
                CFBundleIdentifier="dev.qxuken.kui.desktop", CFBundlePackageType="APPL",
                CFBundleExecutable="kui-desktop", CFBundleIconFile="kui.icns",
                CFBundleShortVersionString=numeric,
                CFBundleVersion=suffix.split(".")[-1] if suffix else numeric,
                CFBundleGetInfoString="Kui " + version,
                **plistlib.loads((FILES / "runner-info.plist").read_bytes()),
                NSHighResolutionCapable=True, LSApplicationCategoryType="public.app-category.developer-tools",
                NSLocalNetworkUsageDescription="Connect to the Kui document server you select on your local network.",
                CFBundleURLTypes=[dict(CFBundleURLName="dev.qxuken.kui.document",
                                       CFBundleTypeRole="Viewer", CFBundleURLSchemes=["kui"])],
                CFBundleDocumentTypes=docs, UTExportedTypeDeclarations=types)


def mac(stage, runner, version, asset, sign):
    volume = stage / "volume"
    app = volume / "Kui.app"
    contents = app / "Contents"
    for folder, name in [("MacOS", "kui-desktop"), ("Resources", "kui.icns")]:
        (contents / folder).mkdir(parents=True)
        (stage / name).rename(contents / folder / name)
    (contents / "Info.plist").write_bytes(plistlib.dumps(mac_info(version)))
    (volume / "Applications").symlink_to("/Applications")
    run("plutil", "-lint", contents / "Info.plist")
    # Publish only the exact bytes that passed signature and image checks.
    dmg = stage / "Kui.dmg"
    options = [] if sign else ["--ad-hoc"]
    run("bash", ROOT / "scripts/sign-macos-runner.sh", runner, volume, dmg, *options)
    shutil.move(str(dmg), asset)


def linux(stage, asset):
    for name in ["install.sh", "kui.xml"]:
        shutil.copy(FILES / name, stage)
    with tarfile.open(asset, "w:gz") as archive:
        archive.add(stage, arcname="Kui")
    # Install the actual tarball into an isolated XDG tree, then remove it.
    with tempfile.TemporaryDirectory() as tmp:
        run("tar", "-xzf", asset, "-C", tmp)
        data = Path(tmp) / "data with spaces"
        env = dict(os.environ, XDG_DATA_HOME=str(data), XDG_CONFIG_HOME=tmp)
        entry = data / "applications/dev.qxuken.kui.desktop"
        link = entry.with_name("dev.qxuken.kui-url.desktop")

        def check_handlers(expected):
            schemes = subprocess.check_output(["gio", "mime", "x-scheme-handler/kui"],
                                              env=env, text=True)
            if (link.name in schemes) != expected:
                raise RuntimeError(f"Unexpected kui:// registration: {schemes}")
            for ext in ("kui", "kuitrace"):
                types = subprocess.check_output(["gio", "mime", f"application/x-{ext}"],
                                                env=env, text=True)
                if (entry.name in types) != expected:
                    raise RuntimeError(f"Unexpected .{ext} registration: {types}")

        installer = Path(tmp) / "Kui" / "install.sh"
        subprocess.run([installer], env=env, check=True)
        run("desktop-file-validate", entry, link)
        check_handlers(True)
        installed = data / "dev.qxuken.kui"
        run(installed / "kui-desktop", "-V")
        subprocess.run([installed / "install.sh", "--uninstall"], env=env, check=True)
        check_handlers(False)
        if installed.exists() or entry.exists() or link.exists():
            raise RuntimeError("Uninstall left the app behind")


def windows(stage, version, asset):
    compiler = shutil.which("makensis") or str(Path(os.environ["ProgramFiles(x86)"]) / "NSIS/makensis.exe")
    run(compiler, "/V2", f"/DVERSION={version}", f"/DSTAGE={stage}", f"/DOUT={asset}", FILES / "kui.nsi")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("platform", choices=["darwin-arm64", "linux-x64", "linux-arm64", "win32-x64"])
    parser.add_argument("runner", type=Path)
    parser.add_argument("--out", type=Path, default=ROOT / "target/pack/desktop")
    parser.add_argument("--sign", action="store_true", help="Use release signing on macOS")
    args = parser.parse_args()
    runner = args.runner.resolve(strict=True)
    # Register a URL handler only with a runner that can actually use it.
    # Pre-session runners can exit successfully with global help.
    lines = subprocess.check_output([runner, "session", "--help"], text=True).splitlines()
    if "kui session init NAME" not in lines:
        parser.error("runner does not support document sessions")
    version = subprocess.check_output([runner, "-V"], text=True).split()[1]
    args.out.mkdir(parents=True, exist_ok=True)
    base = args.out.resolve() / f"kui-desktop-{version}-{args.platform}"
    if not args.platform.startswith(sys.platform + "-"):
        parser.error("build on the target OS")
    with tempfile.TemporaryDirectory() as tmp:
        stage = Path(tmp)
        run(runner, "__stage-desktop", stage)
        if sys.platform == "darwin":
            mac(stage, runner, version, f"{base}.dmg", args.sign)
        elif sys.platform == "win32":
            windows(stage, version, f"{base}.exe")
        else:
            linux(stage, f"{base}.tar.gz")


if __name__ == "__main__":
    main()
