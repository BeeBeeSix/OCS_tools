//! Saved settings and the UNF_SETTINGS dialog.
use ocs_plugin_api::dialog::{DialogControl as C, DialogDef, DialogResponse, DialogRow, DialogValue as V};
use ocs_plugin_api::host::{CommandStep, InteractiveCommand};
use std::{collections::HashMap, path::PathBuf};

pub const LINETYPES: [&str; 4] = ["Continuous", "Dashed", "Dash-dot", "Dotted"];
pub const COLORS: [&str; 7] = ["Red", "Yellow", "Green", "Cyan", "Blue", "Magenta", "White/Black"];
/// (id, label, default layer name, default colour index, default linetype index)
pub const KINDS: [(&str, &str, &str, usize, usize); 4] = [
    ("cut", "Cut", "PAPER-CUT", 6, 0),
    ("mtn", "Mountain crease", "PAPER-FOLD-MTN", 0, 2),
    ("val", "Valley crease", "PAPER-FOLD-VAL", 3, 1),
    ("lbl", "Labels", "PAPER-LABELS", 2, 0),
];

/// Every setting as `key=value` text.
#[derive(Clone)]
pub struct Store(pub HashMap<String, String>);

impl Store {
    pub fn defaults() -> Self {
        let mut m = HashMap::new();
        for (k, v) in [("tab_width", "5"), ("angle", "10"), ("scale", "1"), ("flat_angle", "1"), ("dash", "3"), ("tabs", "true"), ("labels", "true")] {
            m.insert(k.to_string(), v.to_string());
        }
        for (id, _, layer, color, lt) in KINDS {
            m.insert(format!("{id}_layer"), layer.to_string());
            m.insert(format!("{id}_color"), color.to_string());
            m.insert(format!("{id}_lt"), lt.to_string());
        }
        Store(m)
    }
    fn path() -> Option<PathBuf> {
        let base = std::env::var_os("APPDATA").map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
        Some(base.join("OpenCADStudio").join("unfold-settings.txt"))
    }
    fn merge(&mut self, text: &str) {
        for (k, v) in text.lines().filter_map(|l| l.split_once('=')) {
            if self.0.contains_key(k) { self.0.insert(k.to_string(), v.trim().to_string()); }
        }
    }
    pub fn load() -> Self {
        let mut s = Self::defaults();
        if let Some(text) = Self::path().and_then(|p| std::fs::read_to_string(p).ok()) { s.merge(&text); }
        s
    }
    pub fn save(&self) -> Result<(), String> {
        let path = Self::path().ok_or("no settings folder")?;
        std::fs::create_dir_all(path.parent().ok_or("no settings folder")?).map_err(|e| e.to_string())?;
        let text: String = self.0.iter().map(|(k, v)| format!("{k}={v}\n")).collect();
        std::fs::write(path, text).map_err(|e| e.to_string())
    }
    pub fn text(&self, k: &str) -> &str { self.0.get(k).map_or("", String::as_str) }
    pub fn num(&self, k: &str, lo: f64, hi: f64) -> f64 {
        let d: f64 = Self::defaults().text(k).parse().unwrap_or(lo);
        self.text(k).parse::<f64>().ok().filter(|n| n.is_finite()).unwrap_or(d).clamp(lo, hi)
    }
    pub fn index(&self, k: &str, count: usize) -> usize { self.text(k).parse::<usize>().unwrap_or(0).min(count - 1) }
    pub fn flag(&self, k: &str) -> bool { self.text(k) == "true" }
    /// Layer name with characters a CAD layer cannot hold removed.
    pub fn layer(&self, id: &str) -> String {
        let name: String = self.text(&format!("{id}_layer")).chars().filter(|c| !"<>/\\\":;?*|=,`".contains(*c) && !c.is_control()).collect();
        if name.trim().is_empty() { Self::defaults().text(&format!("{id}_layer")).to_string() } else { name.trim().to_string() }
    }

    fn dialog(&self) -> DialogDef {
        let number = |id: &str, label: &str, lo: f64, hi: f64, step: f64| C::Number { id: id.into(), label: label.into(), default: self.num(id, lo, hi), min: Some(lo), max: Some(hi), step: Some(step) };
        let check = |id: &str, label: &str| C::Checkbox { id: id.into(), label: label.into(), default: self.flag(id) };
        let choice = |id: String, label: &str, list: &[&str]| C::Choice { default_index: self.index(&id, list.len()), id, label: label.into(), options: list.iter().map(|s| s.to_string()).collect() };
        let mut d = DialogDef::new("Unfold settings").submit_label("Save").cancel_label("Cancel")
            .with_row(DialogRow::new(vec![number("tab_width", "Tab size", 0.5, 1000.0, 0.5), check("tabs", "Glue tabs")]))
            .with_row(DialogRow::new(vec![number("angle", "Tessellation angle (deg)", 1.0, 45.0, 1.0), number("flat_angle", "Flat merge angle (deg)", 0.0, 10.0, 0.5)]))
            .with_row(DialogRow::new(vec![number("scale", "Scale", 0.0001, 10000.0, 0.1), check("labels", "Edge numbers")]))
            .with_row(DialogRow::new(vec![number("dash", "Crease dash length", 0.1, 1000.0, 0.5)]));
        for (id, label, ..) in KINDS {
            let key = format!("{id}_layer");
            d = d.with_row(DialogRow::new(vec![
                C::Text { default: self.layer(id), id: key, label: format!("{label} layer") },
                choice(format!("{id}_color"), "Colour", &COLORS),
                choice(format!("{id}_lt"), "Linetype", &LINETYPES),
            ]));
        }
        d
    }

    fn apply(&mut self, values: HashMap<String, V>) {
        for (k, v) in values {
            if !self.0.contains_key(&k) { continue; }
            let text = match v {
                V::Text(t) => t.replace(['\n', '\r'], " "),
                V::Number(n) => n.to_string(),
                V::Bool(b) => b.to_string(),
                V::Choice { index, .. } => index.to_string(),
                _ => continue,
            };
            self.0.insert(k, text);
        }
    }
}

pub struct SettingsCommand;
impl InteractiveCommand for SettingsCommand {
    fn prompt(&self) -> String { "UNFOLD settings".into() }
    fn on_point(&mut self, _pt: [f64; 3]) -> CommandStep { CommandStep::NeedPoint }
    fn modal_dialog(&self) -> Option<DialogDef> { Some(Store::load().dialog()) }
    fn on_dialog_response(&mut self, response: DialogResponse) -> CommandStep {
        let DialogResponse::Submitted(values) = response else { return CommandStep::Cancel };
        let mut s = Store::load();
        s.apply(values);
        match s.save() {
            Ok(()) => CommandStep::Done,
            Err(e) => { eprintln!("[unfold] settings not saved: {e}"); CommandStep::Cancel }
        }
    }
}
