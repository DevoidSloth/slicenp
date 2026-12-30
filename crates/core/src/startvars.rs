//! Variables for printer G-code templates. Preset keys come first, then the
//! values a slicer computes. Names and meanings follow the printer profiles.

use crate::geom::{p2, BBox2};
use crate::profiles::{Preset, Raw};
use crate::settings::{Filament, Printer, Process};
use crate::template::{Val, Vars};
use serde_json::{Map, Value};

/// What templates may know about the print. `layer_num` counts from 0.
#[derive(Clone, Debug)]
pub struct PrintFacts {
    pub bbox: BBox2,
    /// First layer footprint, including skirt and brim.
    pub first_layer: BBox2,
    pub bed: BBox2,
    pub layers: usize,
    /// Highest point of the finished print.
    pub max_z: f64,
    /// 1-based slots, in order of first use.
    pub used: Vec<u8>,
    pub initial: u8,
    pub current: u8,
    /// Slot being changed to. 0 or `current` when no change is in progress.
    pub next: u8,
    pub changes: usize,
    /// 1 during the first change, 0 before it.
    pub change_index: usize,
    pub layer_num: usize,
    pub layer_z: f64,
    /// Highest point printed so far. Above `layer_z` on curved layers.
    pub top_z: f64,
    /// Where printing continues after the template.
    pub pos: [f64; 3],
    /// Grams printed so far.
    pub extruded_g: f64,
    pub has_prime_tower: bool,
}
impl Default for PrintFacts {
    fn default() -> Self {
        let b = BBox2 { min: p2(0.0, 0.0), max: p2(0.0, 0.0) };
        PrintFacts {
            bbox: b,
            first_layer: b,
            bed: b,
            layers: 0,
            max_z: 0.0,
            used: vec![1],
            initial: 1,
            current: 1,
            next: 0,
            changes: 0,
            change_index: 0,
            layer_num: 0,
            layer_z: 0.0,
            top_z: 0.0,
            pos: [0.0; 3],
            extruded_g: 0.0,
            has_prime_tower: false,
        }
    }
}

/// Values used by templates whose profile does not set the key.
const DEFAULTS: &[(&str, &str)] = &[
    ("activate_air_filtration", "0"),
    ("additional_cooling_fan_speed", "0"),
    ("additional_fan_full_speed_layer", "0"),
    ("chamber_minimal_temperature", "0"),
    ("close_additional_fan_first_x_layers", "1"),
    ("during_print_exhaust_fan_speed", "60"),
    ("filament_cooling_before_tower", "10"),
    ("filament_flush_volumetric_speed", "0"),
    ("filament_minimal_purge_on_wipe_tower", "15"),
    ("filament_multitool_ramming", "0"),
    ("filament_notes", ""),
    ("filament_pre_cooling_temperature_nc", "0"),
    ("filament_retract_length_nc", "14"),
    ("filament_retract_length_toolchange", "nil"),
    ("filament_settings_id", ""),
    ("filament_tower_interface_purge_volume", "0"),
    ("first_x_layer_fan_speed", "0"),
    ("idle_temperature", "0"),
    ("long_retractions_when_cut", "0"),
    ("notes", ""),
    ("print_sequence", "by layer"),
    ("print_settings_id", ""),
    ("required_nozzle_HRC", "0"),
    ("retraction_distances_when_cut", "18"),
    ("standby_temperature_delta", "-5"),
    ("support_air_filtration", "0"),
];

/// Profiles write 25.0 as "25". Division depends on the type, so only settings
/// that count something or hold a whole-degree temperature stay integers.
fn whole(k: &str) -> bool {
    const PARTS: [&str; 14] = ["temp", "count", "layers", "loops", "_id", "HRC", "slots", "number", "fan_speed", "fan_max_speed", "fan_min_speed", "_type", "vitrification", "_map"];
    PARTS.iter().any(|p| k.contains(p))
}
fn value(k: &str, x: &Value) -> Val {
    fn floats(v: Val) -> Val {
        match v {
            Val::Int(i) => Val::Num(i as f64),
            Val::List(l) => Val::List(l.into_iter().map(floats).collect()),
            v => v,
        }
    }
    let v = Val::from_json(x);
    if whole(k) { v } else { floats(v) }
}

