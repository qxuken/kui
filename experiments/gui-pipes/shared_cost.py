"""Matched native graph measurements. Run from experiments/gui-pipes on macOS."""
import argparse
import json
import sys

from native_cost import SOURCE, PANEL, measure
from run import HERE, stage, map_hosts, exit_on_signal

INCREMENT = """
return {dataset="x",transform=function(c)
  local rows={}
  for i,r in ipairs(c.rows) do
    rows[i]={id=r.id,ms=r.ms,label=r.label,category=r.category,bytes=(r.bytes or 0)+1}
  end
  return rows
end}
"""

# Each synthetic publication uses a different millisecond remainder. It
# survives both grouping and allocation without adding fields to a cut.
SPECIMEN_SOURCE = SOURCE[:SOURCE.index("  local rows=")]+"""
  local sample=require("provider").sample(i+1,i)
  local cut={contract="ops.example/occurrences@1",issuer=sample.issuer,dataset=sample.dataset,
             epoch="test",revision=tostring(i),coverage="partial",window="tail32",
             path="origin",rows=sample.rows}
"""+SOURCE[SOURCE.index("  local t="):]


class Graph:
    def __init__(self,runtime,workload,depth):
        self.runtime=runtime
        self.depth=depth
        self.specimens=workload=="specimens"
        self.modules={"provider":HERE/"new-source/source.lua"} if self.specimens else {}
        self.source=SPECIMEN_SOURCE if self.specimens else SOURCE
        if self.specimens:
            self.panel=PANEL.replace("assert(#cut.rows==32)",
                                     'assert(cut.dataset=="allocation" and #cut.rows>0)').replace(
                                         "cut.rows[1].ms","cut.rows[#cut.rows].ms%3000")
        else:
            self.panel=PANEL.replace("assert(#cut.rows==32)",
                                     f"assert(#cut.rows==32 and cut.rows[1].bytes=={depth})")

    def build(self,d,path,launch):
        if self.specimens:
            modules=[HERE/"by_specimen.lua",HERE/"allocation.lua"]
        else:
            (d/"increment.lua").write_text(INCREMENT)
            modules=[d/"increment.lua"]*self.depth
        if self.runtime=="codec":
            # Experimental control only. Reproduce data conversion and
            # canonical check, leaving file I/O and scheduling out.
            assert not self.specimens
            codec=d/"codec.lua"
            codec.write_text(INCREMENT.replace("  local rows={}", """
  local encoded=kui.json.encode(c)
  c=kui.json.decode(encoded)
  assert(kui.json.encode(c)==encoded)
  local rows={}"""))
            modules[1:]=[codec]*(self.depth-1)
        specs=[(i,module,f"m{i}") for i,module in enumerate(modules,1)]
        topology="shared" if self.runtime=="codec" else self.runtime
        for app,i,args in map_hosts(stage,d,specs,topology):
            out=d/f"edge{i}"
            launch(app,path,out,*args)
            path=out
        return path


def run(runtime,workload,depth,readers,count,interval,idle):
    graph=Graph(runtime,workload,depth)
    result=measure("native",depth,readers,count,interval,idle,graph)
    assert result["processes"]==1+readers+(depth if runtime=="process" else 1)
    result.update(runtime=runtime,workload=workload)
    print(json.dumps(result),flush=True)
    return result


def complete(pair):
    return len(pair)==2 and all(r["delivered"]==r["expected"] and r["all_readers"]==r["updates"] for r in pair)


if __name__=="__main__":
    exit_on_signal()
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--count",type=int,default=64)
    parser.add_argument("--idle",type=float,default=5)
    parser.add_argument("--interval",type=int,default=100)
    parser.add_argument("--reverse",action="store_true")
    parser.add_argument("--case",type=int,nargs=2,action="append",metavar=("STAGES","READERS"))
    parser.add_argument("--codec",action="store_true",help="Compare shared with JSON reinsertion on synthetic chains")
    args=parser.parse_args()
    if args.codec and (not args.case or any(d<2 for d,n in args.case)):
        parser.error("--codec needs explicit --case with two or more stages")
    if not 2<=args.count<3000 or args.idle<=0 or not 1<=args.interval<3000:
        parser.error("count 2..2999, positive idle and interval 1..2999 ms required")
    cases=[("increment",d,n) for d,n in (args.case or [(1,1),(2,1),(4,1),(8,1),(4,8)])]
    if not args.case:
        cases.append(("specimens",2,1))
    for index,(workload,depth,readers) in enumerate(cases):
        if not 1<=depth<=8 or readers<1:
            parser.error("use 1..8 stages and positive reader counts")
        modes=["codec" if args.codec else "process","shared"]
        if (index%2==1)!=args.reverse:
            modes.reverse()
        pair=[run(runtime,workload,depth,readers,args.count,args.interval,args.idle) for runtime in modes]
        if not complete(pair):
            print(f"{workload} {depth}/{readers} skipped revisions. Do not rank latency.",file=sys.stderr)
