"""Estimate code occupying validated executable pages on macOS. Diagnostic copies only."""
from collections import Counter
from pathlib import Path
import argparse
import csv
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time


def image(exe):
    text = subprocess.check_output(['otool', '-l', exe], text=True)
    addr, size = re.search(r'segname __TEXT\s+vmaddr (0x\w+)\s+vmsize (0x\w+)', text).groups()
    start = int(addr, 16)
    data = {}
    sections = re.findall(r'sectname (\w+)\s+segname __TEXT\s+addr (0x\w+)\s+size (0x\w+)', text)
    for section_name, address, length in sections:
        data[section_name] = (int(address, 16) - start, int(length, 16))
    return start, int(size, 16), data


def symbols(exe, start):
    listing = subprocess.check_output(['nm', '-nC', exe], text=True, errors='replace')
    for line in listing.splitlines():
        match = re.fullmatch(r'([0-9a-f]+) [Tt] (.*)', line)
        if match:
            yield int(match[1], 16) - start, match[2]


groups = {
    'naga': ('naga', 'naga_types', 'wgpu_naga_bridge'),
    'wgpu': ('wgpu', 'wgpu_core', 'wgpu_hal', 'wgpu_types', 'kui_wgpu'),
    'kui-core': ('kui_core', 'kui_value', 'kui_access'),
    'kui-native': ('kui_native', 'probe_kui', 'kui_trace', 'kui_channel'),
    'gpui': ('gpui', 'gpui_platform', 'gpui_platform_macos', 'gpui_platform_apple', 'probe_gpui'),
    'text': ('swash', 'skrifa', 'harfrust', 'read_fonts', 'fontdb', 'ttf_parser', 'font_kit', 'font_types'),
    'window': ('winit', 'objc2', 'objc2_app_kit', 'objc2_foundation'),
}
lookup = {name: group for group, names in groups.items() for name in names}


def identify(name):
    # The first recognized namespace gets the symbol, including monomorphized helpers.
    for item in re.findall(r'\b(\w+)::', name):
        if item in lookup:
            return lookup[item]
    return 'other code'


def count(exe, page, flags):
    address, size, sections = image(exe)
    assert size == len(flags) * page
    allbytes = Counter()
    marked = Counter()

    def add(group, start, end):
        allbytes[group] += end - start
        for i in range(start // page, (end + page - 1) // page):
            if flags[i] == '1':
                marked[group] += min(end, (i + 1) * page) - max(start, i * page)

    a, n = sections['__text']
    points = [(x, identify(y)) for x, y in symbols(exe, address) if a <= x < a + n]
    points = [(a, 'other code'), *points, (a + n, 'end')]
    for (pos, label), (end, _) in zip(points, points[1:]):
        add(label, pos, end)
    add('data or metadata', 0, a)
    add('data or metadata', a + n, size)
    assert sum(marked.values()) == flags.count('1') * page
    return allbytes, marked


def capture(exe, mode):
    env = dict(os.environ, SCENE='idle')
    if mode == 'eager':
        env['WGPU_VALIDATION_INDIRECT_CALL'] = '1'
    with tempfile.TemporaryDirectory() as temp:
        # Use distinct backing files. Reusing an inode can preserve earlier validation marks.
        fresh = Path(temp) / exe.name
        with fresh.open('wb') as output, exe.open('rb') as src:
            shutil.copyfileobj(src, output)
        fresh.chmod(0o755)
        with tempfile.TemporaryFile() as errors:
            with subprocess.Popen([fresh], env=env, stderr=errors, stdout=subprocess.DEVNULL) as proc:
                try:
                    time.sleep(3.5)
                    vm = subprocess.check_output(['vmmap', '-wide', '-pages', str(proc.pid)], text=True)
                finally:
                    proc.terminate()
            errors.seek(0)
            out = errors.read().decode()
        p = re.search(r'^status 0 pages (\d+) size (\d+)\n([01]+)$', out, re.M)
        if p is None:
            raise RuntimeError('Missing executable page marks')
        load = re.search(r"Load Address:\s+0x(\w+)", vm)[1]
        text = re.search(r"^__TEXT\s+" + load + r"-\w+\s+\[\s*(\d+)\s+(\d+)", vm, re.M)
        return int(p[2]), p[3], int(text[2])


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('kui', type=Path)
    parser.add_argument('gpui', type=Path)
    args = parser.parse_args()
    if 'WGPU_VALIDATION_INDIRECT_CALL' in os.environ:
        parser.error("Unset WGPU_VALIDATION_INDIRECT_CALL in the parent environment")
    writer = csv.writer(sys.stdout, lineterminator='\n')
    writer.writerow(['mode', 'pages', 'vmmap_resident', 'validated', 'symbol_group', 'linked_kib', 'validated_kib'])
    for mode, path in [('kui', args.kui), ('eager', args.kui), ('gpui', args.gpui)]:
        page, flags, resident = capture(path, mode)
        linked, validated = count(path, page, flags)
        for group in sorted(linked):
            writer.writerow([mode, len(flags), resident, flags.count('1'), group,
                             round(linked[group] / 1024, 1), round(validated[group] / 1024, 1)])
        sys.stdout.flush()
