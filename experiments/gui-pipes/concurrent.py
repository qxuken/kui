"""Exercise real IPC in four concurrent Kui processes. Test taps observe model updates."""
from contextlib import ExitStack
import json
from pathlib import Path
import subprocess
import tempfile
import time

from run import HERE, ROOT, HARBOR, stage

CHART = """
require("chart")
local command=kui.args[6]
local timer=kui.timer.every(25,function()
  if kui.fs.exists(command) then
    local event=kui.json.decode(kui.fs.read(command))
    kui.fs.rename(command,command..".seen")
    kui.dispatch(event)
  end
end)
"""

READER = """
require("host")
local step=update
local path=kui.args[1].."."..kui.args[2]
function update(e)
  step(e)
  local c=model.cut
  local sample={cut=c,status=model.status,focus=model.state and model.state.focus}
  kui.fs.write(path..".next",kui.json.encode(sample))
  kui.fs.rename(path..".next",path)
end
"""


def main():
    with ExitStack() as stack:
        d = Path(stack.enter_context(tempfile.TemporaryDirectory()))
        raw,selected,saved,cmd = (d/s for s in ("raw","selected","saved","cmd"))

        def run(role, entry, modules, *args):
            app = stage(d,role,entry,modules)
            proc = subprocess.Popen([ROOT/"target/release/kui","run",app,"--headless","--",*args])
            def close():
                if proc.poll() is None:
                    proc.kill()
                proc.wait(timeout=4)
            stack.callback(close)
            return proc

        source = run("Source",HERE/"source.lua",{"harbor":HARBOR/"main.lua","view":HARBOR/"view.lua"},
                     d,"test",raw,"18")
        (d/"driver.lua").write_text(CHART)
        run("Selector",d/"driver.lua",{"chart":HERE/"chart.lua","brush":HERE/"brush.lua"},
            raw,selected,saved,"test","session",cmd)
        (d/"tap.lua").write_text(READER)
        taps = [d/"selected.reader0", d/"selected.reader1"]
        for i,module in enumerate(["inspect.lua","holdout/panel.lua"]):
            run("Reader"+str(i),d/"tap.lua",{"host":HERE/"host.lua","consumer":HERE/module},
                selected,"reader"+str(i))

        def both(predicate):
            end=time.monotonic()+9
            observations=[]
            while time.monotonic()<end:
                if all(path.exists() for path in taps):
                    observations=[json.loads(path.read_text()) for path in taps]
                    x,y=observations
                    if x.get("cut")==y.get("cut") and all(map(predicate,observations)):
                        return y
                time.sleep(.015)
            raise AssertionError(observations)

        def send(kind):
            assert not cmd.exists()
            tmp=d/"event"
            tmp.write_text(json.dumps({"kind":kind}))
            tmp.replace(cmd)

        def eight(sample):
            return len(sample.get("cut",{}).get("rows",[]))==8

        start=both(eight)["cut"]
        both(lambda s: eight(s) and s["cut"]["revision"]!=start["revision"])
        send("pin")
        fixed=both(lambda s: eight(s) and "/fixed:" in s["cut"]["path"])
        assert fixed["focus"].split("/")[-1] in [r["id"] for r in fixed["cut"]["rows"]]
        send("save")
        deadline=time.monotonic()+3
        while not saved.exists():
            assert time.monotonic()<deadline
            time.sleep(.02)
        source.kill()
        source.wait(timeout=4)
        time.sleep(4.2)
        assert both(eight)==fixed
        send("recent")
        both(lambda s:s.get("status")=="offline")
        send("recall")
        assert both(eight)["cut"]["rows"]==fixed["cut"]["rows"]
        send("clear")
        empty=both(lambda s:s.get("cut",{}).get("rows")==[])
        assert not empty.get("focus")
        send("stop")
        both(lambda s:s.get("status")=="stopped")
        print("PASS  concurrent readers agree on live, pinned, killed source, offline, recall, empty and stopped")


if __name__=="__main__":
    main()
