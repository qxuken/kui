"""One local model-delivery probe. Run from the experiment directory."""
from contextlib import ExitStack
import json
import math
from pathlib import Path
import subprocess
import tempfile
import time

from run import HERE, ROOT, stage
from concurrent import READER


def seconds(proc):
    # macOS ps reports minutes:seconds.hundredths
    value=subprocess.check_output(["ps","-o","time=","-p",str(proc.pid)],text=True)
    minutes,secs=value.strip().split(":")
    return int(minutes)*60+float(secs)


def main():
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
        depths=(0,1,4)
        groups={n:[] for n in depths}
        seen={n:{} for n in depths}
        taps={}
        stamps={}

        def start(n,role,entry,modules,*args):
            app=stage(d,role,entry,modules)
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
                        index=cut["rows"][0]["ms"]
                        seen[n].setdefault(index,1000*(time.monotonic()-stamps[index]))
            time.sleep(.003)

        send(0)
        for n in depths:
            path=raw
            for i in range(n):
                out=d/f"out{n}-{i}"
                start(n,f"Via{n}-{i}",HERE/"host.lua",{"consumer":d/"all.lua"},
                      path,"live",out,"probe",f"stage{i}")
                path=out
            taps[n]=Path(str(path)+".tap")
            start(n,"Sink"+str(n),d/"observe.lua",{"host":HERE/"host.lua","consumer":HERE/"inspect.lua"},
                  path,"tap")
        while not all(0 in seen[n] for n in depths):
            assert time.monotonic()-stamps[0]<3,seen
            sample()
        def cpu():
            return {n:sum(map(seconds,ps)) for n,ps in groups.items()}
        before=cpu()
        t=time.monotonic()
        for _ in range(4):
            send(0)
            time.sleep(1)
        after=cpu()
        elapsed=time.monotonic()-t
        for i in range(1,101):
            send(i)
            while time.monotonic()-stamps[i]<.211:
                sample()
        while time.monotonic()-stamps[100]<1.4:
            sample()
        for n in depths:
            values=sorted(v for i,v in seen[n].items() if i>0)
            assert 100 in seen[n]
            print("via",n,"received",len(values),"p50/p95 ms",
                  *[round(values[math.ceil(q*len(values))-1],1) for q in (.50,.95)],
                  "idle CPU % of one core", round(100*(after[n]-before[n])/elapsed,2))


if __name__=="__main__":
    main()
