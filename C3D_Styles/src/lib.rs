use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use ocs_plugin_api::dialog::{DialogControl, DialogValue, PanelDef, TableColumnKind};
use ocs_plugin_api::export_plugin;
use ocs_plugin_api::host::document::objects::ObjectType;
use ocs_plugin_api::host::document::{EntityType, Handle};
use ocs_plugin_api::host::{BuiltinPlugin, HostApi, HostNotification, TableOperation};
use ocs_plugin_api::manifest::{ApiVersion, PluginManifest};
use ocs_plugin_api::ribbon::{CadModule, IconKind, ModuleEvent, RibbonGroup, RibbonItem, ToolDef};

pub static MANIFEST: PluginManifest = PluginManifest {
    id: "beebeesix.civil3d.surface_styles",
    name: "Civil 3D Style Browser & Applier",
    version: env!("CARGO_PKG_VERSION"),
    description: "Dockable palette listing Civil 3D styles, applying surface styles, and editing contour intervals & plan display",
    api_version: ApiVersion::CURRENT,
    ribbon_order: 160,
    xdata_apps: &[],
    command_prefixes: &[
        "CIVILSTYLES",
        "LISTSURFSTYLES",
        "LSS",
        "APPLY_SURFACE_STYLE",
        "REFRESH_STYLES",
        "SET_CONTOUR_INTERVALS",
        "SET_SURFACE_COMPONENTS",
    ],
};

const PANEL_ID: &str = "beebeesix_civil3d_styles_panel";
const TABLE_ID: &str = "styles_table";
const FILTER_ID: &str = "category_filter";
const MINOR_ID: &str = "minor_interval";
const MAJOR_ID: &str = "major_interval";
const NAME_ID: &str = "new_style_name";

const PLAN_COMPONENTS: [(u16, &str, &str); 12] = [
    (0, "comp_0", "Points"),
    (1, "comp_1", "Triangles"),
    (2, "comp_2", "Border"),
    (3, "comp_3", "Major Contours"),
    (4, "comp_4", "Minor Contours"),
    (5, "comp_5", "User Contours"),
    (6, "comp_6", "Gridded"),
    (7, "comp_7", "Directions"),
    (8, "comp_8", "Elevations"),
    (9, "comp_9", "Slopes"),
    (10, "comp_10", "Slope Arrows"),
    (11, "comp_11", "Watersheds"),
];

#[derive(Clone, Debug)]
struct CivilStyleEntry {
    handle: u64,
    category: String,
    dxf_name: String,
    name: String,
    details: String,
    intervals: Option<(f64, f64)>,
    plan_shown: [bool; 12],
}

struct PluginState {
    all_styles: Vec<CivilStyleEntry>,
    visible_styles: Vec<CivilStyleEntry>,
    selected_row: Option<usize>,
    active_filter: String,
    minor_val: f64,
    major_val: f64,
    comp_shown: [bool; 12],
    new_name: String,
}

impl Default for PluginState {
    fn default() -> Self {
        Self {
            all_styles: Vec::new(),
            visible_styles: Vec::new(),
            selected_row: None,
            active_filter: "All Styles".to_string(),
            minor_val: 0.5,
            major_val: 2.5,
            comp_shown: [
                false, false, true, true, true, false, false, false, false, false, false, false,
            ],
            new_name: String::new(),
        }
    }
}

static STATE: OnceLock<Mutex<PluginState>> = OnceLock::new();

fn state() -> &'static Mutex<PluginState> {
    STATE.get_or_init(|| Mutex::new(PluginState::default()))
}

pub struct CivilStylesPlugin;

pub struct CivilStylesRibbonModule;

