"""Real release runner. Instrument only the first, nonempty replacement."""
from contextlib import ExitStack
import json
from pathlib import Path
import subprocess
import tempfile
import time

from native_test import wait_for
from check import exercise
from run import HERE, ROOT, stage, map_hosts, exit_on_signal, fresh_id


COUNT = """
require("real")
local boot=init
function init()
  local keys={"decode","encode","read","write","rename"}
  local counts,restore={},{}
  for _,key in ipairs(keys) do
    local api=(key=="decode" or key=="encode") and kui.json or kui.fs
    local f=api[key]
    counts[key]=0
    api[key]=function(...)
      counts[key]=counts[key]+1
      return f(...)
    end
    restore[#restore+1]=function() api[key]=f end
  end
  local m=boot()
  for _,f in ipairs(restore) do f() end
  kui.fs.write("calls",kui.json.encode(counts))
  return m
end
"""

SOURCE = """
local B=require("bridge")
local file=kui.args[1]
local last
local timer=kui.timer.every(15,function()
  if kui.fs.exists("cmd") then
    last=kui.json.decode(kui.fs.read("cmd"))
    B.write(file,last.cut,last.stream,last.status,last.origin)
    kui.fs.rename("cmd","seen")
  end
end)
function init() return {} end
function update() end
function view() return column{} end
"""

MAPPER = """
local buffer={}
local timer=kui.timer.every(50,function()
  if buffer[1] then buffer[1].label="poison" end
end)
return {dataset="x",transform=function(c)
  if #c.rows==0 then return c.rows end
  local r=c.rows[1]
  assert(math.type(r.ms)=="integer" and math.type(r.bytes)=="integer")
  if r.bytes==2 and r.label=="throw" then
    error(setmetatable({},{__tostring=function() error("bad formatter") end}))
  end
  if r.bytes==2 and r.label=="invalid" then return {r,r} end
  buffer[1]={id=r.id,ms=r.ms+0.0,label=r.label,category=r.category,bytes=r.bytes+1.0}
  return buffer
end}
"""


def read(path):
    return json.loads(path.read_text()) if path.exists() else {}


def check(d,cleanup):
    for name,content in [("count",COUNT),("source",SOURCE),("test",MAPPER)]:
        (d/(name+".lua")).write_text(content)
    def launch(app,*args):
        p=subprocess.Popen([ROOT/"target/release/kui","run",app,"--headless","--",*args])
        def stop():
            p.kill()
            p.wait(timeout=5)
        cleanup.callback(stop)
        return p
    source=stage(d,"Driver",d/"source.lua",{})
    raw=d/"raw"
    writer=launch(source,raw)
    def send(seq,label="ok",epoch="one",status=None,origin=None,length=6):
        env={"stream":"root"}
        if status:
            env["status"]=status
        else:
            rows=[] if label=="empty" else [dict(id="1",label=label,category="c",bytes=0,ms=10**15)]
            env["cut"]=dict(contract="ops.example/occurrences@1",issuer="lab",dataset="probe",
                            epoch=epoch,revision=str(seq),coverage="partial",window="tail32",
                            path="a"*length,rows=rows)
        if origin:
            env["origin"]=origin
        tmp=d/"next"
        tmp.write_text(json.dumps(env))
        tmp.replace(source/"cmd")
        wait_for(lambda: not (source/"cmd").exists() and raw.exists())
    send(1)
    specs=[(i,d/"test.lua",fresh_id()) for i in range(1,5)]
    taps=[]
    for mode in ("process","shared"):
        folder=d/mode
        folder.mkdir()
        path=raw
        count=0
        def instrument(folder,name,entry,modules):
            return stage(folder,name,d/"count.lua",dict(modules,real=entry))
        for app,index,args in map_hosts(instrument,folder,specs,mode):
            out=folder/f"out{index}"
            launch(app,path,out,*args)
            wait_for(lambda: out.exists() and (app/"calls").exists() and (app/"calls").stat().st_size)
            assert read(app/"calls")==dict(decode=1,encode=2,read=1,write=1,rename=1),read(app/"calls")
            assert read(out).get("cut"),read(out)
            path=out
            count+=1
        assert count==(4 if mode=="process" else 1)
        taps.append(path)
    print("PASS  4 transforms, process 4 decodes/8 encodes/4 writes, shared 1/2/1")

    def expect(predicate):
        def matched():
            a,b=map(read,taps)
            if not a.get("cut") and not b.get("cut"):
                # Withdrawals have independent local heartbeat timestamps.
                return (dict(a,at=0)==dict(b,at=0) and predicate(a) and predicate(b))
            return a==b and predicate(a)
        try:
            wait_for(matched,3)
        except TimeoutError:
            raise AssertionError([read(t) for t in taps])
        return read(taps[0])
    def good(e):
        return e.get("cut",{}).get("rows")==[dict(id="1",category="c",ms=10**15,label="ok",bytes=4)]
    first=expect(good)
    def progress():
        wait_for(lambda: int(time.time())>read(raw)["at"])
    progress()
    send(1)
    assert expect(lambda e: good(e) and e["at"]>first["at"])["stream"]==first["stream"]
    send(2,"empty")
    expect(lambda e: e.get("cut",{}).get("rows")==[])
    send(3,"throw")
    unavailable=expect(lambda e:e.get("status")=="unavailable")
    progress()
    send(3,"throw")
    time.sleep(.1)
    expect(lambda e:e.get("status")=="unavailable" and e["at"]>unavailable["at"])
    send(4,origin="saved")
    recovered=expect(lambda e: good(e) and e.get("origin")=="saved")
    assert recovered["stream"]!=first["stream"] and recovered["cut"]["epoch"]==first["cut"]["epoch"]
    send(5,"invalid")
    expect(lambda e:e.get("status")=="unavailable")
    send(6,epoch="two")
    changed=expect(good)
    assert changed["cut"]["epoch"]!=first["cut"]["epoch"] and "origin" not in changed
    print("PASS  reused buffers, empty identity, whole floats, throwing error, invalid rows, recovery and epoch")

    length=384-len(changed["cut"]["path"])+6
    send(7,epoch="two",length=length)
    expect(lambda e:good(e) and len(e["cut"]["path"])==384)
    send(8,epoch="two",length=length+1)
    expect(lambda e:e.get("status")=="unavailable")
    send(9,epoch="two",status="stopped")
    expect(lambda e:e.get("status")=="stopped")
    send(10,epoch="two")
    latest=expect(good)
    assert latest["at"]==read(raw)["at"]
    writer.kill()
    writer.wait()
    wait_for(lambda: all(read(p).get("status")=="offline" for p in taps))
    print("PASS  ancestry 384/385, stop, recovery, source lease and offline")


