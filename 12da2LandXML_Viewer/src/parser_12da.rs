use crate::landxml::{LandXmlBundle, NamedPolygon, SpatialTinIndex, TinMesh, TinTriangle, TinVertex};
use glam::{DVec3, Vec2, Vec3};

struct Raw12daTin {
    name: String,
    points: Vec<DVec3>,
    faces: Vec<[usize; 3]>,
}

struct Raw12daString {
    name: String,
    points: Vec<DVec3>,
}

fn extract_quoted_name(line: &str, default_name: &str) -> String {
    if let Some(first_q) = line.find('"') {
        if let Some(second_q) = line[first_q + 1..].find('"') {
            let extracted = &line[first_q + 1..first_q + 1 + second_q];
            if !extracted.trim().is_empty() {
                return extracted.to_string();
            }
        }
    }
    default_name.to_string()
}

pub fn parse_12da_bundle(content: &str) -> Result<LandXmlBundle, Box<dyn std::error::Error>> {
    let mut raw_tins: Vec<Raw12daTin> = Vec::new();
    let mut raw_strings: Vec<Raw12daString> = Vec::new();
    let mut lines = content.lines().map(str::trim).peekable();

    while let Some(line) = lines.next() {
        if line == "tin" || line.starts_with("tin ") || line.starts_with("tin{") {
            let name = extract_quoted_name(line, &format!("TIN {}", raw_tins.len() + 1));
            let mut tin = Raw12daTin { name, points: Vec::new(), faces: Vec::new() };
            let mut depth = line.matches('{').count() as i32 - line.matches('}').count() as i32;
            let mut section = "";

            for l in lines.by_ref() {
                let opens = l.matches('{').count() as i32;
                let closes = l.matches('}').count() as i32;

                if depth == 1 {
                    if l.starts_with("name ") {
                        tin.name = extract_quoted_name(l, &tin.name);
                    } else if l.starts_with("points") || l.starts_with("vertices") {
                        section = "pts";
                    } else if l.starts_with("triangles") {
                        section = "tris";
                    } else if opens > 0 {
                        section = "";
                    }
                }

                if depth == 2 && opens == 0 && closes == 0 && !l.is_empty() && !l.starts_with("//") {
                    let nums: Vec<f64> = l
                        .split_whitespace()
                        .filter_map(|tok| tok.parse::<f64>().ok())
                        .collect();
                    if section == "pts" && nums.len() >= 3 {
                        // 12da ASCII order: Easting (X), Northing (Y), RL (Z)
                        tin.points.push(DVec3::new(nums[0], nums[1], nums[2]));
                    } else if section == "tris" && nums.len() >= 3 {
                        let (i0, i1, i2) = (nums[0] as usize, nums[1] as usize, nums[2] as usize);
                        let visible = nums.get(3).map(|&f| f == 0.0).unwrap_or(true);
                        if visible && i0 >= 1 && i1 >= 1 && i2 >= 1 {
                            tin.faces.push([i0 - 1, i1 - 1, i2 - 1]);
                        }
                    }
                }

                depth += opens - closes;
                if depth <= 0 && (opens > 0 || closes > 0) {
                    break;
                }
            }

            if !tin.faces.is_empty() {
                raw_tins.push(tin);
            }
        } else if line.starts_with("super") || line.starts_with("string") {
            let name = extract_quoted_name(line, &format!("String {}", raw_strings.len() + 1));
            let mut poly = Raw12daString { name, points: Vec::new() };
            let mut depth = line.matches('{').count() as i32 - line.matches('}').count() as i32;
            let mut in_data = false;

            for l in lines.by_ref() {
                let opens = l.matches('{').count() as i32;
                let closes = l.matches('}').count() as i32;

                if depth == 1 {
                    if l.starts_with("name ") {
                        poly.name = extract_quoted_name(l, &poly.name);
                    } else if l.starts_with("data") {
                        in_data = true;
                    } else if opens > 0 {
                        in_data = false;
                    }
                }

                if in_data && depth == 2 && opens == 0 && closes == 0 && !l.is_empty() {
                    let nums: Vec<f64> = l
                        .split_whitespace()
                        .filter_map(|tok| tok.parse::<f64>().ok())
                        .collect();
                    if nums.len() >= 2 {
                        poly.points.push(DVec3::new(nums[0], nums[1], nums.get(2).copied().unwrap_or(0.0)));
                    }
                }

                depth += opens - closes;
                if depth <= 0 && (opens > 0 || closes > 0) {
                    break;
                }
            }

            if poly.points.len() >= 3 {
                raw_strings.push(poly);
            }
        }
    }

    let origin_offset = raw_tins.iter().find_map(|t| t.points.first().copied()).unwrap_or(DVec3::ZERO);
    let mut global_min = Vec3::splat(f32::MAX);
    let mut global_max = Vec3::splat(f32::MIN);
    let mut surfaces = Vec::with_capacity(raw_tins.len());

    for raw in raw_tins {
        let mut vertices = Vec::with_capacity(raw.faces.len() * 3);
        let mut indices = Vec::with_capacity(raw.faces.len() * 3);
        let mut triangles = Vec::with_capacity(raw.faces.len());
        let mut min_b = Vec3::splat(f32::MAX);
        let mut max_b = Vec3::splat(f32::MIN);

        for face in raw.faces {
            if let (Some(&p0), Some(&p1), Some(&p2)) = (
                raw.points.get(face[0]),
                raw.points.get(face[1]),
                raw.points.get(face[2]),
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
        return Err("No valid TIN surfaces found in .12da file".into());
    }

    let boundaries = raw_strings
        .into_iter()
        .map(|s| NamedPolygon {
            name: s.name,
            points: s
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
