//! slicenp: command line, development HTTP server and MCP server.

mod http;
mod mcp;
mod packs;

use serde_json::{json, Map, Value};
use slicenp_core::session::Session;
use std::path::PathBuf;

const HELP: &str = "\
SliceNP - non-planar slicer with strength analysis

USAGE
  slicenp slice <model>... -o <out.gcode|out.gcode.3mf> [options]
  slicenp analyze <model> --fix <pick> --load <pick>:<fx,fy,fz> [options]
  slicenp sweep   <model> --fix <pick> --load <pick>:<fx,fy,fz> [--angles 0,10,20] [options]
  slicenp optimize <model> --fix <pick> --load <pick>:<fx,fy,fz> [-o <out>] [options]
  slicenp printers [text]        List printers
  slicenp filaments [text]       List filaments for --printer
  slicenp settings [text]        List settings
  slicenp serve [--port 7878] [--root app/dist]
  slicenp mcp                    MCP server on stdio, for AI models
  slicenp packs build --from <profiles dir> --name <name> --license <id> --out <file.npack>
  slicenp packs list

OPTIONS
  --printer <text>     Printer, e.g. \"P1S 0.4\" (default: Bambu Lab P1S 0.4)
  --filament <text>    Repeat for more slots
  --process <text>     Quality preset, e.g. Balanced, Strong
  --set <key=value>    Any setting; prefix filament.N. for slot N
  --change <z=slot>    Switch filament at a height; <z=pause> pauses
  --rotate <x,y,z>     Degrees
  --auto-orient
  --image <file.png>   Render the toolpaths
  --packs <dir>        Extra profile pack folder
  --json               Machine-readable output

PICKS
  -z +z -x +x -y +y              a whole side of the part
  box:x0,y0,z0,x1,y1,z1          surface inside a box, plate coordinates
  sphere:x,y,z,r

LOADS
  Loads act together. End one with @<number> to put it in its own load case,
  e.g. --load +x:0,0,-80@1 --load +x:0,50,0@2. The worst case counts.
";

/// Shared with the desktop app.
fn config_dir() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("SLICENP_CONFIG_DIR").filter(|d| !d.is_empty()) {
        return Some(d.into());
    }
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support"))
    } else {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config"))
    };
    base.map(|d| d.join("com.slicenp.app"))
}

pub fn pack_dirs(extra: Option<&str>) -> Vec<PathBuf> {
    let mut v = vec![PathBuf::from("packs")];
    if let Some(d) = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.join("packs"))) {
        v.push(d);
    }
    v.extend(config_dir().map(|d| d.join("packs")));
    v.extend(extra.map(PathBuf::from));
    v
}

#[derive(Default)]
struct Args {
    pos: Vec<String>,
    opt: Vec<(String, String)>,
}
impl Args {
    fn parse(a: &[String]) -> Result<Args, String> {
        let mut r = Args::default();
        let mut it = a.iter();
        while let Some(x) = it.next() {
            let k = if x == "-o" { "out" } else { x.strip_prefix("--").unwrap_or("") };
            if k.is_empty() {
                r.pos.push(x.clone());
            } else if matches!(k, "json" | "auto-orient") {
                r.opt.push((k.into(), "1".into()));
            } else {
                r.opt.push((k.into(), it.next().ok_or(format!("--{k} needs a value"))?.clone()));
            }
        }
        const KNOWN: [&str; 19] = [
            "out", "json", "auto-orient", "printer", "filament", "process", "set", "change", "rotate", "image", "packs", "fix", "load", "angles", "port", "root", "voxel", "view", "azimuths",
        ];
        match r.opt.iter().find(|o| !KNOWN.contains(&o.0.as_str())) {
            Some(o) => Err(format!("Unknown option --{}. Run 'slicenp help'.", o.0)),
            None => Ok(r),
        }
    }
    fn get(&self, k: &str) -> Option<&str> {
        self.opt.iter().find(|o| o.0 == k).map(|o| o.1.as_str())
    }
    fn all<'a>(&'a self, k: &'a str) -> impl Iterator<Item = &'a str> {
        self.opt.iter().filter(move |o| o.0 == k).map(|o| o.1.as_str())
    }
}

