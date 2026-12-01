use glam::{DVec3, Vec2, Vec3};
use quick_xml::events::Event;
use quick_xml::reader::Reader;
use std::collections::HashMap;

#[repr(C)]
#[derive(Copy, Clone, bytemuck::Pod, bytemuck::Zeroable)]
pub struct TinVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub world_z: f32,
    pub barycentric: [f32; 3],
    pub delta_z: f32,
}


pub use crate::export::*;

#[derive(Clone, Debug)]
pub struct NamedPolygon {
    pub name: String,
    pub points: Vec<Vec2>,
}

#[derive(Clone, Debug)]
pub struct TinTriangle {
    pub p0: Vec3,
    pub p1: Vec3,
    pub p2: Vec3,
    pub world_z0: f32,
    pub world_z1: f32,
    pub world_z2: f32,
    pub slope_ratio: f32, // rise / run (tan(theta))
}

impl TinTriangle {
    pub fn barycentric_2d(&self, p: Vec2) -> Option<(f32, f32, f32)> {
        let a = Vec2::new(self.p0.x, self.p0.y);
        let b = Vec2::new(self.p1.x, self.p1.y);
        let c = Vec2::new(self.p2.x, self.p2.y);

        let v0 = b - a;
        let v1 = c - a;
        let v2 = p - a;

        let d00 = v0.dot(v0);
        let d01 = v0.dot(v1);
        let d11 = v1.dot(v1);
        let d20 = v2.dot(v0);
        let d21 = v2.dot(v1);

        let denom = d00 * d11 - d01 * d01;
        if denom.abs() < 1e-8 {
            return None;
        }
        let inv_denom = 1.0 / denom;
        let v = (d11 * d20 - d01 * d21) * inv_denom;
        let w = (d00 * d21 - d01 * d20) * inv_denom;
        let u = 1.0 - v - w;

        const EPS: f32 = -1e-4;
        if u >= EPS && v >= EPS && w >= EPS {
            Some((u, v, w))
        } else {
            None
        }
    }

    pub fn interpolate_z(&self, u: f32, v: f32, w: f32) -> f32 {
        u * self.world_z0 + v * self.world_z1 + w * self.world_z2
    }
}

#[derive(Clone, Debug)]
pub struct CursorSample {
    pub rl: f32,
    pub slope_pct: f32,
    pub slope_deg: f32,
    pub one_in_x: Option<f32>,
}

#[derive(Clone)] 
pub struct SpatialTinIndex {
    pub triangles: Vec<TinTriangle>,
    min_xy: Vec2,
    cell_size: f32,
    cols: usize,
    rows: usize,
    cells: Vec<Vec<usize>>,
}

impl SpatialTinIndex {
    pub fn new(triangles: Vec<TinTriangle>, min_b: Vec3, max_b: Vec3) -> Self {
        let min_xy = Vec2::new(min_b.x, min_b.y);
        let extent = Vec2::new(
            (max_b.x - min_b.x).max(1.0),
            (max_b.y - min_b.y).max(1.0),
        );
        let target_cells = (triangles.len() as f32).sqrt().clamp(8.0, 128.0);
        let cell_size = (extent.x.max(extent.y) / target_cells).max(1.0);
        let cols = ((extent.x / cell_size).ceil() as usize).max(1);
        let rows = ((extent.y / cell_size).ceil() as usize).max(1);

        let mut cells = vec![Vec::new(); cols * rows];
        for (idx, tri) in triangles.iter().enumerate() {
            let tri_min_x = tri.p0.x.min(tri.p1.x).min(tri.p2.x);
            let tri_max_x = tri.p0.x.max(tri.p1.x).max(tri.p2.x);
            let tri_min_y = tri.p0.y.min(tri.p1.y).min(tri.p2.y);
            let tri_max_y = tri.p0.y.max(tri.p1.y).max(tri.p2.y);

            let c0 = (((tri_min_x - min_xy.x) / cell_size).floor() as isize).clamp(0, cols as isize - 1) as usize;
            let c1 = (((tri_max_x - min_xy.x) / cell_size).floor() as isize).clamp(0, cols as isize - 1) as usize;
            let r0 = (((tri_min_y - min_xy.y) / cell_size).floor() as isize).clamp(0, rows as isize - 1) as usize;
            let r1 = (((tri_max_y - min_xy.y) / cell_size).floor() as isize).clamp(0, rows as isize - 1) as usize;

            for r in r0..=r1 {
                for c in c0..=c1 {
                    cells[r * cols + c].push(idx);
                }
            }
        }

        Self {
            triangles,
            min_xy,
            cell_size,
            cols,
            rows,
            cells,
        }
    }

