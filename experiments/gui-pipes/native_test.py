"""macOS release fault probes. Only stop or kill our own children."""
from contextlib import ExitStack
import json
from pathlib import Path
import signal
import subprocess
import tempfile
import time

from concurrent import READER, CHART
from native_cost import SOURCE, PANEL, times, resources
from run import HERE, ROOT, stage, exit_on_signal, check_stop

DRIVER = """
local B=require("bridge")
local path=kui.args[1]
function init()
  local function put(i,ids,drop)
    local rows={}
    for j,k in ipairs(ids) do
      rows[j]={id="M-"..k,ms=k,label="Twin",category="master",bytes=k}
    end
    local post=kui.__pipe_post
    if drop then kui.__pipe_post=function() error("injected loss") end end
    B.write(path,{contract="ops.example/occurrences@1",issuer="herbarium",dataset="captures",
      epoch="one",window="tail32",coverage="partial",path="origin",revision=tostring(i),rows=rows},"test")
    kui.__pipe_post=post
  end
  kui.spawn(function()
    put(1,{1},true)
    kui.sleep(300)
    put(1,{1})
    kui.sleep(300)
    put(2,{1,13})
    kui.sleep(300)
    put(3,{})
    kui.sleep(300)
    put(4,{1,13,25})
  end)
  return {}
end
function update() end
function view() return column{} end
"""


def wait_for(predicate,timeout=8):
    end=time.monotonic()+timeout
    while not predicate():
        check_stop()
        if time.monotonic()>end:
            raise TimeoutError(predicate)
        time.sleep(.005)


