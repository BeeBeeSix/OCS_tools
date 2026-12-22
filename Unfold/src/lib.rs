//! UNF_UNFOLD: unfold the selected 3DSOLIDs into a paper-model pattern.
pub mod unfold;

use document::entities::{LwPolyline, LwVertex, Line, Solid3D, Text, TextHorizontalAlignment, TextVerticalAlignment};
use document::types::{Color, Vector2, Vector3};
use document::xdata::XDataValue;
use document::EntityType;
use ocs_plugin_api::host::{BuiltinPlugin, HostApi, LayerConfig};
use ocs_plugin_api::manifest::{ApiVersion, PluginManifest};
use ocs_plugin_api::ribbon::{CadModule, IconKind, ModuleEvent, RibbonGroup, RibbonItem, ToolDef};
use unfold::{Settings, P3};

static MANIFEST: PluginManifest = PluginManifest {
    id: "my.unfold",
    name: "Paper Model Unfolder",
    version: "0.1.0",
    description: "Unfold 3D solids into cut and fold patterns.",
    api_version: ApiVersion::CURRENT,
    ribbon_order: 60,
    xdata_apps: &[],
    command_prefixes: &["UNF_"],
};

struct Module;
impl CadModule for Module {
    fn id(&self) -> &'static str { "unfold" }
    fn title(&self) -> &'static str { "Unfold" }
    fn ribbon_groups(&self) -> &[RibbonGroup] {
        static GROUPS: std::sync::OnceLock<Vec<RibbonGroup>> = std::sync::OnceLock::new();
        GROUPS.get_or_init(|| vec![RibbonGroup { title: "Paper model", tools: vec![RibbonItem::LargeTool(ToolDef {
            id: "UNF_UNFOLD", label: "Unfold", icon: IconKind::Glyph("◫"),
            event: ModuleEvent::Command("UNF_UNFOLD".to_string()),
        })] }])
    }
}

/// Settings saved by the UNFOLDDLG LISP dialog, or defaults.
fn settings(host: &dyn HostApi) -> (Settings, f64) {
    let mut cfg = Settings { tab_width: 5.0, flat_deg: 1.0, tabs: true, labels: true };
    let mut scale = 1.0;
    let point = host.document().entities().find_map(|e| match e {
        EntityType::Point(p) if p.common.layer == "OCS-PY-CFG-UNFOLD" => Some(p.common.handle),
        _ => None,
    });
    let Some(record) = point.and_then(|h| host.read_record(h, "OCS_PY_CFG")) else { return (cfg, scale) };
    for value in &record.values {
        let XDataValue::String(text) = value else { continue };
        let Some((k, v)) = text.split_once('=') else { continue };
        let num = v.trim().parse::<f64>().ok().filter(|n| n.is_finite());
        match (k, num) {
            ("scale", Some(n)) if n > 0.0 => scale = n,
            ("tab_width", Some(n)) => cfg.tab_width = n,
            ("flat_angle", Some(n)) => cfg.flat_deg = n,
            ("tabs", _) => cfg.tabs = v.trim() == "1",
            ("labels", _) => cfg.labels = v.trim() == "1",
            _ => {}
        }
    }
    (cfg, scale)
}

/// Triangles of a solid's faces from its ACIS data. `angle` is the most a facet turns, radians.
pub fn solid_mesh(solid: &Solid3D, angle: f64) -> Result<(Vec<P3>, Vec<Vec<usize>>), String> {
    let acis = &solid.acis_data;
    let sat = acis.parse()
        .or_else(|| (acis.is_binary && !acis.sab_data.is_empty()).then(|| document::SabReader::read(&acis.sab_data).ok()).flatten())
        .ok_or("cannot read the solid's ACIS data")?;
    let (bodies, loss) = ocs_solid::lift(&sat);
    if !loss.is_empty() || bodies.is_empty() {
        return Err("part of this solid could not be read".into());
    }
    let (mut verts, mut tris) = (Vec::new(), Vec::new());
    for body in bodies {
        mesh_brep(&body.brep, angle, &mut verts, &mut tris)?;
    }
    Ok((verts, tris))
}

fn mesh_brep(brep: &ocs_solid::model::Brep, angle: f64, verts: &mut Vec<P3>, tris: &mut Vec<Vec<usize>>) -> Result<(), String> {
    let size = ocs_solid::model::size(brep);
    let display = ocs_solid::display::Display {
        angle,
        chord: Some(size), // let the angle alone set the facet count
        isolines: [0; 2],
        planar_isolines: false,
        solid_isolines: false,
    };
    let mesh = ocs_solid::display::mesh(brep, &display, size).map_err(|_| "the kernel could not mesh this solid")?;
    if !mesh.missing_faces.is_empty() {
        return Err(format!("{} face(s) could not be meshed", mesh.missing_faces.len()));
    }
    let base = verts.len();
    verts.extend_from_slice(&mesh.positions);
    tris.extend(mesh.triangles.iter().map(|t| t.iter().map(|i| i + base).collect()));
    Ok(())
}

fn line(a: [f64; 2], b: [f64; 2], layer: &str) -> EntityType {
    let mut l = Line::from_points(Vector3::new(a[0], a[1], 0.0), Vector3::new(b[0], b[1], 0.0));
    l.common.layer = layer.into();
    EntityType::Line(l)
}

