// Lines prefixed `//DUAL:` are enabled when the device has dual-source
// blending (per-channel coverage for LCD subpixel text); `//SINGLE:` lines
// take their place otherwise. The Rust side strips one prefix or the other
// before compiling — WGSL has no preprocessor and `enable` is all-or-nothing.
//DUAL:enable dual_source_blending;

override KUI_KIND: i32 = -1;
// A compact instance layout can omit the BEGIN_FULL sections for passes
// without transforms, inner clips, borders, segments, shadows or groups.
// The standard layout always uses the full variant.
const KUI_PLAIN: bool = false;

// Must stay byte for byte what `kui_core::fragment::PRELUDE` declares as
// `KuiGlobals`, because a fragment pipeline binds this same buffer at
// group 0; `globals_layout_matches` in lib.rs is the test.
struct Globals {
    viewport: vec2<f32>,
    atlas_size: vec2<f32>,
    time: f32,
    scale: f32,
    _pad: vec2<f32>,
};

@group(0) @binding(0) var<uniform> globals: Globals;
// The atlas — or, for the run of a texture-backed image, that image's own
// texture bound in its place with `atlas_size` set to its size, so the
// same divide in `vs_main` and the same branch below draw both (ADR 0025).
@group(0) @binding(1) var atlas_tex: texture_2d<f32>;
@group(0) @binding(2) var atlas_smp: sampler;
// Nearest-texel sampling for an image whose `sampling` row asked for it.
@group(0) @binding(3) var nearest_smp: sampler;

struct Instance {
    @location(0) pos: vec2<f32>,
    @location(1) size: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(3) border_color: vec4<f32>,
    // blur (shadows; for a mask glyph or an image, its turn in radians
    // about the quad's centre, which only a path's quads set), border_w (also the stroke width of a segment, and the
    // sampling flag of an image: 1 = nearest), kind (0 solid / 1 mask
    // glyph / 2 color glyph / 3 image / 4 subpixel glyph / 5 shadow /
    // 6 segment / 8 a group's picture; a texture quad arrives as 3 with
    // its own texture bound), grayscale LCD coverage in an opacity group
    @location(4) params: vec4<f32>,
    // atlas texels: x, y, w, h — or, for a segment, its two endpoints in
    // physical px: x0, y0, x1, y1 (the Rust side decodes the bits)
    @location(5) uv: vec4<f32>,
    // clip rect in physical px: x, y, w, h
    @location(6) clip: vec4<f32>,
    // corner radii, clockwise from the top-left: tl, tr, br, bl
    @location(7) radii: vec4<f32>,
    // radii of the clip itself, same order; all zero = a plain rect clip
    @location(8) clip_radii: vec4<f32>,
    //BEGIN_FULL
    // the turn every quad of its clip entry is drawn through (ADR 0043):
    // angle in radians (clockwise, y down), scale, tx, ty — the identity
    // (0, 1, 0, 0) on a frame that turns nothing
    @location(9) xform: vec4<f32>,
    // the clip in the quad's own space, before the turn: x, y, w, h
    @location(10) inner: vec4<f32>,
    // its radii, as clip_radii are the outer clip's
    @location(11) inner_radii: vec4<f32>,
    // the stretch before the turn (ADR 0043's 2026-10-28 amendment, scaleX /
    // scaleY): sx, sy, shear, unused - p becomes (sx·x + shear·y, sy·y);
    // the identity (1, 1, 0, 0) on a frame that stretches nothing
    @location(12) stretch: vec4<f32>,
    //END_FULL
};

