struct Uniforms {
    view_proj: mat4x4<f32>,
    clip_box: vec4<f32>,
    clip_plane: vec4<f32>,
    shading_params: vec4<f32>,
    sun_dir: vec4<f32>,
    mode_params: vec4<f32>, // [mode (0..4), poly_count, band_step, cut_fill_range]
};

@group(0) @binding(0)
var<uniform> u: Uniforms;

@group(0) @binding(1)
var<storage, read> clip_poly: array<vec2<f32>>;

struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) world_z: f32,
    @location(3) barycentric: vec3<f32>,
    @location(4) delta_z: f32,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) local_pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) world_z: f32,
    @location(3) barycentric: vec3<f32>,
    @location(4) delta_z: f32,
};

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    out.clip_position = u.view_proj * vec4<f32>(in.position, 1.0);
    out.local_pos = in.position;
    out.normal = in.normal;
    out.world_z = in.world_z;
    out.barycentric = in.barycentric;
    out.delta_z = in.delta_z;
    return out;
}

fn point_in_poly(p: vec2<f32>, count: u32) -> bool {
    var inside = false;
    var j = count - 1u;
    for (var i = 0u; i < count; i = i + 1u) {
        let pi = clip_poly[i];
        let pj = clip_poly[j];
        if (((pi.y > p.y) != (pj.y > p.y)) &&
            (p.x < (pj.x - pi.x) * (p.y - pi.y) / ((pj.y - pi.y) + 1e-6) + pi.x)) {
            inside = !inside;
        }
        j = i;
    }
    return inside;
}

fn hypsometric_color(t: f32) -> vec3<f32> {
    let c0 = vec3<f32>(0.15, 0.35, 0.65);
    let c1 = vec3<f32>(0.25, 0.65, 0.35);
    let c2 = vec3<f32>(0.85, 0.80, 0.30);
    let c3 = vec3<f32>(0.55, 0.35, 0.20);
    let c4 = vec3<f32>(0.95, 0.95, 0.95);

    let s = clamp(t, 0.0, 1.0) * 4.0;
    if (s < 1.0) { return mix(c0, c1, fract(s)); }
    if (s < 2.0) { return mix(c1, c2, fract(s)); }
    if (s < 3.0) { return mix(c2, c3, fract(s)); }
    return mix(c3, c4, fract(s));
}

fn cut_fill_color(dz: f32, max_range: f32) -> vec3<f32> {
    let t = clamp(dz / max(max_range, 0.05), -1.0, 1.0);
    let neutral = vec3<f32>(0.82, 0.84, 0.86);
    if (t < 0.0) {
        // Cut: Neutral -> Orange -> Deep Red
        let a = -t;
        return mix(neutral, vec3<f32>(0.90, 0.14, 0.14), pow(a, 0.75));
    } else {
        // Fill: Neutral -> Cyan -> Deep Blue
        return mix(neutral, vec3<f32>(0.12, 0.42, 0.92), pow(t, 0.75));
    }
}

fn slope_color(n: vec3<f32>) -> vec3<f32> {
    let angle_deg = degrees(acos(clamp(n.z, 0.0, 1.0)));
    let t = clamp(angle_deg / 45.0, 0.0, 1.0);
    let c0 = vec3<f32>(0.20, 0.72, 0.32); // Flat (0 deg) - Green
    let c1 = vec3<f32>(0.95, 0.85, 0.20); // Moderate (15 deg) - Yellow
    let c2 = vec3<f32>(0.95, 0.45, 0.12); // Steep (30 deg) - Orange
    let c3 = vec3<f32>(0.85, 0.10, 0.20); // Very steep (45+ deg) - Red
    let s = t * 3.0;
    if (s < 1.0) { return mix(c0, c1, fract(s)); }
    if (s < 2.0) { return mix(c1, c2, fract(s)); }
    return mix(c2, c3, fract(s));
}

