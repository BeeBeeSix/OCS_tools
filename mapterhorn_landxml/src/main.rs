#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod attribution;
mod coverage;
mod dem_engine;
mod dxf_contours;
mod geotiff_writer;
mod landxml_writer;
mod ortho_tiles;

use attribution::{fetch_attribution_catalog, write_attribution_txt, SourceMeta};
use coverage::{fetch_global_coverage_z4, find_sources_for_bbox, CoveragePolygon};
use dem_engine::{
    build_target_proj, build_valid_terrain_mask, fetch_and_reproject_dem, get_auto_epsg,
    lonlat_to_3857, split_bbox_into_tiles, BBox,
};
use dxf_contours::write_contours_dxf;
use eframe::egui;
use geotiff_writer::{write_color_relief_geotiff, write_hillshade_geotiff};
use landxml_writer::write_landxml_surface;
use ortho_tiles::{export_custom_ortho_geotiff, split_ortho_tiles};
use proj4rs::proj::Proj;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread;
use walkers::sources::{Attribution, OpenStreetMap, TileSource};
use walkers::{lon_lat, HttpTiles, Map, MapMemory, Position, TileId};

const OCS_EXE: &str = r"C:\Program Files\Open CAD Studio\OpenCADStudio.exe";
const DEFAULT_KOORD_URL: &str = concat!(
    "https://",
    "tiles-cdn.",
    "koordinates.com",
    "/services;key=46d82432f7c34b909332d8c2241eca53/tiles/v4/layer=120064/EPSG:3857/{z}/{x}/{y}.png"
);

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
enum BaseMapKind {
    Osm,
    OpenTopo,
    EsriImagery,
}

struct CustomBaseSource(BaseMapKind);
impl TileSource for CustomBaseSource {
    fn tile_url(&self, id: TileId) -> String {
        match self.0 {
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

#[derive(Serialize, Deserialize)]
struct UserPrefs {
    base_map: BaseMapKind,
    auto_utm: bool,
    epsg_text: String,
    zoom: u32,
    step: usize,
    min_rl: f32,
    mask_flat_water: bool,
    surf_name: String,
    export_landxml: bool,
    out_path: String,
    export_hillshade: bool,
    hillshade_path: String,
    export_color_relief: bool,
    color_relief_path: String,
    export_contours: bool,
    contour_interval: f32,
    contours_path: String,
    export_ortho: bool,
    ortho_url: String,
    ortho_pixel_m: f64,
    ortho_path: String,
}

enum WorkerMsg {
    Log(String),
    Progress(f32),
    Finished(Result<String, String>),
}

#[derive(Deserialize)]
struct NominatimResult {
    lat: String,
    lon: String,
}

fn append_suffix(path_str: &str, suffix: &str) -> PathBuf {
    let p = PathBuf::from(path_str);
    if suffix.is_empty() {
        return p;
    }
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("Output");
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
    if ext.is_empty() {
        p.with_file_name(format!("{stem}{suffix}"))
    } else {
        p.with_file_name(format!("{stem}{suffix}.{ext}"))
    }
}

struct MapterhornApp {
    tiles: HttpTiles,
    base_map: BaseMapKind,
    map_memory: MapMemory,
    map_center: Position,
    cursor_ll: Option<(f64, f64)>,

    bbox: BBox,
    drag_start: Option<Position>,

    show_coverage: bool,
    source_filter: String,
    coverage_polys: Arc<Mutex<Vec<CoveragePolygon>>>,
    attr_catalog: Arc<Mutex<HashMap<String, SourceMeta>>>,
    bg_rx: Receiver<String>,

    search_query: String,
    auto_utm: bool,
    epsg_text: String,
    zoom: u32,
    step: usize,
    min_rl: f32,
    mask_flat_water: bool,
    surf_name: String,

    export_landxml: bool,
    out_path: String,
    export_hillshade: bool,
    hillshade_path: String,
    export_color_relief: bool,
    color_relief_path: String,
    export_contours: bool,
    contour_interval: f32,
    contours_path: String,
    export_ortho: bool,
    ortho_url: String,
    ortho_pixel_m: f64,
    ortho_path: String,

    is_exporting: bool,
    progress: f32,
    logs: Vec<String>,
    rx: Option<Receiver<WorkerMsg>>,
}
fn prefs_file_path() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("mapterhorn_prefs.json")))
        .unwrap_or_else(|| PathBuf::from("mapterhorn_prefs.json"))
}

