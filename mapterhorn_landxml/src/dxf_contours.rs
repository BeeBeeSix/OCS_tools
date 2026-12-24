use crate::dem_engine::DemGrid;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

pub fn write_contours_dxf(
    out_path: &Path,
    grid: &DemGrid,
    valid_mask: &[bool],
    minor_interval: f32,
    major_every: usize,
) -> Result<usize, String> {
    let interval = minor_interval.max(0.05);
    let (mut z_min, mut z_max) = (f32::INFINITY, f32::NEG_INFINITY);
    for (idx, &z) in grid.elevations.iter().enumerate() {
        if valid_mask[idx] {
            z_min = z_min.min(z);
            z_max = z_max.max(z);
        }
    }
    if !z_min.is_finite() || z_max <= z_min {
        return Ok(0);
    }

    let first_idx = (z_min / interval).ceil() as i32;
    let last_idx = (z_max / interval).floor() as i32;
    if last_idx < first_idx {
        return Ok(0);
    }

    let file = File::create(out_path).map_err(|e| format!("Cannot create DXF: {e}"))?;
    let mut w = BufWriter::with_capacity(256 * 1024, file);

    writeln!(w, "0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nLAYER\n70\n2").map_err(|e| e.to_string())?;
    writeln!(w, "0\nLAYER\n2\nCONTOUR_MINOR\n70\n0\n62\n8\n6\nCONTINUOUS").map_err(|e| e.to_string())?;
    writeln!(w, "0\nLAYER\n2\nCONTOUR_MAJOR\n70\n0\n62\n1\n6\nCONTINUOUS").map_err(|e| e.to_string())?;
    writeln!(w, "0\nENDTAB\n0\nENDSEC\n0\nSECTION\n2\nENTITIES").map_err(|e| e.to_string())?;

    let mut seg_count = 0usize;
    let interp = |a: f32, b: f32, level: f32| -> f64 {
        let denom = b - a;
        if denom.abs() < 1e-6 { 0.5 } else { ((level - a) / denom).clamp(0.0, 1.0) as f64 }
    };

    for lvl_i in first_idx..=last_idx {
        let level = (lvl_i as f32) * interval;
        let is_major = major_every > 0 && (lvl_i.rem_euclid(major_every as i32) == 0);
        let layer = if is_major { "CONTOUR_MAJOR" } else { "CONTOUR_MINOR" };

        for r in 0..(grid.rows - 1) {
            let r0 = r * grid.cols;
            let r1 = (r + 1) * grid.cols;
            for c in 0..(grid.cols - 1) {
                let (i0, i1, i2, i3) = (r0 + c, r0 + c + 1, r1 + c + 1, r1 + c);
                if !valid_mask[i0] || !valid_mask[i1] || !valid_mask[i2] || !valid_mask[i3] {
                    continue;
                }

                let (z0, z1, z2, z3) = (grid.elevations[i0], grid.elevations[i1], grid.elevations[i2], grid.elevations[i3]);
                let mask = ((z0 >= level) as u8)
                    | (((z1 >= level) as u8) << 1)
                    | (((z2 >= level) as u8) << 2)
                    | (((z3 >= level) as u8) << 3);
                if mask == 0 || mask == 15 {
                    continue;
                }

                let pt_edge = |edge: u8| -> (f64, f64) {
                    let (a, b, t) = match edge {
                        0 => (i0, i1, interp(z0, z1, level)),
                        1 => (i1, i2, interp(z1, z2, level)),
                        2 => (i3, i2, interp(z3, z2, level)),
                        _ => (i0, i3, interp(z0, z3, level)),
                    };
                    (
                        grid.eastings[a] + (grid.eastings[b] - grid.eastings[a]) * t,
                        grid.northings[a] + (grid.northings[b] - grid.northings[a]) * t,
                    )
                };

                let pairs: &[(u8, u8)] = match mask {
                    1 | 14 => &[(3, 0)],
                    2 | 13 => &[(0, 1)],
                    3 | 12 => &[(3, 1)],
                    4 | 11 => &[(1, 2)],
                    5 => &[(3, 0), (1, 2)],
                    6 | 9 => &[(0, 2)],
                    7 | 8 => &[(3, 2)],
                    10 => &[(0, 1), (3, 2)],
                    _ => &[],
                };

                for &(e1, e2) in pairs {
                    let (x1, y1) = pt_edge(e1);
                    let (x2, y2) = pt_edge(e2);
                    writeln!(w, "0\nLWPOLYLINE\n8\n{layer}\n90\n2\n70\n0\n38\n{level:.3}\n10\n{x1:.4}\n20\n{y1:.4}\n10\n{x2:.4}\n20\n{y2:.4}").map_err(|e| e.to_string())?;
                    seg_count += 1;
                }
            }
        }
    }

    writeln!(w, "0\nENDSEC\n0\nEOF").map_err(|e| e.to_string())?;
    w.flush().map_err(|e| e.to_string())?;
    Ok(seg_count)
}
