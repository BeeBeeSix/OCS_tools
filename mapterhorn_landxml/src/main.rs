#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod attribution;
mod coverage;
mod dem_engine;
mod geotiff_writer;
mod landxml_writer;

use attribution::{fetch_attribution_catalog, write_attribution_txt, SourceMeta};
use coverage::{fetch_global_coverage_z4, find_sources_for_bbox, CoveragePolygon};
use dem_engine::{fetch_and_reproject_dem, get_wgs84_utm_epsg, BBox};
use eframe::egui;
use geotiff_writer::write_hillshade_geotiff;
use landxml_writer::write_landxml_surface;
use serde::Deserialize;
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread;
use walkers::sources::OpenStreetMap;
use walkers::{lon_lat, HttpTiles, Map, MapMemory, Position};

const OCS_EXE: &str = r"C:\Program Files\Open CAD Studio\OpenCADStudio.exe";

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

struct MapterhornApp {
    tiles: HttpTiles,
    map_memory: MapMemory,
    map_center: Position,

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
    surf_name: String,

    export_landxml: bool,
    out_path: String,
    export_hillshade: bool,
    hillshade_path: String,

    is_exporting: bool,
    progress: f32,
    logs: Vec<String>,
    rx: Option<Receiver<WorkerMsg>>,
}

impl MapterhornApp {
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
        let default_out = desktop.join("Mapterhorn_Surface.xml").to_string_lossy().into_owned();
        let default_tif = desktop.join("Mapterhorn_Hillshade.tif").to_string_lossy().into_owned();

        let coverage_polys = Arc::new(Mutex::new(Vec::new()));
        let attr_catalog = Arc::new(Mutex::new(HashMap::new()));
        let (bg_tx, bg_rx) = mpsc::channel();

        let polys_bg = Arc::clone(&coverage_polys);
        let cat_bg = Arc::clone(&attr_catalog);
        let ctx_bg = cc.egui_ctx.clone();
        thread::spawn(move || {
            match fetch_attribution_catalog() {
                Ok(cat) => {
                    let count = cat.len();
                    if let Ok(mut guard) = cat_bg.lock() {
                        *guard = cat;
                    }
                    let _ = bg_tx.send(format!("Loaded {count} attribution sources."));
                }
                Err(e) => {
                    let _ = bg_tx.send(format!("Attribution load error: {e}"));
                }
            }
            match fetch_global_coverage_z4() {
                Ok(polys) => {
                    let count = polys.len();
                    if let Ok(mut guard) = polys_bg.lock() {
                        *guard = polys;
                    }
                    let _ = bg_tx.send(format!("Loaded {count} coverage polygons."));
                }
                Err(e) => {
                    let _ = bg_tx.send(format!("Coverage load error: {e}"));
                }
            }
            ctx_bg.request_repaint();
        });

