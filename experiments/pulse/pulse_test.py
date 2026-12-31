"""A real file, real child publisher and native viewer in a scratch directory."""
import shutil
import tempfile
from pathlib import Path
import subprocess
import json
import os

HERE=Path(__file__).resolve().parent
KUI=Path(os.getenv("KUI",HERE.parents[1]/"target/release/kui")).resolve()


def exercise(app,args,body):
    spec=",".join(json.dumps(str(a),ensure_ascii=False) for a in args)
    (app/"native_test.lua").write_text(f"""
local t=require("kui.test")
t.it("Watch a file",function()
  t.start({{args={{{spec}}}}})
  {body}
end)
""")
    subprocess.run([KUI,"test",app,"--output",app/"results"],check=True,timeout=30)


with tempfile.TemporaryDirectory() as directory:
    d=Path(directory)
    app=d/"Pulse"
    app.mkdir()
    for module in ("main.lua","session.lua",".kui-network-watch"):
        shutil.copyfile(HERE/module, app/module)
    data=d/"changing file"
    data.write_bytes(b"")
    exercise(app,[data],"""
      local function get(expr) return t.eval(expr) end
      local function status() return get("model.status") end
      local function size()
        return get("model.watch and model.watch.data and model.watch.data[#model.watch.data]")
      end
      local function wait(f) t.wait_for(f,5000) end
      assert(status()=="preview" and get("model.child==nil"))
      t.press("Choose file")
      t.frames(2)
      assert(status()=="preview" and get("model.child==nil"))
      t.press("Watch size")
      wait(function() return size()==0 end)
      local pid=get("model.child.pid")
      t.press("B")
      assert(get("model.unit")==1)
      t.eval('kui.fs.write(kui.args[1],"hello")')
      wait(function() return size()==5 end)
      t.eval('kui.fs.write(kui.args[1],"abc")')
      wait(function() return size()==3 end)
      wait(function() return get("model.watch.ticket")>=5 end)
      assert(get("#model.watch.data")==3)
      local turn=get("model.turn")
      local link={kind="link",turn=turn,generation=get("model.watch.generation")}
      local expected=(get("model.link")+1)%3
      t.dispatch(link)
      t.dispatch(link)
      assert(get("model.link")==expected and get("model.watch.link")==expected)
      t.dispatch({kind="drop",drop={phase="drop",paths={get("kui.args[1]")}}})
      assert(status()=="preview" and get("model.child==nil"))
      t.dispatch({event="files",tag="pulse."..turn,files={paths={"/stale"}}})
      t.dispatch({kind="start",turn=turn})
      assert(status()=="preview" and get("model.child==nil"))
      t.press("Watch size")
      wait(function() return size()==3 end)
      t.press("Cut link")
      assert(status()=="offline" and not size())
      t.press("Stop")
      assert(status()=="stopped" and get("model.child==nil"))
      t.press("Watch size")
      wait(function() return size()==3 end)
      assert(get("model.child.pid")~=pid)
      t.eval("model.child:kill()")
      wait(function() return status()=="unavailable" end)
      assert(not size())
      t.press("Watch size")
      wait(function() return size()==3 end)
      t.eval('kui.fs.remove(kui.args[1])')
      wait(function() return status()=="withdrawn" end)
      assert(not size() and get("model.child==nil"))
    """)
