use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use walkers::sources::{Attribution, OpenStreetMap, TileSource};
use walkers::TileId;

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum BaseMapKind {
    Osm,
    OpenTopo,
    EsriImagery,
}

pub struct CustomBaseSource {
    pub kind: BaseMapKind,
    pub custom_url: Option<String>,
}

impl TileSource for CustomBaseSource {
    fn tile_url(&self, id: TileId) -> String {
        if let Some(tpl) = &self.custom_url {
            return tpl
                .replace("{z}", &id.zoom.to_string())
                .replace("{x}", &id.x.to_string())
                .replace("{y}", &id.y.to_string());
        }
        match self.kind {
            BaseMapKind::Osm => OpenStreetMap.tile_url(id),
            BaseMapKind::OpenTopo => format!(
                "{}/{}/{}/{}.png",
                concat!("https://", "a.tile.", "opentopomap.org"),
                id.zoom, id.x, id.y
            ),
            BaseMapKind::EsriImagery => format!(
                "{}/{}/{}/{}",
                concat!("https://", "server.", "arcgisonline.com", "/ArcGIS/rest/services/World_Imagery/MapServer/tile"),
                id.zoom, id.y, id.x
            ),
        }
    }

    fn attribution(&self) -> Attribution {
        OpenStreetMap.attribution()
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct OrthoPreset {
    pub name: String,
    pub url: String,
    #[serde(default = "default_px_m")]
    pub pixel_size_m: f64,
}
fn default_px_m() -> f64 { 0.30 }

pub fn ortho_json_path() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("ortho_sources.json")))
        .unwrap_or_else(|| PathBuf::from("ortho_sources.json"))
}

pub fn load_or_create_ortho_presets() -> Vec<OrthoPreset> {
    let path = ortho_json_path();
    if let Ok(text) = fs::read_to_string(&path) {
        if let Ok(list) = serde_json::from_str::<Vec<OrthoPreset>>(&text) {
            if !list.is_empty() {
                return list;
            }
        }
    }

    let defaults = vec![
        OrthoPreset {
            name: "Northland Aerials".into(),
            url: concat!("https://", "tiles-cdn.", "koordinates.com", "/services;key=46d82432f7c34b909332d8c2241eca53/tiles/v4/layer=120064/EPSG:3857/{z}/{x}/{y}.png").into(),
            pixel_size_m: 0.30,
        },
        OrthoPreset {
            name: "Bathy_Charts_NorthIsland".into(),
            url: concat!("https://", "tiles-cdn.", "koordinates.com", "/services;key=46d82432f7c34b909332d8c2241eca53/tiles/v4/set=4758/EPSG:3857/{z}/{x}/{y}.png").into(),
            pixel_size_m: 2.00,
        },
    ];
    if let Ok(json) = serde_json::to_string_pretty(&defaults) {
        let _ = fs::write(&path, json);
    }
    defaults
}

#[derive(Serialize, Deserialize)]
pub struct UserPrefs {
    pub base_map: BaseMapKind,
    pub auto_utm: bool,
    pub epsg_text: String,
    pub zoom: u32,
    pub step: usize,
    pub min_rl: f32,
    pub mask_flat_water: bool,
    pub surf_name: String,
    pub export_landxml: bool,
    pub out_path: String,
    pub export_hillshade: bool,
    pub hillshade_path: String,
    pub export_color_relief: bool,
    pub color_relief_path: String,
    pub export_contours: bool,
    pub contour_interval: f32,
    pub contours_path: String,
    pub export_ortho: bool,
    pub ortho_url: String,
    pub ortho_pixel_m: f64,
    pub ortho_path: String,
}

pub fn prefs_file_path() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("mapterhorn_prefs.json")))
        .unwrap_or_else(|| PathBuf::from("mapterhorn_prefs.json"))
}
