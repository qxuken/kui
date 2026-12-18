"""Align display intervals, GPU completion and drawable acquisition by frame."""

import argparse
from bisect import bisect_right
from collections import defaultdict
import csv
import math
from pathlib import Path
import statistics
import sys


def gap(values):
    return [(y - x) * 1000 for x, y in zip(values, values[1:])]


def p95(values):
    return round(sorted(values)[math.ceil(.95 * len(values)) - 1], 4)


def parse(lines):
    data = defaultdict(list)
    for line in lines:
        parts = line.split()
        if parts and parts[0] in ("acquire", "gpu", "tick", "screen", "metal"):
            data[parts[0]].append(tuple(map(float, parts[1:])))
    gpu = {ts: (start, end) for ts, start, end, *_ in data["gpu"]}
    # Discard startup, keeping zero-time callbacks to count skipped drawables.
    draws = sorted(data["screen"])[75:]
    if len(draws) < 3:
        raise ValueError("Need at least 78 presentation callbacks")
    acquired = sorted((end, start) for start, end, _ in data["acquire"])
    acquired_at = [end for end, _ in acquired]
    ticks = sorted(t for t, *_ in data["tick"])
    rows = []
    for sent, shown, callback in draws:
        start, end = gpu[sent]
        if not 0 < start <= end:
            raise ValueError("Missing Metal command timing")
        if data["metal"]:
            # The CAMetalDisplayLink update provides a drawable directly.
            tick = ready = asked = None
        else:
            i = bisect_right(acquired_at, sent)
            j = bisect_right(ticks, sent)
            ready, asked = acquired[i-1] if i else (None, None)
            tick = ticks[j-1] if j else None
        rows.append((sent, start, end, shown, callback, tick, asked, ready))
    return rows


def summary(name, rows):
    sends = [r[0] for r in rows]
    presented = sorted(r[3] for r in rows if r[3] > 0)
    intervals = gap(presented)
    delays = [(r[3] - r[0]) * 1000 for r in rows if r[3] > 0]
    render = [(r[2] - r[1]) * 1000 for r in rows]
    completion = [(r[2] - r[0]) * 1000 for r in rows]
    return [name, len(rows), len(rows) - len(presented), p95(gap(sends)),
            p95(render), p95(completion), round(max(completion), 4),
            round(statistics.median(delays), 4), p95(intervals),
            sum(v > 12.5 for v in intervals)]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("logs", type=Path, nargs="+")
    parser.add_argument("--frames", type=argparse.FileType("w"))
    args = parser.parse_args()
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(["log", "callbacks", "zero_time", "submit_p95_ms", "gpu_p95_ms",
                     "submit_to_gpu_end_p95_ms", "submit_to_gpu_end_max_ms",
                     "submit_to_display_median_ms", "display_p95_ms", "over_12.5_ms"])
    if args.frames:
        frames = csv.writer(args.frames, lineterminator="\n")
        frames.writerow(["log", "index", "submit_s", "gpu_start_s", "gpu_end_s",
                         "show_s", "callback_s", "tick_s", "request_s", "ready_s"])
    for log in args.logs:
        rows = parse(log.read_text().splitlines())
        writer.writerow(summary(log.stem, rows))
        if args.frames:
            for i, row in enumerate(rows):
                frames.writerow([log.stem, i, *row])


if __name__ == "__main__":
    main()