impl MapterhornApp {
    fn save_prefs(&self) {
        let prefs = UserPrefs {
            base_map: self.base_map,
            auto_utm: self.auto_utm,
            epsg_text: self.epsg_text.clone(),
            zoom: self.zoom,
            step: self.step,
            min_rl: self.min_rl,
            mask_flat_water: self.mask_flat_water,
            surf_name: self.surf_name.clone(),
            export_landxml: self.export_landxml,
            out_path: self.out_path.clone(),
            export_hillshade: self.export_hillshade,
            hillshade_path: self.hillshade_path.clone(),
            export_color_relief: self.export_color_relief,
            color_relief_path: self.color_relief_path.clone(),
            export_contours: self.export_contours,
            contour_interval: self.contour_interval,
            contours_path: self.contours_path.clone(),
            export_ortho: self.export_ortho,
            ortho_url: self.ortho_url.clone(),
            ortho_pixel_m: self.ortho_pixel_m,
            ortho_path: self.ortho_path.clone(),
        };
        if let Ok(json) = serde_json::to_string_pretty(&prefs) {
            let _ = fs::write(prefs_file_path(), json);
        }
    }

    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let mut map_memory = MapMemory::default();
        let _ = map_memory.set_zoom(14.0);
        let default_bbox = BBox {
            min_lon: 173.9400,
            min_lat: -35.2320,
            max_lon: 173.9550,
            max_lat: -35.2200,
        };
        let desktop = dirs::desktop_dir().unwrap_or_else(|| PathBuf::from("."));
        let saved: Option<UserPrefs> = fs::read_to_string(prefs_file_path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok());

        let base_map = saved.as_ref().map(|p| p.base_map).unwrap_or(BaseMapKind::Osm);
        let coverage_polys = Arc::new(Mutex::new(Vec::new()));
        let attr_catalog = Arc::new(Mutex::new(HashMap::new()));
        let (bg_tx, bg_rx) = mpsc::channel();

        let polys_bg = Arc::clone(&coverage_polys);
        let cat_bg = Arc::clone(&attr_catalog);
        let ctx_bg = cc.egui_ctx.clone();
        thread::spawn(move || {
            if let Ok(cat) = fetch_attribution_catalog() {
                let count = cat.len();
                if let Ok(mut guard) = cat_bg.lock() {
                    *guard = cat;
                }
                let _ = bg_tx.send(format!("Loaded {count} attribution sources."));
            }
            if let Ok(polys) = fetch_global_coverage_z4() {
                let count = polys.len();
                if let Ok(mut guard) = polys_bg.lock() {
                    *guard = polys;
                }
                let _ = bg_tx.send(format!("Loaded {count} coverage polygons."));
            }
            ctx_bg.request_repaint();
        });

