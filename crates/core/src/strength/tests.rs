use super::*;
use crate::mesh::shapes;
use material::{traction, BINS};

fn quiet<R>(f: impl FnOnce(&Control) -> R) -> R {
    let stop = AtomicBool::new(false);
    f(&Control::new(&stop, &|_, _| {}))
}
/// Fully dense, isotropic unless changed by the test.
fn solid() -> (Process, Filament, Printer) {
    let p = Process { sparse_infill_density: 100.0, np_base_height: 0.2, np_cap_height: 0.0, ..Default::default() };
    let f = Filament { mech_e_xy: 2000.0, mech_e_z: 2000.0, mech_poisson: 0.3, mech_s_xy: 50.0, mech_s_z: 25.0, mech_s_shear: 20.0, mech_line_strength: 100.0, mech_line_stiffness: 100.0, ..Default::default() };
    (p, f, Printer::default())
}
fn pull(fix: Face, at: Face, force: V3) -> LoadCase {
    LoadCase { fixtures: vec![Pick::Face(fix)], loads: vec![Load { pick: Pick::Face(at), force, case: 0 }], ..Default::default() }
}
fn solve(mesh: &Mesh, (p, f, r): &(Process, Filament, Printer), case: &LoadCase, field: &Field, target: f64) -> (Voxels, Solution, V3) {
    let m = Model::new(Setup { mesh, process: p, filament: f, printer: r, lines: &[] }, case, target).unwrap();
    let s = quiet(|c| m.solve(field, &Layout::new(p, r), None, c)).unwrap();
    assert!(s.converged);
    let mut tip = [0.0; 3];
    let ends: Vec<usize> = (0..m.vox.force[0].len() / 3).filter(|&v| m.vox.force[0][v * 3..v * 3 + 3].iter().any(|f| *f != 0.0)).collect();
    ends.iter().for_each(|&v| (0..3).for_each(|k| tip[k] += s.u[0][v * 3 + k] / ends.len() as f64));
    (m.vox, s, tip)
}
fn close(a: f64, b: f64, tol: f64) {
    assert!((a - b).abs() <= tol * b.abs(), "{a} vs {b}");
}

#[test]
fn stiffness_matches_engineering_constants() {
    let (_, mut f, _) = solid();
    f.mech_e_z = 1200.0;
    let p = Phase::solid(&f);
    // Uniaxial strain response recovered from the inverse for an oblique normal.
    for a in [0.0f64, 20.0, 55.0, 90.0] {
        let (s, c) = a.to_radians().sin_cos();
        let m = p.stiffness([s, 0.0, c]);
        let e = solve6(&m, [0.0, 0.0, 1.0, 0.0, 0.0, 0.0]);
        close(1.0 / e[2], off_axis_modulus(&p, a), 1e-9);
        assert!((0..6).all(|i| (0..6).all(|j| (m[i][j] - m[j][i]).abs() < 1e-9)));
    }
}
fn solve6(m: &M6, b: S6) -> S6 {
    let mut a = *m;
    let mut b = b;
    for p in 0..6 {
        for i in 0..6 {
            if i != p {
                let f = a[i][p] / a[p][p];
                (0..6).for_each(|j| a[i][j] -= f * a[p][j]);
                b[i] -= f * b[p];
            }
        }
    }
    std::array::from_fn(|i| b[i] / a[i][i])
}
/// Load at angle `a` from the layer normal.
fn off_axis_modulus(p: &Phase, a: f64) -> f64 {
    let (s, c) = a.to_radians().sin_cos();
    let nu = p.nu / (p.e_xy * p.e_z).sqrt();
    1.0 / (c.powi(4) / p.e_z + s.powi(4) / p.e_xy + s * s * c * c * (1.0 / p.g_z - 2.0 * nu))
}

#[test]
fn compression_across_layers_is_not_delamination() {
    let (_, f, _) = solid();
    let p = Phase::solid(&f);
    let up = [0.0, 0.0, 1.0];
    let (t, m) = p.utilization(&[0.0, 0.0, 10.0, 0.0, 0.0, 0.0], up);
    assert!((t - 10.0 / 25.0).abs() < 1e-12 && m == Mode::Tension);
    let (c, m) = p.utilization(&[0.0, 0.0, -10.0, 0.0, 0.0, 0.0], up);
    assert!((c - 10.0 / 50.0).abs() < 1e-12 && m == Mode::InPlane);
    // Vertical infill walls crush at their own strength, not at the weaker in-layer one.
    let q = Phase::infill(&f, "triangles", 0.2);
    let (c, _) = q.utilization(&[0.0, 0.0, -1.0, 0.0, 0.0, 0.0], up);
    assert!((c - 1.0 / q.y_z).abs() < 1e-9 && q.y_z > 1.5 * q.s_xy);
    assert!((q.utilization(&[1.0, 0.0, 0.0, 0.0, 0.0, 0.0], up).0 - 1.0 / q.s_xy).abs() < 1e-9);
    let (s, m) = p.utilization(&[0.0, 0.0, 0.0, 0.0, 6.0, 8.0], up);
    assert!((s - 10.0 / 20.0).abs() < 1e-12 && m == Mode::Shear);
    assert_eq!(traction(&[0.0, 0.0, 0.0, 0.0, 6.0, 8.0], up), (0.0, 10.0));
}

#[test]
fn uniaxial_bar() {
    let m = shapes::cuboid(60.0, 10.0, 10.0);
    let mut s = solid();
    s.1.mech_poisson = 0.0; // the clamp then adds no lateral restraint
    let (_, r, tip) = solve(&m, &s, &pull(Face::NegX, Face::PosX, [1000.0, 0.0, 0.0]), &Field::planar(), 8000.0);
    close(tip[0], 10.0 * 60.0 / 2000.0, 1e-4);
    close(r.von_mises, 10.0, 1e-4);
    close(r.verdict().safety(), 5.0, 1e-4);
    // Across layers the bond governs.
    let m = shapes::cuboid(10.0, 10.0, 60.0);
    let (_, r, tip) = solve(&m, &s, &pull(Face::NegZ, Face::PosZ, [0.0, 0.0, 1000.0]), &Field::planar(), 8000.0);
    close(tip[2], 0.3, 1e-4);
    close(r.verdict().safety(), 2.5, 1e-4);
    assert_eq!(r.verdict().mode, Mode::Tension);
}

#[test]
fn cantilever_deflection_and_root_stress() {
    let (l, b, h, f) = (80.0, 10.0, 8.0, 40.0);
    let m = shapes::cuboid(l, b, h);
    let i = b * h * h * h / 12.0;
    let s = solid();
    let g = 2000.0 / 2.6;
    let want = f * l * l * l / (3.0 * 2000.0 * i) + f * l / (5.0 / 6.0 * g * b * h);
    let root = f * l * h / 2.0 / i;
    for target in [1500.0, 12000.0, 60000.0] {
        let (_, r, tip) = solve(&m, &s, &pull(Face::NegX, Face::PosX, [0.0, 0.0, -f]), &Field::planar(), target);
        println!("target {target}: tip {} want {want}, root {} want {root}, its {}", -tip[2], r.von_mises, r.iterations);
        close(-tip[2], want, 0.03);
        close(r.von_mises, root, 0.1);
    }
}

