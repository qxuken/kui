"""Inspect only the idle comparison probes on macOS. Output aggregate counts."""
import argparse
import csv
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]


def parse(memory, footprint, rss, views):
    page = int(re.search(r"VM page size:\s+(\d+) bytes", memory)[1])
    # The executable starts at the process load address. dyld's shared cache
    # also has __TEXT mappings, but their global residency is not app RSS.
    load = re.search(r"Load Address:\s+0x(\w+)", memory)[1]
    text = re.search(r"^__TEXT\s+" + load + r"-\w+\s+\[\s*(\d+)\s+(\d+)", memory, re.M)
    zone = re.search(
        r"^DefaultMallocZone_\w+\s+\d+\s+\d+\s+\d+\s+\d+\s+(\d+)\s+(\d+)K\s+(\d+)K",
        memory, re.M,
    )
    categories = {}
    for row in footprint.splitlines():
        record = re.match(r"\s*(\d+) B\s+(\d+) B\s+\d+ B\s+\d+\s+(.+?)\s*$", row)
        if record:
            categories[record[3]] = (int(record[1]), int(record[2]))

    def kib(value):
        return round(value/1024, 3)

    return {
        "views": views, "rss_kib": rss, "footprint_kib": kib(categories["TOTAL"][0]),
        "page_bytes": page, "app_text_pages": int(text[1]), "app_text_resident_pages": int(text[2]),
        "app_text_resident_kib": kib(page * int(text[2])),
        "clean_text_kib": kib(categories["__TEXT"][1]),
        "mapped_files_clean_kib": kib(categories["mapped file"][1]),
        "malloc_small_dirty_kib": kib(categories["Malloc Small"][0]),
        "default_live_count": int(zone[1]), "default_live_kib": int(zone[2]),
        "default_fragmented_kib": int(zone[3]),
        "stack_dirty_kib": kib(categories["Stack"][0]),
        "ioaccelerator_dirty_kib": kib(categories["IOAccelerator (graphics)"][0]),
        "iosurface_dirty_kib": kib(categories["IOSurface"][0]),
    }


def sample(binary, eager=False):
    env = dict(os.environ, SCENE='idle')
    if eager:
        env['WGPU_VALIDATION_INDIRECT_CALL'] = '1'
    with tempfile.TemporaryFile() as log:
        with subprocess.Popen([binary], env=env, stdout=log) as proc:
            try:
                time.sleep(3)
                if proc.poll() is not None:
                    raise RuntimeError(f"{binary} exited before idle sample")
                pid = str(proc.pid)
                rss = int(subprocess.check_output(["ps", "-p", pid, "-o", "rss="]))
                memory = subprocess.check_output(["vmmap", "-wide", "-pages", pid], text=True)
                footprint = subprocess.check_output(["footprint", "-p", pid, "-f", "bytes"], text=True)
            finally:
                proc.terminate()
        log.seek(0)
        views = sum(line.startswith(b"sample ") for line in log)
        if not views:
            raise RuntimeError(f"{binary} never rendered")
        return parse(memory, footprint, rss, views)


if __name__ == "__main__":
    sys.path.insert(0, str(ROOT))
    from quiet import guarded

    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("kui", "gpui"):
        parser.add_argument("--" + name, type=Path, default=ROOT/name/"target"/"release"/("probe-" + name))
    parser.add_argument("--before", type=Path)
    parser.add_argument("--eager", action="store_true", help="Also test Kui with eager indirect validation")
    parser.add_argument("--rounds", type=int, default=3)
    args = parser.parse_args()
    apps = [("kui", args.kui), ("gpui", args.gpui)]
    if args.before:
        apps.insert(0, ("before", args.before))
    if args.eager:
        if "WGPU_VALIDATION_INDIRECT_CALL" in os.environ:
            parser.error("Unset WGPU_VALIDATION_INDIRECT_CALL in the parent environment")
        apps.append(("eager", args.kui))
    output = None
    for trial in range(args.rounds):
        for app, binary in apps:
            row = {"trial": trial, "app": app, **guarded(f"rss/{app}", lambda _: sample(binary, app == "eager"))}
            if output is None:
                output = csv.DictWriter(sys.stdout, fieldnames=row, lineterminator="\n")
                output.writeheader()
            output.writerow(row)
            sys.stdout.flush()
        apps = apps[1:] + apps[:1]
