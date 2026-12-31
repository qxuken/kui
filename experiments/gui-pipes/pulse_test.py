"""A real file, real child publisher and native viewer in a scratch directory."""
import shutil
import tempfile
from pathlib import Path
from check import exercise, HERE

with tempfile.TemporaryDirectory() as directory:
    d=Path(directory)
    app=d/"Pulse"
    app.mkdir()
    for module in ("main.lua","session.lua",".kui-network-watch"):
        shutil.copyfile(HERE/module, app/module)
    data=d/"changing file"
    data.write_bytes(b"")
    exercise(app,[data,"saved"],"""
      local function get(expr) return t.eval(expr) end
      local function status() return get("model.status") end
      local function size()
        return get("model.watch and model.watch.data and model.watch.data[#model.watch.data]")
      end
      local function wait(f) t.wait_for(f,5000) end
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
      t.press("Cut link")
      assert(status()=="offline" and not size())
      t.press("Stop")
      assert(status()=="stopped" and get("model.child==nil"))
      t.press("Watch size")
      wait(function() return size()==3 end)
      assert(get("model.child.pid")~=pid)
      t.eval('kui.fs.remove(kui.args[1])')
      wait(function() return status()=="withdrawn" end)
      assert(not size() and get("model.child==nil"))
    """)
