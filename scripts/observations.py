"""Throwaway loopback relay and local snapshot stores. No private Kui dependency."""
import json
import os
from pathlib import Path
import shutil
import subprocess

ROOT = Path(__file__).resolve().parents[1]
ENGINES = ("sqlite", "wal", "weekend")


def build(weekend):
    base = ROOT / "target" / ("shared-store-weekend" if weekend else "shared-store")
    src = base / "src"
    src.mkdir(parents=True, exist_ok=True)
    source = Path(os.environ.get("WEEKEND_DB", Path.home() / "projects/weekend-db")).resolve()
    dep = f'weekend-db = {{ path = {json.dumps(str(source))}, optional = true }}' if weekend else ""
    feature = '"dep:weekend-db"' if weekend else ""
    (base / "Cargo.toml").write_text(f"""[package]
name = "shared-store"
version = "0.0.0"
edition = "2024"
[dependencies]
rusqlite = {{ version = "=0.41.1", features = ["bundled"] }}
{dep}
[features]
default = [{'"weekend"' if weekend else ''}]
weekend = [{feature}]
[workspace]
""")
    shutil.copyfile(ROOT / "scripts/shared-store.rs", src / "main.rs")
    shutil.copyfile(ROOT / "crates/kui-cli/src/remote/link/simulator.rs", src / "simulator.rs")
    subprocess.run(["cargo", "build", "--offline", "--release", "--target-dir", base / "build"],
                   cwd=base, check=True)
    return base / "build/release/shared-store"


def start(engine, ledger, children, key):
    if engine not in ENGINES:
        raise SystemExit(f"Select one of {ENGINES}")
    binary = build(engine == "weekend")
    relay = subprocess.Popen([binary, "relay", str(ledger) + ".relay"], stdout=subprocess.PIPE, text=True)
    children.append(relay)
    addr = relay.stdout.readline().strip()
    if not addr:
        raise RuntimeError("Mailbox startup failed")
    print("Shared observations", addr, "local store", engine, flush=True)
    return {key: addr, "KUI_STORE_HELPER": str(binary), "KUI_STORE_ENGINE": engine}
