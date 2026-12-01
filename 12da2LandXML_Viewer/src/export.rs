use crate::landxml::{ClipRules, TinMesh};
use glam::{DVec3, Vec2, Vec3};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Dxf3dFace,
    Ascii12da,
    LandXml,
}

impl ExportFormat {
    pub fn label(self) -> &'static str {
        match self {
            Self::Dxf3dFace => "AutoCAD DXF (3DFACE + Contours)",
            Self::Ascii12da => "12da ASCII (.12da)",
            Self::LandXml => "LandXML (.xml)",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Dxf3dFace => "dxf",
            Self::Ascii12da => "12da",
            Self::LandXml => "xml",
        }
    }
}

pub struct ExportOptions {
    pub format: ExportFormat,
    pub clipped_only: bool,
    pub include_contours: bool,
    pub include_isopachs: bool,
    pub contour_interval: f32,
}

struct ExportTri {
    v0: DVec3,
    v1: DVec3,
    v2: DVec3,
    dz0: f32,
    dz1: f32,
    dz2: f32,
}

fn collect_triangles(
    active: &TinMesh,
    reference: Option<&TinMesh>,
    origin: DVec3,
    clip: &ClipRules<'_>,
    clipped_only: bool,
) -> Vec<ExportTri> {
    let mut out = Vec::new();
    for tri in &active.spatial.triangles {
        let centroid = Vec2::new(
            (tri.p0.x + tri.p1.x + tri.p2.x) / 3.0,
            (tri.p0.y + tri.p1.y + tri.p2.y) / 3.0,
        );
        if clipped_only && !clip.contains(centroid) {
            continue;
        }
        let to_world = |p: Vec3, wz: f32| DVec3::new(p.x as f64 + origin.x, p.y as f64 + origin.y, wz as f64);
        let sample_dz = |p: Vec3, wz: f32| -> f32 {
            reference
                .and_then(|r| r.spatial.sample_at(Vec2::new(p.x, p.y)))
                .map(|s| wz - s.rl)
                .unwrap_or(0.0)
        };
        out.push(ExportTri {
            v0: to_world(tri.p0, tri.world_z0),
            v1: to_world(tri.p1, tri.world_z1),
            v2: to_world(tri.p2, tri.world_z2),
            dz0: sample_dz(tri.p0, tri.world_z0),
            dz1: sample_dz(tri.p1, tri.world_z1),
            dz2: sample_dz(tri.p2, tri.world_z2),
        });
    }
    out
}