    pub fn sample_at(&self, p: Vec2) -> Option<CursorSample> {
        let c = ((p.x - self.min_xy.x) / self.cell_size).floor() as isize;
        let r = ((p.y - self.min_xy.y) / self.cell_size).floor() as isize;
        if c < 0 || r < 0 || c >= self.cols as isize || r >= self.rows as isize {
            return None;
        }
        let cell_idx = (r as usize) * self.cols + (c as usize);
        for &tri_idx in &self.cells[cell_idx] {
            let tri = &self.triangles[tri_idx];
            if let Some((u, v, w)) = tri.barycentric_2d(p) {
                let rl = tri.interpolate_z(u, v, w);
                let ratio = tri.slope_ratio;
                let slope_pct = ratio * 100.0;
                let slope_deg = ratio.atan().to_degrees();
                let one_in_x = if ratio > 1e-4 {
                    Some(1.0 / ratio)
                } else {
                    None
                };
                return Some(CursorSample {
                    rl,
                    slope_pct,
                    slope_deg,
                    one_in_x,
                });
            }
        }
        None
    }
}

#[derive(Clone)]
pub struct TinMesh {
    pub name: String,
    pub vertices: Vec<TinVertex>,
    pub indices: Vec<u32>,
    pub min_bounds: Vec3,
    pub max_bounds: Vec3,
    pub spatial: SpatialTinIndex,
}

impl TinMesh {
    pub fn compute_cut_fill_against(&mut self, reference: &TinMesh) -> (f32, f32) {
        let mut min_d = f32::MAX;
        let mut max_d = f32::MIN;
        for v in &mut self.vertices {
            let p = Vec2::new(v.position[0], v.position[1]);
            if let Some(ref_sample) = reference.spatial.sample_at(p) {
                let dz = v.world_z - ref_sample.rl;
                v.delta_z = dz;
                min_d = min_d.min(dz);
                max_d = max_d.max(dz);
            } else {
                v.delta_z = 0.0;
            }
        }
        if min_d > max_d {
            (-1.0, 1.0)
        } else {
            (min_d, max_d)
        }
    }

    pub fn clear_cut_fill(&mut self) {
        for v in &mut self.vertices {
            v.delta_z = 0.0;
        }
    }
}

pub struct LandXmlBundle {
    pub surfaces: Vec<TinMesh>,
    pub boundaries: Vec<NamedPolygon>,
    pub origin_offset: DVec3,
    pub global_min: Vec3,
    pub global_max: Vec3,
}

#[derive(Clone, Debug)]
pub struct SectionSurfaceProfile {
    pub name: String,
    pub points: Vec<(f32, Option<f32>)>, // (chainage_m, rl)
}

#[derive(Clone, Debug, Default)]
pub struct VolumeSummary {
    pub cut_m3: f64,
    pub fill_m3: f64,
    pub net_m3: f64,
    pub area_m2: f64,
}

pub struct ClipRules<'a> {
    pub clip_box: [f32; 4],   // [min_x, min_y, max_x, max_y]
    pub clip_plane: [f32; 4], // [nx, ny, dist, enabled]
    pub polygon: Option<&'a [Vec2]>,
}

pub fn point_in_polygon(p: Vec2, poly: &[Vec2]) -> bool {
    if poly.len() < 3 {
        return true;
    }
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let pi = poly[i];
        let pj = poly[j];
        let intersect = ((pi.y > p.y) != (pj.y > p.y))
            && (p.x < (pj.x - pi.x) * (p.y - pi.y) / ((pj.y - pi.y) + 1e-9) + pi.x);
        if intersect {
            inside = !inside;
        }
        j = i;
    }
    inside
}

