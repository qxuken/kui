fn fragment(in: FragmentIn, params: array<vec4<f32>, 4>) -> vec4<f32> {
    var v: array<vec2<f32>, 8>;
    for (var i = 0; i < 4; i++) {
        v[i * 2] = params[i].xy * in.size;
        v[i * 2 + 1] = params[i].zw * in.size;
    }
    // For an area the last two vertices close the strip on the same
    // baseline. The redundant final y instead says which ends continue.
    let joins = select(0u, u32(params[3].w), AREA_STRIP);
    let left = (joins & 1u) != 0u;
    let right = (joins & 2u) != 0u;
    var p = in.local;
    if AREA_STRIP {
        v[7].y = v[6].y;
        // A shared cut belongs to the strip on its right. Use a small
        // subpixel tolerance for interpolation across different quads.
        let epsilon = 0.0001;
        if (left && p.x < v[0].x - epsilon) || (right && p.x >= v[5].x - epsilon) {
            return vec4<f32>(0.0);
        }
        if left {
            p.x = max(p.x, v[0].x + epsilon);
        }
    }
    var d = dot(p - v[0], p - v[0]);
    var s = 1.0;
    var j = 7;
    for (var i = 0; i < 8; i++) {
        let e = v[j] - v[i];
        let w = p - v[i];
        let ee = dot(e, e);
        if ee > 0.0 {
            let b = w - e * clamp(dot(w, e) / ee, 0.0, 1.0);
            // Internal edges count for winding but have no coverage ramp.
            if !((left && i == 0) || (right && i == 6)) {
                d = min(d, dot(b, b));
            }
            let c = vec3<bool>((p.y >= v[i].y), (p.y < v[j].y), (e.x * w.y > e.y * w.x));
            if all(c) || all(!c) {
                s = -s;
            }
        }
        j = i;
    }
    let dist = s * sqrt(d);
    let cov = clamp(0.5 - dist, 0.0, 1.0);
    return vec4<f32>(in.color.rgb, cov);
}
