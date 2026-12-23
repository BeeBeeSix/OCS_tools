use crate::dem_engine::BBox;
use reqwest::blocking::Client;
use serde::Deserialize;
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::time::Duration;

#[derive(Clone, Debug, Deserialize)]
pub struct SourceMeta {
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub producer: String,
    #[serde(default)]
    pub license: String,
    #[serde(default)]
    pub website: String,
    #[serde(default)]
    pub resolution: Option<f64>,
    #[serde(default)]
    pub access_year: Option<u32>,
}

pub fn fetch_attribution_catalog() -> Result<HashMap<String, SourceMeta>, String> {
    let url = concat!("https://", "download.", "mapterhorn.com", "/attribution.json");
    let client = Client::builder()
        .user_agent("Mapterhorn-LandXML-Rust/1.0")
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| e.to_string())?;

    let resp = client.get(url).send().map_err(|e| e.to_string())?;
    let list: Vec<SourceMeta> = resp.json().map_err(|e| format!("attribution.json parse: {e}"))?;
    let mut map = HashMap::with_capacity(list.len());
    for item in list {
        if !item.source.is_empty() {
            map.insert(item.source.clone(), item);
        }
    }
    Ok(map)
}

pub fn write_attribution_txt(
    xml_path: &Path,
    bbox: BBox,
    active_zoom: u32,
    matched_ids: &[String],
    catalog: &HashMap<String, SourceMeta>,
) -> Result<String, String> {
    let stem = xml_path.file_stem().and_then(|s| s.to_str()).unwrap_or("Surface");
    let txt_path = xml_path.with_file_name(format!("{stem}_Attribution.txt"));

    let mut out = String::new();
    out.push_str("ELEVATION DATA ATTRIBUTION\n");
    out.push_str("===========================\n");
    out.push_str("Provider: © Mapterhorn (https://mapterhorn.com/attribution/)\n");
    out.push_str(&format!(
        "Export BBox (WGS84): W {:.5}, S {:.5}, E {:.5}, N {:.5} | Tile Zoom: z{}\n\n",
        bbox.min_lon, bbox.min_lat, bbox.max_lon, bbox.max_lat, active_zoom
    ));

    let mut ids: Vec<String> = matched_ids.to_vec();
    if !ids.iter().any(|id| id == "glo30") {
        ids.push("glo30".to_string());
    }

    // Sort highest resolution (smallest meter pixel size) first
    ids.sort_by(|a, b| {
        let ra = catalog.get(a).and_then(|m| m.resolution).unwrap_or(999.0);
        let rb = catalog.get(b).and_then(|m| m.resolution).unwrap_or(999.0);
        ra.partial_cmp(&rb).unwrap_or(std::cmp::Ordering::Equal)
    });

    out.push_str("Contributing Data Owners / Sources (ordered by highest native resolution):\n");
    for (i, id) in ids.iter().enumerate() {
        let role = if i == 0 { "PRIMARY OWNER" } else { "BASE / FALLBACK" };
        if let Some(meta) = catalog.get(id) {
            let res_str = meta.resolution.map(|r| format!("{r} m")).unwrap_or_else(|| "N/A".into());
            let yr_str = meta.access_year.map(|y| y.to_string()).unwrap_or_else(|| "N/A".into());
            out.push_str(&format!(
                "\n[{role}] {} (ID: {id})\n  Producer / Owner : {}\n  Native Resolution: {res_str}\n  License          : {}\n  Access Year      : {yr_str}\n  Website          : {}\n",
                meta.name, meta.producer, meta.license, meta.website
            ));
        } else {
            out.push_str(&format!("\n[{role}] Source ID: {id}\n"));
        }
    }

    fs::write(&txt_path, out).map_err(|e| format!("Failed writing Attribution.txt: {e}"))?;
    Ok(txt_path.to_string_lossy().into_owned())
}
