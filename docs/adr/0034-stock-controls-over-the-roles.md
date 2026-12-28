---
status: accepted
date: 2026-09-25
---

# Built-in controls for checkboxes, radio groups, switches and sliders

> **Accepted and built 2026-09-25**, the day it was proposed; what the
> building changed is at the end. Proposed from the second bake-off against gpui and
> iced (backlog C45). Both rounds put the same line in kui's column of
> the batteries table: checkbox, radio, switch and slider are "roles
> only, you draw". iced ships all four; gpui ships them through
> `gpui-component`. Every app on kui draws them again: the accessibility
> example draws a radio group, a switch that reads "on"/"off" and two
> sliders; the drag example draws the one slider that follows the
> pointer; the focus example a switch drawn as a button; the devtools
> panel its icon toggles as radios. No two are drawn alike, and only one
> of the sliders can be dragged.

**Terminology.** A built-in control is drawn by the core and available
in every binding without loading an extension. Rust exposes these controls
through `widgets::`. An extension can provide a named
[component](0067-slots-fold-into-components.md). The conformance scene
keeps its original name, `stock-controls`.

## Context

- **The semantics are already in the core.** `Role::Checkbox`, `Radio`,
  `Switch`, `Slider` and `RadioGroup` are declarable in four bindings
  (`access.rs:52`). `checked` carries a toggle's state and
  `valueNow` / `valueMin` / `valueMax` / `valueText` a slider's
  (`schema.rs`, `spec.rs:877-887`). The four are controls, so they are
  Tab stops with no extra prop and named from their content
  (`access.rs:174-211`). A slider out of its range warns
  (`slider-value-out-of-range`).
- **So is most of the keyboard.** Space and Enter press a focused
  control through its `on_click` payload (`dispatch.rs:318-325`,
  `:449-452`); a `radioGroup` is a composite whose arrows, Home and End
  move focus *and* click the radio they land on (ADR 0007 decisions 8
  and 11). A slider's arrows, and assistive technology's
  Increment / Decrement, reach the app as `{kind:"access",
  action:"increment"|"decrement", tag}` (`composites.rs:262-282`), and
  ADR 0007 decision 13 left the step to the app: "its arrows nudge as
  before, and the app clamps". Home, End and PageUp/PageDown do nothing
  on a slider.
- **What is missing is the drawing and one piece of arithmetic.** A
  toggle's look is a box, a check mark and a label; a switch a track and
  a knob; a slider a track, a fill and a thumb. All of it is quads the
  core already emits. The arithmetic is the slider's: every slider that
  follows the pointer turns `{kind:"drag", x, parent}` into a value, and
  every one that answers the keyboard turns a nudge into a step, clamps
  and snaps. `drag.rs` does the first, `accessibility.rs` the second,
  and no app does both.
- **The rule stands that the core keeps no app state** (ADR 0003): what
  is checked and where a slider sits are the app's model, re-declared
  every frame, exactly like `selected`. The select (F72/F73) kept to it —
  the field opens the core's menu and a choice is one `menu` event on
  the field — and it is the shape to copy.

## Decisions

1. **The four are compositions over the roles, with one definition per
   control in `widgets.rs`**, as the button (`button_spec` /
   `button_with`) and the select (`select_spec` / `select_with`) are:
   `checkbox`, `radio_group` (its radios inside), `switch` and
   `slider`, each with a `*_spec(theme, metrics)` an app can restyle
   and a `*_with` that takes it. They draw from `Theme` roles that exist
   (`sunken`, `border_strong`, `accent`, `on_accent`, `hover`,
   `pressed`, `focus_ring`) and sizes derived from `Metrics::control_text`
   — a box of about 1.15× the control text, a switch two boxes wide — so
   `compact` and `scaled` move them with the built-in button. No new metric
   role until an app asks for one; a metric is a change in four bindings
   and in `KuiMetrics`.

2. **The core holds no state and toggles keep the click.** A checkbox,
   radio or switch is declared with its `checked` and an `on_click`
   payload; the app flips its model on the payload, as it does for a
   hand-drawn one today, and Space, Enter, an assistive-technology press
   and a radio group's arrows all arrive as that one event. Nothing new
   in the core for toggles.

3. **A checkbox can be mixed.** A new row, `mixed` (a flag beside
   `checked`), reports AccessKit's `Toggled::Mixed` and draws a dash.
   The select-all box over a list is the case every table with a
   selection column has; `checked` stays a bool so no binding's wire
   changes.

4. **A slider says its step, and the core does the arithmetic.** Two
   rows: `valueStep` (default 1% of the range) and `onChange`, a message
   tag. On a `slider` node with `onChange`, the core turns a press on
   the node into the value under the pointer, a drag into the value
   under it, the arrows and Increment / Decrement into ± one step,
   PageUp / PageDown into ± ten, Home / End into the range's ends —
   clamped to `valueMin..valueMax` and snapped to the step — and emits
   `{kind:"change", value, phase:"move"|"end", tag}`. The app stores
   `value` and re-declares `valueNow`; the core never writes it. A
   slider without `onChange` keeps the `access` nudge exactly as ADR
   0007 decision 13 left it, so no existing slider changes. Pointer
   capture, the drag slop and the parent rect are the drag machinery the
   core already has; the value is `min + (x - rect.x) / rect.w * (max -
   min)`, snapped, along the node's main axis (a column slider is
   vertical, its maximum at the top).

