//! Model Context Protocol server on stdio. Lets AI models load a part, test its
//! strength at different layer angles, change settings, slice and look at the result.

use crate::find;
use serde_json::{json, Map, Value};
use slicenp_core::session::Session;
use std::io::{BufRead, Write};

const GUIDE: &str = "Slices 3D models for FDM printers, including non-planar (curved) layers, and predicts part strength with finite elements. \
Typical flow: load_model, inspect_model (gives faces usable as picks), configure, analyze_strength, sweep_layer_angles or optimize_strength, slice, view_toolpaths, export_gcode. \
Units: mm, N, MPa, degrees. Coordinates are plate coordinates from inspect_model; z is up. \
Strength results are model predictions, not measurements. Give loads that never happen together different case numbers. Collisions reported by slice must be fixed before printing.";

fn pick() -> Value {
    json!({"type": "object", "description": "Surface selection. Exactly one of: face (a whole side), surface (one face of the mesh, taken from inspect_model; best for holes), box, sphere.",
        "properties": {
            "face": {"type": "string", "enum": ["+x", "-x", "+y", "-y", "+z", "-z"]},
            "box": {"type": "object", "properties": {"min": vec3(), "max": vec3()}, "required": ["min", "max"]},
            "sphere": {"type": "object", "properties": {"center": vec3(), "radius": {"type": "number"}}, "required": ["center", "radius"]},
            "surface": {"type": "object", "properties": {"triangle": {"type": "integer"}, "curved": {"type": "boolean", "description": "Continue across smooth curves, e.g. the whole wall of a hole"}}, "required": ["triangle"]}}})
}
fn vec3() -> Value {
    json!({"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3})
}
fn case(extra: Value) -> Value {
    let mut p = json!({
        "object": {"type": "integer", "description": "Object id; default is the first object"},
        "fixtures": {"type": "array", "items": pick(), "minItems": 1, "description": "Surfaces held in place"},
        "loads": {"type": "array", "minItems": 1, "items": {"type": "object", "properties": {"pick": pick(), "force": vec3(), "case": {"type": "integer", "minimum": 0, "description": "Loads with the same number act at the same time (default 0). Give loads that happen at different moments different numbers; the part must survive each case on its own."}}, "required": ["pick", "force"]}, "description": "Total force in N on each surface"},
        "voxel": {"type": "number", "description": "Element size in mm; omit for automatic"}});
    p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    json!({"type": "object", "properties": p, "required": ["fixtures", "loads"]})
}

fn tools() -> Value {
    let q = json!({"type": "object", "properties": {"query": {"type": "string", "description": "Words that must all match"}}});
    let t = |n: &str, d: &str, s: Value| json!({"name": n, "description": d, "inputSchema": s});
    json!([
        t("load_model", "Load an STL, OBJ or 3MF file from disk onto the build plate.", json!({"type": "object", "properties": {"path": {"type": "string"}, "replace": {"type": "boolean", "description": "Remove loaded objects first"}}, "required": ["path"]})),
        t("inspect_model", "Objects on the plate with size, volume, mesh health and its faces, flat and curved, such as holes (area, extent, normal, and a pick for fixtures or loads).", json!({"type": "object", "properties": {}})),
        t("cut_model", "Split an object at a height, or along any plane, into closed halves. Useful when a part is too big or prints stronger in two pieces.", json!({"type": "object", "properties": {"id": {"type": "integer"}, "z": {"type": "number", "description": "Cut height above the bed, mm"}, "point": vec3(), "normal": vec3(), "keep": {"type": "string", "enum": ["both", "lower", "upper"]}}, "required": ["id"]})),
        t("transform_model", "Rotate, scale or move an object, assign its filament slot, or orient it for printing.", json!({"type": "object", "properties": {"id": {"type": "integer"}, "rotate": vec3(), "scale": vec3(), "translate": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2}, "slot": {"type": "integer"}, "auto_orient": {"type": "boolean"}}, "required": ["id"]})),
        t("list_printers", "Search printer presets.", q.clone()),
        t("list_filaments", "Search filament presets for the current printer.", q.clone()),
        t("list_settings", "Search print, filament and printer settings: key, meaning, range, default.", q),
        t("get_configuration", "Current printer, presets and all values that differ from the presets.", json!({"type": "object", "properties": {}})),
        t("configure", "Choose printer, quality preset and filaments by name, change settings, and plan filament changes or pauses by height. Settings are merged into existing ones.", json!({"type": "object", "properties": {
            "printer": {"type": "string"}, "process": {"type": "string"}, "filaments": {"type": "array", "items": {"type": "string"}, "description": "One per slot"},
            "settings": {"type": "object", "description": "Print or printer settings by key, e.g. {\"np_mode\": \"wave\", \"wall_loops\": 5}"},
            "filament_settings": {"type": "array", "items": {"type": "object"}, "description": "Filament settings per slot"},
            "changes": {"type": "array", "items": {"type": "object", "properties": {"z": {"type": "number"}, "slot": {"type": "integer"}, "pause": {"type": "boolean"}, "message": {"type": "string"}}, "required": ["z"]}}}})),
        t("analyze_strength", "Finite-element strength prediction for the part as it would be printed now. Returns safety factor (below 1 = predicted to fail), failure mode and critical point.", case(json!({}))),
        t("sweep_layer_angles", "Compare strength across layer tilt angles and directions, planar, wave and cone layers. Marks shapes the toolhead cannot reach.", case(json!({"angles": {"type": "array", "items": {"type": "number"}}, "azimuths": {"type": "array", "items": {"type": "number"}}}))),
        t("optimize_strength", "Search line directions, layer shapes, walls and infill for the strongest printable setup at similar weight, judged by the worst load case. Lines are turned to run along the load where that helps.", case(json!({"apply": {"type": "boolean", "description": "Keep the winning settings"}}))),
        t("set_line_directions", "Set which way the solid lines of an object run, by height and area. optimize_strength with apply does this for you; use this to test your own ideas, then analyze_strength. An empty list returns to the print settings. Turning or scaling the object clears it.", json!({"type": "object", "properties": {"id": {"type": "integer"}, "lines": {"type": "array", "items": {"type": "object", "properties": {
            "z": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2, "description": "From and to height, mm"},
            "area": {"type": "array", "items": {"type": "number"}, "minItems": 4, "maxItems": 4, "description": "[x0, y0, x1, y1] relative to the object's translate; omit for the whole layer"},
            "angles": {"type": "array", "items": {"type": "number"}, "description": "Degrees from the x axis, one per layer, repeated upwards. Example: [30, 30, 30, 120]"},
            "outline": {"type": "boolean", "description": "Lines follow the outline; give this instead of angles"}}, "required": ["z"]}}}, "required": ["id", "lines"]})),
        t("slice", "Generate toolpaths. Returns time, filament use, warnings and toolhead collisions.", json!({"type": "object", "properties": {}})),
        t("view_toolpaths", "Picture of the sliced toolpaths.", json!({"type": "object", "properties": {"view": {"type": "string", "enum": ["iso", "top", "front", "side", "section"]}, "layer": {"type": "integer", "description": "Show layers up to this index"}}})),
        t("export_gcode", "Write the sliced job to a .gcode file, or .gcode.3mf for Bambu Lab printers.", json!({"type": "object", "properties": {"path": {"type": "string"}}, "required": ["path"]})),
    ])
}

