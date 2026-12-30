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
    parser.add_argument("--producer", type=Path, help="Local source module in place of Harbor")
    parser.add_argument("--via", type=Path, action="append", default=[], help="Panel publishing a subset")
    parser.add_argument("--consumer", type=Path, default=HERE/"inspect.lua")
    parser.add_argument("--also", type=Path, action="append", default=[], help="Another panel on the same route")
    parser.add_argument("--input", choices=["selection", "source", "saved"], default="selection")
    parser.add_argument("--workspace", type=Path, help="Persistent directory for the one saved copy")
    parser.add_argument("--show-harbor", action="store_true")
    parser.add_argument("--shot-dir", type=Path)
    args = parser.parse_args()
    if len(args.via)>4:
        parser.error("At most four intermediate panels")
    if args.producer and (args.show_harbor or args.input=="saved"):
        parser.error("A provider cannot be combined with saved input or Harbor")
    with ExitStack() as stack:
        folder = Path(stack.enter_context(tempfile.TemporaryDirectory(prefix="kui-pipes-")))
        workspace = args.workspace.resolve()/".kui-gui-pipes" if args.workspace else folder
        if args.input=="saved" and not (workspace/"selection.json").is_file():
            parser.error("Saved input requires --workspace DIR with a previously saved copy")
        workspace.mkdir(parents=True, exist_ok=True)
        if args.workspace and args.input=="selection":
            import fcntl  # Local macOS/Linux prototype. Only one owner of the save slot.
            lock = stack.enter_context((workspace/"writer.lock").open("a"))
            try:
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError:
                parser.error("This workspace already has a writer")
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

        windows = []
        a = None
        if args.producer:
            src = stage(folder,"Provider",HERE/"producer.lua",{"provider":args.producer})
            a = start(src,"640x480",[source,uid],True)
            ready(a, source)
        elif args.input != "saved":
            src = stage(folder,"Harbor",HERE/"source.lua",{"harbor": HARBOR/"main.lua","view":HARBOR/"view.lua"})
            a = start(src,"1060x790",[folder,uid,source,"18"],not args.show_harbor or args.shot_dir)
            ready(a, source)
        if args.input == "selection":
            chart = stage(folder,"Chart",HERE/"chart.lua",{"brush": HERE/"brush.lua"})
            b = start(chart,"730x720",[source,selection,saved,uid,"workspace" if args.workspace else "session"])
            ready(b, selection)
            windows.append(b)
        path = {"selection":selection,"source":source,"saved":saved}[args.input]
        route = args.input
        if args.input=="saved" and args.via:
            import json
            try:
                with saved.open('rb') as archive:
                    data = archive.read(131073)
                if len(data)>131072:
                    parser.error("Saved file too large")
                cut = json.loads(data)["cut"]
                length = len(cut["path"])
                for i in range(1,len(args.via)+1):
                    # Reserve enough room for a full decimal revision after stage 1.
                    length += len(f"/stage{i}:") + (len(cut["revision"]) if i==1 else 20)
                    if length>384:
                        parser.error(f"Saved ancestry too long for stage {i}")
            except (KeyError,ValueError,TypeError):
                parser.error("Cannot open saved input")
        destinations = [args.consumer, *args.also]
        for i, module in enumerate(args.via,1):
            name = f"stage{i}"
            host = stage(folder,"Via"+str(i),HERE/"host.lua",{"consumer":module})
            out = folder/name
            if i<len(args.via):
                audience = f"Stage {i+1}"
            else:
                audience = "Reader 1" if len(destinations)==1 else f"Readers 1–{len(destinations)}"
            panel = start(host,"620x746",[path,route,out,uid+"."+name,name,args.input,f"Stage {i}",audience])
            windows.append(panel)
            ready(panel, out)
            path, route = out, name
        for i, module in enumerate(destinations):
            host = stage(folder,"Destination"+(str(i) if i else ""),HERE/"host.lua",{"consumer":module})
            windows.append(start(host,"620x700",[path,route,"","","",args.input,f"Reader {i+1}"]))
        if args.shot_dir:
            if any(p.wait(15) for p in windows) or (a is not None and a.poll() is not None):
                raise SystemExit("Screenshot failed")
        else:
            while any(p.poll() is None for p in windows):
                time.sleep(.2)
            if any(p.poll() for p in processes):
                raise SystemExit("A pipe exited with an error")


if __name__ == "__main__":
    try:
        main()
    except KeyboardInterrupt:
        pass
