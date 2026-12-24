use crate::dem_engine::DemGrid;
use chrono::Local;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

pub fn write_landxml_surface(
    out_path: &Path,
    surf_name: &str,
    epsg: u32,
    grid: &DemGrid,
    valid_mask: &[bool],
) -> Result<bool, String> {
    let mut id_map: Vec<Option<usize>> = Vec::with_capacity(grid.elevations.len());
    let mut next_id = 1usize;
    for &is_valid in valid_mask {
        if is_valid {
            id_map.push(Some(next_id));
            next_id += 1;
        } else {
            id_map.push(None);
        }
    }
    if next_id == 1 {
        return Ok(false);
    }

    let file = File::create(out_path).map_err(|e| format!("Cannot create file: {e}"))?;
    let mut w = BufWriter::with_capacity(256 * 1024, file);

    let now = Local::now();
    let date_str = now.format("%Y-%m-%d");
    let time_str = now.format("%H:%M:%S");

    writeln!(w, r#"<?xml version="1.0" encoding="UTF-8"?>"#).map_err(|e| e.to_string())?;
    writeln!(w, r#"<LandXML xmlns="http://landxml.org" xmlns:xsi="http://w3.org" xsi:schemaLocation="http://landxml.org http://landxml.org" version="1.2" date="{date_str}" time="{time_str}">"#).map_err(|e| e.to_string())?;
    writeln!(w, "  <Units>").map_err(|e| e.to_string())?;
    writeln!(w, r#"    <Metric areaUnit="squareMeter" linearUnit="meter" volumeUnit="cubicMeter" temperatureUnit="celsius" pressureUnit="milliBars" angularUnit="decimal degrees" directionUnit="decimal degrees"/>"#).map_err(|e| e.to_string())?;
    writeln!(w, "  </Units>").map_err(|e| e.to_string())?;
    writeln!(w, r#"  <CoordinateSystem epsgCode="{epsg}" horizontalCoordinateSystemName="EPSG:{epsg}"/>"#).map_err(|e| e.to_string())?;
    writeln!(w, "  <Surfaces>").map_err(|e| e.to_string())?;
    writeln!(w, r#"    <Surface name="{surf_name}">"#).map_err(|e| e.to_string())?;
    writeln!(w, r#"      <Definition surfType="TIN">"#).map_err(|e| e.to_string())?;
    writeln!(w, "        <Pnts>").map_err(|e| e.to_string())?;

    for (idx, maybe_id) in id_map.iter().enumerate() {
        if let Some(pid) = maybe_id {
            writeln!(w, r#"          <P id="{pid}">{:.4} {:.4} {:.4}</P>"#, grid.northings[idx], grid.eastings[idx], grid.elevations[idx]).map_err(|e| e.to_string())?;
        }
    }

    writeln!(w, "        </Pnts>").map_err(|e| e.to_string())?;
    writeln!(w, "        <Faces>").map_err(|e| e.to_string())?;

    for r in 0..(grid.rows - 1) {
        let row_start = r * grid.cols;
        let next_row_start = (r + 1) * grid.cols;
        for c in 0..(grid.cols - 1) {
            let p1 = id_map[row_start + c];
            let p2 = id_map[row_start + c + 1];
            let p3 = id_map[next_row_start + c];
            let p4 = id_map[next_row_start + c + 1];

            if let (Some(a), Some(b), Some(d)) = (p1, p3, p4) {
                writeln!(w, "          <F>{a} {b} {d}</F>").map_err(|e| e.to_string())?;
            }
            if let (Some(a), Some(d), Some(b)) = (p1, p4, p2) {
                writeln!(w, "          <F>{a} {d} {b}</F>").map_err(|e| e.to_string())?;
            }
        }
    }

    writeln!(w, "        </Faces>").map_err(|e| e.to_string())?;
    writeln!(w, "      </Definition>").map_err(|e| e.to_string())?;
    writeln!(w, "    </Surface>").map_err(|e| e.to_string())?;
    writeln!(w, "  </Surfaces>").map_err(|e| e.to_string())?;
    writeln!(w, "</LandXML>").map_err(|e| e.to_string())?;
    w.flush().map_err(|e| format!("Flush error: {e}"))?;
    Ok(true)
}