#[test]
fn thin_plate_bends_correctly() {
    // Two voxels or fewer through the thickness must not lock.
    let (l, b, h, f) = (60.0, 20.0, 1.0, 1.0);
    let mut s = solid();
    s.1.mech_poisson = 0.0;
    let (_, _, tip) = solve(&shapes::cuboid(l, b, h), &s, &pull(Face::NegX, Face::PosX, [0.0, 0.0, -f]), &Field::planar(), 1200.0);
    close(-tip[2], f * l * l * l / (3.0 * 2000.0 * b * h * h * h / 12.0), 0.02);
}

#[test]
fn element_has_exactly_six_rigid_body_modes() {
    let (_, mut f, _) = solid();
    f.mech_e_z = 900.0;
    let h = [1.0, 1.3, 0.7];
    let e = Element::new(&Phase::solid(&f).stiffness(crate::mesh::normalize([0.3, -0.2, 1.0])), h);
    let mul = |u: &[f64; 24]| -> [f64; 24] { std::array::from_fn(|i| (0..24).map(|j| e.ke[j * 24 + i] * u[j]).sum()) };
    let x = |a: usize| -> V3 { std::array::from_fn(|k| if a >> k & 1 == 1 { h[k] } else { 0.0 }) };
    for m in 0..6 {
        let u: [f64; 24] = std::array::from_fn(|i| {
            let p = x(i / 3);
            if m < 3 { (i % 3 == m) as u8 as f64 } else { let mut w = [0.0; 3]; w[m - 3] = 1.0; crate::mesh::cross(w, p)[i % 3] }
        });
        assert!(mul(&u).iter().all(|f| f.abs() < 1e-9 * 2000.0));
        assert!(e.strain(&u, h).iter().flatten().all(|s| s.abs() < 1e-12));
    }
    // Any other motion stores energy: rank via elimination.
    let mut k: Vec<[f64; 24]> = (0..24).map(|i| std::array::from_fn(|j| e.ke[j * 24 + i])).collect();
    let mut rank = 0;
    for _ in 0..24 {
        let Some(p) = (0..24).filter(|&i| k[i][i] > 1e-6 * 2000.0).max_by(|&a, &b| k[a][a].total_cmp(&k[b][b])) else { break };
        let row = k[p];
        for i in 0..24 {
            let q = k[i][p] / row[p];
            (0..24).for_each(|j| k[i][j] -= q * row[j]);
        }
        rank += 1;
    }
    assert_eq!(rank, 18);
}

#[test]
fn tilted_layers_match_off_axis_theory() {
    let m = shapes::cuboid(8.0, 8.0, 60.0);
    let mut s = solid();
    (s.1.mech_e_z, s.1.mech_poisson) = (1000.0, 0.0);
    let phase = Phase::solid(&s.1);
    let case = pull(Face::NegZ, Face::PosZ, [0.0, 0.0, 640.0]);
    let tool = crate::field::ToolShape { nozzle_height: 100.0, cone_angle: 89.0, nozzle_radius: 50.0, ..Default::default() };
    for a in [0.0f64, 15.0, 30.0] {
        let spec = FieldSpec { mode: FieldMode::Tilt, angle: a, azimuth: 0.0, max_angle: 45.0, ..Default::default() };
        let f = Field::build(&spec, &m, &tool, 0.0, 0.0, 0, 0.2);
        assert!((f.max_slope_deg - a).abs() < 0.1);
        let (_, r, tip) = solve(&m, &s, &case, &f, 6000.0);
        close(tip[2], 10.0 * 60.0 / off_axis_modulus(&phase, a), 0.03);
        let (sn, cs) = a.to_radians().sin_cos();
        let u = (10.0 * cs * cs / 25.0).hypot(10.0 * sn * cs / 20.0).max(10.0 / 50.0);
        close(r.verdict().utilization, u, 0.05);
    }
}

#[test]
fn shells_and_infill_share_the_load() {
    // 20 mm square bar: walls carry their area, infill its homogenised part.
    let m = shapes::cuboid(60.0, 20.0, 20.0);
    let mut s = solid();
    s.0 = Process { sparse_infill_density: 20.0, wall_loops: 3, ..Default::default() };
    s.1.mech_poisson = 0.0;
    let l = Layout::new(&s.0, &s.2);
    let (w, t, b) = (l.shell.wall, l.shell.top, l.shell.bottom);
    let core = (20.0 - 2.0 * w) * (20.0 - t - b);
    let ei = Phase::infill(&s.1, "gyroid", 0.2).e_xy;
    // Measured between cross sections away from the ends, where the load has spread out.
    let ea = 2000.0 * (400.0 - core) + ei * core;
    let (v, r, _) = solve(&m, &s, &pull(Face::NegX, Face::PosX, [2000.0, 0.0, 0.0]), &Field::planar(), 20000.0);
    let mean = |i: u32| {
        let at: Vec<f64> = (0..v.node_coord.len()).filter(|&k| v.node_coord[k][0] == i).map(|k| r.u[0][k * 3]).collect();
        at.iter().sum::<f64>() / at.len() as f64
    };
    let third = v.cols.n[0] as u32 / 3;
    close(mean(2 * third) - mean(third), 2000.0 * third as f64 * v.cols.h[0] / ea, 0.03);
    let mass = ((400.0 * 60.0 - core * (60.0 - 2.0 * w)) + 0.2 * core * (60.0 - 2.0 * w)) * s.1.filament_density / 1000.0;
    close(r.mass_g, mass, 0.01);
}

#[test]
fn bad_input_is_reported() {
    let m = shapes::cuboid(10.0, 10.0, 10.0);
    let (p, f, r) = solid();
    let setup = Setup { mesh: &m, process: &p, filament: &f, printer: &r, lines: &[] };
    let run = |c: &LoadCase| quiet(|k| analyze(setup, c, k)).map(|_| ()).unwrap_err().to_string();
    assert!(run(&LoadCase::default()).contains("fixture"));
    let mut c = pull(Face::NegZ, Face::PosZ, [0.0, 0.0, 1.0]);
    c.loads[0].pick = Pick::Sphere { center: [99.0; 3], radius: 1.0 };
    assert!(run(&c).contains("does not touch"));
    c.loads[0].pick = Pick::Face(Face::NegZ);
    assert!(run(&c).contains("fixed"));
    c = pull(Face::NegZ, Face::PosZ, [0.0; 3]);
    assert!(run(&c).contains("zero"));
    let stop = AtomicBool::new(true);
    c.loads[0].force = [0.0, 0.0, 1.0];
    assert_eq!(analyze(setup, &c, &Control::new(&stop, &|_, _| {})).unwrap_err().to_string(), "Cancelled.");
    // Two blocks with a gap: the load cannot reach the fixture.
    let mut two = m.clone();
    let mut top = m.clone();
    top.map(|p| [p[0], p[1], p[2] + 15.0]);
    two.append(&top);
    let e = quiet(|k| analyze(Setup { mesh: &two, ..setup }, &c, k)).unwrap_err().to_string();
    assert!(e.contains("not connected"), "{e}");
}

