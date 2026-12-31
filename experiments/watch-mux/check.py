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
""")
    subprocess.run([KUI,"test",app,"--output",app/"results"],check=True,timeout=30)

for action in ("test","stall"):
    run = subprocess.run([KUI,"run",HERE,"--headless","--no-rename","--",
                          "mux","8","2","mixed","15",action],
                         check=True,timeout=23,capture_output=True,text=True)
    result = json.loads(run.stdout)
    assert result["test"]=="passed"
    print(json.dumps(dict(action=action,**result)))
