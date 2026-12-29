#!/usr/bin/env python3
"""Compare remote Preferences or run --console, --chat, --chat --pair, --shop or --checklist."""

import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import threading
import time

ROOT = Path(__file__).resolve().parents[1]
SAMPLES = ROOT / "addons/kit/samples"
DEFAULTS = ["--latency", "100", "--jitter", "35", "--kbps", "256", "--offline", "8000"]


def log(mode, stream):
    for line in stream:
        print(f"[{mode}] {line}", end="", flush=True)


def main():
    flags = sys.argv[1:]
    if "--help" in flags or "-h" in flags:
        print(__doc__)
        print("Pass kui connect options to the viewer(s). Preferences defaults:", *DEFAULTS)
        print("Shop: --cold uses a private empty cache, --basic skips resources, --layout-major 1 simulates a mismatch.")
        print("Individual samples use 350 ms latency and a 12000 ms outage.")
        return
    pair = "--pair" in flags
    if pair:
        flags.remove("--pair")
        if "--chat" not in flags or "--client" in flags:
            raise SystemExit("--pair uses --chat and assigns the two client names.")
    sizes = {"--shop": "1060x730", "--chat": "1100x780", "--checklist": "780x580", "--console": "1060x790"}
    selected = [flag for flag in flags if flag in sizes]
    if len(selected) > 1 or "--mode" in flags:
        raise SystemExit("The launcher chooses the mode. Pick one of --console, --chat, --shop or --checklist.")
    sample = selected[0] if selected else None
    cold = sample == "--shop" and "--cold" in flags
    basic = sample == "--shop" and "--basic" in flags
    if cold:
        flags.remove("--cold")
    if basic:
        flags.remove("--basic")
    if sample:
        flags.remove(sample)
        flags = ["--size", "680x670" if pair else sizes[sample], "--latency", "350", "--offline", "12000", *flags]
    subprocess.run(["cargo", "build", "--locked", "--release", "-p", "kui-cli"],
                   cwd=ROOT, check=True)
    target = ROOT / os.environ.get("CARGO_TARGET_DIR", "target")
    kui = target / "release" / ("kui.exe" if os.name == "nt" else "kui")
    children = []

    def start(*args, position=None):
        env = os.environ.copy()
        if position:
            env["KUI_WINDOW_AT"] = position
        if sample == "--shop" and args[0] == "serve":
            env["KUI_RESOURCE_DIR"] = str(SAMPLES / "shop/resources")
        child = subprocess.Popen([kui, *args], cwd=ROOT, text=True, stderr=subprocess.PIPE, env=env)
        children.append(child)
        return child

    with tempfile.TemporaryDirectory(prefix="kui-compare-") as directory:
        try:
            if sample == "--shop" and not basic:
                if "--resource-lock" not in flags:
                    flags += ["--resource-lock", str(SAMPLES / "shop/viewer-lock.json")]
                if "--resource-cache" not in flags:
                    cache = Path(directory) / "resources" if cold else ROOT / "target/shop-cache"
                    flags += ["--resource-cache", str(cache)]
            servers, viewers = [], []
            for mode in (("document",) if sample else ("quads", "document")):
                if sample in ("--chat", "--checklist", "--shop"):
                    app, args = SAMPLES / sample[2:], []
                elif sample == "--console":
                    app, args = SAMPLES / "server-console", [directory]
                else:
                    config = Path(directory) / mode / "tidewater.toml"
                    config.parent.mkdir()
                    app, args = SAMPLES / "preferences", ["--config", config]
                server = start("serve", app, "--mode", mode, "--listen",
                               "127.0.0.1:0", "--", *args)
                servers.append(server)
                for line in server.stderr:
                    print(f"[{mode}] {line}", end="", flush=True)
                    if "Open with kui connect " in line:
                        addr = line.split("Open with kui connect ")[1].split()[0]
                        break
                else:
                    raise SystemExit(f"{mode} server exited before listening")
                threading.Thread(target=log, args=(mode, server.stderr), daemon=True).start()
                for name, position in ([("Alice", "10,65"), ("Bob", "705,65")] if pair else [(None, None)]):
                    identity = ["--client", name] if name else []
                    viewer = start("connect", addr, "--mode", mode, *DEFAULTS, *flags, *identity,
                                   position=position)
                    viewers.append(viewer)
                    threading.Thread(target=log, args=(name or mode, viewer.stderr), daemon=True).start()
            controls = "F3 cycles profiles. F4 cuts the socket."
            if sample == "--chat":
                controls += " F6 drops the next committed receipt and disconnects."
            if sample in (None, "--console", "--shop"):
                controls += " F5 toggles prediction in document mode."
            print(controls, "Close all viewers or press Ctrl+C to stop.", flush=True)
            while any(v.poll() is None for v in viewers):
                if any(s.poll() is not None for s in servers) or any(v.poll() for v in viewers):
                    raise SystemExit("A comparison process exited unexpectedly.")
                time.sleep(0.25)
        finally:
            for child in reversed(children):
                if child.poll() is None:
                    child.terminate()
                try:
                    child.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    child.kill()
                    child.wait()


if __name__ == "__main__":
    signal.signal(signal.SIGTERM, signal.default_int_handler)
    try:
        main()
    except KeyboardInterrupt:
        pass
