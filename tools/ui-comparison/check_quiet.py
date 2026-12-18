"""Check a quiet-suite.sh results directory and summarize matched pairs."""
import argparse
from collections import defaultdict
import csv
import json
import math
from pathlib import Path
from statistics import median

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("results", type=Path)
parser.add_argument("--strict", action="store_true", help="check 15%% CPU even for the main suite")
args = parser.parse_args()
root = args.results


def require(condition, detail):
    if not condition:
        raise ValueError(f"Invalid result in {root}: {detail}")


def read(name):
    with (root / f"{name}.csv").open() as source:
        return list(csv.DictReader(source))


def audit(name, limit, expected):
    rows = read(name)
    accepted = [r for r in rows if r["accepted"] == "1"]
    require(len(accepted) == expected, f"{name}: {len(accepted)} accepted, expected {expected}")
    for r in accepted:
        require(int(r["max_compilers"]) == 0 and float(r["pre_busy_pct"]) <= limit, r)
        if r["background_pct"]:
            require(float(r["background_pct"]) <= limit, r)
        else:
            require(float(r["busy_pct"]) <= 30, r)
    print(name, len(accepted), "accepted,", len(rows) - len(accepted), "rejected")


def values(row):
    yield row["footprint_mib"]
    yield row["peak_mib"]
    yield row["rss_mib"]
    if row["scene"] != "idle":
        yield row["cpu_ms"] / row["updates"]
        yield row["instructions"] / row["updates"]
        gaps = sorted(row["intervals_us"])
        yield gaps[math.ceil(.95 * len(gaps)) - 1]


def compare(name, count):
    with (root / f"{name}.jsonl").open() as source:
        rows = [json.loads(line) for line in source]
    index = {(r["trial"], r["scene"], r["name"]): r for r in rows}
    require(len(index) == len(rows) == count, f"{name}: expected {count} distinct launches")
    for row in rows:
        n = row["updates"]
        require(len(row["intervals_us"]) == max(0, n - 1), f"{name}: inconsistent intervals")
        require(row["scene"] == "idle" or n >= 3, f"{name}: missing active updates")
    if name == "suite":
        captured = {f'{r["scene"]}-{r["name"]}.png' for r in rows if r["capture"]}
        actual = {p.name for p in (root / "screenshots").glob("*.png") if p.stat().st_size}
        require(len(captured) == 42 and captured == actual, "missing or unexpected screenshots")
        for build in sorted({r["name"] for r in rows}):
            startup = [r["startup_ms"] for r in rows if r["name"] == build and r["trial"] < 3]
            require(len(startup) == 21, f"{build}: missing first-view samples")
            print(build, "first view ms", median(startup))
    if name in ("paired", "overlap"):
        current, reference = ("on", "off") if name == "overlap" else ("after", "before")
        for a, b in zip(rows[::2], rows[1::2], strict=True):
            require((a["trial"], a["scene"]) == (b["trial"], b["scene"]), f"{name}: split pair")
            require(max(a["background_pct"], b["background_pct"]) <= 15, f"{name}: busy pair")
            require({a["name"], b["name"]} == {current, reference}, f"{name}: wrong builds")
        references = [reference]
    else:
        current = "kui" if name == "suite" else "after"
        references = ["before", "gpui"]
    for reference in references:
        wins = [[] for _ in range(6)]
        changes = defaultdict(list)
        for (trial, scene, app), row in index.items():
            if app != current:
                continue
            measurements = list(zip(values(row), values(index[trial, scene, reference]), strict=True))
            for i, (a, b) in enumerate(measurements):
                wins[i].append(a < b)
            if name in ("paired", "overlap"):
                # Normalize each process by its actual callback count before
                # comparing adjacent launches. Avoid a ratio of group medians.
                delta = [100 * (a / b - 1) for a, b in measurements[3:]]
                for group in (scene, "all"):
                    changes[group].append(delta)
        print(name, "lower than", reference, "in footprint / peak / RSS / CPU / instructions / callback p95",
              *(f"{sum(s)}/{len(s)}" for s in wins))
        for scene, pairs in sorted(changes.items()):
            print(name, scene, "median paired change in CPU / instructions / callback p95",
                  *(f"{median(column):+.2f}%" for column in zip(*pairs, strict=True)))


if __name__ == "__main__":
    audit("audit", 15 if args.strict else 20, 338)
    for name, n in [("suite", 153), ("text", 36), ("load", 36)]:
        compare(name, n)
    if (root / "paired.jsonl").exists():
        audit("paired-audit", 15, 37)
        compare("paired", 72)
    if (root / "overlap.jsonl").exists():
        audit("overlap-audit", 15, 21)
        compare("overlap", 40)
    for name, n in [("labels", 80), ("verify", 40), ("wake", 400), ("presentation", 18),
                    ("rss", 16), ("attribution", 6)]:
        require(len(read(name)) == n, f"{name}: expected {n} rows")
    for scene in ["text", "monitor", "idle"]:
        require(len(read(scene + "-memory")) == 36, f"{scene}: missing memory samples")
        builds = {r["build"] for r in read(scene + "-heap")}
        require(builds == {"before", "after", "gpui"}, f"{scene}: missing heap samples")
    for scene in ["text", "monitor", "repeat"]:
        require(len(read(scene + "-phases")) == 40, f"{scene}: missing phases")
    for name, field in [("frames", "callbacks"), ("gaps", "present_over_12.5_ms")]:
        require(len(read(name)) == sum(int(r[field]) for r in read("pooled")), name)

    if (root / "steady").is_dir():
        root = root / "steady"
        audit("audit", 15, 237)
        for name, n in [("suite", 153), ("text", 36), ("load", 36)]:
            compare(name, n)
