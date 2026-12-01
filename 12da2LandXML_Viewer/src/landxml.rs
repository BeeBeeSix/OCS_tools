use glam::{DVec3, Vec3};
use quick_xml::events::Event;
use quick_xml::reader::Reader;
use std::collections::HashMap;

#[repr(C)]
#[derive(Copy, Clone, bytemuck::Pod, bytemuck::Zeroable)]
pub struct TinVertex {
    pub position: [f32; 3], // Local X (Easting), Y (Northing), Z (Elevation)
    pub normal: [f32; 3],
    pub world_z: f32,       // True elevation for hypsometric coloring & contours
}

pub struct TinMesh {
    pub surface_name: String,
    pub vertices: Vec<TinVertex>,
    pub indices: Vec<u32>,
    pub origin_offset: DVec3,
    pub min_bounds: Vec3,
    pub max_bounds: Vec3,
}

pub fn parse_landxml_surface(xml_content: &str) -> Result<TinMesh, Box<dyn std::error::Error>> {
    let mut reader = Reader::from_str(xml_content);
    reader.config_mut().trim_text(true);

    let mut surface_name = String::from("Unnamed Surface");
    let mut raw_points: HashMap<u32, DVec3> = HashMap::new();
    let mut raw_faces: Vec<[u32; 3]> = Vec::new();
    let mut current_id: Option<u32> = None;
    let mut in_p = false;
    let mut in_f = false;
    let mut skip_face = false;
    let mut found_first_surface = false;

    loop {
        match reader.read_event()? {
            Event::Start(e) => match e.name().as_ref() {
                b"Surface" => {
                    if found_first_surface {
                        break;
                    }
                    found_first_surface = true;
                    for attr in e.attributes().flatten() {
                        if attr.key.as_ref() == b"name" {
                            surface_name = String::from_utf8_lossy(&attr.value).into_owned();
                        }
                    }
                }
                b"P" => {
                    in_p = true;
                    for attr in e.attributes().flatten() {
                        if attr.key.as_ref() == b"id" {
                            current_id = std::str::from_utf8(&attr.value)?.parse().ok();
                        }
                    }
                }
                b"F" => {
                    in_f = true;
                    skip_face = false;
                    for attr in e.attributes().flatten() {
                        // 12da marks null/invisible breakline triangles with i="1"
                        if attr.key.as_ref() == b"i" && attr.value.as_ref() == b"1" {
                            skip_face = true;
                        }
                    }
                }
                _ => {}
            },
            Event::Text(e) => {
                let text = e.unescape()?;
                if in_p {
                    if let Some(id) = current_id {
                        let coords: Vec<f64> = text
                            .split_whitespace()
                            .filter_map(|s| s.parse().ok())
                            .collect();
                        if coords.len() >= 3 {
                            // LandXML standard: Northing (Y), Easting (X), Elevation (Z)
                            raw_points.insert(id, DVec3::new(coords[1], coords[0], coords[2]));
                        }
                    }
                } else if in_f && !skip_face {
                    let ids: Vec<u32> = text
                        .split_whitespace()
                        .filter_map(|s| s.parse().ok())
                        .collect();
                    if ids.len() == 3 {
                        raw_faces.push([ids[0], ids[1], ids[2]]);
                    }
                }
            }
            Event::End(e) => match e.name().as_ref() {
                b"P" => {
                    in_p = false;
                    current_id = None;
                }
                b"F" => {
                    in_f = false;
                    skip_face = false;
                }
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
    }

    if raw_points.is_empty() || raw_faces.is_empty() {
        return Err("No valid TIN points or faces found in LandXML".into());
    }

    // Shift survey coordinates to local origin in f64 before casting to f32
    let first_pt = raw_points.values().next().copied().unwrap_or(DVec3::ZERO);
    let mut min_b = Vec3::splat(f32::MAX);
    let mut max_b = Vec3::splat(f32::MIN);

    let mut vertices = Vec::with_capacity(raw_faces.len() * 3);
    let mut indices = Vec::with_capacity(raw_faces.len() * 3);

    for face in raw_faces {
        if let (Some(&p0), Some(&p1), Some(&p2)) = (
            raw_points.get(&face[0]),
            raw_points.get(&face[1]),
            raw_points.get(&face[2]),
        ) {
            let v0 = (p0 - first_pt).as_vec3();
            let v1 = (p1 - first_pt).as_vec3();
            let v2 = (p2 - first_pt).as_vec3();

            // Ensure upward-facing normal (+Z)
            let mut normal = (v1 - v0).cross(v2 - v0).normalize_or_zero();
            if normal.z < 0.0 {
                normal = -normal;
            }

            let base_idx = vertices.len() as u32;
            for (v, orig) in [(v0, p0), (v1, p1), (v2, p2)] {
                min_b = min_b.min(v);
                max_b = max_b.max(v);
                vertices.push(TinVertex {
                    position: v.to_array(),
                    normal: normal.to_array(),
                    world_z: orig.z as f32,
                });
            }
            indices.extend_from_slice(&[base_idx, base_idx + 1, base_idx + 2]);
        }
    }

    Ok(TinMesh {
        surface_name,
        vertices,
        indices,
        origin_offset: first_pt,
        min_bounds: min_b,
        max_bounds: max_b,
    })
}
