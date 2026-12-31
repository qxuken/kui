"""Native keyboard and button checks in a private copy of the viewer."""
import json
import shutil
from check import exercise
from network import graph, launch_options

args=launch_options().parse_args(["--link","local"])
with graph(args,test=True) as (folder,ps):
    app=folder/"Native"
    shutil.copytree(folder/"Reader1",app)
    options=json.loads((app/"options").read_text())
    del options["test"]
    (app/"options").write_text(json.dumps(options))
    exercise(app, [folder], """
      local function status() return t.eval("model.status") end
      assert(status()=="preview")
      t.key("tab")
      t.key("a")
      assert(status()=="preview")
      t.key("tab")
      t.key("enter")
      t.wait_for(function() return status()=="live" end,2000)
      t.press("100%")
      assert(t.eval("model.data.panel.percent")==100)
      t.resize(620,720)
      t.resize(1100,760)
      t.press("Stop   S")
      assert(status()=="stopped" and t.eval("model.data==nil"))
      t.key("a")
      assert(status()=="stopped")
      t.press("Allow live view")
      t.press("Cut link   D")
      assert(status()=="offline" and t.eval("model.data==nil"))
      t.press("Stop   S")
      assert(status()=="stopped" and t.eval("model.retry==nil"))
    """)