struct VsOut {
    @builtin(position) frag_pos: vec4<f32>,
    @location(0) local: vec2<f32>,
    @location(1) size: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(3) border_color: vec4<f32>,
    @location(4) params: vec4<f32>,
    @location(5) uv: vec2<f32>,
    @location(6) clip: vec4<f32>,
    @location(7) radii: vec4<f32>,
    @location(8) clip_radii: vec4<f32>,
    // The instance's uv untouched, for a segment's endpoints: `uv` above
    // has been divided by the atlas size, which is right for a glyph and
    // meaningless here.
    @location(9) seg: vec4<f32>,
    // The fragment's position before the turn, in the quad's own space
    // (physical px): what the inner clip and a segment's capsule are
    // tested against. Affine in position, so the interpolation is exact.
    @location(10) pre: vec2<f32>,
    @location(11) inner: vec4<f32>,
    @location(12) inner_radii: vec4<f32>,
    // The fragment's place in the frame, physical px: where `frag_pos`
    // is in the frame's own pass, and where it is not in a group's,
    // whose viewport moves the group onto its place in a texture (ADR
    // 0056). What the clip is tested against. Affine, so exact.
    @location(13) screen: vec2<f32>,
};

fn kui_corner(vi: u32) -> vec2<f32> {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0), vec2<f32>(0.0, 1.0),
    );
    return corners[vi];
}

@vertex
fn vs_main(@builtin(vertex_index) vi: u32, inst: Instance) -> VsOut {
    let corner = kui_corner(vi);
    // A path's mask carries its turn in the blur slot, radians about the
    // quad's centre (kinds 1 and 3; a shadow's blur is a blur). `local`
    // and `uv` below stay the quad's own, so everything the fragment
    // stage reads turns with it and the clip, in framebuffer space, does
    // not (docs/adr/0041-a-mask-turns-about-its-centre.md).
    let k = u32(inst.params.z + 0.5);
    let angle = select(0.0, inst.params.x, k == 1u || k == 3u);
    var px = inst.pos + corner * inst.size;
    if angle != 0.0 {
        let rel = (corner - vec2<f32>(0.5, 0.5)) * inst.size;
        let cs = vec2<f32>(cos(angle), sin(angle));
        px = inst.pos + inst.size * 0.5
            + vec2<f32>(rel.x * cs.x - rel.y * cs.y, rel.x * cs.y + rel.y * cs.x);
    }
    // Then the node's turn (ADR 0043): the clip entry's transform,
    // `R(angle) · scale · U · p + t` with `U` its stretch, over the corner
    // the path's own turn left. Branchless — the identity is no stretch,
    // cos 0, sin 0, a scale of 1 and no move — so a frame that turns
    // nothing pays nine multiplies a vertex and no divergence. `pre` keeps
    // the corner before the turn.
    return kui_project(inst, corner, px);
}

fn kui_project(inst: Instance, corner: vec2<f32>, pre: vec2<f32>) -> VsOut {
    let k = u32(inst.params.z + 0.5);
    var px = pre;
    //BEGIN_FULL
    let xs = vec2<f32>(cos(inst.xform.x), sin(inst.xform.x));
    let st = vec2<f32>(
        pre.x * inst.stretch.x + pre.y * inst.stretch.z,
        pre.y * inst.stretch.y,
    );
    let sp = st * inst.xform.y;
    px = vec2<f32>(sp.x * xs.x - sp.y * xs.y, sp.x * xs.y + sp.y * xs.x) + inst.xform.zw;
    //END_FULL
    let ndc = vec2<f32>(
        px.x / globals.viewport.x * 2.0 - 1.0,
        1.0 - px.y / globals.viewport.y * 2.0,
    );

    var out: VsOut;
    out.frag_pos = vec4<f32>(ndc, 0.0, 1.0);
    out.local = corner * inst.size;
    out.size = inst.size;
    out.color = inst.color;
    out.border_color = inst.border_color;
    out.params = inst.params;
    // Nearest images must reach floor() in texel space. Normalizing
    // vertices first can move an exact boundary below its integer on
    // a non-power-of-two page, such as the 384-wide atlas.
    let texel = inst.uv.xy + corner * inst.uv.zw;
    out.uv = select(texel / globals.atlas_size, texel, k == 3u && inst.params.y > 0.5);
    out.clip = inst.clip;
    out.radii = inst.radii;
    out.clip_radii = inst.clip_radii;
    out.seg = inst.uv;
    out.pre = pre;
    //BEGIN_FULL
    out.inner = inst.inner;
    out.inner_radii = inst.inner_radii;
    //END_FULL
    out.screen = px;
    return out;
}

