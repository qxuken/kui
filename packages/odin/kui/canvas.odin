package kui

import c "c"

// A finished drawing can be shared by many canvases. The caller frees
// each new handle once. Recording copies the data and retains buffers.
Drawing :: c.Drawing
Vertex_Shader :: c.VertexShader
Sprite_Buffer :: c.SpriteBuffer

drawing_new :: proc() -> ^Drawing { return c.drawing_new() }
drawing_finish :: proc(d: ^Drawing) -> bool { return c.drawing_finish(d) }
drawing_free :: proc(d: ^Drawing) { c.drawing_free(d) }

draw_rect :: proc(d: ^Drawing, x, y, w, h: f32, rgba: Color, radius: f32 = 0) -> bool {
	return c.draw_rect(d, x, y, w, h, rgba, radius)
}
draw_segment :: proc(d: ^Drawing, x, y, u, v, width: f32, rgba: Color) -> bool {
	return c.draw_segment(d, x, y, u, v, width, rgba)
}
draw_sprite :: proc(d: ^Drawing, image: Image, sx, sy, sw, sh: u32, x, y, w, h: f32) -> bool {
	return c.draw_sprite(d, u64(image), sx, sy, sw, sh, x, y, w, h)
}
// Frames are sx, sy, sw, sh, w, h. Items are zero-based frame, x, y.
draw_sprites :: proc(d: ^Drawing, image: Image, frames, items: []f32) -> bool {
	return c.draw_sprites(d, u64(image), raw_data(frames), uint(len(frames)), raw_data(items), uint(len(items)))
}
sprite_buffer_new :: proc(frames, items: []f32) -> ^Sprite_Buffer {
	return c.sprite_buffer_new(raw_data(frames), uint(len(frames)), raw_data(items), uint(len(items)))
}
sprite_buffer_free :: proc(b: ^Sprite_Buffer) { c.sprite_buffer_free(b) }
vertex_shader_new :: proc(wgsl: string) -> ^Vertex_Shader { return c.vertex_shader_new(wgsl) }
// The diagnostic is copied into the temporary allocator.
vertex_shader_compile :: proc(wgsl: string) -> (shader: ^Vertex_Shader, diagnostic: string) {
	err: [^]c.Value
	shader = c.vertex_shader_compile(wgsl, &err)
	if err != nil {
		defer c.value_free(err)
		text: string
		if c.value_as_str(err, &text) { diagnostic = kept(text) }
	}
	return
}
vertex_shader_free :: proc(s: ^Vertex_Shader) { c.vertex_shader_free(s) }
draw_buffer :: proc(d: ^Drawing, image: Image, buffer: ^Sprite_Buffer, shader: ^Vertex_Shader = nil, params: []f32 = nil) -> bool {
	return c.draw_buffer(d, u64(image), buffer, shader, raw_data(params), uint(len(params)))
}
canvas :: proc(ui: ^Ui, layers: []^Drawing, spec: Spec = {}, key: string = "") -> bool {
	scratch: Scratch
	defer scratch_free(&scratch)
	cs: c.Spec
	spec_to_c(spec, &cs, &scratch)
	label := key if key != "" else spec.key
	if spec.on_click == nil && spec.on_drag == nil && spec.on_key == nil && spec.on_hover == nil {
		return c.canvas(ui, label, raw_data(layers), uint(len(layers)), &cs)
	}
	return c.canvas_with(ui, label, raw_data(layers), uint(len(layers)), &cs,
		to_value(spec.on_click), to_value(spec.on_drag), to_value(spec.on_key), to_value(spec.on_hover))
}
