use crate::dem_engine::{build_target_proj, build_valid_terrain_mask, lonlat_to_3857, BBox, DemMosaic};
use proj4rs::proj::Proj;
use std::fs::File;
use std::io::BufWriter;
use std::path::Path;
use tiff::encoder::colortype::RGBA8;
use tiff::encoder::TiffEncoder;
use tiff::tags::Tag;

fn compute_hillshade_rgba(
    elev: &[f32],
    rows: usize,
    cols: usize,
    cell_w: f64,
    cell_h: f64,
    min_rl: f32,
    mask_flat_water: bool,
) -> Vec<u8> {
    let valid = build_valid_terrain_mask(elev, rows, cols, min_rl, mask_flat_water);
    let mut rgba = vec![0u8; rows * cols * 4];
    let azimuth_rad = (360.0 - 315.0 + 90.0_f64).to_radians();
    let zenith_rad = (90.0 - 45.0_f64).to_radians();
    let cos_z = zenith_rad.cos();
    let sin_z = zenith_rad.sin();

    for r in 0..rows {
        let r0 = r.saturating_sub(1);
        let r2 = (r + 1).min(rows - 1);
        for c in 0..cols {
            let idx = r * cols + c;
            if !valid[idx] {
                continue;
            }
            let center_z = elev[idx] as f64;
            let sample = |rr: usize, cc: usize| -> f64 {
                let n_idx = rr * cols + cc;
                if valid[n_idx] { elev[n_idx] as f64 } else { center_z }
            };

            let c0 = c.saturating_sub(1);
            let c2 = (c + 1).min(cols - 1);
            let (a, b, cc) = (sample(r0, c0), sample(r0, c), sample(r0, c2));
            let (d, f) = (sample(r, c0), sample(r, c2));
            let (g, h, i) = (sample(r2, c0), sample(r2, c), sample(r2, c2));

            let dz_dx = ((cc + 2.0 * f + i) - (a + 2.0 * d + g)) / (8.0 * cell_w);
            let dz_dy = ((g + 2.0 * h + i) - (a + 2.0 * b + cc)) / (8.0 * cell_h);
            let slope = (dz_dx * dz_dx + dz_dy * dz_dy).sqrt().atan();
            let aspect = if dz_dx != 0.0 || dz_dy != 0.0 {
                let mut asp = dz_dy.atan2(-dz_dx);
                if asp < 0.0 { asp += 2.0 * std::f64::consts::PI; }
                asp
            } else {
                0.0
            };

            let val = 255.0 * (cos_z * slope.cos() + sin_z * slope.sin() * (azimuth_rad - aspect).cos());
            let shade = val.clamp(0.0, 255.0).round() as u8;
            let base = idx * 4;
            rgba[base] = shade;
            rgba[base + 1] = shade;
            rgba[base + 2] = shade;
            rgba[base + 3] = 255;
        }
    }
    rgba
}

fn resample_to_target_epsg(
    bbox: BBox,
    epsg: u32,
    rows: usize,
    cols: usize,
    mosaic: &DemMosaic,
) -> Result<(Vec<f32>, f64, f64, f64, f64), String> {
    let src_3857 = Proj::from_proj_string("+proj=merc +a=6378137 +b=6378137 +lat_ts=0 +lon_0=0 +x_0=0 +y_0=0 +k=1 +units=m +nadgrids=@null +no_defs").map_err(|e| e.to_string())?;
    let dst_proj = build_target_proj(epsg)?;

    let (mut min_e, mut max_e) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut min_n, mut max_n) = (f64::INFINITY, f64::NEG_INFINITY);
    for (lon, lat) in [(bbox.min_lon, bbox.min_lat), (bbox.max_lon, bbox.min_lat), (bbox.max_lon, bbox.max_lat), (bbox.min_lon, bbox.max_lat)] {
        let (x, y) = lonlat_to_3857(lon, lat);
        let mut pt = (x, y, 0.0);
        proj4rs::transform::transform(&src_3857, &dst_proj, &mut pt).map_err(|e| e.to_string())?;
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
            proj4rs::transform::transform(&dst_proj, &src_3857, &mut pt).map_err(|err| err.to_string())?;
            reg_elev[r * cols + c] = mosaic.sample_bilinear(pt.0, pt.1);
        }
    }
    Ok((reg_elev, min_e, max_n, cell_w, cell_h))
}
fn save_rgba_geotiff(
    out_path: &Path,
    epsg: u32,
    rows: usize,
    cols: usize,
    min_e: f64,
    max_n: f64,
    cell_w: f64,
    cell_h: f64,
    rgba: &[u8],
) -> Result<(), String> {
    let file = File::create(out_path).map_err(|e| format!("Cannot create GeoTIFF: {e}"))?;
    let mut encoder = TiffEncoder::new(BufWriter::new(file)).map_err(|e| e.to_string())?;
    let mut img = encoder.new_image::<RGBA8>(cols as u32, rows as u32).map_err(|e| e.to_string())?;
    img.encoder().write_tag(Tag::Unknown(33550), &[cell_w, cell_h, 0.0][..]).map_err(|e| e.to_string())?;
    img.encoder().write_tag(Tag::Unknown(33922), &[0.0, 0.0, 0.0, min_e, max_n, 0.0][..]).map_err(|e| e.to_string())?;
    img.encoder().write_tag(Tag::Unknown(34735), &[1u16, 1, 0, 3, 1024, 0, 1, 1, 1025, 0, 1, 1, 3072, 0, 1, epsg as u16][..]).map_err(|e| e.to_string())?;
    img.write_data(rgba).map_err(|e| e.to_string())
}

