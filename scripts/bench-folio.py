# /// script
# dependencies = ["psutil"]
# ///
"""uv run scripts/bench-folio.py 3. Uses the release CLI, no document server."""
import argparse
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


def trial(runtime, pack, slow, codec):
    with tempfile.TemporaryDirectory() as drafts:
        env = {**os.environ, "KUI_DEMO_DRAFTS": drafts, "KUI_DOCUMENT_CODEC": codec}
        env.pop("KUI_FOLIO_RETAIN", None)
        if codec == "retained":
            env.update(KUI_DOCUMENT_CODEC="msgpack", KUI_FOLIO_RETAIN="1")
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
            row.update(runtime=runtime, codec=codec, pack_B=pack.stat().st_size)
            print(json.dumps(row), flush=True)
            return row


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("repeats", type=int, nargs="?", default=3)
    parser.add_argument("--retained", action="store_true", help="compare stateless and retained ABI 3 with MessagePack")
    parser.add_argument("--compare", action="store_true", help="Include all ABI 3 reply codecs")
    parser.add_argument("--pace", choices=["both","normal","slow"], default="both")
    args = parser.parse_args()
    packs = {(name, abi): folio.package(name, abi) for name in ["lua","wasm"]
             for abi in ([3] if args.retained else [2, 3] if args.compare else [2])}
    for slow in [False, True]:
        if args.pace != "both" and slow != (args.pace == "slow"):
            continue
        cases = [(name, abi, codec) for (name, abi) in packs
                 for codec in (["msgpack", "retained"] if args.retained else ["legacy"] if abi == 2 else
                               ["msgpack"] if slow else ["msgpack","compact","protobuf","minimal"])]
        for i in range(args.repeats):
            for name, abi, codec in (reversed(cases) if i % 2 else cases):
                trial(name, packs[name, abi], slow, codec)
