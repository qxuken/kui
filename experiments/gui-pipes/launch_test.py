"""Smoke tests for event startup failure and polling fallback."""
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

from run import HERE, ROOT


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


if __name__=="__main__":
    with tempfile.TemporaryDirectory() as folder:
        main(Path(folder))