        let mut app = Self {
            tiles: HttpTiles::new(CustomBaseSource(base_map), cc.egui_ctx.clone()),
            base_map,
            map_memory,
            map_center: lon_lat(173.9475, -35.2260),
            cursor_ll: None,
            bbox: default_bbox,
            drag_start: None,
            show_coverage: true,
            source_filter: String::new(),
            coverage_polys,
            attr_catalog,
            bg_rx,
            search_query: String::new(),
            auto_utm: saved.as_ref().map(|p| p.auto_utm).unwrap_or(true),
            epsg_text: saved.as_ref().map(|p| p.epsg_text.clone()).unwrap_or_else(|| "2193".into()),
            zoom: saved.as_ref().map(|p| p.zoom).unwrap_or(17),
            step: saved.as_ref().map(|p| p.step).unwrap_or(1),
            min_rl: saved.as_ref().map(|p| p.min_rl).unwrap_or(0.0),
            mask_flat_water: saved.as_ref().map(|p| p.mask_flat_water).unwrap_or(true),
            surf_name: saved.as_ref().map(|p| p.surf_name.clone()).unwrap_or_else(|| "Mapterhorn_EG".into()),
            export_landxml: saved.as_ref().map(|p| p.export_landxml).unwrap_or(true),
            out_path: saved.as_ref().map(|p| p.out_path.clone()).unwrap_or_else(|| desktop.join("Mapterhorn_Surface.xml").to_string_lossy().into()),
            export_hillshade: saved.as_ref().map(|p| p.export_hillshade).unwrap_or(false),
            hillshade_path: saved.as_ref().map(|p| p.hillshade_path.clone()).unwrap_or_else(|| desktop.join("Mapterhorn_Hillshade.tif").to_string_lossy().into()),
            export_color_relief: saved.as_ref().map(|p| p.export_color_relief).unwrap_or(false),
            color_relief_path: saved.as_ref().map(|p| p.color_relief_path.clone()).unwrap_or_else(|| desktop.join("Mapterhorn_ColorRelief.tif").to_string_lossy().into()),
            export_contours: saved.as_ref().map(|p| p.export_contours).unwrap_or(false),
            contour_interval: saved.as_ref().map(|p| p.contour_interval).unwrap_or(1.0),
            contours_path: saved.as_ref().map(|p| p.contours_path.clone()).unwrap_or_else(|| desktop.join("Mapterhorn_Contours.dxf").to_string_lossy().into()),
            export_ortho: saved.as_ref().map(|p| p.export_ortho).unwrap_or(false),
            ortho_url: saved.as_ref().map(|p| p.ortho_url.clone()).unwrap_or_else(|| DEFAULT_KOORD_URL.into()),
            ortho_pixel_m: saved.as_ref().map(|p| p.ortho_pixel_m).unwrap_or(0.30),
            ortho_path: saved.as_ref().map(|p| p.ortho_path.clone()).unwrap_or_else(|| desktop.join("Koordinates_Ortho.tif").to_string_lossy().into()),
            is_exporting: false,
            progress: 0.0,
            logs: vec!["Ready. Loading coverage & attribution metadata...".to_string()],
            rx: None,
        };
        app.update_auto_epsg();
        app
    }
    fn log(&mut self, msg: impl Into<String>) {
        self.logs.push(msg.into());
    }

    fn update_auto_epsg(&mut self) {
        if self.auto_utm {
            let c_lon = (self.bbox.min_lon + self.bbox.max_lon) * 0.5;
            let c_lat = (self.bbox.min_lat + self.bbox.max_lat) * 0.5;
            self.epsg_text = get_auto_epsg(c_lon, c_lat).to_string();
        }
    }

    fn search_location(&mut self) {
        let query = self.search_query.trim().to_string();
        if query.is_empty() {
            return;
        }
        self.log(format!("Searching: {query}..."));
        if let Ok(client) = reqwest::blocking::Client::builder()
            .user_agent("Mapterhorn-LandXML-Rust/1.0")
            .build()
        {
            let search_url = concat!("https://", "nominatim.", "openstreetmap.org", "/search");
            if let Ok(r) = client
                .get(search_url)
                .query(&[("q", query.as_str()), ("format", "json"), ("limit", "1")])
                .send()
            {
                if let Ok(mut items) = r.json::<Vec<NominatimResult>>() {
                    if let Some(first) = items.pop() {
                        if let (Ok(lat), Ok(lon)) =
                            (first.lat.parse::<f64>(), first.lon.parse::<f64>())
                        {
                            self.map_center = lon_lat(lon, lat);
                            self.map_memory.center_at(self.map_center);
                            let _ = self.map_memory.set_zoom(13.0);
                            self.bbox = BBox {
                                min_lon: lon - 0.008,
                                min_lat: lat - 0.006,
                                max_lon: lon + 0.008,
                                max_lat: lat + 0.006,
                            };
                            self.update_auto_epsg();
                            self.log(format!("Moved to {:.4}, {:.4} (EPSG {})", lat, lon, self.epsg_text));
                            return;
                        }
                    }
                }
            }
        }
        self.log("Location not found.");
    }

    fn launch_ocs(&mut self) {
        let out_path = PathBuf::from(self.out_path.trim());
        if !out_path.exists() {
            self.log("WARNING: Export the LandXML file first.");
            return;
        }
        let abs_path = fs::canonicalize(&out_path).unwrap_or(out_path);
        let clean_path = abs_path.to_string_lossy().trim_start_matches(r"\\?\").to_string();
        let cmd_str = format!(r#"LANDXMLIMPORT "{clean_path}""#);
        if let Ok(mut cb) = arboard::Clipboard::new() {
            let _ = cb.set_text(cmd_str.clone());
        }
        if let Some(parent) = PathBuf::from(&clean_path).parent() {
            let scr_path = parent.join("_ocs_import_landxml.scr");
            let _ = fs::write(&scr_path, format!("{cmd_str}\n"));
            if PathBuf::from(OCS_EXE).exists() {
                let _ = Command::new(OCS_EXE).arg("/b").arg(&scr_path).spawn();
                self.log(format!("Launched OCS with script: {cmd_str}"));
            } else {
                self.log(format!("Copied to clipboard: {cmd_str}"));
                let _ = Command::new("explorer").arg(parent).spawn();
            }
        }
    }
    fn start_export(&mut self, ctx: egui::Context) {
        let need_dem = self.export_landxml || self.export_hillshade || self.export_color_relief || self.export_contours;
        if !need_dem && !self.export_ortho {
            self.log("ERROR: Select at least one output format.");
            return;
        }
        let epsg: u32 = match self.epsg_text.trim().parse() {
            Ok(v) => v,
            Err(_) => {
                self.log("ERROR: Invalid EPSG code.");
                return;
            }
        };

        self.save_prefs();

        let (do_xml, xml_str) = (self.export_landxml, self.out_path.trim().to_string());
        let (do_tif, tif_str) = (self.export_hillshade, self.hillshade_path.trim().to_string());
        let (do_col, col_str) = (self.export_color_relief, self.color_relief_path.trim().to_string());
        let (do_dxf, dxf_int, dxf_str) = (self.export_contours, self.contour_interval, self.contours_path.trim().to_string());
        let (do_ort, ort_url, ort_px, ort_str) = (self.export_ortho, self.ortho_url.trim().to_string(), self.ortho_pixel_m, self.ortho_path.trim().to_string());

        let surf_name = if self.surf_name.trim().is_empty() { "Mapterhorn_EG".into() } else { self.surf_name.trim().to_string() };
        let (bbox, zoom, step, min_rl, mask_water) = (self.bbox, self.zoom, self.step, self.min_rl, self.mask_flat_water);
        let (polys_arc, cat_arc) = (Arc::clone(&self.coverage_polys), Arc::clone(&self.attr_catalog));

        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        self.is_exporting = true;
        self.progress = 0.0;

        thread::spawn(move || {
            let mut ref_path = PathBuf::new();
            if need_dem {
                let (jobs, _, _) = split_bbox_into_tiles(bbox, zoom, step);
                let total_jobs = jobs.len();
                for (idx, job) in jobs.iter().enumerate() {
                    let lbl = if job.suffix.is_empty() { "DEM 1/1".into() } else { format!("DEM {}/{} ({})", idx + 1, total_jobs, job.suffix.trim_start_matches('_')) };
                    let _ = tx.send(WorkerMsg::Log(format!("Processing {lbl}...")));
                    ctx.request_repaint();

                    let (base, span) = ((idx as f32) / (total_jobs as f32) * 0.7, 0.7 / (total_jobs as f32));
                    let res = fetch_and_reproject_dem(
                        job.bbox, zoom, step, epsg,

                        |p| { let _ = tx.send(WorkerMsg::Progress(base + p * span)); ctx.request_repaint(); },
                        |m| { let _ = tx.send(WorkerMsg::Log(format!("  [{lbl}] {m}"))); ctx.request_repaint(); },
                    )
                    .and_then(|(grid, mosaic)| {
                        let valid_mask = build_valid_terrain_mask(&grid.elevations, grid.rows, grid.cols, min_rl, mask_water);
                        if do_xml {
                            let p = append_suffix(&xml_str, &job.suffix);
                            if write_landxml_surface(&p, &format!("{surf_name}{}", job.suffix), epsg, &grid, &valid_mask)? {
                                let _ = tx.send(WorkerMsg::Log(format!("Saved LandXML: {}", p.display())));
                            }
                            if ref_path.as_os_str().is_empty() { ref_path = PathBuf::from(&xml_str); }
                        }
                        if do_tif {
                            let p = append_suffix(&tif_str, &job.suffix);
                            write_hillshade_geotiff(&p, job.bbox, epsg, grid.rows, grid.cols, &mosaic, min_rl, mask_water)?;
                            let _ = tx.send(WorkerMsg::Log(format!("Saved Hillshade: {}", p.display())));
                            if ref_path.as_os_str().is_empty() { ref_path = PathBuf::from(&tif_str); }
                        }
                        if do_col {
                            let p = append_suffix(&col_str, &job.suffix);
                            write_color_relief_geotiff(&p, job.bbox, epsg, grid.rows, grid.cols, &mosaic, min_rl, mask_water)?;
                            let _ = tx.send(WorkerMsg::Log(format!("Saved Color-Relief: {}", p.display())));
                            if ref_path.as_os_str().is_empty() { ref_path = PathBuf::from(&col_str); }
                        }
                        if do_dxf {
                            let p = append_suffix(&dxf_str, &job.suffix);
                            let segs = write_contours_dxf(&p, &grid, &valid_mask, dxf_int, 5)?;
                            let _ = tx.send(WorkerMsg::Log(format!("Saved Contours ({segs} segs): {}", p.display())));
                            if ref_path.as_os_str().is_empty() { ref_path = PathBuf::from(&dxf_str); }
                        }
                        Ok(())
                    });

                    if let Err(e) = res {
                        let _ = tx.send(WorkerMsg::Finished(Err(e)));
                        ctx.request_repaint();
                        return;
                    }
                }
                let polys = polys_arc.lock().map(|g| g.clone()).unwrap_or_default();
                let catalog = cat_arc.lock().map(|g| g.clone()).unwrap_or_default();
                let matched = find_sources_for_bbox(&polys, bbox);
                if let Ok(attr_path) = write_attribution_txt(&ref_path, bbox, zoom, &matched, &catalog) {
                    let _ = tx.send(WorkerMsg::Log(format!("Saved Attribution: {attr_path}")));
                }
            }

            if do_ort {
                let (ort_jobs, ort_z, _) = split_ortho_tiles(bbox, ort_px);
                let total_ort = ort_jobs.len();
                for (idx, job) in ort_jobs.iter().enumerate() {
                    let lbl = if job.suffix.is_empty() { "Ortho 1/1".into() } else { format!("Ortho {}/{} ({})", idx + 1, total_ort, job.suffix.trim_start_matches('_')) };
                    let _ = tx.send(WorkerMsg::Log(format!("Downloading {lbl} at z{ort_z} ({ort_px:.2}m/px)...")));
                    ctx.request_repaint();
                    let p = append_suffix(&ort_str, &job.suffix);
                    let (base, span) = (0.7 + (idx as f32) / (total_ort as f32) * 0.3, 0.3 / (total_ort as f32));
                    match export_custom_ortho_geotiff(&p, &ort_url, job.bbox, epsg, ort_px, |prog| {
                        let _ = tx.send(WorkerMsg::Progress(base + prog * span));
                        ctx.request_repaint();
                    }) {
                        Ok((w, h)) => { let _ = tx.send(WorkerMsg::Log(format!("Saved Ortho ({w}x{h}): {}", p.display()))); }
                        Err(e) => { let _ = tx.send(WorkerMsg::Finished(Err(e))); ctx.request_repaint(); return; }
                    }
                }
            }

            let _ = tx.send(WorkerMsg::Progress(1.0));
            let _ = tx.send(WorkerMsg::Finished(Ok("All selected exports finished.".into())));
            ctx.request_repaint();
        });
    }
}
impl eframe::App for MapterhornApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        while let Ok(msg) = self.bg_rx.try_recv() {
            self.logs.push(msg);
        }
        if let Some(rx) = &self.rx {
            let mut done = false;
            while let Ok(msg) = rx.try_recv() {
                match msg {
                    WorkerMsg::Log(l) => self.logs.push(l),
                    WorkerMsg::Progress(p) => self.progress = p,
                    WorkerMsg::Finished(r) => {
                        done = true;
                        match r {
                            Ok(m) => self.logs.push(m),
                            Err(e) => self.logs.push(format!("ERROR: {e}")),
                        }
                    }
                }
            }
            if done {
                self.is_exporting = false;
                self.rx = None;
            }
        }

        egui::Panel::left("controls").exact_size(355.0).show(ui, |ui| {
            egui::ScrollArea::vertical().id_salt("left_controls_scroll").show(ui, |ui| {
                ui.heading("Map & Coverage");
                ui.horizontal(|ui| {
                    ui.label("Base Map:");
                    let mut changed = false;
                    changed |= ui.selectable_value(&mut self.base_map, BaseMapKind::Osm, "OSM").changed();
                    changed |= ui.selectable_value(&mut self.base_map, BaseMapKind::OpenTopo, "Topo").changed();
                    changed |= ui.selectable_value(&mut self.base_map, BaseMapKind::EsriImagery, "Aerial").changed();
                    if changed {
                        self.tiles = HttpTiles::new(CustomBaseSource(self.base_map), ui.ctx().clone());
                    }
                });
                ui.checkbox(&mut self.show_coverage, "Show High-Res Coverage (zoom <= 11)");
                ui.horizontal(|ui| {
                    ui.label("Source Filter:");
                    ui.add(egui::TextEdit::singleline(&mut self.source_filter).desired_width(80.0));
                });

                let (jobs, res_m, max_m) = split_bbox_into_tiles(self.bbox, self.zoom, self.step);
                ui.monospace(format!(
                    "BBox: {:.4},{:.4} -> {:.4},{:.4}\nDEM Res: ~{:.2}m | Max Tile: {:.0}km | Tiles: {}",
                    self.bbox.min_lon, self.bbox.min_lat, self.bbox.max_lon, self.bbox.max_lat,
                    res_m, max_m / 1000.0, jobs.len()
                ));

                ui.separator();
                if ui.checkbox(&mut self.auto_utm, "Auto EPSG (NZTM 2193 / UTM)").changed() {
                    self.update_auto_epsg();
                }
                egui::Grid::new("settings_grid").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                    ui.label("EPSG Code:");
                    ui.add_enabled(!self.auto_utm, egui::TextEdit::singleline(&mut self.epsg_text).desired_width(100.0));
                    ui.end_row();
                    ui.label("DEM Zoom / Step:");
                    ui.horizontal(|ui| {
                        ui.add(egui::DragValue::new(&mut self.zoom).range(10..=18));
                        ui.add(egui::DragValue::new(&mut self.step).range(1..=16));
                    });
                    ui.end_row();
                    ui.label("Minimum RL (m):");
                    ui.add(egui::DragValue::new(&mut self.min_rl).speed(0.5).suffix(" m"));
                    ui.end_row();
                    ui.label("Surface Name:");
                    ui.add(egui::TextEdit::singleline(&mut self.surf_name).desired_width(120.0));
                    ui.end_row();
                });
                ui.checkbox(&mut self.mask_flat_water, "Mask Flat Water (< 1.5 m & slope < 0.2°)");

                ui.separator();
                ui.checkbox(&mut self.export_landxml, egui::RichText::new("Output LandXML (.xml)").strong());
                ui.horizontal(|ui| {
                    ui.add_enabled(self.export_landxml, egui::TextEdit::singleline(&mut self.out_path).desired_width(245.0));
                    if ui.add_enabled(self.export_landxml, egui::Button::new("...")).clicked() {
                        if let Some(p) = rfd::FileDialog::new().add_filter("LandXML", &["xml"]).save_file() {
                            self.out_path = p.to_string_lossy().into();
                        }
                    }
                });

                ui.checkbox(&mut self.export_hillshade, egui::RichText::new("Output Hillshade GeoTIFF (.tif)").strong());
                ui.horizontal(|ui| {
                    ui.add_enabled(self.export_hillshade, egui::TextEdit::singleline(&mut self.hillshade_path).desired_width(245.0));
                    if ui.add_enabled(self.export_hillshade, egui::Button::new("...")).clicked() {
                        if let Some(p) = rfd::FileDialog::new().add_filter("GeoTIFF", &["tif"]).save_file() {
                            self.hillshade_path = p.to_string_lossy().into();
                        }
                    }
                });

                ui.checkbox(&mut self.export_color_relief, egui::RichText::new("Output Color-Relief GeoTIFF (.tif)").strong());
                ui.horizontal(|ui| {
                    ui.add_enabled(self.export_color_relief, egui::TextEdit::singleline(&mut self.color_relief_path).desired_width(245.0));
                    if ui.add_enabled(self.export_color_relief, egui::Button::new("...")).clicked() {
                        if let Some(p) = rfd::FileDialog::new().add_filter("GeoTIFF", &["tif"]).save_file() {
                            self.color_relief_path = p.to_string_lossy().into();
                        }
                    }
                });

                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.export_contours, egui::RichText::new("Contours DXF").strong());
                    ui.label("Int:");
                    ui.add_enabled(self.export_contours, egui::DragValue::new(&mut self.contour_interval).range(0.25..=50.0).speed(0.25).suffix("m"));
                });
                ui.horizontal(|ui| {
                    ui.add_enabled(self.export_contours, egui::TextEdit::singleline(&mut self.contours_path).desired_width(245.0));
                    if ui.add_enabled(self.export_contours, egui::Button::new("...")).clicked() {
                        if let Some(p) = rfd::FileDialog::new().add_filter("DXF", &["dxf"]).save_file() {
                            self.contours_path = p.to_string_lossy().into();
                        }
                    }
                });

                ui.separator();
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.export_ortho, egui::RichText::new("Custom Ortho GeoTIFF").strong());
                    ui.label("Px:");
                    ui.add_enabled(self.export_ortho, egui::DragValue::new(&mut self.ortho_pixel_m).range(0.05..=20.0).speed(0.05).suffix("m"));
                });
                ui.add_enabled(self.export_ortho, egui::TextEdit::singleline(&mut self.ortho_url).hint_text("XYZ URL with {z}/{x}/{y}").desired_width(f32::INFINITY));
                ui.horizontal(|ui| {
                    ui.add_enabled(self.export_ortho, egui::TextEdit::singleline(&mut self.ortho_path).desired_width(245.0));
                    if ui.add_enabled(self.export_ortho, egui::Button::new("...")).clicked() {
                        if let Some(p) = rfd::FileDialog::new().add_filter("GeoTIFF", &["tif"]).save_file() {
                            self.ortho_path = p.to_string_lossy().into();
                        }
                    }
                });

                ui.add_space(6.0);
                if ui.add_enabled(!self.is_exporting, egui::Button::new("Fetch & Export Selected").min_size(egui::vec2(f32::INFINITY, 28.0))).clicked() {
                    self.start_export(ui.ctx().clone());
                }
                if ui.add(egui::Button::new("Open LandXML in Open CAD Studio").min_size(egui::vec2(f32::INFINITY, 24.0))).clicked() {
                    self.launch_ocs();
                }

                ui.add_space(4.0);
                ui.add(egui::ProgressBar::new(self.progress).show_percentage());
                for line in self.logs.iter().rev().take(12).rev() {
                    ui.add(egui::Label::new(egui::RichText::new(line).monospace()).wrap());
                }
            });
        });
        egui::CentralPanel::default().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label("Search:");
                let resp = ui.add(egui::TextEdit::singleline(&mut self.search_query).desired_width(220.0));
                if (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) || ui.button("Go").clicked() {
                    self.search_location();
                }
                if let Some((lon, lat)) = self.cursor_ll {
                    let mut coord_str = format!("Lat: {:.5}, Lon: {:.5}", lat, lon);
                    if let Ok(epsg) = self.epsg_text.trim().parse::<u32>() {
                        if let (Ok(s3857), Ok(dst)) = (
                            Proj::from_proj_string("+proj=merc +a=6378137 +b=6378137 +lat_ts=0 +lon_0=0 +x_0=0 +y_0=0 +k=1 +units=m +nadgrids=@null +no_defs"),
                            build_target_proj(epsg),
                        ) {
                            let (x, y) = lonlat_to_3857(lon, lat);
                            let mut pt = (x, y, 0.0);
                            if proj4rs::transform::transform(&s3857, &dst, &mut pt).is_ok() {
                                coord_str = format!("E: {:.1}, N: {:.1} (EPSG:{}) | {:.5}, {:.5}", pt.0, pt.1, epsg, lat, lon);
                            }
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.monospace(coord_str);
                    });
                }
            });
            ui.separator();

            let mut bbox_changed = false;
            let drag_start = &mut self.drag_start;
            let bbox = &mut self.bbox;
            let cursor_ll = &mut self.cursor_ll;
            let (zoom_val, step_val) = (self.zoom, self.step);
            let show_cov = self.show_coverage && self.map_memory.zoom() <= 11.5;
            let filter_str = self.source_filter.trim().to_lowercase();
            let polys_arc = Arc::clone(&self.coverage_polys);

            let map = Map::new(Some(&mut self.tiles), &mut self.map_memory, self.map_center);
            map.show(ui, |ui, response, projector, _memory| {
                if show_cov {
                    if let Ok(polys) = polys_arc.lock() {
                        let stroke = egui::Stroke::new(1.5, egui::Color32::from_rgb(30, 136, 229));
                        for poly in polys.iter() {
                            if !filter_str.is_empty() && !poly.source_id.to_lowercase().contains(&filter_str) {
                                continue;
                            }
                            let pts: Vec<egui::Pos2> = poly
                                .ring
                                .iter()
                                .map(|&(lon, lat)| projector.project(lon_lat(lon, lat)).to_pos2())
                                .collect();
                            if pts.len() >= 3 {
                                ui.painter().add(egui::Shape::closed_line(pts, stroke));
                            }
                        }
                    }
                }

                let (shift_held, sec_down, pri_down) = ui.input(|i| {
                    (
                        i.modifiers.shift,
                        i.pointer.secondary_down(),
                        i.pointer.primary_down(),
                    )
                });
                if let Some(pos) = response.hover_pos() {
                    let ll = projector.unproject(pos.to_vec2());
                    *cursor_ll = Some((ll.x(), ll.y()));
                    if (sec_down || (shift_held && pri_down)) && drag_start.is_none() {
                        *drag_start = Some(ll);
                    } else if sec_down || (shift_held && pri_down) {
                        if let Some(s) = *drag_start {
                            *bbox = BBox {
                                min_lon: s.x().min(ll.x()),
                                min_lat: s.y().min(ll.y()),
                                max_lon: s.x().max(ll.x()),
                                max_lat: s.y().max(ll.y()),
                            };
                            bbox_changed = true;
                        }
                    } else {
                        *drag_start = None;
                    }
                } else if !sec_down && !pri_down {
                    *drag_start = None;
                }

                let tl = projector.project(lon_lat(bbox.min_lon, bbox.max_lat));
                let br = projector.project(lon_lat(bbox.max_lon, bbox.min_lat));
                ui.painter().rect(
                    egui::Rect::from_two_pos(tl.to_pos2(), br.to_pos2()),
                    0.0,
                    egui::Color32::from_rgba_unmultiplied(230, 57, 70, 25),
                    egui::Stroke::new(2.0, egui::Color32::from_rgb(230, 57, 70)),
                    egui::StrokeKind::Middle,
                );

                let (p_jobs, _, _) = split_bbox_into_tiles(*bbox, zoom_val, step_val);
                if p_jobs.len() > 1 {
                    let gs = egui::Stroke::new(1.0, egui::Color32::from_rgba_unmultiplied(230, 57, 70, 140));
                    for j in &p_jobs {
                        let r = egui::Rect::from_two_pos(
                            projector.project(lon_lat(j.bbox.min_lon, j.bbox.max_lat)).to_pos2(),
                            projector.project(lon_lat(j.bbox.max_lon, j.bbox.min_lat)).to_pos2(),
                        );
                        ui.painter().rect_stroke(r, 0.0, gs, egui::StrokeKind::Middle);
                    }
                }
            });

            if bbox_changed {
                self.update_auto_epsg();
            }
        });
    }
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Mapterhorn OSM -> Civil CAD & GIS Exporter")
            .with_inner_size([1120.0, 760.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Mapterhorn Civil Exporter",
        options,
        Box::new(|cc| Ok(Box::new(MapterhornApp::new(cc)))),
    )
}
