"""Drive actual native Kit actions across three isolated runner invocations."""
import json
import subprocess
import tempfile
from pathlib import Path

from run import HERE, ROOT, HARBOR, stage

KUI = ROOT/"target/release/kui"


def exercise(app, args, test):
    params = ",".join(json.dumps(str(a)) for a in args)
    (app/"native_test.lua").write_text(f"""
local t=require("kui.test")
t.it("{app.name}", function()
  t.start({{args={{{params}}}}})
  {test}
end)
""")
    subprocess.run([KUI, "test", app, "--output", app/"results"], check=True, timeout=20)


def main():
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        raw, selected, saved = (folder/k for k in ("raw", "selected", "saved"))
        source = stage(folder,"Harbor",HERE/"source.lua",{"harbor": HARBOR/"main.lua","view":HARBOR/"view.lua"})
        chart = stage(folder,"Chart",HERE/"chart.lua",{"brush":HERE/"brush.lua"})
        exercise(source,[folder,"abc",raw,"35"],"""
          t.press("Scan now")
          assert(t.model().serial==38)
        """)
        events = json.loads(raw.read_text())["cut"]["rows"]
        assert len(events)==32
        exercise(chart,[raw,selected,saved,"scope"],"""
          local function n() return #t.model().output.rows end
          assert(n()==8)
          t.click("barharbor.local/activity/abc/0000000000000038")
          assert(n()==7 and t.model().mode=="fixed")
          t.press("Save copy")
          t.press("Clear")
          assert(n()==0)
          t.press("Follow 8")
          assert(n()==8)
          t.press("Stop output")
          assert(t.model().output==nil)
          t.press("Recall")
          assert(n()==7 and t.model().mode=="saved")
        """)
        for path in [saved,selected]:
            payload = json.loads(path.read_text())["cut"]
            assert payload["rows"] == events[-8:-1]
            assert payload["coverage"]=="partial" and payload["epoch"]=="abc"
        print("PASS  real Harbor tail → bar click → save, clear, follow, stop, recall → exact 7 rows")
        for name, module in [("Inspector",HERE/"inspect.lua"),("Holdout",HERE/"holdout/panel.lua")]:
            host = stage(folder,name,HERE/"host.lua",{"consumer":module})
            for path, route, count in [(raw,"source",32),(selected,"selection",7),(saved,"saved",7)]:
                exercise(host,[path,route],f"""
                  assert(#t.model().cut.rows=={count})
                  assert(t.model().cut.rows[1].id=="{events[-8 if count==7 else 0]['id']}")
                """)

            if name=="Holdout":
                exercise(host,[saved,"saved"],"""
                  t.press("100%")
                  assert(#t.model().state.picks==7)
                  local old=t.model().state.focus
                  t.press("Next pick")
                  assert(old~=t.model().state.focus)
                  t.press("0%")
                  assert(#t.model().state.picks==0)
                """)
            # Drive a running host through re-publications without resetting its process.
            live = folder/"live"
            live.write_bytes(saved.read_bytes())
            exercise(host,[live,"selection"],"""
              local function change(expr)
                t.eval('(function() local path=kui.args[1] local e=kui.json.decode(kui.fs.read(path)) '
                  ..expr..' kui.fs.write(path,kui.json.encode(e)) end)()')
                t.dispatch({kind="pipe_poll"})
              end
              assert(#t.model().cut.rows==7)
              change('e.cut.revision="8" e.cut.rows=kui.json.array({})')
              assert(#t.model().cut.rows==0)
              change('e.cut.contract="incompatible"')
              assert(not t.model().state and not t.model().cut)
              change('e.cut.contract="ops.example/occurrences@1"')
              assert(t.model().state and #t.model().cut.rows==0)
              change('e.at=os.time()-10')
              assert(t.model().status=="offline" and not t.model().state)
              change('e.at=os.time() e.cut=nil')
              assert(t.model().status=="stopped" and not t.model().state)
            """)

if __name__ == "__main__":
    main()
