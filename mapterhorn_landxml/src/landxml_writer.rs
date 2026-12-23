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
) -> Result<(), String> {
    let file = File::create(out_path).map_err(|e| format!("Cannot create file: {e}"))?;
    let mut w = BufWriter::with_capacity(256 * 1024, file);

    let now = Local::now();
    let date_str = now.format("%Y-%m-%d");
    let time_str = now.format("%H:%M:%S");

    writeln!(w, r#"<?xml version="1.0" encoding="UTF-8"?>"#).map_err(|e| e.to_string())?;
    writeln!(
        w,
        r#"<LandXML xmlns="http://landxml.org" xmlns:xsi="http://w3.org" xsi:schemaLocation="http://landxml.org http://landxml.org" version="1.2" date="{date_str}" time="{time_str}">"#
    )
    .map_err(|e| e.to_string())?;
    writeln!(w, "  <Units>").map_err(|e| e.to_string())?;
    writeln!(
        w,
        r#"    <Metric areaUnit="squareMeter" linearUnit="meter" volumeUnit="cubicMeter" temperatureUnit="celsius" pressureUnit="milliBars" angularUnit="decimal degrees" directionUnit="decimal degrees"/>"#
    )
    .map_err(|e| e.to_string())?;
    writeln!(w, "  </Units>").map_err(|e| e.to_string())?;
    writeln!(
        w,
        r#"  <CoordinateSystem epsgCode="{epsg}" horizontalCoordinateSystemName="EPSG:{epsg}"/>"#
    )
    .map_err(|e| e.to_string())?;
    writeln!(w, "  <Surfaces>").map_err(|e| e.to_string())?;
    writeln!(w, r#"    <Surface name="{surf_name}">"#).map_err(|e| e.to_string())?;
    writeln!(w, r#"      <Definition surfType="TIN">"#).map_err(|e| e.to_string())?;
    writeln!(w, "        <Pnts>").map_err(|e| e.to_string())?;

    for idx in 0..grid.elevations.len() {
        writeln!(
            w,
            r#"          <P id="{}">{:.4} {:.4} {:.4}</P>"#,
            idx + 1,
            grid.northings[idx],
            grid.eastings[idx],
            grid.elevations[idx]
        )
        .map_err(|e| e.to_string())?;
    }

    writeln!(w, "        </Pnts>").map_err(|e| e.to_string())?;
    writeln!(w, "        <Faces>").map_err(|e| e.to_string())?;

    for r in 0..(grid.rows - 1) {
        let row_start = r * grid.cols + 1;
        let next_row_start = (r + 1) * grid.cols + 1;
        for c in 0..(grid.cols - 1) {
            let p1 = row_start + c;
            let p2 = row_start + c + 1;
            let p3 = next_row_start + c;
            let p4 = next_row_start + c + 1;
            writeln!(w, "          <F>{p1} {p3} {p4}</F>").map_err(|e| e.to_string())?;
            writeln!(w, "          <F>{p1} {p4} {p2}</F>").map_err(|e| e.to_string())?;
        }
    }

    writeln!(w, "        </Faces>").map_err(|e| e.to_string())?;
    writeln!(w, "      </Definition>").map_err(|e| e.to_string())?;
    writeln!(w, "    </Surface>").map_err(|e| e.to_string())?;
    writeln!(w, "  </Surfaces>").map_err(|e| e.to_string())?;
    writeln!(w, "</LandXML>").map_err(|e| e.to_string())?;

    w.flush().map_err(|e| format!("Failed flushing file: {e}"))
}
