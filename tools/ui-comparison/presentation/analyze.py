"""Pool Metal intervals without crossing launches and align submit gaps to late frames."""
import argparse
import csv
import math
import statistics
import sys
from collections import defaultdict


def p95(values):
    return round(sorted(values)[math.ceil(.95 * len(values)) - 1], 4)


def gaps(values):
    return [1000 * (b - a) for a, b in zip(values, values[1:])]


def analyze(frames, late):
    runs = defaultdict(lambda: defaultdict(list))
    for row in csv.DictReader(frames):
        runs[row["scene"], row["build"]][row["trial"]].append(
            (float(row["submit_s"]), float(row["present_s"]))
        )

    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(["scene", "build", "callbacks", "zero_time", "submit_p95_ms",
                     "intervals", "present_p95_ms", "present_over_12.5_ms",
                     "delay_p50_ms", "delay_p95_ms"])
    events = csv.writer(late, lineterminator="\n")
    events.writerow(["scene", "build", "trial", "frame_index", "present_interval_ms",
                     "delay_ms", "submit_interval_ms", "submit_interval_next_ms",
                     "submit_interval_two_later_ms"])
    for (scene, build), trials in sorted(runs.items()):
        delays, submits, presents = [], [], []
        missing = 0
        for trial, pairs in trials.items():
            pairs.sort()
            delivered = [(i, s, p) for i, (s, p) in enumerate(pairs) if p > 0]
            delivered.sort(key=lambda r: r[2])
            missing += len(pairs) - len(delivered)
            delays.extend((p - s)*1000 for _, s, p in delivered)
            durations = gaps([s for s, _ in pairs])
            intervals = gaps([p for _, _, p in delivered])
            submits.extend(durations)
            presents.extend(intervals)
            for gap, (i, sent, shown) in zip(intervals, delivered[1:]):
                if gap > 12.5:
                    nearby = [round(durations[k], 4) if 0 <= k < len(durations) else ""
                              for k in [i-1, i, i+1]]
                    events.writerow([scene, build, trial, i, round(gap, 4),
                                     round(1000*(shown-sent), 4), *nearby])
        writer.writerow([scene, build, len(delays)+missing, missing, p95(submits),
                         len(presents), p95(presents), sum(d > 12.5 for d in presents),
                         round(statistics.median(delays), 4), p95(delays)])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--late", type=argparse.FileType("w"), required=True)
    analyze(sys.stdin, parser.parse_args().late)
