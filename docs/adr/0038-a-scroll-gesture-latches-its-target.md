---
status: accepted
date: 2026-09-28
---

# A scroll gesture latches its target

> **Accepted and built 2026-09-28**, the day it was proposed (backlog
> F107). Raised by kawoosh's todo of that day, three items about where
> the wheel goes. A swipe that moved the pane strip carried a terminal
> under the pointer, and the terminal took the rest of the swipe, so
> the strip stopped hard at every terminal it met. A new swipe over a
> list already at its end moved nothing, where the scroller around it
> could have moved. And a swipe over a scroller did not always go the
> scroller's way.
>
> **Amended by the alpha.22 regression pass (2026-09-28):** the pick
> walks the scroller's ancestors in the tree, not the regions painted
> under the pointer (decision 3), and reads what it needs off the region
> the last finished frame drew rather than off the tree, so a wheel
> event that arrives during a build routes by that frame.
>
> **Amended 2026-10-02 (backlog F117, from kawoosh's sticky-swipe
> report):** a finger put down begins a gesture, pause or none
> (decision 2). A swipe started while the last one still glided was the
> glide's gesture, its target and its axis, until a pause came.
>
> **Amended 2026-10-02 (backlog F118, from the same report):** a wheel
> handler that is also a scroll container on an axis is answered there
> by its room (decision 3), so a code view or a table at its sideways
> edge passes a swipe that way to the strip around it.

## Context

- **Where a delta went.** `InputEvent::Scroll` walked the scroll
  regions under the pointer, innermost by paint order first. Each
  scroll container took the axes it scrolls, and the rest went on
  (DX13, so a `scrollY` list hands `x` to the `scrollX` strip around
  it). An `on_scroll` node took whatever was left and stopped the walk.
  Every delta walked afresh, from wherever the pointer was at that
  moment.
- **What moves under a still pointer.** A two-finger swipe does not
  move the pointer. The strip scrolls under it, so a swipe that began
  over a list ends over a terminal. kawoosh's terminal is an
  `on_scroll` node that takes every delta for its history, so the
  moment it arrived under the pointer it took the swipe.
- **What an `on_scroll` node cannot say.** The core keeps no offset for
  it and cannot ask whether it has anywhere to go. A container it can
  ask, from the last layout's geometry.
- **Where gestures begin.** The core is clock-free, as it is for
  clicks. The native runner already has a clock and already tells one
  swipe from the next: F104's axis lock ends a swipe after a 200 ms
  pause. winit's `TouchPhase` is not usable for this alone. It names a
  momentum run's start as it names a finger's (F117 tells them apart by
  order, decision 2).
- **What browsers do.** A wheel or trackpad gesture latches to the
  scroller it started on and keeps it until the gesture ends
  (*latching*). The scroller is picked at the start as the innermost
  one under the pointer that can scroll the way the gesture goes, so a
  scroller at its limit passes the gesture to its ancestor
  (*chaining*). A gesture that reaches a limit partway stops there.
  CSS's `overscroll-behavior: contain` stops the chaining.

## Decisions

1. **A gesture is delimited by the driver.** `InputEvent::ScrollGesture
   { delta, begins }` carries a delta and whether it is its gesture's
   first. A bare `InputEvent::Scroll` is a gesture of its own, so a
   driver that knows nothing of gestures (C's `kui_input_scroll`, Node's
   `ctx.scroll`, the corpus) gets per-event targeting, now with
   chaining. C has `kui_input_scroll_gesture(ctx, dx, dy, begins)` for a
   host with its own loop.