fn nums(s: &str) -> Result<Vec<f64>, String> {
    s.split(',').map(|x| x.trim().parse().map_err(|_| format!("'{x}' is not a number"))).collect()
}

/// Best match for every word in `q`; exact names win, then the shortest.
pub fn find(list: &Value, q: &str) -> Result<String, String> {
    let words: Vec<String> = q.to_lowercase().split_whitespace().map(String::from).collect();
    let mut hits: Vec<(&str, &str)> = list
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| Some((x["id"].as_str()?, x["name"].as_str()?)))
        .filter(|(id, n)| *id == q || {
            let l = n.to_lowercase();
            words.iter().all(|w| l.contains(w.as_str()))
        })
        .collect();
    // A printer without a nozzle size means the 0.4 mm version.
    hits.sort_by_key(|(id, n)| (*id != q, !n.eq_ignore_ascii_case(q), !n.contains("0.4") && !q.contains("0."), n.len(), id.starts_with("native/")));
    hits.first().map(|h| h.0.to_string()).ok_or(format!("Nothing matches '{q}'."))
}

fn pick(s: &str) -> Result<Value, String> {
    if let Some(b) = s.strip_prefix("box:") {
        let n = nums(b)?;
        if n.len() == 6 {
            return Ok(json!({"box": {"min": n[..3], "max": n[3..]}}));
        }
    } else if let Some(b) = s.strip_prefix("sphere:") {
        let n = nums(b)?;
        if n.len() == 4 {
            return Ok(json!({"sphere": {"center": n[..3], "radius": n[3]}}));
        }
    } else if matches!(s, "+x" | "-x" | "+y" | "-y" | "+z" | "-z") {
        return Ok(json!({"face": s}));
    }
    Err(format!("'{s}' is not a valid pick. Run 'slicenp help'."))
}

fn configure(s: &Session, a: &Args) -> Result<(), String> {
    let call = |m: &str, p: Value| s.call(m, p).map_err(|e| e.to_string());
    if let Some(q) = a.get("printer") {
        let id = find(&call("catalog.printers", json!({}))?, q)?;
        call("project.set", json!({"printer": id}))?;
    }
    let pr = call("project.get", json!({}))?["printer"].clone();
    if let Some(q) = a.get("process") {
        let id = find(&call("catalog.processes", json!({"printer": pr}))?, q)?;
        call("project.set", json!({"process": id}))?;
    }
    let fs: Vec<&str> = a.all("filament").collect();
    if !fs.is_empty() {
        let l = call("catalog.filaments", json!({"printer": pr}))?;
        let ids = fs.iter().map(|q| find(&l, q)).collect::<Result<Vec<_>, _>>()?;
        call("project.set", json!({"filaments": ids}))?;
    }
    let defs = call("settings.defs", json!({}))?;
    let has = |sec: &str, k: &str| defs[sec].as_array().is_some_and(|d| d.iter().any(|x| x["key"] == k));
    let (mut p, mut q, mut f): (Map<String, Value>, Map<String, Value>, Vec<Map<String, Value>>) = Default::default();
    for kv in a.all("set") {
        let (k, v) = kv.split_once('=').ok_or(format!("--set {kv}: use key=value"))?;
        let (slot, k) = match k.strip_prefix("filament.").and_then(|r| r.split_once('.')) {
            Some((n, k)) => (n.parse::<usize>().ok().filter(|n| (1..=64).contains(n)).ok_or("filament.N: N must be 1 or more")?, k),
            None => (1, k),
        };
        if has("process", k) {
            p.insert(k.into(), json!(v));
        } else if has("printer", k) {
            q.insert(k.into(), json!(v));
        } else if has("filament", k) {
            f.resize(f.len().max(slot), Map::new());
            f[slot - 1].insert(k.into(), json!(v));
        } else {
            return Err(format!("There is no setting '{k}'. Try 'slicenp settings {k}'."));
        }
    }
    call("project.set", json!({"overrides": {"process": p, "printer": q, "filaments": f}}))?;
    let ch = a
        .all("change")
        .map(|c| {
            let (z, s) = c.split_once('=').ok_or(format!("--change {c}: use z=slot or z=pause"))?;
            let z: f64 = z.parse().map_err(|_| format!("'{z}' is not a height"))?;
            Ok(if s == "pause" { json!({"z": z, "pause": true}) } else { json!({"z": z, "slot": s.parse::<u8>().map_err(|_| format!("'{s}' is not a slot"))?}) })
        })
        .collect::<Result<Vec<_>, String>>()?;
    call("project.set", json!({"changes": ch}))?;
    Ok(())
}