impl CadModule for CivilStylesRibbonModule {
    fn id(&self) -> &'static str {
        MANIFEST.id
    }

    fn title(&self) -> &'static str {
        "Civil Styles"
    }

    fn ribbon_groups(&self) -> &[RibbonGroup] {
        static GROUPS: OnceLock<Vec<RibbonGroup>> = OnceLock::new();
        GROUPS.get_or_init(|| {
            vec![
                RibbonGroup {
                    title: "Style Palette",
                    tools: vec![RibbonItem::LargeTool(ToolDef {
                        id: "CIVILSTYLES",
                        label: "Civil 3D\nStyles Panel",
                        icon: IconKind::Glyph("ST"),
                        event: ModuleEvent::Command("CIVILSTYLES".to_string()),
                    })],
                },
                RibbonGroup {
                    title: "Quick Command",
                    tools: vec![RibbonItem::LargeTool(ToolDef {
                        id: "LISTSURFSTYLES",
                        label: "Print All\nStyles",
                        icon: IconKind::Glyph("S"),
                        event: ModuleEvent::Command("LISTSURFSTYLES".to_string()),
                    })],
                },
            ]
        })
    }
}
fn classify_civil_style(dxf_name: &str) -> Option<&'static str> {
    match dxf_name {
        "AECC_SURFACE_STYLE" => Some("Surface Style"),
        "AECC_ALIGNMENT_STYLE" => Some("Alignment Style"),
        "AECC_PROFILE_STYLE" => Some("Profile Style"),
        "AECC_PROFILE_VIEW_STYLE" => Some("Profile View Style"),
        "AECC_SECTION_VIEW_STYLE" => Some("Section View Style"),
        "AECC_SAMPLE_LINE_STYLE" => Some("Sample Line Style"),
        "AECC_PIPE_STYLE" => Some("Pipe Style"),
        "AECC_STRUCTURE_STYLE" | "AECC_STUCTURE_STYLE" => Some("Structure Style"),
        "AECC_POINT_STYLE" => Some("Point Style"),
        "AECC_PARCEL_STYLE" => Some("Parcel Style"),
        "AECC_CORRIDOR_STYLE" => Some("Corridor Style"),
        "AECC_ASSEMBLY_STYLE" => Some("Assembly Style"),
        "AECC_SUBASSEMBLY_STYLE" => Some("Subassembly Style"),
        "AECC_FEATURE_LINE_STYLE" => Some("Feature Line Style"),
        "AECC_GRADING_STYLE" => Some("Grading Style"),
        "AECC_SLOPE_PATTERN_STYLE" => Some("Slope Pattern Style"),
        "AECC_VIEW_FRAME_STYLE" => Some("View Frame Style"),
        "AECC_MATCH_LINE_STYLE" => Some("Match Line Style"),
        "AECC_MASS_HAUL_LINE_STYLE" => Some("Mass Haul Line Style"),
        "AECC_MASS_HAUL_VIEW_STYLE" => Some("Mass Haul View Style"),
        "AECC_CANT_VIEW_STYLE" => Some("Cant View Style"),
        "AECC_SUPERELEVATION_VIEW_STYLE" => Some("Superelevation View Style"),
        "AECC_INTERSECTION_STYLE" => Some("Intersection Style"),
        "AECC_TABLE_STYLE" => Some("Table Style"),
        _ if dxf_name.starts_with("AECC_") && dxf_name.ends_with("_STYLE") => {
            Some("Label / Other Style")
        }
        _ => None,
    }
}

fn collect_all_civil_styles(host: &dyn HostApi) -> Vec<CivilStyleEntry> {
    let doc = host.document();
    let mut entries = Vec::new();

    for (handle, obj) in &doc.objects {
        if let ObjectType::Arch(arch) = obj {
            let Some(category) = classify_civil_style(&arch.dxf_name) else {
                continue;
            };
            let decoded = arch.decode();
            let raw_name = decoded
                .strings
                .first()
                .map(|s| s.trim().to_string())
                .unwrap_or_default();

            if raw_name.is_empty() {
                continue;
            }

            let mut plan_shown = [
                false, false, true, true, true, false, false, false, false, false, false, false,
            ];
            let intervals = if arch.dxf_name == "AECC_SURFACE_STYLE" {
                let comps = arch.display_components(|_| false);
                for (i, comp) in comps.iter().take(12).enumerate() {
                    plan_shown[i] = comp.visible;
                }
                arch.surface_contour_intervals()
            } else {
                None
            };

            let details = match intervals {
                Some((minor, major)) => format!("Contours: {minor} / {major}"),
                None if arch.dxf_name == "AECC_SURFACE_STYLE" => "Surface Style".to_string(),
                None => arch.dxf_name.clone(),
            };

            entries.push(CivilStyleEntry {
                handle: handle.value(),
                category: category.to_string(),
                dxf_name: arch.dxf_name.clone(),
                name: raw_name,
                details,
                intervals,
                plan_shown,
            });
        }
    }

    entries.sort_by(|a, b| {
        a.category
            .cmp(&b.category)
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
    });
    entries
}