fn filter(l: &Value, q: &str, n: usize) -> Value {
    let w: Vec<String> = q.to_lowercase().split_whitespace().map(String::from).collect();
    let hits: Vec<&Value> = l
        .as_array()
        .into_iter()
        .flatten()
        .filter(|x| {
            let t = ["name", "key", "label", "tip", "kind"].iter().filter_map(|k| x[*k].as_str()).collect::<Vec<_>>().join(" ").to_lowercase();
            w.iter().all(|w| t.contains(w.as_str()))
        })
        .collect();
    json!({"matches": hits.len(), "shown": hits.iter().take(n).collect::<Vec<_>>()})
}

fn tool(s: &Session, name: &str, a: &Value) -> Result<Value, String> {
    let call = |m: &str, p: Value| s.call(m, p).map_err(|e| e.to_string());
    let q = a["query"].as_str().unwrap_or("");
    match name {
        "load_model" => {
            if a["replace"] == true {
                for o in call("project.get", json!({}))?["objects"].as_array().into_iter().flatten() {
                    call("model.remove", json!({"id": o["id"]}))?;
                }
            }
            call("model.load", json!({"path": a["path"]}))
        }
        "inspect_model" => {
            let mut o = call("project.get", json!({}))?["objects"].take();
            for x in o.as_array_mut().into_iter().flatten() {
                x["faces"] = call("model.faces", json!({"id": x["id"]}))?;
            }
            Ok(o)
        }
        "transform_model" => {
            let o = call("project.get", json!({}))?["objects"].take();
            let o = o.as_array().into_iter().flatten().find(|o| o["id"] == a["id"]).ok_or("There is no such object.")?.clone();
            let mut t = o["transform"].clone();
            for k in ["rotate", "scale", "translate"] {
                if !a[k].is_null() {
                    t[k] = a[k].clone();
                }
            }
            let mut r = call("model.update", json!({"id": a["id"], "transform": t, "slot": a["slot"]}))?;
            if a["auto_orient"] == true {
                r = call("model.orient", json!({"id": a["id"]}))?;
            }
            Ok(r)
        }
        "set_line_directions" if !a["lines"].is_array() => Err("Give 'lines' as a list. An empty list returns to the print settings.".into()),
        "set_line_directions" => call("model.update", json!({"id": a["id"], "lines": a["lines"]})),
        "cut_model" => call("model.cut", a.clone()),
        "list_printers" => Ok(filter(&call("catalog.printers", json!({}))?, q, 60)),
        "list_filaments" => Ok(filter(&call("catalog.filaments", json!({"printer": call("project.get", json!({}))?["printer"]}))?, q, 80)),
        "list_settings" => {
            let d = call("settings.defs", json!({}))?;
            let all: Vec<Value> = ["process", "printer", "filament"]
                .iter()
                .flat_map(|k| {
                    d[*k].as_array().cloned().unwrap_or_default().into_iter().map(move |mut x| {
                        x["section"] = json!(k);
                        x
                    })
                })
                .collect();
            Ok(filter(&json!(all), q, 60))
        }
        "get_configuration" => {
            let p = call("project.get", json!({}))?;
            Ok(json!({"printer": p["printer"], "process": p["process"], "filaments": p["filaments"], "overrides": p["overrides"], "changes": p["changes"], "layer_shape": p["resolved"]["process"]["np_mode"]}))
        }
        "configure" => {
            if let Some(x) = a["printer"].as_str() {
                call("project.set", json!({"printer": find(&call("catalog.printers", json!({}))?, x)?}))?;
            }
            let cur = call("project.get", json!({}))?;
            let pr = cur["printer"].clone();
            if let Some(x) = a["process"].as_str() {
                call("project.set", json!({"process": find(&call("catalog.processes", json!({"printer": pr}))?, x)?}))?;
            }
            if let Some(f) = a["filaments"].as_array() {
                let l = call("catalog.filaments", json!({"printer": pr}))?;
                let ids = f.iter().map(|x| find(&l, x.as_str().unwrap_or(""))).collect::<Result<Vec<_>, _>>()?;
                call("project.set", json!({"filaments": ids}))?;
            }
            let mut over = call("project.get", json!({}))?["overrides"].take();
            let defs = call("settings.defs", json!({}))?;
            for (k, v) in a["settings"].as_object().cloned().unwrap_or_default() {
                let sec = ["process", "printer"].iter().find(|s| defs[**s].as_array().is_some_and(|d| d.iter().any(|x| x["key"] == k.as_str())));
                let sec = sec.ok_or(format!("There is no print or printer setting '{k}'. Use list_settings."))?;
                over[*sec][&k] = v;
            }
            if let Some(f) = a["filament_settings"].as_array() {
                let mut cur: Vec<Map<String, Value>> = serde_json::from_value(over["filaments"].take()).unwrap_or_default();
                cur.resize(cur.len().max(f.len()), Map::new());
                for (c, n) in cur.iter_mut().zip(f) {
                    c.extend(n.as_object().cloned().unwrap_or_default());
                }
                over["filaments"] = json!(cur);
            }
            let mut p = json!({"overrides": over});
            if !a["changes"].is_null() {
                p["changes"] = a["changes"].clone();
            }
            call("project.set", p)?;
            tool(s, "get_configuration", &json!({}))
        }
        "analyze_strength" | "sweep_layer_angles" | "optimize_strength" => {
            let m = match name {
                "analyze_strength" => "strength.analyze",
                "sweep_layer_angles" => "strength.sweep",
                _ => "strength.optimize",
            };
            let mut v = call(m, a.clone())?;
            if let Some(o) = v.as_object_mut() {
                o.remove("cloud");
            }
            Ok(v)
        }
        "slice" => call("slice.run", json!({})),
        "export_gcode" => call("slice.export", json!({"path": a["path"]})),
        n => Err(format!("Unknown tool '{n}'.")),
    }
}