#[test]
fn json_shapes_match_the_documented_api() {
    let v = serde_json::json!({
        "fixtures": [{"face": "-x"}, {"box": {"min": [0, 0, 0], "max": [1, 2, 3]}}],
        "loads": [{"pick": {"sphere": {"center": [1, 2, 3], "radius": 2}}, "force": [0, 0, -5]}],
        "voxel": 1.5, "angles": [0, 10]
    });
    let p: SweepParams = serde_json::from_value(v.clone()).unwrap();
    assert_eq!(p.case.fixtures[0], Pick::Face(Face::NegX));
    assert_eq!((p.case.voxel, p.angles.unwrap().len()), (Some(1.5), 2));
    let c: LoadCase = serde_json::from_value(v).unwrap();
    assert_eq!(serde_json::to_value(&c).unwrap()["fixtures"][0], serde_json::json!({"face": "-x"}));
    assert_eq!(base64(&[1.0]), "AACAPw==");
}

#[test]
fn infill_table_covers_every_pattern_and_reaches_solid() {
    let (_, f, _) = solid();
    for p in crate::settings::INFILLS {
        assert_eq!(infill_law(p).pattern, *p);
        let (a, b, full) = (Phase::infill(&f, p, 0.15), Phase::infill(&f, p, 0.3), Phase::infill(&f, p, 1.0));
        assert!(a.e_xy < b.e_xy && a.s_z < b.s_z && a.e_z <= f.mech_e_z * infill_law(p).deposited(0.15) * 1.0001);
        close(full.s_shear, f.mech_s_shear, 1e-9);
    }
}

#[test]
fn sweep_reports_reachable_angles() {
    let m = shapes::cuboid(10.0, 10.0, 40.0);
    let (p, f, r) = solid();
    let case = LoadCase { voxel: Some(1.0), ..pull(Face::NegZ, Face::PosZ, [0.0, 0.0, 500.0]) };
    let params = SweepParams { case, angles: Some(vec![0.0, 10.0, 45.0]), azimuths: Some(vec![0.0, 90.0]) };
    let s = quiet(|c| sweep(Setup { mesh: &m, process: &p, filament: &f, printer: &r, lines: &[] }, &params, c)).unwrap();
    assert_eq!(s.rows.iter().filter(|r| r.mode == FieldMode::Planar).count(), 1);
    let steep = s.rows.iter().find(|r| r.mode == FieldMode::Tilt && r.angle == 45.0).unwrap();
    assert!(!steep.printable && steep.limited_angle < 31.0, "{steep:?}");
    assert!(s.best.verified && s.best.safety_factor >= s.rows[0].safety_factor);
    assert!(s.best.mode != FieldMode::Planar && s.best.limited_angle > 10.0, "{:?}", s.best);
}

#[test]
fn optimizer_gains_from_tilt_and_never_regresses() {
    // A slim column pulled along z: only inclined layers relieve the bonds.
    let m = shapes::cuboid(10.0, 10.0, 40.0);
    let (p, mut f, r) = solid();
    f.mech_s_shear = 40.0;
    let setup = Setup { mesh: &m, process: &p, filament: &f, printer: &r, lines: &[] };
    let case = LoadCase { voxel: Some(1.25), ..pull(Face::NegZ, Face::PosZ, [0.0, 0.0, 500.0]) };
    let o = quiet(|c| optimize(setup, &OptimizeParams { case: case.clone(), ..Default::default() }, c)).unwrap();
    println!("{}", serde_json::to_string_pretty(&o).unwrap());
    // Lying down, the same column carries the load along its layers.
    assert!(o.notes[0].contains("Turn the part first"), "{:?}", o.notes);
    assert!(o.gain > 0.05 && o.best.field.mode != FieldMode::Planar, "{}", o.gain);
    let mut q = p.clone();
    o.best.apply(&mut q);
    let again = quiet(|c| analyze(Setup { process: &q, ..setup }, &case, c)).unwrap();
    close(again.safety_factor, o.best.safety_factor, 0.01);
    assert!(build_field(&setup, &o.best.field).limited > 0.99);
    // Pulling a lying bar along its layers leaves nothing to gain from curvature.
    let m = shapes::cuboid(40.0, 10.0, 10.0);
    let setup = Setup { mesh: &m, ..setup };
    let case = LoadCase { voxel: Some(1.25), ..pull(Face::NegX, Face::PosX, [500.0, 0.0, 0.0]) };
    let o = quiet(|c| optimize(setup, &OptimizeParams { case, ..Default::default() }, c)).unwrap();
    assert!(o.gain >= 0.0 && o.best.safety_factor >= o.baseline.safety_factor);
    assert_eq!(o.best.field, p.field().unwrap());
}

/// Timings on a realistic part. Run with `--release -- --ignored --nocapture timing`.
#[test]
#[ignore]
fn timing() {
    let clock = |label: &str, f: &mut dyn FnMut() -> String| {
        let t = std::time::Instant::now();
        let r = f();
        println!("{label}: {:.2} s  {r}", t.elapsed().as_secs_f64());
    };
    let (_, _, r) = solid();
    let p = Process::default();
    let f = crate::materials::by_kind("PLA").filament();
    let mut plate = shapes::cuboid(120.0, 80.0, 3.0);
    plate.place([110.0, 110.0]);
    let bend = |fix: Pick, at: Pick, force: V3| LoadCase { fixtures: vec![fix], loads: vec![Load { pick: at, force, case: 0 }], ..Default::default() };
    let parts = [
        ("bracket", shapes::l_bracket(60.0, 50.0, 25.0, 8.0), bend(Pick::Face(Face::NegX), Pick::Face(Face::PosX), [0.0, 0.0, -60.0])),
        ("bracket on foot", shapes::l_bracket(60.0, 50.0, 25.0, 8.0), bend(Pick::Face(Face::NegZ), Pick::Face(Face::PosZ), [60.0, 0.0, 0.0])),
        ("column", shapes::cuboid(12.0, 12.0, 60.0), bend(Pick::Face(Face::NegZ), Pick::Face(Face::PosZ), [30.0, 0.0, 300.0])),
        ("plate", plate, bend(Pick::Face(Face::NegX), Pick::Face(Face::PosX), [0.0, 0.0, -10.0])),
        ("dome", shapes::dome(60.0, 10.0, 12.0), bend(Pick::Face(Face::NegZ), Pick::Sphere { center: [30.0, 30.0, 22.0], radius: 6.0 }, [100.0, 0.0, 0.0])),
    ];
    for (name, mesh, case) in &parts {
        let s = Setup { mesh, process: &p, filament: &f, printer: &r, lines: &[] };
        clock(&format!("{name} analyze"), &mut || {
            let a = quiet(|c| analyze(s, case, c)).unwrap();
            format!("SF {:.3} {:?} {:?} {} elements {} iterations, {} | {:?}", a.safety_factor, a.failure_mode, a.failure_region, a.elements, a.iterations, a.hint, a.warnings)
        });
        clock(&format!("{name} sweep"), &mut || {
            let w = quiet(|c| sweep(s, &SweepParams { case: case.clone(), ..Default::default() }, c)).unwrap();
            let screened = w.rows.iter().map(|r| r.safety_factor).fold(0.0, f64::max);
            format!("planar {:.3}, max row {screened:.3}, best {:?}", w.rows[0].safety_factor, w.best)
        });
        clock(&format!("{name} optimize"), &mut || {
            let o = quiet(|c| optimize(s, &OptimizeParams { case: case.clone(), ..Default::default() }, c)).unwrap();
            let c: Vec<String> = std::iter::once(&o.baseline).chain(&o.candidates).map(|c| format!("\n    {:.3} {:?} {:.1} g {:.1} deg {:?} {} [{}]", c.safety_factor, c.failure_mode, c.mass_g, c.max_slope_deg, c.field.mode, serde_json::to_string(&c.settings).unwrap(), c.label)).collect();
            format!("gain {:.3}{}\n    {:?}\n    {:?}", o.gain, c.concat(), o.orientations.iter().map(|o| (o.up, o.safety_factor)).collect::<Vec<_>>(), o.notes)
        });
    }
}