2. **The native runner begins a gesture** on its first event, after a
   pause of 200 ms (F104's `GAP`), on a switch between line and pixel
   deltas, and, for a wheel only, when the pointer moves.
   - A wheel spun without a pause is one gesture, as in a browser, so a
     list reaching its end under a spinning wheel does not hand the
     rest to the page.
   - Moving the mouse is aiming somewhere new, so it ends a wheel's
     gesture.
   - A swipe's momentum outlives the hand, and moving the pointer
     during the glide must not move the glide somewhere else, so it
     does not end a swipe's.
   - An event the axis lock keeps to zero is not dispatched. The
     beginning it carried is owed to the next one that is.
   - *Amended 2026-10-02 (F117):* a finger put down begins a gesture
     too, however soon after the last event, and ends the axis lock's
     swipe. A `Started` within 100 ms of a finger's `Ended` is the
     glide's (macOS starts it on the next event) and keeps the gesture;
     every other `Started` is a finger's — on nothing lifted, or on a
     glide, which macOS ends as the finger lands. Before this, a swipe
     begun mid-glide was the glide's gesture until a 200 ms pause, which
     a glide's events a frame apart never leave.
3. **The target is picked per axis, when the gesture first moves on
   that axis, and latched.**
   - Picking starts at the topmost region under the pointer and walks
     out through the regions around it in the tree (amended by the
     alpha.22 regression pass: it walked every region under the pointer
     by paint order, so a list at its end in a popover chained to a
     page it merely floated over). The first to take the axis is the
     target:
     - an `on_scroll` node takes it if its `scroll_axes` names it,
       whether or not it has anywhere to go — *amended 2026-10-02
       (F118):* unless it scrolls that axis as a container too, its
       offset the app's to set from what it hears; there the core can
       ask, and it is answered as a container is, below;
     - a container takes it if it scrolls on that axis and can still
       move the way the delta goes (more than half a pixel of room,
       measured from where the delta would be added);
     - a container that says `overscroll: contain` takes it in any
       case.
   - Later events of the gesture go to the latched target, found by key
     among the frame's scroll regions wherever the pointer or the
     content has gone.
   - A target that is gone from the frame, or is behind a modal now, is
     dropped, and the axis is picked again under the pointer.
   - An axis that found nothing stays unlatched, so a gesture that turns
     back can still find a scroller.
   - Per axis is what DX13's hand-off becomes: a list's `y` and the
     strip's `x` are two targets. With F104's lock a swipe has one in
     practice, and a lock that turns picks the new axis's target at the
     turn.
4. **No chaining partway through.** A latched container at its limit
   keeps the gesture and moves nothing, as a browser's does, and turning
   back within the gesture moves it again.
5. **`overscroll: "auto" | "contain"`** (`Overscroll`,
   `KUI_OVERSCROLL_*`) opts a container out of being chained past. It
   holds only on the axes the container scrolls. So a contained
   `scrollY` list still passes a sideways swipe to the strip, where CSS
   would stop that too. kui's one-axis scrollers are
   not scroll containers on their other axis.
6. **`scrollAxes: "both" | "x" | "y"`** (`ScrollAxes`,
   `KUI_SCROLL_AXES_*`) lets an `on_scroll` node decline an axis. A
   gesture on an axis it does not take passes it by. This is how a node
   the core cannot ask about says it does not need a gesture: a
   terminal that scrolls only its history says `y`. It is declared
   rather than answered per event, because the pick happens inside
   `handle_input`, before any app code could answer.
7. **Programmatic scrolls, scrollbar drags, keyboard scrolling, the
   primary drag's edge scrolling and `reveal` are untouched.** Only the
   wheel routes through the latch.

## Considered options

- **Re-target on every event, and let `on_scroll` nodes decline by
  axis only.** Declining alone fixes a y-only terminal met by a
  sideways swipe, but a terminal that takes both axes, such as an
  editor's text column, would still grab a strip swipe partway. The
  report's item 3 is about the swipe being cut off, and only latching
  fixes that.
- **An `on_scroll` node answers whether it can move.** An event whose
  reply says "not mine" would need the app in the middle of dispatch,
  and a frame's latency for a question the next delta has already
  asked. `scrollAxes` covers the case that exists: a node that never
  wants one axis.
- **Chain partway, when the target hits its limit.** This is what
  browsers moved away from. A list flicked to its end would start
  moving the page behind it mid-flick, which is the surprise item 2
  asks to avoid by deciding at the start.
- **Keep the gesture clock in the core** (`Core::set_time`). The
  frame clock ticks per frame, not per event, and a clock-free core
  is the rule clicks already follow. The runner has the clock and
  already draws F104's boundaries.
- **winit's `TouchPhase`.** It marks a momentum run as a new start, so
  the momentum would re-target. The gap is what tells a glide from a
  new swipe. *Amended (F117):* the gap alone kept a swipe begun
  mid-glide in the glide's gesture; the phases' order now tells the
  glide's `Started` from a finger's, and both are used.

## Consequences

- A notch over a list at its end now moves the scroller around it (a
  `Scroll` is its own gesture). That changes behaviour only where there
  is one to move. kawoosh's lists sit in an `x`-only strip, so nothing
  moves there.
- An `on_scroll` node in a `both`-axis layout hears a delta with one
  component zero when the other axis is latched elsewhere, where it
  heard the whole delta. F104's lock had already made that the
  trackpad's case.
- `KuiSpec` gains `overscroll` and `scroll_axes` under the unreleased
  ABI 20 (648 bytes on a 64-bit target). `InputEvent` gains a variant,
  a Rust break for a host that matches it exhaustively.
- The thresholds are F104's, a first reading to be tuned on a trackpad.
- Pinned by `tests/scroll_gestures.rs` in kui-core, by
  `scroll_gesture.rs`'s tests in kui-native, by `surface.c`'s check of
  the C door, and by the corpus's `scroll-gestures` scene in four
  adapters. The scene holds a contained list at its limit and a y-only
  handler met by a sideways notch.
- *Amended (F122, RG119):* a handler that names modifiers
  (`scroll_mods`) is asked before this walk, of the modifiers the
  gesture began with, the innermost such handler taking it whatever
  room or `contain` the regions inside it have. To a gesture it does
  not hear it is what it would be with no `on_scroll`: the container
  it may also be, asked like any other, and otherwise passed. The
  latch keeps the modifiers with the targets. Pinned by
  `tests/scroll_mods.rs`.

## Embedded GLFW and SDL3 hosts (F272, 2026-12-28)

The [generated GLFW](../../crates/kui-ffi/include/kui_glfw.h) and
[SDL3](../../crates/kui-ffi/include/kui_sdl3.h) adapters can take the
source and start of a gesture from the host. In C call
`kui_glfw_next_scroll` or `kui_sdl3_next_scroll` immediately before
forwarding each known event on that window. Odin uses `next_scroll` in
either adapter. The hint expires after one scroll callback. A chained
GLFW callback can supply it before kui's installed callback runs.

```c
/* The host paired this SDL event with its native input metadata. */
kui_sdl3_next_scroll(&input, precise ? 10.0f : 0.0f, finger_down);
kui_sdl3_scroll(&input, &event.wheel);
```

- Pass zero for wheel lines, including fractional wheel steps. Pass
  the number of window points per callback unit for a swipe. Use 1
  for raw points and 10 for the tenths delivered by
  [GLFW on Wayland](https://github.com/glfw/glfw/blob/3.5.1/src/wl_window.c#L1605-L1607),
  [SDL on Wayland](https://github.com/libsdl-org/SDL/blob/release-3.4.20/src/video/wayland/SDL_waylandevents.c#L1108-L1138)
  or [precise SDL Cocoa events](https://github.com/libsdl-org/SDL/blob/release-3.4.20/src/video/cocoa/SDL_cocoamouse.m#L582-L584).
  The adapter divides by `coord_scale` once. Use 1 when the frame uses
  window points, even on a display with twice as many framebuffer pixels.
- Set `finger_down` at a new contact, including a zero-delta start.
  This clears the axis lock and leaves target selection for the first
  movement. On Cocoa, use the original event's
  `hasPreciseScrollingDeltas` and `phase == NSEventPhaseBegan`.
  A momentum start continues the previous target.
  [GLFW Cocoa](https://github.com/glfw/glfw/blob/3.5.1/src/cocoa_window.m#L589-L601)
  scales precise deltas by 0.1 and skips zero-delta callbacks. If your
  host observes a start with no movement, forward an explicit zero
  scroll with the contact hint or carry the start to the next movement
  of that gesture. A chained callback alone misses that start.
  Pair the metadata
  with the event before queueing it. Reading the current AppKit event
  while draining SDL's queue can pick up a later gesture.
- With only a callback delta, macOS and hosts that set `wayland = true`
  infer a swipe from a fractional delta. Whole deltas continue it until
  a gap over 200 ms. A whole first delta still looks like a notch and a
  second contact during a glide can look like more momentum. A fractional
  wheel can also look like a swipe. X11 and Windows default to lines.
  Select Wayland from the connected backend, since XWayland uses X11.

### Replaying a swipe and checking a device

The [pointer test](../../examples/c/tools/pointer.c) replays continuous
Wayland motion through both adapters and the core's pixel input path.
At frame scales 1× and 2× the first three events moved the inner list
23 points with or without hints. After 5 more points of momentum and a
new 10-point swipe over the outer list, the offsets were 28/10 with
hints and 38/0 without. A notch after a pause added 48 points to the
outer list in both cases. Both GLFW and SDL3 headers must be present.

The [macOS probe](../../scripts/scroll-probe.m) takes vertical AppKit
events, applies the Cocoa conversions in GLFW 3.5.1 and SDL 3.4.20 and
calls the two kui adapters. It does not open either library's event
loop. Run from the repository root with both headers on the include path.

```sh
cargo build --locked -p kui-ffi
clang -fobjc-arc -framework AppKit $(pkg-config --cflags glfw3 sdl3) \
  -Icrates/kui-ffi/include scripts/scroll-probe.m -Ltarget/debug \
  -lkui_ffi -Wl,-rpath,"$PWD/target/debug" -o target/scroll-probe
target/scroll-probe
```

Synthetic AppKit events yielded these inner/outer offsets in points
for both adapters at both scales. The first precise delta was a whole
callback unit, indistinguishable from one notch without metadata.

| Event | Hinted | Callback alone |
| --- | --- | --- |
| Contact over inner | 10/0 | 48/0 |
| Momentum with pointer over outer | 20/0 | 48/48 |
| New contact, then movement | 20/10 | 48/96 |
| One notch after a pause | 20/58 | 48/144 |

For a physical test, run `target/scroll-probe --live`. Swipe down the
list on the left, move to the right during momentum and immediately
swipe again. Pause, then turn the wheel one notch. Click to reset.
The two colours mark input regions. Read offsets in the terminal,
GLFW first and SDL second in both the bare and hinted columns. The
trace records scale, precision, phase, momentum and callback deltas.

**Physical events on macOS 27.2.1 at 2×, 2026-12-29.** The probe
recorded 429 precise trackpad events. Both adapters agreed on offsets
with and without hints throughout those swipes. A new contact on the
right followed the end of momentum by 347 ms, beyond the 200 ms fallback
gap. This run did not exercise a fast handoff.

The first mouse run hit the top of the list. The live probe now starts
both offsets at 3000 so there is room to move either way. The last pair
of numbers is the core reference from the original AppKit delta.

In the final 2× run all 1,863 trackpad events matched the core with
source and phase hints. Without hints, 302 samples differed. A precise
first delta of 1 moved the list 10 points with hints and 48 without.
Seven live crossings followed vertical momentum by 756–1433 ms. None
met the 200 ms threshold. A separate replay kept the timestamps and
deltas of a 109-event double swipe but moved the simulated pointer
across the divider during the glide. The next contact came 65 ms after
momentum ended. At both 1× and 2× the hinted offsets matched the
runner's gesture and axis-lock logic throughout. The final inner/outer
offsets were 3283/1115 with hints and 1398/3000 without them.

The wheel supplied 88 non-precise events. For an isolated 0.100006-line
movement the hinted GLFW path moved 4.8 points, matching the core.
Without hints it moved 1 point. SDL's Cocoa conversion rounded the
delta to a whole line, moving 48 points. Phase hints cannot recover
a discarded fraction. The replay verifies that a host retaining the
original line delta can put it in a copy of the SDL wheel event and
call `kui_sdl3_next_scroll(&s, 0, false)` before forwarding it.
That restored 4.8 points at both scales.

These probes apply the Cocoa conversions to AppKit events. Compare
physical travel through the real GLFW, SDL3 and native event loops at
1× and 2× on macOS and Wayland. Record the device, backend, source
and phase fields and the results with and without hints. For a separate
native notch check, run `cargo run -p kui-native --example wheel_feel`
with the standard preset, glide and acceleration off.
