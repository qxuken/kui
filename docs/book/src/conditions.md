# Props by condition

Narrow the window. The cache switch moves under its label and the hint
disappears. Narrow it further and the chart of eight requests gives way
to the latest latency reading.

<a data-kui-example="240" href="live/gallery.html?example=tutorial/08b_conditions">Live chapter example</a>

## A rule on a row

The row knows how wide it is only after its parent has given it space.
Declare a `when` rule so layout can use that width in the same frame.
Here the parent has 20 px of padding on each side, so the row gets
560 px when the window is 600 px wide.

```rust,noplayground
{{#rustdoc_include ../../../examples/rust/tutorial/08b_conditions.rs:rules}}
```

Use the eye icon to reveal the whole program. With the
[setup dependency](setup.md#the-dependency), copy it into `src/main.rs`
and run `cargo run`. From a checkout, run
`cargo run -p kui-native --example tutorial_08b_conditions`.

Each matching rule applies in order over the node's own props. A later
rule wins if two set the same prop. For instance, you can add a
`Cond::Dark` rule that sets the background independently of the width.

## What a condition reads

| condition | holds |
|---|---|
| `width`, `height` | the node's own size: `below` under it, `above` at or over it |
| `window: { width, height }` | the same against the window's content size |
| `dark`, `light` | the palette's appearance |
| `reduced_motion`, `contrast = "more"` | the user's settings |
| `platform`, `scale` | where it runs |
| `hovered`, `pressed`, `focused`, `focus_visible`, `disabled`, `selected` | the node's state |

A threshold is a length, so `below = "$narrow"` reads a length token. A
`band` holds a range past its threshold once it holds: `{ below = 560,
band = 16 }` starts under 560 and lets go at 576, so a width resting on
560 does not flicker between two layouts.

## A node's own size

An entry over the node's own size resolves inside layout: once the
node's width is final, before its children are laid across it. The frame
the window crosses the threshold is already laid out the new way. Such
an entry sets the layout of the node's *children* — direction, gaps,
padding, wrap, alignment, `min_column`, and which keyed children it
hides — and never the node's own width, which is what it reads. A node
that reads its own width is a *container* there: its width cannot come
from its content, so a `fit` width is refused and grows instead, with a
`query-on-fit` warning.

## State and the environment

```lua
row {
  key = "button", on_click = "save", label = "Save",
  bg = "$surface",
  hover_bg = "$hover",
  transition = 120,
  when = {
    { pressed = true, shadow_y = 0, bg = "$pressed" },
    { focus_visible = true, border = { w = 2, color = "$focus" } },
    { reduced_motion = true, transition = 0 },
  },
}
```

These resolve as the node opens. The core applies `hover_bg` before the
list, so `pressed` here wins over it. A node's `transition` eases the
change. You can leave hover out of your model.

## When the view runs

In this example, `App::view_state` returns its default, `None`. The native
runner calls `App::view` on every frame it builds, including a redraw for
hover. A rule lets the core pick the right props even when it reuses a
declaration.

An app can opt into replay for animation frames by returning
`Some(revision)` from `App::view_state`. Change the revision whenever
the model or another input the core cannot see changes. The runner can
skip `view` while the revision, extension roots and facts read during
the build stay unchanged. An [extension component](extensions.md#replayed-unless-something-changed)
can reuse its own nodes even when the host calls `view` again.

## As many columns as fit

```tsx
<box dir="row" width="grow" gap={12} crossGap={12} minColumn={220}>
  {cards}
</box>
```

The row wraps into equal columns, as many as fit at 220 or more, every
card a column wide — the last line's too, which do not stretch.

## A branch built only when it can be shown

```rust,noplayground
{{#rustdoc_include ../../../examples/rust/tutorial/08b_conditions.rs:chart}}
```

The chart needs 320 px after the row accounts for the label and the gap.
When that much space is available, the chart gets exactly 320 px. In a
narrower row, `fallback` shows just the last sample.

The first layout measures the available space. Later frames use the
previous layout to choose a branch. If a resize crosses the breakpoint,
the runner builds the frame once more before drawing it. This is why
`view` can run twice for a single resize.

Use `lazy_query` to choose a branch by parent size, window size or
environment. For hover and other state changes, use `when` to change
props on the existing nodes.

Try the switch at both widths. The sample data changes, and the
narrow view shows 11 ms with the cache on and 45 ms with it off.
Run `cargo test` in your project to exercise the resize without a window.

## What the devtools show

The tree tab marks a node with rules `rules`, a lazy branch `lazy` and a
hidden node `hidden`, and the inspector lists each entry as a person
reads it — `width < 560 ±16 → dir, gap, hidden (children)` — with the
ones this frame matched marked.
