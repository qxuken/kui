// Placed in the same dynamic uniform arena as fragment parameters.
// The first 192 bytes are the ordinary instance of the canvas.
struct SpriteUniform {
    canvas: Instance,
    params: array<vec4<f32>, 4>,
}
@group(1) @binding(0) var<uniform> sprite_draw: SpriteUniform;

// The shader can change the crop or size independently at each corner.
// Reject the entire sprite if any corner is invalid. Clipping an individual
// vertex through w = 0 instead would draw a wedge outside the sprite.
fn kui_sprite_valid(input: SpriteVertex, corner: vec2<f32>, extent: vec2<f32>) -> bool {
    var at = input;
    at.corner = corner;
    let v = vertex(at, sprite_draw.params);
    let src = floor(v.source);
    return all(src >= vec2<f32>(0.0)) && all(src <= extent) && all(v.size > vec2<f32>(0.0));
}

@vertex
fn sprite_main(
    @builtin(vertex_index) vi: u32,
    @builtin(instance_index) index: u32,
    @location(0) position: vec2<f32>,
    @location(1) size: vec2<f32>,
    @location(2) crop: vec4<f32>,
    @location(3) frame: u32,
) -> VsOut {
    let corner = kui_corner(vi);
    var inst = sprite_draw.canvas;
    let input = SpriteVertex(index, frame, globals.time, inst.size / globals.scale,
                             position, size, corner, crop.xy);
    let v: SpriteVertex = vertex(input, sprite_draw.params);
    // Explicit corners let the compiler share the common per-instance
    // calculation for the usual shaders with corner-independent crops.
    let extent = inst.uv.zw - crop.zw;
    let valid = kui_sprite_valid(input, vec2<f32>(0.0, 0.0), extent)
             && kui_sprite_valid(input, vec2<f32>(1.0, 0.0), extent)
             && kui_sprite_valid(input, vec2<f32>(0.0, 1.0), extent)
             && kui_sprite_valid(input, vec2<f32>(1.0, 1.0), extent);
    inst.uv = vec4<f32>(inst.uv.xy + floor(v.source), crop.zw);
    inst.size = v.size * globals.scale;
    // Match the scalar path's add-then-scale order at fractional DPI.
    let pos = (inst.pos + v.position) * globals.scale;
    let pre = pos + v.corner * inst.size;
    var out = kui_project(inst, corner, pre);
    // A disjoint image never reaches the rounded clip's antialias ramp.
    // The host supplies a positive cull width only for identity draws.
    let bounds = inst.border_color;
    let outside = bounds.z > 0.0 && (any(pos >= bounds.xy + bounds.zw)
                                  || any(pos + inst.size <= bounds.xy));
    if !valid || outside { out.frag_pos = vec4<f32>(0.0, 0.0, 0.0, 1.0); }
    return out;
}

// The clip and tint are shared by the entire draw. Read them directly
// instead of interpolating identical values for every sprite fragment.
override KUI_PREMULTIPLY: bool = false;

@fragment
fn sprite_fragment(input: VsOut) -> @location(0) vec4<f32> {
    let canvas = sprite_draw.canvas;
    var pixel = input;
    pixel.color = canvas.color;
    pixel.params = canvas.params;
    pixel.radii = canvas.radii;
    pixel.clip = canvas.clip;
    pixel.clip_radii = canvas.clip_radii;
    pixel.inner = canvas.inner;
    pixel.inner_radii = canvas.inner_radii;
    let s = shade(pixel);
    let rgb = select(s.color, s.color * s.coverage, KUI_PREMULTIPLY);
    return vec4<f32>(rgb, s.coverage.x);
}