fn aspect_color(n: vec3<f32>) -> vec3<f32> {
    if (length(n.xy) < 0.01) {
        return vec3<f32>(0.65, 0.65, 0.68); // Flat triangles
    }
    // Compass azimuth (0 = North/+Y, 90 = East/+X)
    let az = atan2(n.x, n.y);
    let hue = fract(az / 6.2831853 + 1.0);
    let r = abs(hue * 6.0 - 3.0) - 1.0;
    let g = 2.0 - abs(hue * 6.0 - 2.0);
    let b = 2.0 - abs(hue * 6.0 - 4.0);
    return clamp(vec3<f32>(r, g, b), vec3<f32>(0.0), vec3<f32>(1.0)) * 0.85 + 0.1;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    // 1. XY Clip Box
    if (in.local_pos.x < u.clip_box.x || in.local_pos.y < u.clip_box.y ||
        in.local_pos.x > u.clip_box.z || in.local_pos.y > u.clip_box.w) {
        discard;
    }

    // 2. Azimuth Section Plane Clip
    if (u.clip_plane.w > 0.5) {
        if (dot(in.local_pos.xy, u.clip_plane.xy) - u.clip_plane.z > 0.0) {
            discard;
        }
    }

    // 3. Polygon Clip Storage Buffer
    let poly_count = u32(u.mode_params.y + 0.5);
    if (poly_count >= 3u && !point_in_poly(in.local_pos.xy, poly_count)) {
        discard;
    }

    let n = normalize(in.normal);
    let mode = u32(u.mode_params.x + 0.5);
    let z_range = max(u.shading_params.y - u.shading_params.x, 0.001);
    let t_elev = (in.world_z - u.shading_params.x) / z_range;

    var base_color: vec3<f32>;
    if (mode == 1u) {
        base_color = cut_fill_color(in.delta_z, u.mode_params.w);
    } else if (mode == 2u) {
        base_color = slope_color(n);
    } else if (mode == 3u) {
        base_color = aspect_color(n);
    } else if (mode == 4u) {
        let step_m = max(u.mode_params.z, 0.05);
        let band_z = floor(in.world_z / step_m) * step_m;
        let t_band = (band_z - u.shading_params.x) / z_range;
        base_color = hypsometric_color(t_band);
    } else {
        base_color = hypsometric_color(t_elev);
    }

    // Hillshade (softer in Aspect/Slope modes so colors stay true)
    let ndotl = max(dot(n, normalize(u.sun_dir.xyz)), 0.0);
    let shade = select(0.45 + 0.55 * ndotl, 0.78 + 0.22 * ndotl, mode == 2u || mode == 3u);
    base_color *= shade;

    // Anti-aliased Contour / Isopach Lines
    let interval = u.shading_params.z;
    if (interval > 0.0) {
        let scalar = select(in.world_z, in.delta_z, mode == 1u);
        let coord = scalar / interval;
        let grid = abs(fract(coord - 0.5) - 0.5) / max(fwidth(coord), 1e-5);
        let line = min(grid, 1.0);
        let is_major = abs(fract(coord / 5.0 - 0.5) - 0.5) < 0.08;
        let alpha = (1.0 - line) * select(0.35, 0.75, is_major);
        base_color = mix(base_color, vec3<f32>(0.06, 0.06, 0.06), alpha);
    }

    // Barycentric TIN Triangle Wireframe Overlay
    let wire_alpha = u.shading_params.w;
    if (wire_alpha > 0.001) {
        let fw = max(fwidth(in.barycentric), vec3<f32>(1e-5));
        let edge_dist = smoothstep(vec3<f32>(0.0), fw * 1.35, in.barycentric);
        let edge = 1.0 - min(min(edge_dist.x, edge_dist.y), edge_dist.z);
        base_color = mix(base_color, vec3<f32>(0.05, 0.05, 0.08), edge * wire_alpha);
    }

    return vec4<f32>(base_color, 1.0);
}
