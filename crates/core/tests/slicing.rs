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
    Job { printer, process, filaments: vec![f.clone(), f.clone(), f], objects: vec![Object { name: "part".into(), mesh, slot: 1, ..Default::default() }], changes: vec![] }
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
        Change { z: 2.0, slot: Some(2), pause: false, message: None, ..Default::default() },
        Change { z: 4.0, slot: Some(3), pause: false, message: None, ..Default::default() },
        Change { z: 5.0, slot: None, pause: true, message: Some("Insert magnet; now".into()), ..Default::default() },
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
    j.objects.push(Object { name: "b".into(), mesh: m, slot: 2, ..Default::default() });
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

fn modifier(v: serde_json::Value) -> slicenp_core::region::Modifier {
    serde_json::from_value(v).unwrap()
}
fn length(o: &Output, r: Role) -> f64 {
    let mut p = o.start;
    let mut l = 0.0;
    for c in &o.cmds {
        if let Cmd::Move(m) = c {
            if m.role == r && m.e > 0.0 {
                l += (m.to[0] - p[0]).hypot(m.to[1] - p[1]);
            }
            p = m.to;
        }
    }
    l
}

#[test]
fn modifiers_change_only_their_region() {
    for mode in ["planar", "wave"] {
        let mut j = job(VORON, shapes::cuboid(40., 40., 10.), &[("np_mode", json!(mode)), ("sparse_infill_density", json!(10)), ("sparse_infill_pattern", json!("grid"))]);
        let c = [j.printer.settings.bed_x / 2.0, j.printer.settings.bed_y / 2.0];
        let a = run(&j);
        j.objects[0].mods = vec![modifier(json!({"volume": {"box": {"min": [c[0] - 30.0, c[1] - 30.0, 0], "max": [c[0], c[1] + 30.0, 20]}}, "settings": {"sparse_infill_density": 40}}))];
        let b = run(&j);
        assert!(length(&b, Role::SparseInfill) > 1.8 * length(&a, Role::SparseInfill), "{mode}");
        // An infill-only modifier must not add walls.
        assert!((length(&b, Role::OuterWall) / length(&a, Role::OuterWall) - 1.0).abs() < 0.01, "{mode}");
        assert!(b.summary.can_export);
    }
}

#[test]
fn height_ranges_and_objects_take_their_own_settings_and_filament() {
    let mut j = job(P1S, shapes::cuboid(20., 20., 6.), &[]);
    let a = run(&j);
    j.objects[0].mods = vec![modifier(json!({"volume": {"height": {"from": 2, "to": 4}}, "slot": 2, "settings": {"wall_loops": 6}}))];
    let b = run(&j);
    assert_eq!(b.summary.changes, 2);
    assert!(length(&b, Role::InnerWall) > 1.3 * length(&a, Role::InnerWall));
    j.objects[0].settings.insert("layer_height".into(), json!(0.1));
    assert!(try_run(&j).err().unwrap().to_string().contains("whole print"));
}

#[test]
fn painted_supports_and_seams_are_followed() {
    // Table: a slab on a leg.
    let mut m = shapes::cuboid(10., 10., 10.);
    let mut top = shapes::cuboid(40., 10., 3.);
    top.map(|p| [p[0], p[1], p[2] + 10.0]);
    m.append(&top);
    let mut j = job(VORON, m, &[]);
    assert_eq!(length(&run(&j), Role::Support), 0.0);
    let down: Vec<u32> = (0..j.objects[0].mesh.t.len() as u32)
        .filter(|&k| {
            let t = j.objects[0].mesh.tri(&j.objects[0].mesh.t[k as usize]);
            t.iter().all(|v| (v[2] - 10.0).abs() < 1e-6)
        })
        .collect();
    j.objects[0].mods = vec![modifier(json!({"purpose": "support_enforcer", "volume": {"facets": {"triangles": down}}}))];
    assert!(length(&run(&j), Role::Support) > 10.0);
    j.objects[0].mods.clear();
    j.process.settings.enable_support = true;
    let auto = length(&run(&j), Role::Support);
    j.objects[0].settings.insert("enable_support".into(), json!(false));
    assert!(auto > 10.0 && length(&run(&j), Role::Support) == 0.0);

    // Seam on the middle of one cube side.
    let mut j = job(VORON, shapes::cuboid(20., 20., 6.), &[]);
    let c = [j.printer.settings.bed_x / 2.0, j.printer.settings.bed_y / 2.0];
    j.objects[0].mods = vec![modifier(json!({"purpose": "seam_enforcer", "volume": {"box": {"min": [c[0] - 3.0, c[1] - 11.0, 0], "max": [c[0] + 3.0, c[1] - 9.0, 9]}}}))];
    let o = run(&j);
    let mut prev = Role::Travel;
    let (mut pos, mut seams) = (o.start, 0);
    for c2 in &o.cmds {
        let Cmd::Move(m) = c2 else { continue };
        if m.role == Role::OuterWall && prev != Role::OuterWall && m.e > 0.0 {
            seams += 1;
            assert!((pos[0] - c[0]).abs() < 3.2 && pos[1] < c[1] - 9.0, "{pos:?}");
        }
        prev = m.role;
        pos = m.to;
    }
    assert!(seams >= 29);
}

