"""Measure acknowledged saves, process death and offline compaction, on disposable files."""
import json
import os
from pathlib import Path
from random import Random
from statistics import median
import struct
import subprocess
import sys
from tempfile import TemporaryDirectory
from time import perf_counter_ns

sys.dont_write_bytecode = True
from observations import build, ENGINES, ROOT


def transact(proc, value=b""):
    proc.stdin.write(struct.pack("<I", len(value)) + value)
    proc.stdin.flush()
    size, = struct.unpack("<I", proc.stdout.read(4))
    data = proc.stdout.read(size)
    assert len(data) == size
    return data


def trial(binary, engine, records):
    with TemporaryDirectory() as tmp:
        file = Path(tmp) / "snapshot"
        cmd = [binary, engine, file]
        def start():
            return subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE)

        def size():
            return sum(p.stat().st_size for p in file.parent.iterdir())

        def reopen():
            t = perf_counter_ns()
            with start() as proc:
                assert transact(proc) == records[-1]
                elapsed = (perf_counter_ns() - t) // 1000
            assert proc.returncode == 0
            return elapsed

        times = []
        with start() as proc:
            assert transact(proc) == b""
            for value in records:
                t = perf_counter_ns()
                assert transact(proc, value) == b""
                times.append((perf_counter_ns() - t) // 1000)
            proc.kill()
        assert proc.returncode < 0
        crashed = size()
        restart = reopen()
        closed = size()
        t = perf_counter_ns()
        subprocess.run(cmd + ["compact"], check=True)
        compact_us = (perf_counter_ns() - t) // 1000
        compact = size()
        reopen()
        return dict(restart_us=restart, crash_bytes=crashed, closed_bytes=closed,
                    compact_bytes=compact, compact_us=compact_us), times


if __name__ == "__main__":
    binary = build(True)
    if "--incremental" in sys.argv:
        result = subprocess.run(["cargo", "test", "--release", "--locked", "-p", "kui-cli",
                                "--features", "surface-wasm", "--bin", "kui",
                                "checkpoint_storage_probe", "--", "--ignored", "--nocapture"],
                                cwd=ROOT, env=dict(os.environ, KUI_STORE_HELPER=str(binary)),
                                stdout=subprocess.PIPE, text=True, check=True)
        rows = [line for line in result.stdout.splitlines() if line.startswith("{")]
        assert len(rows) == 24, result.stdout
        print("\n".join(rows))
        sys.exit()
    rng = Random(103)
    for draft in (0, 2048, 59000):
        records = []
        for i in range(100):
            point = struct.pack("<Q16s", i + 1, rng.randbytes(16))
            draft_op = (str(i).encode().ljust(draft, b"x") + rng.randbytes(32)
                        + struct.pack("<Q", i)) if draft else b""
            records.append(point + draft_op)
        runs = {name: [] for name in ENGINES}
        for n in range(3):
            for name in ENGINES[n:] + ENGINES[:n]:
                runs[name].append(trial(binary, name, records))
        for engine, data in runs.items():
            times = sorted(t for _, samples in data for t in samples)
            summary = {k: median(r[k] for r, _ in data) for k in data[0][0]}
            print(json.dumps(dict(engine=engine, record_bytes=len(records[0]), runs=len(data),
                                  saves=len(times), p50_us=median(times), p95_us=times[len(times)*95//100],
                                  recovered=True, **summary)), flush=True)
