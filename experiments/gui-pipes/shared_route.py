"""Control a live map → panel → map graph. Only the test driver adds controls."""
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import time

from concurrent import READER
from flow_test import DRIVE
from native_cost import resources
from native_test import wait_for
from run import HERE, ROOT, exit_on_signal


QUIT = """
local quit=kui.timer.every(100,function()
  if kui.fs.exists("quit") then kui.exit(tonumber(kui.fs.read("quit"))) end
end)
"""


def test(d,runtime):
    d.mkdir()
    wrapper=d/"headless"
    (d/"identity.lua").write_text('return {dataset="x",transform=function(c) return c.rows end}')
    (d/"fixture.lua").write_text("""
return {sample=function()
  return {issuer="lab",dataset="y",rows={{id="a",category="c",label="test",ms=4}}}
end}
""")
    reader=READER.replace("status=model.status","status=model.status,reopened=model.reopened")
    # Preserve one native process per host. Test-only files inject pause, exit
    # and model inspection while using the real launcher and subscriptions.
    wrapper.write_text(f"""#!{sys.executable}
import os,sys
from pathlib import Path
a=sys.argv[1:]
app=Path(a[1])
d=Path({str(d)!r})
if app.name in ["Via1","Destination"]:
    (app/"main.lua").rename(app/"host.lua")
    (app/"main.lua").write_text({DRIVE!r} if app.name=="Via1" else {reader!r})
if app.name.startswith("Map3"):
    with (app/"main.lua").open("a") as f:
        f.write({QUIT!r})
if "--headless" not in a: a.insert(a.index("--"),"--headless")
(d/app.name).write_text(str(os.getpid())+" "+str(app))
os.execv({str(ROOT/"target/release/kui")!r},[{str(ROOT/"target/release/kui")!r}]+a)
""")
    wrapper.chmod(0o700)
    two=["--transform",d/"identity.lua"]*2
    cmd=[sys.executable,"-B",HERE/"run.py","--runtime",runtime,"--kui",wrapper,
         "--producer",d/"fixture.lua",*two,"--via",HERE/"new-sink/panel.lua",*two]
    with (d/"log").open("w") as log:
        p=subprocess.Popen(cmd,stdout=log,stderr=log)
    stopped=None
    frozen=[]
    try:
        wait_for(lambda: (d/"Destination").exists() or p.poll() is not None)
        assert p.poll() is None,(d/"log").read_text()
        name="Map3-4" if runtime=="shared" else "Map3"
        pid,folder=(d/name).read_text().split(" ",1)
        pid,folder=int(pid),Path(folder)
        assert len(list(d.glob("Map*")))==(2 if runtime=="shared" else 4)
        root=folder.parent
        # Reader route is map4, the final mapper's public ordinal.
        tap=root/"edge-map4"/"value.map4"
        def model():
            return json.loads(tap.read_text()) if tap.exists() else {}
        def pause(on):
            tmp=root/"next"
            tmp.write_text(json.dumps({"kind":"pipe_pause","paused":on}))
            tmp.replace(root/"edge-stage1"/"value.cmd")
            wait_for(lambda: not (root/"edge-stage1"/"value.cmd").exists())
        wait_for(lambda: model().get("cut"))
        rows=model()["cut"]["rows"]
        pause(True)
        wait_for(lambda: model().get("status")=="stopped")
        pause(False)
        wait_for(lambda: model().get("cut") and model().get("reopened"))
        assert model()["cut"]["rows"]==rows
        if runtime=="shared":
            footprints=[]
            for _ in range(2):
                stopped=pid
                os.kill(pid,signal.SIGSTOP)
                footprints.append(round(resources(pid)[2],2))
                pause(True)
                wait_for(lambda: model().get("status")=="offline")
                os.kill(pid,signal.SIGCONT)
                stopped=None
                wait_for(lambda: model().get("status")=="stopped")
                assert "cut" not in model()
                pause(False)
                wait_for(lambda: model().get("cut"))
                assert model()["cut"]["rows"]==rows
            print("PASS  two host stalls, expiry, stopped on resume, fresh rows on recovery",footprints)
        code=0 if runtime=="shared" else 3
        (folder/"quit").write_text(str(code))
        wait_for(lambda: f"{name} exited ({code})" in (d/"log").read_text())
        assert p.poll() is None
        assert "receives the full source" in (d/"log").read_text()
        assert "receives Map 4" in (d/"log").read_text()
        # Three runners cannot handle TERM while suspended. They share
        # one shutdown grace period and must all be reaped.
        for name in ["Provider","Chart","Destination"]:
            owned=int((d/name).read_text().split(" ",1)[0])
            os.kill(owned,signal.SIGSTOP)
            frozen.append(owned)
        print("PASS ",runtime,"two pairs, independent pause, reset, identical rows, exit warning")
    finally:
        if stopped:
            os.kill(stopped,signal.SIGCONT)
        started=time.monotonic()
        p.terminate()
        p.wait(timeout=10)
        elapsed=time.monotonic()-started
        for owned in frozen:
            try:
                os.kill(owned,0)
            except ProcessLookupError:
                continue
            os.kill(owned,signal.SIGCONT)
            raise AssertionError("runner survived shutdown")
        assert elapsed<4,elapsed
        print(f"PASS  graph shutdown {elapsed:.2f} s")


if __name__=="__main__":
    exit_on_signal()
    with tempfile.TemporaryDirectory() as tmp:
        for mode in ["process","shared"]:
            test(Path(tmp)/mode,mode)
