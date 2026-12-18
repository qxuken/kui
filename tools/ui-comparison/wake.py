"""Alternate two release builds. Each process acknowledges 50 worker wakes."""
import csv
import json
import select
import subprocess
import sys
import time

from quiet import guarded


def measure(path):
    with subprocess.Popen([path], stdout=subprocess.PIPE, bufsize=0) as proc:
        try:
            deadline = time.monotonic() + 12
            while (t := deadline - time.monotonic()) > 0 and select.select([proc.stdout], [], [], t)[0]:
                line = proc.stdout.readline()
                if not line:
                    break
                if line.startswith(b'wake '):
                    rows = json.loads(line[5:])
                    if len(rows) == 50:
                        return rows
                    break
            raise RuntimeError(f'Incomplete worker wake test for {path}')
        finally:
            proc.terminate()


if __name__ == '__main__':
    writer = csv.writer(sys.stdout, lineterminator='\n')
    writer.writerow(['trial', 'build', 'wake', 'worker_to_view_us', 'event_to_view_us'])
    programs = [('before', sys.argv[1]), ('kui', sys.argv[2])]
    for trial in range(4):
        for name, path in programs:
            for i, (worker, event) in enumerate(guarded(f"wake/{name}", lambda _: measure(path))):
                writer.writerow([trial, name, i, worker, event])
        programs.reverse()