def run(d,cleanup):
    (d/"writer.lua").write_text(SOURCE)
    (d/"panel.lua").write_text(PANEL)
    (d/"drive.lua").write_text(DRIVER)
    (d/"tap.lua").write_text(READER)

    def launch(name,entry,modules,*args):
        app=stage(d,name,entry,modules,"native",shot=True)
        assert not (app/"watch_file.py").exists()
        p=subprocess.Popen([ROOT/"target/release/kui","run",app,"--headless","--",*args])
        def stop():
            p.kill()
            p.wait(timeout=4)
        cleanup.callback(stop)
        return p

    def graph(depth,readers,path):
        for i in range(depth):
            out=d/f"edge{i}"
            launch(f"Via{i}",HERE/"host.lua",{"consumer":d/"panel.lua"},path,"live",out,"p",f"stage{i}")
            path=out
        apps=[]
        for i in range(readers):
            name=f"Reader{i}"
            p=launch(name,d/"tap.lua",{"host":HERE/"host.lua","consumer":d/"panel.lua"},path,"tap"+str(i))
            apps.append((p,Path(str(path)+".tap"+str(i))))
        return apps

    def read(path):
        return json.loads(path.read_text()) if path.exists() else {}

    raw=d/"raw"
    if d.name=="loss":
        mapped=d/"mapped"
        launch("Map",HERE/"transform.lua",{"mapper":HERE/"by_specimen.lua"},raw,mapped,"map","live")
        tap=d/"mapped.tap"
        launch("Inspector",d/"tap.lua",{"host":HERE/"host.lua","consumer":HERE/"inspect.lua"},mapped,"tap")
        wait_for(lambda: (d/"Map"/"watch.ready").exists() and read(mapped).get("status")=="unavailable")
        wait_for(lambda: read(tap).get("status")=="unavailable")
        launch("Source",d/"drive.lua",{},raw)
        for target in [[1],[14],[],[39]]:
            def match():
                c=read(tap).get("cut")
                return c and [r["bytes"] for r in c["rows"]]==target
            wait_for(match,2)
        print("PASS  absent first file, missed first signal, renewal, native group, withdrawal and return")
    elif d.name=="origin":
        selected,command=d/"selection",d/"command"
        (d/"chart_driver.lua").write_text(CHART+"""
local post=kui.__pipe_post
local dropped=false
kui.__pipe_post=function(path)
  if not dropped and kui.json.decode(kui.fs.read(path)).status=="stopped" then
    dropped=true
    error("injected stop notification failure")
  end
  post(path)
end
""")
        src=launch("Source",d/"writer.lua",{},raw,"2","50")
        wait_for(raw.exists)
        launch("Brush",d/"chart_driver.lua",{"chart":HERE/"chart.lua","brush":HERE/"brush.lua"},
               raw,selected,d/"saved","session","session",command)
        (_,tap),=graph(2,1,selected)
        wait_for(lambda: read(tap).get("cut"))
        def send(action):
            tmp=d/"cmd.tmp"
            tmp.write_text(json.dumps(dict(kind=action)))
            tmp.replace(command)
            wait_for(lambda: not command.exists())
        send("pin")
        wait_for(lambda: read(d/"edge1").get("origin")=="fixed")
        send("save")
        wait_for((d/"saved").exists)
        send("stop")
        wait_for(lambda: read(tap).get("status")=="stopped")
        src.kill()
        src.wait()
        wait_for(lambda: time.time()-read(raw)["at"]>=5)
        assert read(tap).get("status")=="stopped"
        send("recall")
        wait_for(lambda: read(d/"edge1").get("origin")=="saved")
        send("clear")
        wait_for(lambda: read(tap).get("cut",{}).get("rows")==[])
        assert read(d/"edge1")["origin"]=="saved"
        launch("Restart",d/"writer.lua",{},raw,"2","50")
        wait_for(lambda: time.time()-read(raw)["at"]<2)
        send("recent")
        wait_for(lambda: read(tap).get("cut",{}).get("rows"))
        assert "origin" not in read(d/"edge1")
        print("PASS  two relays, pin, missed stop signal, expiry, recall, edit, follow")
    elif d.name=="depth":
        (_,tap),=graph(16,1,raw)
        src=launch("Source",d/"writer.lua",{},raw,"2","50")
        wait_for(lambda: read(tap).get("cut"))
        src.kill()
        src.wait()
        stamp=read(raw)["at"]
        assert read(d/"edge15")["at"]<=stamp
        wait_for(lambda: read(tap).get("status")=="offline")
        elapsed=time.time()-stamp
        assert 4<=elapsed<5.5,elapsed
        launch("Restart",d/"writer.lua",{},raw,"2","50")
        (d/"Restart"/"go").touch()
        wait_for(lambda: read(tap).get("cut",{}).get("rows",[{}])[0].get("ms")==2)
        print(f"PASS  16 relays, offline at source stamp +{elapsed:.3f} s, restart converged")
    else:
        count=100
        apps=[]
        for i in range(16):
            name=f"Tap{i}"
            p=launch(name,HERE/"host.lua",{"consumer":d/"panel.lua"},raw,"tap")
            apps.append((p,d/name/"times"))
        launch("Source",d/"writer.lua",{},raw,str(count),"10")
        wait_for(lambda: all(t.exists() and 0 in times(t) for _,t in apps))
        slow,log=apps[0]
        slow.send_signal(signal.SIGSTOP)
        try:
            before=resources(slow.pid)[2]
            (d/"Source"/"go").touch()
            wait_for(lambda: all(count in times(t) for _,t in apps[1:]))
            after=resources(slow.pid)[2]
            assert list(times(log))==[0]
            seen=[len(times(t))-1 for _,t in apps[1:]]
        finally:
            resumed=time.time_ns()/1e6
            slow.send_signal(signal.SIGCONT)
        wait_for(lambda: count in times(log))
        lag=times(log)[count]-resumed
        print(f"PASS  15 peers received {sum(seen)}/1500 (min {min(seen)}), paused reader received "
              f"{len(times(log))-1}/100, latest in {lag:.2f} ms after resume, stopped footprint "
              f"{before:.2f} to {after:.2f} MiB")


if __name__=="__main__":
    exit_on_signal()
    with tempfile.TemporaryDirectory() as tmp:
        for case in ("loss","depth","fanout","origin"):
            folder=Path(tmp)/case
            folder.mkdir()
            with ExitStack() as cleanup:
                run(folder,cleanup)