fn build_categories(all: &[CivilStyleEntry]) -> Vec<String> {
    let mut categories = vec!["All Styles".to_string(), "Surface Style".to_string()];
    for e in all {
        if !categories.iter().any(|c| c == &e.category) {
            categories.push(e.category.clone());
        }
    }
    categories
}

fn build_rows(
    all: &[CivilStyleEntry],
    filter: &str,
    selected_idx: Option<usize>,
) -> (Vec<CivilStyleEntry>, Vec<Vec<String>>) {
    let f = filter.trim();
    let visible: Vec<CivilStyleEntry> = all
        .iter()
        .filter(|e| {
            f.is_empty()
                || f.eq_ignore_ascii_case("All Styles")
                || e.category.eq_ignore_ascii_case(f)
        })
        .cloned()
        .collect();

    let rows = visible
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let marker = if selected_idx == Some(i) { "●" } else { "" };
            vec![
                e.name.clone(),
                marker.to_string(),
                e.category.clone(),
                e.details.clone(),
                format!("0x{:X}", e.handle),
            ]
        })
        .collect();

    (visible, rows)
}
fn build_panel(all: &[CivilStyleEntry], filter: &str) -> PanelDef {
    let categories = build_categories(all);
    let default_idx = categories
        .iter()
        .position(|c| c.eq_ignore_ascii_case(filter))
        .unwrap_or(0);

    let current_sel = state().lock().ok().and_then(|s| s.selected_row);
    // (selection is an index into the visible list; refresh_panel keeps the
    // same filter + sort, so it stays valid across an edit)
    let (visible, rows) = build_rows(all, filter, current_sel);
    let (minor_default, major_default, comp_defaults, name_default) = if let Ok(mut st) = state().lock() {
        st.all_styles = all.to_vec();
        st.visible_styles = visible;
        st.active_filter = filter.to_string();
        (st.minor_val, st.major_val, st.comp_shown, st.new_name.clone())
    } else {
        (0.5, 2.5, [false; 12], String::new())
    };

    let mut comp_rows = Vec::new();
    for pair in PLAN_COMPONENTS.chunks(2) {
        let mut row_items = Vec::new();
        for &(idx, cid, label) in pair {
            row_items.push(DialogControl::Checkbox {
                id: cid.to_string(),
                label: label.to_string(),
                default: comp_defaults[idx as usize],
            });
        }
        comp_rows.push(DialogControl::row(row_items));
    }

    let mut panel = PanelDef::new(PANEL_ID, "Civil 3D Styles");
    panel.width = Some(460.0);
    panel.command = Some("CIVILSTYLES".to_string());
    panel.sortable_tables = vec![TABLE_ID.to_string()];
    panel.column_widths.insert(TABLE_ID.to_string(), vec![4, 1, 2, 2, 1]);
    panel.controls = vec![
        DialogControl::Choice {
            id: FILTER_ID.to_string(),
            label: "Style Category".to_string(),
            options: categories,
            default_index: default_idx,
        },
        DialogControl::TypedTable {
            id: TABLE_ID.to_string(),
            label: Some("Click a row to select (● = active), double-click to apply:".to_string()),
            headers: vec![
                "Style Name".to_string(),
                "Sel".to_string(),
                "Category".to_string(),
                "Info".to_string(),
                "Handle".to_string(),
            ],
            rows,
            allow_add: false,
            allow_delete: false,
            columns: vec![
                TableColumnKind::ReadOnly,
                TableColumnKind::ReadOnly,
                TableColumnKind::ReadOnly,
                TableColumnKind::ReadOnly,
                TableColumnKind::ReadOnly,
            ],
        },
        DialogControl::row(vec![
            DialogControl::Number {
                id: MINOR_ID.to_string(),
                label: "Minor Interval".to_string(),
                default: minor_default,
                min: Some(0.0001),
                max: None,
                step: Some(0.1),
            },
            DialogControl::Number {
                id: MAJOR_ID.to_string(),
                label: "Major Interval".to_string(),
                default: major_default,
                min: Some(0.0001),
                max: None,
                step: Some(0.5),
            },
        ]),
        DialogControl::Fields {
            id: "plan_components_group".to_string(),
            title: Some("Plan Display Components".to_string()),
            controls: comp_rows,
            collapsed: false,
        },
        DialogControl::row(vec![
            DialogControl::Button {
                id: "btn_set_contours".to_string(),
                label: "Set Contours".to_string(),
                action: None,
                align_h: None,
                width: None,
            },
            DialogControl::Button {
                id: "btn_set_display".to_string(),
                label: "Apply Display".to_string(),
                action: None,
                align_h: None,
                width: None,
            },
        ]),
        DialogControl::row(vec![
            DialogControl::Button {
                id: "btn_apply_style".to_string(),
                label: "Apply Style to Surface".to_string(),
                action: None,
                align_h: None,
                width: None,
            },
            DialogControl::Button {
                id: "btn_refresh_styles".to_string(),
                label: "Refresh".to_string(),
                action: None,
                align_h: None,
                width: None,
            },
        ]),
        DialogControl::Text {
            id: NAME_ID.to_string(),
            label: "New style name (for Duplicate)".to_string(),
            default: name_default,
        },
        DialogControl::row(vec![DialogControl::Button {
            id: "btn_duplicate".to_string(),
            label: "Duplicate Selected Style".to_string(),
            action: None,
            align_h: None,
            width: None,
        }]),
        DialogControl::InfoText {
            text: format!("Loaded {} Civil 3D style(s) from active drawing.", all.len()),
            align_h: None,
        },
    ];
    panel
}

