use image::ImageReader;
use proj4rs::proj::Proj;
use reqwest::blocking::Client;
use reqwest::StatusCode;
use std::io::Cursor;
use std::time::Duration;

const EARTH_HALF_CIRCUMFERENCE: f64 = 20_037_508.342_789_244;
const TILE_HOST: &str = concat!("https://", "tiles.", "mapterhorn.com");

#[derive(Clone, Copy, Debug)]
pub struct BBox {
    pub min_lon: f64,
    pub min_lat: f64,
    pub max_lon: f64,
    pub max_lat: f64,
}

pub struct DemGrid {
    pub rows: usize,
    pub cols: usize,
    pub northings: Vec<f64>,
    pub eastings: Vec<f64>,
    pub elevations: Vec<f32>,
}

pub struct DemMosaic {
    pub data: Vec<f32>,
    pub rows: usize,
    pub cols: usize,
    pub tl_min_x: f64,
    pub tl_max_y: f64,
    pub px_w: f64,
    pub px_h: f64,
}

impl DemMosaic {
    pub fn sample_bilinear(&self, x_3857: f64, y_3857: f64) -> f32 {
        let fx = ((x_3857 - self.tl_min_x) / self.px_w - 0.5).clamp(0.0, (self.cols - 1) as f64);
        let fy = ((self.tl_max_y - y_3857) / self.px_h - 0.5).clamp(0.0, (self.rows - 1) as f64);
        let c0 = fx.floor() as usize;
        let r0 = fy.floor() as usize;
        let c1 = (c0 + 1).min(self.cols - 1);
        let r1 = (r0 + 1).min(self.rows - 1);
        let dx = (fx - c0 as f64) as f32;
        let dy = (fy - r0 as f64) as f32;

        let v00 = self.data[r0 * self.cols + c0];
        let v10 = self.data[r0 * self.cols + c1];
        let v01 = self.data[r1 * self.cols + c0];
        let v11 = self.data[r1 * self.cols + c1];

        let top = v00 * (1.0 - dx) + v10 * dx;
        let bot = v01 * (1.0 - dx) + v11 * dx;
        top * (1.0 - dy) + bot * dy
    }
}

pub fn get_auto_epsg(lon: f64, lat: f64) -> u32 {
    if (165.0..=179.5).contains(&lon) && (-48.0..=-33.0).contains(&lat) {
        return 2193;
    }
    let zone = (((lon + 180.0) / 6.0).floor() as i32 + 1).clamp(1, 60) as u32;
    if lat >= 0.0 {
        32600 + zone
    } else {
        32700 + zone
    }
}

pub fn lon_lat_to_tile(lon: f64, lat: f64, z: u32) -> (u32, u32) {
    let n = (1u64 << z) as f64;
    let x = ((lon + 180.0) / 360.0 * n).floor() as i64;
    let lat_rad = lat.to_radians();
    let y = ((1.0 - (lat_rad.tan() + (1.0 / lat_rad.cos())).ln() / std::f64::consts::PI) / 2.0 * n)
        .floor() as i64;
    let max_idx = (1i64 << z) - 1;
    (x.clamp(0, max_idx) as u32, y.clamp(0, max_idx) as u32)
}

pub fn tile_bounds_3857(z: u32, x: u32, y: u32) -> (f64, f64, f64, f64) {
    let n = (1u64 << z) as f64;
    let tile_span = (2.0 * EARTH_HALF_CIRCUMFERENCE) / n;
    let min_x = -EARTH_HALF_CIRCUMFERENCE + (x as f64) * tile_span;
    let max_x = min_x + tile_span;
    let max_y = EARTH_HALF_CIRCUMFERENCE - (y as f64) * tile_span;
    let min_y = max_y - tile_span;
    (min_x, min_y, max_x, max_y)
}

