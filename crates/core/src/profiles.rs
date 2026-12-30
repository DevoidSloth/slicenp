//! Preset catalog: the built-in presets plus optional external packs.
//!
//! A pack is a gzipped JSON file produced from a slicer's profile folder with
//! `slicenp packs build`. Packs live beside the app or in the user folder and
//! are discovered at runtime. Nothing here depends on one being present, so a
//! pack can be removed by deleting its file.

use crate::user::{check_name, foreign_kind, Kind, Store, UserPreset};
use crate::settings::{Filament, Printer, Process, Setting};
use crate::{materials, native, Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashSet};
use std::io::{Read, Write};
use std::path::Path;

pub type Raw = Map<String, Value>;
type Section = BTreeMap<String, Raw>;

#[derive(Serialize, Deserialize, Default)]
pub struct Pack {
    pub name: String,
    pub source: String,
    pub license: String,
    pub vendors: BTreeMap<String, Vendor>,
}
#[derive(Serialize, Deserialize, Default)]
pub struct Vendor {
    pub machine: Section,
    pub filament: Section,
    pub process: Section,
}

const LIBRARY: &str = "OrcaFilamentLibrary";

impl Pack {
    /// Reads a slicer `profiles` directory. Returns the pack and skipped files.
    pub fn from_dir(dir: &Path, name: &str, source: &str, license: &str) -> Result<(Pack, Vec<String>)> {
        let mut pack = Pack { name: name.into(), source: source.into(), license: license.into(), ..Default::default() };
        let mut skipped = vec![];
        for v in std::fs::read_dir(dir)?.flatten().filter(|e| e.path().is_dir()) {
            let vname = v.file_name().to_string_lossy().into_owned();
            let mut vendor = Vendor::default();
            let mut stack = vec![v.path()];
            while let Some(d) = stack.pop() {
                for e in std::fs::read_dir(&d)?.flatten() {
                    let p = e.path();
                    if p.is_dir() {
                        stack.push(p);
                        continue;
                    }
                    if p.extension().is_none_or(|x| x != "json") {
                        continue;
                    }
                    let s = String::from_utf8_lossy(&std::fs::read(&p)?).into_owned();
                    let Ok(Value::Object(mut m)) = serde_json::from_str(s.trim_start_matches('\u{feff}')) else {
                        skipped.push(p.display().to_string());
                        continue;
                    };
                    let kind = m.get("type").and_then(Value::as_str).unwrap_or("").to_string();
                    let Some(n) = m.get("name").and_then(Value::as_str).map(String::from) else { continue };
                    ["from", "setting_id", "description", "thumbnails", "name"].iter().for_each(|k| {
                        m.remove(*k);
                    });
                    match kind.as_str() {
                        "machine" => vendor.machine.insert(n, m),
                        "filament" => vendor.filament.insert(n, m),
                        "process" => vendor.process.insert(n, m),
                        _ => None,
                    };
                }
            }
            if !(vendor.machine.is_empty() && vendor.filament.is_empty()) {
                pack.vendors.insert(vname, vendor);
            }
        }
        if pack.vendors.is_empty() {
            return Err(Error::Config(format!("No slicer profiles found in {}", dir.display())));
        }
        Ok((pack, skipped))
    }
    pub fn save(&self, p: &Path) -> Result<()> {
        let mut e = flate2::write::GzEncoder::new(std::fs::File::create(p)?, flate2::Compression::best());
        e.write_all(&serde_json::to_vec(self)?)?;
        e.finish()?;
        Ok(())
    }
    pub fn load(p: &Path) -> Result<Pack> {
        let mut s = vec![];
        flate2::read::GzDecoder::new(std::fs::File::open(p)?).take(1 << 30).read_to_end(&mut s)?;
        Ok(serde_json::from_slice(&s)?)
    }
}

/// Follows `inherits` and `include` chains into one flat map.
fn resolve(s: &Section, extra: Option<&Section>, name: &str) -> Option<Raw> {
    let mut chain = vec![];
    let mut cur = name.to_string();
    let mut seen = HashSet::new();
    while !cur.is_empty() && seen.insert(cur.clone()) {
        let Some(m) = s.get(&cur).or_else(|| extra.and_then(|x| x.get(&cur))) else { break };
        chain.push(m);
        cur = m.get("inherits").and_then(Value::as_str).unwrap_or("").to_string();
    }
    if chain.is_empty() {
        return None;
    }
    let mut out = Raw::new();
    for m in chain.into_iter().rev() {
        if let Some(Value::Array(inc)) = m.get("include") {
            for i in inc.iter().filter_map(Value::as_str) {
                if let Some(x) = s.get(i) {
                    out.extend(x.clone());
                }
            }
        }
        out.extend(m.clone());
    }
    ["inherits", "include", "type"].iter().for_each(|k| {
        out.remove(*k);
    });
    Some(out)
}

