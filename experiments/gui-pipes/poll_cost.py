"""One local model-delivery probe. Run from the experiment directory."""
from contextlib import ExitStack
import argparse
import json
import math
from pathlib import Path
import subprocess
import tempfile
import time

from run import HERE, ROOT, stage
from concurrent import READER


def usage(groups,delivery):
    # Include each runner and any watcher child. RSS sums count shared pages.
    table=subprocess.check_output(["ps","-axo","pid=,ppid=,time=,rss="],text=True)
    report={}
    for depth,processes in groups.items():
        parents={proc.pid for proc in processes}
        cpu=rss=0
        pids=set()
        for line in table.splitlines():
            pid,ppid,clock,kb=line.split()
            if int(pid) not in parents and int(ppid) not in parents:
                continue
            pids.add(int(pid))
            minutes,secs=clock.split(":")
            cpu+=int(minutes)*60+float(secs)
            rss+=int(kb)/1024
        assert parents<=pids and len(pids)==len(parents)*(2 if delivery=="events" else 1),pids
        report[depth]=(cpu,rss,pids)
    return report


def main(delivery,count,interval,idle,group):
    with ExitStack() as cleanup:
        d=Path(cleanup.enter_context(tempfile.TemporaryDirectory()))
        raw=d/"source"
        (d/"observe.lua").write_text(READER)
        (d/"all.lua").write_text("""
local P=require("pipe")
return {init=function() return {} end, select=function(_,cut)
  local keys={}
  for i,r in ipairs(cut.rows) do keys[i]=P.key(cut,r) end
  return keys
end}
""")
        depths=(1,) if group else (0,1,4)
        groups={n:[] for n in depths}
        seen={n:{} for n in depths}
        taps={}
        stamps={}

        def start(n,role,entry,modules,*args):
            app=stage(d,role,entry,modules,delivery=delivery)
            proc=subprocess.Popen([ROOT/"target/release/kui","run",app,"--headless","--",*args])
            def stop():
                proc.kill()
                proc.wait(timeout=4)
            cleanup.callback(stop)
            groups[n].append(proc)

        def send(i):
            cut=dict(contract="ops.example/occurrences@1",issuer="lab",dataset="probe",epoch="test",
                     revision=str(i),coverage="partial",window="tail32",path="origin",
                     rows=[dict(ms=i,id=f"{j:02}",label="item",category="c") for j in range(32)])
            if group:
                cut.update(issuer="herbarium",dataset="captures",
                           rows=[dict(id=k,ms=i,category="master",label="Specimen",bytes=i+1)
                                 for k in sorted(f"M-{j}" for j in range(32))])
            tmp=d/"tmp"
            tmp.write_text(json.dumps(dict(stream="probe",at=int(time.time()),cut=cut),
                                      sort_keys=True,separators=(",",":")))
            stamps[i]=time.monotonic()
            tmp.replace(raw)

        def sample():
            for n,path in taps.items():
                if path.exists():
                    cut=json.loads(path.read_text()).get("cut")
                    if cut:
                        if group:
                            assert len(cut["rows"])==7 and cut["dataset"]=="specimens"
                        index=cut["rows"][0]["ms"]
                        seen[n].setdefault(index,1000*(time.monotonic()-stamps[index]))
            time.sleep(.001)

        send(0)
        for n in depths:
            path=raw
            for i in range(n):
                directory=d/f"out{n}-{i}"
                directory.mkdir()
                out=directory/"cut"
                if group:
                    start(n,"Mapper",HERE/"transform.lua",{"mapper":HERE/"by_specimen.lua"},
                          path,out,"map","live")
                else:
                    start(n,f"Via{n}-{i}",HERE/"host.lua",{"consumer":d/"all.lua"},
                          path,"live",out,"probe",f"stage{i}")
                path=out
            taps[n]=Path(str(path)+".tap")
            start(n,"Sink"+str(n),d/"observe.lua",{"host":HERE/"host.lua","consumer":HERE/"inspect.lua"},
                  path,"tap")
        while not all(0 in seen[n] for n in depths):
            assert time.monotonic()-stamps[0]<3,seen
            sample()
        time.sleep(.5)
        before=usage(groups,delivery)
        t=time.monotonic()
        for _ in range(idle):
            send(0)
            time.sleep(1)
        after=usage(groups,delivery)
        elapsed=time.monotonic()-t
        for i in range(1,count+1):
            send(i)
            while time.monotonic()-stamps[i]<interval/1000:
                sample()
        while time.monotonic()-stamps[count]<1.0:
            sample()
        final=usage(groups,delivery)
        for n in depths:
            values=sorted(v for i,v in seen[n].items() if i>0)
            assert count in seen[n] and before[n][2]==after[n][2]==final[n][2]
            print(json.dumps(dict(delivery=delivery,group=group,via=n,sent=count,received=len(values),
                idle_seconds=idle,interval_ms=interval,p50=round(values[math.ceil(.50*len(values))-1],2),
                p95=round(values[math.ceil(.95*len(values))-1],2),
                active_cpu=round(100*(final[n][0]-after[n][0])/(time.monotonic()-t-elapsed),2),
                idle_cpu=round(100*(after[n][0]-before[n][0])/elapsed,2),
                rss_mib=round(after[n][1],2))),flush=True)


if __name__=="__main__":
    parser=argparse.ArgumentParser()
    parser.add_argument("--delivery",choices=["events","poll"],required=True)
    parser.add_argument("--count",type=int,default=100)
    parser.add_argument("--interval",type=int,default=211)
    parser.add_argument("--idle",type=int,default=60)
    parser.add_argument("--group",action="store_true")
    args=parser.parse_args()
    main(args.delivery,args.count,args.interval,args.idle,args.group)
