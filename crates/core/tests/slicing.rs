//! End-to-end checks against physical invariants of the finished toolpath.

use serde_json::json;
use slicenp_core::gcode::{self, Cmd, Output};
use slicenp_core::mesh::{shapes, Mesh};
use slicenp_core::plan::{self, Change, Job, Object, Progress, Role};
use slicenp_core::profiles::Catalog;
use std::sync::atomic::AtomicBool;

fn job(printer: &str, mut mesh: Mesh, set: &[(&str, serde_json::Value)]) -> Job {
    let c = Catalog::default();
    let printer = c.printer(printer).unwrap();
    let mut process = c.process("native/process/Balanced", &printer.settings).unwrap();
    for (k, v) in set {
        assert!(process.settings.set(k, v), "{k}");
    }
    let f = c.filament("native/filament/PLA", "").unwrap();
    mesh.place([printer.settings.bed_origin_x + printer.settings.bed_x / 2.0, printer.settings.bed_origin_y + printer.settings.bed_y / 2.0]);
    Job { printer, process, filaments: vec![f.clone(), f.clone(), f], objects: vec![Object { name: "part".into(), mesh, slot: 1 }], changes: vec![] }
}
fn run(j: &Job) -> Output {
    try_run(j).unwrap()
}
fn try_run(j: &Job) -> slicenp_core::Result<Output> {
    let (c, r) = (AtomicBool::new(false), |_: &str, _: f64| {});
    let p = Progress { cancel: &c, report: &r };
    gcode::write(j, &plan::plan(j, &p)?, &p)
}
/// Deposited volume of the part itself, mm3.
fn volume(o: &Output) -> f64 {
    let skip = |r: Role| matches!(r, Role::Travel | Role::Brim | Role::Skirt | Role::PrimeTower | Role::Support | Role::SupportInterface);
    let e: f64 = o.cmds.iter().map(|c| if let Cmd::Move(m) = c { if skip(m.role) { 0.0 } else { m.e } } else { 0.0 }).sum();
    e * std::f64::consts::PI * 1.75 * 1.75 / 4.0 / 0.98
}
const VORON: &str = "native/Voron/2.4 250 0.4";
const P1S: &str = "native/Bambu Lab/P1S 0.4";

fn conserves_volume(name: &str, mesh: Mesh) {
    let v0 = mesh.volume();
    let mut bad = vec![];
    for mode in ["planar", "wave", "tilt", "cone", "top_surface", "conformal"] {
        let o = run(&job(VORON, mesh.clone(), &[("sparse_infill_density", json!(100)), ("np_mode", json!(mode)), ("elefant_foot_compensation", json!(0)), ("brim_type", json!("no_brim"))]));
        let r = volume(&o) / v0;
        println!("{name} {mode}: {r:.3} slope {:.1} collisions {}", o.summary.field.max_slope_deg, o.summary.collisions.len());
        if !(0.95..1.05).contains(&r) {
            bad.push(format!("{mode}: volume ratio {r:.3}"));
        }
        if let Some(c) = o.summary.collisions.first() {
            bad.push(format!("{mode}: {} collisions, {c:?}", o.summary.collisions.len()));
        }
    }
    assert!(bad.is_empty(), "{name}: {bad:#?}");
}
#[test]
fn solid_cube_deposits_its_own_volume() {
    conserves_volume("cube", shapes::cuboid(20., 20., 10.));
}
#[test]
fn solid_bracket_deposits_its_own_volume() {
    conserves_volume("bracket", shapes::l_bracket(30., 25., 12., 5.));
}
#[test]
fn solid_dome_deposits_its_own_volume() {
    conserves_volume("dome", shapes::dome(30., 4., 3.));
}

#[test]
fn moves_stay_inside_machine_limits() {
    let j = job(P1S, shapes::dome(40., 5., 4.), &[("np_mode", json!("wave")), ("np_wave_amplitude", json!(1.2)), ("np_wave_length", json!(8))]);
    let o = run(&j);
    let mc = &j.printer.settings;
    let mut p = o.start;
    for c in &o.cmds {
        let Cmd::Move(m) = c else { continue };
        let d: Vec<f64> = (0..3).map(|k| m.to[k] - p[k]).collect();
        let l = d.iter().map(|x| x * x).sum::<f64>().sqrt();
        if l > 1e-6 {
            assert!(d[2].abs() / l * m.f <= mc.machine_max_speed_z * 1.001, "Z too fast: {m:?}");
            if m.e > 0.0 {
                let flow = m.e * 2.405 / (l / m.f);
                assert!(flow <= 14.0 * 1.01, "flow {flow}");
            }
        }
        assert!(m.to[0] >= -1e-6 && m.to[0] <= 256.0 && m.to[1] >= -1e-6 && m.to[1] <= 256.0 && m.to[2] > 0.0 && m.to[2] <= 250.0);
        p = m.to;
    }
    assert!(o.gcode.contains("; FEATURE: Outer wall") && o.gcode.starts_with("; HEADER_BLOCK_START"));
}

#[test]
fn shells_on_a_wide_dome_clear_a_short_nozzle() {
    for sag in [3.0, 5.0, 8.0] {
        let o = run(&job(P1S, shapes::dome(60., 4., sag), &[("np_mode", json!("top_surface"))]));
        assert!(o.summary.can_export, "{sag}: {} {:?}", o.summary.collisions.len(), o.summary.collisions.first());
        assert!(o.summary.field.max_slope_deg > 3.0, "{sag}: no curved shell left");
        let r = volume(&o) / volume(&run(&job(P1S, shapes::dome(60., 4., sag), &[])));
        assert!((0.93..1.12).contains(&r), "{sag}: {r}");
    }
}

