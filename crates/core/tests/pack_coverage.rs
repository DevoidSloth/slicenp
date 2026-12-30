//! Checks every printer of `packs/orca.npack`. Skipped when the pack is absent.

use slicenp_core::geom::{p2, BBox2};
use slicenp_core::profiles::{Catalog, PrinterRef};
use slicenp_core::startvars::{base_vars, update, PrintFacts};
use slicenp_core::template::{render_keep, Vars};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Instant;

fn catalog() -> Option<Catalog> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packs");
    if !dir.join("orca.npack").exists() {
        eprintln!("packs/orca.npack is absent, skipping");
        return None;
    }
    let (c, errors) = Catalog::load(&[&dir]);
    assert!(errors.is_empty(), "{errors:?}");
    Some(c)
}
fn pack_printers(c: &Catalog) -> Vec<PrinterRef> {
    c.printers().into_iter().filter(|p| p.id.starts_with("orca/")).collect()
}

/// Names a template reads, in untaken branches too.
fn names(src: &str) -> Vec<String> {
    let word = regex_lite::Regex::new(r#""[^"]*"|=~\s*/[^/]*/|[A-Za-z_]\w*\s*\(?"#).unwrap();
    let local = regex_lite::Regex::new(r"(?:local|global)\s+(\w+)").unwrap();
    let own: Vec<&str> = local.captures_iter(src).map(|c| c.get(1).unwrap().as_str()).collect();
    const WORDS: [&str; 13] = ["if", "elsif", "else", "endif", "then", "and", "or", "not", "true", "false", "local", "global", "nil"];
    let mut out = vec![];
    for block in src.split('{').skip(1).filter_map(|b| b.split_once('}')).map(|b| b.0) {
        for w in word.find_iter(block).map(|m| m.as_str().trim()).filter(|w| !w.starts_with(['"', '=']) && !w.ends_with('(')) {
            if !WORDS.contains(&w) && !own.contains(&w) {
                out.push(w.to_string());
            }
        }
    }
    out
}

fn facts(bed: BBox2, slots: usize) -> PrintFacts {
    let c = bed.center();
    let b = BBox2 { min: c - p2(10.0, 10.0), max: c + p2(10.0, 10.0) };
    PrintFacts {
        bbox: b,
        first_layer: b,
        bed,
        layers: 100,
        max_z: 20.0,
        used: (1..=slots as u8).collect(),
        changes: slots - 1,
        ..PrintFacts::default()
    }
}

#[test]
fn every_printer_resolves() {
    let Some(c) = catalog() else { return };
    let t = Instant::now();
    let ps = pack_printers(&c);
    let first = t.elapsed();
    let t = Instant::now();
    c.printers();
    println!("{} printers, printers() {first:?} first, {:?} again", ps.len(), t.elapsed());
    assert!(ps.len() > 1200);
    let mut bad = vec![];
    let (mut tf, mut tp) = (std::time::Duration::ZERO, std::time::Duration::ZERO);
    let (mut worst_f, mut worst_p) = (tf, tp);
    for r in &ps {
        let p = c.printer(&r.id).unwrap().settings;
        let mut say = |m: String| bad.push(format!("{}: {m}", r.id));
        if !(50.0..=2100.0).contains(&p.bed_x) || !(50.0..=2100.0).contains(&p.bed_y) || !(50.0..=2500.0).contains(&p.printable_height) {
            say(format!("size {} x {} x {}", p.bed_x, p.bed_y, p.printable_height));
        }
        // The settings table stops at 3 mm; five pellet and food nozzles are larger.
        if !(0.1..=8.0).contains(&r.nozzle) || (p.nozzle_diameter - r.nozzle.min(3.0)).abs() > 1e-9 {
            say(format!("nozzle {} listed {}", p.nozzle_diameter, r.nozzle));
        }
        if p.max_layer_height <= p.min_layer_height || p.max_layer_height > p.nozzle_diameter * 1.01 {
            say(format!("layer heights {}..{} nozzle {}", p.min_layer_height, p.max_layer_height, p.nozzle_diameter));
        }
        if r.model.is_empty() || r.vendor.is_empty() {
            say("no model name".into());
        }
        let t = Instant::now();
        let f: Vec<_> = c.filaments(&r.id).into_iter().filter(|f| f.id.starts_with("orca/")).collect();
        worst_f = worst_f.max(t.elapsed());
        tf += t.elapsed();
        let t = Instant::now();
        let q: Vec<_> = c.processes(&r.id).into_iter().filter(|f| f.id.starts_with("orca/")).collect();
        worst_p = worst_p.max(t.elapsed());
        tp += t.elapsed();
        if f.is_empty() {
            say("no filament".into());
        }
        if f.iter().filter(|f| f.default).count() != 1 {
            say(format!("{} default filaments", f.iter().filter(|f| f.default).count()));
        }
        if q.is_empty() {
            say("no process".into());
        }
        if q.iter().filter(|q| q.default).count() != 1 {
            say(format!("{} default processes", q.iter().filter(|q| q.default).count()));
        }
    }
    println!("filaments() mean {:?} worst {worst_f:?}; processes() mean {:?} worst {worst_p:?}", tf / ps.len() as u32, tp / ps.len() as u32);
    bad.iter().for_each(|b| println!("{b}"));
    assert!(bad.is_empty(), "{} problems", bad.len());
}

#[test]
fn every_template_renders() {
    let Some(c) = catalog() else { return };
    let mut bad: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut count = 0;
    let ps = pack_printers(&c);
    for r in &ps {
        let printer = c.printer(&r.id).unwrap();
        let q = c.processes(&r.id);
        let q = q.iter().find(|q| q.default).or(q.first()).unwrap();
        let process = c.process(&q.id, &printer.settings).unwrap();
        let fl = c.filaments(&r.id);
        let pick = fl.iter().find(|f| f.default).or(fl.first()).unwrap();
        let p = &printer.settings;
        let one = c.filament(&pick.id, &p.curr_bed_type).unwrap();
        let bed = BBox2 { min: p2(p.bed_origin_x, p.bed_origin_y), max: p2(p.bed_origin_x + p.bed_x, p.bed_origin_y + p.bed_y) };
        for n in [1, 2] {
            let filaments = vec![one.clone(); n];
            let mut f = facts(bed, n);
            let mut v = base_vars(&printer, &process, &filaments, &f);
            let mut go = |v: &mut Vars, name: &str, src: &str| {
                count += 1;
                for w in names(src).into_iter().filter(|w| !v.contains_key(w)) {
                    bad.entry(format!("{name}: '{w}' is unknown in some branch")).or_default().push(r.id.clone());
                }
                let e = match render_keep(src, v) {
                    Err(e) => e.to_string(),
                    Ok(o) => match o.lines().map(|l| l.split(';').next().unwrap()).find(|l| (l.starts_with('G') || l.starts_with('M')) && (l.contains(['{', '}', '[', ']']) || l.contains("Snil"))) {
                        Some(l) => format!("left in output: {l}"),
                        None => return,
                    },
                };
                bad.entry(format!("{name}: {}", e.split(": ").last().unwrap())).or_default().push(format!("{} ({n})", r.id));
            };
            go(&mut v, "start", &p.machine_start_gcode);
            for x in &filaments {
                go(&mut v, "filament_start", &x.settings.filament_start_gcode);
            }
            (f.layer_num, f.layer_z, f.top_z) = (9, 2.0, 2.5);
            update(&mut v, &printer, &process, &filaments, &f);
            go(&mut v, "before_layer", &p.before_layer_change_gcode);
            go(&mut v, "layer", &p.layer_change_gcode);
            go(&mut v, "pause", &p.machine_pause_gcode);
            if n == 2 {
                f.next = 2;
                update(&mut v, &printer, &process, &filaments, &f);
                go(&mut v, "change", &p.change_filament_gcode);
                (f.current, f.next) = (2, 0);
            }
            (f.layer_num, f.layer_z, f.top_z) = (99, 20.0, 20.0);
            update(&mut v, &printer, &process, &filaments, &f);
            go(&mut v, "filament_end", &one.settings.filament_end_gcode);
            go(&mut v, "end", &p.machine_end_gcode);
        }
    }
    println!("{count} templates for {} printers", ps.len());
    for (e, l) in &bad {
        println!("{:5} {e}   {}", l.len(), l[..l.len().min(3)].join(" | "));
    }
    assert!(bad.is_empty(), "{} kinds of failure", bad.len());
}
