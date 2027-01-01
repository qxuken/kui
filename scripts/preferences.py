"""Compare one Preferences app in three placements. Ctrl+3 cycles profiles, Ctrl+4 cuts the page."""
import argparse
import asyncio
import contextlib
import json
import os
from pathlib import Path
import subprocess
import zipfile

ROOT = Path(__file__).resolve().parents[1]
TARGET = ROOT / os.environ.get("CARGO_TARGET_DIR", "target")
CLI = TARGET / "release/kui"
APP = ROOT / "addons/kit/samples/preferences"
PAGE = ROOT / "examples/lua/preferences-page"
POSITIONS = {"server": "10,38", "local": "162,76", "embedded": "312,114"}


def package(folder):
    path = folder / "preferences.kui"
    manifest = dict(format=1, id="Preferences", runtime="lua-document",
                    abi=dict(major=3, minor=0), required=[], optional=["storage.private"])
    with zipfile.ZipFile(path, "w") as pack:
        for name in ["surface.json", "main.lua", "settings.lua", "view.lua"]:
            data = json.dumps(manifest).encode() if name == "surface.json" else (APP / name).read_bytes()
            pack.writestr(zipfile.ZipInfo("app/" + name), data, compress_type=zipfile.ZIP_DEFLATED)
    return path


def build():
    subprocess.run(["cargo", "build", "--locked", "--release", "-p", "kui-cli",
                    "--features", "surface-wasm", "--target-dir", TARGET], cwd=ROOT, check=True)


async def log(reader, label):
    async for line in reader:
        print(f"[{label}] {line.decode().rstrip()}", flush=True)


async def main(args):
    args.state = args.state.resolve()
    args.state.mkdir(exist_ok=True, parents=True)
    pack = package(args.state)
    children, viewers, logs = [], [], []
    try:
        for mode, pos in POSITIONS.items():
            if args.only and args.only != mode:
                continue
            config = args.state / (mode + ".toml")
            env = {**os.environ, "KUI_WINDOW_AT": pos, "KUI_DOCUMENT_CONFIG": str(config)}
            cmd = [CLI, "surface", pack]
            if mode != "local":
                app = APP if mode == "server" else PAGE
                extra = ["--config", config] if mode == "server" else []
                host = await asyncio.create_subprocess_exec(
                    CLI, "serve", app, "--mode", "document", "--listen", "127.0.0.1:0",
                    "--", *extra, stderr=asyncio.subprocess.PIPE)
                children.append(host)
                async for line in host.stderr:
                    if b"Open with kui connect " in line:
                        address = line.split(b"Open with kui connect ")[1].split()[0].decode()
                        break
                    print(line.decode(), end="")
                else:
                    raise RuntimeError("page host exited")
                logs.append(asyncio.create_task(log(host.stderr, mode + " host")))
                cmd = [CLI, "connect", address, "--mode", "document", "--stats",
                       "--latency", str(args.latency), "--jitter", str(args.jitter),
                       "--kbps", str(args.kbps), "--offline", "12000"]
                if not args.json:
                    cmd.append("--binary")
                if mode == "embedded":
                    cmd.extend(["--surface", f"Preferences={pack}"])
            print(mode, config, flush=True)
            viewer = await asyncio.create_subprocess_exec(*cmd, env=env, stderr=asyncio.subprocess.PIPE)
            logs.append(asyncio.create_task(log(viewer.stderr, mode)))
            children.append(viewer)
            viewers.append(viewer)
        if any(await asyncio.gather(*(p.wait() for p in viewers))):
            raise SystemExit("viewer failed")
    finally:
        for child in children:
            if child.returncode is None:
                with contextlib.suppress(ProcessLookupError):
                    child.terminate()
        await asyncio.gather(*(p.wait() for p in children))
        await asyncio.gather(*logs)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--only", choices=POSITIONS)
    parser.add_argument("--state", type=Path, default=TARGET / "preferences-demo")
    parser.add_argument("--json", action="store_true", help="use legacy network encoding")
    parser.add_argument("--latency", type=int, default=350)
    parser.add_argument("--jitter", type=int, default=35)
    parser.add_argument("--kbps", type=int, default=256)
    flags = parser.parse_args()
    build()
    with contextlib.suppress(KeyboardInterrupt):
        asyncio.run(main(flags))
