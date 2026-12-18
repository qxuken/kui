"""Sample a desktop probe and classify its largest allocations."""
import argparse
import csv
import os
import re
import select
import subprocess
import sys
import time
from run import sample, verify_gpui
from quiet import guarded

categories = ['Owned physical footprint (unmapped) (graphics)', 'IOAccelerator (graphics)',
              'IOSurface', 'Malloc Small']


def dirty_mib(pid):
    # `footprint` in bytes mode reports dirty, clean and reclaimable separately.
    output = subprocess.check_output(['footprint', '-p', str(pid), '-f', 'bytes'], text=True)
    dirty = {}
    for line in output.splitlines():
        match = re.match(r'^\s*(\d+) B\s+\d+ B\s+\d+ B\s+\d+\s+(.+?)\s*$', line)
        if match:
            dirty[match[2]] = int(match[1])
    # macOS may omit a graphics category after an idle application's
    # transient resources have been reclaimed. Leave it unreported.
    return [round(dirty[key] / 2**20, 3) if key in dirty else '' for key in categories]


def heap_sizes(pid, name, writer):
    # --showSizes splits each class into exact allocation sizes. Record counts
    # and bytes only, never addresses or the contents of the process.
    output = subprocess.check_output(['heap', '-q', '--showSizes', str(pid)],
                                     text=True, timeout=20)
    total = re.search(r'All zones: (\d+) nodes \((\d+) bytes\)', output)
    buckets = {}
    for line in output.splitlines():
        match = re.match(r'^\s*(\d+)\s+(\d+)\s+[0-9.]+\s+(.+?)\s*$', line)
        if not match:
            continue
        count, size = int(match[1]), int(match[2])
        if not count or size % count:
            raise ValueError(f'Unexpected heap size in {line!r}')
        key = size // count
        bucket = buckets.setdefault(key, [0, 0])
        bucket[0] += count
        if match[3] == 'non-object':
            bucket[1] += count
    if (not total or sum(v[0] for v in buckets.values()) != int(total[1])
            or sum(k*v[0] for k, v in buckets.items()) != int(total[2])):
        raise RuntimeError('Unrecognized heap output or incomplete size histogram')
    for size, counts in sorted(buckets.items()):
        writer([name, size, *counts])


def measure(name, path, writer, scene='text', histogram=None):
    with subprocess.Popen([path], stdout=subprocess.PIPE, env=dict(os.environ, SCENE=scene),
                          bufsize=0) as proc:
        try:
            def next_view(timeout=None):
                if not select.select([proc.stdout], [], [], 10 if timeout is None else timeout)[0]:
                    if timeout is not None:
                        return False
                    raise RuntimeError(f'{name} stalled')
                if not proc.stdout.readline().startswith(b'sample '):
                    raise RuntimeError(f'{name} did not emit a view marker')
                return True
            next_view()
            start, count = time.monotonic(), 1
            for target in [0, .05, .1, .2, .4, .8, 1.3, 2.1, 3.5, 5, 8, 12]:
                while (remaining := start + target - time.monotonic()) > 0:
                    if not next_view(remaining if scene == 'idle' else None):
                        break
                    count += 1
                stats = sample(proc.pid)[proc.pid]
                elapsed = round(time.monotonic() - start, 4)
                breakdown = dirty_mib(proc.pid) if target in (.2, 2.1, 12) else [''] * len(categories)
                writer([name, target, elapsed, count, *(round(stats[i], 3) for i in (1, 2, 5)),
                                 *breakdown])
            if histogram is not None:
                heap_sizes(proc.pid, name, histogram)
        finally:
            proc.terminate()


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('binaries', nargs=3, metavar='BINARY')
    parser.add_argument('--scene', default='text',
                        choices=['text', 'idle', 'monitor', 'repeat', 'scripts', 'queue', 'grid'])
    parser.add_argument('--heap-out', type=argparse.FileType('w'),
                        help='CSV of live allocation sizes after the last sample, using macOS heap')
    args = parser.parse_args()
    verify_gpui(args.binaries[2])
    writer = csv.writer(sys.stdout, lineterminator='\n')
    writer.writerow(['build', 'target_s', 'elapsed_s', 'views', 'footprint_mib', 'rss_mib',
                     'peak_mib', 'unmapped_graphics_mib', 'ioaccelerator_mib', 'iosurface_mib',
                     'malloc_small_mib'])
    histogram = None
    if args.heap_out:
        histogram = csv.writer(args.heap_out, lineterminator='\n')
        histogram.writerow(['build', 'bytes_per_allocation', 'count', 'non_object_count'])
    for name, path in zip(('before', 'after', 'gpui'), args.binaries, strict=True):
        # Buffer a launch so an overlap retry cannot duplicate any rows.
        def capture(_monitor):
            readings, sizes = [], []
            measure(name, path, readings.append, args.scene, sizes.append if histogram else None)
            return readings, sizes

        rows, bins = guarded(f"memory/{name}/{args.scene}", capture)
        writer.writerows(rows)
        if histogram:
            histogram.writerows(bins)