fn refresh_panel(host: &mut dyn HostApi) {
    let all = collect_all_civil_styles(host);
    let current_filter = state()
        .lock()
        .map(|s| s.active_filter.clone())
        .unwrap_or_else(|_| "All Styles".to_string());
    let panel = build_panel(&all, &current_filter);
    host.register_panel_for_plugin(MANIFEST.id, panel);
}

/// Number boxes report typed edits as `Text`, and a snapshot reports them as
/// `Number`; accept both.
fn dialog_number(v: &DialogValue) -> Option<f64> {
    match v {
        DialogValue::Number(n) if n.is_finite() => Some(*n),
        DialogValue::Text(t) => t.trim().parse::<f64>().ok().filter(|n| n.is_finite()),
        _ => None,
    }
}

/// Copy the selected style under the typed name, then select the copy so
/// "Set Contours" / "Apply Display" act on it, not on the shared original.
fn duplicate_selected_style(host: &mut dyn HostApi) {
    if let Ok(snap) = host.panel_snapshot_for_plugin(MANIFEST.id, PANEL_ID) {
        if let Some(DialogValue::Text(t)) = snap.values.get(NAME_ID) {
            if let Ok(mut st) = state().lock() {
                st.new_name = t.clone();
            }
        }
    }

    let (entry, typed) = {
        let Ok(st) = state().lock() else {
            return;
        };
        let selected = st.selected_row.and_then(|i| st.visible_styles.get(i).cloned());
        (selected, st.new_name.trim().to_string())
    };
    let Some(entry) = entry else {
        host.push_error("Select a style row in the Civil 3D Styles panel first.");
        return;
    };
    let name = if typed.is_empty() {
        format!("{} - Copy", entry.name)
    } else {
        typed
    };

    match host.table_operation(TableOperation::CivilStyleDuplicate {
        style: Handle::new(entry.handle),
        name: name.clone(),
    }) {
        Ok(new_handle) => {
            host.bump_geometry();
            host.push_info(&format!("Duplicated '{}' as '{}'.", entry.name, name));
            if let Ok(mut st) = state().lock() {
                st.new_name.clear();
                st.selected_row = None;
            }
            refresh_panel(host);
            // Select the copy (row order is by name, so find it by handle).
            let found = state().lock().ok().and_then(|st| {
                st.visible_styles
                    .iter()
                    .position(|e| e.handle == new_handle.value())
            });
            if let Some(idx) = found {
                if let Ok(mut st) = state().lock() {
                    st.selected_row = Some(idx);
                }
                refresh_panel(host);
            }
        }
        Err(err) => host.push_error(&format!("Failed to duplicate style: {err}")),
    }
}

