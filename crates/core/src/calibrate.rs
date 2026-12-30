//! Test prints that find temperature, flow, pressure advance, flow limit and retraction.

use crate::mesh::{shapes, Mesh};
use crate::plan::Change;
use crate::profiles::Raw;
use crate::region::{Modifier, Purpose, Volume};
use crate::settings::{Filament, Printer};
use crate::{Error, Result};
use serde::Deserialize;
use serde_json::json;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    TemperatureTower,
    Flow,
    PressureAdvance,
    MaxFlow,
    Retraction,
}

pub struct Part {
    pub name: String,
    /// Offset from the plate centre.
    pub at: [f64; 2],
    pub mesh: Mesh,
    pub settings: Raw,
    pub mods: Vec<Modifier>,
}
pub struct Test {
    pub parts: Vec<Part>,
    pub process: Raw,
    pub filament: Raw,
    pub changes: Vec<Change>,
    pub guide: String,
}

/// Firmware command that sets pressure advance.
pub fn pa_command(p: &Printer, k: f64) -> String {
    match p.gcode_flavor.as_str() {
        "klipper" => format!("SET_PRESSURE_ADVANCE ADVANCE={k:.4}"),
        "reprapfirmware" => format!("M572 D0 S{k:.4}"),
        "bambu" => format!("M900 K{k:.4} L1000 M10"),
        _ => format!("M900 K{k:.4}"),
    }
}

fn raw(v: serde_json::Value) -> Raw {
    v.as_object().cloned().unwrap_or_default()
}
fn boxed(x: f64, y: f64, z: f64, at: [f64; 3]) -> Mesh {
    let mut m = shapes::cuboid(x, y, z);
    m.map(|p| [p[0] - x / 2.0 + at[0], p[1] - y / 2.0 + at[1], p[2] + at[2]]);
    m
}