pub fn write_hillshade_geotiff(
    out_path: &Path,
    bbox: BBox,
    epsg: u32,
    rows: usize,
    cols: usize,
    mosaic: &DemMosaic,
    min_rl: f32,
    mask_flat_water: bool,
) -> Result<(), String> {
    let (reg_elev, min_e, max_n, cell_w, cell_h) = resample_to_target_epsg(bbox, epsg, rows, cols, mosaic)?;
    let rgba = compute_hillshade_rgba(&reg_elev, rows, cols, cell_w, cell_h, min_rl, mask_flat_water);
    save_rgba_geotiff(out_path, epsg, rows, cols, min_e, max_n, cell_w, cell_h, &rgba)
}

fn hypsometric_color(z: f32, z_min: f32, z_max: f32) -> [f64; 3] {
    let span = (z_max - z_min).max(1.0);
    let t = ((z - z_min) / span).clamp(0.0, 1.0) as f64;
    let stops: [(f64, [f64; 3]); 4] = [
        (0.00, [112.0, 168.0, 108.0]),
        (0.35, [212.0, 206.0, 142.0]),
        (0.75, [168.0, 128.0, 96.0]),
        (1.00, [245.0, 245.0, 248.0]),
    ];
    for w in stops.windows(2) {
        let (t0, c0) = w[0];
        let (t1, c1) = w[1];
        if t >= t0 && t <= t1 {
            let f = (t - t0) / (t1 - t0);
            return [c0[0] + (c1[0] - c0[0]) * f, c0[1] + (c1[1] - c0[1]) * f, c0[2] + (c1[2] - c0[2]) * f];
        }
    }
    stops[3].1
}

pub fn write_color_relief_geotiff(
    out_path: &Path,
    bbox: BBox,
    epsg: u32,
    rows: usize,
    cols: usize,
    mosaic: &DemMosaic,
    min_rl: f32,
    mask_flat_water: bool,
) -> Result<(), String> {
    let (reg_elev, min_e, max_n, cell_w, cell_h) = resample_to_target_epsg(bbox, epsg, rows, cols, mosaic)?;
    let mut rgba = compute_hillshade_rgba(&reg_elev, rows, cols, cell_w, cell_h, min_rl, mask_flat_water);

    let (mut z_min, mut z_max) = (f32::INFINITY, f32::NEG_INFINITY);
    for (idx, &z) in reg_elev.iter().enumerate() {
        if rgba[idx * 4 + 3] > 0 {
            z_min = z_min.min(z);
            z_max = z_max.max(z);
        }
    }

    for (idx, &z) in reg_elev.iter().enumerate() {
        let base = idx * 4;
        if rgba[base + 3] > 0 {
            let shade_factor = 0.45 + 0.55 * (rgba[base] as f64 / 255.0);
            let [cr, cg, cb] = hypsometric_color(z, z_min, z_max);
            rgba[base] = (cr * shade_factor).clamp(0.0, 255.0) as u8;
            rgba[base + 1] = (cg * shade_factor).clamp(0.0, 255.0) as u8;
            rgba[base + 2] = (cb * shade_factor).clamp(0.0, 255.0) as u8;
        }
    }

    save_rgba_geotiff(out_path, epsg, rows, cols, min_e, max_n, cell_w, cell_h, &rgba)
}
