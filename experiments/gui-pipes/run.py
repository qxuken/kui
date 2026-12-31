"""Run the trusted local pipes experiment in separate Kui processes."""
import argparse
import signal
from contextlib import ExitStack
from pathlib import Path
import shutil
import json
import sys
import subprocess
import tempfile
import time
import uuid

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
HARBOR = ROOT / "addons/kit/samples/server-console"


DEFAULT_DELIVERY = "native" if sys.platform=="darwin" else "poll"


class Transform(argparse.Action):
    def __call__(self, parser, namespace, value, option_string=None):
        namespace.transform.append((len(namespace.via),value))


def stage(folder, role, entry, modules, delivery=DEFAULT_DELIVERY, shot=False):
    app = folder / role
    app.mkdir()
    for name, source in dict(modules, main=entry, bridge=HERE/"bridge.lua", pipe=HERE/"pipe.lua").items():
        shutil.copyfile(source, app / (name + ".lua"))
    if delivery not in ("poll","events","native"):
        raise ValueError("unknown delivery mode")
    if delivery=="native":
        (app/".kui-native-pipes").touch()
    if delivery=="events":
        shutil.copyfile(HERE/"watch_file.py",app/"watch_file.py")
    (app/"delivery.lua").write_text("return {native="+str(delivery=="native").lower()+
                                    ",poll="+str(delivery=="poll").lower()+
                                    ",shot="+str(shot).lower()+",python="+json.dumps(sys.executable,ensure_ascii=False)+"}")
    return app


_shutdown=None


def check_stop():
    if _shutdown is not None:
        raise SystemExit(128+_shutdown)


