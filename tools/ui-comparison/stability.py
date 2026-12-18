"""Run the macOS stability checks without replacing the benchmark executable."""
import argparse
import os
from pathlib import Path
import subprocess
import sys
import tempfile

from overlap.validate import smoke
from wake import measure


def main():
    if sys.platform != "darwin":
        sys.exit("Run from a graphical macOS session.")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", type=Path, help="directory with previous verify and labels binaries")
    args = parser.parse_args()
    baseline = args.baseline.resolve(strict=True) if args.baseline else None
    os.chdir(Path(__file__).resolve().parent)
    # A local profiling override must not silently change the tested path.
    for key in ("KUI_OVERLAP_FRAME", "KUI_NATIVE_METAL", "KUI_ACQUIRE_THREAD",
                "KUI_LOSE_DEVICE", "KUI_FRAME_PACING", "KUI_SMOKE_FRAMES"):
        os.environ.pop(key, None)
    out = Path("kui/target/stability")
    subprocess.run([
        "cargo", "build", "--locked", "--manifest-path", "kui/Cargo.toml",
        "--target-dir", "kui/target", "--profile", "stability",
        "--features", "frame-stats,kui-native/smoke", "--bin", "probe-kui",
        "--example", "wake", "--example", "verify", "--example", "labels",
    ], check=True)
    with tempfile.TemporaryDirectory() as folder:
        subprocess.run(["bash", "menu/check.sh", folder, out], check=True, timeout=60)

    if baseline:
        for name in ("verify", "labels"):
            subprocess.run([sys.executable, f"{name}.py", baseline / name, out / "examples" / name],
                           stdout=subprocess.DEVNULL, check=True, timeout=180)
            print(f"Matched {name} against {baseline}", flush=True)

    os.environ["MTL_DEBUG_LAYER"] = "1"
    for scene in ("idle", "text", "repeat", "queue", "monitor", "scripts", "grid"):
        smoke(out / "probe-kui", {}, scene)
    for settings in (
        {"KUI_OVERLAP_FRAME": "1"},
        {"KUI_ACQUIRE_THREAD": "0"},
        {"KUI_FRAME_PACING": "0"},
        {"KUI_NATIVE_METAL": "0"},
        {"KUI_LOSE_DEVICE": "0.4"},
        {"KUI_LOSE_DEVICE": "0.4", "KUI_NATIVE_METAL": "0"},
        {"KUI_LOSE_DEVICE": "0.4", "KUI_OVERLAP_FRAME": "1"},
    ):
        smoke(out / "probe-kui", settings)
    for mode in ("0", "1"):
        os.environ["KUI_OVERLAP_FRAME"] = mode
        samples = measure(out / "examples/wake")
        print(f"WAKE overlap={mode} received {len(samples)}/50", flush=True)


if __name__ == "__main__":
    main()