/// Reads the G-code text: from the end of the start code on, every stated XY must be on
/// the usable bed, and the first move must not be sideways.
#[test]
fn the_head_never_visits_assumed_positions() {
    for printer in [P1S, VORON, "native/Creality/Ender-3 0.4", "native/FLSun/V400 0.4"] {
        let mut j = job(printer, shapes::cuboid(20., 20., 3.), &[("color_change_mode", json!("manual"))]);
        j.changes = vec![Change { z: 1.5, slot: Some(2), ..Default::default() }];
        let o = run(&j);
        let bed = plan::bed_region(&j.printer.settings);
        let body = o.gcode.split("; MACHINE_START_GCODE_END").nth(1).unwrap().split("; MACHINE_END_GCODE_START").next().unwrap();
        let mut raised = false;
        for l in body.lines().filter(|l| l.starts_with("G0") || l.starts_with("G1")) {
            let v = |c: char| l.split_whitespace().find_map(|w| w.strip_prefix(c).and_then(|x| x.parse::<f64>().ok()));
            raised |= v('Z').is_some() && v('X').is_none() && v('Y').is_none();
            if v('X').is_some() || v('Y').is_some() {
                assert!(raised, "{printer}: sideways before lifting: {l}");
            }
            if let (Some(x), Some(y)) = (v('X'), v('Y')) {
                let p = slicenp_core::geom::p2(x, y);
                assert!(slicenp_core::geom::contains(&bed, p), "{printer}: {l}");
            }
        }
    }
}

fn two(printer: &str, gap: f64, set: &[(&str, serde_json::Value)]) -> Job {
    let mut j = job(printer, shapes::cuboid(20., 20., 12.), set);
    let mut b = shapes::cuboid(20., 20., 8.);
    let mc = &j.printer.settings;
    b.place([mc.bed_origin_x + mc.bed_x / 2.0 + 20.0 + gap, mc.bed_origin_y + mc.bed_y / 2.0]);
    j.objects.push(Object { name: "low part".into(), mesh: b, slot: 1, ..Default::default() });
    j
}

#[test]
fn printing_by_object_finishes_one_before_the_next() {
    let set = [("print_sequence", json!("by object"))];
    let o = run(&two(VORON, 70.0, &set));
    assert!(o.summary.can_export, "{:?}", o.summary.collisions.first());
    let xs: Vec<bool> = o.cmds.iter().filter_map(|c| if let Cmd::Move(m) = c { (m.e > 0.0 && m.role == Role::OuterWall).then_some(m.to[0] > 160.0) } else { None }).collect();
    assert!(xs[0] && !xs[xs.len() - 1]);
    assert_eq!(xs.windows(2).filter(|w| w[0] != w[1]).count(), 1);
    // The same material as layer by layer.
    let r = volume(&o) / volume(&run(&two(VORON, 70.0, &[])));
    assert!((r - 1.0).abs() < 0.01, "{r}");
    // Too close for the toolhead: refused.
    assert!(!run(&two(VORON, 4.0, &set)).summary.can_export);
}

#[test]
fn objects_are_labelled_for_firmware_that_can_skip_them() {
    let g = run(&two(VORON, 20.0, &[])).gcode;
    assert_eq!(g.matches("EXCLUDE_OBJECT_DEFINE").count(), 2);
    let mut open: Option<&str> = None;
    for l in g.lines() {
        if let Some(n) = l.strip_prefix("EXCLUDE_OBJECT_START NAME=") {
            assert!(open.is_none());
            open = Some(n);
        } else if let Some(n) = l.strip_prefix("EXCLUDE_OBJECT_END NAME=") {
            assert_eq!(open.take(), Some(n));
        }
    }
    assert!(open.is_none() && g.contains("NAME=low_part_2"));
    assert!(!run(&two(P1S, 20.0, &[])).gcode.contains("M486"));
}