def exit_on_signal():
    # Never raise between spawning a child and registering its cleanup,
    # or while reaping another child during ExitStack unwinding.
    def stop(signum, frame):
        global _shutdown
        _shutdown=signum
    signal.signal(signal.SIGINT,stop)
    signal.signal(signal.SIGTERM,stop)
    if hasattr(signal,"SIGHUP"):
        signal.signal(signal.SIGHUP,stop)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--kui", type=Path, default=ROOT/"target/release/kui")
    parser.add_argument("--delivery", choices=["native","events","poll"], default=DEFAULT_DELIVERY)
    parser.add_argument("--transform", type=Path, action=Transform, default=[], help="Create new rows before the chart or after the preceding --via")
    parser.add_argument("--producer", type=Path, help="Local source module in place of Harbor")
    parser.add_argument("--via", type=Path, action="append", default=[], help="Panel publishing a subset")
    parser.add_argument("--consumer", type=Path, default=HERE/"inspect.lua")
    parser.add_argument("--also", type=Path, action="append", default=[], help="Another panel on the same route")
    parser.add_argument("--input", choices=["selection", "source", "saved"], default="selection")
    parser.add_argument("--workspace", type=Path, help="Persistent directory for the one saved copy")
    parser.add_argument("--show-harbor", action="store_true")
    parser.add_argument("--shot-dir", type=Path)
    args = parser.parse_args()
    if args.delivery in ("events","native") and sys.platform!="darwin":
        parser.error("Event delivery requires macOS. Use --delivery poll on this platform")
    if len(args.transform)>4 or (args.transform and args.input=="saved"):
        parser.error("Use up to four transforms on live inputs")
    if len(args.via)>16:
        parser.error("At most sixteen intermediate panels")
    if args.producer and (args.show_harbor or args.input=="saved"):
        parser.error("A provider cannot be combined with saved input or Harbor")
    watchers=[]
    def prepare(*params):
        return stage(*params,delivery=args.delivery,shot=bool(args.shot_dir))
    for i,(index,module) in enumerate(args.transform,1):
        previous=i>1 and args.transform[i-2][0]==index
        source_label=f"Map {i-1}" if previous else f"Stage {index}" if index else "the full source"
        print(f"Map {i}: {module.resolve()} receives {source_label} with local account access.",flush=True)
        if not index and args.input=="selection":
            print("Stopping selection leaves this transform running.",flush=True)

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
        def spool(name):
            directory=folder/("edge-"+name)
            directory.mkdir()
            return directory/"value"
        source, selection, saved = spool("source"), spool("selection"), workspace/"selection.json"
        uid = uuid.uuid4().hex
        processes = []

        def start(app, size, params, hidden=False):
            if args.shot_dir and args.delivery in ("events","native") and app.name not in ("Harbor","Provider") and params[1]!="saved":
                watchers.append(app)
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
            check_stop()
            return p

        def ready(p, path):
            for _ in range(200):
                check_stop()
                if path.exists():
                    return
                if p.poll() is not None:
                    break
                time.sleep(.025)
            raise SystemExit("No publication from " + str(path))

        windows = []
        a = None
        if args.producer:
            src = prepare(folder,"Provider",HERE/"producer.lua",{"provider":args.producer})
            a = start(src,"640x480",[source,uid],True)
            ready(a, source)
        elif args.input != "saved":
            src = prepare(folder,"Harbor",HERE/"source.lua",{"harbor": HARBOR/"main.lua","view":HARBOR/"view.lua"})
            a = start(src,"1060x790",[folder,uid,source,"18"],not args.show_harbor or args.shot_dir)
            ready(a, source)
        upstream=[a] if a else []
        def maps(path,index):
            for i,(position,transform) in enumerate(args.transform,1):
                if position!=index:
                    continue
                app=prepare(folder,f"Map{i}",HERE/"transform.lua",{"mapper":transform})
                out=spool(f"map{i}")
                proc=start(app,"640x480",[path,out,f"{uid}.map{i}","live"],True)
                upstream.append(proc)
                ready(proc,out)
                envelope=json.loads(out.read_text())
                if not envelope.get("cut"):
                    parser.error(f"Transform {i} refused its initial input")
                path=out
            return path
        source=maps(source,0)
        if args.input == "selection":
            chart = prepare(folder,"Chart",HERE/"chart.lua",{"brush": HERE/"brush.lua"})
            b = start(chart,"730x720",[source,selection,saved,uid,"workspace" if args.workspace else "session"])
            ready(b, selection)
            windows.append(b)
        path = {"selection":selection,"source":source,"saved":saved}[args.input]
        route = args.input
        if args.input=="saved":
            try:
                with saved.open('rb') as archive:
                    data = archive.read(131073)
                if len(data)>131072:
                    parser.error("Saved file too large")
                # Take a single bounded snapshot for all readers in this launch.
                path=folder/"replay.json"
                path.write_bytes(data)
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
            host = prepare(folder,"Via"+str(i),HERE/"host.lua",{"consumer":module})
            out = spool(name)
            if i<len(args.via):
                audience = f"Stage {i+1}"
            else:
                audience = "Reader 1" if len(destinations)==1 else f"Readers 1–{len(destinations)}"
            next_maps=[j for j,(position,_) in enumerate(args.transform,1) if position==i]
            if next_maps:
                audience=f"Map {next_maps[0]}"
            panel = start(host,"620x746",[path,route,out,uid+"."+name,name,args.input,f"Stage {i}",audience])
            windows.append(panel)
            ready(panel, out)
            path=maps(out,i)
            route=f"map{next_maps[-1]}" if next_maps else name
        for i, module in enumerate(destinations):
            host = prepare(folder,"Destination"+(str(i) if i else ""),HERE/"host.lua",{"consumer":module})
            windows.append(start(host,"620x700",[path,route,"","","",args.input,f"Reader {i+1}"]))
        if args.shot_dir:
            deadline=time.monotonic()+15
            while any(p.poll() is None for p in windows):
                check_stop()
                if time.monotonic()>=deadline:
                    raise SystemExit("Screenshot timed out")
                time.sleep(.025)
            check_stop()
            if any(p.returncode for p in windows) or any(p.poll() is not None for p in upstream):
                raise SystemExit("Screenshot failed")
            if any(not (app/"watch.ready").exists() or (app/"watch.failed").exists() for app in watchers):
                raise SystemExit("Screenshot failed: delivery helper unavailable")
        else:
            while any(p.poll() is None for p in windows):
                check_stop()
                time.sleep(.2)
            check_stop()
            if any(p.poll() for p in processes):
                raise SystemExit("A pipe exited with an error")


if __name__ == "__main__":
    exit_on_signal()
    try:
        main()
        check_stop()
    except KeyboardInterrupt:
        pass