#[test]
fn generic_material_data_is_flagged() {
    let mut f = crate::materials::by_kind("PETG").filament();
    assert!(material_note(&f).unwrap().contains("factor of two"));
    f.mech_s_z = 21.3;
    assert!(material_note(&f).is_none());
}

/// Solid between two polylines of equal length, extruded from z = 0.
fn strip(a: &[[f64; 2]], b: &[[f64; 2]], z: f64) -> Mesh {
    let mut t = vec![];
    let mut quad = |p: [V3; 4]| t.extend([[p[0], p[1], p[2]], [p[0], p[2], p[3]]]);
    let at = |p: [f64; 2], z: f64| [p[0], p[1], z];
    for i in 0..a.len() - 1 {
        let (p, q, r, s) = (a[i], b[i], b[i + 1], a[i + 1]);
        quad([at(p, z), at(q, z), at(r, z), at(s, z)]);
        quad([at(p, 0.0), at(s, 0.0), at(r, 0.0), at(q, 0.0)]);
        quad([at(q, 0.0), at(r, 0.0), at(r, z), at(q, z)]);
        quad([at(s, 0.0), at(p, 0.0), at(p, z), at(s, z)]);
    }
    let e = a.len() - 1;
    if a[0] != a[e] {
        quad([at(a[0], 0.0), at(b[0], 0.0), at(b[0], z), at(a[0], z)]);
        quad([at(b[e], 0.0), at(a[e], 0.0), at(a[e], z), at(b[e], z)]);
    }
    let mut m = Mesh::from_triangles(t);
    if m.volume() < 0.0 {
        m.t.iter_mut().for_each(|t| t.swap(1, 2));
    }
    m
}
/// Arched lever with an eye at each end, resting on the plate.
fn lever() -> (Mesh, LoadCase) {
    let arc = |c: [f64; 2], r: f64, a: f64, b: f64| -> Vec<[f64; 2]> {
        (0..=48).map(|i| (a + (b - a) * i as f64 / 48.0).to_radians()).map(|t| [c[0] + r * t.cos(), c[1] + r * t.sin()]).collect()
    };
    let end = |a: f64| [110.0 + 50.0 * a.to_radians().cos(), 80.0 + 50.0 * a.to_radians().sin()];
    let (p, q) = (end(150.0), end(30.0));
    let mut m = strip(&arc([110.0, 80.0], 45.0, 38.0, 142.0), &arc([110.0, 80.0], 55.0, 38.0, 142.0), 8.0);
    for c in [p, q] {
        let mut hole = arc(c, 4.0, 0.0, 360.0);
        let mut rim = arc(c, 9.0, 0.0, 360.0);
        (hole[48], rim[48]) = (hole[0], rim[0]);
        m.append(&strip(&hole, &rim, 8.0));
    }
    let eye = |c: [f64; 2]| Pick::Box { min: [c[0] - 4.3, c[1] - 4.3, 0.5], max: [c[0] + 4.3, c[1] + 4.3, 7.5] };
    (m, LoadCase { fixtures: vec![eye(p)], loads: vec![Load { pick: eye(q), force: [0.0, -40.0, 0.0], case: 0 }], ..Default::default() })
}

#[test]
fn optimizer_and_sweep_report_the_same_numbers_as_analyze() {
    let (mesh, case) = lever();
    let (p, f, r) = (Process::default(), crate::materials::by_kind("PLA").filament(), Printer::default());
    let s = Setup { mesh: &mesh, process: &p, filament: &f, printer: &r, lines: &[] };
    let a = quiet(|c| analyze(s, &case, c)).unwrap();
    let w = quiet(|c| sweep(s, &SweepParams { case: case.clone(), angles: Some(vec![10.0]), azimuths: Some(vec![0.0]) }, c)).unwrap();
    let o = quiet(|c| optimize(s, &OptimizeParams { case: case.clone(), ..Default::default() }, c)).unwrap();
    println!("analyze {} ({} elements), sweep {}, optimize {} -> {}", a.safety_factor, a.elements, w.rows[0].safety_factor, o.baseline.safety_factor, o.best.safety_factor);
    close(w.rows[0].safety_factor, a.safety_factor, 0.02);
    close(o.baseline.safety_factor, a.safety_factor, 0.02);
    close(o.orientations[0].safety_factor, a.safety_factor, 0.02);
    close(o.baseline.mass_g, a.mass_g, 0.001);
    let mut q = p.clone();
    o.best.apply(&mut q);
    let b = quiet(|c| analyze(Setup { process: &q, ..s }, &case, c)).unwrap();
    close(o.best.safety_factor, b.safety_factor, 0.02);
}