#[test]
fn arcs_follow_the_path_and_keep_the_filament() {
    let mk = |on: bool| run(&job(VORON, shapes::dome(30., 6., 0.5), &[("enable_arc_fitting", json!(on))])).gcode;
    let (a, b) = (mk(true), mk(false));
    assert!(a.lines().any(|l| l.starts_with("G2") || l.starts_with("G3")));
    let sum = |g: &str| {
        let (mut e, mut p) = (0.0, [0.0f64; 2]);
        for l in g.split("; MACHINE_START_GCODE_END").nth(1).unwrap().split("; MACHINE_END_GCODE_START").next().unwrap().lines().filter(|l| ["G0", "G1", "G2", "G3"].contains(&l.split(' ').next().unwrap())) {
            let v = |c: char| l.split_whitespace().find_map(|w| w.strip_prefix(c).and_then(|x| x.parse::<f64>().ok()));
            let q = [v('X').unwrap_or(p[0]), v('Y').unwrap_or(p[1])];
            if let (Some(i), Some(j)) = (v('I'), v('J')) {
                let c = [p[0] + i, p[1] + j];
                assert!(((q[0] - c[0]).hypot(q[1] - c[1]) - i.hypot(j)).abs() < 0.03, "{l}");
            }
            e += v('E').unwrap_or(0.0);
            p = q;
        }
        e
    };
    assert!((sum(&a) / sum(&b) - 1.0).abs() < 1e-3);
    assert!(a.len() < b.len());
}

#[test]
fn manual_changes_park_away_from_reserved_corners() {
    let c = Catalog::default();
    for id in c.printers().iter().map(|p| p.id.clone()).filter(|p| p.starts_with("native/")) {
        let mc = c.printer(&id).unwrap().settings;
        let mid = slicenp_core::geom::p2(mc.bed_origin_x + mc.bed_x / 2.0, mc.bed_origin_y + mc.bed_y / 2.0);
        let part = slicenp_core::geom::BBox2 { min: mid, max: mid };
        assert!(slicenp_core::geom::contains(&plan::bed_region(&mc), gcode::park(&mc, &part)), "{id}");
    }
}

#[test]
fn no_layer_is_empty() {
    for mode in ["planar", "conformal", "wave", "top_surface", "cone"] {
        let o = run(&job(VORON, shapes::dome(40., 4., 4.), &[("np_mode", json!(mode))]));
        let mut has = vec![false; o.summary.layers];
        for c in &o.cmds {
            if let Cmd::Move(m) = c {
                has[m.layer as usize] |= m.e > 0.0 && m.w > 0.0;
            }
        }
        let empty: Vec<usize> = (0..has.len()).filter(|&i| !has[i]).collect();
        assert!(empty.is_empty(), "{mode}: {empty:?} of {}", has.len());
    }
}

/// Highest prime tower bead of every layer against the part's own height.
fn tower_gap(o: &Output) -> f64 {
    let (mut z, mut worst) = (0.0, 0.0f64);
    let mut tower: std::collections::BTreeMap<u32, f64> = Default::default();
    for c in &o.cmds {
        match c {
            Cmd::Layer(_, h, _) => z = *h,
            Cmd::Move(m) if m.role == Role::PrimeTower => {
                assert!(m.to[2] <= z + 1e-6, "tower above layer {}: {} > {z}", m.layer, m.to[2]);
                tower.insert(m.layer, z - m.to[2]);
            }
            _ => {}
        }
    }
    assert!(!tower.is_empty(), "no tower");
    tower.values().for_each(|g| worst = worst.max(*g));
    worst
}
#[test]
fn the_prime_tower_stays_level_with_the_part() {
    for set in [
        vec![("adaptive_layers", json!(true)), ("layer_height", json!(0.12))],
        vec![("raft_layers", json!(2))],
        vec![("raft_layers", json!(3)), ("adaptive_layers", json!(true)), ("layer_height", json!(0.12))],
    ] {
        let mut j = job(P1S, shapes::cuboid(30., 30., 20.), &set);
        j.changes = vec![Change { z: 15.0, slot: Some(2), ..Default::default() }];
        let o = run(&j);
        assert!(tower_gap(&o) < 1e-6, "{set:?}: {}", tower_gap(&o));
        assert!(o.summary.can_export, "{set:?}: {:?}", o.summary.collisions.first());
    }
}
#[test]
fn towers_next_to_curved_layers_clear_the_head() {
    for mode in ["wave", "top_surface", "conformal", "tilt"] {
        let mut j = job(P1S, shapes::dome(30., 5., 3.), &[("np_mode", json!(mode))]);
        j.changes = vec![Change { z: 3.0, slot: Some(2), ..Default::default() }];
        let o = run(&j);
        assert!(o.summary.can_export, "{mode}: {:?}", o.summary.collisions.first());
    }
}

