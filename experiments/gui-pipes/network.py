"""Stage a trusted loopback publisher and independent native read-only windows."""
import argparse
from contextlib import contextmanager
import json
from pathlib import Path
import secrets
import subprocess
import sys
import tempfile
import time

from run import HERE, ROOT, stage, fresh_id, exit_on_signal, check_stop

# Installed recipes. No peer can choose executable code or a display label.
RECIPES = {
    "captures": ("new-source/source.lua", [], "herbarium", "captures",
                 "capture.payload@1", "Capture payloads", "Measured bytes per capture"),
    "specimens": ("new-source/source.lua", ["by_specimen.lua"], "local.transform", "specimens",
                  "specimen.payload@1", "Specimen totals", "Sum of measured bytes per specimen in this window"),
    "archive": ("new-source/source.lua", ["by_specimen.lua", "allocation.lua"], "local.transform",
                "allocation", "specimen.archive-4096@1", "Archive estimates",
                "One archive per visible specimen, rounded up to 4 KiB"),
    "samples": ("fixture.lua", [], "lab", "samples", "sample.payload@1",
                "Sample payloads", "Synthetic bytes per sample"),
}
PANELS = {"planner": ("holdout/panel.lua", "Sample planner"),
          "context": ("new-sink/panel.lua", "Time context")}


def launch_options():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--recipe", choices=RECIPES, default="archive")
    p.add_argument("--panel", choices=PANELS, default="planner")
    p.add_argument("--readers", type=int, choices=range(1, 9), default=1)
    p.add_argument("--link", choices=["local", "home", "poor"], default="poor")
    p.add_argument("--interval", type=int, default=1000, help="Publication interval in ms (10–1000)")
    p.add_argument("--revoke-after", type=int, help="Revoke reader 1 after N seconds")
    p.add_argument("--single-lane", action="store_true", help="Comparison mode without the independent revocation lane")
    p.add_argument("--mismatch", action="store_true", help="Require a different byte interpretation")
    p.add_argument("--allow", action="store_true", help="Approve this session on the command line")
    p.add_argument("--shot", type=Path, help="Capture the first window and exit")
    p.add_argument("--size", default="1160x764")
    p.add_argument("--kui", type=Path, default=ROOT/"target/release/kui")
    return p


def wait_for(proc, path, timeout=6):
    start = time.monotonic()
    while not path.exists():
        check_stop()
        if proc.poll() is not None or time.monotonic() - start > timeout:
            raise RuntimeError(f"waiting for {path.name}, runner status {proc.poll()}")
        time.sleep(.01)


@contextmanager
def graph(args, *, test=None, provider=None, panel=None):
    if sys.platform not in ("darwin","linux"):
        raise SystemExit("The network watch prototype requires a macOS or Linux runner built with --features watch-preview")
    if not 10 <= args.interval <= 1000:
        raise ValueError("interval outside 10–1000 ms")
    if args.shot and args.readers != 1:
        raise ValueError("shots require a single reader")
    if args.shot:
        print(f"Saving a window capture to {args.shot.resolve()}", flush=True)
    procs = []
    with tempfile.TemporaryDirectory(prefix="kui-watch-") as directory:
        folder = Path(directory)
        source, maps, issuer, dataset, meaning, title, detail = RECIPES[args.recipe]
        module, name = PANELS[args.panel]
        stamp = ("Latest visible simulated capture per specimen" if maps else
                 "Simulated capture time" if args.recipe=="captures" else "Simulated sample time")
        epoch = fresh_id()
        grants = [dict(secret=secrets.token_urlsafe(32),
                       scope=dict(recipient=f"{name} {i+1} + Inspector", meaning=meaning,
                                  issuer=issuer, dataset=dataset, epoch=epoch))
                  for i in range(args.readers)]

        def start(role, entry, modules, options, hidden):
            modules.update(session=HERE.parent/"pulse/session.lua", occurrence_wire=HERE/"occurrence_wire.lua")
            app = stage(folder, role, HERE/entry, modules, delivery="poll")
            if test=="hold" and role.startswith("Reader"):
                # Fault injection in the temporary copy only. Keep Lua awake,
                # but never grant a second data credit.
                session=app/"session.lua"
                code=session.read_text()
                assert code.count("m.socket:ack(r.ticket)")==1
                session.write_text(code.replace("m.socket:ack(r.ticket)", "true"))
            (app/".kui-network-watch").touch()
            (app/"options").write_text(json.dumps({k:v for k,v in dict(options, test=test).items() if v is not None}))
            cmd = [args.kui.resolve(), "run", app, "--no-rename", "--size", args.size]
            if hidden:
                cmd.append("--headless")
            elif args.shot:
                cmd.extend(["--shot", args.shot.resolve(), "--after", "1150"])
            procs.append(subprocess.Popen(cmd))
            check_stop()
            return app

        try:
            pub = start("Source", "net_source.lua",
                        dict(provider=provider or HERE/source, **{
                            f"map{i+1}": HERE/m for i, m in enumerate(maps)}),
                        dict(grants=grants, stages=len(maps), epoch=epoch,
                             interval=args.interval, revoke=args.revoke_after), True)
            wait_for(procs[0], pub/"ready")
            endpoint = json.loads((pub/"ready").read_text())
            for i, grant in enumerate(grants):
                grant["scope"]["until"] = endpoint["until"]
                if args.mismatch:
                    grant["scope"]["meaning"] = "incompatible@1"
                start(f"Reader{i+1}", "net_reader.lua",
                      dict(consumer=panel or HERE/module, inspector=HERE/"inspect.lua",
                           watch=HERE/"watch.lua"),
                      dict(grant=grant, control=not args.single_lane, title=title, detail=detail, addr=endpoint["addr"],
                           stamp=stamp, source="Herbarium" if args.recipe!="samples" else "Sample lab",
                           capture=str(args.shot.resolve()) if args.shot else None,
                           link=["local","home","poor"].index(args.link), allow=args.allow,
                           cert=str(pub/"cert")), bool(test))
            yield folder, procs
        finally:
            for p in reversed(procs):
                if p.poll() is None:
                    p.terminate()
            for p in procs:
                try:
                    p.wait(timeout=2)
                except subprocess.TimeoutExpired:
                    p.kill()
                    p.wait()


def supervise(procs):
    failed = set()
    while True:
        check_stop()
        if procs[0].poll() is not None:
            raise SystemExit("Source exited")
        for i, reader in enumerate(procs[1:],1):
            if reader.poll() and i not in failed:
                print(f"Reader {i} exited with status {reader.returncode}", file=sys.stderr, flush=True)
                failed.add(i)
        if all(reader.returncode is not None for reader in procs[1:]):
            return 1 if failed else 0
        time.sleep(.1)


if __name__ == "__main__":
    exit_on_signal()
    args = launch_options().parse_args()
    with graph(args) as (_, procs):
        print(f"{args.recipe} → {args.panel} → inspector · {args.link} · {args.readers} reader(s)", flush=True)
        raise SystemExit(supervise(procs))
