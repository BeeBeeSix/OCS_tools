use crate::dem_engine::{
    build_target_proj, lon_lat_to_tile, lonlat_to_3857, tile_bounds_3857, BBox, SubTileJob,
};
use image::ImageReader;
use proj4rs::proj::Proj;
use reqwest::blocking::Client;
use std::fs::File;
use std::io::{BufWriter, Cursor};
use std::path::Path;
use std::time::Duration;
use tiff::encoder::colortype::RGB8;
use tiff::encoder::TiffEncoder;
use tiff::tags::Tag;

pub fn split_ortho_tiles(bbox: BBox, pixel_size_m: f64) -> (Vec<SubTileJob>, u32, f64) {
    let mid_lat = (bbox.min_lat + bbox.max_lat) * 0.5;
    let cos_lat = mid_lat.to_radians().cos().max(0.1);
    let px_m = pixel_size_m.clamp(0.05, 50.0);

    let raw_z = ((156_543.03392 * cos_lat) / px_m).log2().ceil() as i32;
    let zoom = raw_z.clamp(10, 20) as u32;

    let max_tile_m = (px_m * 5000.0).max(250.0);
    let total_w_m = (bbox.max_lon - bbox.min_lon).abs() * 111_320.0 * cos_lat;
    let total_h_m = (bbox.max_lat - bbox.min_lat).abs() * 111_320.0;

    let n_cols = (total_w_m / max_tile_m).ceil().max(1.0) as usize;
    let n_rows = (total_h_m / max_tile_m).ceil().max(1.0) as usize;

    if n_rows == 1 && n_cols == 1 {
        return (
            vec![SubTileJob {
                suffix: String::new(),
                bbox,
            }],
            zoom,
            max_tile_m,
        );
    }

    let d_lon = (bbox.max_lon - bbox.min_lon) / (n_cols as f64);
    let d_lat = (bbox.max_lat - bbox.min_lat) / (n_rows as f64);
    let mut jobs = Vec::with_capacity(n_rows * n_cols);
    for r in 0..n_rows {
        let t_max_lat = bbox.max_lat - (r as f64) * d_lat;
        let t_min_lat = if r + 1 == n_rows {
            bbox.min_lat
        } else {
            t_max_lat - d_lat
        };
        for c in 0..n_cols {
            let t_min_lon = bbox.min_lon + (c as f64) * d_lon;
            let t_max_lon = if c + 1 == n_cols {
                bbox.max_lon
            } else {
                t_min_lon + d_lon
            };
            jobs.push(SubTileJob {
                suffix: format!("_R{:02}-C{:02}", r + 1, c + 1),
                bbox: BBox {
                    min_lon: t_min_lon,
                    min_lat: t_min_lat,
                    max_lon: t_max_lon,
                    max_lat: t_max_lat,
                },
            });
        }
    }
    (jobs, zoom, max_tile_m)
}
pub fn export_custom_ortho_geotiff<F>(
    out_path: &Path,
    url_template: &str,
    bbox: BBox,
    epsg: u32,
    pixel_size_m: f64,
    mut progress_cb: F,
) -> Result<(usize, usize), String>
where
    F: FnMut(f32),
{
    let (_, zoom, _) = split_ortho_tiles(bbox, pixel_size_m);
    let (x_min, y_max) = lon_lat_to_tile(bbox.min_lon, bbox.min_lat, zoom);
    let (x_max, y_min) = lon_lat_to_tile(bbox.max_lon, bbox.max_lat, zoom);

    let nx = (x_max - x_min + 1) as usize;
    let ny = (y_max - y_min + 1) as usize;
    let total_tiles = (nx * ny) as f32;

    let client = Client::builder()
        .user_agent("Mapterhorn-LandXML-Rust/1.0")
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| e.to_string())?;

    let mut tile_px = 256usize;
    let mut mosaic: Vec<u8> = Vec::new();
    let mut done = 0.0f32;

    for ty in y_min..=y_max {
        for tx in x_min..=x_max {
            let url = url_template
                .replace("{z}", &zoom.to_string())
                .replace("{x}", &tx.to_string())
                .replace("{y}", &ty.to_string());
            let resp = client.get(&url).send().map_err(|e| format!("Ortho HTTP error: {e}"))?;
            if !resp.status().is_success() {
                return Err(format!("Ortho tile HTTP {}: {url}", resp.status()));
            }
            let bytes = resp.bytes().map_err(|e| e.to_string())?;
            let img = ImageReader::new(Cursor::new(&bytes))
                .with_guessed_format()
                .map_err(|e| e.to_string())?
                .decode()
                .map_err(|e| e.to_string())?
                .to_rgb8();

            if mosaic.is_empty() {
                tile_px = img.width() as usize;
                mosaic = vec![0u8; (ny * tile_px) * (nx * tile_px) * 3];
            }

            let total_cols = nx * tile_px;
            let r_off = (ty - y_min) as usize * tile_px;
            let c_off = (tx - x_min) as usize * tile_px;
            let raw = img.as_raw();
            for r in 0..tile_px {
                let src = r * tile_px * 3;
                let dst = ((r_off + r) * total_cols + c_off) * 3;
                mosaic[dst..dst + tile_px * 3].copy_from_slice(&raw[src..src + tile_px * 3]);
            }
            done += 1.0;
            progress_cb((done / total_tiles) * 0.75);
        }
    }

    let (m_cols, m_rows) = (nx * tile_px, ny * tile_px);
    let (tl_min_x, _, _, tl_max_y) = tile_bounds_3857(zoom, x_min, y_min);
    let (_, br_min_y, br_max_x, _) = tile_bounds_3857(zoom, x_max, y_max);
    let px_w = (br_max_x - tl_min_x) / (m_cols as f64);
    let px_h = (tl_max_y - br_min_y) / (m_rows as f64);

    let src_3857 = Proj::from_proj_string(
        "+proj=merc +a=6378137 +b=6378137 +lat_ts=0 +lon_0=0 +x_0=0 +y_0=0 +k=1 +units=m +nadgrids=@null +no_defs",
    )
    .map_err(|e| e.to_string())?;
    let dst_proj = build_target_proj(epsg)?;

    let (mut min_e, mut max_e) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut min_n, mut max_n) = (f64::INFINITY, f64::NEG_INFINITY);
    for (lon, lat) in [
        (bbox.min_lon, bbox.min_lat),
        (bbox.max_lon, bbox.min_lat),
        (bbox.max_lon, bbox.max_lat),
        (bbox.min_lon, bbox.max_lat),
    ] {
        let (x, y) = lonlat_to_3857(lon, lat);
        let mut pt = (x, y, 0.0);
        proj4rs::transform::transform(&src_3857, &dst_proj, &mut pt).map_err(|e| e.to_string())?;
        min_e = min_e.min(pt.0);
        max_e = max_e.max(pt.0);
        min_n = min_n.min(pt.1);
        max_n = max_n.max(pt.1);
    }

    let out_cols = ((max_e - min_e) / pixel_size_m).round().max(2.0) as usize;
    let out_rows = ((max_n - min_n) / pixel_size_m).round().max(2.0) as usize;
    let mut out_rgb = vec![0u8; out_rows * out_cols * 3];

    for r in 0..out_rows {
        let n = max_n - (r as f64 + 0.5) * pixel_size_m;
        for c in 0..out_cols {
            let e = min_e + (c as f64 + 0.5) * pixel_size_m;
            let mut pt = (e, n, 0.0);
            proj4rs::transform::transform(&dst_proj, &src_3857, &mut pt).map_err(|err| err.to_string())?;
            let sc = (((pt.0 - tl_min_x) / px_w) as usize).min(m_cols - 1);
            let sr = (((tl_max_y - pt.1) / px_h) as usize).min(m_rows - 1);
            let s_idx = (sr * m_cols + sc) * 3;
            let d_idx = (r * out_cols + c) * 3;
            out_rgb[d_idx..d_idx + 3].copy_from_slice(&mosaic[s_idx..s_idx + 3]);
        }
    }

    let file = File::create(out_path).map_err(|e| e.to_string())?;
    let mut enc = TiffEncoder::new(BufWriter::new(file)).map_err(|e| e.to_string())?;
    let mut img = enc.new_image::<RGB8>(out_cols as u32, out_rows as u32).map_err(|e| e.to_string())?;
    img.encoder().write_tag(Tag::Unknown(33550), &[pixel_size_m, pixel_size_m, 0.0][..]).map_err(|e| e.to_string())?;
    img.encoder().write_tag(Tag::Unknown(33922), &[0.0, 0.0, 0.0, min_e, max_n, 0.0][..]).map_err(|e| e.to_string())?;
    let geo_keys: [u16; 16] = [1, 1, 0, 3, 1024, 0, 1, 1, 1025, 0, 1, 1, 3072, 0, 1, epsg as u16];
    img.encoder().write_tag(Tag::Unknown(34735), &geo_keys[..]).map_err(|e| e.to_string())?;
    img.write_data(&out_rgb).map_err(|e| e.to_string())?;
    progress_cb(1.0);
    Ok((out_cols, out_rows))
}