pub fn run(s: Session) -> std::io::Result<()> {
    let (stdin, mut out) = (std::io::stdin().lock(), std::io::stdout().lock());
    for line in stdin.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Err(_) => json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "Parse error"}}),
            Ok(m) => {
                // Notifications have no id and get no answer.
                let Some(id) = m.get("id").cloned() else { continue };
                let r = match m["method"].as_str().unwrap_or("") {
                    "initialize" => Ok(json!({
                        "protocolVersion": m["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"),
                        "capabilities": {"tools": {}}, "serverInfo": {"name": "slicenp", "version": env!("CARGO_PKG_VERSION")}, "instructions": GUIDE})),
                    "ping" => Ok(json!({})),
                    "tools/list" => Ok(json!({"tools": tools()})),
                    "tools/call" => {
                        let (n, a) = (m["params"]["name"].as_str().unwrap_or(""), &m["params"]["arguments"]);
                        Ok(if n == "view_toolpaths" {
                            match s.call("slice.image", a.clone()) {
                                Ok(v) => json!({"content": [{"type": "image", "data": v["data"], "mimeType": v["mime"]}]}),
                                Err(e) => json!({"content": [{"type": "text", "text": e.to_string()}], "isError": true}),
                            }
                        } else {
                            match tool(&s, n, a) {
                                Ok(v) => json!({"content": [{"type": "text", "text": v.to_string()}]}),
                                Err(e) => json!({"content": [{"type": "text", "text": e}], "isError": true}),
                            }
                        })
                    }
                    x => Err(format!("Method not found: {x}")),
                };
                match r {
                    Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
                    Err(e) => json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": e}}),
                }
            }
        };
        writeln!(out, "{reply}")?;
        out.flush()?;
    }
    Ok(())
}