impl ClipRules<'_> {
    pub fn contains(&self, p: Vec2) -> bool {
        if p.x < self.clip_box[0]
            || p.y < self.clip_box[1]
            || p.x > self.clip_box[2]
            || p.y > self.clip_box[3]
        {
            return false;
        }
        if self.clip_plane[3] > 0.5 {
            let side = p.x * self.clip_plane[0] + p.y * self.clip_plane[1] - self.clip_plane[2];
            if side > 0.0 {
                return false;
            }
        }
        if let Some(poly) = self.polygon {
            if poly.len() >= 3 && !point_in_polygon(p, poly) {
                return false;
            }
        }
        true
    }
}

pub fn sample_section_profile(
    surfaces: &[TinMesh],
    start: Vec2,
    end: Vec2,
    num_samples: usize,
) -> (f32, Vec<SectionSurfaceProfile>) {
    let total_len = start.distance(end);
    let steps = num_samples.max(2);
    let mut profiles = Vec::with_capacity(surfaces.len());

    for surf in surfaces {
        let mut pts = Vec::with_capacity(steps);
        for i in 0..steps {
            let t = i as f32 / (steps - 1) as f32;
            let p = start.lerp(end, t);
            let ch = total_len * t;
            let rl = surf.spatial.sample_at(p).map(|s| s.rl);
            pts.push((ch, rl));
        }
        profiles.push(SectionSurfaceProfile {
            name: surf.name.clone(),
            points: pts,
        });
    }

    (total_len, profiles)
}

pub fn calculate_volumes(
    active: &TinMesh,
    reference: &TinMesh,
    clip: &ClipRules<'_>,
) -> VolumeSummary {
    let mut summary = VolumeSummary::default();

    const SUBS: usize = 4;
    let inv_n = 1.0 / SUBS as f32;

    for tri in &active.spatial.triangles {
        let a = Vec2::new(tri.p0.x, tri.p0.y);
        let b = Vec2::new(tri.p1.x, tri.p1.y);
        let c = Vec2::new(tri.p2.x, tri.p2.y);

        let area2 = ((b.x - a.x) * (c.y - a.y) - (c.x - a.x) * (b.y - a.y)).abs();
        let tri_area = (area2 * 0.5) as f64;
        if tri_area < 1e-6 {
            continue;
        }
        let sub_area = tri_area / ((SUBS * SUBS) as f64);

        for i in 0..SUBS {
            for j in 0..(SUBS - i) {
                let u1 = (i as f32 + 1.0 / 3.0) * inv_n;
                let v1 = (j as f32 + 1.0 / 3.0) * inv_n;
                let w1 = 1.0 - u1 - v1;
                let p1 = a * u1 + b * v1 + c * w1;

                if clip.contains(p1) {
                    if let Some(ref_s) = reference.spatial.sample_at(p1) {
                        let z_act = tri.interpolate_z(u1, v1, w1);
                        let dz = (z_act - ref_s.rl) as f64;
                        summary.area_m2 += sub_area;
                        if dz >= 0.0 {
                            summary.fill_m3 += dz * sub_area;
                        } else {
                            summary.cut_m3 += (-dz) * sub_area;
                        }
                    }
                }

                if i + j + 1 < SUBS {
                    let u2 = (i as f32 + 2.0 / 3.0) * inv_n;
                    let v2 = (j as f32 + 2.0 / 3.0) * inv_n;
                    let w2 = 1.0 - u2 - v2;
                    let p2 = a * u2 + b * v2 + c * w2;

                    if clip.contains(p2) {
                        if let Some(ref_s) = reference.spatial.sample_at(p2) {
                            let z_act = tri.interpolate_z(u2, v2, w2);
                            let dz = (z_act - ref_s.rl) as f64;
                            summary.area_m2 += sub_area;
                            if dz >= 0.0 {
                                summary.fill_m3 += dz * sub_area;
                            } else {
                                summary.cut_m3 += (-dz) * sub_area;
                            }
                        }
                    }
                }
            }
        }
    }

    summary.net_m3 = summary.fill_m3 - summary.cut_m3;
    summary
}

