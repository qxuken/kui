"""Summarize per-run statistics without giving faster runs extra weight."""
import json
import math
from statistics import median
import sys

groups = {}
profile = '--profile' in sys.argv
for line in sys.stdin:
    row = json.loads(line)
    steps = sorted(row['intervals_us'])
    n = row['updates']
    cpu = row['cpu_ms']
    duration = row['seconds']
    assert len(steps) == max(0, n - 1)
    assert row['processes'] >= (3 if row['name'] == 'electron' else 1)
    metrics = [
        row['startup_ms'], row['footprint_mib'], row['rss_mib'],
        cpu/duration/10, n/duration, cpu/n if n else 0,
        median(steps)/1000 if steps else 0,
        steps[math.ceil(.95*len(steps))-1]/1000 if steps else 0,
        sum(t > 12500 for t in steps)*100/len(steps) if steps else 0
    ]
    if profile:
        metrics.extend([row['peak_mib'], row['system_ms']/n if n else 0,
                        row['instructions']/n/1e6 if n else 0])
    groups.setdefault((row['scene'], row['name']), []).append(metrics)

header = 'Scene,App,Runs,First view ms,Footprint MiB,RSS MiB,CPU %,Updates/s,CPU ms/update,p50 ms,p95 ms,Intervals >12.5 ms %'
if profile:
    header += ',Peak MiB,Kernel ms/update,Million instructions/update'
print(header + ',First view min,First view max')
for (scene, app), values in sorted(groups.items()):
    cols = list(zip(*values))
    print(scene,app,len(values),*[round(median(c), 3 if profile else 2) if None not in c else "" for c in cols],
          min(cols[0]),max(cols[0]),sep=',')