fn put(v: &mut Vars, k: &str, x: impl Into<Val>) {
    match v.get_mut(k) {
        Some(o) => *o = x.into(),
        None => {
            v.insert(k.into(), x.into());
        }
    }
}
fn first(v: &Value) -> Option<&Value> {
    match v {
        Value::Array(a) => a.first(),
        v => Some(v),
    }
}
fn number(v: &Value) -> Option<f64> {
    match first(v)? {
        Value::Number(n) => n.as_f64(),
        Value::Bool(b) => Some(*b as i32 as f64),
        Value::String(s) if s.trim().ends_with('%') => None,
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}
fn num(m: &Raw, k: &str) -> Option<f64> {
    m.get(k).and_then(number)
}
fn text(m: &Raw, k: &str) -> String {
    m.get(k).and_then(first).and_then(Value::as_str).unwrap_or("").to_string()
}
fn len(m: &Raw, k: &str) -> usize {
    m.get(k).map_or(0, |v| v.as_array().map_or(1, Vec::len))
}

/// Preset values with the user's edits on top. A list keeps its per-extruder
/// entries unless the setting was changed.
fn merged(raw: &Raw, typed: Map<String, Value>) -> Raw {
    let mut m = raw.clone();
    m.retain(|k, _| !k.ends_with("_gcode"));
    for (k, t) in typed {
        if k.ends_with("_gcode") || k == "gcode_flavor" && m.contains_key(&k) {
            continue;
        }
        let same = match (m.get(&k), &t) {
            (None, _) => false,
            (Some(r), Value::String(s)) => first(r).and_then(Value::as_str) == Some(s),
            (Some(r), t) => matches!((number(r), number(t)), (Some(a), Some(b)) if (a - b).abs() < 1e-9),
        };
        if same {
            continue;
        }
        let v = match m.get(&k) {
            Some(Value::Array(a)) => Value::Array(vec![t; a.len().max(1)]),
            _ => t,
        };
        m.insert(k, v);
    }
    m
}

/// Index of an extruder's entry in a printer list. Machines with several nozzle
/// variants per extruder list them all and name the extruder of each.
fn printer_at<'a>(p: &'a Raw, k: &str, extruder: usize) -> Option<&'a Value> {
    match p.get(k)? {
        Value::Array(a) => {
            let i = match p.get("printer_extruder_id") {
                Some(Value::Array(ids)) if ids.len() == a.len() => ids.iter().position(|x| number(x) == Some(extruder as f64 + 1.0)).unwrap_or(0),
                _ => extruder,
            };
            a.get(i).or(a.first())
        }
        v => Some(v),
    }
}

fn nozzles(printer: &Preset<Printer>) -> usize {
    len(&printer.raw, "nozzle_diameter").max(1)
}

/// 0-based extruder that prints a 1-based slot.
pub fn extruder_of(printer: &Preset<Printer>, process: &Preset<Process>, slot: u8) -> usize {
    let n = nozzles(printer);
    let i = slot.max(1) as usize - 1;
    if n == 1 {
        return 0;
    }
    if let Some(m) = process.raw.get("filament_map").and_then(Value::as_array).and_then(|a| a.get(i)).and_then(number) {
        return (m as usize).clamp(1, n) - 1;
    }
    // Bambu dual-nozzle machines feed any slot to either nozzle; others own one filament per tool.
    if printer.settings.is_bambu() { 0 } else { i % n }
}

fn slot<'a>(filaments: &'a [Preset<Filament>], s: u8) -> Option<&'a Preset<Filament>> {
    filaments.get((s as usize).saturating_sub(1)).or(filaments.first())
}

/// Purge volume in mm³ for a change between two slots of one nozzle.
pub fn flush_volume(printer: &Preset<Printer>, process: &Preset<Process>, filaments: &[Preset<Filament>], from: u8, to: u8) -> f64 {
    if from == to || extruder_of(printer, process, from) != extruder_of(printer, process, to) {
        return 0.0;
    }
    let n = filaments.len();
    let k = process.settings.flush_multiplier;
    // Filament the printer pulls back after cutting does not need purging.
    let saved = num(&printer.raw, "grab_length").unwrap_or(0.0) * 2.4;
    if let Some(a) = process.raw.get("flush_volumes_matrix").and_then(Value::as_array).filter(|a| a.len() == n * n) {
        return a[(from as usize - 1) * n + to as usize - 1].as_str().and_then(|s| s.parse::<f64>().ok()).map_or(0.0, |x| (x * k - saved).max(0.0));
    }
    let rgb = |s: u8| {
        let c = slot(filaments, s).map_or("", |f| f.settings.filament_colour.as_str());
        let c = c.trim_start_matches('#').get(..6).and_then(|c| u32::from_str_radix(c, 16).ok()).unwrap_or(0x808080);
        [16, 8, 0].map(|b| (c >> b & 255) as f64 / 255.0)
    };
    let luma = |c: [f64; 3]| 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2];
    let (a, b) = (rgb(from), rgb(to));
    let light = luma(b) - luma(a);
    let hue = (0..3).map(|i| (b[i] - a[i] - light).powi(2)).sum::<f64>().sqrt();
    // Dark residue shows in light filament far more than the reverse.
    let base = num(&printer.raw, "nozzle_volume").unwrap_or(0.0).clamp(90.0, 200.0);
    ((base + 420.0 * light.max(0.0) + 60.0 * (-light).max(0.0) + 160.0 * hue) * k - saved).max(0.0)
}

