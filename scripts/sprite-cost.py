#!/usr/bin/env python3
"""Compare streamed and GPU-resident PNG sprites in the same windowed Solar Shift scene."""
import argparse
import json
import math
import os
from pathlib import Path
import statistics
import subprocess

ROOT = Path(__file__).resolve().parents[1]
TARGET = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")).resolve()
KUI = TARGET / "release" / ("kui.exe" if os.name == "nt" else "kui")
GAME = ROOT / "examples" / "lua" / "apps" / "solar-shift"
MODES = ("bulk", "gpu")


def scene(n, mode, *options, trace=None, pose=None):
    env = os.environ.copy()
    env.pop("KUI_PERF_TRACE", None)
    if trace:
        env["KUI_PERF_TRACE"] = str(trace)
    subprocess.run([KUI, "run", GAME, "--no-rename", "--size", "960x600", *options,
                    "--", "--pose" if pose else "--bench", str(n), str(pose or 360), mode], env=env, check=True)


def record(n, mode, trace):
    scene(n, mode, trace=trace)
    result = subprocess.check_output([KUI, "perf", "frames", trace, "--frames", "61:350",
                                      "--sort", "frame", "--asc", "--all", "--json"])
    rows = json.loads(result)["data"]
    if len(rows) != 290 or any(r["work"] is None for r in rows):
        raise RuntimeError(f"Incomplete trace: {trace}")
    return rows


def stats(runs):
    work = sorted(row["work"] for run in runs for row in run)
    gaps = [b["begin"] - a["begin"] for run in runs for a, b in zip(run, run[1:])]
    return dict(samples=len(work), p50_ms=statistics.median(work),
                p95_ms=work[math.ceil(.95 * len(work)) - 1],
                over_120hz=sum(ms > 1000/120 for ms in work),
                over_60hz=sum(ms > 1000/60 for ms in work),
                mean_frame_interval_ms=statistics.mean(gaps))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--counts", type=int, nargs="+", default=[50000, 100000])
    args = parser.parse_args()
    if args.runs < 1 or any(n < 1 or n > 100000 for n in args.counts):
        parser.error("Use at least one run and 1 to 100000 sprites")
    out = TARGET / "sprite-gpu"
    out.mkdir(exist_ok=True, parents=True)
    report = {}
    for n in args.counts:
        for tick in (1, 137):
            shots = [out / f"{mode}-{n}-tick{tick}.png" for mode in MODES]
            for mode, shot in zip(MODES, shots):
                scene(n, mode, "--shot", shot, "--after", "0", pose=tick)
            if shots[0].read_bytes() != shots[1].read_bytes():
                raise RuntimeError(f"Rendered frames differ for {n} sprites at tick {tick}")
        samples = {mode: [] for mode in MODES}
        for i in range(args.runs):
            for mode in (MODES if i % 2 == 0 else MODES[::-1]):
                trace = out / f"{mode}-{n}-{i+1}.kuitrace"
                rows = record(n, mode, trace)
                samples[mode].append(rows)
                print(f"{trace.name}  p50 {stats([rows])['p50_ms']:.3f} ms", flush=True)
        report[n] = {mode: stats(runs) for mode, runs in samples.items()}
        for mode, data in report[n].items():
            print(f"{n} {mode}  p50 {data['p50_ms']:.3f} ms  p95 {data['p95_ms']:.3f} ms  "
                  f"over 120/60 Hz budgets {data['over_120hz']}/{data['over_60hz']} "
                  f"of {data['samples']} frames")
        speedup = report[n][MODES[0]]["p50_ms"] / report[n][MODES[1]]["p50_ms"]
        print(f"Median speedup {speedup:.2f}x", flush=True)
    (out / "summary.json").write_text(json.dumps(report, indent=2) + "\n")


if __name__ == "__main__":
    main()
