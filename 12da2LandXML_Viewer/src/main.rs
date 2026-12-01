mod app;
mod gpu;
mod landxml;
mod profile;
mod export;
mod parser_12da;

use app::LandXmlViewerApp;
use eframe::egui;
use landxml::{build_sample_landxml, parse_landxml_bundle};

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        depth_buffer: 24,
        viewport: egui::ViewportBuilder::default().with_inner_size([1360.0, 860.0]),
        ..Default::default()
    };

    let sample_xml = build_sample_landxml();
    let bundle = parse_landxml_bundle(&sample_xml).expect("Failed to parse sample LandXML");

    eframe::run_native(
        "12da LandXML TIN Viewer",
        options,
        Box::new(|cc| Ok(Box::new(LandXmlViewerApp::new(cc, bundle)))),
    )
}