struct RawSurface {
    name: String,
    points: HashMap<u32, DVec3>,
    faces: Vec<[u32; 3]>,
}

struct RawPolygon {
    name: String,
    points: Vec<DVec3>,
}

pub fn parse_landxml_bundle(xml_content: &str) -> Result<LandXmlBundle, Box<dyn std::error::Error>> {
    let mut reader = Reader::from_str(xml_content);
    reader.config_mut().trim_text(true);

    let mut raw_surfaces: Vec<RawSurface> = Vec::new();
    let mut raw_polygons: Vec<RawPolygon> = Vec::new();

    let mut cur_surface: Option<RawSurface> = None;
    let mut cur_poly: Option<RawPolygon> = None;
    let mut cur_point_id: Option<u32> = None;
    let mut skip_face = false;

    let mut in_p = false;
    let mut in_f = false;
    let mut in_pnt_list = false;

    loop {
        match reader.read_event()? {
            Event::Start(e) => match e.name().as_ref() {
                b"Surface" => {
                    let mut name = format!("Surface {}", raw_surfaces.len() + 1);
                    for attr in e.attributes().flatten() {
                        if attr.key.as_ref() == b"name" {
                            name = String::from_utf8_lossy(&attr.value).into_owned();
                        }
                    }
                    cur_surface = Some(RawSurface {
                        name,
                        points: HashMap::new(),
                        faces: Vec::new(),
                    });
                }
                b"P" => {
                    in_p = true;
                    for attr in e.attributes().flatten() {
                        if attr.key.as_ref() == b"id" {
                            cur_point_id = std::str::from_utf8(&attr.value)?.parse().ok();
                        }
                    }
                }
                b"F" => {
                    in_f = true;
                    skip_face = false;
                    for attr in e.attributes().flatten() {
                        if attr.key.as_ref() == b"i" && attr.value.as_ref() == b"1" {
                            skip_face = true;
                        }
                    }
                }
                b"Boundary" | b"PlanFeature" | b"Breakline" => {
                    let mut name = format!("Boundary {}", raw_polygons.len() + 1);
                    for attr in e.attributes().flatten() {
                        if attr.key.as_ref() == b"name" {
                            name = String::from_utf8_lossy(&attr.value).into_owned();
                        }
                    }
                    cur_poly = Some(RawPolygon {
                        name,
                        points: Vec::new(),
                    });
                }
                b"PntList2D" | b"PntList3D" => {
                    in_pnt_list = true;
                }
                _ => {}
            },
            Event::Text(e) => {
                let text = e.unescape()?;
                if in_p {
                    if let (Some(surf), Some(id)) = (cur_surface.as_mut(), cur_point_id) {
                        let coords: Vec<f64> = text
                            .split_whitespace()
                            .filter_map(|s| s.parse().ok())
                            .collect();
                        if coords.len() >= 3 {
                            // LandXML: Northing (Y), Easting (X), Elevation (Z)
                            surf.points.insert(id, DVec3::new(coords[1], coords[0], coords[2]));
                        }
                    }
                } else if in_f && !skip_face {
                    if let Some(surf) = cur_surface.as_mut() {
                        let ids: Vec<u32> = text
                            .split_whitespace()
                            .filter_map(|s| s.parse().ok())
                            .collect();
                        if ids.len() == 3 {
                            surf.faces.push([ids[0], ids[1], ids[2]]);
                        }
                    }
                } else if in_pnt_list {
                    if let Some(poly) = cur_poly.as_mut() {
                        let nums: Vec<f64> = text
                            .split_whitespace()
                            .filter_map(|s| s.parse().ok())
                            .collect();
                        let stride = if nums.len() % 3 == 0 && nums.len() >= 6 { 3 } else { 2 };
                        for chunk in nums.chunks(stride) {
                            if chunk.len() >= 2 {
                                poly.points.push(DVec3::new(chunk[1], chunk[0], 0.0));
                            }
                        }
                    }
                }
            }
            Event::End(e) => match e.name().as_ref() {
                b"Surface" => {
                    if let Some(surf) = cur_surface.take() {
                        if !surf.faces.is_empty() {
                            raw_surfaces.push(surf);
                        }
                    }
                }
                b"P" => {
                    in_p = false;
                    cur_point_id = None;
                }
                b"F" => {
                    in_f = false;
                    skip_face = false;
                }
                b"Boundary" | b"PlanFeature" | b"Breakline" => {
                    if let Some(poly) = cur_poly.take() {
                        if poly.points.len() >= 3 {
                            raw_polygons.push(poly);
                        }
                    }
                }
                b"PntList2D" | b"PntList3D" => {
                    in_pnt_list = false;
                }
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
    }

    let origin_offset = raw_surfaces
        .iter()
        .find_map(|s| s.points.values().next().copied())
        .unwrap_or(DVec3::ZERO);

    let mut global_min = Vec3::splat(f32::MAX);
    let mut global_max = Vec3::splat(f32::MIN);
    let mut surfaces = Vec::with_capacity(raw_surfaces.len());

    for raw in raw_surfaces {
        let mut vertices = Vec::with_capacity(raw.faces.len() * 3);
        let mut indices = Vec::with_capacity(raw.faces.len() * 3);
        let mut triangles = Vec::with_capacity(raw.faces.len());
        let mut min_b = Vec3::splat(f32::MAX);
        let mut max_b = Vec3::splat(f32::MIN);

        for face in raw.faces {
            if let (Some(&p0), Some(&p1), Some(&p2)) = (
                raw.points.get(&face[0]),
                raw.points.get(&face[1]),
                raw.points.get(&face[2]),
            ) {
                let v0 = (p0 - origin_offset).as_vec3();
                let v1 = (p1 - origin_offset).as_vec3();
                let v2 = (p2 - origin_offset).as_vec3();

                let mut normal = (v1 - v0).cross(v2 - v0).normalize_or_zero();
                if normal.z < 0.0 {
                    normal = -normal;
                }

                let horiz = Vec2::new(normal.x, normal.y).length();
                let slope_ratio = if normal.z > 1e-5 { horiz / normal.z } else { 1000.0 };

                let base_idx = vertices.len() as u32;
                let barys = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

                for (i, (v, orig)) in [(v0, p0), (v1, p1), (v2, p2)].iter().enumerate() {
                    min_b = min_b.min(*v);
                    max_b = max_b.max(*v);
                    vertices.push(TinVertex {
                        position: v.to_array(),
                        normal: normal.to_array(),
                        world_z: orig.z as f32,
                        barycentric: barys[i],
                        delta_z: 0.0,
                    });
                }

                indices.extend_from_slice(&[base_idx, base_idx + 1, base_idx + 2]);
                triangles.push(TinTriangle {
                    p0: v0,
                    p1: v1,
                    p2: v2,
                    world_z0: p0.z as f32,
                    world_z1: p1.z as f32,
                    world_z2: p2.z as f32,
                    slope_ratio,
                });
            }
        }

        if !vertices.is_empty() {
            global_min = global_min.min(min_b);
            global_max = global_max.max(max_b);
            let spatial = SpatialTinIndex::new(triangles, min_b, max_b);
            surfaces.push(TinMesh {
                name: raw.name,
                vertices,
                indices,
                min_bounds: min_b,
                max_bounds: max_b,
                spatial,
            });
        }
    }

    if surfaces.is_empty() {
        return Err("No valid TIN surfaces found in LandXML".into());
    }

    let boundaries = raw_polygons
        .into_iter()
        .map(|p| NamedPolygon {
            name: p.name,
            points: p
                .points
                .into_iter()
                .map(|pt| {
                    let local = (pt - origin_offset).as_vec3();
                    Vec2::new(local.x, local.y)
                })
                .collect(),
        })
        .collect();

    Ok(LandXmlBundle {
        surfaces,
        boundaries,
        origin_offset,
        global_min,
        global_max,
    })
}

pub fn build_sample_landxml() -> String {
    let mut xml = String::from(r#"<?xml version="1.0"?><LandXML><Surfaces>"#);

    xml.push_str(r#"<Surface name="Natural Ground"><Definition surfType="TIN"><Pnts>"#);
    let cols = 15;
    let rows = 15;
    let spacing = 10.0;
    for r in 0..rows {
        for c in 0..cols {
            let id = r * cols + c + 1;
            let e = 1750000.0 + (c as f64) * spacing;
            let n = 6100000.0 + (r as f64) * spacing;
            let z = 45.0 + (c as f64) * 0.25 + (r as f64) * 0.15 + ((c as f64 * 0.4).sin() * 0.6);
            xml.push_str(&format!(r#"<P id="{}">{:.3} {:.3} {:.3}</P>"#, id, n, e, z));
        }
    }
    xml.push_str("</Pnts><Faces>");
    for r in 0..(rows - 1) {
        for c in 0..(cols - 1) {
            let p00 = r * cols + c + 1;
            let p10 = p00 + 1;
            let p01 = (r + 1) * cols + c + 1;
            let p11 = p01 + 1;
            xml.push_str(&format!("<F>{} {} {}</F><F>{} {} {}</F>", p00, p10, p11, p00, p11, p01));
        }
    }
    xml.push_str("</Faces></Definition></Surface>");

    xml.push_str(r#"<Surface name="Design Basin"><Definition surfType="TIN"><Pnts>"#);
    let center_e = 1750070.0;
    let center_n = 6100070.0;
    for r in 0..rows {
        for c in 0..cols {
            let id = r * cols + c + 1;
            let e = 1750000.0 + (c as f64) * spacing;
            let n = 6100000.0 + (r as f64) * spacing;
            let dist = ((e - center_e).powi(2) + (n - center_n).powi(2)).sqrt();
            let base_z = 45.0 + (c as f64) * 0.25 + (r as f64) * 0.15;
            let z = if dist < 35.0 {
                43.5
            } else if dist < 55.0 {
                43.5 + (dist - 35.0) * 0.25
            } else {
                base_z
            };
            xml.push_str(&format!(r#"<P id="{}">{:.3} {:.3} {:.3}</P>"#, id, n, e, z));
        }
    }
    xml.push_str("</Pnts><Faces>");
    for r in 0..(rows - 1) {
        for c in 0..(cols - 1) {
            let p00 = r * cols + c + 1;
            let p10 = p00 + 1;
            let p01 = (r + 1) * cols + c + 1;
            let p11 = p01 + 1;
            xml.push_str(&format!("<F>{} {} {}</F><F>{} {} {}</F>", p00, p10, p11, p00, p11, p01));
        }
    }
    xml.push_str("</Faces></Definition></Surface></Surfaces></LandXML>");
    xml
}
impl LandXmlBundle {
    pub fn append_bundle(&mut self, incoming: LandXmlBundle) {
        let delta = (incoming.origin_offset - self.origin_offset).as_vec3();

        for mut surf in incoming.surfaces {
            if delta.length_squared() > 1e-8 {
                for v in &mut surf.vertices {
                    v.position[0] += delta.x;
                    v.position[1] += delta.y;
                    v.position[2] += delta.z;
                }
                for tri in &mut surf.spatial.triangles {
                    tri.p0 += delta;
                    tri.p1 += delta;
                    tri.p2 += delta;
                }
                surf.min_bounds += delta;
                surf.max_bounds += delta;
                surf.spatial = SpatialTinIndex::new(
                    surf.spatial.triangles,
                    surf.min_bounds,
                    surf.max_bounds,
                );
            }
            self.global_min = self.global_min.min(surf.min_bounds);
            self.global_max = self.global_max.max(surf.max_bounds);
            self.surfaces.push(surf);
        }

        let delta_xy = Vec2::new(delta.x, delta.y);
        for mut b in incoming.boundaries {
            if delta_xy.length_squared() > 1e-8 {
                for pt in &mut b.points {
                    *pt += delta_xy;
                }
            }
            self.boundaries.push(b);
        }
    }
}