fn run(host: &mut dyn HostApi, angle_deg: f64) {
    let (cfg, scale) = settings(host);
    let selected = host.selection();
    let solids: Vec<Solid3D> = host.document().entities().filter_map(|e| match e {
        EntityType::Solid3D(s) if selected.contains(&s.common.handle) => Some(s.clone()),
        _ => None,
    }).collect();
    if solids.is_empty() {
        host.push_error("UNFOLD: select one or more 3D solids first.");
        return;
    }
    let mut out = Vec::new();
    let mut top = 0.0; // each solid gets its own row
    for solid in &solids {
        let (mut verts, tris) = match solid_mesh(solid, angle_deg.to_radians()) {
            Ok(mesh) => mesh,
            Err(why) => { host.push_error(&format!("UNFOLD: {why}.")); continue; }
        };
        for p in &mut verts { *p = p.map(|c| c * scale); }
        let p = unfold::unfold(&verts, &tris, &cfg);
        let height = p.cuts.iter().flatten().fold(0.0f64, |m, q| m.max(q[1]));
        let low = p.cuts.iter().flatten().fold(0.0f64, |m, q| m.min(q[1]));
        let dy = top - low;
        let up = |q: [f64; 2]| [q[0], q[1] + dy];
        for ring in &p.cuts {
            let mut pl = LwPolyline::new();
            pl.vertices = ring.iter().map(|&q| { let q = up(q); LwVertex::new(Vector2::new(q[0], q[1])) }).collect();
            pl.is_closed = true;
            pl.common.layer = "PAPER-CUT".into();
            out.push(EntityType::LwPolyline(pl));
        }
        for f in &p.folds {
            out.push(line(up(f.a), up(f.b), if f.mountain { "PAPER-FOLD-MTN" } else { "PAPER-FOLD-VAL" }));
        }
        for l in &p.labels {
            let q = up(l.at);
            let at = Vector3::new(q[0], q[1], 0.0);
            let mut t = Text::with_value(l.number.to_string(), at);
            t.height = l.height;
            t.rotation = l.angle;
            t.alignment_point = Some(at);
            t.horizontal_alignment = TextHorizontalAlignment::Center;
            t.vertical_alignment = TextVerticalAlignment::Middle;
            t.common.layer = "PAPER-LABELS".into();
            out.push(EntityType::Text(t));
        }
        host.push_info(&format!("UNFOLD: {} faces, {} piece(s).", p.faces, p.islands));
        if p.open_edges > 0 { host.push_info(&format!("UNFOLD: warning, {} open edge(s).", p.open_edges)); }
        if p.missing_tabs > 0 { host.push_info(&format!("UNFOLD: {} edge(s) had no room for a tab.", p.missing_tabs)); }
        top += height - low + (cfg.tab_width * 3.0).max(10.0);
    }
    if out.is_empty() { return; }
    host.begin_undo_group("Unfold Paper Model");
    for (name, color) in [("PAPER-CUT", 7), ("PAPER-FOLD-MTN", 1), ("PAPER-FOLD-VAL", 4), ("PAPER-LABELS", 3)] {
        host.add_layer(LayerConfig { name: name.into(), color: Some(Color::from_index(color)), linetype: None, lineweight: None, off: None, frozen: None, locked: None, plottable: None, transparency: None, description: None });
    }
    host.add_entities(out);
    host.end_undo_group();
    host.bump_geometry();
    host.set_dirty();
}

struct Unfolder;
impl BuiltinPlugin for Unfolder {
    fn manifest(&self) -> &'static PluginManifest { &MANIFEST }
    fn ribbon(&self) -> Box<dyn CadModule> { Box::new(Module) }
    fn dispatch(&self, host: &mut dyn HostApi, cmd: &str) -> bool {
        let mut words = cmd.split_whitespace();
        if !words.next().is_some_and(|w| w.eq_ignore_ascii_case("UNF_UNFOLD")) { return false; }
        // optional argument: facet angle in degrees (10 gives a 36-sided cylinder)
        let angle = words.next().and_then(|w| w.parse::<f64>().ok()).filter(|a| (1.0..=45.0).contains(a)).unwrap_or(10.0);
        run(host, angle);
        true
    }
}

ocs_plugin_api::export_plugin!(Unfolder);

#[cfg(test)]
mod tests {
    use super::*;

    fn check(brep: ocs_solid::model::Brep, name: &str) {
        let (mut v, mut t) = (Vec::new(), Vec::new());
        mesh_brep(&brep, 10f64.to_radians(), &mut v, &mut t).unwrap();
        let start = std::time::Instant::now();
        let p = unfold::unfold(&v, &t, &Settings { tab_width: 5.0, flat_deg: 1.0, tabs: true, labels: true });
        println!("{name}: {} tris, {} faces, {} pieces, {} cuts, {} folds, {} labels, open {}, no-tab {}, {:?}",
            t.len(), p.faces, p.islands, p.cuts.len(), p.folds.len(), p.labels.len(), p.open_edges, p.missing_tabs, start.elapsed());
        assert_eq!(p.open_edges, 0);
        assert!(!p.cuts.is_empty() && p.islands <= 2);
    }

    #[test]
    fn solids() {
        use ocs_solid::model::*;
        check(make_box([0.0; 3], [40.0, 30.0, 20.0]).unwrap(), "box");
        check(make_cylinder([0.0; 3], 10.0, 30.0).unwrap(), "cylinder");
        check(make_cylinder([0.0; 3], 200.0, 20.0).unwrap(), "wide cylinder");
        check(make_cone([0.0; 3], 20.0, 10.0, 30.0).unwrap(), "frustum");
        check(make_cone([0.0; 3], 20.0, 0.0, 30.0).unwrap(), "cone");
    }
}
