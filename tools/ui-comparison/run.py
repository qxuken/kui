"""macOS only. Run from a graphical session with the display awake."""
import ctypes as c
import json
import os
from pathlib import Path
import select
import subprocess
import sys
import tempfile
import time

from quiet import cpu_ticks, guarded

root = Path(__file__).resolve().parent
apps = ["gpui", "iced", "egui", "kui", "electron"]
lib = c.CDLL("/usr/lib/libproc.dylib")
scale = (c.c_uint32 * 2)()
if lib.mach_timebase_info(c.byref(scale)) != 0:
    raise RuntimeError("Cannot obtain the host timebase")
ms = scale[0] / scale[1] / 1e6


def verify_gpui(binary=None):
    result = subprocess.run([binary or "gpui/target/release/probe-gpui", "--check-text"],
                            cwd=root, check=True, capture_output=True, timeout=8)
    if b"verified GPUI glyphs" not in result.stdout:
        raise RuntimeError("Rebuild GPUI with its macOS font-kit backend and glyph check")


def sample(pid):
    # macOS sys/resource.h rusage_info_v4, including the 16-byte UUID.
    info = (c.c_uint64 * 37)()
    if lib.proc_pid_rusage(pid, 4, c.byref(info)):
        raise RuntimeError(f"Cannot sample process {pid}")
    children = (c.c_int * 128)()
    size = lib.proc_listchildpids(pid, children, c.sizeof(children))
    if size < 0 or size >= len(children):
        raise RuntimeError("Cannot enumerate children")
    processes = {pid: ((info[2] + info[3]) * ms, info[9] / 2**20, info[8] / 2**20,
                       info[31], info[3] * ms, info[30] / 2**20)}
    for child in children[:size]:
        processes.update(sample(child))
    return processes


def run(name, scene, profile, duration, binary=None, snapshot=None):
    return guarded(f"{name}/{scene}/{duration}", lambda monitor: _run(
        name, scene, profile, duration, binary, snapshot, monitor))


def _run(name, scene, profile, duration, binary, snapshot, monitor):
    cmd = [binary or f"{name}/target/release/probe-{name}"]
    if name == "electron":
        cmd = ["electron/node_modules/electron/dist/Electron.app/Contents/MacOS/Electron", "electron"]
    start = time.monotonic()
    p = subprocess.Popen(cmd, stdout=subprocess.PIPE, bufsize=0, cwd=root,
                         env=dict(os.environ, SCENE=scene, PROBE_PROFILE=profile))
    try:
        def read_until(deadline):
            while (left := deadline - time.monotonic()) > 0 and select.select([p.stdout], [], [], left)[0]:
                line = p.stdout.readline()
                if not line:
                    raise RuntimeError(f"{name} exited unexpectedly")
                if line.startswith(b"sample "):
                    yield int(line.split()[1])
        first = next(read_until(start + 10))
        now = time.monotonic()
        startup = (now - start) * 1000
        warm = list(read_until(now + 0.6))
        if monitor:
            initial = cpu_ticks()
        before = sample(p.pid)
        t0 = time.monotonic()
        frames = list(read_until(t0 + duration))
        after = sample(p.pid)
        span = time.monotonic() - t0
        if monitor:
            final = cpu_ticks()
        if before.keys() != after.keys():
            raise RuntimeError("Process tree changed during measurement")
        cpu = sum(stats[0] - before[k][0] for k, stats in after.items())
        if monitor:
            monitor.finish_interval(initial, final, cpu, span)
        if scene != "idle" and len(frames) < 3:
            raise RuntimeError(f"Missing updates in {name} {scene}")
        steps = [b - a for a, b in zip(frames, frames[1:])]
        if snapshot:
            snapshot(p.pid)  # All timers and counters have already stopped.
        return dict(name=name, scene=scene, startup_ms=round(startup, 2),
                    first_gap_ms=(warm[0] - first) / 1000 if warm else None,
                    processes=len(after), cpu_ms=round(cpu, 3), seconds=round(span, 5),
                    instructions=sum(s[3] - before[k][3] for k, s in after.items()),
                    system_ms=round(sum(s[4] - before[k][4] for k, s in after.items()), 3),
                    peak_mib=round(after[p.pid][5], 2) if len(after) == 1 else None,
                    footprint_mib=round(sum(s[1] for s in after.values()), 2),
                    rss_mib=round(sum(s[2] for s in after.values()), 2),
                    updates=len(frames), intervals_us=steps)
    finally:
        p.terminate()
        try:
            p.wait(timeout=3)
        except subprocess.TimeoutExpired:
            p.kill()
            p.wait()


if __name__ == "__main__":
    verify_gpui()
    with tempfile.TemporaryDirectory() as profile:
        for trial in range(int(sys.argv[1]) if len(sys.argv)>1 else 3):
            for offset, scene in enumerate(["idle", "text", "grid"]):
                k = (trial + offset) % len(apps)
                for app in apps[k:] + apps[:k]:
                    result = run(app, scene, profile, 1.5)
                    print(json.dumps(dict(trial=trial, **result)), flush=True)
