"""Optional macOS load guard. KUI_QUIET_LOG names an append-only audit CSV."""
import csv
import ctypes as c
import os
from pathlib import Path
import threading
import time

COMPILERS = {b"rustc", b"rustdoc", b"clippy-driver", b"cargo-nextest",
             b"clang", b"clang++", b"ld", b"rust-lld", b"ld64.lld", b"swift-frontend"}
lib = c.CDLL(None)


def cpu_ticks():
    # HOST_CPU_LOAD_INFO returns user, system, idle and nice ticks.
    values = (c.c_uint32 * 4)()
    length = c.c_uint32(4)
    if lib.host_statistics(lib.mach_host_self(), 3, values, c.byref(length)) or length.value != 4:
        raise RuntimeError("No host CPU load counters")
    return tuple(values)


def busy_percent(start, end):
    ticks = [(b - a) % (1 << 32) for a, b in zip(start, end)]
    # A cached host sample has no evidence of idle time. Retry it.
    if not sum(ticks):
        return 100.0
    return 100 * (1 - ticks[2] / sum(ticks))


def compilers():
    pids = (c.c_int * 65536)()
    n = lib.proc_listallpids(pids, c.sizeof(pids))
    if not 0 < n < len(pids):
        raise RuntimeError("Incomplete process inventory")
    name = c.create_string_buffer(1024)
    return sum(lib.proc_name(pid, name, len(name)) > 0 and name.value in COMPILERS
               for pid in pids[:n])


def wait_for_idle(limit=20):
    start = time.monotonic()
    while True:
        workers = compilers()
        before = cpu_ticks()
        time.sleep(.5)
        busy = busy_percent(before, cpu_ticks())
        if not workers and busy <= limit and not compilers():
            return busy, time.monotonic() - start


class Monitor:
    def __init__(self):
        self.stop = threading.Event()
        self.samples = []
        self.error = None
        self.measured = None

    def watch(self):
        try:
            while not self.stop.wait(.5):
                self.samples.append(compilers())
        except Exception as exc:
            self.error = exc

    def finish_interval(self, start, end, cpu_ms, seconds):
        # Remove the measured process tree's contribution so a more CPU
        # intensive framework isn't penalized by the background load gate.
        total = busy_percent(start, end)
        own = cpu_ms / (10 * seconds * os.cpu_count())
        self.measured = (total, max(0, total - own))


def guarded(label, action, *, limit=20):
    """Run action(monitor). Keep all attempts in the audit, only quiet ones in results."""
    output = os.getenv("KUI_QUIET_LOG")
    if not output:
        return action(None)
    if os.getenv("KUI_STRICT_LOAD") == "1":
        limit = 15
    while True:
        prior, waited = wait_for_idle(limit)
        monitor = Monitor()
        thread = threading.Thread(target=monitor.watch)
        thread.start()
        start = cpu_ticks()
        try:
            result = action(monitor)
        finally:
            end = cpu_ticks()
            monitor.stop.set()
            thread.join()
        if monitor.error:
            raise monitor.error
        monitor.samples.append(compilers())
        if monitor.measured is not None:
            total, background = monitor.measured
            ok = background <= limit
        else:
            # Diagnostics also include their own CPU and process launch.
            total, background = busy_percent(start, end), None
            ok = total <= 30
        ok = ok and not any(monitor.samples)
        with Path(output).open("a", newline="") as audit:
            writer = csv.writer(audit, lineterminator="\n")
            if audit.tell() == 0:
                writer.writerow(["probe", "wait_s", "pre_busy_pct", "busy_pct",
                                 "background_pct", "samples", "max_compilers", "accepted"])
            writer.writerow([label, round(waited, 2), round(prior, 2), round(total, 2),
                             "" if background is None else round(background, 2),
                             len(monitor.samples), max(monitor.samples), int(ok)])
        if ok:
            return result
