"""Smoke tests for event startup failure and polling fallback."""
from pathlib import Path
import os
import shutil
import signal
import time
import subprocess
import sys
import tempfile

from run import HERE, ROOT, stage


def main(d):
    local=d/"runner"
    local.mkdir()
    for name in ("run.py","bridge.lua","producer.lua","pipe.lua","host.lua","fixture.lua","inspect.lua"):
        shutil.copyfile(HERE/name,local/name)
    (local/"watch_file.py").write_text("raise SystemExit(2)")
    cmd=[sys.executable,"-B",local/"run.py","--kui",ROOT/"target/release/kui",
         "--input","source","--producer",local/"fixture.lua","--shot-dir",d/"shots"]
    broken=subprocess.run([*cmd,"--delivery","events"],capture_output=True,timeout=10)
    assert broken.returncode!=0 and b"delivery helper unavailable" in broken.stderr,broken
    subprocess.run([*cmd,"--delivery","poll"],check=True,timeout=10)
    print("PASS  broken watcher cannot pass event screenshots, polling still starts")


def native(d):
    runner=ROOT/"target/release/kui"
    (d/"ordinary.lua").write_text("""
function init()
  assert(not kui.__pipe_watch and not kui.__pipe_post)
  local ok,err=pcall(require("bridge").write,kui.args[1],nil,"x","stopped")
  assert(not ok and tostring(err):find("delivery poll"))
  kui.fs.write("checked","yes")
  kui.exit(0)
  return {}
end
function update() end
function view() return column{} end
""")
    app=stage(d,"Ordinary",d/"ordinary.lua",{},"native")
    (app/".kui-native-pipes").unlink()
    subprocess.run([runner,"run",app,"--headless","--",d/"unpublished"],check=True,timeout=6)
    assert (app/"checked").exists() and not (d/"unpublished").exists()
    print("PASS  ordinary app lacks native hooks, missing hooks fail before rename")

    # Keep all panels headless. exec preserves the runner PID seen by run.py.
    wrapper=d/"headless"
    wrapper.write_text(f"""#!{sys.executable}
import os,sys
a=sys.argv[1:]
if "--headless" not in a:
    a.insert(a.index("--"),"--headless")
os.execv({str(runner)!r},[{str(runner)!r}]+a)
""")
    wrapper.chmod(0o700)
    def children(pid):
        return [int(n) for n in subprocess.run(["pgrep","-P",str(pid)],capture_output=True,text=True).stdout.split()]
    def alive(pid):
        try:
            os.kill(pid,0)
            return True
        except ProcessLookupError:
            return False
    for mode in ("events","native"):
        p=subprocess.Popen([sys.executable,"-B",HERE/"run.py","--kui",wrapper,"--workspace",d,
                            "--producer",HERE/"fixture.lua","--delivery",mode])
        try:
            end=time.monotonic()+6
            while time.monotonic()<end:
                procs=children(p.pid)
                helpers=[h for r in procs for h in children(r)]
                if len(procs)==3 and len(helpers)==(2 if mode=="events" else 0):
                    break
                time.sleep(.05)
            else:
                raise AssertionError((procs,helpers))
        finally:
            p.terminate()
            if p.poll() is None:
                p.terminate()
            assert p.wait(timeout=10)==128+signal.SIGTERM,(mode,p.returncode)
        for _ in range(50):
            if not any(alive(pid) for pid in procs+helpers):
                break
            time.sleep(.05)
        assert not any(alive(pid) for pid in procs+helpers)
    # Interrupt startup from the first child, before its output is ready.
    wrapper.write_text(f"""#!{sys.executable}
import os, signal, time
with open({str(d/"started")!r},"w") as log:
    log.write(str(os.getpid()))
os.kill(os.getppid(),signal.SIGTERM)
time.sleep(5)
""")
    p=subprocess.run([sys.executable,"-B",HERE/"run.py","--kui",wrapper,
                      "--workspace",d,"--producer",HERE/"fixture.lua"],timeout=8)
    assert p.returncode==128+signal.SIGTERM and not alive(int((d/"started").read_text()))
    print("PASS  TERM only the launcher, no orphan runners or helpers, same workspace reopened")


if __name__=="__main__":
    with tempfile.TemporaryDirectory() as folder:
        main(Path(folder))
        native(Path(folder))
