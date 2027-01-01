"""Fault injection at the frozen producer and derived panel interfaces."""
from pathlib import Path
import tempfile
import subprocess
import sys

from check import exercise
from run import HERE, stage


MUTATE = """
local function change(expr,skip)
  t.eval('(function() local path=kui.args[1] local e=kui.json.decode(kui.fs.read(path)) '
    ..expr..' kui.fs.write(path,kui.json.encode(e)) end)()')
  if not skip then t.dispatch({kind="pipe_poll"}) end
end
local function pub()
  return t.eval('kui.json.decode(kui.fs.read(kui.args[3]))')
end
"""


def main(d):
    raw,out=d/"source",d/"out"
    provider=d/"source.lua"
    provider.write_text("""
return {sample=function(n,start)
  if n==2 then error("sample failed") end
  local value={issuer="lab",dataset=n==4 and "other" or "test",rows={
    {id="a",category="item",label="zero",ms=0,bytes=0},
    {id="b",category="item",label="unknown",ms=0},
    {id="c",category="item",label="known",ms=0,bytes=15}}}
  if n==3 then value.extension=true end
  return value
end}
""")
    source=stage(d,"Faulty",HERE/"producer.lua",{"provider":provider})
    exercise(source,[raw,"first"],"""
      local function read() return t.eval('kui.json.decode(kui.fs.read(kui.args[1]))') end
      local first=read()
      assert(first.cut.revision=="1")
      for i=2,4 do
        t.dispatch({kind="pipe_poll"})
        assert(not read().cut and read().status=="unavailable")
      end
      t.dispatch({kind="pipe_poll"})
      local e=read()
      assert(e.stream~=first.stream and e.cut.dataset=="test" and e.cut.epoch=="first" and e.cut.revision=="5")
    """)
    inspector=stage(d,"Inspector",HERE/"host.lua",{"consumer":HERE/"inspect.lua"})
    exercise(inspector,[raw,"source"],"""
      local texts={}
      for _,node in ipairs(t.nodes()) do if node.text then texts[node.text]=true end end
      assert(texts["0 B"] and texts["Unknown size"] and texts["15 B"])
    """)
    control=stage(d,"Chart",HERE/"chart.lua",{"brush":HERE/"brush.lua"})
    exercise(control,[raw,out,d/"copy","brush"],MUTATE+"""
      local function stream() return t.eval('kui.json.decode(kui.fs.read(kui.args[2])).stream') end
      t.press("Save copy")
      local a=stream()
      change('e.stream="another"')
      local b=stream()
      assert(a~=b)
      t.press("Recall")
      assert(b~=stream())
    """)
    panel=stage(d,"Scrubber",HERE/"host.lua",{"consumer":HERE/"new-sink/panel.lua"})
    exercise(panel,[raw,"source"],"""
      t.key("tab") t.key("enter")
      assert(t.model().state.anchor)
    """)
    exercise(panel,[raw,"selection"],MUTATE+"""
      local function caption(label)
        for _,node in ipairs(t.nodes()) do
          if node.text and node.text:find(label,1,true) then return true end
        end
        return false
      end
      change('e.origin="fixed"')
      assert(caption("Pinned window"))
      change('e.origin="saved"')
      assert(caption("Saved copy") and not caption("Pinned window"))
      change('e.origin=nil')
      assert(not caption("Saved copy"))
    """)
    exercise(panel,[raw,"saved",out,"via","stage1","saved"],MUTATE+"""
      t.press("Pause output")
      local texts={}
      for _,node in ipairs(t.nodes()) do
        if node.text and node.text:find("Saved copy",1,true) then texts.copy=true end
      end
      assert(texts.copy)
      change('e.cut.revision="18" e.cut.rows=kui.json.array({})')
      t.press("Resume output")
      assert(#pub().cut.rows==3)
    """)
    exercise(inspector,[out,"stage1","","","","saved","Reader 1"],"""
      local copy=false
      for _,n in ipairs(t.nodes()) do
        if n.text and n.text:find("Saved copy",1,true) then copy=true end
      end
      assert(copy and #t.model().cut.rows==3)
    """)
    exercise(source,[raw,"first"],"assert(t.model().seq==1)")
    exercise(panel,[raw,"source",out,"via","stage1"],MUTATE+"""
      t.press("Hold")
      local id=t.model().state.anchor
      local first=pub()
      change('e.cut.revision="2" e.cut.rows[2].bytes=17')
      assert(pub().cut.rows[2].bytes==17 and pub().cut.revision~=first.cut.revision)
      change('e.cut.revision="3" table.remove(e.cut.rows,1)')
      assert(#pub().cut.rows==0 and t.model().state.anchor==id)
      change('e.cut.revision="4" table.insert(e.cut.rows,1,{id="a",label="zero",category="item",ms=0,bytes=0})')
      assert(#pub().cut.rows==3 and t.model().state.anchor==id)
      change('e.stream="restarted"')
      assert(not t.model().state.anchor and pub().stream~=first.stream)
      t.press("Pause output")
      t.dispatch({kind="pipe_pause",paused=true,control=0})
      assert(t.model().paused and pub().status=="stopped")
      change('e.cut=nil',true)
      t.press("Resume output")
      assert(not pub().cut and not t.model().cut)
    """)
    # A provider that exits cleanly after its first publication still breaks live shots.
    exiting=d/"exiting.lua"
    exiting.write_text("""
kui.timer.after(100,function() kui.exit(0) end)
return {sample=function() return {issuer="a",dataset="b",rows={}} end}
""")
    shot=subprocess.run([sys.executable,"-B",HERE/"run.py","--input","source","--producer",exiting,
                         "--shot-dir",d/"shots"],capture_output=True,timeout=15)
    assert shot.returncode!=0 and b"Screenshot failed" in shot.stderr,shot
    print("PASS  invalid sources, correction, Hold, loss, replay, resume race and native size labels")


if __name__=="__main__":
    with tempfile.TemporaryDirectory() as folder:
        main(Path(folder))
