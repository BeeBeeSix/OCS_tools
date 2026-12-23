use crate::dem_engine::BBox;
use flate2::read::GzDecoder;
use geo_types::Geometry;
use mvt_reader::feature::Value;
use mvt_reader::Reader;
use pmtiles::reqwest::Client;
use pmtiles::{AsyncPmTilesReader, HttpBackend, TileCoord};
use std::collections::HashSet;
use std::f64::consts::PI;
use std::io::Read;
use std::time::Duration;

#[derive(Clone, Debug)]
pub struct CoveragePolygon {
    pub source_id: String,
    pub bbox: BBox,
    pub ring: Vec<(f64, f64)>,
}

fn tile_xy_to_lonlat(z: u32, x: u32, y: u32, px: f32, py: f32, extent: f32) -> (f64, f64) {
    let n = (1u64 << z) as f64;
    let fx = x as f64 + (px as f64 / extent as f64);
    let fy = y as f64 + (py as f64 / extent as f64);
    let lon = (fx / n) * 360.0 - 180.0;
    let lat = (PI * (1.0 - 2.0 * fy / n)).sinh().atan().to_degrees();
    (lon, lat)
}

fn point_in_ring(lon: f64, lat: f64, ring: &[(f64, f64)]) -> bool {
    let mut inside = false;
    let mut j = ring.len().saturating_sub(1);
    for i in 0..ring.len() {
        let (xi, yi) = ring[i];
        let (xj, yj) = ring[j];
        let intersect = ((yi > lat) != (yj > lat))
            && (lon < (xj - xi) * (lat - yi) / (yj - yi + f64::EPSILON) + xi);
        if intersect {
            inside = !inside;
        }
        j = i;
    }
    inside
}

pub fn polygon_intersects_bbox(poly: &CoveragePolygon, b: BBox) -> bool {
    if poly.bbox.max_lon < b.min_lon
        || poly.bbox.min_lon > b.max_lon
        || poly.bbox.max_lat < b.min_lat
        || poly.bbox.min_lat > b.max_lat
    {
        return false;
    }
    let samples = [
        ((b.min_lon + b.max_lon) * 0.5, (b.min_lat + b.max_lat) * 0.5),
        (b.min_lon, b.min_lat),
        (b.max_lon, b.min_lat),
        (b.max_lon, b.max_lat),
        (b.min_lon, b.max_lat),
    ];
    if samples.iter().any(|&(lon, lat)| point_in_ring(lon, lat, &poly.ring)) {
        return true;
    }
    poly.ring.iter().any(|&(lon, lat)| {
        lon >= b.min_lon && lon <= b.max_lon && lat >= b.min_lat && lat <= b.max_lat
    })
}

fn push_exterior_ring(
    coords: &[geo_types::Coord<f32>],
    source_id: &str,
    z: u32,
    x: u32,
    y: u32,
    extent: f32,
    out: &mut Vec<CoveragePolygon>,
) {
    let mut ring = Vec::with_capacity(coords.len());
    let (mut min_lon, mut max_lon) = (180.0_f64, -180.0_f64);
    let (mut min_lat, mut max_lat) = (90.0_f64, -90.0_f64);

    for c in coords {
        let (lon, lat) = tile_xy_to_lonlat(z, x, y, c.x, c.y, extent);
        min_lon = min_lon.min(lon);
        max_lon = max_lon.max(lon);
        min_lat = min_lat.min(lat);
        max_lat = max_lat.max(lat);
        ring.push((lon, lat));
    }

    if ring.len() >= 3 {
        out.push(CoveragePolygon {
            source_id: source_id.to_string(),
            bbox: BBox { min_lon, min_lat, max_lon, max_lat },
            ring,
        });
    }
}

fn maybe_gunzip(bytes: &[u8]) -> Result<Vec<u8>, String> {
    if bytes.starts_with(&[0x1f, 0x8b]) {
        let mut decoder = GzDecoder::new(bytes);
        let mut out = Vec::new();
        decoder
            .read_to_end(&mut out)
            .map_err(|e| format!("Gzip decode error: {e}"))?;
        Ok(out)
    } else {
        Ok(bytes.to_vec())
    }
}

async fn load_from_pmtiles_url(client: Client, url: &str) -> Result<Vec<CoveragePolygon>, String> {
    let backend = HttpBackend::try_from(client, url).map_err(|e| e.to_string())?;
    let reader = AsyncPmTilesReader::try_from_source(backend)
        .await
        .map_err(|e| format!("PMTiles header error ({url}): {e}"))?;

    let z = reader.get_header().max_zoom.min(3);
    let dim = 1u32 << z;
    let mut polys = Vec::new();

    for x in 0..dim {
        for y in 0..dim {
            let coord = TileCoord::new(z, x, y).map_err(|e| e.to_string())?;
            let Some(raw_bytes) = reader.get_tile(coord).await.map_err(|e| e.to_string())? else {
                continue;
            };
            let bytes = maybe_gunzip(&raw_bytes)?;
            let mvt = Reader::new(bytes).map_err(|e| format!("MVT error: {e}"))?;
            let layer_names = mvt.get_layer_names().map_err(|e| e.to_string())?;

            for (layer_idx, layer_name) in layer_names.iter().enumerate() {
                let features = mvt.get_features(layer_idx).map_err(|e| e.to_string())?;
                for feat in features {
                    let source_id = feat
                        .properties
                        .as_ref()
                        .and_then(|p| p.get("source").or_else(|| p.get("id")).or_else(|| p.get("name")))
                        .map(|v| match v {
                            Value::String(s) => s.clone(),
                            other => format!("{other:?}"),
                        })
                        .unwrap_or_else(|| layer_name.clone());

                    if source_id == "glo30" {
                        continue;
                    }

                    let extent = 4096.0_f32;
                    match &feat.geometry {
                        Geometry::Polygon(poly) => {
                            push_exterior_ring(&poly.exterior().0, &source_id, z as u32, x, y, extent, &mut polys);
                        }
                        Geometry::MultiPolygon(mp) => {
                            for poly in &mp.0 {
                                push_exterior_ring(&poly.exterior().0, &source_id, z as u32, x, y, extent, &mut polys);
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    if polys.is_empty() {
        return Err(format!("0 polygons decoded from {url}"));
    }
    Ok(polys)
}

pub fn fetch_global_coverage_z4() -> Result<Vec<CoveragePolygon>, String> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;

    rt.block_on(async {
        let client = Client::builder()
            .user_agent("Mapterhorn-LandXML-Rust/1.0")
            .timeout(Duration::from_secs(15))
            .build()
            .map_err(|e| e.to_string())?;

        let dl_url = concat!("https://", "download.", "mapterhorn.com", "/coverage.pmtiles");
        load_from_pmtiles_url(client, dl_url).await
    })
}

pub fn find_sources_for_bbox(polys: &[CoveragePolygon], bbox: BBox) -> Vec<String> {
    let mut seen = HashSet::new();
    for poly in polys {
        if polygon_intersects_bbox(poly, bbox) {
            seen.insert(poly.source_id.clone());
        }
    }
    seen.into_iter().collect()
}
