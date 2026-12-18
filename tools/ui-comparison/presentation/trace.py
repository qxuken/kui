"""Inject an identical presented-time probe into disposable source copies, or run them."""
import argparse
import csv
import math
import os
from pathlib import Path
import statistics
import subprocess
import sys
import tempfile
import time

# The clock and MTLDrawable.presentedTime share the Core Animation time base.
# Take the timestamp immediately before the app's presentation/commit path.
OBSERVER = """
        {
            use objc2_metal::MTLDrawable;
            unsafe extern "C" { fn CACurrentMediaTime() -> f64; }
            let sent = unsafe { CACurrentMediaTime() };
            let handler = block2::RcBlock::new(move |d: std::ptr::NonNull<objc2::runtime::ProtocolObject<dyn MTLDrawable>>| {
                // Metal supplies a valid drawable during this callback.
                let shown: f64 = unsafe { objc2::msg_send![d.as_ref(), presentedTime] };
                eprintln!("presentation {} {}", sent, shown);
            });
            // Metal copies the block. Only the timestamp is captured.
            unsafe { drawable.addPresentedHandler(block2::RcBlock::as_ptr(&handler)) };
        }
"""


def instrument(path):
    if path.name == 'metal_renderer.rs':
        markers = ['        if self.presents_with_transaction {\n            command_buffer.commit();']
    else:
        # A busy frame can use wgpu between two direct Metal submissions.
        # Both paths present a drawable and count toward display cadence.
        markers = [
            '                command.presentDrawable(objc2::runtime::ProtocolObject::from_ref(drawable));',
            '        present.presentDrawable(objc2::runtime::ProtocolObject::from_ref(drawable));',
        ]
    src = path.read_text()
    if OBSERVER in src or any(src.count(marker) != 1 for marker in markers):
        raise ValueError(f'Expected each uninstrumented presentation path exactly once in {path}')
    for marker in markers:
        src = src.replace(marker, OBSERVER + marker)
    path.write_text(src)


def capture(exe, scene):
    with tempfile.TemporaryFile() as log:
        with subprocess.Popen([exe], stdout=subprocess.DEVNULL, stderr=log,
                              env=dict(os.environ, SCENE=scene)) as proc:
            try:
                time.sleep(5.5)
                if proc.poll() is not None:
                    raise RuntimeError(f'{exe} exited during trace')
            finally:
                proc.terminate()
        log.seek(0)
        frames = sorted(tuple(map(float, line.split()[1:])) for line in log
                        if line.startswith(b'presentation '))
    if not frames:
        raise RuntimeError(f'No presentation callbacks from {exe}')
    # Discard startup and leave a margin for outstanding completions at exit.
    start = frames[0][0] + 0.8
    if frames[-1][0] < start + 3.1:
        raise RuntimeError(f'Incomplete trace for {exe}, {len(frames)} samples spanning {frames[-1][0] - frames[0][0]} seconds')
    return [(sent, shown) for sent, shown in frames if start <= sent < start + 3]


def p95(values):
    return sorted(values)[math.ceil(len(values) * .95) - 1]


def measure(args):
    apps = [('before', args.before), ('kui', args.kui), ('gpui', args.gpui)]
    writer = csv.writer(sys.stdout, lineterminator='\n')
    writer.writerow(['scene', 'trial', 'build', 'callbacks', 'zero_time', 'submit_p95_ms',
                     'intervals', 'present_p95_ms', 'present_p99_ms', 'present_over_12.5_ms',
                     'delay_p50_ms', 'delay_p95_ms'])
    raw = csv.writer(args.frames, lineterminator='\n')
    raw.writerow(['scene', 'trial', 'build', 'submit_s', 'present_s'])
    for trial in range(3):
        for scene in ('repeat', 'text'):
            for name, path in apps:
                pairs = guarded(f"present/{name}/{scene}", lambda _: capture(path, scene))
                for sent, shown in pairs:
                    raw.writerow([scene, trial, name, sent, shown])
                submits = [s for s, _ in pairs]
                presents = sorted(p for _, p in pairs if p > 0)
                latency = [(p - s)*1000 for s, p in pairs if p > 0]
                submit_gaps = [(b - a)*1000 for a, b in zip(submits, submits[1:])]
                gaps = [(b - a)*1000 for a, b in zip(presents, presents[1:])]
                if len(gaps) < 2:
                    raise RuntimeError(f'Insufficient presentations for {name}')
                writer.writerow([scene, trial, name, len(pairs), len(pairs)-len(presents),
                                 round(p95(submit_gaps), 4), len(gaps), round(p95(gaps), 4),
                                 round(sorted(gaps)[math.ceil(len(gaps)*.99)-1], 4),
                                 sum(g > 12.5 for g in gaps),
                                 round(statistics.median(latency), 4), round(p95(latency), 4)])
                sys.stdout.flush()
        apps = apps[1:] + apps[:1]


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest='command', required=True)
    patch = commands.add_parser('instrument')
    patch.add_argument('sources', nargs='+', type=Path)
    run = commands.add_parser('run')
    for build in ('before', 'kui', 'gpui'):
        run.add_argument(build)
    run.add_argument('--frames', required=True, type=argparse.FileType('w'))
    args = parser.parse_args()
    if args.command == 'instrument':
        for path in args.sources:
            instrument(path)
    else:
        sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
        from quiet import guarded
        measure(args)
