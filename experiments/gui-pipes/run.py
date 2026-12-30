"""Run the trusted local pipes experiment in separate Kui processes."""
import argparse
from contextlib import ExitStack
from pathlib import Path
import shutil
import subprocess
import tempfile
import time
import uuid

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
HARBOR = ROOT / "addons/kit/samples/server-console"


def stage(folder, role, entry, modules):
    app = folder / role
    app.mkdir()
    for name, source in dict(modules, main=entry, bridge=HERE/"bridge.lua", pipe=HERE/"pipe.lua").items():
        shutil.copyfile(source, app / (name + ".lua"))
    return app


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--kui", type=Path, default=ROOT/"target/release/kui")
    parser.add_argument("--consumer", type=Path, default=HERE/"inspect.lua")
    parser.add_argument("--input", choices=["selection", "source", "saved"], default="selection")
    parser.add_argument("--workspace", type=Path, help="Persistent directory for the one saved copy")
    parser.add_argument("--show-harbor", action="store_true")
    parser.add_argument("--shot-dir", type=Path)
    args = parser.parse_args()
    with ExitStack() as stack:
        folder = Path(stack.enter_context(tempfile.TemporaryDirectory(prefix="kui-pipes-")))
        workspace = args.workspace.resolve() if args.workspace else folder
        workspace.mkdir(parents=True, exist_ok=True)
        source, selection, saved = folder/"source", folder/"selection", workspace/"selection.json"
        uid = uuid.uuid4().hex
        processes = []

        def start(app, size, params, hidden=False):
            command = [args.kui.resolve(), "run", app, "--size", size, "--no-rename"]
            if hidden:
                command.append("--headless")
            elif args.shot_dir:
                args.shot_dir.mkdir(parents=True, exist_ok=True)
                command.extend(["--shot", args.shot_dir.resolve()/(app.name+".png"), "--after", "450"])
            p = subprocess.Popen([*command, "--", *params])
            processes.append(p)

            def close():
                if p.poll() is None:
                    p.terminate()
                    try:
                        p.wait(2)
                    except subprocess.TimeoutExpired:
                        p.kill()
                        p.wait()
            stack.callback(close)
            return p

        def ready(p, path):
            for _ in range(200):
                if path.exists():
                    return
                if p.poll() is not None:
                    break
                time.sleep(.025)
            raise SystemExit("No publication from " + str(path))

        src = stage(folder,"Harbor",HERE/"source.lua",{"harbor": HARBOR/"main.lua","view":HARBOR/"view.lua"})
        chart = stage(folder,"Chart",HERE/"chart.lua",{"brush": HERE/"brush.lua"})
        host = stage(folder,"Destination",HERE/"host.lua",{"consumer": args.consumer})
        a = start(src,"1060x790",[folder,uid,source,"18"],not args.show_harbor or args.shot_dir)
        ready(a, source)
        b = start(chart,"730x720",[source,selection,saved,uid])
        ready(b, selection)
        c = start(host,"620x700",[{"selection":selection,"source":source,"saved":saved}[args.input],args.input])
        if args.shot_dir:
            if c.wait(15) or b.wait(15):
                raise SystemExit("Screenshot failed")
        else:
            while any(p.poll() is None for p in (b,c)):
                time.sleep(.2)
            if any(p.poll() for p in processes):
                raise SystemExit("A pipe exited with an error")


if __name__ == "__main__":
    try:
        main()
    except KeyboardInterrupt:
        pass
