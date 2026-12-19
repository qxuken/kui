# kui-metal

A single-pass encoder for Kui display lists on macOS with Apple GPUs and
unified memory. Applications using the native runner get this path through
`kui-wgpu`. Set `KUI_NATIVE_METAL=0` before opening a window to disable it.

The build translates the shared WGSL from `kui-core` into Metal source.
The encoder owns the pipelines, reusable instance buffers and a mirror of
the glyph atlas. The host owns the device, queue, drawable and fallback.

Use one `Encoder` per device and target format. Ask `Encoder::pass` whether
the frame can be drawn before allocating a command buffer. On success,
follow the safety contract of `Pass::encode`, commit the command and mark
the atlas uploaded. Call `Encoder::reset` whenever the fallback renderer
consumes atlas edits. If encoding fails, discard the encoder and command
and draw the frame through the fallback.
