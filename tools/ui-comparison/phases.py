"""Time the native text path inside the Kui runner with --features frame-stats."""
import argparse
import csv
import json
import os
import select
import statistics
import subprocess
import sys
import time

from quiet import guarded


def measure(path, scene):
    with subprocess.Popen([path], stdout=subprocess.PIPE, env=dict(os.environ, SCENE=scene),
                          bufsize=0) as proc:
        try:
            deadline = time.monotonic() + 15
            while (t := deadline - time.monotonic()) > 0 and select.select([proc.stdout], [], [], t)[0]:
                line = proc.stdout.readline()
                if not line:
                    break
                if line.startswith(b"phases "):
                    rows = json.loads(line[7:])
                    assert len(rows) == 120
                    return rows
            raise RuntimeError("Did not receive 120 frames from " + path)
        finally:
            proc.terminate()


parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("before")
parser.add_argument("after")
parser.add_argument("--scene", choices=["text", "repeat", "monitor"], default="text")
args = parser.parse_args()
writer = csv.writer(sys.stdout, lineterminator="\n")
writer.writerow(["trial", "build", "phase", "median_ms", "p95_ms"])
programs = [("before", args.before), ("after", args.after)]
for trial in range(4):
    for build, binary in programs:
        values = guarded(f"phases/{build}/{args.scene}", lambda _: measure(binary, args.scene))
        for phase, samples in zip(["view", "layout", "render", "maintenance", "work"],
                                  zip(*values), strict=True):
            writer.writerow([trial, build, phase, statistics.median(samples), sorted(samples)[113]])
    programs.reverse()
