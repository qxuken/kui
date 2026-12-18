"""Summarize callback trials and a single-window CADisplayLink/Metal trace."""
from bisect import bisect_left
import json
from pathlib import Path
from statistics import median

ROOT = Path(__file__).resolve().parent


def p95(samples):
    return sorted(samples)[int(len(samples) * 0.95)]


def summarize(path):
    rows = [json.loads(line) for line in path.read_text().splitlines()]
    for scene in ("text", "repeat"):
        runs = [r for r in rows if r["scene"] == scene]
        steps = [v for r in runs for v in r["intervals_us"]]
        cpu = median(r["cpu_ms"] / r["updates"] for r in runs)
        print(path.name, scene, f"CPU {cpu:.3f} ms, p95 {p95(steps)} µs,",
              f"long {sum(v > 12500 for v in steps)}/{len(steps)}")


def report(label, seconds):
    us = [s * 1e6 for s in seconds]
    print(label, f"n={len(us)} median={median(us):.0f} µs p95={p95(us):.0f} µs")


def preceding(events, at):
    i = bisect_left(events, at)
    assert i, "no previous event"
    return events[i - 1]


def trace(path):
    data = {"screen": [], "tick": [], "acquire": []}
    for line in path.read_text().splitlines():
        cols = line.split()
        if cols and cols[0] in data:
            data[cols[0]].append(list(map(float, cols[1:])))
    print(path.name)
    # Ignore initial hidden frames and pipeline warmup. Each trace has one window.
    screen = sorted(data["screen"])[70:]
    ready = sorted(t for _, t, _ in data["acquire"])
    ticks = sorted(t for t, _, _ in data["tick"])
    report("Tick to submit", (a - preceding(ticks, a) for a, _, _ in screen))
    report("Drawable ready to submit", (a - preceding(ready, a) for a, _, _ in screen))
    report("Submit to display", (b - a for a, b, _ in screen if b > 0))
    presented = [b for _, b, _ in screen if b > 0]
    gaps = [b - a for a, b in zip(presented, presented[1:])]
    report("Display interval", gaps)
    print("Long display intervals", sum(v > .0125 for v in gaps), "skipped", len(screen) - len(presented))


if __name__ == "__main__":
    for path in sorted(ROOT.glob("*.jsonl")):
        summarize(path)
    for name in ("baseline-repeat.out", "tracedirect.out"):
        trace(ROOT / name)
