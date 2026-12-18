"""Run the two release labels examples in alternating order and check outputs."""
import csv
import subprocess
import sys

from quiet import guarded

writer = csv.writer(sys.stdout, lineterminator="\n")
writer.writerow(["trial", "build", "scene", "p50_us", "p95_us", "cache_kib", "atlas", "fingerprint"])
programs = [("before", sys.argv[1]), ("after", sys.argv[2])]
fingerprints = {}
for trial in range(10):
    for build, binary in programs:
        rows = guarded(f"labels/{build}", lambda _: subprocess.check_output([binary], text=True).splitlines())
        if len(rows) != 4:
            raise RuntimeError(f"Unexpected output from {binary}")
        for row in rows:
            scene, *fields = row.split()
            metrics = dict(field.split("=", 1) for field in fields)
            key = metrics["fingerprint"]
            if key != fingerprints.setdefault(scene, key):
                raise RuntimeError(f"Glyph mismatch in {scene} on {build} run {trial}")
            writer.writerow([trial, build, scene, metrics["p50_us"], metrics["p95_us"],
                             metrics["cache_kib"], metrics["atlas"], key])
    programs.reverse()