#[test]
#[ignore = "prints how far the gain of a layer shape depends on the grid"]
fn shape_gain_noise() {
    let (p, f, r) = (Process::default(), crate::materials::by_kind("PLA").filament(), Printer::default());
    let on = |fix: Face, at: Face, force: V3| LoadCase { fixtures: vec![Pick::Face(fix)], loads: vec![Load { pick: Pick::Face(at), force, case: 0 }], ..Default::default() };
    let (arm, arm_case) = lever();
    let parts = [
        ("dome plate", shapes::dome(60.0, 5.0, 4.0), on(Face::NegX, Face::PosX, [0.0, 0.0, -60.0])),
        ("lever", arm, arm_case),
        ("bracket", shapes::l_bracket(60.0, 50.0, 25.0, 8.0), on(Face::NegX, Face::PosX, [0.0, 0.0, -60.0])),
        ("column", shapes::cuboid(12.0, 12.0, 60.0), on(Face::NegZ, Face::PosZ, [30.0, 0.0, 300.0])),
    ];
    for (name, mesh, case) in &parts {
        let s = Setup { mesh, process: &p, filament: &f, printer: &r, lines: &[] };
        for angle in [0.14, 1.0, 2.0, 4.0, 8.0] {
            for azimuth in [0.0, 90.0, 180.0] {
                let mut t = String::new();
                for n in [30e3, 60e3, 90e3, 130e3, 180e3f64] {
                    let case = LoadCase { voxel: Some((mesh.volume() / n).cbrt()), ..case.clone() };
                    let model = Model::new(s, &case, FINE).unwrap();
                    let l = Layout::new(&p, &r);
                    let flat = quiet(|c| model.solve(&Field::planar(), &l, None, c)).unwrap();
                    let field = build_field(&s, &FieldSpec { mode: FieldMode::Tilt, angle, azimuth, ..Default::default() });
                    let v = quiet(|c| model.solve(&field, &l, Some(&flat.u), c)).unwrap().verdict().safety();
                    t += &format!(" {:+6.2}%", (v / flat.verdict().safety() - 1.0) * 100.0);
                }
                println!("{name} {angle} at {azimuth}: {t}");
            }
        }
    }
}

#[test]
fn a_negligible_curve_does_not_win() {
    let (p, f, r) = (Process::default(), crate::materials::by_kind("PLA").filament(), Printer::default());
    let m = shapes::dome(60.0, 5.0, 4.0);
    let case = LoadCase {
        fixtures: vec![Pick::Face(Face::NegX)],
        loads: vec![Load { pick: Pick::Face(Face::PosX), force: [0.0, 0.0, -60.0], case: 0 }],
        voxel: Some(1.0),
        ..Default::default()
    };
    let o = quiet(|c| optimize(Setup { mesh: &m, process: &p, filament: &f, printer: &r, lines: &[] }, &OptimizeParams { case, ..Default::default() }, c)).unwrap();
    assert!(o.best.field.mode == FieldMode::Planar && o.gain > 0.05, "{:?} {}", o.best, o.gain);
    assert!(o.notes.iter().any(|n| n.contains("flat layers are recommended")), "{:?}", o.notes);
}

#[test]
fn honeycomb_on_tilted_layers_is_flagged() {
    let m = shapes::cuboid(15.0, 15.0, 15.0);
    let (f, r) = (crate::materials::by_kind("PLA").filament(), Printer::default());
    let case = LoadCase { voxel: Some(1.5), ..pull(Face::NegX, Face::PosX, [50.0, 0.0, 0.0]) };
    for (pattern, angle, want) in [("honeycomb", 18.0, true), ("honeycomb", 5.0, false), ("cubic", 18.0, false)] {
        let mut p = Process { sparse_infill_pattern: pattern.into(), ..Default::default() };
        p.set_field(&FieldSpec { mode: FieldMode::Tilt, angle, ..p.field().unwrap() });
        let a = quiet(|c| analyze(Setup { mesh: &m, process: &p, filament: &f, printer: &r, lines: &[] }, &case, c)).unwrap();
        assert_eq!(a.warnings.iter().any(|w| w.starts_with("Honeycomb")), want, "{pattern} {angle}");
    }
}

#[test]
fn a_hole_is_held_by_its_wall_and_not_by_the_square_around_it() {
    let arc = |r: f64| -> Vec<[f64; 2]> { (0..=60).map(|i| (i as f64 * 6.0).to_radians()).map(|t| [30.0 + r * t.cos(), 30.0 + r * t.sin()]).collect() };
    let (mut hole, mut rim) = (arc(9.0), arc(21.0));
    (hole[60], rim[60]) = (hole[0], rim[0]);
    let m = strip(&hole, &rim, 8.0);
    let f = surface::Faces::new(&m);
    let radius = |p: V3| ((p[0] - 30.0).powi(2) + (p[1] - 30.0).powi(2)).sqrt();
    let wall = (0..m.t.len()).find(|&t| f.normals[t][2].abs() < 0.1 && m.tri(&m.t[t]).iter().all(|p| radius(*p) < 9.1)).unwrap();
    let set = f.grow(wall, true);
    close(set.iter().map(|&t| f.areas[t]).sum(), std::f64::consts::TAU * 9.0 * 8.0, 0.01);
    for h in [0.7, 1.0, 1.6] {
        let on = Pick::Surface { triangle: wall as u32, curved: true };
        let mut c = LoadCase { fixtures: vec![on.clone()], voxel: Some(h), ..pull(Face::NegX, Face::PosX, [0.0, 0.0, -50.0]) };
        let v = voxel::Voxels::new(&m, &c, 9e4).unwrap();
        let at: Vec<V3> = v.node_coord.iter().map(|n| std::array::from_fn(|k| v.cols.o[k] + v.cols.h[k] * n[k] as f64)).collect();
        let held: Vec<V3> = at.iter().zip(&v.fixed).filter(|x| *x.1).map(|x| *x.0).collect();
        let far = held.iter().map(|p| radius(*p)).fold(0.0, f64::max);
        assert!(far < 9.0 + 1.5 * h, "voxel {h}: held out to {far}");
        // All the way round and over the full height.
        for q in 0..8 {
            let a = (q as f64 * 45.0 + 10.0).to_radians();
            assert!(held.iter().any(|p| (p[0] - 30.0) * a.cos() + (p[1] - 30.0) * a.sin() > 8.0), "voxel {h}: open at {q}");
        }
        let z = held.iter().fold((f64::INFINITY, 0.0f64), |a, p| (a.0.min(p[2]), a.1.max(p[2])));
        assert!(z.0 < h && z.1 > 8.0 - h, "{z:?}");
        // The same wall carries the full load.
        c.fixtures = vec![Pick::Face(Face::NegX)];
        c.loads[0].pick = on;
        let v = voxel::Voxels::new(&m, &c, 9e4).unwrap();
        close(v.force[0].chunks(3).map(|f| f[2]).sum(), -50.0, 1e-9);
    }
    let bad = LoadCase { fixtures: vec![Pick::Surface { triangle: 99999, curved: false }], ..pull(Face::NegX, Face::PosX, [1.0; 3]) };
    assert!(voxel::Voxels::new(&m, &bad, 9e4).err().unwrap().to_string().contains("no triangle"));
}

#[test]
fn a_sloped_face_does_not_take_in_its_neighbours() {
    // A wedge: the slope's box is the whole part.
    let mut m = shapes::cuboid(30.0, 20.0, 10.0);
    m.map(|p| if p[2] > 5.0 { [p[0], p[1], 4.0 + p[0] * 0.4] } else { p });
    let f = surface::Faces::new(&m);
    let slope = (0..m.t.len()).find(|&t| f.normals[t][2] > 0.5).unwrap();
    let c = LoadCase { fixtures: vec![Pick::Surface { triangle: slope as u32, curved: false }], voxel: Some(1.0), ..pull(Face::NegX, Face::NegZ, [0.0, 0.0, -50.0]) };
    let v = voxel::Voxels::new(&m, &c, 9e4).unwrap();
    let low = v.node_coord.iter().zip(&v.fixed).filter(|x| *x.1).map(|(n, _)| {
        let p: V3 = std::array::from_fn(|k| v.cols.o[k] + v.cols.h[k] * n[k] as f64);
        p[2] - (4.0 + p[0] * 0.4)
    });
    assert!(low.fold(f64::INFINITY, f64::min) > -2.0);
}

