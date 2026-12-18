"""Pool callback intervals within a workload. The threshold assumes 120 Hz."""
import csv
import json
import math
import sys
from collections import defaultdict

groups = defaultdict(list)
for line in sys.stdin:
    row = json.loads(line)
    if row['scene'] != 'idle':
        groups[row['scene'], row['name']].extend(row['intervals_us'])

writer = csv.writer(sys.stdout, lineterminator='\n')
writer.writerow(['scene', 'build', 'intervals', 'p95_ms', 'p99_ms', 'max_ms',
                 'over_12.5_ms', 'over_12.5_ms_pct'])
for (scene, name), steps in sorted(groups.items()):
    steps.sort()
    n = len(steps)
    late = sum(v > 12500 for v in steps)
    writer.writerow([scene, name, n, steps[math.ceil(.95*n)-1] / 1000,
                     steps[math.ceil(.99*n)-1] / 1000, steps[-1] / 1000,
                     late, round(100*late/n, 3)])