/// One key of the map `resolve` would build, without building it.
fn lookup<'a>(s: &'a Section, extra: Option<&'a Section>, name: &str, key: &str) -> Option<&'a Value> {
    let mut cur = name;
    // Deeper than any real profile, so only a cycle runs into it.
    for _ in 0..32 {
        let m = s.get(cur).or_else(|| extra.and_then(|x| x.get(cur)))?;
        if let Some(v) = m.get(key) {
            return Some(v);
        }
        if let Some(Value::Array(inc)) = m.get("include") {
            if let Some(v) = inc.iter().rev().filter_map(Value::as_str).find_map(|i| s.get(i)?.get(key)) {
                return Some(v);
            }
        }
        cur = m.get("inherits").and_then(Value::as_str).filter(|x| !x.is_empty())?;
    }
    None
}
fn text(v: Option<&Value>) -> String {
    v.and_then(String::parse_opt).unwrap_or_default()
}
/// Names in a list value. Some profiles join them with semicolons.
fn names(v: Option<&Value>) -> Vec<String> {
    let l = match v {
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).collect(),
        Some(Value::String(x)) => vec![x.as_str()],
        _ => vec![],
    };
    l.iter().flat_map(|x| x.split(';')).map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()
}
/// Whether a preset names this printer. None if it names none.
fn names_printer(v: Option<&Value>, printer: &str) -> Option<bool> {
    match v? {
        Value::Array(a) if !a.is_empty() => Some(a.iter().any(|x| x.as_str() == Some(printer))),
        Value::String(x) if !x.is_empty() => Some(x.split(',').any(|y| y.trim() == printer)),
        _ => None,
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct PrinterRef {
    /// Stable id: `pack/vendor/preset name`.
    pub id: String,
    pub vendor: String,
    pub model: String,
    pub nozzle: f64,
    pub name: String,
    pub source: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct PresetRef {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub source: String,
    pub note: String,
    pub default: bool,
}

/// A typed preset plus the original key/value map used by G-code templates.
#[derive(Clone, Debug, Default)]
pub struct Preset<T> {
    pub settings: T,
    pub raw: Raw,
}

#[derive(Default)]
pub struct Catalog {
    packs: Vec<(String, Pack)>,
    pub user: std::sync::RwLock<Store>,
}

fn s(m: &Raw, k: &str) -> String {
    m.get(k).and_then(String::parse_opt).unwrap_or_default()
}
fn num(m: &Raw, k: &str) -> Option<f64> {
    m.get(k).and_then(f64::parse)
}
fn list(m: &Raw, k: &str) -> Vec<String> {
    match m.get(k) {
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(String::from).collect(),
        Some(Value::String(x)) if !x.is_empty() => x.split(',').map(|y| y.trim().to_string()).collect(),
        _ => vec![],
    }
}
trait ParseOpt {
    fn parse_opt(v: &Value) -> Option<String>;
}
impl ParseOpt for String {
    fn parse_opt(v: &Value) -> Option<String> {
        <String as Setting>::parse(v)
    }
}

impl Catalog {
    pub fn load(dirs: &[&Path]) -> (Catalog, Vec<String>) {
        let mut c = Catalog::default();
        let mut errors = vec![];
        for d in dirs {
            let Ok(rd) = std::fs::read_dir(d) else { continue };
            for p in rd.flatten().map(|e| e.path()).filter(|p| p.to_string_lossy().ends_with(".npack")) {
                let id = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                if c.packs.iter().any(|x| x.0 == id) {
                    continue;
                }
                match Pack::load(&p) {
                    Ok(k) => c.packs.push((id, k)),
                    Err(e) => errors.push(format!("{}: {e}", p.display())),
                }
            }
        }
        (c, errors)
    }
    pub fn packs(&self) -> Vec<Value> {
        self.packs.iter().map(|(id, p)| json!({"id": id, "name": p.name, "source": p.source, "license": p.license, "vendors": p.vendors.len()})).collect()
    }
    fn own(&self, id: &str) -> Option<UserPreset> {
        if !id.starts_with("user/") {
            return None;
        }
        self.user.read().unwrap_or_else(|e| e.into_inner()).get(id).cloned()
    }
    /// The built-in or pack preset behind an id.
    pub fn base(&self, id: &str) -> String {
        self.own(id).map_or_else(|| id.to_string(), |u| u.base)
    }
    fn own_refs(&self, kind: Kind) -> Vec<PresetRef> {
        let g = self.user.read().unwrap_or_else(|e| e.into_inner());
        g.list().iter().filter(|u| u.kind == kind).map(|u| PresetRef {
            id: u.id(),
            name: u.name.clone(),
            kind: u.values.get(if kind == Kind::Filament { "filament_type" } else { "layer_height" }).map(|v| text(Some(v))).unwrap_or_default(),
            source: "Yours".into(),
            note: format!("Based on {}", u.base.rsplit('/').next().unwrap_or("")),
            default: false,
        }).collect()
    }
    /// Turns a preset file of Bambu Studio or OrcaSlicer into a user preset.
    /// `generic` allows a built-in stand-in when the parent preset is unknown.
    pub fn import(&self, m: &Raw, name: &str, generic: bool) -> Result<UserPreset> {
        let kind = foreign_kind(m).ok_or_else(|| Error::Config("not a preset".into()))?;
        let parent = s(m, "inherits");
        let find = || -> Option<(String, Raw)> {
            for (pid, p) in &self.packs {
                for (vn, v) in &p.vendors {
                    let sec = match kind { Kind::Printer => &v.machine, Kind::Filament => &v.filament, Kind::Process => &v.process };
                    if sec.contains_key(&parent) {
                        let lib = p.vendors.get(LIBRARY).map(|l| &l.filament).filter(|_| kind == Kind::Filament);
                        return Some((format!("{pid}/{vn}/{parent}"), resolve(sec, lib, &parent)?));
                    }
                }
            }
            None
        };
        let parent_own = self.own(&format!("user/{}/{parent}", kind.name()));
        let (base, mut full) = match (&parent_own, find()) {
            (_, Some(x)) => x,
            (Some(u), None) => {
                let mut r = u.extra.clone();
                r.extend(u.values.clone());
                (u.base.clone(), r)
            }
            (None, None) if !parent.is_empty() && !generic => return Err(Error::Config(format!("needs the preset '{parent}'"))),
            (None, None) => match kind {
                Kind::Printer => return Err(Error::Config(format!("needs the printer profile '{parent}', which no installed pack has"))),
                Kind::Filament => (format!("native/filament/{}", materials::by_kind(&s(m, "filament_type")).name), Raw::new()),
                Kind::Process => ("native/process/Balanced".into(), Raw::new()),
            },
        };
        full.extend(m.clone());
        ["inherits", "include", "type", "name", "from", "version", "is_custom_defined", "user_id", "setting_id", "base_id", "updated_time"].iter().for_each(|k| {
            full.remove(*k);
        });
        let pr = Printer::default();
        let (new, old, known) = match kind {
            Kind::Printer => (import_printer(&full).to_map(), self.printer(&base)?.settings.to_map(), Printer::default().to_map()),
            Kind::Filament => (import_filament(&full, "").to_map(), self.filament(&base, "")?.settings.to_map(), Filament::default().to_map()),
            Kind::Process => ({
                let mut p = import_process(&full, &pr);
                p.travel_speed = p.travel_speed.min(pr.machine_max_speed_x);
                p.to_map()
            }, self.process(&base, &pr)?.settings.to_map(), Process::default().to_map()),
        };
        let values = new.into_iter().filter(|(k, v)| old.get(k) != Some(v)).collect();
        let extra = m.iter().filter(|(k, _)| full.contains_key(*k) && !known.contains_key(*k)).map(|(k, v)| (k.clone(), v.clone())).collect();
        Ok(UserPreset { kind, name: check_name(name)?, base, values, extra })
    }
    fn vendor(&self, id: &str) -> Option<(&Pack, &Vendor, String)> {
        let mut it = id.splitn(3, '/');
        let (p, v, n) = (it.next()?, it.next()?, it.next()?);
        let pack = &self.packs.iter().find(|x| x.0 == p)?.1;
        Some((pack, pack.vendors.get(v)?, n.to_string()))
    }

    pub fn printers(&self) -> Vec<PrinterRef> {
        let mut out: Vec<PrinterRef> = native::list()
            .flat_map(|(v, m)| {
                native::NOZZLES.map(|n| PrinterRef {
                    id: format!("native/{v}/{m} {n}"),
                    vendor: v.into(),
                    model: m.into(),
                    nozzle: n,
                    name: format!("{v} {m} {n} nozzle"),
                    source: "Built-in".into(),
                })
            })
            .collect();
        for (pid, p) in &self.packs {
            for (vn, v) in &p.vendors {
                for (n, m) in &v.machine {
                    if s(m, "instantiation") != "true" {
                        continue;
                    }
                    let vendor = if vn == "BBL" { "Bambu Lab" } else { vn };
                    let model = text(lookup(&v.machine, None, n, "printer_model"));
                    out.push(PrinterRef {
                        id: format!("{pid}/{vn}/{n}"),
                        vendor: vendor.into(),
                        model: model.strip_prefix(vendor).map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).unwrap_or(model),
                        nozzle: lookup(&v.machine, None, n, "nozzle_diameter").and_then(f64::parse).unwrap_or(0.4),
                        name: n.clone(),
                        source: p.name.clone(),
                    });
                }
            }
        }
        for u in self.own_refs(Kind::Printer) {
            let nozzle = self.printer(&u.id).map_or(0.4, |p| p.settings.nozzle_diameter);
            out.push(PrinterRef { id: u.id, vendor: "Yours".into(), model: u.name.clone(), nozzle, name: u.name, source: u.source });
        }
        out.sort_by(|a, b| (&a.vendor, &a.model).cmp(&(&b.vendor, &b.model)).then(a.nozzle.total_cmp(&b.nozzle)).then(a.id.cmp(&b.id)));
        out
    }

    pub fn printer(&self, id: &str) -> Result<Preset<Printer>> {
        let missing = || Error::Config(format!("Printer preset '{id}' was not found. Its profile pack may have been removed."));
        if let Some(u) = self.own(id) {
            let mut p = self.printer(&u.base)?;
            p.settings.apply(&u.values);
            p.raw.extend(u.extra.into_iter().chain(u.values));
            return Ok(p);
        }
        if let Some(r) = id.strip_prefix("native/") {
            let (v, rest) = r.split_once('/').ok_or_else(missing)?;
            let (m, n) = rest.rsplit_once(' ').ok_or_else(missing)?;
            let p = native::printer(v, m, n.parse().map_err(|_| missing())?).ok_or_else(missing)?;
            return Ok(Preset { raw: p.to_map(), settings: p });
        }
        let (_, v, n) = self.vendor(id).ok_or_else(missing)?;
        let raw = resolve(&v.machine, None, &n).ok_or_else(missing)?;
        Ok(Preset { settings: import_printer(&raw), raw })
    }

    pub fn filaments(&self, printer: &str) -> Vec<PresetRef> {
        let mut out = vec![];
        let base = self.base(printer);
        let printer = base.as_str();
        if let Some((p, v, n)) = self.vendor(printer) {
            let pid = printer.split('/').next().unwrap_or("");
            let vn = printer.split('/').nth(1).unwrap_or("");
            let defaults = lookup(&v.machine, None, &n, "default_filament_profile");
            let lib = p.vendors.get(LIBRARY).map(|l| &l.filament);
            for (vname, sec, own) in [(vn, Some(&v.filament), true), (LIBRARY, lib, false)] {
                for (f, m) in sec.into_iter().flatten() {
                    if s(m, "instantiation") != "true" {
                        continue;
                    }
                    let get = |k| lookup(sec.unwrap(), lib, f, k);
                    // Vendor presets must name their printers; library ones fit all.
                    if !names_printer(get("compatible_printers"), &n).unwrap_or(!own) {
                        continue;
                    }
                    out.push(PresetRef {
                        id: format!("{pid}/{vname}/{f}"),
                        name: f.split(" @").next().unwrap_or(f).to_string(),
                        kind: text(get("filament_type")),
                        source: p.name.clone(),
                        note: String::new(),
                        default: false,
                    });
                }
            }
            // A vendor preset overrides the library entry of the same name.
            out.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.contains(LIBRARY).cmp(&b.id.contains(LIBRARY))));
            out.dedup_by(|a, b| a.name == b.name);
            // Some profiles name a missing default, or none. PLA is the fallback.
            let base = |f: &str| f.split(" @").next().unwrap_or(f).trim().to_string();
            let named = names(defaults).into_iter().find_map(|d| {
                let full = format!("/{d}");
                out.iter().position(|x| x.id.ends_with(&full)).or_else(|| out.iter().position(|x| x.name == base(&d)))
            });
            let pla = |x: &PresetRef| x.kind == "PLA";
            let i = named.or_else(|| out.iter().position(|x| x.name == "Generic PLA")).or_else(|| out.iter().position(pla)).unwrap_or(0);
            if let Some(x) = out.get_mut(i) {
                x.default = true;
            }
        }
        out.extend(materials::MATERIALS.iter().map(|m| PresetRef {
            id: format!("native/filament/{}", m.name),
            name: m.name.into(),
            kind: m.kind.into(),
            source: "Built-in".into(),
            note: m.note.into(),
            default: m.name == "PLA" && printer.starts_with("native/"),
        }));
        out.splice(0..0, self.own_refs(Kind::Filament));
        out
    }

    pub fn filament(&self, id: &str, bed_type: &str) -> Result<Preset<Filament>> {
        let missing = || Error::Config(format!("Filament preset '{id}' was not found. Its profile pack may have been removed."));
        if let Some(u) = self.own(id) {
            let mut p = self.filament(&u.base, bed_type)?;
            p.settings.apply(&u.values);
            p.raw.extend(u.extra.into_iter().chain(u.values));
            return Ok(p);
        }
        if let Some(n) = id.strip_prefix("native/filament/") {
            let f = materials::MATERIALS.iter().find(|m| m.name == n).ok_or_else(missing)?.filament();
            return Ok(Preset { raw: f.to_map(), settings: f });
        }
        let (p, v, n) = self.vendor(id).ok_or_else(missing)?;
        let raw = resolve(&v.filament, p.vendors.get(LIBRARY).map(|l| &l.filament), &n).ok_or_else(missing)?;
        Ok(Preset { settings: import_filament(&raw, bed_type), raw })
    }

    pub fn processes(&self, printer: &str) -> Vec<PresetRef> {
        let mut out = vec![];
        let base = self.base(printer);
        let printer = base.as_str();
        let nozzle = match self.vendor(printer) {
            Some((_, v, n)) => lookup(&v.machine, None, &n, "nozzle_diameter").and_then(f64::parse).unwrap_or(0.4),
            None => self.printer(printer).map_or(0.4, |p| p.settings.nozzle_diameter),
        };
        if let Some((p, v, n)) = self.vendor(printer) {
            let base = printer.rsplit_once(&format!("/{n}")).map_or("", |x| x.0);
            let def = text(lookup(&v.machine, None, &n, "default_print_profile"));
            for (f, m) in &v.process {
                if s(m, "instantiation") != "true" {
                    continue;
                }
                let get = |k| lookup(&v.process, None, f, k);
                if names_printer(get("compatible_printers"), &n) == Some(false) {
                    continue;
                }
                out.push(PresetRef {
                    id: format!("{base}/{f}"),
                    name: f.split(" @").next().unwrap_or(f).to_string(),
                    kind: text(get("layer_height")),
                    source: p.name.clone(),
                    note: String::new(),
                    default: *f == def,
                });
            }
            if !out.is_empty() && !out.iter().any(|x| x.default) {
                // The named default does not fit this nozzle: take the usual layer height.
                let off = |x: &PresetRef| (x.kind.parse::<f64>().unwrap_or(0.0) - nozzle * 0.5).abs();
                let i = (0..out.len()).min_by(|a, b| off(&out[*a]).total_cmp(&off(&out[*b]))).unwrap_or(0);
                out[i].default = true;
            }
            out.sort_by(|a, b| a.kind.cmp(&b.kind).then(a.name.cmp(&b.name)));
        }
        let none = !out.iter().any(|x| x.default);
        for (q, k, note) in NATIVE_PROCESSES {
            out.push(PresetRef {
                id: format!("native/process/{q}"),
                name: format!("{q} {:.2} mm", nozzle * k),
                kind: format!("{:.3}", nozzle * k),
                source: "Built-in".into(),
                note: note.to_string(),
                default: none && q == "Balanced",
            });
        }
        out.splice(0..0, self.own_refs(Kind::Process));
        out
    }

    pub fn process(&self, id: &str, printer: &Printer) -> Result<Preset<Process>> {
        let missing = || Error::Config(format!("Process preset '{id}' was not found. Its profile pack may have been removed."));
        if let Some(u) = self.own(id) {
            let mut p = self.process(&u.base, printer)?;
            p.settings.apply(&u.values);
            p.raw.extend(u.extra.into_iter().chain(u.values));
            return Ok(p);
        }
        let mut p = if let Some(n) = id.strip_prefix("native/process/") {
            native_process(n, printer).ok_or_else(missing)?
        } else {
            let (_, v, n) = self.vendor(id).ok_or_else(missing)?;
            let raw = resolve(&v.process, None, &n).ok_or_else(missing)?;
            Preset { settings: import_process(&raw, printer), raw }
        };
        p.settings.travel_speed = p.settings.travel_speed.min(printer.machine_max_speed_x);
        Ok(p)
    }
}

