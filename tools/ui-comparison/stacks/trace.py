#!/usr/bin/env python3
"""Count live 1–64 byte malloc_history records by nearest named call site.

Run on macOS with both release probes built. The input is an inverted call tree
(allocation first, caller below). A matched frame owns its inclusive count.
Skipping all descendants avoids double-counting nested matches. This is a
diagnostic sample, separate from timings and uninstrumented footprint runs.
"""

import argparse
from collections import Counter
import csv
import os
from pathlib import Path
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[1]

# Rust v0 symbols include crate hashes and name lengths. Match stable fragments
# instead of addresses, instruction offsets, or a specific build's crate hashes.
SITES = {
    "fontdb::FaceInfo::clone": ("fontdb", "FaceInfo", "Clone"),
    "fonts::source::Source::new": ("system5fonts6source", "Source3new"),
    "fonts::by_file": ("system5fonts7by_file",),
    "fonts::install_sources": ("system5fonts15install_sources",),
    "fonts::scan": ("system5fonts4scan",),
    "NSApplication setMainMenu:": ("-[NSApplication setMainMenu:]",),
    "NSWindow initWithContentRect:": ("-[NSWindow initWithContentRect:",),
    "MacMenuBar::apply": ("MacMenuBar5apply",),
    "TextSystem::intern_keyed": ("TextSystem12intern_keyed",),
    "cosmic_text::Buffer::set_text": ("cosmic_text", "Buffer8set_text"),
    "ShapeRunCache::lookup_text": ("ShapeRunCache11lookup_text",),
    "cosmic_text::ShapeWord::build": ("cosmic_text", "ShapeWord5build"),
    "cosmic_text::ShapeSpan::build": ("cosmic_text", "ShapeSpan5build"),
    "cosmic_text::ShapeLine::build": ("cosmic_text", "ShapeLine5build"),
    "wgpu::indirect_validation": ("wgpu_core", "indirect_validation"),
    "gpui::MetalRenderer::create_device": ("MetalRenderer13create_device",),
    "gpui::build_pipeline_state": ("metal_renderer20build_pipeline_state",),
    "gpui::AppleTextSystem": ("AppleTextSystem",),
    "gpui::LineLayoutCache": ("LineLayoutCache",),
    "gpui::MacWindow::open": ("MacWindow4open",),
}


def summarize(lines):
    counts = Counter()
    total = None
    skip = None
    for line in lines:
        body = line.lstrip(" +!:|")
        if not body[:1].isdigit():
            continue
        depth = len(line) - len(body)
        if skip is not None and depth > skip:
            continue
        skip = None
        if "<< TOTAL >>" in body:
            total = int(body.split(" ", 1)[0])
        elif "_R" in body or "-[NSApplication " in body or "-[NSWindow " in body:
            for name, fragments in SITES.items():
                if all(fragment in body for fragment in fragments):
                    counts[name] += int(body.split(" ", 1)[0])
                    skip = depth
                    break
    if not total or not counts or sum(counts.values()) > total:
        raise ValueError("Expected a symbolicated inverted malloc_history tree")
    counts["other"] = total - sum(counts.values())
    counts["total"] = total
    return counts


def sample(probe, scene):
    env = dict(os.environ, SCENE=scene, MallocStackLogging="1")
    with subprocess.Popen([probe], env=env, stdout=subprocess.DEVNULL) as app:
        try:
            time.sleep(3)
            if app.poll() is not None:
                raise RuntimeError(f"{probe} exited before sampling")
            command = [
                "malloc_history", str(app.pid), "-q", "-callTree", "-ignoreThreads",
                "-invert", "-noContent", ".*[1-64]",
            ]
            with subprocess.Popen(
                command, stdout=subprocess.PIPE, text=True, errors="replace"
            ) as trace:
                counts = summarize(trace.stdout)
                if trace.wait():
                    raise RuntimeError("malloc_history failed")
                return counts
        finally:
            app.terminate()


if __name__ == "__main__":
    sys.path.insert(0, str(ROOT))
    from quiet import guarded

    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--before", type=Path, help="Optional previous Kui release")
    for framework in ("kui", "gpui"):
        parser.add_argument(
            "--" + framework, type=Path,
            default=ROOT / framework / "target" / "release" / ("probe-" + framework),
        )
    args = parser.parse_args()
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(["scene", "framework", *SITES, "other", "total"])
    for scene in ("idle", "monitor"):
        for framework, probe in vars(args).items():
            if probe is None:
                continue
            counts = guarded(f"stacks/{framework}/{scene}", lambda _: sample(probe, scene))
            writer.writerow([
                scene, framework, *(counts[k] for k in SITES), counts["other"], counts["total"]
            ])
