"""Time independent Cargo release builds with a warm registry. Run after fetching."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time

os.chdir(Path(__file__).parent)
for name in ("gpui", "iced", "egui", "kui"):
    with tempfile.TemporaryDirectory() as tmp:
        cmd = ["cargo", "build", "--release", "--offline", "--locked", "--target-dir", tmp]
        times = []
        for trial in range(4):
            if trial:
                Path(name, "src/main.rs").touch()
            start = time.monotonic()
            subprocess.run(cmd, cwd=name, check=True)
            times.append(round(time.monotonic() - start, 3))
        binary = Path(tmp, "release", "probe-" + name)
        print(json.dumps(dict(name=name, clean=times[0], relink=times[1:],
                              bytes=binary.stat().st_size)), flush=True)