const NATIVE_PROCESSES: [(&str, f64, &str); 6] = [
    ("Fine", 0.3, "Best surfaces, slowest."),
    ("Balanced", 0.5, "Good default."),
    ("Draft", 0.7, "Fast, visible layers."),
    ("Strong", 0.5, "Wide lines, more walls, thicker skins and cubic infill."),
    ("Wave layers", 0.5, "Experimental: Strong with wavy layers. Our simulations predict no general strength gain over Strong."),
    ("Smooth tops", 0.4, "Curved shells on gently sloped top surfaces."),
];

fn native_process(name: &str, pr: &Printer) -> Option<Preset<Process>> {
    let k = NATIVE_PROCESSES.iter().find(|x| x.0 == name)?.1;
    let d = pr.nozzle_diameter;
    let v = pr.machine_max_speed_x;
    let a = pr.machine_max_acceleration_x;
    // Speeds follow the machine: old bed slingers stay slow, CoreXY runs fast.
    let sp = |f: f64, cap: f64| (v * f).min(cap).round();
    let mut p = Process {
        layer_height: d * k,
        initial_layer_print_height: (d * 0.5).min(pr.max_layer_height),
        support_top_z_distance: (d * k).min(0.2),
        support_bottom_z_distance: (d * k).min(0.2),
        outer_wall_speed: sp(0.4, 200.0),
        inner_wall_speed: sp(0.55, 300.0),
        sparse_infill_speed: sp(0.55, 270.0),
        internal_solid_infill_speed: sp(0.5, 250.0),
        top_surface_speed: sp(0.35, 200.0),
        gap_infill_speed: sp(0.4, 200.0),
        support_speed: sp(0.4, 150.0),
        travel_speed: v.min(500.0),
        initial_layer_speed: sp(0.2, 50.0),
        initial_layer_infill_speed: sp(0.3, 80.0),
        default_acceleration: (a * 0.5).round(),
        inner_wall_acceleration: (a * 0.4).round(),
        outer_wall_acceleration: (a * 0.25).round(),
        top_surface_acceleration: (a * 0.15).round(),
        travel_acceleration: (a * 0.5).round(),
        sparse_infill_acceleration: (a * 0.5).round(),
        ..Process::default()
    };
    match name {
        "Fine" => p.top_shell_layers = 7,
        "Draft" => p.top_shell_layers = 4,
        "Strong" | "Wave layers" => {
            p.wall_loops = 5;
            p.sparse_infill_density = 25.0;
            // Highest predicted strength among patterns that published tests also rate well
            // (docs/infill-study.md).
            p.sparse_infill_pattern = "cubic".into();
            p.top_shell_layers = 6;
            p.bottom_shell_layers = 5;
            // Wide beads bond better; waves are only known to help when the bead is
            // well over nozzle width (Allum 2021).
            p.line_width = d * 1.5;
            p.top_surface_line_width = d * 1.05;
            if name == "Wave layers" {
                p.np_mode = "wave".into();
            }
        }
        "Smooth tops" => p.np_mode = "top_surface".into(),
        _ => {}
    }
    Some(Preset { raw: p.to_map(), settings: p })
}

