"""macOS fault test. Send raw attempts into a mapper, live scrubber and inspector."""
from contextlib import ExitStack
import json
import os
from pathlib import Path
import signal
import subprocess
import tempfile
import time

from concurrent import READER
from flow_test import DRIVE
from run import HERE, ROOT, stage


def main():
    with ExitStack() as cleanup:
        d=Path(cleanup.enter_context(tempfile.TemporaryDirectory()))
        raw,mapped,out,tap=(d/k for k in ("raw","mapped","out","out.tap"))
        (d/"drive.lua").write_text(DRIVE)
        (d/"tap.lua").write_text(READER)

        def launch(name,entry,modules,*args):
            app=stage(d,name,entry,modules,"events")
            p=subprocess.Popen([ROOT/"target/release/kui","run",app,"--headless","--",*args])
            def close():
                p.kill()
                p.wait(timeout=4)
            cleanup.callback(close)
            return p

        def send(seq,batches):
            rows=[dict(id="M-"+str(i),label="Twin",ms=i,category="master",bytes=i) for i in batches]
            c=dict(contract="ops.example/occurrences@1",issuer="herbarium",dataset="captures",
                   rows=rows,epoch="x",path="origin",coverage="partial",window="tail32",revision=str(seq))
            tmp=d/"tmp"
            tmp.write_text(json.dumps(dict(stream="x",at=int(time.time()),cut=c),
                                      sort_keys=True,separators=(",",":")))
            tmp.replace(raw)

        def expect(ids,amount=None,attempts=None):
            end=time.monotonic()+2.5
            observed=None
            while time.monotonic()<end:
                if tap.exists():
                    observed=json.loads(tap.read_text())
                    rows=observed.get("cut",{}).get("rows")
                    if rows is not None and [r["id"] for r in rows]==ids:
                        if not ids or (rows[0]["bytes"]==amount and attempts in rows[0]["label"]):
                            return
                time.sleep(.01)
            raise AssertionError(observed)

        send(1,[1,7])
        mapper=launch("Mapper",HERE/"transform.lua",{"mapper":HERE/"by_specimen.lua"},raw,mapped,"map","live")
        launch("Scrubber",d/"drive.lua",{"host":HERE/"host.lua","consumer":HERE/"new-sink/panel.lua"},
               mapped,"map",out,"scrub","stage1")
        launch("Inspector",d/"tap.lua",{"host":HERE/"host.lua","consumer":HERE/"inspect.lua"},out,"tap")
        expect(["A007"],7,"1/1")
        (d/"out.cmd").write_text('{"kind":"previous"}')
        expect(["A001"],1,"1/1")
        send(2,[1,7,13])
        expect(["A001"],14,"2/2")
        send(3,[7])
        expect([])
        send(4,[1,7,13])
        expect(["A001"],14,"2/2")
        print("PASS  raw rescan → mapper → held accession → inspector, withdrawal and return")

        def children():
            return subprocess.run(["pgrep","-P",str(mapper.pid)],capture_output=True,text=True).stdout.split()
        old,=children()
        os.kill(int(old),signal.SIGSTOP)
        try:
            end=time.monotonic()+10
            while time.monotonic()<end:
                kids=children()
                if len(kids)==1 and old not in kids:
                    break
                time.sleep(.1)
            else:
                raise AssertionError("watchdog did not replace stalled helper")
        finally:
            if old in children():
                os.kill(int(old),signal.SIGCONT)
        send(5,[1,7,13,25])
        expect(["A001"],39,"3/3")
        assert len(children())==1
        print("PASS  suspended watcher reaped, exactly one replacement and fresh rows")


if __name__=="__main__":
    main()