fn update_contour_intervals(host: &mut dyn HostApi) {
    // Some hosts refuse panel snapshots ("Authenticated panel snapshots are not
    // supported"); then the values tracked from the boxes' "change" events
    // (see on_notification_with_host) are the source of truth.
    if let Ok(snap) = host.panel_snapshot_for_plugin(MANIFEST.id, PANEL_ID) {
        let minor = snap.values.get(MINOR_ID).and_then(dialog_number);
        let major = snap.values.get(MAJOR_ID).and_then(dialog_number);
        if let Ok(mut st) = state().lock() {
            if let Some(v) = minor {
                st.minor_val = v;
            }
            if let Some(v) = major {
                st.major_val = v;
            }
        }
    }

    let (entry, minor, major) = {
        let Ok(st) = state().lock() else {
            return;
        };
        let selected = st.selected_row.and_then(|i| st.visible_styles.get(i).cloned());
        (selected, st.minor_val, st.major_val)
    };

    let Some(entry) = entry else {
        host.push_error("Select a Surface Style row in the Civil 3D Styles panel first.");
        return;
    };
    if entry.dxf_name != "AECC_SURFACE_STYLE" {
        host.push_error("Contour intervals only apply to Surface Styles.");
        return;
    }
    if minor <= 0.0 || major <= 0.0 || major < minor {
        host.push_error("Major interval must be positive and >= Minor interval.");
        return;
    }
    // Civil 3D rule, enforced by the host: major must be a whole multiple of
    // minor. Snap to the nearest multiple instead of being refused.
    let times = (major / minor).round().max(1.0);
    let snapped = minor * times;
    let major = if (major - snapped).abs() > 1e-9 * major.max(1.0) {
        host.push_info(&format!(
            "Major interval must be a whole multiple of minor; using {snapped} ({times} x {minor})."
        ));
        snapped
    } else {
        major
    };

    match host.table_operation(TableOperation::CivilSurfaceContourIntervalsSet {
        style: Handle::new(entry.handle),
        minor,
        major,
    }) {
        Ok(_) => {
            host.bump_geometry();
            host.push_info(&format!(
                "Updated '{}' contour intervals to minor={minor}, major={major}.",
                entry.name
            ));
            refresh_panel(host);
        }
        Err(err) => host.push_error(&format!("Failed to update contour intervals: {err}")),
    }
}
fn update_surface_components(host: &mut dyn HostApi) {
    if let Ok(snap) = host.panel_snapshot_for_plugin(MANIFEST.id, PANEL_ID) {
        if let Ok(mut st) = state().lock() {
            for &(idx, cid, _) in &PLAN_COMPONENTS {
                if let Some(DialogValue::Bool(checked)) = snap.values.get(cid) {
                    st.comp_shown[idx as usize] = *checked;
                }
            }
        }
    }

    let (entry, comp_shown) = {
        let Ok(st) = state().lock() else {
            return;
        };
        let selected = st.selected_row.and_then(|i| st.visible_styles.get(i).cloned());
        (selected, st.comp_shown)
    };

    let Some(entry) = entry else {
        host.push_error("Select a Surface Style row in the Civil 3D Styles panel first.");
        return;
    };
    if entry.dxf_name != "AECC_SURFACE_STYLE" {
        host.push_error("Plan display components only apply to Surface Styles.");
        return;
    }

    let shown: Vec<(u16, bool)> = PLAN_COMPONENTS
        .iter()
        .map(|&(idx, _, _)| (idx, comp_shown[idx as usize]))
        .collect();

    match host.table_operation(TableOperation::CivilSurfaceStyleComponentsSet {
        style: Handle::new(entry.handle),
        shown,
    }) {
        Ok(_) => {
            host.bump_geometry();
            host.push_info(&format!(
                "Updated plan display components for '{}'.",
                entry.name
            ));
            refresh_panel(host);
        }
        Err(err) => host.push_error(&format!("Failed to update display components: {err}")),
    }
}