fn coupon(kind: &str) -> Phase {
    Phase::solid(&crate::materials::MATERIALS.iter().find(|m| m.name == kind).unwrap().filament())
}
fn laid(angles: &[f64]) -> Plies {
    let mut p = Plies::default();
    angles.iter().for_each(|a| p.add(bin(*a), 1.0 / angles.len() as f64));
    p
}

/// Jiang and Smith 2016, tab. 3: tensile strength of flat coupons without walls with
/// lines at 0, +-45, 45 and 90 degrees to the pull.
#[test]
fn line_directions_match_measured_coupons() {
    let measured = [("PLA", [60.0, 52.2, 49.6, 45.5]), ("ABS", [38.2, 34.7, 34.8, 32.4]), ("PETG", [46.1, 41.3, 41.9, 41.4]), ("PLA-CF", [68.4, 54.6, 50.7, 43.7]), ("ABS-CF", [50.9, 29.2, 30.1, 27.3]), ("PETG-CF", [68.3, 50.9, 45.2, 42.6])];
    let z = [0.0, 0.0, 1.0];
    for (name, m) in measured {
        let p = coupon(name);
        let at = |a: &[f64]| 1.0 / p.laid_utilization(&[p.s_xy, 0.0, 0.0, 0.0, 0.0, 0.0], z, &laid(a)).0;
        let got = [at(&[0.0]), at(&[45.0, 135.0]), at(&[45.0]), at(&[90.0])];
        println!("{name}: {got:.2?} measured {:.2?}", m.map(|x| x / m[0]));
        for (g, m) in got.iter().zip(m.map(|x| x / m[0])) {
            assert!((g / m - 1.0).abs() < 0.16, "{name}: {g} vs {m}");
        }
    }
}

#[test]
fn directed_stiffness_is_consistent() {
    let mut p = coupon("PLA-CF");
    let z = [0.0, 0.0, 1.0];
    let young = |c: &M6, k: usize| 1.0 / solve6(c, std::array::from_fn(|i| (i == k) as u8 as f64))[k];
    let c = p.laid(&laid(&[0.0]), z);
    close(young(&c, 0), p.e_xy, 1e-9);
    close(young(&c, 1), p.e_xy * p.line_e, 1e-9);
    close(young(&c, 2), p.e_z, 1e-9);
    close(young(&p.laid(&laid(&[90.0]), z), 1), p.e_xy, 1e-9);
    // Without a difference between directions, the undirected formula comes out.
    let n = crate::mesh::normalize([0.3, -0.2, 1.0]);
    p.line_e = 0.9989;
    let (a, b) = (p.laid(&laid(&[30.0, 120.0]), n), p.stiffness(n));
    (0..36).for_each(|i| assert!((a[i / 6][i % 6] - b[i / 6][i % 6]).abs() < 3e-3 * p.e_xy, "{i}: {} vs {}", a[i / 6][i % 6], b[i / 6][i % 6]));
}

/// Plate with a hole, Schiele et al. 2026: solid PLA, no walls, breaking loads in N.
fn holed() -> (Mesh, LoadCase, Process) {
    let c: Vec<[f64; 2]> = (0..=96).map(|i| (i as f64 * 3.75).to_radians()).map(|t| [2.5 * t.cos(), 2.5 * t.sin()]).collect();
    let r: Vec<[f64; 2]> = c.iter().map(|p| { let k = (25.0 / p[0].abs().max(1e-9)).min(7.5 / p[1].abs().max(1e-9)); [p[0] * k, p[1] * k] }).collect();
    let (mut c, mut r) = (c, r);
    (c[96], r[96]) = (c[0], r[0]);
    let p = Process { sparse_infill_density: 100.0, wall_loops: 0, layer_height: 0.2, ..Default::default() };
    (strip(&c, &r, 3.0), LoadCase { voxel: Some(0.5), ..pull(Face::NegX, Face::PosX, [1500.0, 0.0, 0.0]) }, p)
}
#[test]
fn plate_with_a_hole_breaks_in_the_measured_order() {
    let (m, case, p) = holed();
    let (f, r) = (crate::materials::by_kind("PLA").filament(), Printer::default());
    let run = |angles: &[f64], outline: bool| {
        let lines = [LineZone { z: [0.0, 9.0], angles: angles.to_vec(), outline, ..Default::default() }];
        quiet(|c| analyze(Setup { mesh: &m, process: &p, filament: &f, printer: &r, lines: &lines }, &case, c)).unwrap()
    };
    let (a, b, c, d) = (run(&[0.0, 90.0], false), run(&[45.0, 135.0], false), run(&[0.0], false), run(&[], true));
    let [a, b, c, d] = [a, b, c, d].map(|r| r.safety_factor * 1500.0);
    println!("0/90 {a:.0} (1312), 45 {b:.0} (1351), along {c:.0} (1530), around the hole {d:.0} (1681)");
    println!("relative to 0/90: {:.3} (1.030), {:.3} (1.166), {:.3} (1.281)", b / a, c / a, d / a);
    assert!(c > a * 1.05 && c > b * 1.05 && d > a);
}

