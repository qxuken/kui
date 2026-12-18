"""Compare two Kui revisions and GPUI in counterbalanced launch order on macOS."""
import argparse
import itertools
import json
from pathlib import Path
import tempfile
from run import run, verify_gpui

parser = argparse.ArgumentParser(description=__doc__)
for key in ("before", "after", "gpui"):
    parser.add_argument(key, type=lambda path: str(Path(path).resolve(strict=True)))
parser.add_argument("--scenes", nargs="+", choices=["idle", "text", "grid", "repeat", "monitor", "queue", "scripts"], default=["idle", "text", "grid"])
parser.add_argument("--rounds", type=int, default=6)
parser.add_argument("--duration", type=float, default=1.5,
                    help="measured seconds after each warmup")
args = parser.parse_args()
verify_gpui(args.gpui)


with tempfile.TemporaryDirectory() as profile:
    apps = {"before": args.before, "after": args.after, "gpui": args.gpui}
    # Exercise code signing and first-run graphics caches outside the sample.
    for name, path in apps.items():
        run(name, "text", profile, 0.3, path)
    orders = list(itertools.permutations(apps))
    for trial in range(args.rounds):
        for i, scene in enumerate(args.scenes):
            for name in orders[(trial + i) % len(orders)]:
                row = run(name, scene, profile, args.duration, apps[name])
                print(json.dumps(dict(trial=trial, **row)), flush=True)