fn apply_selected_surface_style(host: &mut dyn HostApi, row_override: Option<usize>) {
    let entry = {
        let Ok(st) = state().lock() else {
            return;
        };
        let idx = row_override.or(st.selected_row);
        idx.and_then(|i| st.visible_styles.get(i).cloned())
    };

    let Some(entry) = entry else {
        host.push_error("Select a Surface Style row in the Civil 3D Styles panel first.");
        return;
    };
    if entry.dxf_name != "AECC_SURFACE_STYLE" {
        host.push_error(&format!(
            "'{}' is a {} — only Surface Style (AECC_SURFACE_STYLE) can be applied to a surface.",
            entry.name, entry.category
        ));
        return;
    }

    let sel = host.selection();
    if sel.is_empty() {
        host.push_error("Select one or more Civil 3D surfaces in the drawing first.");
        return;
    }

    let style_handle = Handle::new(entry.handle);
    let mut applied_count = 0usize;

    for surf_handle in sel {
        let is_surface = matches!(
            host.document().get_entity(surf_handle),
            Some(EntityType::Extended(ext))
                if matches!(
                    &ext.data,
                    ocs_plugin_api::host::document::entities::ExtendedEntityData::Arch(a)
                        if a.dxf_name == "AECC_TIN_SURFACE"
                            || a.dxf_name == "AECC_GRID_SURFACE"
                            || a.dxf_name == "AECC_VOLUME_SURFACE"
                )
        );
        if !is_surface {
            continue;
        }
        match host.table_operation(TableOperation::CivilSurfaceStyleSet {
            surface: surf_handle,
            style: style_handle,
        }) {
            Ok(_) => applied_count += 1,
            Err(err) => host.push_error(&format!(
                "Failed to apply '{}' to surface 0x{:X}: {err}",
                entry.name,
                surf_handle.value()
            )),
        }
    }

    if applied_count > 0 {
        host.bump_geometry();
        host.push_info(&format!(
            "Applied surface style '{}' to {} surface(s).",
            entry.name, applied_count
        ));
    } else {
        host.push_error("None of the selected entities is a Civil 3D surface.");
    }
}