fn area(f: &Filament) -> f64 {
    std::f64::consts::PI * (f.filament_diameter / 2.0).powi(2)
}

fn outer_wall_flow(printer: &Printer, p: &Process, f: &Filament) -> f64 {
    let w = [p.outer_wall_line_width, p.line_width].into_iter().find(|w| *w > 0.0).unwrap_or(printer.nozzle_diameter * 1.125);
    let h = p.layer_height;
    // Bead cross-section: a rectangle with semicircular ends.
    let bead = if w > h { h * (w - h * (1.0 - std::f64::consts::FRAC_PI_4)) } else { std::f64::consts::FRAC_PI_4 * w * h };
    (bead * p.outer_wall_speed).min(f.filament_max_volumetric_speed)
}

/// Softening point on the scale printer profiles use, which is lower than data sheets.
fn softening(kind: &str) -> i64 {
    let k = kind.to_uppercase();
    match () {
        _ if k.starts_with("PLA") || k.starts_with("PVA") => 45,
        _ if k.starts_with("TPU") || k.starts_with("TPE") => 30,
        _ if k.starts_with("PET") && !k.starts_with("PET-") || k.starts_with("PCTG") => 70,
        _ => crate::materials::by_kind(kind).softening,
    }
}

fn is_support(f: &Preset<Filament>) -> bool {
    f.settings.filament_soluble || num(&f.raw, "filament_is_support") == Some(1.0)
}

