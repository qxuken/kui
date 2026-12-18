"""Compare the two headless release probes at the same animation frames."""
import csv
import os
import subprocess
import sys

writer = csv.writer(sys.stdout, lineterminator="\n")
writer.writerow(["scene", "build", "frame", "fingerprint", "atlas_side", "cache_bytes"])
for scene in ["monitor", "queue", "scripts", "text", "repeat"]:
    expected = {}
    for name, binary in zip(["before", "after"], sys.argv[1:], strict=True):
        output = subprocess.check_output([binary], env=dict(os.environ, SCENE=scene),
                                         text=True, timeout=45)
        frames = []
        for line in output.splitlines():
            if not line.startswith("check "):
                continue
            _, n, fingerprint, atlas, cache = line.split()
            writer.writerow([scene, name, n, fingerprint, atlas, cache])
            if expected.setdefault(n, fingerprint) != fingerprint:
                raise RuntimeError(f"Output changed in {scene} by frame {n}")
            frames.append(int(n))
        if frames != [1, 240, 720, 1440]:
            raise RuntimeError(f"Missing output in {scene} on {name}")