/// The profile's pause command, or the firmware's own if the profile has none that
/// stops it. Many profiles inherit M601 (Prusa only) or M400 U1 (Bambu only), and a
/// manual filament swap must never run on without stopping.
fn pause_code(code: &str, flavor: &str, prusa: bool) -> String {
    if stops(code, flavor, prusa, false) { code.trim().into() } else { pause_default(flavor, prusa).into() }
}
/// Whether this G-code makes the firmware wait for the user. `macros` accepts Klipper
/// macros of the user, which cannot be looked into.
pub(crate) fn stops(code: &str, flavor: &str, prusa: bool, macros: bool) -> bool {
    let words = |l: &str| l.split(';').next().unwrap_or("").trim().to_uppercase();
    code.lines().map(words).filter(|l| !l.is_empty()).any(|l| {
        let c = l.split_whitespace().next().unwrap_or("");
        let code = c.len() > 1 && c.starts_with(['G', 'M', 'T']) && c[1..].starts_with(|x: char| x.is_ascii_digit());
        match flavor {
            "bambu" => l.starts_with("M400 U1"),
            "klipper" => matches!(c, "PAUSE" | "M25" | "M600") || macros && !code && !c.starts_with("SET_") && c != "RESPOND",
            "reprapfirmware" => matches!(c, "M226" | "M25" | "M600"),
            _ => prusa && c == "M601" || matches!(c, "M0" | "M1" | "M25" | "M125" | "M226" | "M600" | "M2000" | "@PAUSE"),
        }
    })
}
pub(crate) fn pause_default(flavor: &str, prusa: bool) -> &'static str {
    match flavor {
        "bambu" => "M400 U1",
        "klipper" => "PAUSE",
        "reprapfirmware" => "M226",
        "repetier" => "M600",
        _ if prusa => "M601",
        _ => "M0",
    }
}

