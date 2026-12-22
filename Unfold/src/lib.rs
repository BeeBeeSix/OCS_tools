//! UNF_UNFOLD: unfold the selected 3DSOLIDs into a paper-model pattern.
pub mod settings;
pub mod unfold;

use document::entities::{LwPolyline, LwVertex, Line, Solid3D, Text, TextHorizontalAlignment, TextVerticalAlignment};
use document::types::{Color, Vector2, Vector3};
use document::EntityType;
use ocs_plugin_api::host::{BuiltinPlugin, HostApi, LayerConfig, TableOperation};
use ocs_plugin_api::manifest::{ApiVersion, PluginManifest};
use ocs_plugin_api::ribbon::{CadModule, IconKind, ModuleEvent, RibbonGroup, RibbonItem, ToolDef};
use settings::{SettingsCommand, Store, KINDS, LINETYPES};
use unfold::{Settings, P3};

static MANIFEST: PluginManifest = PluginManifest {
    id: "my.unfold",
    name: "Paper Model Unfolder",
    version: "0.3.0",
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
        }), RibbonItem::LargeTool(ToolDef {
            id: "UNF_SETTINGS", label: "Settings", icon: IconKind::Glyph("⚙"),
            event: ModuleEvent::Command("UNF_SETTINGS".to_string()),
        })] }])
    }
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

/// Create or update the dashed linetypes in use; returns the linetype name per kind.
fn linetypes(host: &mut dyn HostApi, store: &Store) -> [String; 4] {
    let d = store.num("dash", 0.1, 1000.0);
    KINDS.map(|(id, ..)| {
        let which = store.index(&format!("{id}_lt"), LINETYPES.len());
        let (name, pattern) = match which {
            1 => ("UNFOLD-DASHED", vec![d, -d * 0.5]),
            2 => ("UNFOLD-DASHDOT", vec![d, -d * 0.4, 0.0, -d * 0.4]),
            3 => ("UNFOLD-DOTTED", vec![0.0, -d * 0.4]),
            _ => return "Continuous".to_string(),
        };
        let description = format!("Unfold {}", LINETYPES[which]);
        let op = if host.document().line_types.contains(name) {
            TableOperation::LinetypeModify { name: name.into(), description: Some(description), pattern: Some(pattern) }
        } else {
            TableOperation::LinetypeCreate { name: name.into(), description, pattern }
        };
        match host.table_operation(op) {
            Ok(_) => name.to_string(),
            Err(e) => { host.push_error(&format!("UNFOLD: linetype {name}: {e}")); "Continuous".to_string() }
        }
    })
}

/// Group one pattern under the next free name: UNFOLD_1, UNFOLD_2, ...
fn group(host: &mut dyn HostApi, mut members: Vec<document::Handle>, number: &mut u32) -> Result<String, String> {
    members.retain(|h| !h.is_null()); // entities the host refused
    let mut last = String::from("no free group name");
    for _ in 0..1000 {
        let name = format!("UNFOLD_{number}");
        *number += 1;
        match host.table_operation(TableOperation::GroupCreate { name: name.clone(), members: members.clone() }) {
            Ok(_) => return Ok(name),
            Err(e) => last = e, // usually the name is taken by an earlier run
        }
    }
    Err(last)
}

