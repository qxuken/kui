"""Run secondary tests in a separate batch after the main results."""
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
from run import run

with tempfile.TemporaryDirectory() as tmp:
    variants = [("gpui", "grid", "paint"), ("egui", "grid", "paint"),
                ("kui", "text", "small-cache"), ("electron", "canvas", "canvas")]
    for app, scene, feature in variants:
        if app == "electron":
            continue
        cmd = ["cargo", "build", "--locked", "--offline", "--release"]
        subprocess.run(cmd + ["--features", feature], cwd=app, check=True)
        shutil.copy2(f"{app}/target/release/probe-{app}", Path(tmp, app))
        subprocess.run(cmd, cwd=app, check=True)
    with tempfile.TemporaryDirectory() as profile:
        for trial in range(3):
            for app, scene, feature in variants:
                binary = None if app == "electron" else str(Path(tmp, app))
                result = run(app, scene, profile, 1.5, binary)
                result["scene"] = feature
                print(json.dumps(dict(trial=trial, **result)), flush=True)
            variants = variants[1:] + variants[:1]
