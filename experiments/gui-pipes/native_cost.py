"""Release, headless, one complete graph per measurement. Run on macOS."""
import argparse
import ctypes as ct
from contextlib import ExitStack
import json
import math
from pathlib import Path
import subprocess
import tempfile
import time

from run import HERE, ROOT, stage, exit_on_signal, check_stop

SOURCE = """
local B=require("bridge")
local path,count,interval=table.unpack(kui.args)
local function send(i)
  local rows={}
  for j=1,32 do
    rows[j]={id=string.format("%02d",j),ms=i,label="item",category="c"}
  end
  local cut={contract="ops.example/occurrences@1",issuer="lab",dataset="probe",epoch="test",
             revision=tostring(i),coverage="partial",window="tail32",path="origin",rows=rows}
  local t=kui.now()
  B.write(path,cut,"probe")
  kui.fs.append("times",string.format("%d %.3f\\n",i,t))
end
function init()
  kui.spawn(function()
    send(0)
    while not kui.fs.exists("go") do
      kui.sleep(1000)
      send(0)
    end
    for i=1,tonumber(count) do
      send(i)
      kui.sleep(tonumber(interval))
    end
    while true do
      kui.sleep(1000)
      send(tonumber(count))
    end
  end)
  return {}
end
function update() end
function view() return column{} end
"""

PANEL = """
local P=require("pipe")
return {
  init=function() return {} end,
  select=function(_,cut)
    local keys={}
    for i,r in ipairs(cut.rows) do keys[i]=P.key(cut,r) end
    return keys
  end,
  receive=function(_,cut)
    if kui.args[2]=="tap" then
      local t=kui.now()
      assert(#cut.rows==32)
      kui.fs.append("times",string.format("%d %.3f\\n",cut.rows[1].ms,t))
    end
  end,
  view=function() return column{} end
}
"""


# Darwin sys/resource.h, rusage_info_v0. The CPU counters are Mach ticks.
class Usage(ct.Structure):
    _fields_=[("uuid",ct.c_ubyte*16)]+[(k,ct.c_uint64) for k in
              "user system idle interrupts pageins wired resident footprint start exit".split()]


lib=ct.CDLL(None,use_errno=True)
lib.proc_pid_rusage.argtypes=[ct.c_int,ct.c_int,ct.POINTER(Usage)]
base=(ct.c_uint32*2)()
if lib.mach_timebase_info(base):
    raise RuntimeError("missing Mach timebase")
SECONDS_PER_TICK=base[0]/base[1]/1e9


def resources(pid):
    data=Usage()
    if lib.proc_pid_rusage(pid,0,ct.byref(data)):
        raise OSError(ct.get_errno(),"proc_pid_rusage")
    return (data.user+data.system)*SECONDS_PER_TICK,data.resident/2**20,data.footprint/2**20,data.idle


def sample(procs, delivery):
    # Include the native publisher, intermediates, readers and their direct children.
    table=subprocess.check_output(["ps","-axo","pid=,ppid="],text=True)
    parents={p.pid for p in procs}
    cpu=rss=footprint=wakes=0
    pids=set()
    for line in table.splitlines():
        pid,ppid=line.split()
        if int(pid) in parents or int(ppid) in parents:
            pids.add(int(pid))
            seconds,mib,fp,idle=resources(int(pid))
            footprint+=fp
            wakes+=idle
            cpu+=seconds
            rss+=mib
    expected=len(parents)+(len(parents)-1 if delivery=="events" else 0)
    assert parents<=pids and len(pids)==expected,(parents,pids)
    return time.monotonic(),cpu,rss,pids,footprint,wakes


def times(path):
    result={}
    for line in path.read_text().splitlines():
        seq,stamp=line.split()
        result.setdefault(int(seq),float(stamp))
    return result