5. **One door per binding, as elements.** The button is an element in
   every binding lowering to `widgets::button_spec`, and the select an
   element lowering to `widgets::select_with`; these follow. JSX
   `<checkbox>`, `<radioGroup>` with `<radio>` children, `<switch>`,
   `<slider>`; Lua `checkbox{}`, `radio_group{}`, `switch{}`,
   `slider{}` in the prelude; C `kui_checkbox`, `kui_radio_group`,
   `kui_switch`, `kui_slider` beside `kui_select`. Four `ELEMENTS` rows,
   Node ops and the frame at v16 (or the next free number when this is
   built), the ABI moving only if a struct does.

6. **The corpus pins them.** One scene, `stock-controls`: the four at
   rest, a mixed checkbox, a checked radio, a switch on, a slider at
   30% — and a drive of the slider (a press at 70%, a drag, ArrowRight,
   End) whose `change` rows every adapter must produce. An example under
   `widgets/controls.rs` and its Node twin show them.

## Considered options

- **Leave them to apps, with a howto.** Two rounds of the same row in
  the comparison, and five hand-drawn variants in this repo, say the
  howto is not enough. The drawing is small; the slider's arithmetic is
  what apps get wrong (none here does both pointer and keyboard).
- **Keep the slider's nudge and add only the drawing.** Apps would
  still need to calculate the step, clamp and snap the value and turn
  each `drag` into a new value. A built-in slider should handle both
  pointer and keyboard input.
- **State in the core** (a retained checked / value per key). Breaks
  ADR 0003's rule for the one control family where the model is the
  whole point; the select showed the stateless shape works.
- **A tri-state `checked` enum instead of `mixed`.** Changes the
  `checked` row's kind on every wire for a state one control uses.

## Consequences

- Apps delete their drawn toggles and their slider arithmetic; the
  accessibility, drag and focus examples and the devtools' icon toggles
  are the first callers to move.
- `onChange` is the first event the core raises with a *value* it
  computed from app-declared props. The rule it keeps is that the value
  is proposed, not applied: nothing moves until the app re-declares
  `valueNow`.
- The original decision left progress bars, spinners, tabs and number
  fields to later work. The [built-in progress bar](../howto.md#how-do-i-show-progress-or-a-level)
  arrived separately. A `fragment` can draw a spinner, the `tabList`
  composite supports custom tabs and an `edit` can accompany a slider.

## What the building changed

- **Five elements, not four.** `radio` is an element of its own, the
  toggle a checkbox and a switch are, and `radioGroup` is the container:
  radios are declared the way a view declares any list, and a group's
  arrows reach them through the composite ADR 0007 already had. The
  three toggles share one definition, `widgets::toggle_with(kind, …)`,
  and one Node op; Rust adds `radio_group(label, options, current,
  payload)` for the common case.
- **A radio group's gap.** A spec with no gap takes the default
  (`widgets::radio_group_open_spec`), so a binding that builds the spec
  from its rows — where `dir="row"` starts one from nothing — needs no
  default of its own. C opens the group with `kui_radio_group_open` and
  closes it with `kui_close`. Lua's `radio_group` is a column; a group
  across is a `row` with `role = "radioGroup"`.
- **C keys a toggle by its text,** as `kui_button_with` keys a button;
  `KuiSpec` has no key, and `label` is the name.
- **The numbers are decimals.** A value is worked in `f64` from the
  declared `f32`s read through their shortest spelling, and rounded to
  the decimals the range and step are written in, so a step of `0.1`
  proposes `0.3` on the wire (`slider.rs`). The access tree still reads
  `valueNow` and `valueStep` back as the `f32`s they are.
- **The keys a slider claims.** One that declared `onChange` claims Home,
  End, PageUp and PageDown from the sink above it, as it claims the
  arrows; one without keeps ADR 0007's nudge and claims nothing new. A
  key that lands where the slider already is proposes nothing.
- **What the access tree says.** `mixed` is AccessKit's `Toggled::Mixed`
  and C's `KUI_ACCESS_MIXED` bit, beside the checked pair rather than a
  third value in it (`KuiAccessNode` is `[out[]]`, and a field would
  move its stride). `valueStep` is AccessKit's numeric value step. The
  corpus prints a mixed box's checked column as `m`, and a `change`
  event's phase and value in its tag column.
- **The C ABI.** `mixed`, `value_step` (with `KUI_VALUE_STEP` in
  `value_set`) and `on_change` join `KuiSpec` under the same unreleased
  ABI 19 as `float_clip` and `aspect_ratio`; the frame's three new ops
  (`toggle`, `slider`, `radioGroup`) join the unreleased v16.
- **Who moved** (2026-09-25, the same day). The accessibility example's
  radio group, switch and two sliders use the built-in controls. Its
  sliders answer `change` rather than `access`, and the platform audit
  holds at 106/106 with the same checks, a reader's increment moving
  Volume 3 → 4 and Focus length 25 → 30 minutes through the core's
  arithmetic. The focus example's switch moved too. Four stayed, each
  for a reason. The drag example's slider is the drag's `dx` arithmetic
  that example teaches, and its doc now points at the built-in slider.
  The devtools' dock buttons use the radio role with a custom icon
  toolbar. The Node types tool's `role="slider"` box
  exists to exercise the typed `access` nudge. C's header walk and the
  `controls` corpus scene declare roles by hand on purpose.