fn import_printer(r: &Raw) -> Printer {
    let mut p = Printer::default();
    p.apply(r);
    let pts: Vec<(f64, f64)> = list(r, "printable_area")
        .iter()
        .filter_map(|x| x.split_once('x').and_then(|(a, b)| Some((a.trim().parse().ok()?, b.trim().parse().ok()?))))
        .collect();
    if pts.len() > 2 {
        let f = |g: fn(f64, f64) -> f64, i: f64, k: fn(&(f64, f64)) -> f64| pts.iter().map(k).fold(i, g);
        let (x0, x1) = (f(f64::min, f64::MAX, |p| p.0), f(f64::max, f64::MIN, |p| p.0));
        let (y0, y1) = (f(f64::min, f64::MAX, |p| p.1), f(f64::max, f64::MIN, |p| p.1));
        (p.bed_x, p.bed_y, p.bed_origin_x, p.bed_origin_y) = (x1 - x0, y1 - y0, x0, y0);
        p.bed_round = pts.len() > 8;
    }
    p.bed_exclude_area = list(r, "bed_exclude_area").join(",");
    let model = s(r, "printer_model");
    let bambu = model.starts_with("Bambu Lab");
    if bambu {
        p.gcode_flavor = "bambu".into();
        p.filament_slots = if model.contains("A1") { 4 } else { 16 };
    } else if p.single_extruder_multi_material && !s(r, "change_filament_gcode").trim().is_empty() && s(r, "manual_filament_change") != "1" {
        p.filament_slots = 4;
    } else if let Some(Value::Array(n)) = r.get("nozzle_diameter") {
        if !p.single_extruder_multi_material {
            p.filament_slots = n.len().max(1) as i64;
        }
    }
    if let Some(h) = num(r, "nozzle_height").filter(|h| *h > 0.0) {
        p.np_nozzle_height = h;
    }
    if let Some(x) = num(r, "extruder_clearance_max_radius").or(num(r, "extruder_clearance_radius")).filter(|x| *x > 5.0) {
        p.np_head_radius = x;
    }
    if let Some(x) = num(r, "extruder_clearance_height_to_rod").filter(|x| *x > 1.0) {
        p.np_gantry_height = x.max(p.np_nozzle_height);
    }
    p.np_tip_radius = (p.nozzle_diameter * 1.25).max(0.4);
    // 0 means automatic. Some profiles keep the limit of a larger nozzle.
    if p.max_layer_height < 0.051 {
        p.max_layer_height = p.nozzle_diameter * 0.7;
    } else if p.max_layer_height > p.nozzle_diameter {
        p.max_layer_height = p.nozzle_diameter * 0.8;
    }
    if p.min_layer_height < 0.011 {
        p.min_layer_height = p.nozzle_diameter * 0.2;
    }
    p.machine_pause_gcode = pause_code(&s(r, "machine_pause_gcode"), &p.gcode_flavor, model.contains("Prusa") || s(r, "printer_settings_id").contains("Prusa"));
    p
}