def demo(d):
    d.mkdir()
    raw=d/"raw"
    source=stage(d,"Museum",HERE/"producer.lua",{"provider":HERE/"new-source/source.lua"})
    exercise(source,[raw,"synthetic"],"")
    specs=[(1,HERE/"by_specimen.lua","group"),(2,HERE/"allocation.lua","estimate")]
    outputs=[]
    for mode in ("process","shared"):
        folder=d/mode
        folder.mkdir()
        path=raw
        for app,index,args in map_hosts(stage,folder,specs,mode):
            out=folder/f"edge{index}"
            exercise(app,[path,out,*args],"")
            path=out
        outputs.append(read(path)["cut"])
        chart=stage(folder,"Activity",HERE/"chart.lua",{"brush":HERE/"brush.lua"})
        chosen=folder/"selected"
        exercise(chart,[path,chosen,folder/"saved","chart"],"""
            t.press("Save copy")
            t.press("Stop selection")
            t.press("Recall")
            assert(#t.model().output.rows==7)
        """)
        planner=stage(folder,"Planner",HERE/"host.lua",{"consumer":HERE/"holdout/panel.lua"})
        exercise(planner,[chosen,"selection"],"""
            assert(t.model().state.unknown==5)
            t.press("100%")
            assert(#t.model().state.picks==2)
        """)
    assert outputs[0]==outputs[1]
    costs={r["id"]:r.get("bytes") for r in outputs[0]["rows"]}
    assert costs["A002"]==49635328 and costs["A001"] is None
    env=read(path)
    env["cut"]["rows"]=env["cut"]["rows"][:3]
    rows=env["cut"]["rows"]
    for i,r in enumerate(rows):
        r.update(ms=i,label="test")
        r.pop("bytes",None)
        if i<2:
            r["bytes"]=i
    path.write_text(json.dumps(env,sort_keys=True,separators=(",",":")))
    estimate=stage(d,"Estimate",HERE/"transform.lua",{"mapper":HERE/"allocation.lua"})
    exercise(estimate,[path,d/"estimate.cut","est","live"],"")
    exercise(chart,[d/"estimate.cut",chosen,folder/"saved","chart"],"""
        local function total()
          for _,node in ipairs(t.nodes()) do
            if node.text and node.text:find("4096 B across 2 with sizes",1,true) then return true end
          end
        end
        assert(total())
        t.press("Save copy")
        t.press("Stop selection")
        t.press("Recall")
        assert(total())
    """)
    print("PASS  specimen data, saved estimates, generic size captions and planner in both modes")


if __name__=="__main__":
    exit_on_signal()
    with tempfile.TemporaryDirectory() as tmp, ExitStack() as cleanup:
        demo(Path(tmp)/"demo")
        check(Path(tmp),cleanup)
