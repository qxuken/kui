"""Validate macOS animation and delayed redraw handling on desktop probes."""
from pathlib import Path
import json
import math
import os
import statistics
import subprocess
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from wake import measure


def smoke(probe, settings, scene='repeat'):
    env = dict(os.environ, SCENE=scene, KUI_SMOKE_FRAMES='270', **settings)
    result = subprocess.run([probe], env=env, timeout=30, capture_output=True)
    recovered = result.stderr.count(b'kui: device reopened')
    if result.returncode or recovered != int('KUI_LOSE_DEVICE' in env):
        raise RuntimeError(f'{scene} {settings} exit {result.returncode}, {recovered} recoveries\n'
                           + result.stderr.decode(errors='replace'))
    lines = result.stdout.splitlines()
    views = sum(line.startswith(b'sample ') for line in lines)
    phases = json.loads(next(line[7:] for line in lines if line.startswith(b'phases ')))
    if len(phases) != 120 or views < 270:
        raise RuntimeError(f'Unexpected phase count {len(phases)} or view count {views}')
    if any(len(row) != 5 or not all(math.isfinite(v) and v >= 0 for v in row) for row in phases):
        raise RuntimeError(f'Bad frame timings in {scene} {settings}')
    print('SMOKE', scene, settings, views, len(phases), statistics.median(r[-1] for r in phases), flush=True)


if __name__ == '__main__':
    folder = Path(sys.argv[1]).resolve()
    # Recreate the original candidate's pacing policy for the stress run.
    os.environ["KUI_OVERLAP_FRAME"] = "1"
    for options in ({}, {'KUI_NATIVE_METAL': '0'}, {'KUI_OVERLAP_FRAME': '0'}, {'KUI_ACQUIRE_THREAD': '0'}):
        smoke(folder / 'stats', options)
    for app in ('wake', 'delayed'):
        times = measure(folder / app)
        print('WAKE', app, len(times), statistics.median(t[0] for t in times), max(t[0] for t in times), flush=True)
