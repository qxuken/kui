"""Alternate ten fresh sessions per build, without a window or GPU."""
import csv
import subprocess
import sys

before, after = sys.argv[1:]
programs = [('before', before), ('kui', after)]
writer = csv.writer(sys.stdout, lineterminator='\n')
writer.writerow(['trial', 'build', 'live', 'live_up_to_64', 'requested_bytes',
                 'allocation_requests', 'families', 'changed_on_reload'])
expected = None
for trial in range(10):
    for build, exe in programs:
        values = list(map(int, subprocess.check_output([exe], text=True, timeout=15).split(',')))
        if expected is None:
            expected = values[4]
        if values[4:] != [expected, 0]:
            raise RuntimeError(f'Font inventory changed in {build} trial {trial}')
        writer.writerow([trial, build, *values])
    programs.reverse()
