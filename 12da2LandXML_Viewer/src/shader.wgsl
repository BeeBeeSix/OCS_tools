struct Uniforms {
    view_proj: mat4x4<f32>,
    // Plan-view clipping: [min_x, min_y, max_x, max_y] in local space
    clip_box: vec4<f32>,
    // Optional arbitrary plan-view half-plane: [nx, ny, distance, enabled (0.0 or 1.0)]
    clip_plane: vec4<f32>,
    // [min_z, max_z, contour_interval, wireframe_alpha]
    shading_params: vec4<f32>,
    // [sun_x, sun_y, sun_z, color_mode]
    // color_mode: 0 = Elevation, 1 = Cut/Fill Isopach, 2 = Slope Angle, 3 = Aspect Direction, 4 = Elevation Bands
    sun_and_mode: vec4<f32>,
    // [poly_vertex_count, cut_fill_range, band_step, 0.0]
    poly_and_ramp: vec4<f32>,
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

fn point_in_polygon(p: vec2<f32>, count: u32) -> bool {
    if (count < 3u) {
        return true;
    }
    var inside: bool = false;
    var j: u32 = count - 1u;
    for (var i: u32 = 0u; i < count; i = i + 1u) {
        let pi = clip_poly[i];
        let pj = clip_poly[j];
        let intersect = ((pi.y > p.y) != (pj.y > p.y)) &&
            (p.x < (pj.x - pi.x) * (p.y - pi.y) / ((pj.y - pi.y) + 1e-7) + pi.x);
        if (intersect) {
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
    let r = max(max_range, 0.05);
    let norm = clamp(dz / r, -1.0, 1.0);
    let neutral = vec3<f32>(0.82, 0.83, 0.85);
    if (norm < -0.01) {
        // Cut (Design below Reference): Light Coral -> Deep Red
        let deep_cut = vec3<f32>(0.82, 0.12, 0.15);
        return mix(neutral, deep_cut, pow(-norm, 0.75));
    } else if (norm > 0.01) {
        // Fill (Design above Reference): Sky Blue -> Deep Cobalt
        let deep_fill = vec3<f32>(0.12, 0.38, 0.88);
        return mix(neutral, deep_fill, pow(norm, 0.75));
    }
    return vec3<f32>(0.35, 0.78, 0.42); // On-grade tolerance band
}

fn slope_color(n: vec3<f32>) -> vec3<f32> {
    // Slope angle from vertical Z axis (0 deg = flat, 45+ deg = steep)
    let cos_theta = clamp(n.z, 0.0, 1.0);
    let deg = acos(cos_theta) * 57.29578;
    let t = clamp(deg / 45.0, 0.0, 1.0);
    let flat = vec3<f32>(0.20, 0.72, 0.38);
    let mid = vec3<f32>(0.95, 0.82, 0.22);
    let steep = vec3<f32>(0.85, 0.18, 0.18);
    if (t < 0.5) {
        return mix(flat, mid, t * 2.0);
    }
    return mix(mid, steep, (t - 0.5) * 2.0);
}

fn aspect_color(n: vec3<f32>) -> vec3<f32> {
    let horiz = length(n.xy);
    if (horiz < 0.015) {
        return vec3<f32>(0.65, 0.65, 0.68); // Flat ground
    }
    // Azimuth angle in XY plane (+Y North, +X East)
    let angle = atan2(n.x, n.y); // -PI..PI
    let hue = fract(angle / 6.2831853 + 1.0);
    let k = vec3<f32>(1.0, 2.0 / 3.0, 1.0 / 3.0);
    let p = abs(fract(vec3<f32>(hue) + k) * 6.0 - 3.0);
    return clamp(p - 1.0, vec3<f32>(0.0), vec3<f32>(1.0)) * 0.85 + 0.15;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    // 1. Plan-view XY Bounding Box Clipping
    if (in.local_pos.x < u.clip_box.x || in.local_pos.y < u.clip_box.y ||
        in.local_pos.x > u.clip_box.z || in.local_pos.y > u.clip_box.w) {
        discard;
    }

    // 2. Plan-view Arbitrary Line/Section Clipping
    if (u.clip_plane.w > 0.5) {
        let side = dot(in.local_pos.xy, u.clip_plane.xy) - u.clip_plane.z;
        if (side > 0.0) {
            discard;
        }
    }

    // 3. Plan-view Arbitrary Polygon Clipping (Storage Buffer)
    let poly_count = u32(u.poly_and_ramp.x + 0.5);
    if (poly_count >= 3u) {
        if (!point_in_polygon(in.local_pos.xy, poly_count)) {
            discard;
        }
    }

    let n = normalize(in.normal);
    let z_range = max(u.shading_params.y - u.shading_params.x, 0.001);
    let t_elev = (in.world_z - u.shading_params.x) / z_range;
    let mode = u32(u.sun_and_mode.w + 0.5);

    // 4. Select Surface Shading Ramp
    var base_color: vec3<f32>;
    if (mode == 1u) {
        base_color = cut_fill_color(in.delta_z, u.poly_and_ramp.y);
    } else if (mode == 2u) {
        base_color = slope_color(n);
    } else if (mode == 3u) {
        base_color = aspect_color(n);
    } else if (mode == 4u) {
        let band_step = max(u.poly_and_ramp.z, 0.1);
        let band_z = floor(in.world_z / band_step) * band_step;
        let t_band = (band_z - u.shading_params.x) / z_range;
        base_color = hypsometric_color(t_band);
    } else {
        base_color = hypsometric_color(t_elev);
    }

    // 5. Directional Hillshading
    let light_dir = normalize(u.sun_and_mode.xyz);
    let ndotl = max(dot(n, light_dir), 0.0);
    let shade = 0.42 + 0.58 * ndotl;
    base_color *= shade;

    // 6. Screen-space Anti-Aliased Contour Lines (Elevation or Cut/Fill Isopach)
    let interval = u.shading_params.z;
    if (interval > 0.0) {
        let scalar = select(in.world_z, in.delta_z, mode == 1u);
        let coord = scalar / interval;
        let grid = abs(fract(coord - 0.5) - 0.5) / fwidth(coord);
        let line = min(grid, 1.0);
        let is_major = abs(fract(coord / 5.0 - 0.5) - 0.5) < 0.1;
        let contour_alpha = (1.0 - line) * select(0.32, 0.72, is_major);
        base_color = mix(base_color, vec3<f32>(0.07, 0.07, 0.08), contour_alpha);
    }

    // 7. Barycentric TIN Triangle Edge Wireframe Overlay
    let wire_alpha = u.shading_params.w;
    if (wire_alpha > 0.001) {
        let d = fwidth(in.barycentric);
        let a3 = smoothstep(vec3<f32>(0.0), d * 1.15, in.barycentric);
        let edge_factor = 1.0 - min(min(a3.x, a3.y), a3.z);
        base_color = mix(base_color, vec3<f32>(0.05, 0.05, 0.06), edge_factor * wire_alpha);
    }

    return vec4<f32>(base_color, 1.0);
}