// Half-width of every SDF edge ramp, in physical px.
const AA: f32 = 0.75;

// How much of the pixel at `local` a box of `size` with `radii` covers,
// `d` its signed distance. A square-cornered box covers a pixel by the
// area of it inside the rect, so one on whole pixels is solid to its edge
// and two that share an edge add up to one there. The SDF ramp left a
// rect's outermost pixels at 93%, and every join of two rects — a
// selection's spans and rows, a list's bands — was a 2 px seam of what
// lay under them. A rounded one ramps its SDF over AA.
fn box_coverage(local: vec2<f32>, size: vec2<f32>, radii: vec4<f32>, d: f32) -> f32 {
    let lo = max(local - vec2<f32>(0.5, 0.5), vec2<f32>(0.0, 0.0));
    let hi = min(local + vec2<f32>(0.5, 0.5), size);
    let area = clamp(hi - lo, vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 1.0));
    return select(
        1.0 - smoothstep(-AA, AA, d),
        area.x * area.y,
        all(radii <= vec4<f32>(0.0)),
    );
}

// Signed distance to a box with one radius per corner. `p` is centered
// (y down), `radii` is tl, tr, br, bl; each is clamped to the half extents
// so oversized radii degrade to a pill, never a fold.
fn sd_rounded_box(p: vec2<f32>, half: vec2<f32>, radii: vec4<f32>) -> f32 {
    let right = p.x > 0.0;
    let bottom = p.y > 0.0;
    let top_r = select(radii.x, radii.y, right);
    let bottom_r = select(radii.w, radii.z, right);
    let r = select(top_r, bottom_r, bottom);
    let rr = min(r, min(half.x, half.y));
    let q = abs(p) - half + vec2<f32>(rr, rr);
    return length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - rr;
}

// Signed distance from `p` to the segment `a`–`b` with round caps of
// radius `r`: the capsule. A zero-length segment is a dot of radius `r`.
fn sd_segment(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let h = clamp(dot(pa, ba) / max(dot(ba, ba), 1e-6), 0.0, 1.0);
    return length(pa - ba * h) - r;
}

// A fragment's straight (non-premultiplied) color and its per-channel
// coverage. For everything but subpixel glyphs the coverage is the same in
// every channel, i.e. plain alpha.
struct Shaded {
    color: vec3<f32>,
    coverage: vec3<f32>,
};