impl BuiltinPlugin for CivilStylesPlugin {
    fn manifest(&self) -> &'static PluginManifest {
        &MANIFEST
    }

    fn ribbon(&self) -> Box<dyn CadModule> {
        Box::new(CivilStylesRibbonModule)
    }

    fn on_load(&mut self, host: &mut dyn HostApi) {
        refresh_panel(host);
    }

    fn dispatch(&self, host: &mut dyn HostApi, cmd: &str) -> bool {
        match cmd.trim().to_ascii_uppercase().as_str() {
            "CIVILSTYLES" => {
                refresh_panel(host);
                host.toggle_panel_for_plugin(MANIFEST.id, PANEL_ID, Some(true));
                true
            }
            "SET_CONTOUR_INTERVALS" => {
                update_contour_intervals(host);
                true
            }
            "SET_SURFACE_COMPONENTS" => {
                update_surface_components(host);
                true
            }
            "APPLY_SURFACE_STYLE" => {
                apply_selected_surface_style(host, None);
                true
            }
            "REFRESH_STYLES" => {
                refresh_panel(host);
                true
            }
            "LISTSURFSTYLES" | "LSS" => {
                for s in &collect_all_civil_styles(host) {
                    host.push_output(&format!(
                        "  [{}] [0x{:X}] {} ({})",
                        s.category, s.handle, s.name, s.details
                    ));
                }
                true
            }
            _ => false,
        }
    }

    fn on_notification_with_host(
        &mut self,
        host: &mut dyn HostApi,
        _command_id: Option<u64>,
        notification: HostNotification,
    ) {
        match notification {
            HostNotification::DocumentOpened { .. } | HostNotification::TabActivated { .. } => {
                refresh_panel(host);
            }
            HostNotification::PanelAction {
                panel_id,
                control_id,
                action,
                value,
            } if panel_id == PANEL_ID => {
                if control_id == FILTER_ID && action == "change" {
                    if let Some(DialogValue::Choice { index, .. }) = value {
                        if let Ok(mut st) = state().lock() {
                            let cats = build_categories(&st.all_styles);
                            if let Some(chosen) = cats.get(index) {
                                st.active_filter = chosen.clone();
                                st.selected_row = None;
                            }
                        }
                        refresh_panel(host);
                    }
                } else if control_id == MINOR_ID && action == "change" {
                    if let Some(v) = value.as_ref().and_then(dialog_number) {
                        if let Ok(mut st) = state().lock() {
                            st.minor_val = v;
                        }
                    }
                } else if control_id == MAJOR_ID && action == "change" {
                    if let Some(v) = value.as_ref().and_then(dialog_number) {
                        if let Ok(mut st) = state().lock() {
                            st.major_val = v;
                        }
                    }
                } else if let Some(&(idx, _, _)) = PLAN_COMPONENTS.iter().find(|&&(_, cid, _)| cid == control_id) {
                    if action == "change" {
                        if let Some(DialogValue::Bool(checked)) = value {
                            if let Ok(mut st) = state().lock() {
                                st.comp_shown[idx as usize] = checked;
                            }
                        }
                    }
                } else if control_id == TABLE_ID {
                    if let Some(DialogValue::Choice { index, .. }) = value {
                        let mut sync_map = None;
                        if let Ok(mut st) = state().lock() {
                            st.selected_row = Some(index);
                            let (_, updated_rows) =
                                build_rows(&st.all_styles, &st.active_filter, Some(index));
                            let mut map = HashMap::new();
                            map.insert(TABLE_ID.to_string(), DialogValue::Table(updated_rows));

                            if let Some(entry) = st.visible_styles.get(index).cloned() {
                                if let Some((minor, major)) = entry.intervals {
                                    st.minor_val = minor;
                                    st.major_val = major;
                                    map.insert(MINOR_ID.to_string(), DialogValue::Number(minor));
                                    map.insert(MAJOR_ID.to_string(), DialogValue::Number(major));
                                }
                                st.comp_shown = entry.plan_shown;
                                for &(cidx, cid, _) in &PLAN_COMPONENTS {
                                    map.insert(
                                        cid.to_string(),
                                        DialogValue::Bool(entry.plan_shown[cidx as usize]),
                                    );
                                }
                            }
                            sync_map = Some(map);
                        }
                        if let Some(map) = sync_map {
                            host.update_panel_for_plugin(MANIFEST.id, PANEL_ID, map);
                        }
                        if action == "activate" {
                            apply_selected_surface_style(host, Some(index));
                        }
                    }
                } else if control_id == NAME_ID && action == "change" {
                    if let Some(DialogValue::Text(t)) = value {
                        if let Ok(mut st) = state().lock() {
                            st.new_name = t;
                        }
                    }
                } else if control_id == "btn_duplicate" {
                    duplicate_selected_style(host);
                } else if control_id == "btn_set_contours" {
                    update_contour_intervals(host);
                } else if control_id == "btn_set_display" {
                    update_surface_components(host);
                } else if control_id == "btn_apply_style" {
                    apply_selected_surface_style(host, None);
                } else if control_id == "btn_refresh_styles" {
                    refresh_panel(host);
                }
            }
            _ => {}
        }
    }
}

export_plugin!(CivilStylesPlugin);