pub fn base_vars(printer: &Preset<Printer>, process: &Preset<Process>, filaments: &[Preset<Filament>], f: &PrintFacts) -> Vars {
    let mut v = Vars::new();
    let pr = merged(&printer.raw, printer.settings.to_map());
    let pc = merged(&process.raw, process.settings.to_map());
    let fl: Vec<Raw> = filaments
        .iter()
        .map(|x| {
            let mut m = merged(&x.raw, x.settings.to_map());
            for k in ["filament_retraction_length", "filament_retraction_speed", "filament_z_hop"] {
                if num(&m, k).is_some_and(|x| x < 0.0) {
                    m.shift_remove(k);
                }
            }
            m
        })
        .collect();
    let (n_ext, n_fil) = (nozzles(printer), filaments.len().max(1));
    for (k, d) in DEFAULTS {
        v.insert(k.to_string(), value(k, &Value::String(d.to_string())));
    }
    for (k, x) in pr.iter().chain(&pc) {
        v.insert(k.clone(), value(k, x));
    }
    // Filament values become one entry per slot.
    let mut keys: Vec<&String> = fl.iter().flat_map(|m| m.keys()).collect();
    keys.sort_unstable();
    keys.dedup();
    for k in keys {
        let fallback = v.get(k.as_str()).cloned();
        let l: Vec<Val> = fl
            .iter()
            .map(|m| m.get(k).and_then(first).map(|x| value(k, x)).or_else(|| fallback.clone()).unwrap_or(Val::Str(String::new())))
            .collect();
        v.insert(k.clone(), Val::List(l));
    }
    // Printer retraction values, replaced by the filament's where it sets one.
    for k in [
        "retraction_length",
        "retraction_speed",
        "deretraction_speed",
        "retraction_minimum_travel",
        "retract_length_toolchange",
        "retract_restart_extra",
        "retract_restart_extra_toolchange",
        "z_hop",
        "z_hop_types",
        "wipe",
        "wipe_distance",
        "retraction_distances_when_cut",
        "long_retractions_when_cut",
        "retraction_distances_when_ec",
        "long_retractions_when_ec",
    ] {
        let own = format!("filament_{k}");
        let l: Vec<Val> = (0..n_fil.max(n_ext))
            .filter_map(|i| {
                let set = fl.get(i).and_then(|m| m.get(&own)).and_then(first).filter(|x| x.as_str() != Some("nil"));
                let e = if i < n_fil { extruder_of(printer, process, i as u8 + 1) } else { i };
                set.or_else(|| printer_at(&pr, k, e)).map(|x| value(k, x))
            })
            .collect();
        if !l.is_empty() {
            v.insert(k.into(), Val::List(l));
        }
    }

    let per = |g: &dyn Fn(&Preset<Filament>, &Raw) -> Val| Val::List(filaments.iter().zip(&fl).map(|(a, b)| g(a, b)).collect());
    // Built-in filaments state one nozzle temperature instead of a range.
    for (k, d) in [("nozzle_temperature_range_low", -20), ("nozzle_temperature_range_high", 20), ("filament_tower_interface_print_temp", 0)] {
        let l = per(&|x, m| Val::Int(num(m, k).map_or(x.settings.nozzle_temperature + d, |t| t as i64)));
        put(&mut v, k, l);
    }
    for (alias, k) in [("retract_length", "retraction_length"), ("retract_speed", "retraction_speed")] {
        if let Some(x) = v.get(k).cloned() {
            put(&mut v, alias, x);
        }
    }

    let ints = |g: fn(&Filament) -> i64| Val::List(filaments.iter().map(|x| Val::Int(g(&x.settings))).collect());
    let used: Vec<u8> = if f.used.is_empty() { vec![f.initial.max(1)] } else { f.used.clone() };
    let used_f = || used.iter().filter_map(|s| slot(filaments, *s));

    put(&mut v, "bed_temperature", ints(|x| x.bed_temperature));
    for k in ["bed_temperature_initial_layer", "first_layer_bed_temperature"] {
        put(&mut v, k, ints(|x| x.bed_temperature_initial_layer));
    }
    // Built-in filaments have one bed temperature for every plate type.
    for plate in ["cool_plate", "eng_plate", "hot_plate", "textured_plate", "textured_cool_plate", "supertack_plate"] {
        for (k, g) in [(format!("{plate}_temp"), (|x| x.bed_temperature) as fn(&Filament) -> i64), (format!("{plate}_temp_initial_layer"), |x| x.bed_temperature_initial_layer)] {
            if fl.iter().any(|m| !m.contains_key(&k)) {
                let l = per(&|x, m| m.get(&k).map_or(Val::Int(g(&x.settings)), |t| value(&k, first(t).unwrap_or(t))));
                put(&mut v, &k, l);
            }
        }
    }
    let bed_of = |x: &Preset<Filament>| x.settings.bed_temperature_initial_layer;
    let single = if text(&pr, "bed_temperature_formula") == "by_highest_temp" { used_f().map(bed_of).max() } else { slot(filaments, f.initial).map(bed_of) };
    put(&mut v, "bed_temperature_initial_layer_single", single.unwrap_or(0));
    // Profiles that leave heating to the printer's own macros still pass the value on.
    let chamber = |x: &Preset<Filament>| match x.settings.chamber_temperature {
        0 if num(&x.raw, "activate_chamber_temp_control") == Some(0.0) => num(&x.raw, "chamber_temperature").or(num(&x.raw, "chamber_temperatures")).unwrap_or(0.0) as i64,
        t => t,
    };
    for k in ["chamber_temperature", "chamber_temperatures"] {
        put(&mut v, k, per(&|x, _| Val::Int(chamber(x))));
    }
    put(&mut v, "overall_chamber_temperature", used_f().map(chamber).max().unwrap_or(0));
    let glass = |x: &Preset<Filament>| num(&x.raw, "temperature_vitrification").map_or_else(|| softening(&x.settings.filament_type), |t| t as i64);
    put(&mut v, "temperature_vitrification", per(&|x, _| Val::Int(glass(x))));
    put(&mut v, "min_vitrification_temperature", used_f().map(glass).min().unwrap_or(100));

    put(&mut v, "flush_volumetric_speeds", per(&|x, m| Val::Num(num(m, "filament_flush_volumetric_speed").filter(|s| *s > 0.0).unwrap_or(x.settings.filament_max_volumetric_speed))));
    put(
        &mut v,
        "flush_temperatures",
        per(&|x, m| {
            let t = |k| num(m, k).filter(|t| *t > 0.0);
            Val::Int(t("filament_flush_temp").or(t("nozzle_temperature_range_high")).unwrap_or(x.settings.nozzle_temperature as f64) as i64)
        }),
    );
    let percent = |m: &Raw, k: &str| num(m, k).unwrap_or(0.0);
    put(&mut v, "during_print_exhaust_fan_speed_num", per(&|_, m| Val::Int((percent(m, "during_print_exhaust_fan_speed") / 100.0 * 255.0) as i64)));
    put(&mut v, "max_additional_fan", used_f().map(|x| percent(&x.raw, "additional_cooling_fan_speed")).fold(0.0, f64::max));
    put(&mut v, "is_all_bbl_filament", used_f().all(|x| text(&x.raw, "filament_vendor") == "Bambu Lab"));
    put(&mut v, "has_tpu_in_first_layer", used_f().any(|x| x.settings.filament_type.contains("TPU")));
    put(&mut v, "hold_chamber_temp_for_flat_print", false);

    let init = f.initial.max(1);
    let body = |s: &u8| slot(filaments, *s).is_some_and(|x| !is_support(x));
    let init_body = Some(init).filter(|s| body(s)).or_else(|| used.iter().copied().find(|s| body(s))).unwrap_or(init);
    for k in ["initial_tool", "initial_extruder", "initial_filament_id"] {
        put(&mut v, k, init as i64 - 1);
    }
    for k in ["initial_no_support_tool", "initial_no_support_extruder", "initial_no_support_filament_id"] {
        put(&mut v, k, init_body as i64 - 1);
    }
    let ext = |s: u8| extruder_of(printer, process, s);
    let bambu = printer.settings.is_bambu();
    // Bambu firmware takes -1 as "no hotend chosen by the slicer".
    let hotend = |s: u8| if bambu { -1 } else { ext(s) as i64 };
    put(&mut v, "initial_nozzle_id", ext(init) as i64);
    put(&mut v, "initial_no_support_hotend", hotend(init_body));
    put(&mut v, "num_extruders", n_ext as i64);
    let nozzle = v["nozzle_diameter"].clone();
    put(&mut v, "nozzle_diameter_at_nozzle_id", nozzle);
    let types = v.get("default_nozzle_volume_type").cloned().unwrap_or(Val::Str("Standard".into()));
    put(&mut v, "nozzle_volume_types", types.clone());
    let code = |t: &Val| Val::Int(matches!(t, Val::Str(s) if s == "High Flow") as i64);
    put(
        &mut v,
        "nozzle_volume_type",
        match &types {
            Val::List(l) => Val::List(l.iter().map(code).collect()),
            t => code(t),
        },
    );
    // Templates compare lift types by number.
    if let Some(Val::List(l)) = v.get_mut("z_hop_types") {
        for x in l {
            if let Val::Str(s) = x {
                *x = Val::Int(["Auto Lift", "Normal Lift", "Slope Lift", "Spiral Lift"].iter().position(|t| t == s).unwrap_or(0) as i64);
            }
        }
    }
    let ids = per(&|x, m| match text(m, "filament_id") {
        t if t.is_empty() => crate::threemf::filament_id(&x.settings.filament_type).into(),
        t => t.into(),
    });
    put(&mut v, "filament_ids", ids);
    put(&mut v, "filament_map", (1..=n_fil).map(|s| ext(s as u8) as i64 + 1).collect::<Vec<_>>());
    // Indexed by the number the firmware gives each nozzle.
    let physical = |e: usize| printer_at(&pr, "physical_extruder_map", e).and_then(number).map_or(e, |x| x as usize);
    let by_nozzle = |ok: &dyn Fn(u8) -> bool| {
        let mut l = vec![-1i64; n_ext.max(2)];
        for s in std::iter::once(init).chain(used.iter().copied()).filter(|s| ok(*s)) {
            let e = physical(ext(s));
            if e < l.len() && l[e] < 0 {
                l[e] = s as i64 - 1;
            }
        }
        l
    };
    let all = by_nozzle(&|_| true);
    let bodies = by_nozzle(&|s| body(&s));
    put(&mut v, "first_non_support_hotend", bodies.iter().enumerate().map(|(i, s)| if bambu || *s < 0 { -1 } else { i as i64 }).collect::<Vec<_>>());
    for k in ["first_filaments", "first_tools"] {
        put(&mut v, k, all.clone());
    }
    for k in ["first_non_support_filaments", "first_non_support_tools"] {
        put(&mut v, k, bodies.clone());
    }
    put(&mut v, "is_extruder_used", (0..256usize).map(|i| used.iter().any(|s| *s as usize == i + 1)).collect::<Vec<_>>());

    let pt = |v: &mut Vars, k: &str, x: f64, y: f64| put(v, k, vec![x, y]);
    let box3 = |v: &mut Vars, k: &str, b: &BBox2| {
        pt(v, &format!("{k}_min"), b.min.x, b.min.y);
        pt(v, &format!("{k}_max"), b.max.x, b.max.y);
        pt(v, &format!("{k}_size"), b.size().x, b.size().y);
    };
    box3(&mut v, "print_bed", &f.bed);
    box3(&mut v, "first_layer_print", &f.first_layer);
    let c = f.bbox.center();
    pt(&mut v, "first_layer_center_no_wipe_tower", c.x, c.y);
    put(&mut v, "in_head_wrap_detect_zone", false);

    // Bed mesh limited to the printed area.
    let point = |k: &str, d: f64| {
        let t = pr.get(k).map(|x| match x {
            Value::Array(a) => a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(","),
            x => x.as_str().unwrap_or("").to_string(),
        });
        let mut it = t.as_deref().unwrap_or("").split([',', 'x']).map(|x| x.trim().parse::<f64>().unwrap_or(d));
        (it.next().unwrap_or(d), it.next().unwrap_or(d))
    };
    let (lo, hi, dist) = (point("bed_mesh_min", -1e5), point("bed_mesh_max", 1e5), point("bed_mesh_probe_distance", 50.0));
    let m = num(&pr, "adaptive_bed_mesh_margin").unwrap_or(0.0);
    let min = p2((f.first_layer.min.x - m).max(lo.0).max(f.bed.min.x), (f.first_layer.min.y - m).max(lo.1).max(f.bed.min.y));
    let max = p2((f.first_layer.max.x + m).min(hi.0).min(f.bed.max.x), (f.first_layer.max.y + m).min(hi.1).min(f.bed.max.y));
    let count = |d: f64, s: f64| ((d.max(0.0) / s.max(1.0)).ceil() as i64 + 1).max(if printer.settings.gcode_flavor == "klipper" { 4 } else { 3 });
    pt(&mut v, "adaptive_bed_mesh_min", min.x, min.y);
    pt(&mut v, "adaptive_bed_mesh_max", max.x, max.y);
    put(&mut v, "bed_mesh_probe_count", vec![count(max.x - min.x, dist.0), count(max.y - min.y, dist.1)]);
    put(&mut v, "bed_mesh_algo", "bicubic");

    put(&mut v, "total_layer_count", f.layers as i64);
    put(&mut v, "max_print_z", f.max_z.ceil() as i64);
    put(&mut v, "max_print_height", printer.settings.printable_height);
    put(&mut v, "total_toolchanges", f.changes as i64);
    put(&mut v, "has_wipe_tower", f.has_prime_tower);
    put(&mut v, "has_wipe_tower_this_layer", f.has_prime_tower);
    put(&mut v, "first_layer_height", process.settings.initial_layer_print_height);
    put(&mut v, "filament_slots", printer.settings.filament_slots);
    put(&mut v, "color_change_mode", process.settings.color_change_mode.as_str());
    put(&mut v, "relative_e_axis", printer.settings.use_relative_e_distances);
    if let Some(x) = slot(filaments, init_body) {
        put(&mut v, "outer_wall_volumetric_speed", outer_wall_flow(&printer.settings, &process.settings, &x.settings));
    }

    put(&mut v, "timelapse_type", 0i64);
    put(&mut v, "has_timelapse_safe_pos", false);
    put(&mut v, "timelapse_pos_x", 0i64);
    put(&mut v, "timelapse_pos_y", 0i64);
    put(&mut v, "clear_to_x0", false);
    put(&mut v, "wipe_avoid_perimeter", false);
    put(&mut v, "wipe_avoid_pos_x", 110.0);
    put(&mut v, "is_prime_tower_interface", false);
    put(&mut v, "wipe_tower_center_pos_valid", false);
    put(&mut v, "wipe_tower_center_pos_x", 0.0);
    put(&mut v, "wipe_tower_center_pos_y", 0.0);
    // Path of the filament cutter along the bed's left edge.
    for (k, x, y) in [("1", 54.0, 0.0), ("2", 54.0, 0.0), ("3", 54.0, 245.0)] {
        put(&mut v, &format!("travel_point_{k}_x"), x);
        put(&mut v, &format!("travel_point_{k}_y"), y);
    }
    put(&mut v, "plate_name", "");
    put(&mut v, "printer_preset", text(&pr, "printer_settings_id"));
    put(&mut v, "print_preset", text(&pc, "print_settings_id"));
    put(&mut v, "input_filename", "");
    put(&mut v, "input_filename_base", "");
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    for (k, x) in ["year", "month", "day", "hour", "minute", "second"].into_iter().zip(utc(secs)) {
        put(&mut v, k, if k == "year" { x.to_string() } else { format!("{x:02}") });
    }

    update(&mut v, printer, process, filaments, f);
    v
}