#[test]
fn toolpaths_outside_the_machine_are_refused() {
    let part = || shapes::cuboid(30., 30., 5.);
    let err = |j: &Job| try_run(j).err().map(|e| e.to_string()).unwrap_or_default();
    let mut j = job(P1S, part(), &[]);
    j.printer.settings.z_offset = -0.3;
    assert!(err(&j).contains("Z offset"), "{}", err(&j));
    j.printer.settings.z_offset = -0.05;
    run(&j);
    // Grows past the edge after validation.
    let mut j = job(P1S, shapes::cuboid(240., 240., 1.), &[]);
    j.filaments[0].settings.filament_shrink = 80.0;
    assert!(err(&j).contains("build plate"), "{}", err(&j));
    // Printing in the corner the machine reserves.
    let mut j = job(P1S, part(), &[("brim_type", json!("no_brim")), ("skirt_loops", json!(0))]);
    j.objects[0].mesh.place([17., 17.]);
    assert!(err(&j).contains("build plate"), "{}", err(&j));
    let mut j = job("native/Creality/Ender-3 0.4", part(), &[("color_change_mode", json!("manual")), ("manual_park_x", json!(500))]);
    j.changes = vec![Change { z: 2.0, slot: Some(2), ..Default::default() }];
    assert!(err(&j).contains("head movement"), "{}", err(&j));
    // A brim at the edge is cut, not refused.
    let mut j = job(VORON, part(), &[("brim_type", json!("outer_only"))]);
    j.objects[0].mesh.place([15.5, 15.5]);
    let o = run(&j);
    assert!(length(&o, Role::Brim) > 100.0 && o.summary.warnings.iter().any(|w| w.contains("cut at its edge")));
    let j = job(VORON, part(), &[("np_mode", json!("freeform")), ("np_poly", json!("nan"))]);
    assert!(err(&j).contains("not a number"));
}

#[test]
fn a_pause_that_would_not_stop_is_refused() {
    let mut j = job("native/Creality/Ender-3 0.4", shapes::cuboid(20., 20., 5.), &[("color_change_mode", json!("manual"))]);
    j.changes = vec![Change { z: 2.0, slot: Some(2), ..Default::default() }];
    run(&j);
    for (key, v) in [("manual_change_gcode", "M300"), ("manual_change_gcode", "; M0")] {
        let mut k = j.clone();
        k.process.settings.set(key, &json!(v));
        assert!(try_run(&k).is_err_and(|e| e.to_string().contains("does not stop")), "{v}");
    }
    let mut k = j.clone();
    k.printer.settings.gcode_flavor = "klipper".into();
    assert!(try_run(&k).is_err());
    k.printer.settings.machine_pause_gcode = "MY_FILAMENT_SWAP".into();
    run(&k);
    // Any pause heats up again: some firmware cools down while waiting.
    let mut k = j.clone();
    k.changes = vec![Change { z: 2.0, pause: true, ..Default::default() }];
    assert!(run(&k).gcode.split("; PAUSE_PRINTING").nth(1).unwrap().lines().take(10).any(|l| l.starts_with("M109")));
}

