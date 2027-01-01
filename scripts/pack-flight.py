"""Build a surface-only prototype archive. No runner metadata or guest Lua."""
from pathlib import Path
import subprocess
import sys
import tempfile
import zipfile

src = Path(__file__).resolve().parents[1] / "examples/wasm/solar-shift"
out = Path(sys.argv[1]) if len(sys.argv) > 1 else Path("target/wasm-demo")
out.mkdir(parents=True, exist_ok=True)
with tempfile.TemporaryDirectory() as tmp:
    binary = Path(tmp) / "guest.wasm"
    subprocess.run(
        [
            "rustc", "--edition=2024", "--target=wasm32-unknown-unknown",
            "--crate-type=cdylib", "-Copt-level=s", "-Cpanic=abort", "-Cstrip=symbols",
            src / "guest.rs", "-o", binary,
        ],
        check=True,
    )
    path = out / "solar-shift-wasm.kui"
    with zipfile.ZipFile(path, "w") as pack:
        for member in (src / "surface.json", binary):
            info = zipfile.ZipInfo("app/" + member.name)
            pack.writestr(info, member.read_bytes(), compress_type=zipfile.ZIP_DEFLATED)
    print(path)
