"""Native new-row pipeline with byte-for-byte existing consumer modules."""
import json
from pathlib import Path
import tempfile

from check import exercise
from run import HERE, stage


def main(d):
    raw,mapped,chosen,picks,saved=(d/name for name in ["raw","mapped","chosen","picks","saved"])
    source=stage(d,"Museum",HERE/"producer.lua",{"provider":HERE/"new-source/source.lua"})
    mapper=stage(d,"Mapper",HERE/"transform.lua",{"mapper":HERE/"by_specimen.lua"})
    chart=stage(d,"Chart",HERE/"chart.lua",{"brush":HERE/"brush.lua"})
    def panel(name,path):
        return stage(d,name,HERE/"host.lua",{"consumer":HERE/path})
    planner=panel("Planner","holdout/panel.lua")
    scrubber=panel("Scrubber","new-sink/panel.lua")
    reader=panel("Reader","inspect.lua")
    exercise(source,[raw,"first"],"assert(t.model().seq==1)")
    exercise(mapper,[raw,mapped,"map1","live"],"""
      local function replace(expr)
        t.eval('(function() local p=kui.args[1] local e=kui.json.decode(kui.fs.read(p)) '
          ..expr..' kui.fs.write(p,kui.json.encode(e)) end)()')
        t.dispatch({kind="pipe_poll"})
      end
      replace('e.stream="offline"')
      local first=t.model()
      assert(first.result.dataset=="specimens" and #first.result.rows==7)
      replace('e.at=os.time()-10')
      assert(not t.model().result and t.model().status=="offline")
      replace('e.at=os.time()')
      assert(t.model().result.epoch==first.result.epoch and t.model().session~=first.session)
      replace('e.cut.epoch="second"')
      assert(t.model().result.epoch~=first.result.epoch)
      replace('e.cut.revision="3" e.cut.rows[1].id="foreign"')
      assert(not t.model().result and t.model().status=="unavailable")
      replace('e.cut.revision="4" e.cut.rows=kui.json.array({})')
      assert(#t.model().result.rows==0)
    """)
    exercise(source,[raw,"first"],"")
    exercise(mapper,[raw,mapped,"map1","live"],"")
    c=json.loads(mapped.read_text())["cut"]
    assert c["path"]=="origin/herbarium/captures/first/first.1/specimens:1"
    assert c["coverage"]=="partial" and c["issuer"]=="local.transform"
    exercise(chart,[mapped,chosen,saved,"chart"],"""
      assert(#t.model().output.rows==7)
      t.press("Save copy")
      t.press("Clear")
      t.press("Recall")
      assert(#t.model().output.rows==7)
    """)
    assert json.loads(chosen.read_text())["cut"]["rows"]==c["rows"]
    exercise(planner,[chosen,"selection",picks,"plan","stage1"],"""
      local m=t.model()
      assert(m.state.unknown==5 and m.state.limit==49539605)
      assert(#m.result.rows==1 and m.result.rows[1].id=="A004")
      t.press("100%")
      assert(#t.model().result.rows==2 and t.model().state.used==99079210)
    """)
    exercise(reader,[picks,"stage1"],"""
      local seen={}
      for _,n in ipairs(t.nodes()) do if n.text then seen[n.text]=true end end
      assert(seen.A002 and seen.A004 and seen["49632200 B"] and seen["49447010 B"])
    """)
    exercise(scrubber,[mapped,"source",picks,"hold","stage1"],"""
      local function replace(expr)
        t.eval('(function() local p=kui.args[1] local e=kui.json.decode(kui.fs.read(p)) '
          ..expr..' kui.fs.write(p,kui.json.encode(e)) end)()')
        t.dispatch({kind="pipe_poll"})
      end
      for _=1,6 do t.press("Previous") end
      assert(t.model().result.rows[1].id=="A001")
      replace('local r=table.remove(e.cut.rows,1) r.ms=e.cut.rows[6].ms+1 r.bytes=17 '
         ..'r.label="rescan" e.cut.rows[7]=r e.cut.revision="21"')
      assert(t.model().result.rows[1].id=="A001" and t.model().result.rows[1].bytes==17)
      local restored=t.eval('kui.fs.read(kui.args[1])')
      replace('table.remove(e.cut.rows) e.cut.revision="22"')
      assert(#t.model().result.rows==0)
      replace('e=kui.json.decode('..string.format("%q",restored)..') e.cut.revision="23"')
      assert(t.model().result.rows[1].id=="A001")
    """)
    # A group formed after the scrubber must not include batch 6.
    exercise(scrubber,[raw,"source",chosen,"moment","stage1"],"")
    exercise(mapper,[chosen,mapped,"map2","live"],"")
    subset=json.loads(mapped.read_text())["cut"]["rows"]
    assert len(subset)==1 and subset[0]["id"]=="A006"
    assert "1/3 sized here" in subset[0]["label"] and "≥24854556 B" in subset[0]["label"]
    exercise(planner,[mapped,"map2"],"assert(t.model().state.unknown==1 and #t.model().state.picks==0)")
    # Malformed modules cannot smuggle inherited or duplicate fields into the spool.
    (mapper/"mapper.lua").write_text("""
return {dataset="inherited",transform=function(c)
  return {setmetatable({}, {__index=c.rows[1]})}
end}
""")
    exercise(mapper,[raw,mapped,"bad","live"],'assert(t.model().status=="unavailable")')
    print("PASS  native map, identity, outage, chart replay, planner, reader and same-label Hold")


if __name__=="__main__":
    with tempfile.TemporaryDirectory() as tmp:
        main(Path(tmp))