/// Net filament position from the text, as firmware counts it, in both extruder modes.
fn fed(g: &str) -> f64 {
    let (mut rel, mut e, mut sum) = (false, 0.0, 0.0);
    for l in g.lines() {
        let l = l.split(';').next().unwrap();
        match l.split_whitespace().next() {
            Some("M83") => rel = true,
            Some("M82") => rel = false,
            Some("G92") => e = 0.0,
            Some("G0" | "G1" | "G2" | "G3") => {
                if let Some(v) = l.split_whitespace().find_map(|p| p.strip_prefix('E')).and_then(|v| v.parse::<f64>().ok()) {
                    sum += if rel { v } else { v - e };
                    e = if rel { e } else { v };
                }
            }
            _ => {}
        }
    }
    sum
}
#[test]
fn absolute_and_relative_extrusion_feed_the_same_filament() {
    let mut j = job("native/Creality/Ender-3 0.4", shapes::cuboid(20., 20., 5.), &[("color_change_mode", json!("manual")), ("manual_unload_length", json!(60))]);
    j.changes = vec![Change { z: 2.0, slot: Some(2), ..Default::default() }];
    let a = fed(&run(&j).gcode);
    j.printer.settings.use_relative_e_distances = false;
    let o = run(&j);
    assert!(o.gcode.contains("M82"));
    // The start G-code uses relative mode in both.
    assert!((fed(&o.gcode) - a).abs() < 0.3, "{} {a}", fed(&o.gcode));
}

#[test]
fn custom_gcode_cannot_leave_another_mode_behind() {
    let mut j = job("native/Creality/Ender-3 0.4", shapes::cuboid(20., 20., 2.), &[]);
    j.printer.settings.layer_change_gcode = "G91\nG1 Z1 F600".into();
    let g = run(&j).gcode;
    for part in g.split("G91\nG1 Z1 F600\n").skip(1) {
        assert!(part.starts_with("G90\nG21\nM83\nG92 E0"), "{}", &part[..60]);
    }
}

#[test]
fn tool_changers_keep_each_nozzle_primed_and_cool_all_of_them() {
    let mut j = job("native/E3D/ToolChanger 0.4", shapes::cuboid(20., 20., 5.), &[]);
    j.changes = vec![Change { z: 2.0, slot: Some(2), ..Default::default() }, Change { z: 3.0, slot: Some(1), ..Default::default() }];
    let o = run(&j);
    let end = o.gcode.split("MACHINE_END_GCODE_START").nth(1).unwrap();
    assert!(end.contains("M104 T0 S0") && end.contains("M104 T1 S0"));
    // Every retraction of a nozzle is given back to that nozzle.
    let mut net = [0.0f64; 3];
    for c in &o.cmds {
        if let Cmd::Move(m) = c {
            if m.role == Role::Travel {
                net[m.slot as usize - 1] += m.e;
            }
        }
    }
    let len = j.printer.settings.retraction_length;
    assert!(net.iter().all(|n| *n <= 1e-6 && *n >= -len - 1e-6), "{net:?}");
    // After a change the head goes up before it goes across.
    let i = o.cmds.iter().position(|c| matches!(c, Cmd::Dwell(_, s) if s.contains("T1"))).unwrap();
    let m = o.cmds[i..].iter().filter_map(|c| if let Cmd::Move(m) = c { Some(m) } else { None }).find(|m| m.e == 0.0).unwrap();
    assert_eq!(m.sync, 4);
}

#[test]
fn layer_gcode_never_runs_above_a_finished_object() {
    let mut j = two(VORON, 80.0, &[("print_sequence", json!("by object"))]);
    j.printer.settings.layer_change_gcode = "G1 Z{layer_z} F600".into();
    let o = run(&j);
    let mut at = [0.0; 3];
    let mut top: Vec<([f64; 2], f64)> = vec![];
    let mut z = 0.0;
    for c in &o.cmds {
        match c {
            Cmd::Move(m) => {
                if m.e > 0.0 && m.role != Role::Travel { top.push(([m.to[0], m.to[1]], m.to[2])); }
                at = m.to;
            }
            Cmd::Layer(_, h, _) => z = *h,
            Cmd::Raw(s) if s.starts_with("G1 Z") => {
                let near = top.iter().filter(|t| (t.0[0] - at[0]).hypot(t.0[1] - at[1]) < 5.0).map(|t| t.1).fold(0.0, f64::max);
                assert!(near <= z + 1e-6, "drops to {z} above material at {near}");
            }
            _ => {}
        }
    }
}

