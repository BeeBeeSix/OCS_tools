struct Uniforms {
    view_proj: mat4x4<f32>,
    // Plan-view clipping: [min_x, min_y, max_x, max_y] in local space
    clip_box: vec4<f32>,
    // Optional arbitrary plan-view half-plane: [nx, ny, distance, enabled (0.0 or 1.0)]
    clip_plane: vec4<f32>,
    // [min_z, max_z, contour_interval, wireframe_mix]
    shading_params: vec4<f32>,
    sun_dir: vec4<f32>,
};

@group(0) @binding(0)
var<uniform> u: Uniforms;

struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) world_z: f32,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) local_pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) world_z: f32,
};

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    out.clip_position = u.view_proj * vec4<f32>(in.position, 1.0);
    out.local_pos = in.position;
    out.normal = in.normal;
    out.world_z = in.world_z;
    return out;
}

// Civil-engineering hypsometric color ramp (Blue -> Green -> Yellow -> Brown -> White)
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

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    // 1. Plan-view XY Bounding Box Clipping
    if (in.local_pos.x < u.clip_box.x || in.local_pos.y < u.clip_box.y ||
        in.local_pos.x > u.clip_box.z || in.local_pos.y > u.clip_box.w) {
        discard;
    }

    // 2. Plan-view Arbitrary Line/Section Clipping (e.g., road chainage slice)
    if (u.clip_plane.w > 0.5) {
        let side = dot(in.local_pos.xy, u.clip_plane.xy) - u.clip_plane.z;
        if (side > 0.0) {
            discard;
        }
    }

    // 3. Elevation Normalization & Base Color
    let z_range = max(u.shading_params.y - u.shading_params.x, 0.001);
    let t = (in.world_z - u.shading_params.x) / z_range;
    var base_color = hypsometric_color(t);

    // 4. Hillshading (Ambient + Diffuse)
    let n = normalize(in.normal);
    let light_dir = normalize(u.sun_dir.xyz);
    let ndotl = max(dot(n, light_dir), 0.0);
    let shade = 0.35 + 0.65 * ndotl;
    base_color *= shade;

    // 5. Screen-space Anti-Aliased Contour Lines
    let interval = u.shading_params.z;
    if (interval > 0.0) {
        let coord = in.world_z / interval;
        let grid = abs(fract(coord - 0.5) - 0.5) / fwidth(coord);
        let line = min(grid, 1.0);
        // Darken every 5th contour (major contour)
        let is_major = abs(fract(coord / 5.0 - 0.5) - 0.5) < 0.1;
        let contour_alpha = (1.0 - line) * select(0.35, 0.75, is_major);
        base_color = mix(base_color, vec3<f32>(0.08, 0.08, 0.08), contour_alpha);
    }

    return vec4<f32>(base_color, 1.0);
}
