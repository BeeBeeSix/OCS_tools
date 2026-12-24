use crate::attribution::{write_attribution_txt, SourceMeta};
use crate::coverage::{find_sources_for_bbox, CoveragePolygon};
use crate::dem_engine::{
    build_valid_terrain_mask, fetch_and_reproject_dem, split_bbox_into_tiles, BBox,
};
use crate::dxf_contours::write_contours_dxf;
use crate::geotiff_writer::{write_color_relief_geotiff, write_hillshade_geotiff};
use crate::landxml_writer::write_landxml_surface;
use crate::ortho_tiles::{export_custom_ortho_geotiff, split_ortho_tiles};
use eframe::egui;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread;

pub enum WorkerMsg {
    Log(String),
    Progress(f32),
    Finished(Result<String, String>),
}

pub struct ExportParams {
    pub bbox: BBox,
    pub epsg: u32,
    pub zoom: u32,
    pub step: usize,
    pub min_rl: f32,
    pub mask_water: bool,
    pub surf_name: String,
    pub do_xml: bool,
    pub xml_str: String,
    pub do_tif: bool,
    pub tif_str: String,
    pub do_col: bool,
    pub col_str: String,
    pub do_dxf: bool,
    pub dxf_int: f32,
    pub dxf_str: String,
    pub do_ort: bool,
    pub ort_url: String,
    pub ort_px: f64,
    pub ort_str: String,
}

pub fn append_suffix(path_str: &str, suffix: &str) -> PathBuf {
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

pub fn spawn_export_worker(
    params: ExportParams,
    polys_arc: Arc<Mutex<Vec<CoveragePolygon>>>,
    cat_arc: Arc<Mutex<HashMap<String, SourceMeta>>>,
    ctx: egui::Context,
) -> Receiver<WorkerMsg> {
    let (tx, rx) = mpsc::channel();
    let need_dem = params.do_xml || params.do_tif || params.do_col || params.do_dxf;

    thread::spawn(move || {
        let mut ref_path = PathBuf::new();

        if need_dem {
            let (jobs, _, _) = split_bbox_into_tiles(params.bbox, params.zoom, params.step);
            let total_jobs = jobs.len();
            for (idx, job) in jobs.iter().enumerate() {
                let lbl = if job.suffix.is_empty() {
                    "DEM 1/1".into()
                } else {
                    format!("DEM {}/{} ({})", idx + 1, total_jobs, job.suffix.trim_start_matches('_'))
                };
                let _ = tx.send(WorkerMsg::Log(format!("Processing {lbl}...")));
                ctx.request_repaint();

                let (base, span) = ((idx as f32) / (total_jobs as f32) * 0.7, 0.7 / (total_jobs as f32));
                let res = fetch_and_reproject_dem(
                    job.bbox, params.zoom, params.step, params.epsg,

                    |p| { let _ = tx.send(WorkerMsg::Progress(base + p * span)); ctx.request_repaint(); },
                    |m| { let _ = tx.send(WorkerMsg::Log(format!("  [{lbl}] {m}"))); ctx.request_repaint(); },
                )
                .and_then(|(grid, mosaic)| {
                    let valid_mask = build_valid_terrain_mask(&grid.elevations, grid.rows, grid.cols, params.min_rl, params.mask_water);
                    if params.do_xml {
                        let p = append_suffix(&params.xml_str, &job.suffix);
                        if write_landxml_surface(&p, &format!("{}{}", params.surf_name, job.suffix), params.epsg, &grid, &valid_mask)? {
                            let _ = tx.send(WorkerMsg::Log(format!("Saved LandXML: {}", p.display())));
                        }
                        if ref_path.as_os_str().is_empty() { ref_path = PathBuf::from(&params.xml_str); }
                    }
                    if params.do_tif {
                        let p = append_suffix(&params.tif_str, &job.suffix);
                        write_hillshade_geotiff(&p, job.bbox, params.epsg, grid.rows, grid.cols, &mosaic, params.min_rl, params.mask_water)?;
                        let _ = tx.send(WorkerMsg::Log(format!("Saved Hillshade: {}", p.display())));
                        if ref_path.as_os_str().is_empty() { ref_path = PathBuf::from(&params.tif_str); }
                    }
                    if params.do_col {
                        let p = append_suffix(&params.col_str, &job.suffix);
                        write_color_relief_geotiff(&p, job.bbox, params.epsg, grid.rows, grid.cols, &mosaic, params.min_rl, params.mask_water)?;
                        let _ = tx.send(WorkerMsg::Log(format!("Saved Color-Relief: {}", p.display())));
                        if ref_path.as_os_str().is_empty() { ref_path = PathBuf::from(&params.col_str); }
                    }
                    if params.do_dxf {
                        let p = append_suffix(&params.dxf_str, &job.suffix);
                        let segs = write_contours_dxf(&p, &grid, &valid_mask, params.dxf_int, 5)?;
                        let _ = tx.send(WorkerMsg::Log(format!("Saved Contours ({segs} segs): {}", p.display())));
                        if ref_path.as_os_str().is_empty() { ref_path = PathBuf::from(&params.dxf_str); }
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
            let matched = find_sources_for_bbox(&polys, params.bbox);
            if let Ok(attr_path) = write_attribution_txt(&ref_path, params.bbox, params.zoom, &matched, &catalog) {
                let _ = tx.send(WorkerMsg::Log(format!("Saved Attribution: {attr_path}")));
            }
        }

        if params.do_ort {
            let (ort_jobs, ort_z, _) = split_ortho_tiles(params.bbox, params.ort_px);
            let total_ort = ort_jobs.len();
            for (idx, job) in ort_jobs.iter().enumerate() {
                let lbl = if job.suffix.is_empty() { "Ortho 1/1".into() } else { format!("Ortho {}/{} ({})", idx + 1, total_ort, job.suffix.trim_start_matches('_')) };
                let _ = tx.send(WorkerMsg::Log(format!("Downloading {lbl} at z{ort_z} ({:.2}m/px)...", params.ort_px)));
                ctx.request_repaint();
                let p = append_suffix(&params.ort_str, &job.suffix);
                let (base, span) = (0.7 + (idx as f32) / (total_ort as f32) * 0.3, 0.3 / (total_ort as f32));
                match export_custom_ortho_geotiff(&p, &params.ort_url, job.bbox, params.epsg, params.ort_px, |prog| {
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

    rx
}