/// How much lines that follow the stress everywhere could add to the plans that
/// `optimize` makes. The bound ignores gaps, seams and turns, so real lines gain less.
#[test]
#[ignore = "prints a study; see docs/infill-study.md"]
fn curved_lines_bound() {
    let on = |fix: Face, at: Face, force: V3| LoadCase { fixtures: vec![Pick::Face(fix)], loads: vec![Load { pick: Pick::Face(at), force, case: 0 }], ..Default::default() };
    let (arm, arm_case) = lever();
    let (plate, plate_case, _) = holed();
    let arc = |r: f64| -> Vec<[f64; 2]> { (0..=60).map(|i| (i as f64 * 4.0 - 90.0f64).to_radians()).map(|t| [r * t.cos(), r * t.sin()]).collect() };
    let hook = strip(&arc(15.0), &arc(27.0), 8.0);
    let mut two = plate_case.clone();
    two.loads.push(Load { force: [0.0, 300.0, 0.0], case: 1, ..two.loads[0].clone() });
    let parts = [
        ("plate with hole, 1 case", &plate, plate_case),
        ("plate with hole, 2 cases", &plate, two),
        ("lever", &arm, arm_case),
        ("hook", &hook, on(Face::NegY, Face::PosY, [0.0, 60.0, 0.0])),
        ("bracket", &shapes::l_bracket(60.0, 50.0, 25.0, 8.0), on(Face::NegX, Face::PosX, [0.0, 0.0, -60.0])),
        ("flat bar", &shapes::cuboid(80.0, 20.0, 5.0), on(Face::NegX, Face::PosX, [2000.0, 0.0, 0.0])),
    ];
    println!("| Part | Material | Walls | Infill | Crossed | Planned | Everywhere ideal | Plan gain | Left for curves | Plan |");
    let r = Printer::default();
    let rows: Vec<String> = parts
        .par_iter()
        .flat_map_iter(|(name, mesh, case)| {
            let r = &r;
            ["PLA", "PETG-CF"].into_iter().flat_map(move |kind| {
                [(0, 100.0), (2, 100.0), (3, 20.0)].into_iter().map(move |(walls, infill)| {
                    let f = crate::materials::MATERIALS.iter().find(|m| m.name == kind).unwrap().filament();
                    let p = Process { wall_loops: walls, sparse_infill_density: infill, ..Default::default() };
                    let s = Setup { mesh, process: &p, filament: &f, printer: r, lines: &[] };
                    let m = Model::new(s, &LoadCase { voxel: None, ..case.clone() }, 30e3).unwrap();
                    let (l, flat) = (Layout::new(&p, r), Field::planar());
                    let a = quiet(|c| m.solve(&flat, &l, None, c)).unwrap();
                    let plan = search::best_lines(&m, &l, &flat, &a);
                    let b = quiet(|c| m.solve_lines(&flat, &l, &plan, Some(&a.u), c)).unwrap();
                    let up = [0.0, 0.0, 1.0];
                    let ideal = b.stresses.with_plies(|_, e| {
                        let worst_of = |k: u8| {
                            let mut one = Plies::default();
                            one.add(k, 1.0);
                            b.stresses.0.iter().filter_map(|c| c.phase[e][0].as_ref().map(|s| worst(s, |s| c.law[0].laid_utilization(s, up, &one)).0)).fold(0.0, f64::max)
                        };
                        let k = (0..BINS as u8).min_by(|a, b| worst_of(*a).total_cmp(&worst_of(*b))).unwrap();
                        let mut p = Plies::default();
                        p.add(k, 1.0);
                        p
                    });
                    let (x, y, z) = (a.verdict().safety(), b.verdict().safety(), ideal.safety(|_| up));
                    format!("| {name} | {kind} | {walls} | {infill} | {x:.2} | {y:.2} | {z:.2} | {:+.0}% | {:+.0}% | {} |", (y / x - 1.0) * 100.0, (z / y - 1.0) * 100.0, plan.iter().map(|z| if z.outline { "outline".into() } else { format!("{:?}", z.angles) }).collect::<Vec<_>>().join("; "))
                })
            })
        })
        .collect();
    rows.iter().for_each(|r| println!("{r}"));
}

#[test]
fn separate_load_cases_do_not_cancel_out() {
    let m = shapes::cuboid(40.0, 10.0, 10.0);
    let (p, f, r) = solid();
    let s = Setup { mesh: &m, process: &p, filament: &f, printer: &r, lines: &[] };
    let load = |f: V3, case: u32| Load { pick: Pick::Face(Face::PosX), force: f, case };
    let run = |loads: Vec<Load>| quiet(|c| analyze(s, &LoadCase { fixtures: vec![Pick::Face(Face::NegX)], loads, voxel: Some(1.25), ..Default::default() }, c)).unwrap();
    let (up, down) = ([0.0, 0.0, 60.0], [0.0, 0.0, -90.0]);
    let (a, b) = (run(vec![load(up, 0)]), run(vec![load(down, 0)]));
    let both = run(vec![load(up, 1), load(down, 4)]);
    let mixed = run(vec![load(up, 1), load(down, 1)]);
    close(both.safety_factor, a.safety_factor.min(b.safety_factor), 1e-3);
    assert_eq!((both.case, both.cases.len(), both.cases[0].case), (4, 2, 1));
    close(both.cases[0].safety_factor, a.safety_factor, 1e-3);
    assert!(mixed.safety_factor > both.safety_factor * 1.5 && mixed.cases.len() == 1);
    let warned = |r: &StrengthReport| r.warnings.iter().any(|w| w.contains("cancel out"));
    assert!(warned(&run(vec![load(up, 1), load([0.0, 0.0, -60.0], 1)])));
    assert!(!warned(&both) && !warned(&mixed) && !warned(&a));
    let e = quiet(|c| analyze(s, &LoadCase { fixtures: vec![Pick::Face(Face::NegX)], loads: vec![load(up, 0), load([0.0; 3], 2)], ..Default::default() }, c)).unwrap_err().to_string();
    assert!(e.contains("Load case 2"), "{e}");
}

#[test]
fn lines_turn_towards_the_load_and_still_cross() {
    let m = shapes::cuboid(60.0, 16.0, 4.0);
    let f = crate::materials::by_kind("PLA").filament();
    let r = Printer::default();
    let p = Process { sparse_infill_density: 100.0, ..Default::default() };
    let plan = |loads: Vec<Load>| {
        let s = Setup { mesh: &m, process: &p, filament: &f, printer: &r, lines: &[] };
        let c = LoadCase { fixtures: vec![Pick::Face(Face::NegX)], loads, voxel: Some(1.0), ..Default::default() };
        let model = Model::new(s, &c, FINE).unwrap();
        let l = Layout::new(&p, &r);
        let a = quiet(|c| model.solve(&Field::planar(), &l, None, c)).unwrap();
        let z = search::best_lines(&model, &l, &Field::planar(), &a);
        let b = quiet(|c| model.solve_lines(&Field::planar(), &l, &z, None, c)).unwrap();
        println!("{z:?} {} -> {}", a.verdict().safety(), b.verdict().safety());
        (z, b.verdict().safety() / a.verdict().safety())
    };
    let bend = Load { pick: Pick::Face(Face::PosX), force: [0.0, 0.0, -30.0], case: 0 };
    let (z, gain) = plan(vec![bend.clone()]);
    let off = |a: f64| a.min(180.0 - a);
    assert!(gain > 1.03 && !z.is_empty() && z.iter().all(|z| off(z.angles[0]) <= 15.0), "{gain} {z:?}");
    // Every plan keeps lines that cross.
    assert!(z.iter().all(|z| z.angles.iter().any(|a| off((a - z.angles[0]).abs()) >= 30.0)));
}