def measure(delivery,depth,readers,count,interval,idle,graph=None):
    with ExitStack() as cleanup:
        d=Path(cleanup.enter_context(tempfile.TemporaryDirectory()))
        (d/"panel.lua").write_text(graph.panel if graph else PANEL)
        (d/"publish.lua").write_text(graph.source if graph else SOURCE)
        procs=[]

        def start(role, *args):
            if role=="Source":
                modules=graph.modules if graph else {}
                app=stage(d,role,d/"publish.lua",modules,delivery=delivery)
            else:
                app=stage(d,role,HERE/"host.lua",{"consumer":d/"panel.lua"},delivery=delivery)
            return launch(app,*args)

        def launch(app,*args):
            proc=subprocess.Popen([ROOT/"target/release/kui","run",app,"--headless","--",*args],
                                  stdout=subprocess.DEVNULL)
            procs.append(proc)
            def stop():
                proc.kill()
                proc.wait(timeout=4)
            cleanup.callback(stop)
            check_stop()
            return app

        # kui.now() uses the system clock. Discard samples across clock steps.
        offsets=[]
        def offset():
            for _ in range(10):
                a=time.monotonic_ns()
                wall=time.time_ns()
                b=time.monotonic_ns()
                if b-a<50000:
                    offsets.append((wall-(a+b)//2)/1e6)
                    return
            raise RuntimeError("cannot sample clocks")
        def wait_for(predicate, timeout=10):
            end=time.monotonic()+timeout
            while not predicate():
                check_stop()
                assert all(p.poll() is None for p in procs),"runner exited"
                if time.monotonic()>end:
                    raise TimeoutError((delivery,depth,readers))
                offset()
                time.sleep(.02)

        path=d/"source.cut"
        source=start("Source",path,str(count),str(interval))
        if graph:
            path=graph.build(d,path,launch)
        for i in range(0 if graph else depth):
            folder=d/f"edge{i}"
            folder.mkdir()
            out=folder/"cut"
            start(f"Via{i}",path,"live",out,"probe",f"stage{i}")
            path=out
        taps=[start(f"Sink{i}",path,"tap")/"times" for i in range(readers)]
        wait_for(lambda: all(t.exists() and t.stat().st_size for t in taps))
        time.sleep(.3)
        a=sample(procs,delivery)
        deadline=time.monotonic()+idle
        while time.monotonic()<deadline:
            check_stop()
            time.sleep(max(0,min(.2,deadline-time.monotonic())))
        b=sample(procs,delivery)
        offsets.clear()
        offset()
        (source/"go").touch()
        wait_for(lambda: all(count in times(t) for t in taps),10+count*interval/1000)
        offset()
        drift=max(offsets)-min(offsets)
        assert drift<.5,drift
        c=sample(procs,delivery)
        assert a[3]==b[3]==c[3],"process churn"
        sent=times(source/"times")
        observed=[times(t) for t in taps]
        assert list(sent)==list(range(count+1))
        assert all(list(r)==sorted(r) and 0 in r and count in r for r in observed)
        complete=set.intersection(*(set(r) for r in observed))-{0}
        latency=sorted(t-sent[i] for r in observed for i,t in r.items() if i)
        slowest=sorted(max(r[i] for r in observed)-sent[i] for i in complete)
        assert latency[0]>=0,"wall clock changed"
        def percentile(data,fraction):
            return round(data[math.ceil(len(data)*fraction)-1],3)
        return dict(mode=delivery,depth=depth,readers=readers,processes=len(c[3]),
                    drift_ms=round(drift,4),
                    idle_s=round(b[0]-a[0],3),idle_cpu_pct=round(100*(b[1]-a[1])/(b[0]-a[0]),2),
                    idle_rss_mib=round(b[2],1),active_rss_mib=round(c[2],1),
                    active_cpu_ms_per_publish=round(1000*(c[1]-b[1])/count,3),
                    idle_footprint_mib=round(b[4],1),active_footprint_mib=round(c[4],1),
                    pkg_idle_wakes_per_s=round((b[5]-a[5])/(b[0]-a[0]),1),
                    interval_ms=interval,actual_hz=round(1000*(count-1)/(sent[count]-sent[1]),2),
                    updates=count,delivered=len(latency),expected=count*readers,all_readers=len(complete),
                    p50_ms=percentile(latency,.50),p95_ms=percentile(latency,.95),
                    slowest_p95_ms=percentile(slowest,.95),max_ms=round(latency[-1],3))


if __name__=="__main__":
    exit_on_signal()
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--delivery",nargs="+",choices=["events","native","poll"],default=["events","native"])
    parser.add_argument("--case",nargs=2,type=int,action="append",metavar=("DEPTH","READERS"))
    parser.add_argument("--idle",type=float,default=6)
    parser.add_argument("--count",type=int,default=64)
    parser.add_argument("--interval",type=int,default=100)
    args=parser.parse_args()
    if args.count<2 or args.idle<=0 or not 1<=args.interval<3000:
        parser.error("count >=2, positive idle and interval in 1..2999 ms required")
    for k,(depth,readers) in enumerate(args.case or [(0,1),(0,8),(0,16),(8,1),(8,8),(16,1)]):
        if not 0<=depth<=16 or readers<1:
            parser.error("depth in 0..16 and at least one reader required")
        for mode in (args.delivery if k%2==0 else reversed(args.delivery)):
            print(json.dumps(measure(mode,depth,readers,args.count,args.interval,args.idle)),flush=True)