fn decode_terrarium_webp(webp_bytes: &[u8]) -> Result<Vec<f32>, String> {
    let img = ImageReader::new(Cursor::new(webp_bytes))
        .with_guessed_format()
        .map_err(|e| format!("WebP format error: {e}"))?
        .decode()
        .map_err(|e| format!("WebP decode error: {e}"))?
        .to_rgb8();

    let mut elev = Vec::with_capacity((img.width() * img.height()) as usize);
    for px in img.pixels() {
        let [r, g, b] = px.0;
        elev.push((r as f32 * 256.0) + (g as f32) + (b as f32 / 256.0) - 32768.0);
    }
    Ok(elev)
}
fn try_download_zoom<F>(
    client: &Client,
    bbox: BBox,
    z: u32,
    progress_cb: &mut F,
) -> Result<Option<(Vec<f32>, usize, usize, u32, u32, u32, u32)>, String>
where
    F: FnMut(f32),
{
    let (x_min, y_max) = lon_lat_to_tile(bbox.min_lon, bbox.min_lat, z);
    let (x_max, y_min) = lon_lat_to_tile(bbox.max_lon, bbox.max_lat, z);

    let nx_tiles = (x_max - x_min + 1) as usize;
    let ny_tiles = (y_max - y_min + 1) as usize;
    let total_tiles = (nx_tiles * ny_tiles) as f32;

    let tile_size = 512usize;
    let total_cols = nx_tiles * tile_size;
    let total_rows = ny_tiles * tile_size;
    let mut mosaic = vec![0.0f32; total_rows * total_cols];
    let mut done = 0.0f32;

    for ty in y_min..=y_max {
        for tx in x_min..=x_max {
            let url = format!("{TILE_HOST}/{z}/{tx}/{ty}.webp");
            let resp = client.get(&url).send().map_err(|e| format!("HTTP failed: {e}"))?;
            if resp.status() == StatusCode::NOT_FOUND {
                return Ok(None);
            }
            if !resp.status().is_success() {
                return Err(format!("Tile HTTP {}: {url}", resp.status()));
            }
            let bytes = resp.bytes().map_err(|e| format!("Tile read error: {e}"))?;
            let tile_elev = decode_terrarium_webp(&bytes)?;

            let r_off = (ty - y_min) as usize * tile_size;
            let c_off = (tx - x_min) as usize * tile_size;
            for r in 0..tile_size {
                let src = r * tile_size;
                let dst = (r_off + r) * total_cols + c_off;
                mosaic[dst..dst + tile_size].copy_from_slice(&tile_elev[src..src + tile_size]);
            }
            done += 1.0;
            progress_cb((done / total_tiles) * 0.60);
        }
    }
    Ok(Some((mosaic, total_rows, total_cols, x_min, y_min, x_max, y_max)))
}

pub fn build_target_proj(epsg: u32) -> Result<Proj, String> {
    if let Some(def) = crs_definitions::from_code(epsg as u16) {
        return Proj::from_proj_string(def.proj4).map_err(|e| format!("EPSG:{epsg} error: {e}"));
    }
    if (32601..=32660).contains(&epsg) {
        let p = format!("+proj=utm +zone={} +datum=WGS84 +units=m +no_defs", epsg - 32600);
        return Proj::from_proj_string(&p).map_err(|e| e.to_string());
    }
    if (32701..=32760).contains(&epsg) {
        let p = format!("+proj=utm +zone={} +south +datum=WGS84 +units=m +no_defs", epsg - 32700);
        return Proj::from_proj_string(&p).map_err(|e| e.to_string());
    }
    Err(format!("Unsupported EPSG: {epsg}"))
}

pub fn lonlat_to_3857(lon: f64, lat: f64) -> (f64, f64) {
    let x = EARTH_HALF_CIRCUMFERENCE * (lon / 180.0);
    let lat_rad = lat.clamp(-85.05112878, 85.05112878).to_radians();
    let y = EARTH_HALF_CIRCUMFERENCE * ((std::f64::consts::FRAC_PI_4 + lat_rad / 2.0).tan()).ln() / std::f64::consts::PI;
    (x, y)
}

