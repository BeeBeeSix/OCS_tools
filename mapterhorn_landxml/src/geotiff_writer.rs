use crate::dem_engine::{build_target_proj, lonlat_to_3857, BBox, DemMosaic};
use proj4rs::proj::Proj;
use std::fs::File;
use std::io::BufWriter;
use std::path::Path;
use tiff::encoder::colortype::Gray8;
use tiff::encoder::TiffEncoder;
use tiff::tags::Tag;

fn compute_hillshade(elev: &[f32], rows: usize, cols: usize, cell_w: f64, cell_h: f64) -> Vec<u8> {
    let mut shade = vec![180u8; rows * cols];
    let azimuth_rad = (360.0 - 315.0 + 90.0_f64).to_radians();
    let zenith_rad = (90.0 - 45.0_f64).to_radians();
    let cos_z = zenith_rad.cos();
    let sin_z = zenith_rad.sin();

    for r in 0..rows {
        let r0 = r.saturating_sub(1);
        let r2 = (r + 1).min(rows - 1);
        for c in 0..cols {
            let c0 = c.saturating_sub(1);
            let c2 = (c + 1).min(cols - 1);

            let a = elev[r0 * cols + c0] as f64;
            let b = elev[r0 * cols + c] as f64;
            let cc = elev[r0 * cols + c2] as f64;
            let d = elev[r * cols + c0] as f64;
            let f = elev[r * cols + c2] as f64;
            let g = elev[r2 * cols + c0] as f64;
            let h = elev[r2 * cols + c] as f64;
            let i = elev[r2 * cols + c2] as f64;

            let dz_dx = ((cc + 2.0 * f + i) - (a + 2.0 * d + g)) / (8.0 * cell_w);
            let dz_dy = ((g + 2.0 * h + i) - (a + 2.0 * b + cc)) / (8.0 * cell_h);

            let slope = (dz_dx * dz_dx + dz_dy * dz_dy).sqrt().atan();
            let aspect = if dz_dx != 0.0 || dz_dy != 0.0 {
                let mut asp = dz_dy.atan2(-dz_dx);
                if asp < 0.0 {
                    asp += 2.0 * std::f64::consts::PI;
                }
                asp
            } else {
                0.0
            };

            let val = 255.0 * (cos_z * slope.cos() + sin_z * slope.sin() * (azimuth_rad - aspect).cos());
            shade[r * cols + c] = val.clamp(0.0, 255.0).round() as u8;
        }
    }
    shade
}

pub fn write_hillshade_geotiff(
    out_path: &Path,
    bbox: BBox,
    epsg: u32,
    rows: usize,
    cols: usize,
    mosaic: &DemMosaic,
) -> Result<(), String> {
    let src_3857 = Proj::from_proj_string(
        "+proj=merc +a=6378137 +b=6378137 +lat_ts=0 +lon_0=0 +x_0=0 +y_0=0 +k=1 +units=m +nadgrids=@null +no_defs",
    )
    .map_err(|e| format!("EPSG:3857 init error: {e}"))?;
    let dst_proj = build_target_proj(epsg)?;

    // Project bbox corners to target EPSG to establish uniform north-up raster bounds
    let corners_ll = [
        (bbox.min_lon, bbox.min_lat),
        (bbox.max_lon, bbox.min_lat),
        (bbox.max_lon, bbox.max_lat),
        (bbox.min_lon, bbox.max_lat),
    ];
    let (mut min_e, mut max_e) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut min_n, mut max_n) = (f64::INFINITY, f64::NEG_INFINITY);
    for (lon, lat) in corners_ll {
        let (x3857, y3857) = lonlat_to_3857(lon, lat);
        let mut pt = (x3857, y3857, 0.0);
        proj4rs::transform::transform(&src_3857, &dst_proj, &mut pt)
            .map_err(|e| format!("Corner transform error: {e}"))?;
        min_e = min_e.min(pt.0);
        max_e = max_e.max(pt.0);
        min_n = min_n.min(pt.1);
        max_n = max_n.max(pt.1);
    }

    let cell_w = (max_e - min_e) / (cols as f64);
    let cell_h = (max_n - min_n) / (rows as f64);
    let mut reg_elev = vec![0.0f32; rows * cols];

    for r in 0..rows {
        let n = max_n - (r as f64 + 0.5) * cell_h;
        for c in 0..cols {
            let e = min_e + (c as f64 + 0.5) * cell_w;
            let mut pt = (e, n, 0.0);
            proj4rs::transform::transform(&dst_proj, &src_3857, &mut pt)
                .map_err(|err| format!("Inverse transform error: {err}"))?;
            reg_elev[r * cols + c] = mosaic.sample_bilinear(pt.0, pt.1);
        }
    }

    let shade = compute_hillshade(&reg_elev, rows, cols, cell_w, cell_h);

    let file = File::create(out_path).map_err(|e| format!("Cannot create GeoTIFF: {e}"))?;
    let mut encoder = TiffEncoder::new(BufWriter::new(file))
        .map_err(|e| format!("TIFF encoder error: {e}"))?;

    let mut img = encoder
        .new_image::<Gray8>(cols as u32, rows as u32)
        .map_err(|e| format!("TIFF image error: {e}"))?;

    // GeoTIFF spatial reference tags: PixelScale (33550), Tiepoint (33922), GeoKeyDirectory (34735)
    img.encoder().write_tag(Tag::Unknown(33550), &[cell_w, cell_h, 0.0][..]).map_err(|e| e.to_string())?;
    img.encoder().write_tag(Tag::Unknown(33922), &[0.0, 0.0, 0.0, min_e, max_n, 0.0][..]).map_err(|e| e.to_string())?;
    let geo_keys: [u16; 16] = [
        1, 1, 0, 3,          // Header: version 1, rev 1.0, 3 keys
        1024, 0, 1, 1,       // GTModelTypeGeoKey = ModelTypeProjected (1)
        1025, 0, 1, 1,       // GTRasterTypeGeoKey = RasterPixelIsArea (1)
        3072, 0, 1, epsg as u16, // ProjectedCSTypeGeoKey = EPSG code
    ];
    img.encoder().write_tag(Tag::Unknown(34735), &geo_keys[..]).map_err(|e| e.to_string())?;

    img.write_data(&shade).map_err(|e| format!("Failed writing GeoTIFF pixels: {e}"))
}
