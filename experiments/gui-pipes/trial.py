"""Use existing native apps, their actual buttons and serialized cuts on both sides of every edge."""
from itertools import product
import json
from pathlib import Path
import tempfile

from check import exercise
from run import HERE, HARBOR, stage


def read(path):
    return json.loads(path.read_text())["cut"]


def check_projection(before, after, rows, name):
    expected = {**before, "revision":after["revision"], "rows":rows,
                "path":before["path"]+"/"+name+":"+before["revision"]}
    assert after==expected,(after,expected)


def optimal(rows,percent):
    # Deliberately independent from the planner. Only run on the brush's <=8 rows.
    assert len(rows)<=8
    limit=sum(r.get("bytes",0) for r in rows)*percent//100
    candidates=[]
    for flags in product((0,1),repeat=len(rows)):
        picks=[r for r,b in zip(rows,flags) if b]
        if any("bytes" not in r for r in picks):
            continue
        cost=sum(r["bytes"] for r in picks)
        if cost<=limit:
            score=(len({r["category"] for r in picks}),len(picks),-cost,flags)
            candidates.append((score,picks))
    return max(candidates)[1]


def moment(rows,context=0,step=0):
    instants=sorted({r["ms"] for r in rows})
    index=len(instants)-1-step
    times=instants[max(0,index-context):index+context+1]
    return [r for r in rows if r["ms"] in times]


def native_trial(d,provider):
    raw,chosen,saved,plan,scrub=(d/k for k in ("raw","chosen","saved","plan","scrub"))
    if provider=="Harbor":
        src=stage(d,provider,HERE/"source.lua",{"harbor":HARBOR/"main.lua","view":HARBOR/"view.lua"})
        exercise(src,[d,"test",raw,"18"],"assert(t.model().serial==20)")
    else:
        source=HERE/("fixture.lua" if provider=="Fixture" else "new-source/source.lua")
        src=stage(d,provider,HERE/"producer.lua",{"provider":source})
        exercise(src,[raw,"test"],"assert(t.model().seq==1)")
    origin=read(raw)
    chart=stage(d,"Chart",HERE/"chart.lua",{"brush":HERE/"brush.lua"})
    exercise(chart,[raw,chosen,saved,"chart"],'t.press("Save copy")')
    brush=read(chosen)
    check_projection(origin,brush,origin["rows"][-8:],"recent")
    assert read(saved)==brush

    def panel(role,path):
        return stage(d,role,HERE/"host.lua",{"consumer":HERE/path})
    inspector=panel("Inspector","inspect.lua")
    planner=panel("Planner","holdout/panel.lua")
    scrubber=panel("Scrubber","new-sink/panel.lua")

    def run(app,path,events="",out=None,name="derived",route="selection"):
        # Confirm verbatim reception, including optional fields and ordering.
        args=[path,route]
        if out:
            out.unlink(missing_ok=True)
            args.extend([out,"test."+name,name])
        want=json.dumps(read(path),separators=(",",":"),ensure_ascii=False)
        exercise(app,args,'assert(t.eval("kui.json.encode(model.cut)")=='+json.dumps(want,ensure_ascii=False)+')\n'+events)
        return read(out) if out else None

    run(inspector,chosen)
    for path,route in [(raw,"source"),(chosen,"selection"),(saved,"saved")]:
        before=read(path)
        after=run(scrubber,path,out=scrub,route=route)
        check_projection(before,after,moment(before["rows"]),"derived")
    plan50=run(planner,chosen,out=plan,name="stage1")
    check_projection(brush,plan50,optimal(brush["rows"],50),"stage1")
    picks=run(scrubber,plan,out=scrub,name="stage2")
    check_projection(plan50,picks,moment(plan50["rows"]),"stage2")
    run(inspector,scrub)
    print("MATRIX",provider,*[len(c["rows"]) for c in [origin,brush,plan50,picks]],flush=True)

    if provider=="Museum":
        # Equal port types do not imply interchangeable order.
        first=run(scrubber,chosen,out=scrub,name="stage1")
        check_projection(brush,first,moment(brush["rows"]),"stage1")
        reverse=run(planner,scrub,out=plan,name="stage2")
        check_projection(first,reverse,optimal(first["rows"],50),"stage2")
        assert reverse["rows"]!=picks["rows"]
        print("ORDER", [r["id"] for r in picks["rows"]], [r["id"] for r in reverse["rows"]],flush=True)
    changed=run(planner,chosen,"""
      local serial=t.model().serial
      t.press("Next pick")
      assert(t.model().serial==serial)
      t.press("Pause output")
      assert(t.model().paused and not t.model().result)
      t.press("100%")
      assert(not t.model().result)
      t.press("Resume output")
      assert(t.model().result and t.model().serial>serial)
      assert(tonumber(t.model().result.revision)>serial)
    """,out=plan,name="stage1")
    check_projection(brush,changed,optimal(brush["rows"],100),"stage1")
    assert changed["rows"]!=plan50["rows"]
    if provider=="Museum":
        moved=run(scrubber,plan,'t.press("Previous") t.press("Up to 1")',out=scrub,name="stage2")
        check_projection(changed,moved,moment(changed["rows"],1,1),"stage2")
        assert moved["rows"]!=moment(changed["rows"])
        run(inspector,scrub)
        print("USER", [r["id"] for r in moved["rows"]],flush=True)
    exercise(chart,[raw,chosen,saved,"chart"],'t.press("Clear")')
    empty=run(planner,chosen,out=plan)
    check_projection(read(chosen),empty,[],"derived")
    check_projection(empty,run(scrubber,plan,out=scrub),[],"derived")
    run(inspector,scrub)


if __name__=="__main__":
    for provider in ("Harbor","Fixture","Museum"):
        with tempfile.TemporaryDirectory() as tmp:
            native_trial(Path(tmp),provider)
    print("PASS  independent source, both intermediates, replay and inspector")
