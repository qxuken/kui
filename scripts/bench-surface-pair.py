# /// script
# dependencies = ["psutil"]
# ///
"""uv run scripts/bench-surface-pair.py 3  (build the release CLI with surface-wasm first)."""
import json
import os
from pathlib import Path
import statistics
import subprocess
import sys
import time
import zipfile

import psutil

root = Path(__file__).resolve().parents[1]
target = root / os.environ.get("CARGO_TARGET_DIR", "target")
cli = target / "release/kui"
src = root / "examples/wasm/solar-shift"
out = target / "matched-flight"
subprocess.run([sys.executable, root / "scripts/pack-flight.py", out], check=True)
wasm = out / "solar-shift-wasm.kui"
lua = out / "solar-shift-lua.kui"
with zipfile.ZipFile(lua, "w", compression=zipfile.ZIP_DEFLATED) as pack:
    manifest = (src / "surface.json").read_text().replace("wasm32", "lua-source")
    pack.writestr("app/surface.json", manifest)
    pack.write(src / "matched.lua", "app/main.lua")


def usage(process):
    cpu = process.cpu_times()
    return cpu.user + cpu.system, process.memory_info().rss / 1048576


def run(pack):
    with subprocess.Popen([cli, "__surface-bench", pack], stdout=subprocess.PIPE,
                          stderr=subprocess.STDOUT, text=True,
                          env={**os.environ, "KUI_BENCH_EARLY_ONLY": "1"}) as p:
        viewer = psutil.Process(p.pid)
        for line in p.stdout:
            if "started pid " in line:
                worker = psutil.Process(int(line.split()[-1]))
                time.sleep(.65)
                samples = []
                for _ in range(27):
                    samples.append((time.monotonic(), usage(worker), usage(viewer)))
                    time.sleep(.095)
            elif line.startswith("early "):
                item = {"runtime": pack.stem, "pack_B": pack.stat().st_size}
                for i, name in enumerate(["guest", "viewer"], 1):
                    elapsed = samples[-1][0] - samples[0][0]
                    cpu = samples[-1][i][0] - samples[0][i][0]
                    item[name + "_core_pct"] = round(100 * cpu / elapsed, 3)
                    item[name + "_rss_MiB"] = round(statistics.median(s[i][1] for s in samples), 2)
                item["frames"] = line.strip()
                print(json.dumps(item), flush=True)
            elif "reaped" not in line:
                print(line.strip(), file=sys.stderr)
        if p.wait():
            raise SystemExit("benchmark failed")


for i in range(int(sys.argv[1]) if len(sys.argv) > 1 else 3):
    for pack in ([lua, wasm] if i % 2 == 0 else [wasm, lua]):
        run(pack)