#[test]
fn values_cannot_add_commands() {
    let mut j = job(VORON, shapes::cuboid(20., 20., 2.), &[]);
    j.printer.raw.insert("printer_settings_id".into(), json!("x\nM104 S300\rM140 S120"));
    j.printer.settings.printer_model = "y\r\nM104 S301".into();
    let g = run(&j).gcode;
    assert!(!g.split(['\n', '\r']).any(|l| l.starts_with("M104 S30") || l.starts_with("M140 S120")));
}

#[test]
fn built_in_start_and_end_code_stays_on_the_plate() {
    let c = Catalog::default();
    for r in c.printers() {
        let p = c.printer(&r.id).unwrap().settings;
        let bed = plan::bed_region(&p);
        for g in [&p.machine_start_gcode, &p.machine_end_gcode] {
            let (mut x, mut y) = (None, None);
            for l in g.lines().filter(|l| l.starts_with("G1")) {
                for w in l.split_whitespace() {
                    if let Some(v) = w.strip_prefix('X') { x = v.parse::<f64>().ok() }
                    if let Some(v) = w.strip_prefix('Y') { y = v.parse::<f64>().ok() }
                }
                if let (Some(x), Some(y)) = (x, y) {
                    assert!(slicenp_core::geom::contains(&bed, slicenp_core::geom::p2(x, y)), "{}: {l}", r.id);
                }
            }
        }
    }
}

/// Share of solid line length within 2 degrees of `deg`, for lines whose middle is in `x`.
fn share_along(o: &Output, deg: f64, x: std::ops::Range<f64>) -> f64 {
    let (mut hit, mut all, mut pos) = (0.0, 0.0, [0.0; 3]);
    for c in &o.cmds {
        let Cmd::Move(m) = c else { continue };
        let (dx, dy) = (m.to[0] - pos[0], m.to[1] - pos[1]);
        let l = dx.hypot(dy);
        if matches!(m.role, Role::SolidInfill | Role::TopSurface | Role::BottomSurface) && l > 2.0 && x.contains(&((m.to[0] + pos[0]) / 2.0)) {
            let d = (dy.atan2(dx).to_degrees() - deg).rem_euclid(180.0);
            all += l;
            hit += if d.min(180.0 - d) < 2.0 { l } else { 0.0 };
        }
        pos = m.to;
    }
    assert!(all > 100.0);
    hit / all
}
#[test]
fn solid_lines_follow_the_line_plan() {
    use slicenp_core::lines::LineZone;
    // Two separate blocks in one object, each with its own plan.
    let mut m = shapes::cuboid(20., 20., 4.);
    let mut b = m.clone();
    b.map(|p| [p[0] + 30.0, p[1], p[2]]);
    m.append(&b);
    let mut j = job(VORON, m, &[("sparse_infill_density", json!(100)), ("brim_type", json!("no_brim"))]);
    let (lo, hi) = j.objects[0].mesh.bounds();
    let mid = (lo[0] + hi[0]) / 2.0;
    let zone = |a: f64, b: f64, angles: &[f64]| LineZone { z: [0.0, 9.0], area: Some([a, lo[1], b, hi[1]]), angles: angles.to_vec(), outline: false };
    let plain = volume(&run(&j));
    j.objects[0].lines = vec![zone(lo[0], mid - 4.0, &[30.0, 30.0, 30.0, 120.0]), zone(mid + 4.0, hi[0], &[75.0, 165.0])];
    let o = run(&j);
    assert!(o.summary.can_export);
    let (l, r) = (lo[0]..mid, mid..hi[0]);
    let got = [share_along(&o, 30.0, l.clone()), share_along(&o, 120.0, l), share_along(&o, 75.0, r.clone()), share_along(&o, 165.0, r)];
    println!("{got:.3?}");
    for (g, w) in got.iter().zip([0.75, 0.25, 0.5, 0.5]) {
        assert!((g - w).abs() < 0.04, "{got:?}");
    }
    assert!((volume(&o) / plain - 1.0).abs() < 0.01);
    // Following the outline keeps the material too, on flat and on curved layers.
    j.objects[0].lines = vec![LineZone { z: [0.0, 9.0], outline: true, ..Default::default() }];
    let v = volume(&run(&j)) / plain;
    assert!((v - 1.0).abs() < 0.03, "{v}");
    j.process.settings.set("np_mode", &json!("wave"));
    j.objects[0].lines = vec![zone(lo[0], hi[0], &[30.0])];
    let o = run(&j);
    assert!(o.summary.can_export && (volume(&o) / plain - 1.0).abs() < 0.04);
}