fn shade(in: VsOut) -> Shaded {
    // The fragment in the frame (physical px, y down) — same space as
    // clip, in a group's pass as in the frame's. Clip via coverage (not
    // discard) to keep texture sampling in uniform control flow.
    let p = in.screen;
    var inside: f32;
    if all(in.clip_radii <= vec4<f32>(0.0)) {
        inside = f32(
            p.x >= in.clip.x && p.y >= in.clip.y
            && p.x <= in.clip.x + in.clip.z && p.y <= in.clip.y + in.clip.w
        );
    } else {
        // A clipping node with a radius rounds what it clips, so the
        // children of a rounded card stay inside its corners. One more SDF,
        // and only where a rounded clipper actually contains something:
        // clip_radii is zero on every quad of a frame with no rounded
        // clipper, and it comes off the instance, so the branch is uniform
        // across all of a quad's fragments.
        let ch = in.clip.zw * 0.5;
        let cd = sd_rounded_box(p - (in.clip.xy + ch), ch, in.clip_radii);
        inside = 1.0 - smoothstep(-AA, AA, cd);
    }
    // The clip from inside a turned subtree, in the quad's own space, so
    // against the position before the turn (ADR 0043, decision 5). On a
    // frame that turns nothing it is the clip that clips nothing, a box a
    // billion px across, and every fragment is deep inside it. Its edges
    // are turned on screen, so a square one is ramped over `AA` as a
    // rounded one is, or it stairs (backlog RG155).
    let q = in.pre;
    if !KUI_PLAIN {
        if all(in.inner_radii <= vec4<f32>(0.0)) {
            let ih = in.inner.zw * 0.5;
            let iq = abs(q - (in.inner.xy + ih)) - ih;
            inside *= 1.0 - smoothstep(-AA, AA, max(iq.x, iq.y));
        } else {
            let ih = in.inner.zw * 0.5;
            let id = sd_rounded_box(q - (in.inner.xy + ih), ih, in.inner_radii);
            inside *= 1.0 - smoothstep(-AA, AA, id);
        }
    }

    var kind = u32(in.params.z + 0.5);
    if KUI_KIND >= 0 { kind = u32(KUI_KIND); }

    // Most background pixels are fully inside a plain rectangle. Preserve
    // the existing SDF/AA at its edges; its interior needs no distance math.
    if kind == 0u && in.params.y <= 0.0 && all(in.radii <= vec4<f32>(0.0)) {
        let edge = min(in.local, in.size - in.local);
        if min(edge.x, edge.y) >= AA {
            return Shaded(in.color.rgb, vec3<f32>(in.color.a * inside));
        }
    }

    // Atlas and image textures have one mip level. Sample it explicitly
    // because the quad-kind branches need not have uniform control flow.
    if kind == 1u {
        // Alpha-mask glyph tinted by color.
        let a = textureSampleLevel(atlas_tex, atlas_smp, in.uv, 0.0).a;
        return Shaded(in.color.rgb, vec3<f32>(in.color.a * a * inside));
    }
    if kind == 2u {
        // Color bitmap glyph (emoji).
        let t = textureSampleLevel(atlas_tex, atlas_smp, in.uv, 0.0);
        return Shaded(t.rgb, vec3<f32>(t.a * in.color.a * inside));
    }
    if kind == 4u {
        // LCD subpixel glyph: the atlas holds one coverage per channel.
        let t = textureSampleLevel(atlas_tex, atlas_smp, in.uv, 0.0);
        var mask = t.rgb;
        if in.params.w != 0.0 {
            // A transparent group cannot retain three independent coverages.
            mask = vec3<f32>(max(t.r, max(t.g, t.b)));
        }
        return Shaded(in.color.rgb, mask * in.color.a * inside);
    }

    if !KUI_PLAIN && kind == 8u {
        // A group's picture (ADR 0056): the texels its pass drew, found
        // `seg.xy` from this pixel's place in the frame. They are
        // premultiplied (drawn over nothing), so straightened here for
        // the blend, and faded once by `color.a`.
        let t = textureLoad(atlas_tex, vec2<i32>(floor(in.screen + in.seg.xy)), 0);
        let rgb = min(t.rgb / max(t.a, 1e-6), vec3<f32>(1.0));
        return Shaded(rgb, vec3<f32>(t.a * in.color.a * inside));
    }

    if !KUI_PLAIN && kind == 6u {
        // A round-capped stroke between two endpoints, in the quad's own
        // space (the framebuffer's when nothing turns): the capsule SDF
        // against the fragment's position before the turn, half the stroke
        // width as its radius, ramped over the same AA as every other
        // edge. The quad is the bounding box padded past the ramp, so
        // nothing is cut by its edge.
        let d = sd_segment(q, in.seg.xy, in.seg.zw, in.params.y * 0.5);
        let cov = 1.0 - smoothstep(-AA, AA, d);
        return Shaded(in.color.rgb, vec3<f32>(in.color.a * cov * inside));
    }

    // Solid rounded rect with optional border, SDF antialiased. Images
    // share the SDF so radius rounds their corners too.
    let half = in.size * 0.5;

    if !KUI_PLAIN && kind == 5u {
        // Drop shadow: the quad is the shadow's shape inflated by `blur`
        // on every side, so inset by the same amount to get the shape back
        // and ramp the edge over the blur. A linear-ish ramp, not a true
        // Gaussian — one instanced quad, no second pass, and at UI blur
        // radii the difference does not read.
        let blur = in.params.x;
        let sh = max(in.size * 0.5 - vec2<f32>(blur, blur), vec2<f32>(0.0, 0.0));
        let sd = sd_rounded_box(in.local - half, sh, in.radii);
        let ramp = max(blur, AA);
        var a = in.color.a * (1.0 - smoothstep(-ramp, ramp, sd));
        // The node's own box knocked out, as CSS's box-shadow is: `seg`
        // holds its insets from this quad (left, top, right, bottom) and
        // `border_color` its radii. Covered exactly as the node's
        // background covers a pixel, so what the background leaves
        // uncovered at its edge is what the shadow fills, and a
        // translucent or faded node shows what is under it, not its
        // shadow. A knock-out of no size knocks nothing out.
        let ko = in.seg;
        let ksize = in.size - ko.xy - ko.zw;
        if ksize.x > 0.0 && ksize.y > 0.0 {
            let kl = in.local - ko.xy;
            let kd = sd_rounded_box(kl - ksize * 0.5, ksize * 0.5, in.border_color);
            a *= 1.0 - box_coverage(kl, ksize, in.border_color, kd);
        }
        return Shaded(in.color.rgb, vec3<f32>(a * inside));
    }

    let d = sd_rounded_box(in.local - half, half, in.radii);
    let coverage = box_coverage(in.local, in.size, in.radii, d);

    if kind == 3u {
        // Registered image tinted by color (white = as-is).
        // Sampling a texel center gives nearest filtering with the same sampler
        // as linear images. GLES requires one sampler per texture in a shader.
        // A flipped sprite can put its exclusive UV endpoint on the
        // rasterizer's inclusive edge. Keep that sample in its own crop.
        let crop = round(in.seg);
        let texel = clamp(floor(in.uv), crop.xy, crop.xy + crop.zw - vec2<f32>(1.0));
        let center = (texel + 0.5) / globals.atlas_size;
        let uv = select(in.uv, center, in.params.y > 0.5);
        let t = textureSampleLevel(atlas_tex, atlas_smp, uv, 0.0);
        return Shaded(t.rgb * in.color.rgb, vec3<f32>(t.a * in.color.a * coverage * inside));
    }

    var rgba = in.color;
    let bw = in.params.y;
    if !KUI_PLAIN && bw > 0.0 {
        let border_mix = 1.0 - smoothstep(-bw - AA, -bw + AA, d);
        rgba = mix(in.border_color, in.color, border_mix);
        // Border-only nodes (transparent fill) still show their outline.
        rgba.a = mix(in.border_color.a, in.color.a, border_mix);
    }
    return Shaded(rgba.rgb, vec3<f32>(rgba.a * coverage * inside));
}

//DUAL:struct FsOut {
//DUAL:    // Premultiplied color; blended with src = One, dst = 1 - mask.
//DUAL:    @location(0) @blend_src(0) color: vec4<f32>,
//DUAL:    // Per-channel coverage: the "alpha" each channel blends with.
//DUAL:    @location(0) @blend_src(1) mask: vec4<f32>,
//DUAL:};
//DUAL:
//DUAL:@fragment
//DUAL:fn fs_main(in: VsOut) -> FsOut {
//DUAL:    let s = shade(in);
//DUAL:    let a = max(s.coverage.r, max(s.coverage.g, s.coverage.b));
//DUAL:    return FsOut(vec4<f32>(s.color * s.coverage, a), vec4<f32>(s.coverage, a));
//DUAL:}

//SINGLE:@fragment
//SINGLE:fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
//SINGLE:    // No per-channel blending: subpixel coverage collapses to its union
//SINGLE:    // (the atlas alpha), i.e. a grayscale mask.
//SINGLE:    let s = shade(in);
//SINGLE:    let a = max(s.coverage.r, max(s.coverage.g, s.coverage.b));
//SINGLE:    return vec4<f32>(s.color, a);
//SINGLE:}