fn run(host: &mut dyn HostApi, angle_override: Option<f64>) {
    let store = Store::load();
    let cfg = Settings { tab_width: store.num("tab_width", 0.5, 1000.0), flat_deg: store.num("flat_angle", 0.0, 10.0), tabs: store.flag("tabs"), labels: store.flag("labels") };
    let scale = store.num("scale", 0.0001, 10000.0);
    let angle_deg = angle_override.unwrap_or_else(|| store.num("angle", 1.0, 45.0));
    let selected = host.selection();
    let solids: Vec<Solid3D> = host.document().entities().filter_map(|e| match e {
        EntityType::Solid3D(s) if selected.contains(&s.common.handle) => Some(s.clone()),
        _ => None,
    }).collect();
    if solids.is_empty() {
        host.push_error("UNFOLD: select one or more 3D solids first.");
        return;
    }
    let mut patterns = Vec::new();
    for solid in &solids {
        match solid_mesh(solid, angle_deg.to_radians()) {
            Ok((mut verts, tris)) => {
                for p in &mut verts { *p = p.map(|c| c * scale); }
                patterns.push(unfold::unfold(&verts, &tris, &cfg));
            }
            Err(why) => host.push_error(&format!("UNFOLD: {why}.")),
        }
    }
    if patterns.is_empty() { return; }

    host.begin_undo_group("Unfold Paper Model");
    let types = linetypes(host, &store);
    let layers = KINDS.map(|(id, ..)| store.layer(id));
    for (i, (id, ..)) in KINDS.iter().enumerate() {
        // a layer already in the drawing keeps its own colour
        if !host.document().layers.contains(&layers[i]) {
            let color = Color::from_index(store.index(&format!("{id}_color"), 7) as i16 + 1);
            host.add_layer(LayerConfig { name: layers[i].clone(), color: Some(color), linetype: None, lineweight: None, off: None, frozen: None, locked: None, plottable: None, transparency: None, description: None });
        }
    }
    let mut top = 0.0; // each solid gets its own row
    let mut number = 1;
    for p in &patterns {
        let mut out = Vec::new();
        let height = p.cuts.iter().flatten().fold(0.0f64, |m, q| m.max(q[1]));
        let low = p.cuts.iter().flatten().fold(0.0f64, |m, q| m.min(q[1]));
        let dy = top - low;
        let up = |q: [f64; 2]| [q[0], q[1] + dy];
        for ring in &p.cuts {
            let mut pl = LwPolyline::new();
            pl.vertices = ring.iter().map(|&q| { let q = up(q); LwVertex::new(Vector2::new(q[0], q[1])) }).collect();
            pl.is_closed = true;
            pl.common.layer = layers[0].clone();
            pl.common.linetype = types[0].clone();
            out.push(EntityType::LwPolyline(pl));
        }
        for f in &p.folds {
            let k = if f.mountain { 1 } else { 2 };
            let (a, b) = (up(f.a), up(f.b));
            let mut l = Line::from_points(Vector3::new(a[0], a[1], 0.0), Vector3::new(b[0], b[1], 0.0));
            l.common.layer = layers[k].clone();
            l.common.linetype = types[k].clone();
            out.push(EntityType::Line(l));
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
            t.common.layer = layers[3].clone();
            t.common.linetype = types[3].clone();
            out.push(EntityType::Text(t));
        }
        host.push_info(&format!("UNFOLD: {} faces, {} piece(s).", p.faces, p.islands));
        if p.open_edges > 0 { host.push_info(&format!("UNFOLD: warning, {} open edge(s).", p.open_edges)); }
        if p.missing_tabs > 0 { host.push_info(&format!("UNFOLD: {} edge(s) had no room for a tab.", p.missing_tabs)); }
        top += height - low + (cfg.tab_width * 3.0).max(10.0);
        let handles = host.add_entities(out);
        match group(host, handles, &mut number) {
            Ok(name) => host.push_info(&format!("UNFOLD: grouped as {name}.")),
            Err(e) => host.push_error(&format!("UNFOLD: pattern drawn but not grouped: {e}")),
        }
    }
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
        let Some(name) = words.next() else { return false };
        if name.eq_ignore_ascii_case("UNF_SETTINGS") {
            host.start_interactive(Box::new(SettingsCommand));
        } else if name.eq_ignore_ascii_case("UNF_UNFOLD") {
            // optional argument: tessellation angle for this run only
            run(host, words.next().and_then(|w| w.parse::<f64>().ok()).filter(|a| (1.0..=45.0).contains(a)));
        } else {
            return false;
        }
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
