# Drawing on a canvas

Click the chart to step through the eight requests from
[Props by condition](conditions.md). The gold marker moves along the line
and the reading above it changes. After the last request it starts over.

<a data-kui-example="240" href="live/gallery.html?example=tutorial/08c_canvas">Live chapter example</a>

## Record the chart once

A `Drawing` holds a list of paint commands. Here the grid and trace stay
the same while you move the marker, so the app records them once and keeps
the drawing in its model.

```rust,noplayground
{{#rustdoc_include ../../../examples/rust/tutorial/08c_canvas.rs:chart}}
```

The points are in logical pixels, measured from the canvas's top left.
The y coordinate grows down the screen, so subtracting the time from 100
puts slower requests higher up the chart. Each horizontal grid line starts
8 px to the left of the canvas and runs 8 px past its right edge.

## Place two layers in one box

```rust,noplayground
{{#rustdoc_include ../../../examples/rust/tutorial/08c_canvas.rs:canvas}}
```

`ui.canvas` paints the layers in order. Cloning the trace shares its
recorded commands. The view records just the marker and paints it last,
so the dot covers the line where they meet.

The canvas has no intrinsic size. Give it a size or let it grow. Here
both layers share a 256 × 120 px clip with rounded corners. The ends
of the grid lines disappear at the edges. Try changing `radius` to
`40.0` and look at the first and last lines.

## Handle input once

```rust,noplayground
{{#rustdoc_include ../../../examples/rust/tutorial/08c_canvas.rs:input}}
```

The chart is one button named **Next request**. A click on the line,
the marker or the space between them sends the same message. Try Tab
and Enter too. Shapes inside a drawing have no separate hit targets or
accessible names. Use individual controls when users need to focus and
activate each item independently.

## When you already have pixels

Use a canvas when the app knows the shapes to draw. For a video frame or
a plot already rasterized by another library, register the RGBA pixels
once with `core.resources.add_image(width, height, rgba)`. Keep the ID
and call `core.update_image(id, width, height, rgba)` for each new frame.
The [image example](examples/widgets/image.md) shows how to place the
image. A canvas sprite can also use that ID and pick up the replacement
pixels without recording the drawing again.

## Run the example

Use the eye icon on a Rust excerpt to reveal the whole file. Copy it to
`src/main.rs` with the [setup dependency](setup.md#the-dependency), then
run `cargo run` or `cargo test`. From a checkout of kui, use

```bash
cargo run -p kui-native --example tutorial_08c_canvas
cargo test -p kui-native --example tutorial_08c_canvas
```
