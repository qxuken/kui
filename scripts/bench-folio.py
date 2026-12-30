# /// script
# dependencies = ["psutil"]
# ///
"""uv run scripts/bench-folio.py 3. Uses the release CLI, no document server."""
import json
import os
import statistics
import subprocess
import sys
import tempfile
import time

import psutil

sys.dont_write_bytecode = True
import folio


def usage(process):
    cpu = process.cpu_times()
    return cpu.user + cpu.system, process.memory_info().rss / 1048576


def trial(runtime, pack, slow):
    with tempfile.TemporaryDirectory() as drafts:
        env = {**os.environ, "KUI_DEMO_DRAFTS": drafts}
        env.pop("KUI_DEMO_SERVICE", None)
        env.pop("KUI_BENCH_SLOW", None)
        if slow:
            env["KUI_BENCH_SLOW"] = "1"
        with subprocess.Popen([folio.CLI, "__surface-bench", pack], stdout=subprocess.PIPE,
                              stderr=subprocess.STDOUT, env=env, text=True) as p:
            viewer = psutil.Process(p.pid)
            row = None
            for line in p.stdout:
                if "started pid" in line:
                    guest = psutil.Process(int(line.split()[-1]))
                elif "editor trace started" in line:
                    samples = []
                    for _ in range(26):
                        samples.append((time.monotonic(), usage(guest), usage(viewer)))
                        time.sleep(.10)
                elif line.startswith("{"):
                    row = json.loads(line)
                else:
                    print(line.rstrip(), file=sys.stderr)
            if p.wait() or not row:
                raise RuntimeError(f"{runtime} trial failed")
            for i, name in enumerate(["guest", "viewer"], 1):
                elapsed = samples[-1][0] - samples[0][0]
                cpu = samples[-1][i][0] - samples[0][i][0]
                row[name + "_core_pct"] = round(100 * cpu / elapsed, 3)
                row[name + "_rss_MiB"] = round(statistics.median(s[i][1] for s in samples), 2)
            row.update(runtime=runtime, pack_B=pack.stat().st_size)
            print(json.dumps(row), flush=True)
            return row


if __name__ == "__main__":
    packs = {name: folio.package(name) for name in ["lua", "wasm"]}
    for slow in [False, True]:
        for i in range(int(sys.argv[1]) if len(sys.argv) > 1 else 3):
            for runtime in (reversed(packs) if i % 2 else packs):
                trial(runtime, packs[runtime], slow)