pub fn fetch_and_reproject_dem<P, L>(
    bbox: BBox,
    zoom: u32,
    step: usize,
    target_epsg: u32,
    mut progress_cb: P,
    mut log_cb: L,
) -> Result<(DemGrid, DemMosaic), String>
where
    P: FnMut(f32),
    L: FnMut(&str),
{
    let client = Client::builder().user_agent("Mapterhorn-LandXML-Rust/1.0").timeout(Duration::from_secs(30)).build().map_err(|e| e.to_string())?;
    let mut result = None;
    let mut active_zoom = zoom;

    let min_z = if zoom >= 14 { 14 } else { 10 };
    for z_try in (min_z..=zoom).rev() {
        log_cb(&format!("Trying zoom {z_try}..."));
        if let Some(data) = try_download_zoom(&client, bbox, z_try, &mut progress_cb)? {
            active_zoom = z_try;
            result = Some(data);
            break;
        }
        log_cb(&format!("Zoom {z_try} 404, stepping down..."));
    }

    let (mosaic, total_rows, total_cols, x_min, y_min, x_max, y_max) = result.ok_or_else(|| "No tiles found down to zoom 10.".to_string())?;
    let (tl_min_x, _, _, tl_max_y) = tile_bounds_3857(active_zoom, x_min, y_min);
    let (_, br_min_y, br_max_x, _) = tile_bounds_3857(active_zoom, x_max, y_max);
    let px_w = (br_max_x - tl_min_x) / (total_cols as f64);
    let px_h = (tl_max_y - br_min_y) / (total_rows as f64);
    let (req_min_x, req_min_y) = lonlat_to_3857(bbox.min_lon, bbox.min_lat);
    let (req_max_x, req_max_y) = lonlat_to_3857(bbox.max_lon, bbox.max_lat);

    let step = step.max(1);
    let col_indices: Vec<usize> = (0..total_cols).filter(|&c| { let x = tl_min_x + (c as f64 + 0.5) * px_w; x >= req_min_x && x <= req_max_x }).step_by(step).collect();
    let row_indices: Vec<usize> = (0..total_rows).filter(|&r| { let y = tl_max_y - (r as f64 + 0.5) * px_h; y >= req_min_y && y <= req_max_y }).step_by(step).collect();

    let (rows, cols) = (row_indices.len(), col_indices.len());
    if rows < 2 || cols < 2 { return Err("Selected rectangle is too small.".into()); }

    let total_pts = rows * cols;
    log_cb(&format!("Reprojecting {total_pts} pts to EPSG:{target_epsg}..."));
    let src_3857 = Proj::from_proj_string("+proj=merc +a=6378137 +b=6378137 +lat_ts=0 +lon_0=0 +x_0=0 +y_0=0 +k=1 +units=m +nadgrids=@null +no_defs").map_err(|e| e.to_string())?;
    let dst_proj = build_target_proj(target_epsg)?;

    let (mut northings, mut eastings, mut elevations) = (Vec::with_capacity(total_pts), Vec::with_capacity(total_pts), Vec::with_capacity(total_pts));
    for &r in &row_indices {
        let y_3857 = tl_max_y - (r as f64 + 0.5) * px_h;
        for &c in &col_indices {
            let x_3857 = tl_min_x + (c as f64 + 0.5) * px_w;
            let mut pt = (x_3857, y_3857, 0.0);
            proj4rs::transform::transform(&src_3857, &dst_proj, &mut pt).map_err(|e| e.to_string())?;
            eastings.push(pt.0);
            northings.push(pt.1);
            elevations.push(mosaic[r * total_cols + c]);
        }
    }
    progress_cb(0.80);
    Ok((DemGrid { rows, cols, northings, eastings, elevations }, DemMosaic { data: mosaic, rows: total_rows, cols: total_cols, tl_min_x, tl_max_y, px_w, px_h }))
}
pub struct SubTileJob {
    pub suffix: String,
    pub bbox: BBox,
}