/// Whether layers should change their shape on the way up: the best single tilt for the
/// whole part against the best tilt for each fifth of its height. The second is a bound,
/// because real layers would have to blend from one shape into the next.
#[test]
#[ignore = "prints a study; see docs/infill-study.md"]
fn changing_shape_with_height_bound() {
    let on = |fix: Face, at: Face, force: V3| LoadCase { fixtures: vec![Pick::Face(fix)], loads: vec![Load { pick: Pick::Face(at), force, case: 0 }], ..Default::default() };
    let (arm, arm_case) = lever();
    let mut post = shapes::cuboid(12.0, 12.0, 60.0);
    let mut foot = shapes::cuboid(40.0, 40.0, 6.0);
    foot.map(|p| [p[0], p[1], p[2] - 5.9]);
    post.append(&foot);
    let parts = [
        ("column, bent", shapes::cuboid(12.0, 12.0, 60.0), on(Face::NegZ, Face::PosZ, [30.0, 0.0, 0.0])),
        ("column, pulled", shapes::cuboid(12.0, 12.0, 60.0), on(Face::NegZ, Face::PosZ, [0.0, 0.0, 600.0])),
        ("post on a foot, bent", post, on(Face::NegZ, Face::PosZ, [30.0, 0.0, 0.0])),
        ("lever", arm, arm_case),
        ("bracket", shapes::l_bracket(60.0, 50.0, 25.0, 8.0), on(Face::NegX, Face::PosX, [0.0, 0.0, -60.0])),
        ("dome plate", shapes::dome(60.0, 5.0, 4.0), on(Face::NegX, Face::PosX, [0.0, 0.0, -60.0])),
    ];
    let (f, r, p) = (crate::materials::by_kind("PLA").filament(), Printer::default(), Process::default());
    println!("| Part | Flat | One tilt | A tilt per fifth | One tilt gains | Changing adds |");
    for (name, mesh, case) in &parts {
        let s = Setup { mesh, process: &p, filament: &f, printer: &r, lines: &[] };
        let m = Model::new(s, case, 30e3).unwrap();
        let a = quiet(|c| m.solve(&Field::planar(), &Layout::new(&p, &r), None, c)).unwrap();
        let (lo, hi) = mesh.bounds();
        let tilts: Vec<V3> = [0.0f64, 5.0, 10.0, 15.0, 20.0]
            .iter()
            .flat_map(|a| (0..8).map(move |k| (a.to_radians(), (k as f64 * 45.0).to_radians())))
            .map(|(a, z)| [-a.sin() * z.cos(), -a.sin() * z.sin(), a.cos()])
            .collect();
        let flat = a.verdict().safety();
        let one = tilts.iter().map(|n| a.stresses.safety(|_| *n)).fold(0.0, f64::max);
        let band = |z: f64| (((z - lo[2]) / (hi[2] - lo[2]) * 5.0) as usize).min(4);
        // Each fifth in turn takes the tilt that helps the whole most.
        let mut pick = [[0.0, 0.0, 1.0]; 5];
        for _ in 0..3 {
            for b in 0..5 {
                let score = |n: V3| {
                    let mut q = pick;
                    q[b] = n;
                    a.stresses.safety(|p| q[band(p[2])])
                };
                pick[b] = tilts.iter().copied().max_by(|x, y| score(*x).total_cmp(&score(*y))).unwrap();
            }
        }
        let each = a.stresses.safety(|p| pick[band(p[2])]).max(one);
        println!("| {name} | {flat:.2} | {one:.2} | {each:.2} | {:+.0}% | {:+.0}% |", (one / flat - 1.0) * 100.0, (each / one - 1.0) * 100.0);
    }
}

/// How much any layer shape could still add: every voxel takes its own best layer
/// direction, as if neighbours did not have to agree. No printable shape can beat it.
#[test]
#[ignore = "prints a study; see docs/infill-study.md"]
fn ideal_layer_shape_bound() {
    let on = |fix: Face, at: Face, force: V3| LoadCase { fixtures: vec![Pick::Face(fix)], loads: vec![Load { pick: Pick::Face(at), force, case: 0 }], ..Default::default() };
    let (arm, arm_case) = lever();
    let parts = [
        ("column, pulled", shapes::cuboid(12.0, 12.0, 60.0), on(Face::NegZ, Face::PosZ, [0.0, 0.0, 600.0])),
        ("column, bent", shapes::cuboid(12.0, 12.0, 60.0), on(Face::NegZ, Face::PosZ, [30.0, 0.0, 0.0])),
        ("block, sheared", shapes::cuboid(30.0, 20.0, 30.0), on(Face::NegZ, Face::PosZ, [600.0, 0.0, 0.0])),
        ("lever", arm, arm_case),
        ("bracket", shapes::l_bracket(60.0, 50.0, 25.0, 8.0), on(Face::NegX, Face::PosX, [0.0, 0.0, -60.0])),
        ("wide dome, pressed", shapes::dome(100.0, 15.0, 15.0), on(Face::NegZ, Face::PosZ, [0.0, 0.0, -300.0])),
    ];
    let (f, r, p) = (crate::materials::by_kind("PLA").filament(), Printer::default(), Process::default());
    println!("| Part | Flat | Best tilt | Best cone | Optimizer | Its shape | Its slope | Ideal 20 | Ideal 45 |");
    for (name, mesh, case) in &parts {
        let s = Setup { mesh, process: &p, filament: &f, printer: &r, lines: &[] };
        let m = Model::new(s, case, 30e3).unwrap();
        let a = quiet(|c| m.solve(&Field::planar(), &Layout::new(&p, &r), None, c)).unwrap();
        let c = &a.stresses;
        let of = |spec: &FieldSpec| { let f = build_field(&s, spec); (c.safety(|q| f.normal(q)), f.max_slope_deg) };
        let base = p.field().unwrap();
        let tilt = (1..=4).flat_map(|k| (0..12).map(move |z| (k as f64 * 5.0, z as f64 * 30.0))).map(|(angle, azimuth)| of(&FieldSpec { mode: FieldMode::Tilt, angle, azimuth, ..base.clone() }).0).fold(0.0, f64::max);
        let cone = (-4..=4).filter(|k| *k != 0).map(|k| of(&FieldSpec { mode: FieldMode::Cone, angle: k as f64 * 5.0, ..base.clone() }).0).fold(0.0, f64::max);
        let spec = quiet(|ctl| search::best_shape(&s, c, &base, ctl)).unwrap();
        let (got, slope) = of(&spec);
        let st = &c.0[0];
        let ideal = |max: f64| {
            let mut dirs = vec![[0.0, 0.0, 1.0]];
            for k in 1..=(max / 5.0) as usize {
                for z in 0..24 {
                    let (t, z) = ((k as f64 * 5.0).to_radians(), (z as f64 * 15.0).to_radians());
                    dirs.push([t.sin() * z.cos(), t.sin() * z.sin(), t.cos()]);
                }
            }
            // Walls and infill choose separately, because each is judged on its own.
            let q = (0..2).map(|k| {
                let u: Vec<Option<f64>> = (0..st.pos.len()).into_par_iter().map(|e| dirs.iter().filter_map(|n| st.check(e, k, *n)).map(|r| r.0).reduce(f64::min)).collect();
                st.phase_quantile(k, |e| u[e])
            });
            1.0 / q.fold(0.0, f64::max)
        };
        println!("| {name} | {:.2} | {tilt:.2} | {cone:.2} | {got:.2} | {:?} | {slope:.0} | {:.2} | {:.2} |", a.verdict().safety(), spec.mode, ideal(20.0), ideal(45.0));
    }
}
