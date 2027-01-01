# Occurrences v1 · local consumer challenge

Build a single trusted Lua module for a native Kui panel. It receives one read-only, bounded replacement value. A new revision replaces everything, including on deletion. It may skip intermediate states. No events guarantee, global totals, sorting by arrival, producer callbacks, writes upstream or network. All input is ordinary synthetic data. Sharing sends copies. Stopping future delivery cannot recall copies. No isolation from the user's files is promised.

## Public interface

Return a table C. Implement the following functions using dot calls.

* `C.init() -> state` returns a fresh plain Lua table. The host resets it when input disappears, or the stream, issuer, dataset or epoch changes.
* Optional `C.receive(state, cut)` mutates the state once on each new replacement, including the first. Do not retain a growing history.
* `C.update(state, event, cut)` mutates state on your panel's events. The host discards events from a superseded revision.
* `C.view(state, cut, send) -> element` is pure. Use `on_click=send({kind="pick",id=r.id})`. Use plain data messages. Only the view constructs elements. No global init/update/view, timers, file access or external code. Only this one module gets copied. It may require `pipe` (public validator and key helper) and `kit.ui`.

The nominal panel is 620 × 654 inside a resizable light window. Set explicit text colors. Native primitives include `column {width="grow",height="grow",bg="#ffffff",pad=16,gap=8, ...}`, `row {height=36,width="grow",cross_align="center",role="button",label="Pick",cursor="pointer",on_click=send({kind="pick"}), ...}`, `text("Hello",{size=14,color="#142739",bold=true,max_lines=1,ellipsis=true})`, `column {height="grow",scroll_y=true,table.unpack(items)}`. Kit buttons use `require("kit.ui").button({key="pick",label="Pick",on_press=send({kind="pick"})})`. The host labels route, partial coverage and visible count.

## Value

```lua
{ contract="ops.example/occurrences@1", issuer="lab", dataset="things", epoch="run-7",
  revision="9007199254740993", coverage="partial", window="tail32", path="origin",
  rows={
    {id="01", ms=1767225600000, label="Oak", category="sample", bytes=0},
    {id="1",  ms=1767225600000, label="Ash", category="sample"}
  } }
```

All fields are required except bytes. Reject unrecognized fields. See `pipe.lua` for exact bounds. Opaque ASCII identifiers preserve leading zeros and case. Identity is `require("pipe").key(cut,row)`, scoped to issuer, dataset, epoch and id. Row positions are unstable. Revision is a decimal string scoped to this publication stream. Use equality only. Path records the source and successive projection names with input revisions. Do not parse it for behavior.

Rows are the visible subset of a source's latest 32 occurrences, possibly empty, in ascending signed Unix milliseconds UTC then bytewise id order. Ties are routine. UTF-8 labels and category tokens are data. Categories have no universal semantics. Optional bytes measures a nonnegative quantity in bytes. Missing means unknown or inapplicable. It differs from zero. Never assume the sample is complete or evenly spaced.

## Try it

From the repository root run `python3 -B experiments/gui-pipes/run.py --consumer /path/to/panel.lua --shot-dir /tmp/my-shots`. Check Destination.png. Omit the shot flag for live use. Input defaults to selection. `--input source` bypasses the selection, `--input saved --workspace DIR` consumes a saved copy. Use plain Lua from this directory for fixture tests. No need to read any other source.
