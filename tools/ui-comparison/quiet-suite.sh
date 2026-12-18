#!/bin/bash
# Run from tools/ui-comparison on a Mac with the 120 Hz display awake.
# Prepare the binary paths as documented in README.md. Independent stages
# can be repeated by passing their name as the second argument.
set -euo pipefail
out=${1:?Pass an output directory}
stage=${2:-all}
mkdir -p "$out"
export KUI_QUIET_LOG="$out/audit.csv"
current=kui/target/release
gpui=gpui/target/release/probe-gpui

summarize() {
  python3 summary.py --profile <"$out/$1.jsonl" >"$out/$1.csv"
  python3 cadence.py <"$out/$1.jsonl" >"$out/$1-cadence.csv"
}
run_stage() {
  echo "$(date) $1" >&2
  case "$1" in
    headless)
      python3 verify.py "$previous/examples/verify" "$current/examples/verify" >"$out/verify.csv"
      python3 labels.py "$previous/examples/labels" "$current/examples/labels" >"$out/labels.csv"
      ;;
    desktop)
      python3 suite.py "$before" --out "$out/screenshots" >"$out/suite.jsonl"
      summarize suite
      ;;
    text|load)
      if [[ "$1" == text ]]; then scenes=(text repeat); else scenes=(monitor grid); fi
      python3 compare.py "$before" "$current/probe-kui" "$gpui" --scenes "${scenes[@]}" --duration 3 >"$out/$1.jsonl"
      summarize "$1"
      ;;
    paired)
      KUI_QUIET_LOG="$out/paired-audit.csv" python3 paired.py "$before" "$current/probe-kui" >"$out/paired.jsonl"
      summarize paired
      ;;
    presentation)
      python3 presentation/trace.py run "$first/kui/target/release/probe-kui" "$second/kui/target/release/probe-kui" "$trace_gpui" --frames "$out/frames.csv" >"$out/presentation.csv"
      python3 presentation/analyze.py --late "$out/gaps.csv" <"$out/frames.csv" >"$out/pooled.csv"
      ;;
    phases)
      python3 wake.py "$previous/examples/wake" "$instrumented/examples/wake" >"$out/wake.csv"
      for scene in text repeat monitor; do
        python3 phases.py --scene "$scene" "$previous/probe-kui" "$instrumented/probe-kui" >"$out/$scene-phases.csv"
      done
      ;;
    memory)
      for scene in monitor idle text; do
        python3 memory.py --heap-out "$out/$scene-heap.csv" --scene "$scene" "$before" "$current/probe-kui" "$gpui" >"$out/$scene-memory.csv"
      done
      ;;
    stacks) python3 stacks/trace.py --before "$before" >"$out/attribution.csv" ;;
    rss) python3 rss/idle.py --before "$before" --eager --rounds 4 >"$out/rss.csv" ;;
    *) echo "Unknown stage $1" >&2; exit 1 ;;
  esac
}
if [[ "$stage" == steady ]]; then
  export KUI_STRICT_LOAD=1
  for part in desktop text load; do run_stage "$part"; done
elif [[ "$stage" == all ]]; then
  for part in headless desktop text load presentation phases memory stacks rss; do run_stage "$part"; done
else
  run_stage "$stage"
fi
