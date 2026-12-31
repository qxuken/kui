"""Paired release measurements on macOS. Output one JSON object per run."""
import argparse
import json
import math
from pathlib import Path
import statistics
import subprocess
import sys
import time

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "gui-pipes"))
from native_cost import resources

KUI = HERE.parents[1] / "target/release/kui"
CASES = [(1,0,"small"), (8,0,"small"), (32,0,"small"),
         (8,2,"small"), (32,2,"small"), (8,2,"slow"), (8,2,"mixed"),
         (8,2,"overload")]


def pct(values, p=95):
    return round(sorted(values)[math.ceil(len(values)*p/100)-1], 3) if values else None


def measure(mode, n, link, shape, seconds):
    args = [KUI, "run", HERE, "--headless", "--no-rename", "--", mode,
            str(n), str(link), shape, str(seconds)]
    with subprocess.Popen(args, stdout=subprocess.PIPE, text=True) as proc:
        try:
            assert "begin" in json.loads(proc.stdout.readline())
            t0 = time.monotonic()
            first = resources(proc.pid)
            samples = [first]
            while time.monotonic()-t0 < seconds-.4:
                time.sleep(.2)
                samples.append(resources(proc.pid))
            duration = time.monotonic()-t0
            out = json.loads(proc.communicate(timeout=10)[0])
            assert proc.returncode == 0
        finally:
            if proc.poll() is None:
                proc.kill()
    rows = out["rows"]
    assert len(rows)==n and out["duration"]>=seconds*1000
    if mode!="current":
        assert out["accepted"]==out["attempts"]==1
    groups = {}
    for i,row in enumerate(rows):
        group = "large" if row["size"]>256 else (
            "slow" if i==1 and shape in ("mixed","slow") else "normal")
        groups.setdefault(group,[]).append(row)
    stats = {}
    for group,selected in groups.items():
        delays = [v for row in selected for v in row["delays"]]
        if delays:
            assert min(delays)>=0
        ages = [pct(r["ages"]) for r in selected if r["ages"]]
        stats[group] = dict(readers=len(selected),published=sum(r["count"] for r in selected),
            delivered=len(delays),min_delivered=min(len(r["delays"]) for r in selected),
            p50=pct(delays,50),p95=pct(delays),worst_age95=max(ages,default=None),
            missing=sum(r["missing"] for r in selected),
            samples=sum(len(r["ages"])+r["missing"] for r in selected),
            opens=[r["opens"] for r in selected],
            states=[r["state"] for r in selected])
    return dict(mode=mode,n=n,link=link,shape=shape,ms=out["duration"],
        accepted=out.get("accepted"),attempts=out.get("attempts"),
        cpu=round((samples[-1][0]-first[0])*100/duration,3),
        resource_ms=round(duration*1000),
        footprint=round(statistics.median(s[2] for s in samples),3),
        rss=round(statistics.median(s[1] for s in samples),3),groups=stats)


if __name__=="__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--seconds", type=int, default=6)
    parser.add_argument("--repeat", type=int, default=2)
    parser.add_argument("--session",action="store_true",help="repeat two workloads including mutual TLS")
    opts=parser.parse_args()
    assert opts.seconds>=2
    modes=["current","mux"]
    if opts.session:
        CASES=[(8,2,"mixed"),(32,2,"small")]
        modes.append("session")
    for rep in range(opts.repeat):
        for n,link,shape in CASES:
            for mode in (modes if rep%2==0 else reversed(modes)):
                result=measure(mode,n,link,shape,opts.seconds)
                print(json.dumps(dict(rep=rep,**result)),flush=True)
