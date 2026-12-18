"""Rotate four catalog allocation policies using one instrumented binary on macOS."""
import csv
import os
import re
import subprocess
import sys


def sample(binary, eager, owned):
    env = dict(os.environ)
    for flag, enabled in [("CENSUS_EAGER", eager), ("CENSUS_OWNED", owned)]:
        if enabled:
            env[flag] = "1"
        else:
            env.pop(flag, None)
    with subprocess.Popen([binary], env=env, stdout=subprocess.PIPE) as proc:
        try:
            if proc.stdout.readline().strip() != b"ready":
                raise RuntimeError("Expected the instrumented catalog example")
            pid = str(proc.pid)
            rss = int(subprocess.check_output(["ps", "-p", pid, "-o", "rss="]))
            memory = subprocess.check_output(["vmmap", "-wide", "-pages", pid], text=True)
            row = re.search(
                r"^DefaultMallocZone_\w+\s+\d+\s+\d+\s+\d+\s+\d+\s+(\d+)\s+(\d+)K\s+(\d+)K",
                memory,
                re.M,
            )
            if row is None:
                raise RuntimeError("No default malloc zone")
            return rss, row[2], row[3], row[1]
        finally:
            proc.terminate()


if __name__ == "__main__":
    variants = [("base", True, True), ("defer", False, True),
                ("borrow", True, False), ("both", False, False)]
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(["trial", "build", "rss_kib", "live_kib", "fragmented_kib", "blocks"])
    for trial in range(8):
        for name, eager, owned in variants:
            writer.writerow([trial, name, *sample(sys.argv[1], eager, owned)])
            sys.stdout.flush()
        variants = variants[1:] + variants[:1]