pub fn split_bbox_into_tiles(bbox: BBox, zoom: u32, step: usize) -> (Vec<SubTileJob>, f64, f64) {
    let mid_lat = (bbox.min_lat + bbox.max_lat) * 0.5;
    let cos_lat = mid_lat.to_radians().cos().max(0.1);
    let base_res_m = 156_543.03392 * cos_lat / (1u64 << zoom) as f64;
    let eff_res_m = base_res_m * (step.max(1) as f64);
    let max_tile_m = (eff_res_m * 5000.0).max(500.0);

    let total_w_m = (bbox.max_lon - bbox.min_lon).abs() * 111_320.0 * cos_lat;
    let total_h_m = (bbox.max_lat - bbox.min_lat).abs() * 111_320.0;
    let n_cols = (total_w_m / max_tile_m).ceil().max(1.0) as usize;
    let n_rows = (total_h_m / max_tile_m).ceil().max(1.0) as usize;

    if n_rows == 1 && n_cols == 1 {
        return (vec![SubTileJob { suffix: String::new(), bbox }], eff_res_m, max_tile_m);
    }

    let d_lon = (bbox.max_lon - bbox.min_lon) / (n_cols as f64);
    let d_lat = (bbox.max_lat - bbox.min_lat) / (n_rows as f64);
    let mut jobs = Vec::with_capacity(n_rows * n_cols);

    for r in 0..n_rows {
        let tile_max_lat = bbox.max_lat - (r as f64) * d_lat;
        let tile_min_lat = if r + 1 == n_rows { bbox.min_lat } else { tile_max_lat - d_lat };
        for c in 0..n_cols {
            let tile_min_lon = bbox.min_lon + (c as f64) * d_lon;
            let tile_max_lon = if c + 1 == n_cols { bbox.max_lon } else { tile_min_lon + d_lon };
            jobs.push(SubTileJob {
                suffix: format!("_R{:02}-C{:02}", r + 1, c + 1),
                bbox: BBox { min_lon: tile_min_lon, min_lat: tile_min_lat, max_lon: tile_max_lon, max_lat: tile_max_lat },
            });
        }
    }
    (jobs, eff_res_m, max_tile_m)
}

pub fn build_valid_terrain_mask(
    elev: &[f32],
    rows: usize,
    cols: usize,
    min_rl: f32,
    mask_flat_water: bool,
) -> Vec<bool> {
    let mut raw_valid = vec![true; rows * cols];
    for r in 0..rows {
        for c in 0..cols {
            let idx = r * cols + c;
            let z = elev[idx];
            if z < min_rl {
                raw_valid[idx] = false;
                continue;
            }
            if mask_flat_water {
                let mut max_detail = 0.0_f32;
                for dr in -1_isize..=1 {
                    let rr = (r as isize + dr).clamp(1, (rows as isize - 2).max(1)) as usize;
                    for dc in -1_isize..=1 {
                        let cc = (c as isize + dc).clamp(1, (cols as isize - 2).max(1)) as usize;
                        let center = elev[rr * cols + cc];
                        let lap_x = (elev[rr * cols + (cc - 1)] + elev[rr * cols + (cc + 1)] - 2.0 * center).abs();
                        let lap_y = (elev[(rr - 1) * cols + cc] + elev[(rr + 1) * cols + cc] - 2.0 * center).abs();
                        max_detail = max_detail.max(lap_x.max(lap_y));
                    }
                }
                if max_detail < 0.004 {
                    raw_valid[idx] = false;
                }
            }
        }
    }

    if !mask_flat_water {
        return raw_valid;
    }

    // 1-pixel erosion removes the 1px seam line between LiDAR and offshore GLO-30 tiles
    let mut eroded = raw_valid.clone();
    for r in 0..rows {
        let r0 = r.saturating_sub(1);
        let r2 = (r + 1).min(rows - 1);
        for c in 0..cols {
            let idx = r * cols + c;
            if !raw_valid[idx] {
                continue;
            }
            let c0 = c.saturating_sub(1);
            let c2 = (c + 1).min(cols - 1);
            'check: for rr in r0..=r2 {
                for cc in c0..=c2 {
                    if !raw_valid[rr * cols + cc] {
                        eroded[idx] = false;
                        break 'check;
                    }
                }
            }
        }
    }
    eroded
}