fn extract_isolines(tris: &[ExportTri], interval: f32, use_dz: bool) -> Vec<(f32, DVec3, DVec3)> {
    let mut segs = Vec::new();
    if interval <= 1e-4 || tris.is_empty() {
        return segs;
    }
    let mut min_v = f32::MAX;
    let mut max_v = f32::MIN;
    for t in tris {
        let vals = if use_dz { [t.dz0, t.dz1, t.dz2] } else { [t.v0.z as f32, t.v1.z as f32, t.v2.z as f32] };
        for v in vals {
            min_v = min_v.min(v);
            max_v = max_v.max(v);
        }
    }
    let k_start = (min_v / interval).floor() as i32;
    let k_end = (max_v / interval).ceil() as i32;

    for k in k_start..=k_end {
        let level = k as f32 * interval;
        for t in tris {
            let pts = [t.v0, t.v1, t.v2];
            let vals = if use_dz { [t.dz0, t.dz1, t.dz2] } else { [t.v0.z as f32, t.v1.z as f32, t.v2.z as f32] };
            let mut hits = Vec::with_capacity(2);
            for e in 0..3 {
                let n = (e + 1) % 3;
                let (v0, v1) = (vals[e], vals[n]);
                if (v0 <= level && v1 > level) || (v1 <= level && v0 > level) {
                    let frac = ((level - v0) / (v1 - v0)) as f64;
                    hits.push(pts[e].lerp(pts[n], frac));
                }
            }
            if hits.len() == 2 {
                segs.push((level, hits[0], hits[1]));
            }
        }
    }
    segs
}
pub fn export_surface(
    path: &Path,
    active: &TinMesh,
    reference: Option<&TinMesh>,
    origin: DVec3,
    clip: &ClipRules<'_>,
    opts: &ExportOptions,
) -> Result<usize, Box<dyn std::error::Error>> {
    let tris = collect_triangles(active, reference, origin, clip, opts.clipped_only);
    let file = File::create(path)?;
    let mut w = BufWriter::new(file);

    match opts.format {
        ExportFormat::Dxf3dFace => {
            writeln!(w, "0\nSECTION\n2\nENTITIES")?;
            for t in &tris {
                writeln!(
                    w,
                    "0\n3DFACE\n8\nTIN_3DFACE\n10\n{:.4}\n20\n{:.4}\n30\n{:.4}\n11\n{:.4}\n21\n{:.4}\n31\n{:.4}\n12\n{:.4}\n22\n{:.4}\n32\n{:.4}\n13\n{:.4}\n23\n{:.4}\n33\n{:.4}",
                    t.v0.x, t.v0.y, t.v0.z,
                    t.v1.x, t.v1.y, t.v1.z,
                    t.v2.x, t.v2.y, t.v2.z,
                    t.v2.x, t.v2.y, t.v2.z
                )?;
            }

            if opts.include_contours {
                let segs = extract_isolines(&tris, opts.contour_interval, false);
                for (lvl, a, b) in segs {
                    let is_major = ((lvl / opts.contour_interval).round() as i32) % 5 == 0;
                    let layer = if is_major { "CONTOUR_MAJOR" } else { "CONTOUR_MINOR" };
                    writeln!(
                        w,
                        "0\nLINE\n8\n{}\n10\n{:.4}\n20\n{:.4}\n30\n{:.4}\n11\n{:.4}\n21\n{:.4}\n31\n{:.4}",
                        layer, a.x, a.y, a.z, b.x, b.y, b.z
                    )?;
                }
            }

            if opts.include_isopachs && reference.is_some() {
                let segs = extract_isolines(&tris, opts.contour_interval, true);
                for (dz, a, b) in segs {
                    let layer = if dz.abs() < 1e-4 {
                        "ISOPACH_ZERO"
                    } else if dz > 0.0 {
                        "ISOPACH_FILL"
                    } else {
                        "ISOPACH_CUT"
                    };
                    writeln!(
                        w,
                        "0\nLINE\n8\n{}\n10\n{:.4}\n20\n{:.4}\n30\n{:.4}\n11\n{:.4}\n21\n{:.4}\n31\n{:.4}",
                        layer, a.x, a.y, a.z, b.x, b.y, b.z
                    )?;
                }
            }
            writeln!(w, "0\nENDSEC\n0\nEOF")?;
        }

        ExportFormat::Ascii12da => {
            writeln!(w, "version \"15.0\"\n\ntin {{\n  name \"{}\"\n  points {{", active.name)?;
            for t in &tris {
                for v in [t.v0, t.v1, t.v2] {
                    writeln!(w, "    {:.4} {:.4} {:.4}", v.x, v.y, v.z)?;
                }
            }
            writeln!(w, "  }}\n  triangles {{")?;
            for i in 0..tris.len() {
                let b = i * 3 + 1;
                writeln!(w, "    {} {} {}", b, b + 1, b + 2)?;
            }
            writeln!(w, "  }}\n}}")?;
        }


        ExportFormat::LandXml => {
            writeln!(
                w,
                "<?xml version=\"1.0\"?>\n<LandXML>\n  <Surfaces>\n    <Surface name=\"{}\">\n      <Definition surfType=\"TIN\">\n        <Pnts>",
                active.name
            )?;
            for (i, t) in tris.iter().enumerate() {
                for (j, v) in [t.v0, t.v1, t.v2].iter().enumerate() {
                    let id = i * 3 + j + 1;
                    // LandXML standard: Northing (Y), Easting (X), RL (Z)
                    writeln!(w, "          <P id=\"{}\">{:.4} {:.4} {:.4}</P>", id, v.y, v.x, v.z)?;
                }
            }
            writeln!(w, "        </Pnts>\n        <Faces>")?;
            for i in 0..tris.len() {
                let b = i * 3 + 1;
                writeln!(w, "          <F>{} {} {}</F>", b, b + 1, b + 2)?;
            }
            writeln!(w, "        </Faces>\n      </Definition>\n    </Surface>\n  </Surfaces>\n</LandXML>")?;
        }
    }

    w.flush()?;
    Ok(tris.len())
}

