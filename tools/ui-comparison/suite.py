"""Desktop workloads and window-only screenshots. Run from tools/ui-comparison."""
import argparse
import json
from pathlib import Path
import subprocess
import sys
import tempfile
from run import run, verify_gpui

SCENES = ('text', 'monitor', 'repeat', 'queue', 'idle', 'scripts', 'grid')
# Each app comes first, second and third once in the primary group.
PRIMARY = [('before', 'kui', 'gpui'), ('kui', 'gpui', 'before'), ('gpui', 'before', 'kui')]
OTHERS = ['egui', 'electron', 'iced']


def capture(pid, output, helper):
    number = subprocess.check_output([helper, str(pid)], text=True, timeout=5).strip()
    if not number.isdigit() or int(number) <= 0:
        raise RuntimeError(f'No window for {pid}')
    subprocess.run(['screencapture', '-x', '-o', '-l', number, str(output)], check=True, timeout=8)
    # Exclude the title bar. Blank contents should fail even if chrome is visible.
    sigma = subprocess.check_output(['magick', '-quiet', str(output), '-gravity', 'South',
                                     '-crop', '100%x85%+0+0', '-colorspace', 'gray',
                                     '-format', '%[fx:standard_deviation]', 'info:'], text=True)
    if not float(sigma) > .005:
        raise RuntimeError(f'Blank capture in {output}')


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('before', type=lambda s: str(Path(s).resolve(strict=True)))
    p.add_argument('--out', type=Path, default=Path('screenshots'))
    p.add_argument('--smoke', action='store_true', help='one short launch per scene and app')
    p.add_argument('--scenes', nargs='+', choices=SCENES, default=SCENES)
    p.add_argument('--apps', nargs='+', choices=[*PRIMARY[0], *OTHERS])
    args = p.parse_args()
    if not args.apps or 'gpui' in args.apps:
        verify_gpui()
    args.out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        helper = Path(tmp, 'window')
        subprocess.run(['swiftc', 'window.swift', '-o', helper], check=True)

        def measure(app, scene, duration, save=False):
            def snapshot(pid):
                capture(pid, args.out / f'{scene}-{app}.png', helper)
            return run(app, scene, tmp, duration, args.before if app == 'before' else None,
                       snapshot if save else None)

        if not args.smoke:
            for app in args.apps or [*PRIMARY[0], *OTHERS]:
                measure(app, 'text', .3)
        for trial in range(1 if args.smoke else 6):
            for i, scene in enumerate(args.scenes):
                k = (trial+i) % 3
                primary = PRIMARY[k]
                if trial >= 3:
                    if scene not in ('text', 'repeat', 'idle'):
                        continue
                    primary = primary[::-1]
                secondary = OTHERS[k:] + OTHERS[:k] if trial < 3 else []
                order = [*primary, *secondary] if (trial+i)%2 == 0 else [*secondary, *primary]
                for app in order:
                    if args.apps and app not in args.apps:
                        continue
                    save = args.smoke or trial == 2
                    for attempt in range(2):
                        try:
                            row = measure(app, scene, .2 if args.smoke else 1.5, save)
                            break
                        except RuntimeError as err:
                            if attempt or str(err) != 'Process tree changed during measurement':
                                raise
                            print(f'Retrying {scene} {app} due to process turnover', file=sys.stderr)
                    print(json.dumps(dict(trial=trial, capture=save, **row)), flush=True)


if __name__ == '__main__':
    main()
