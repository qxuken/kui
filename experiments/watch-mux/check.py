"""Exercise the real native dashboard and both server failure modes."""
import json
from pathlib import Path
import shutil
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
KUI = HERE.parents[1] / "target/release/kui"

with tempfile.TemporaryDirectory() as tmp:
    app = Path(tmp) / "Lab"
    app.mkdir()
    for module in (".kui-network-watch", "main.lua", "dashboard.lua", "session.lua"):
        shutil.copyfile(HERE / module, app / module)
    (app/"native_test.lua").write_text("""
local t=require("kui.test")
t.it("Independent controls",function()
  t.start({args={"mux","8","0","mixed"}})
  local function wait(expr)
    t.wait_for(function() return t.eval(expr) end,5000)
  end
  t.resize(1024,870)
  wait("model.rows[1].w.status=='live' and model.rows[2].pending~=nil")
  for i=1,4 do t.key("tab") end
  t.key("enter")
  t.frames(3)
  assert(t.eval("model.rows[1].w.status=='stopped' and model.rows[1].w.data==nil"),"keyboard stop")
  t.key("enter")
  t.frames(3)
  assert(t.eval("model.rows[1].opens==2"),"keyboard reopen")
  t.press("Resume 2")
  wait("model.rows[2].pending==nil and model.rows[2].w.ticket>=2")
  t.press("Revoke 2")
  wait("model.rows[2].w.status=='denied' and model.rows[2].w.data==nil")
  t.press("Reopen 1")
  wait("model.rows[1].opens==3 and model.rows[1].w.status=='live'")
  assert(t.eval("model.server:accepted()==1"))
  t.resize(320,540)
  t.frames(3)
  t.press("Drop connection")
  wait("model.server:accepted()==2 and model.rows[1].w.status=='live'")
  assert(t.eval("model.rows[2].opens==1"))
end)
t.it("Book controls on the default session",function()
  t.start({})
  t.resize(1024,870)
  t.wait_for(function() return t.eval("model.rows[3].w.status=='live'") end,5000)
  assert(t.eval("model.client~=nil"))
  for i=1,13 do t.key("tab") end
  t.key("enter")
  t.frames(3)
  assert(t.eval("model.rows[3].w.status=='stopped'"))
  t.key("enter")
  t.frames(3)
  assert(t.eval("model.rows[3].opens==2"))
  t.wait_for(function() return t.eval("model.rows[3].w.status=='live'") end,5000)
  assert(t.eval("model.server:accepted()==1"))
  t.press("Resume 2")
  t.press("Revoke 4")
  t.wait_for(function() return t.eval("model.rows[4].w.status=='denied'") end,5000)
  t.press("Drop connection")
  t.wait_for(function() return t.eval("model.server:accepted()==2 and model.rows[3].w.status=='live'") end,5000)
  assert(t.eval("model.rows[4].opens==1 and model.rows[4].w.data==nil"))
  t.press("End session")
  t.frames(3)
  assert(t.eval("model.signedOut and #model.rows==0"))
end)
t.it("End the authenticated session",function()
  t.start({args={"session","8","0","mixed"}})
  t.resize(320,540)
  t.wait_for(function() return t.eval("model.rows[2].pending~=nil") end,5000)
  t.key("tab")
  t.key("tab")
  t.key("enter")
  t.frames(4)
  assert(t.eval("model.signedOut and not model.pool and not model.server and #model.rows==0"))
end)
t.it("Clean up at the app deadline",function()
  t.start({args={"session","2","0","small"}})
  t.wait_for(function() return t.eval("model.rows[1].w.status=='live'") end,5000)
  t.eval("model.until_ms=0")
  t.wait_for(function() return t.eval("model.signedOut==true") end,2000)
  assert(t.eval("not model.pool and not model.server and #model.rows==0"))
end)
""")
    subprocess.run([KUI,"test",app,"--output",app/"results"],check=True,timeout=65)

    (app/"native_test.lua").unlink()
    shutil.copyfile(HERE/"auth_check.lua",app/"main.lua")
    subprocess.run([KUI,"run",app,"--headless","--no-rename"],check=True,timeout=15)

for mode, action in (("mux","test"),("session","test"),("session","stall")):
    run = subprocess.run([KUI,"run",HERE,"--headless","--no-rename","--",
                          mode,"8","2","mixed","15",action],
                         check=True,timeout=23,capture_output=True,text=True)
    result = json.loads(run.stdout)
    assert result["test"]=="passed"
    print(json.dumps(dict(mode=mode,action=action,**result)))