        let mut app = Self {
            tiles: HttpTiles::new(OpenStreetMap, cc.egui_ctx.clone()),
            map_memory,
            map_center: lon_lat(173.9475, -35.2260),
            bbox: default_bbox,
            drag_start: None,
            show_coverage: true,
            source_filter: String::new(),
            coverage_polys,
            attr_catalog,
            bg_rx,
            search_query: String::new(),
            auto_utm: true,
            epsg_text: "32760".to_string(),
            zoom: 15,
            step: 2,
            surf_name: "Mapterhorn_EG".to_string(),
            export_landxml: true,
            out_path: default_out,
            export_hillshade: false,
            hillshade_path: default_tif,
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
            self.epsg_text = get_wgs84_utm_epsg(c_lon, c_lat).to_string();
        }
    }

    fn search_location(&mut self) {
        let query = self.search_query.trim().to_string();
        if query.is_empty() {
            return;
        }
        self.log(format!("Searching: {query}..."));

        let client = reqwest::blocking::Client::builder()
            .user_agent("Mapterhorn-LandXML-Rust/1.0")
            .build();

        if let Ok(client) = client {
            let search_url = concat!("https://", "nominatim.", "openstreetmap.org", "/search");
            let resp = client
                .get(search_url)
                .query(&[("q", query.as_str()), ("format", "json"), ("limit", "1")])
                .send();

            if let Ok(r) = resp {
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
        if !self.export_landxml && !self.export_hillshade {
            self.log("ERROR: Select at least one output format (LandXML or Hillshade GeoTIFF).");
            return;
        }

        let epsg: u32 = match self.epsg_text.trim().parse() {
            Ok(v) => v,
            Err(_) => {
                self.log("ERROR: Invalid EPSG code.");
                return;
            }
        };

        let do_xml = self.export_landxml;
        let xml_str = self.out_path.trim().to_string();
        let do_tif = self.export_hillshade;
        let tif_str = self.hillshade_path.trim().to_string();

        if do_xml && xml_str.is_empty() {
            self.log("ERROR: Choose an output LandXML file path.");
            return;
        }
        if do_tif && tif_str.is_empty() {
            self.log("ERROR: Choose an output Hillshade GeoTIFF path.");
            return;
        }

        let surf_name = if self.surf_name.trim().is_empty() {
            "Mapterhorn_EG".to_string()
        } else {
            self.surf_name.trim().to_string()
        };

        let bbox = self.bbox;
        let zoom = self.zoom;
        let step = self.step;
        let polys_arc = Arc::clone(&self.coverage_polys);
        let cat_arc = Arc::clone(&self.attr_catalog);

        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        self.is_exporting = true;
        self.progress = 0.0;

        thread::spawn(move || {
            let res = fetch_and_reproject_dem(
                bbox,
                zoom,
                step,
                epsg,

                |p| {
                    let _ = tx.send(WorkerMsg::Progress(p));
                    ctx.request_repaint();
                },

                |msg| {
                    let _ = tx.send(WorkerMsg::Log(msg.to_string()));
                    ctx.request_repaint();
                },
            )
            .and_then(|(grid, mosaic)| {
                let mut ref_path = PathBuf::new();

                if do_xml {
                    let pts = grid.rows * grid.cols;
                    let _ = tx.send(WorkerMsg::Log(format!("Writing LandXML TIN ({pts} pts)...")));
                    ctx.request_repaint();
                    let xml_path = PathBuf::from(&xml_str);
                    write_landxml_surface(&xml_path, &surf_name, epsg, &grid)?;
                    let _ = tx.send(WorkerMsg::Log(format!("Saved LandXML (EPSG:{epsg}): {xml_str}")));
                    ref_path = xml_path;
                }

                if do_tif {
                    let _ = tx.send(WorkerMsg::Log(format!(
                        "Generating Hillshade GeoTIFF ({}x{} px)...",
                        grid.cols, grid.rows
                    )));
                    ctx.request_repaint();
                    let tif_path = PathBuf::from(&tif_str);
                    write_hillshade_geotiff(&tif_path, bbox, epsg, grid.rows, grid.cols, &mosaic)?;
                    let _ = tx.send(WorkerMsg::Log(format!("Saved Hillshade GeoTIFF (EPSG:{epsg}): {tif_str}")));
                    if ref_path.as_os_str().is_empty() {
                        ref_path = tif_path;
                    }
                }

                let polys = polys_arc.lock().map(|g| g.clone()).unwrap_or_default();
                let catalog = cat_arc.lock().map(|g| g.clone()).unwrap_or_default();
                let matched = find_sources_for_bbox(&polys, bbox);
                let attr_path = write_attribution_txt(&ref_path, bbox, zoom, &matched, &catalog)?;

                let _ = tx.send(WorkerMsg::Log(format!("Saved Attribution: {attr_path}")));
                let _ = tx.send(WorkerMsg::Progress(1.0));
                Ok("All selected exports finished.".to_string())
            });

            let _ = tx.send(WorkerMsg::Finished(res));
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
                    WorkerMsg::Log(line) => self.logs.push(line),
                    WorkerMsg::Progress(p) => self.progress = p,
                    WorkerMsg::Finished(res) => {
                        done = true;
                        match res {
                            Ok(ok_msg) => self.logs.push(ok_msg),
                            Err(err_msg) => self.logs.push(format!("ERROR: {err_msg}")),
                        }
                    }
                }
            }
            if done {
                self.is_exporting = false;
                self.rx = None;
            }
        }

        egui::Panel::left("controls").exact_size(340.0).show(ui, |ui| {
            ui.heading("Map & Coverage Controls");
            ui.label("• Left-drag: Pan | Scroll: Zoom | Right-drag: Select");
            ui.checkbox(&mut self.show_coverage, "Show High-Res Coverage (zoom <= 11)");
            ui.horizontal(|ui| {
                ui.label("Source Filter (e.g. nz):");
                ui.add(egui::TextEdit::singleline(&mut self.source_filter).desired_width(90.0));
            });
            ui.monospace(format!(
                "W: {:.5}, S: {:.5}\nE: {:.5}, N: {:.5} (EPSG {})",
                self.bbox.min_lon, self.bbox.min_lat, self.bbox.max_lon, self.bbox.max_lat, self.epsg_text
            ));

            ui.separator();
            ui.heading("Coordinate & DEM Settings");
            if ui.checkbox(&mut self.auto_utm, "Auto WGS84 UTM EPSG").changed() {
                self.update_auto_epsg();
            }

            egui::Grid::new("settings_grid").num_columns(2).spacing([10.0, 5.0]).show(ui, |ui| {
                ui.label("Output EPSG Code:");
                ui.add_enabled(!self.auto_utm, egui::TextEdit::singleline(&mut self.epsg_text).desired_width(110.0));
                ui.end_row();
                ui.label("Max Zoom (auto-fallback):");
                ui.add(egui::DragValue::new(&mut self.zoom).range(10..=18));
                ui.end_row();
                ui.label("Grid Step (px):");
                ui.add(egui::DragValue::new(&mut self.step).range(1..=16));
                ui.end_row();
                ui.label("Surface Name:");
                ui.add(egui::TextEdit::singleline(&mut self.surf_name).desired_width(110.0));
                ui.end_row();
            });

            ui.separator();
            ui.checkbox(&mut self.export_landxml, egui::RichText::new("Output LandXML File").strong());
            ui.add_enabled(self.export_landxml, egui::TextEdit::singleline(&mut self.out_path).desired_width(f32::INFINITY));
            if ui.add_enabled(self.export_landxml, egui::Button::new("Browse LandXML...")).clicked() {
                if let Some(path) = rfd::FileDialog::new().add_filter("LandXML Files", &["xml"]).set_file_name("Mapterhorn_Surface.xml").save_file() {
                    self.out_path = path.to_string_lossy().into_owned();
                }
            }

            ui.add_space(4.0);
            ui.checkbox(&mut self.export_hillshade, egui::RichText::new("Output Hillshade GeoTIFF").strong());
            ui.add_enabled(self.export_hillshade, egui::TextEdit::singleline(&mut self.hillshade_path).desired_width(f32::INFINITY));
            if ui.add_enabled(self.export_hillshade, egui::Button::new("Browse GeoTIFF...")).clicked() {
                if let Some(path) = rfd::FileDialog::new().add_filter("GeoTIFF Files", &["tif", "tiff"]).set_file_name("Mapterhorn_Hillshade.tif").save_file() {
                    self.hillshade_path = path.to_string_lossy().into_owned();
                }
            }

            ui.add_space(6.0);
            if ui.add_enabled(!self.is_exporting, egui::Button::new("Fetch DEM & Export Selected").min_size(egui::vec2(f32::INFINITY, 28.0))).clicked() {
                self.start_export(ui.ctx().clone());
            }
            if ui.add(egui::Button::new("Open File in Open CAD Studio").min_size(egui::vec2(f32::INFINITY, 26.0))).clicked() {
                self.launch_ocs();
            }

            ui.add_space(4.0);
            ui.add(egui::ProgressBar::new(self.progress).show_percentage());
            egui::ScrollArea::vertical().stick_to_bottom(true).show(ui, |ui| {
                for line in &self.logs {
                    ui.add(egui::Label::new(egui::RichText::new(line).monospace()).wrap());
                }
            });
        });

        egui::CentralPanel::default().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label("Search Location:");
                let resp = ui.add(egui::TextEdit::singleline(&mut self.search_query).desired_width(ui.available_width() - 50.0));
                if (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) || ui.button("Go").clicked() {
                    self.search_location();
                }
            });
            ui.separator();

            let mut bbox_changed = false;
            let drag_start = &mut self.drag_start;
            let bbox = &mut self.bbox;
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
                            let pts: Vec<egui::Pos2> = poly.ring.iter().map(|&(lon, lat)| projector.project(lon_lat(lon, lat)).to_pos2()).collect();
                            if pts.len() >= 3 {
                                ui.painter().add(egui::Shape::closed_line(pts, stroke));
                            }
                        }
                    }
                }

                let shift_held = ui.input(|i| i.modifiers.shift);
                let secondary_down = ui.input(|i| i.pointer.secondary_down());
                let primary_down = ui.input(|i| i.pointer.primary_down());

                if let Some(pointer_pos) = response.hover_pos() {
                    if (secondary_down || (shift_held && primary_down)) && drag_start.is_none() {
                        *drag_start = Some(projector.unproject(pointer_pos.to_vec2()));
                    } else if secondary_down || (shift_held && primary_down) {
                        if let Some(start) = *drag_start {
                            let curr = projector.unproject(pointer_pos.to_vec2());
                            *bbox = BBox { min_lon: start.x().min(curr.x()), min_lat: start.y().min(curr.y()), max_lon: start.x().max(curr.x()), max_lat: start.y().max(curr.y()) };
                            bbox_changed = true;
                        }
                    } else {
                        *drag_start = None;
                    }
                } else if !secondary_down && !primary_down {
                    *drag_start = None;
                }

                let tl = projector.project(lon_lat(bbox.min_lon, bbox.max_lat));
                let br = projector.project(lon_lat(bbox.max_lon, bbox.min_lat));
                let rect = egui::Rect::from_two_pos(tl.to_pos2(), br.to_pos2());
                ui.painter().rect(rect, 0.0, egui::Color32::from_rgba_unmultiplied(230, 57, 70, 25), egui::Stroke::new(2.0, egui::Color32::from_rgb(230, 57, 70)), egui::StrokeKind::Middle);
            });

            if bbox_changed {
                self.update_auto_epsg();
            }
        });
    }
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title("Mapterhorn OSM -> LandXML & Hillshade").with_inner_size([1080.0, 740.0]),
        ..Default::default()
    };
    eframe::run_native("Mapterhorn OSM -> LandXML", options, Box::new(|cc| Ok(Box::new(MapterhornApp::new(cc)))))
}