fn import_filament(r: &Raw, bed_type: &str) -> Filament {
    let mut f = materials::by_kind(&s(r, "filament_type")).filament();
    f.apply(r);
    let key = match bed_type {
        "Cool Plate" => "cool_plate_temp",
        "Engineering Plate" => "eng_plate_temp",
        "High Temp Plate" => "hot_plate_temp",
        "Supertack Plate" => "supertack_plate_temp",
        _ => "textured_plate_temp",
    };
    for k in [key, "hot_plate_temp"] {
        if let Some(t) = num(r, k).filter(|t| *t > 0.0) {
            f.bed_temperature = t as i64;
            f.bed_temperature_initial_layer = num(r, &format!("{k}_initial_layer")).unwrap_or(t) as i64;
            break;
        }
    }
    f.chamber_temperature = num(r, "chamber_temperature").or(num(r, "chamber_temperatures")).unwrap_or(0.0) as i64;
    if s(r, "activate_chamber_temp_control") == "0" {
        f.chamber_temperature = 0;
    }
    f
}

fn import_process(r: &Raw, pr: &Printer) -> Process {
    let mut p = Process::default();
    let mut m = r.clone();
    // "105%" style values are relative to another quantity; resolve them first.
    let abs = |k: &str| r.get(k).filter(|v| !String::parse_opt(v).unwrap_or_default().contains('%')).and_then(f64::parse);
    for (k, v) in m.iter_mut() {
        let Some(t) = String::parse_opt(v).filter(|t| t.trim().ends_with('%')) else { continue };
        let Some(pc) = f64::parse(v) else { continue };
        let base = if k.ends_with("line_width") {
            pr.nozzle_diameter
        } else if k == "seam_gap" {
            *v = json!(pc);
            continue;
        } else if k == "seam_slope_min_length" || t.is_empty() {
            continue;
        } else if k.ends_with("_acceleration") {
            abs("default_acceleration").unwrap_or(5000.0)
        } else if k == "small_perimeter_speed" || k.starts_with("overhang_") {
            abs("outer_wall_speed").unwrap_or(100.0)
        } else if k == "initial_layer_print_height" || k.ends_with("_layer_height") {
            abs("layer_height").unwrap_or(0.2)
        } else if k.ends_with("_speed") {
            abs("sparse_infill_speed").unwrap_or(200.0)
        } else {
            continue;
        };
        *v = json!(pc / 100.0 * base);
    }
    for (k, from, to) in [
        ("sparse_infill_pattern", "zig-zag", "zigzag"),
        ("sparse_infill_pattern", "monotonic", "rectilinear"),
        ("sparse_infill_pattern", "2dhoneycomb", "honeycomb"),
    ] {
        if s(&m, k) == from {
            m.insert(k.into(), json!(to));
        }
    }
    let st = s(&m, "support_type");
    if !st.is_empty() {
        m.insert("support_type".into(), json!(if st.starts_with("tree") || st.contains("hybrid") { "tree(auto)" } else { "normal(auto)" }));
    }
    if s(&m, "brim_type").contains("outer") {
        m.insert("brim_type".into(), json!("outer_only"));
    }
    p.apply(&m);
    // Some small-nozzle printers list a process made for a larger nozzle.
    let cap = |f: f64| (pr.nozzle_diameter * f * 100.0 + 1e-6).floor() / 100.0;
    p.layer_height = p.layer_height.min(cap(0.8));
    p.initial_layer_print_height = p.initial_layer_print_height.min(cap(0.8));
    p
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_catalog_is_complete_and_renders() {
        let c = Catalog::default();
        let ps = c.printers();
        assert!(ps.len() > 250);
        for r in &ps {
            let p = c.printer(&r.id).unwrap();
            assert!(c.processes(&r.id).iter().filter(|x| x.default).count() == 1);
            let q = c.process("native/process/Balanced", &p.settings).unwrap().settings;
            assert!(q.layer_height <= p.settings.max_layer_height, "{}", r.id);
        }
        for f in c.filaments("native/x/y") {
            c.filament(&f.id, "").unwrap();
        }
    }
    #[test]
    fn pack_import_resolves_inheritance_and_percentages() {
        let mk = |v: Value| v.as_object().unwrap().clone();
        let mut ven = Vendor::default();
        ven.machine.insert("base".into(), mk(json!({"printable_area":["0x0","300x0","300x280","0x280"],"nozzle_height":"5"})));
        ven.machine.insert("M 0.4".into(), mk(json!({"inherits":"base","instantiation":"true","printer_model":"M","nozzle_diameter":["0.4"],"default_print_profile":"P"})));
        ven.process.insert("P".into(), mk(json!({"instantiation":"true","line_width":"110%","outer_wall_speed":["200","1"],"small_perimeter_speed":"50%","sparse_infill_density":"15%"})));
        ven.filament.insert("F @M".into(), mk(json!({"instantiation":"true","filament_type":["PETG"],"compatible_printers":["M 0.4"],"hot_plate_temp":["80"],"textured_plate_temp":["70"]})));
        let c = Catalog { packs: vec![("t".into(), Pack { vendors: [("V".to_string(), ven)].into(), ..Default::default() })], ..Default::default() };
        let id = "t/V/M 0.4";
        let p = c.printer(id).unwrap().settings;
        assert_eq!((p.bed_x, p.bed_y, p.np_nozzle_height), (300.0, 280.0, 5.0));
        let q = c.process("t/V/P", &p).unwrap().settings;
        assert!((q.line_width - 0.44).abs() < 1e-9 && q.small_perimeter_speed == 100.0 && q.sparse_infill_density == 15.0);
        assert_eq!(c.filament("t/V/F @M", "Textured PEI Plate").unwrap().settings.bed_temperature, 70);
        assert_eq!(c.filament("t/V/F @M", "High Temp Plate").unwrap().settings.bed_temperature, 80);
        assert!(c.filaments(id).iter().any(|f| f.name == "F"));
        assert!(c.processes(id)[0].default);
    }
    #[test]
    fn pause_commands() {
        let f = pause_code;
        assert_eq!(f("M400 U1", "bambu", false), "M400 U1");
        assert_eq!(f("M400 U1", "marlin2", true), "M601");
        assert_eq!(f("M601", "marlin", false), "M0");
        assert_eq!(f("M601", "klipper", false), "PAUSE");
        assert_eq!(f("", "reprapfirmware", false), "M226");
        assert_eq!(f("G91\nG1 Z10\nG90", "repetier", false), "M600");
        assert_eq!(f("; pause print\nM2000", "marlin", false), "; pause print\nM2000");
        assert_eq!(f("M25 ;pause print", "marlin", false), "M25 ;pause print");
    }
}
