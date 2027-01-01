"""Drive actual native Kit actions in isolated runner processes."""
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
  local args={{{params}}}
  if args[2]~="saved" and kui.fs.stat(args[1]) and kui.fs.stat(args[1]).file then
    local e=kui.json.decode(kui.fs.read(args[1]))
    e.at=os.time()
    kui.fs.write(args[1],kui.json.encode(e))
  end
  t.start({{args=args}})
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
        assert len({r["ms"] for r in events[:-1]})==1
        assert events[-1]["ms"]>=events[-2]["ms"]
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
          t.press("Stop selection")
          assert(t.model().output==nil)
          t.press("Recall")
          assert(n()==7 and t.model().mode=="saved")
        """)
        scratch=folder/"scratch"
        scratch.write_bytes(raw.read_bytes())
        exercise(chart,[scratch,folder/"status",saved,"new"],"""
          local function age(delta)
            t.eval('(function() local path=kui.args[1] local e=kui.json.decode(kui.fs.read(path)) '
              ..'e.at=os.time()+'..delta..' kui.fs.write(path,kui.json.encode(e)) end)()')
            t.dispatch({kind="pipe_poll"})
          end
          age(-10)
          assert(not t.model().output and t.eval('kui.json.decode(kui.fs.read(kui.args[2])).status')=="offline")
          age(0)
          assert(#t.model().output.rows==8)
          t.dispatch({kind="stop"})
          t.key("tab") t.key("enter")
          assert(t.model().mode=="recent")
          local function peak(rows,expected)
            t.eval('(function() local path=kui.args[1] local e=kui.json.decode(kui.fs.read(path)) '
              ..'e.cut.revision=tostring(tonumber(e.cut.revision)+1) e.cut.rows='..rows..
              ' kui.fs.write(path,kui.json.encode(e)) end)()')
            t.dispatch({kind="pipe_poll"})
            for _,v in ipairs(t.nodes()) do if v.text==expected then return end end
            error(expected)
          end
          peak('kui.json.array({})',"No measurements")
          peak('{{id="1",category="A",label="one",ms=0}}',"No measurements")
          peak('{{id="1",category="A",label="one",ms=0,bytes=0}}',"Peak  0 B")
          peak('{{id="1",category="A",label="one",ms=0,bytes=4}}',"Peak  4 B")
          local function path(value)
            t.eval('(function() local path=kui.args[1] local e=kui.json.decode(kui.fs.read(path)) '
              ..'e.cut.revision=tostring(tonumber(e.cut.revision)+1) e.cut.path="'..value..'" '
              ..'kui.fs.write(path,kui.json.encode(e)) end)()')
            t.dispatch({kind="pipe_poll"})
          end
          path(string.rep("x",384))
          assert(not t.model().output and t.model().note)
          local serial=t.model().serial
          t.dispatch({kind="pipe_poll"})
          assert(t.model().serial==serial and t.model().stream=="unavailable")
          path("monitor")
          assert(not t.model().note and #t.model().output.rows==1)
        """)
        for path in [saved,selected]:
            payload = json.loads(path.read_text())["cut"]
            assert payload["rows"] == events[-8:-1]
            assert payload["coverage"]=="partial" and payload["epoch"]=="abc"
        print("PASS  real Harbor tail → bar click → save, clear, follow, stop, recall → exact 7 rows")
        for name, module in [("Inspector",HERE/"inspect.lua"),("Holdout",HERE/"holdout/panel.lua")]:
            host = stage(folder,name,HERE/"host.lua",{"consumer":module})
            for path, route, count in [(raw,"source",32),(selected,"selection",7),(saved,"saved",7)]:
                visible = ""
                if count==7 and name=="Inspector":
                    visible = """
                      local i=31
                      for _,node in ipairs(t.nodes()) do
                        if node.text and node.text:match("^%d+$") then
                          assert(node.text==string.format("%016d",i))
                          i=i+1
                        end
                      end
                      assert(i==38)
                    """
                if count==7 and name=="Holdout":
                    visible = """
                      t.press("100%")
                      for i=31,38 do
                        local id=string.format("%016d",i==38 and 31 or i)
                        local found=false
                        for _,node in ipairs(t.nodes()) do
                          if node.text and node.text:find("ID  "..id,1,true) then found=true end
                        end
                        assert(found,"missing pick "..id)
                        t.press("Next pick")
                      end
                    """
                exercise(host,[path,route],f"""
                  assert(#t.model().cut.rows=={count})
                  assert(t.model().cut.rows[1].id=="{events[-8 if count==7 else 0]['id']}")
                """+visible)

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
              local stale={kind="pipe_event",generation=t.model().generation,event={kind="budget",percent=100}}
              change('e.at=os.time()-10')
              change('e.at=os.time()')
              assert(t.model().generation~=stale.generation)
              t.dispatch(stale)
              if t.model().state.percent then
                assert(t.model().state.percent==50)
                stale.generation=t.model().generation
                t.dispatch(stale)
                assert(t.model().state.percent==100)
              end
              change('e.cut.revision="8" e.cut.rows=kui.json.array({})')
              assert(#t.model().cut.rows==0)
              local original=t.eval('kui.fs.read(kui.args[1])')
              for _,bad in ipairs({"{}","[null]"}) do
                local broken=original:gsub('"rows":%[%]', '"rows":'..bad)
                assert(broken~=original)
                t.eval('kui.fs.write(kui.args[1],'..string.format("%q",broken)..')')
                t.dispatch({kind="pipe_poll"})
                assert(not t.model().cut and t.model().status=="unavailable")
                t.eval('kui.fs.write(kui.args[1],'..string.format("%q",original)..')')
                t.dispatch({kind="pipe_poll"})
                assert(#t.model().cut.rows==0)
              end
              change('e.cut.contract="incompatible"')
              assert(not t.model().state and not t.model().cut)
              change('e.cut.contract="ops.example/occurrences@1"')
              assert(t.model().state and #t.model().cut.rows==0)
              change('e.at=os.time()-10')
              assert(t.model().status=="offline" and not t.model().state)
              change('e.at=os.time() e.cut=nil')
              assert(t.model().status=="stopped" and not t.model().state)
            """)

        # Close all live writers and remove both original streams. A new chart
        # can publish a strict subset from the saved copy without the producer.
        raw.unlink()
        selected.unlink()
        archive=json.loads(saved.read_text())
        archive["at"]=1
        saved.write_text(json.dumps(archive, ensure_ascii=False, separators=(",",":")))
        exercise(chart,[raw,selected,saved,"second"],"""
          assert(not t.model().input)
          t.press("Recall")
          t.click("barharbor.local/activity/abc/0000000000000036")
        """)
        nested=json.loads(selected.read_text())["cut"]
        assert nested["rows"]==[e for e in events[-8:-1] if int(e["id"])!=36]
        assert nested["path"]==archive["cut"]["path"]+"/fixed:"+archive["cut"]["revision"]
        assert nested["coverage"]=="partial"
        exercise(folder/"Inspector",[selected,"selection"],"""
          local ids={}
          for _,node in ipairs(t.nodes()) do
            if node.text and node.text:match("^%d+$") then ids[#ids+1]=tonumber(node.text) end
          end
          assert(table.concat(ids,",")=="31,32,33,34,35,37")
        """)
        exercise(folder/"Holdout",[saved,"saved"],"""
          assert(#t.model().cut.rows==7 and t.model().cut.path=="monitor/fixed:38")
          t.eval('kui.fs.write(kui.args[1],"replaced")')
          t.dispatch({kind="pipe_poll"})
          assert(#t.model().cut.rows==7)
        """)
        print("PASS  offline archive → second chart → inspector, six ordered IDs, partial coverage and lineage")


if __name__ == "__main__":
    main()
