"""Run four simultaneous hosts. Freeze a reader across pause/resume and kill the producer."""
from contextlib import ExitStack
import json
import sys
from pathlib import Path
import signal
import subprocess
import tempfile
import time

from concurrent import READER
from run import HERE, ROOT, stage, DEFAULT_DELIVERY

DRIVE = """
require("host")
local command=kui.args[3]..".cmd"
local timer=kui.timer.every(25,function()
  if kui.fs.exists(command) then
    local event=kui.json.decode(kui.fs.read(command))
    kui.fs.rename(command,command..".seen")
    if event.kind=="pipe_pause" then event.control=model.control
    else event={kind="pipe_event",generation=model.generation,event=event} end
    kui.dispatch(event)
  end
end)
"""


def main():
    with ExitStack() as cleanup:
        d=Path(cleanup.enter_context(tempfile.TemporaryDirectory()))
        raw,first,second,tap=(d/k for k in ("raw","first","second","second.tap"))
        (d/"drive.lua").write_text(DRIVE)
        (d/"observe.lua").write_text(READER)

        def launch(name,entry,modules,*args):
            folder=stage(d,name,entry,modules,delivery=sys.argv[1] if len(sys.argv)>1 else DEFAULT_DELIVERY)
            proc=subprocess.Popen([ROOT/"target/release/kui","run",folder,"--headless","--",*args])
            def stop():
                proc.kill()
                proc.wait(timeout=5)
            cleanup.callback(stop)
            return proc

        def wait(path,predicate):
            end=time.monotonic()+8
            data=None
            while time.monotonic()<end:
                if path.exists():
                    data=json.loads(path.read_text())
                    if predicate(data):
                        return data
                time.sleep(.01)
            raise AssertionError((path,data))

        def send(path,kind,**kwargs):
            cmd=Path(str(path)+".cmd")
            assert not cmd.exists()
            tmp=d/"next"
            tmp.write_text(json.dumps(dict(kind=kind,**kwargs)))
            tmp.replace(cmd)

        def rows(data):
            return data.get("cut",{}).get("rows",[])

        def ids(data):
            return [r["id"] for r in rows(data)]

        launch("Inspect",d/"observe.lua",{"host":HERE/"host.lua","consumer":HERE/"inspect.lua"},
               second,"tap")
        slow=launch("Slow",d/"drive.lua",{"host":HERE/"host.lua","consumer":HERE/"new-sink/panel.lua"},
                    first,"stage1",second,"second","stage2")
        launch("Moment",d/"drive.lua",{"host":HERE/"host.lua","consumer":HERE/"new-sink/panel.lua"},
               raw,"source",first,"first","stage1")
        provider=launch("Museum",HERE/"producer.lua",{"provider":HERE/"new-source/source.lua"},raw,"test")
        initial=wait(tap,lambda d:ids(d)==["D-12","L-12","M-12"])
        assert "bytes" not in rows(initial)[0]
        send(second,"hold")
        wait(tap,lambda d:ids(d)==ids(initial) and rows(d)[0].get("bytes")==530084)
        wait(tap,lambda d:ids(d)==["D-12","M-12"])
        wait(tap,lambda d:d.get("cut",{}).get("rows")==[])
        # The held D-12 is now outside the first stage. Hide the entire
        # interruption from the second stage, without restarting the process.
        slow.send_signal(signal.SIGSTOP)
        old=wait(first,lambda d:bool(rows(d)))["stream"]
        send(first,"pipe_pause",paused=True)
        wait(first,lambda d:d.get("status")=="stopped")
        send(first,"pipe_pause",paused=False)
        wait(first,lambda d:rows(d) and d["stream"]!=old)
        slow.send_signal(signal.SIGCONT)
        wait(tap,lambda d:rows(d) and "D-12" not in ids(d))
        send(first,"pipe_pause",paused=True)
        wait(tap,lambda d:d.get("status")=="stopped")
        send(first,"pipe_pause",paused=False)
        wait(tap,lambda d:bool(rows(d)))
        provider.kill()
        provider.wait(timeout=4)
        wait(tap,lambda d:d.get("status")=="offline" and "cut" not in d)
        print("PASS  live correction, withdrawal, lost Hold, skipped and observed pause, expiry across two stages")


if __name__=="__main__":
    main()
