"""Compare two builds, or one build with and without frame overlap."""
from functools import partial
import json
from pathlib import Path
import os
import sys
import tempfile

from quiet import guarded
from run import _run


def pair(order, scene, profile, duration, trial, monitor):
    readings, loads = [], []
    for name, binary in order:
        if name in ("on", "off"):
            os.environ["KUI_OVERLAP_FRAME"] = "1" if name == "on" else "0"
        row = _run(name, scene, profile, duration, binary, None, monitor)
        readings.append(dict(trial=trial, **row))
        loads.append(monitor.measured)
    # One acceptance decision for both launches. Preserve each window's load
    # on its own record and report the busier background in the audit.
    for row, (total, bg) in zip(readings, loads):
        row.update(busy_pct=round(total, 2), background_pct=round(bg, 2))
    monitor.measured = max(loads, key=lambda x: x[1])
    return readings


if __name__ == "__main__":
    if not os.getenv("KUI_QUIET_LOG"):
        sys.exit("Set KUI_QUIET_LOG to the audit file")
    if sys.argv[1:] == ["--overlap"]:
        binary = (Path(__file__).parent / "kui/target/release/probe-kui").resolve(strict=True)
        order = [("on", binary), ("off", binary)]
        label, trials, scenes = "overlap", 10, ["text", "repeat"]
    else:
        before, after = (Path(p).resolve(strict=True) for p in sys.argv[1:])
        order = [("before", before), ("after", after)]
        label, trials, scenes = "pair", 6, ["text", "repeat", "monitor", "grid", "queue", "scripts"]
    with tempfile.TemporaryDirectory() as profile:
        for trial in range(-1, trials):
            duration = .3 if trial < 0 else 3
            for scene in (["text"] if trial < 0 else scenes):
                run_pair = partial(pair, order, scene, profile, duration, trial)
                rows = guarded(f"{label}/{scene}/{duration}", run_pair, limit=15)
                if trial >= 0:
                    for row in rows:
                        print(json.dumps(row), flush=True)
            order.reverse()