#[test]
fn steep_tilt_is_reduced_until_the_head_clears() {
    let o = run(&job(P1S, shapes::cuboid(60., 60., 15.), &[("np_mode", json!("tilt")), ("np_angle", json!(25))]));
    assert!(o.summary.field.limited < 0.5);
    assert!(o.summary.collisions.is_empty(), "{:?}", o.summary.collisions.first());
    assert!(o.summary.can_export);
}

#[test]
fn collision_check_catches_a_wrong_nozzle_claim() {
    // Build the plan for a long nozzle, then verify against a short one.
    let mut j = job(P1S, shapes::cuboid(60., 60., 15.), &[("np_mode", json!("tilt")), ("np_angle", json!(20))]);
    j.printer.settings.np_nozzle_height = 40.0;
    j.printer.settings.np_gantry_height = 60.0;
    let (c, r) = (AtomicBool::new(false), |_: &str, _: f64| {});
    let p = Progress { cancel: &c, report: &r };
    let pl = plan::plan(&j, &p).unwrap();
    j.printer.settings.np_nozzle_height = 4.0;
    let o = gcode::write(&j, &pl, &p).unwrap();
    assert!(!o.summary.collisions.is_empty() && !o.summary.can_export);
}

#[test]
fn manual_swap_stops_once_per_change() {
    let mut j = job("native/Creality/Ender-3 0.4", shapes::cuboid(20., 20., 6.), &[("color_change_mode", json!("manual"))]);
    j.changes = vec![
        Change { z: 2.0, slot: Some(2), pause: false, message: None },
        Change { z: 4.0, slot: Some(3), pause: false, message: None },
        Change { z: 5.0, slot: None, pause: true, message: Some("Insert magnet; now".into()) },
    ];
    let o = run(&j);
    assert_eq!((o.summary.changes, o.summary.manual_pauses), (2, 3));
    assert_eq!(o.gcode.matches("\nM0\n").count(), 3);
    assert!(o.gcode.contains("Insert magnet now"));
    assert_eq!(o.summary.filament.len(), 3);
    // Without manual mode a single-extruder printer must refuse.
    j.process.settings.color_change_mode = "auto".into();
    assert!(try_run(&j).err().unwrap().to_string().contains("Manual"));
}

#[test]
fn ams_changes_use_tool_commands_and_a_tower() {
    let mut j = job(P1S, shapes::cuboid(20., 20., 4.), &[]);
    let mut m = shapes::cuboid(20., 20., 4.);
    m.place([160., 128.]);
    j.objects.push(Object { name: "b".into(), mesh: m, slot: 2 });
    let o = run(&j);
    assert!(o.summary.changes >= 18, "{}", o.summary.changes);
    assert!(o.gcode.matches("\nT1\n").count() >= 9);
    assert!(o.gcode.contains("; FEATURE: Prime tower"));
    j.process.settings.color_change_mode = "manual".into();
    assert!(try_run(&j).err().unwrap().to_string().contains("one filament"));
}

#[test]
fn identical_jobs_give_identical_gcode() {
    let j = job(VORON, shapes::dome(25., 4., 3.), &[("np_mode", json!("top_surface")), ("sparse_infill_pattern", json!("lightning"))]);
    assert!(run(&j).gcode == run(&j).gcode);
}

#[test]
fn every_infill_and_special_mode_slices() {
    let all: Vec<&str> = slicenp_core::settings::INFILLS.to_vec();
    for p in all {
        let o = run(&job(VORON, shapes::cuboid(25., 25., 6.), &[("sparse_infill_pattern", json!(p))]));
        assert!(o.summary.filament[0].g > 1.0, "{p}");
    }
    for (k, v) in [("brick_layers", json!(true)), ("seam_slope", json!(true)), ("ironing_type", json!("top")), ("fuzzy_skin", json!("external")), ("raft_layers", json!(3)), ("adaptive_layers", json!(true)), ("infill_combination", json!(true)), ("skirt_loops", json!(2))] {
        let o = run(&job(VORON, shapes::dome(25., 5., 4.), &[(k, v)]));
        assert!(o.summary.time_s > 300.0, "{k}");
    }
    let o = run(&job(VORON, shapes::cuboid(25., 25., 20.), &[("spiral_mode", json!(true))]));
    let mut z = 0.0;
    for c in &o.cmds {
        if let Cmd::Move(m) = c {
            if m.role == Role::OuterWall && m.layer > 4 {
                assert!(m.to[2] >= z - 1e-6);
                z = m.to[2];
            }
        }
    }
    assert!((z - 20.0).abs() < 0.11);
}

#[test]
fn brick_layers_keep_wall_volume() {
    let set = |b: bool| vec![("brick_layers", json!(b)), ("sparse_infill_density", json!(100)), ("brim_type", json!("no_brim"))];
    let a = volume(&run(&job(VORON, shapes::cuboid(20., 20., 8.), &set(false))));
    let b = volume(&run(&job(VORON, shapes::cuboid(20., 20., 8.), &set(true))));
    assert!((a / b - 1.0).abs() < 0.03, "{a} {b}");
}

#[test]
fn bad_input_gives_clear_errors() {
    let mut j = job(P1S, shapes::cuboid(20., 20., 5.), &[]);
    j.objects[0].mesh.map(|p| [p[0] + 200.0, p[1], p[2]]);
    assert!(try_run(&j).err().unwrap().to_string().contains("outside"));
    j.objects.clear();
    assert!(try_run(&j).err().unwrap().to_string().contains("Add a model"));
}