/// Civil date and time from Unix seconds.
fn utc(s: i64) -> [i64; 6] {
    let (days, t) = (s.div_euclid(86400) + 719468, s.rem_euclid(86400));
    let era = days.div_euclid(146097);
    let doe = days.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    [yoe + era * 400 + (month <= 2) as i64, month, doy - (153 * mp + 2) / 5 + 1, t / 3600, t / 60 % 60, t % 60]
}

/// Refreshes what changes between layers and filament changes.
pub fn update(v: &mut Vars, printer: &Preset<Printer>, process: &Preset<Process>, filaments: &[Preset<Filament>], f: &PrintFacts) {
    let top = f.top_z.max(f.layer_z);
    let (cur, new) = (f.current.max(1), if f.next == 0 { f.current.max(1) } else { f.next });
    put(v, "layer_num", f.layer_num as i64);
    put(v, "layer_z", f.layer_z);
    for k in ["max_layer_z", "toolchange_z"] {
        put(v, k, top);
    }
    put(v, "x_after_toolchange", f.pos[0]);
    put(v, "y_after_toolchange", f.pos[1]);
    put(v, "z_after_toolchange", f.pos[2].max(top));
    put(v, "extruded_weight_total", f.extruded_g);
    put(v, "position", f.pos.to_vec());
    put(v, "zhop", (f.pos[2] - top).max(0.0));
    put(v, "e_retracted", vec![0.0; 256]);
    put(v, "e_restart_extra", vec![0.0; 256]);
    // Per-slot volume is only known before anything is printed.
    if f.extruded_g == 0.0 {
        put(v, "extruded_volume", vec![0.0; filaments.len().max(1)]);
    } else {
        v.remove("extruded_volume");
    }
    // Bed-slinger limit: the frame can only push so much mass.
    let limit = match printer.raw.get("machine_max_acceleration_y") {
        Some(Value::Array(a)) => a.iter().filter_map(number).fold(f64::INFINITY, f64::min),
        x => x.and_then(number).unwrap_or(f64::INFINITY),
    };
    let limit = if limit.is_finite() { limit } else { printer.settings.machine_max_acceleration_y };
    let mass = match (num(&printer.raw, "machine_max_force_Y"), num(&printer.raw, "machine_bed_mass_Y")) {
        (Some(n), Some(m)) if n > 0.0 && m > 0.0 => n * 1e6 / (m + f.extruded_g),
        _ => f64::INFINITY,
    };
    put(v, "curr_y_acceleration_limit", limit.min(mass));
    put(v, "toolchange_count", f.change_index as i64);

    let (ec, en) = (extruder_of(printer, process, cur), extruder_of(printer, process, new));
    let bambu = printer.settings.is_bambu();
    let hotend = |e: usize| if bambu { -1 } else { e as i64 };
    for k in ["current_extruder", "previous_extruder", "current_filament_id"] {
        put(v, k, cur as i64 - 1);
    }
    for k in ["next_extruder", "next_filament_id"] {
        put(v, k, new as i64 - 1);
    }
    put(v, "filament_extruder_id", ec as i64);
    put(v, "current_nozzle_id", ec as i64);
    put(v, "next_nozzle_id", en as i64);
    put(v, "current_hotend", hotend(ec));
    put(v, "next_hotend", hotend(en));
    let physical = |e: usize| printer_at(&printer.raw, "physical_extruder_map", e).and_then(number).map_or(e as i64, |x| x as i64);
    put(v, "curr_physical_extruder_id", physical(ec));
    put(v, "most_used_physical_extruder_id", physical(ec));

    let first_layer = f.layer_num == 0;
    let temp = |s: u8| slot(filaments, s).map_or(0, |x| if first_layer { x.settings.nozzle_temperature_initial_layer } else { x.settings.nozzle_temperature });
    put(v, "old_filament_temp", temp(cur));
    put(v, "new_filament_temp", temp(new));
    // During a change the incoming filament's entries hold the temperature it needs now.
    let changing = new != cur;
    let temps = |g: fn(&Filament) -> i64| -> Vec<i64> { filaments.iter().enumerate().map(|(i, x)| if changing && i + 1 == new as usize { temp(new) } else { g(&x.settings) }).collect() };
    for k in ["temperature", "nozzle_temperature"] {
        put(v, k, temps(|x| x.nozzle_temperature));
    }
    for k in ["first_layer_temperature", "nozzle_temperature_initial_layer"] {
        put(v, k, temps(|x| x.nozzle_temperature_initial_layer));
    }
    let feed = |s: u8| slot(filaments, s).map_or(100, |x| (x.settings.filament_max_volumetric_speed / area(&x.settings) * 60.0) as i64);
    put(v, "old_filament_e_feedrate", feed(cur));
    put(v, "new_filament_e_feedrate", feed(new));

    let at = |v: &Vars, k: &str, s: u8| match v.get(k) {
        Some(Val::List(l)) => l.get(s as usize - 1).or(l.first()).cloned(),
        x => x.cloned(),
    };
    for (k, s, from) in [
        ("old_retract_length", cur, "retraction_length"),
        ("new_retract_length", new, "retraction_length"),
        ("old_retract_length_toolchange", cur, "retract_length_toolchange"),
        ("new_retract_length_toolchange", new, "retract_length_toolchange"),
        ("new_extruder_retracted_length", new, "retraction_length"),
        ("long_retraction_when_cut", cur, "long_retractions_when_cut"),
        ("retraction_distance_when_cut", cur, "retraction_distances_when_cut"),
        ("long_retraction_when_ec", cur, "long_retractions_when_ec"),
        ("retraction_distance_when_ec", cur, "retraction_distances_when_ec"),
    ] {
        let x = at(v, from, s).unwrap_or(Val::Num(0.0));
        put(v, k, x);
    }

    // Purging is split into at most four strokes of about 135 mm³.
    let volume = if changing { flush_volume(printer, process, filaments, cur, new) } else { 0.0 };
    let length = slot(filaments, new).map_or(0.0, |x| volume / area(&x.settings));
    let strokes = if volume > 0.0 { ((volume / 135.0).round() as usize).clamp(1, 4) } else { 0 };
    put(v, "flush_length", length);
    for (i, k) in ["flush_length_1", "flush_length_2", "flush_length_3", "flush_length_4"].into_iter().enumerate() {
        put(v, k, if i < strokes { length / strokes as f64 } else { 0.0 });
    }
    put(v, "first_flush_volume", length / 2.0);
    put(v, "second_flush_volume", length / 2.0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::template::render;
    use serde_json::json;

    fn setup() -> (Preset<Printer>, Preset<Process>, Vec<Preset<Filament>>) {
        let raw = |v: Value| v.as_object().unwrap().clone();
        let mut f = Preset { settings: Filament::default(), raw: raw(json!({"filament_max_volumetric_speed": ["25"], "filament_is_support": ["0"]})) };
        f.settings.filament_max_volumetric_speed = 25.0;
        f.settings.filament_colour = "#101010".into();
        let mut g = f.clone();
        g.settings.filament_colour = "#F0F0F0".into();
        g.settings.nozzle_temperature += 15;
        (Preset { settings: Printer::default(), raw: raw(json!({"nozzle_diameter": ["0.4"], "grab_length": ["0"]})) }, Preset { settings: Process::default(), raw: Default::default() }, vec![f, g])
    }

    #[test]
    fn heights_clear_curved_layers() {
        let (p, q, f) = setup();
        let facts = PrintFacts { layer_num: 3, layer_z: 1.0, top_z: 2.5, pos: [5.0, 6.0, 1.0], ..Default::default() };
        let v = base_vars(&p, &q, &f, &facts);
        assert_eq!(render("[layer_z] [max_layer_z] [toolchange_z] [z_after_toolchange]", &v).unwrap(), "1 2.5 2.5 2.5");
    }

    #[test]
    fn whole_numbers_divide_as_the_setting_type() {
        let (p, q, f) = setup();
        let v = base_vars(&p, &q, &f, &PrintFacts::default());
        assert_eq!(render("{filament_max_volumetric_speed[0]/2} {nozzle_temperature[0]/1000}", &v).unwrap(), "12.5 0");
    }

    #[test]
    fn filament_change() {
        let (mut p, mut q, f) = setup();
        let mut facts = PrintFacts { used: vec![1, 2], layer_num: 4, layer_z: 1.0, next: 2, changes: 1, change_index: 1, ..Default::default() };
        let mut v = base_vars(&p, &q, &f, &facts);
        let r = |v: &Vars, s: &str| render(s, v).unwrap();
        assert_eq!(r(&v, "[previous_extruder][next_extruder] [toolchange_count]"), "01 1");
        assert_eq!(r(&v, "{new_filament_temp-old_filament_temp}"), "15");
        assert!(flush_volume(&p, &q, &f, 1, 2) > flush_volume(&p, &q, &f, 2, 1));
        q.raw.insert("flush_volumes_matrix".into(), json!(["0", "280", "600", "0"]));
        update(&mut v, &p, &q, &f, &facts);
        assert_eq!(r(&v, "{round(flush_length*24.053)} {flush_length_1 == flush_length_2} [flush_length_3]"), "2800 true 0");
        p.raw.insert("grab_length".into(), json!(["10"]));
        assert_eq!(flush_volume(&p, &q, &f, 1, 2), 256.0);
        (facts.current, facts.next) = (2, 2);
        update(&mut v, &p, &q, &f, &facts);
        assert_eq!(r(&v, "[flush_length] [current_extruder]"), "0 1");
    }
}