pub fn create(kind: Kind, from: Option<f64>, to: Option<f64>, step: Option<f64>, pr: &Printer, f: &Filament) -> Result<Test> {
    let d = pr.nozzle_diameter;
    let t = f.nozzle_temperature as f64;
    let (a, b, s) = match kind {
        Kind::TemperatureTower => (t + 15.0, t - 20.0, 5.0),
        Kind::Flow => (0.94, 1.06, 0.02),
        Kind::PressureAdvance => (0.0, if pr.retraction_length > 2.0 { 1.0 } else { 0.08 }, if pr.retraction_length > 2.0 { 0.05 } else { 0.004 }),
        Kind::MaxFlow => (4.0, (f.filament_max_volumetric_speed * 1.8).max(12.0).round(), 1.0),
        Kind::Retraction => (0.0, if pr.retraction_length > 2.0 { 8.0 } else { 2.0 }, if pr.retraction_length > 2.0 { 0.5 } else { 0.1 }),
    };
    let (a, b, s) = (from.unwrap_or(a), to.unwrap_or(b), step.unwrap_or(s).abs());
    if !(a.is_finite() && b.is_finite() && s.is_finite()) || s < 1e-6 || (b - a).abs() / s > 60.5 {
        return Err(Error::Config("Choose a range with at most 60 steps.".into()));
    }
    let n = ((b - a).abs() / s).round() as usize + 1;
    let v: Vec<f64> = (0..n).map(|k| a + (b - a).signum() * s * k as f64).collect();
    let change = |z: f64| Change { z, ..Default::default() };
    // Every section ends with a groove so that sections can be counted.
    let tower = |parts: &mut Vec<Mesh>, h: f64, x: f64, y: f64| {
        let mut m = boxed(x + 6.0, y + 6.0, 1.0, [0.0; 3]);
        for k in 0..n {
            let z = 1.0 + h * k as f64;
            m.append(&boxed(x, y, h - 0.6, [0.0, 0.0, z]));
            m.append(&boxed(x - 0.8, y - 0.8, 0.6, [0.0, 0.0, z + h - 0.6]));
        }
        parts.push(m);
    };
    let base = json!({"np_mode": "planar", "enable_support": false, "brim_type": "outer_only", "spiral_mode": false, "np_auto_strength": false});
    let mut out = Test { parts: vec![], process: raw(base), filament: Raw::new(), changes: vec![], guide: String::new() };
    let part = |name: String, at: [f64; 2], mesh: Mesh| Part { name, at, mesh, settings: Raw::new(), mods: vec![] };
    match kind {
        Kind::TemperatureTower => {
            if v.iter().any(|t| !(150.0..=500.0).contains(t)) {
                return Err(Error::Config("Temperatures must be between 150 and 500 °C.".into()));
            }
            let h = 8.0;
            let mut m = vec![];
            tower(&mut m, h, 12.0, 12.0);
            let mut m = m.remove(0);
            for k in 0..n {
                // A second leg with a bridge, and a free overhang.
                let z = 1.0 + h * k as f64;
                m.append(&boxed(6.0, 12.0, h, [25.0, 0.0, z]));
                m.append(&boxed(16.0, 12.0, 1.4, [14.0, 0.0, z + h - 2.0]));
            }
            m.append(&boxed(12.0, 18.0, 1.0, [25.0, 0.0, 0.0]));
            // The first section is the hottest so that the base sticks.
            out.changes = v.iter().enumerate().map(|(k, t)| Change { gcode: Some(format!("M104 S{t:.0}")), ..change(1.0 + h * k as f64) }).collect();
            out.filament = raw(json!({"nozzle_temperature_initial_layer": v[0].round(), "nozzle_temperature": v[0].round()}));
            out.guide = format!("Section 1 at the bottom prints at {:.0} °C, each section above changes by {:.0} °C, {n} sections of {h:.0} mm. Pick the section with clean bridges, no strings and layers you cannot snap by hand.", v[0], v.get(1).map_or(0.0, |x| x - v[0]));
            out.parts.push(part("Temperature tower".into(), [-10.0, 0.0], m));
        }
        Kind::Flow => {
            let cols = (n as f64).sqrt().ceil() as usize;
            for (k, r) in v.iter().enumerate() {
                if !(0.5..=1.5).contains(r) {
                    return Err(Error::Config("Flow ratios must be between 0.5 and 1.5.".into()));
                }
                let at = [((k % cols) as f64 - (cols as f64 - 1.0) / 2.0) * 34.0, (((n - 1) / cols) as f64 / 2.0 - (k / cols) as f64) * 34.0];
                let mut p = part(format!("Flow {r:.2}"), at, boxed(28.0, 28.0, 1.8, [0.0; 3]));
                p.settings = raw(json!({"print_flow_ratio": r, "sparse_infill_density": 25, "top_shell_layers": 5, "top_surface_pattern": "monotonicline"}));
                out.parts.push(p);
            }
            out.process.extend(raw(json!({"brim_type": "no_brim"})));
            out.guide = format!("Tiles run left to right, back row first: {}. Feel the tops: choose the smoothest tile without ridges or gaps and multiply the filament's flow ratio ({:.3}) by its value.", v.iter().map(|x| format!("{x:.2}")).collect::<Vec<_>>().join(", "), f.filament_flow_ratio);
        }
        Kind::PressureAdvance => {
            let h = (60.0 / n as f64).clamp(1.0, 5.0);
            out.parts.push(part("Pressure advance tower".into(), [0.0, 0.0], boxed(40.0, 40.0, h * n as f64, [0.0; 3])));
            out.changes = v.iter().enumerate().map(|(k, x)| Change { gcode: Some(pa_command(pr, *x)), ..change(h * k as f64) }).collect();
            out.process.extend(raw(json!({"wall_loops": 2, "sparse_infill_density": 0, "top_shell_layers": 0, "bottom_shell_layers": 2, "seam_position": "back", "enable_overhang_speed": false})));
            out.filament = raw(json!({"slow_down_layer_time": 0}));
            out.guide = format!("The value starts at {:.3} and rises by {s:.4} every {h:.2} mm. Find the height with the sharpest corners, without bulges or gaps: value = {:.3} + {s:.4} x (height / {h:.2}, rounded down).", v[0], v[0]);
        }
        Kind::MaxFlow => {
            let (h, w, lh) = (4.0, d * 1.5, d * 0.5);
            // One wall of a rounded tube, a little faster every section.
            let area = lh * (w - lh * (1.0 - std::f64::consts::FRAC_PI_4));
            let mut p = part("Flow limit tower".into(), [0.0, 0.0], boxed(60.0, 40.0, h * n as f64, [0.0; 3]));
            p.mods = v
                .iter()
                .enumerate()
                .map(|(k, q)| Modifier {
                    name: format!("{q:.1} mm³/s"),
                    purpose: Purpose::Settings,
                    volume: Volume::Height { from: h * k as f64, to: h * (k + 1) as f64 },
                    settings: raw(json!({"outer_wall_speed": q / area, "small_perimeter_speed": q / area, "outer_wall_acceleration": 10000})),
                    slot: None,
                })
                .collect();
            let top = v.iter().cloned().fold(0.0, f64::max);
            if top / area > pr.machine_max_speed_x {
                return Err(Error::Config(format!("{top:.0} mm³/s needs {:.0} mm/s, above this printer's {:.0} mm/s. Lower the end value.", top / area, pr.machine_max_speed_x)));
            }
            out.parts.push(p);
            out.process.extend(raw(json!({"spiral_mode": true, "layer_height": lh, "line_width": w, "outer_wall_line_width": w, "bottom_shell_layers": 3, "enable_overhang_speed": false, "speed_factor": 100})));
            out.filament = raw(json!({"filament_max_volumetric_speed": top * 1.1, "slow_down_layer_time": 0}));
            out.guide = format!("Flow starts at {:.1} mm³/s and rises by {s:.1} every {h:.0} mm. Find where the wall turns rough, thin or matte, and set the filament's max volumetric speed about 10% below that. Corners print slower than the target, so judge the straight sides.", v[0]);
        }
        Kind::Retraction => {
            if v.iter().any(|x| *x < 0.0 || *x > 20.0) {
                return Err(Error::Config("Retraction must be between 0 and 20 mm.".into()));
            }
            let h = 3.0;
            let mut m = boxed(60.0, 16.0, 0.8, [0.0; 3]);
            for x in [-22.0, 22.0] {
                m.append(&boxed(9.0, 9.0, h * n as f64, [x, 0.0, 0.8]));
            }
            out.changes = v.iter().enumerate().map(|(k, x)| Change { retraction: Some(*x), ..change(0.8 + h * k as f64) }).collect();
            out.guide = format!("Retraction starts at {:.2} mm and rises by {s:.2} mm every {h:.0} mm of height. Use the lowest value without strings between the towers.", v[0]);
            out.parts.push(part("Retraction towers".into(), [0.0, 0.0], m));
        }
    }
    Ok(out)
}
