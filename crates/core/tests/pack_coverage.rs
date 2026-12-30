//! Checks every printer of `packs/orca.npack`. Skipped when the pack is absent.

use serde_json::json;
use slicenp_core::geom::{p2, BBox2};
use slicenp_core::profiles::{Catalog, PrinterRef};
use slicenp_core::session::Session;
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
        let pause = p.machine_pause_gcode.as_str();
        if p.is_bambu() != (r.vendor == "Bambu Lab") || (pause == "M400 U1") != p.is_bambu() || pause.is_empty() {
            say(format!("pause command {pause:?}"));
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
        let builtin = c.filament("native/filament/PLA", &p.curr_bed_type).unwrap();
        let balanced = c.process("native/process/Balanced", p).unwrap();
        for (n, one, process) in [(1, &one, &process), (2, &one, &process), (2, &builtin, &balanced)] {
            let filaments = vec![one.clone(); n];
            let mut f = facts(bed, n);
            let mut v = base_vars(&printer, process, &filaments, &f);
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
            update(&mut v, &printer, process, &filaments, &f);
            go(&mut v, "before_layer", &p.before_layer_change_gcode);
            go(&mut v, "layer", &p.layer_change_gcode);
            go(&mut v, "pause", &p.machine_pause_gcode);
            if n == 2 {
                (f.next, f.change_index) = (2, 1);
                update(&mut v, &printer, process, &filaments, &f);
                go(&mut v, "change", &p.change_filament_gcode);
                (f.current, f.next) = (2, 0);
            }
            (f.layer_num, f.layer_z, f.top_z) = (99, 20.0, 20.0);
            update(&mut v, &printer, process, &filaments, &f);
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

/// ASCII STL of a cube.
fn cube(size: f64) -> String {
    let q = |a: [f64; 3], b: [f64; 3], c: [f64; 3], d: [f64; 3]| [[a, b, c], [a, c, d]];
    let (o, s) = (0.0, size);
    let faces = [
        q([o, o, o], [o, s, o], [s, s, o], [s, o, o]),
        q([o, o, s], [s, o, s], [s, s, s], [o, s, s]),
        q([o, o, o], [s, o, o], [s, o, s], [o, o, s]),
        q([o, s, o], [o, s, s], [s, s, s], [s, s, o]),
        q([o, o, o], [o, o, s], [o, s, s], [o, s, o]),
        q([s, o, o], [s, s, o], [s, s, s], [s, o, s]),
    ];
    let mut out = String::from("solid cube\n");
    for t in faces.iter().flatten() {
        out += "facet normal 0 0 0\nouter loop\n";
        t.iter().for_each(|v| out += &format!("vertex {} {} {}\n", v[0], v[1], v[2]));
        out += "endloop\nendfacet\n";
    }
    out + "endsolid cube\n"
}

fn inside(poly: &[(f64, f64)], x: f64, y: f64) -> bool {
    let n = poly.len();
    (0..n).filter(|&i| {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        (a.1 > y) != (b.1 > y) && x < a.0 + (y - a.1) / (b.1 - a.1) * (b.0 - a.0)
    }).count() % 2 == 1
}

/// First XY path in the sliced body that leaves the bed or enters its excluded area.
/// Lines that come from the printer's own templates are skipped.
fn off_limits(g: &str, p: &serde_json::Value) -> Option<String> {
    let f = |k: &str| p[k].as_f64().unwrap();
    let (x0, y0, w, h) = (f("bed_origin_x"), f("bed_origin_y"), f("bed_x"), f("bed_y"));
    let round = p["bed_round"] == true;
    let exclude: Vec<(f64, f64)> = p["bed_exclude_area"].as_str().unwrap().split(',').filter_map(|q| q.split_once('x')).filter_map(|(a, b)| Some((a.trim().parse().ok()?, b.trim().parse().ok()?))).collect();
    let bad = |x: f64, y: f64| {
        let out = if round { ((x - x0 - w / 2.0) / (w / 2.0)).hypot((y - y0 - h / 2.0) / (h / 2.0)) > 1.0 + 1e-3 } else { x < x0 - 0.01 || x > x0 + w + 0.01 || y < y0 - 0.01 || y > y0 + h + 0.01 };
        out || exclude.len() > 2 && inside(&exclude, x, y)
    };
    let is_move = |l: &str| ["G0 ", "G1 ", "G2 ", "G3 "].iter().any(|c| l.starts_with(c));
    let own: Vec<&str> = ["before_layer_change_gcode", "layer_change_gcode", "machine_pause_gcode"]
        .iter()
        .flat_map(|k| p[*k].as_str().unwrap().lines())
        .filter(|l| l.split(';').next().unwrap().contains(['X', 'Y']))
        .map(|l| l.trim().split(['{', '[']).next().unwrap())
        .filter(|l| is_move(l))
        .collect();
    let body = g.split_once("; MACHINE_START_GCODE_END").unwrap().1.split("; MACHINE_END_GCODE_START").next().unwrap();
    let mut last: Option<(f64, f64)> = None;
    let mut moves = 0;
    for l in body.lines().filter(|l| is_move(l)) {
        if own.iter().any(|o| l.starts_with(o)) {
            last = None;
            continue;
        }
        let word = |c: char| l.split(';').next().unwrap().split_whitespace().find_map(|t| t.strip_prefix(c)?.parse::<f64>().ok());
        let (x, y) = match (word('X').or(last.map(|q| q.0)), word('Y').or(last.map(|q| q.1))) {
            (Some(x), Some(y)) => (x, y),
            (None, None) => continue,
            _ => return Some(format!("{l:?} moves one axis from an unknown position")),
        };
        moves += 1;
        let from = last.unwrap_or((x, y));
        let n = ((x - from.0).hypot(y - from.1)).ceil().max(1.0) as usize;
        if (0..=n).any(|i| bad(from.0 + (x - from.0) * i as f64 / n as f64, from.1 + (y - from.1) * i as f64 / n as f64)) {
            return Some(format!("{l:?} from {from:?} leaves the usable bed"));
        }
        last = Some((x, y));
    }
    (moves < 100).then(|| format!("only {moves} moves found"))
}

/// Slices a cube with a manual pause on one printer of every vendor and one for
/// every excluded bed area.
#[test]
fn printers_slice_end_to_end() {
    let Some(c) = catalog() else { return };
    let all = pack_printers(&c);
    let must = ["P1S 0.4", "A1 mini 0.4", "X1 Carbon 0.4", "H2D 0.4", "Prusa MK4 0.4", "Voron 2.4 350 0.4", "Ender-3 V3 KE 0.4", "INDX 4T"];
    let mut ids: Vec<String> = must.iter().filter_map(|m| all.iter().find(|p| p.id.contains(m))).map(|p| p.id.clone()).collect();
    let mut seen = std::collections::HashSet::new();
    ids.extend(all.iter().filter(|p| seen.insert(p.vendor.clone())).map(|p| p.id.clone()));
    let mut areas = std::collections::HashSet::new();
    let mut round = 0;
    for r in &all {
        let p = c.printer(&r.id).unwrap().settings;
        if p.bed_exclude_area.matches('x').count() > 2 && areas.insert(p.bed_exclude_area.clone()) || p.bed_round && { round += 1; round <= 6 } {
            ids.push(r.id.clone());
        }
    }
    ids.sort();
    ids.dedup();
    let stl = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, cube(8.0));
    let mut bad = vec![];
    for id in &ids {
        let s = Session::new(vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packs")]);
        let run = || -> slicenp_core::Result<Vec<String>> {
            let p = &s.call("project.set", json!({"printer": id}))?["resolved"]["printer"];
            let g = |k: &str| p[k].as_f64().unwrap();
            let (lo, size) = ([g("bed_origin_x"), g("bed_origin_y"), 0.0], [g("bed_x"), g("bed_y"), g("printable_height")]);
            s.call("model.load", json!({"name": "cube.stl", "data": stl}))?;
            s.call("project.set", json!({"changes": [{"z": 4.0, "pause": true}]}))?;
            let sum = s.call("slice.run", json!({}))?;
            let mut e = vec![];
            if sum["can_export"] != true || sum["manual_pauses"] != 1 {
                e.push(format!("can_export {}, pauses {}", sum["can_export"], sum["manual_pauses"]));
            }
            let v = s.call("slice.preview", json!({}))?;
            let raw = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, v["end"].as_str().unwrap()).unwrap();
            let xyz: Vec<f64> = raw.chunks(4).map(|b| f32::from_le_bytes(b.try_into().unwrap()) as f64).collect();
            assert!(xyz.len() > 300);
            if let Some(q) = xyz.chunks(3).find(|q| (0..3).any(|k| q[k] < lo[k] - 0.01 || q[k] > lo[k] + size[k] + 0.01)) {
                e.push(format!("move to {q:?} outside {lo:?} + {size:?}"));
            }
            let out = std::env::temp_dir().join(format!("slicenp-pack-{}.gcode", std::process::id()));
            s.call("slice.export", json!({"path": out.to_str().unwrap()}))?;
            let g = std::fs::read_to_string(&out)?;
            std::fs::remove_file(&out)?;
            e.extend(off_limits(&g, p));
            let pause = p["machine_pause_gcode"].as_str().unwrap().lines().last().unwrap().to_string();
            if !g.split_once("; PAUSE_PRINTING").is_some_and(|x| x.1.lines().take(8).any(|l| l == pause)) {
                e.push(format!("no {pause:?} after the pause marker"));
            }
            Ok(e)
        };
        let e = run().unwrap_or_else(|e| vec![e.to_string()]);
        bad.extend(e.into_iter().map(|e| format!("{id}: {e}")));
    }
    println!("{} printers sliced, {} excluded areas, {} problems", ids.len(), areas.len(), bad.len());
    bad.iter().for_each(|b| println!("{b}"));
    assert!(bad.is_empty(), "{} problems", bad.len());
}