fn load(s: &Session, a: &Args) -> Result<(), String> {
    if a.pos.is_empty() {
        return Err("Give at least one model file.".into());
    }
    for f in &a.pos {
        for o in s.call("model.load", json!({"path": f})).map_err(|e| e.to_string())?.as_array().into_iter().flatten() {
            let id = o["id"].clone();
            if let Some(r) = a.get("rotate") {
                let mut t = o["transform"].clone();
                t["rotate"] = json!(nums(r)?);
                s.call("model.update", json!({"id": id, "transform": t})).map_err(|e| e.to_string())?;
            }
            if a.get("auto-orient").is_some() {
                s.call("model.orient", json!({"id": id})).map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(())
}

fn finish(s: &Session, a: &Args) -> Result<Value, String> {
    let sum = s.call("slice.run", json!({})).map_err(|e| e.to_string())?;
    if let Some(p) = a.get("image") {
        let v = s.call("slice.image", json!({"view": a.get("view").unwrap_or("iso")})).map_err(|e| e.to_string())?;
        use base64::Engine;
        let d = base64::engine::general_purpose::STANDARD.decode(v["data"].as_str().unwrap_or("")).map_err(|e| e.to_string())?;
        std::fs::write(p, d).map_err(|e| e.to_string())?;
    }
    if let Some(o) = a.get("out") {
        s.call("slice.export", json!({"path": o})).map_err(|e| e.to_string())?;
    }
    Ok(sum)
}

fn show_summary(v: &Value) {
    let t = v["time_s"].as_f64().unwrap_or(0.0) as u64;
    println!("Layers {}   time {}h {:02}m   changes {}   manual stops {}", v["layers"], t / 3600, t / 60 % 60, v["changes"], v["manual_pauses"]);
    for f in v["filament"].as_array().into_iter().flatten() {
        println!("Slot {}: {:.1} g, {:.2} m", f["slot"], f["g"].as_f64().unwrap_or(0.0), f["mm"].as_f64().unwrap_or(0.0) / 1000.0);
    }
    println!("Layer shape {}   steepest slope {:.1} deg", v["field"]["mode"].as_str().unwrap_or(""), v["field"]["max_slope_deg"].as_f64().unwrap_or(0.0));
    v["warnings"].as_array().into_iter().flatten().for_each(|w| println!("Warning: {}", w.as_str().unwrap_or("")));
}

fn run() -> Result<(), String> {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let cmd = argv.first().map_or("help", |s| s.as_str());
    let rest = argv.get(1..).unwrap_or(&[]);
    if cmd == "packs" && rest.first().is_some_and(|x| x == "build") {
        return packs::run(&rest[1..]);
    }
    if matches!(cmd, "help" | "--help" | "-h") {
        print!("{HELP}");
        return Ok(());
    }
    if matches!(cmd, "version" | "--version" | "-V") {
        println!("slicenp {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let a = Args::parse(rest)?;
    let s = Session::with_user(pack_dirs(a.get("packs")), config_dir().map(|d| d.join("presets")));
    s.pack_errors.iter().for_each(|e| eprintln!("Profile pack skipped: {e}"));
    let json_out = a.get("json").is_some();
    let call = |m: &str, p: Value| s.call(m, p).map_err(|e| e.to_string());
    match cmd {
        "mcp" => mcp::run(s).map_err(|e| e.to_string()),
        "serve" => http::run(s, a.get("port").unwrap_or("7878").parse().map_err(|_| "Bad port")?, a.get("root").unwrap_or("app/dist")).map_err(|e| e.to_string()),
        "packs" => {
            println!("{}", serde_json::to_string_pretty(&call("catalog.packs", json!({}))?).unwrap_or_default());
            Ok(())
        }
        "printers" | "filaments" | "settings" => {
            configure(&s, &a)?;
            let q = a.pos.join(" ").to_lowercase();
            let l = match cmd {
                "printers" => call("catalog.printers", json!({}))?,
                "filaments" => call("catalog.filaments", json!({"printer": call("project.get", json!({}))?["printer"]}))?,
                _ => {
                    let d = call("settings.defs", json!({}))?;
                    json!(["process", "filament", "printer"].iter().flat_map(|k| d[*k].as_array().cloned().unwrap_or_default()).collect::<Vec<_>>())
                }
            };
            let hits: Vec<&Value> = l
                .as_array()
                .into_iter()
                .flatten()
                .filter(|x| {
                    let t = format!("{} {} {}", x["name"].as_str().unwrap_or(""), x["key"].as_str().unwrap_or(""), x["label"].as_str().unwrap_or("")).to_lowercase();
                    q.split_whitespace().all(|w| t.contains(w))
                })
                .collect();
            if json_out {
                println!("{}", json!(hits));
            } else {
                for x in hits {
                    match x["key"].as_str() {
                        Some(k) => println!("{k:34} {:<14} {}{}", x["default"].to_string().chars().take(14).collect::<String>(), x["label"].as_str().unwrap_or(""), x["options"].as_array().filter(|o| !o.is_empty()).map_or(String::new(), |o| format!("  [{}]", o.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")))),
                        None => println!("{:44} {}", x["name"].as_str().unwrap_or(""), x["source"].as_str().unwrap_or("")),
                    }
                }
            }
            Ok(())
        }
        "slice" => {
            configure(&s, &a)?;
            load(&s, &a)?;
            let v = finish(&s, &a)?;
            if json_out { println!("{v}") } else { show_summary(&v) }
            if v["can_export"] == false { Err("The toolpath collides with the print.".into()) } else { Ok(()) }
        }
        "analyze" | "sweep" | "optimize" => {
            configure(&s, &a)?;
            load(&s, &a)?;
            let fix = a.all("fix").map(pick).collect::<Result<Vec<_>, _>>()?;
            let loads = a
                .all("load")
                .map(|l| {
                    let (l, case) = l.rsplit_once('@').map_or(Ok((l, 0)), |(l, c)| c.parse::<u32>().map(|c| (l, c)).map_err(|_| format!("--load {l}@{c}: the load case after @ is a whole number")))?;
                    let (p, f) = l.rsplit_once(':').ok_or(format!("--load {l}: use <pick>:<fx,fy,fz>"))?;
                    let f = nums(f)?;
                    if f.len() != 3 {
                        return Err("A force needs three components.".to_string());
                    }
                    Ok(json!({"pick": pick(p)?, "force": f, "case": case}))
                })
                .collect::<Result<Vec<_>, String>>()?;
            let mut p = json!({"fixtures": fix, "loads": loads});
            for k in ["angles", "azimuths"] {
                if let Some(x) = a.get(k) {
                    p[k] = json!(nums(x)?);
                }
            }
            if let Some(v) = a.get("voxel") {
                p["voxel"] = json!(nums(v)?[0]);
            }
            if cmd == "optimize" {
                p["apply"] = json!(true);
            }
            let mut v = call(&format!("strength.{cmd}"), p)?;
            // The point cloud is for viewers, not terminals.
            if let Some(o) = v.as_object_mut() {
                o.remove("cloud");
            }
            println!("{}", if json_out { v.to_string() } else { serde_json::to_string_pretty(&v).unwrap_or_default() });
            if cmd == "optimize" && (a.get("out").is_some() || a.get("image").is_some()) {
                show_summary(&finish(&s, &a)?);
            }
            Ok(())
        }
        c => Err(format!("Unknown command '{c}'. Run 'slicenp help'.")),
    }
}

fn main() {
    if let Err(e) = run() {
        eprintln!("Error: {e}");
        std::process::exit(1);
    }
}
