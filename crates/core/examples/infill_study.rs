//! Stiffness and strength of real infill toolpaths on flat and curved layers.
//! Method and results: `docs/infill-study.md`.
//!
//! ```text
//! cargo run --release -p slicenp-core --example infill_study -- [--quick | --checks | --all] [--threads N] [--csv FILE] [--reuse FILE]
//! ```
//! The full run takes a while; `--quick` covers a few cases in under a minute.
//! `--reuse` takes finished cases from an earlier `--csv` file.
//! `--checks` runs the mesh, block-size and boundary-condition checks instead,
//! optionally for one `--pattern NAME`.

use slicenp_core::field::{FieldMode, FieldSpec};
use slicenp_core::gcode::{self, Cmd};
use slicenp_core::mesh::{shapes, V3};
use slicenp_core::plan::{self, Job, Object, Progress, Role};
use slicenp_core::profiles::Preset;
use slicenp_core::settings::{Filament, Printer, Process, INFILLS};
use slicenp_core::strength::homog::{free_sided_modulus, homogenize, pull, Block};
use slicenp_core::strength::{Control, Phase};
use std::collections::BTreeMap;
use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

const LAYER: f64 = 0.2;
/// Share of the printed volume that must reach its limit to count as failed.
const SHARE: f64 = 0.02;
/// Patterns carried over to curved layers.
const CURVED: [&str; 8] = ["gyroid", "cubic", "quartercubic", "triangles", "tri-hexagon", "grid", "honeycomb", "3dhoneycomb"];
const DENSITIES: [f64; 4] = [10.0, 15.0, 25.0, 40.0];

#[derive(Clone, Debug)]
struct Case {
    pattern: &'static str,
    density: f64,
    shape: &'static str,
    /// Evaluated block, mm.
    size: V3,
    /// Voxels per bead width and per layer.
    fine: (f64, usize),
    free: bool,
}

/// Blocks shrink with density so that each spans two or more infill cells.
fn size_for(density: f64) -> V3 {
    match density {
        d if d < 12.0 => [28.0, 28.0, 20.0],
        d if d < 20.0 => [24.0, 24.0, 18.0],
        d if d < 30.0 => [20.0, 20.0, 14.0],
        _ => [14.0, 14.0, 12.0],
    }
}
fn case(pattern: &'static str, density: f64, shape: &'static str) -> Case {
    Case { pattern, density, shape, size: size_for(density), fine: (2.0, 1), free: false }
}

fn shape(name: &str) -> FieldSpec {
    let f = FieldSpec { max_angle: 60.0, ..Default::default() };
    let wave = |wave_amplitude, wave_length| FieldSpec { mode: FieldMode::Wave, wave_amplitude, wave_length, ..f.clone() };
    match name {
        "planar" => f,
        "wave 0.6/12" => wave(0.6, 12.0),
        "wave 0.3/6" => wave(0.3, 6.0),
        "wave 1.0/12" => wave(1.0, 12.0),
        "tilt 10" => FieldSpec { mode: FieldMode::Tilt, angle: 10.0, ..f },
        "tilt 20" => FieldSpec { mode: FieldMode::Tilt, angle: 20.0, ..f },
        _ => panic!("unknown shape {name}"),
    }
}
const SHAPES: [&str; 5] = ["wave 0.6/12", "wave 0.3/6", "wave 1.0/12", "tilt 10", "tilt 20"];

fn material() -> Filament {
    Filament { filament_flow_ratio: 1.0, ..slicenp_core::materials::by_kind("PLA").filament() }
}

/// Slices a block without walls or skins and voxelizes the infill beads in its
/// core. Returns the block and the deposited volume fraction.
fn beads(c: &Case) -> (Block, f64) {
    let margin = [4.0, 4.0, 3.0];
    let outer: V3 = std::array::from_fn(|k| c.size[k] + 2.0 * margin[k]);
    let mut mesh = shapes::cuboid(outer[0], outer[1], outer[2]);
    mesh.place([110.0, 110.0]);
    let mut process = Process {
        layer_height: LAYER,
        initial_layer_print_height: LAYER,
        wall_loops: 0,
        top_shell_layers: 0,
        top_shell_thickness: 0.0,
        bottom_shell_layers: 0,
        bottom_shell_thickness: 0.0,
        minimum_sparse_infill_area: 0.0,
        sparse_infill_density: c.density,
        sparse_infill_pattern: c.pattern.into(),
        np_base_height: LAYER,
        np_cap_height: LAYER,
        ..Default::default()
    };
    process.set_field(&shape(c.shape));
    // The study is about the structure, so the toolhead is given unlimited clearance.
    let printer = Printer { np_nozzle_height: 200.0, np_cone_angle: 89.0, np_gantry_height: 1000.0, np_head_radius: 1.0, max_layer_height: 0.3, ..Default::default() };
    let filament = material();
    let feed = std::f64::consts::PI * filament.filament_diameter.powi(2) / 4.0;
    let job = Job {
        printer: Preset { settings: printer, raw: Default::default() },
        process: Preset { settings: process, raw: Default::default() },
        filaments: vec![Preset { settings: filament, raw: Default::default() }],
        objects: vec![Object { name: "block".into(), mesh, slot: 1, settings: Default::default(), mods: Default::default(), lines: vec![] }],
        changes: vec![],
    };
    let stop = AtomicBool::new(false);
    let pr = Progress { cancel: &stop, report: &|_, _| {} };
    let plan = plan::plan(&job, &pr).expect("plan");
    assert!(plan.field.limited > 0.99, "layer shape was limited");
    let out = gcode::write(&job, &plan, &pr).expect("gcode");

    let bead = plan.widths.sparse;
    let n: [usize; 3] = [
        (c.size[0] / (bead / c.fine.0)).round() as usize,
        (c.size[1] / (bead / c.fine.0)).round() as usize,
        (c.size[2] / LAYER).round() as usize * c.fine.1,
    ];
    let h: V3 = std::array::from_fn(|k| c.size[k] / n[k] as f64);
    let o = [110.0 - c.size[0] / 2.0, 110.0 - c.size[1] / 2.0, margin[2]];
    let sub = [3, 3, if plan.field.is_planar() { 1 } else { 3 }];
    let m: [usize; 3] = std::array::from_fn(|k| n[k] * sub[k]);
    let s: V3 = std::array::from_fn(|k| h[k] / sub[k] as f64);
    let mut hit = vec![false; m[0] * m[1] * m[2]];
    let mut deposited = 0.0;
    let mut pos = out.start;
    for cmd in &out.cmds {
        let Cmd::Move(mv) = cmd else { continue };
        let (a, b) = (std::mem::replace(&mut pos, mv.to), mv.to);
        let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let l2 = d[0] * d[0] + d[1] * d[1];
        if mv.role != Role::SparseInfill || mv.e <= 0.0 || l2 < 1e-12 {
            continue;
        }
        let th = mv.h as f64;
        let volume = mv.e * feed;
        deposited += volume * inside(a, b, th, o, c.size);
        // A rectangle of the bead's true volume and height.
        let r = volume / (l2.sqrt() * th) / 2.0;
        let range = |k: usize| {
            let (lo, hi) = (a[k].min(b[k]) - r - o[k], a[k].max(b[k]) + r - o[k]);
            ((lo / s[k]).floor().max(0.0) as usize)..((hi / s[k]).ceil().max(0.0) as usize).min(m[k])
        };
        for j in range(1) {
            for i in range(0) {
                let p = [o[0] + (i as f64 + 0.5) * s[0], o[1] + (j as f64 + 0.5) * s[1]];
                let t = (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / l2).clamp(0.0, 1.0);
                let q = [a[0] + t * d[0], a[1] + t * d[1]];
                if (p[0] - q[0]).hypot(p[1] - q[1]) > r {
                    continue;
                }
                // The cross-section follows the layer surface.
                let g = |p: [f64; 2]| plan.field.g(slicenp_core::geom::p2(p[0], p[1]));
                let top = a[2] + t * d[2] + g(p) - g(q) - o[2];
                let (k0, k1) = (((top - th) / s[2] - 0.5 + 1e-6).ceil().max(0.0) as usize, (top / s[2] - 0.5 + 1e-6).ceil().clamp(0.0, m[2] as f64) as usize);
                (k0..k1).for_each(|k| hit[i + m[0] * (j + m[1] * k)] = true);
            }
        }
    }
    let mut fill = vec![0f32; n[0] * n[1] * n[2]];
    let unit = 1.0 / (sub[0] * sub[1] * sub[2]) as f32;
    for (x, _) in hit.iter().enumerate().filter(|x| *x.1) {
        let (i, j, k) = (x % m[0] / sub[0], x / m[0] % m[1] / sub[1], x / (m[0] * m[1]) / sub[2]);
        fill[i + n[0] * (j + n[1] * k)] += unit;
    }
    let normal = (0..fill.len())
        .map(|x| {
            let i = [x % n[0], x / n[0] % n[1], x / (n[0] * n[1])];
            plan.field.normal(std::array::from_fn(|k| o[k] + (i[k] as f64 + 0.5) * h[k]))
        })
        .collect();
    (Block { n, h, fill, normal }, deposited / c.size.iter().product::<f64>())
}

/// Fraction of a segment's length inside the evaluated block.
fn inside(a: V3, b: V3, th: f64, o: V3, size: V3) -> f64 {
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for k in 0..3 {
        let drop = if k == 2 { th / 2.0 } else { 0.0 };
        let (p, d) = (a[k] - drop - o[k], b[k] - a[k]);
        if d.abs() < 1e-12 {
            if p < 0.0 || p > size[k] {
                return 0.0;
            }
            continue;
        }
        let (x, y) = (-p / d, (size[k] - p) / d);
        (t0, t1) = (t0.max(x.min(y)), t1.min(x.max(y)));
    }
    (t1 - t0).max(0.0)
}

/// All values relative to the solid printed material.
#[derive(Clone, Debug)]
struct Row {
    case: Case,
    /// Deposited volume fraction.
    rho: f64,
    /// Voxelized fraction; lower than `rho` where beads overlap.
    solid: f64,
    /// E along x, y, z; G xy, yz, zx.
    e: [f64; 6],
    /// Mean over in-layer directions (harmonic), smallest and largest.
    e_xy: [f64; 3],
    s: [f64; 6],
    s_xy: [f64; 3],
    /// z strength when 1% or 5% of the volume must fail instead.
    s_z_alt: [f64; 2],
    free: Option<[f64; 3]>,
    loose: f64,
    elements: usize,
    iterations: usize,
    converged: bool,
}

fn run(c: &Case) -> Option<Row> {
    let (b, rho) = beads(c);
    let law = Phase::solid(&material());
    let stop = AtomicBool::new(false);
    let ctl = Control::new(&stop, &|_, _| {});
    let r = homogenize(&b, &law, 1.5, &ctl).ok()?;
    let dir = |a: f64| [a.to_radians().cos(), a.to_radians().sin(), 0.0];
    let spread = |f: &dyn Fn(V3) -> f64, step: usize| {
        let v: Vec<f64> = (0..180).step_by(step).map(|a| f(dir(a as f64))).collect();
        [v.len() as f64 / v.iter().map(|x| 1.0 / x).sum::<f64>(), v.iter().cloned().fold(f64::MAX, f64::min), v.iter().cloned().fold(0.0, f64::max)]
    };
    let shear = |k: usize| -> [f64; 6] { std::array::from_fn(|i| (i == k) as u8 as f64) };
    let (x, y, z) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    let g_xy = law.e_xy / (2.0 * (1.0 + law.nu));
    let free = c.free.then(|| std::array::from_fn(|k| free_sided_modulus(&b, &law, k, &ctl).unwrap_or(0.0) / if k == 2 { law.e_z } else { law.e_xy }));
    Some(Row {
        case: c.clone(),
        rho,
        solid: r.solid,
        e: [r.young(x) / law.e_xy, r.young(y) / law.e_xy, r.young(z) / law.e_z, r.shear(3) / g_xy, r.shear(4) / law.g_z, r.shear(5) / law.g_z],
        e_xy: spread(&|d| r.young(d) / law.e_xy, 5),
        s: [
            r.strength(pull(x), SHARE) / law.s_xy,
            r.strength(pull(y), SHARE) / law.s_xy,
            r.strength(pull(z), SHARE) / law.s_z,
            r.strength(shear(3), SHARE) / law.s_xy * 3f64.sqrt(),
            r.strength(shear(4), SHARE) / law.s_shear,
            r.strength(shear(5), SHARE) / law.s_shear,
        ],
        s_xy: spread(&|d| r.strength(pull(d), SHARE) / law.s_xy, 15),
        s_z_alt: [0.01, 0.05].map(|q| r.strength(pull(z), q) / law.s_z),
        free,
        loose: r.loose,
        elements: r.elements,
        iterations: r.iterations,
        converged: r.converged,
    })
}

/// Rows of an earlier CSV file, for cases with the default block and mesh.
fn load(path: &str) -> Vec<Row> {
    let text = std::fs::read_to_string(path).expect("--reuse file");
    text.lines()
        .skip(1)
        .filter_map(|l| {
            let f: Vec<&str> = l.split(',').collect();
            let v = |i: usize| f[i].parse::<f64>().unwrap_or(0.0);
            let shape = SHAPES.iter().chain(&["planar"]).find(|s| **s == f[2])?;
            let c = case(INFILLS.iter().find(|p| **p == f[0])?, v(1), shape);
            (c.size[0] == v(5) && c.size[2] == v(6) && c.fine == (v(3), v(4) as usize)).then(|| Row {
                rho: v(7),
                solid: v(8),
                e: std::array::from_fn(|i| v(9 + i)),
                e_xy: std::array::from_fn(|i| v(15 + i)),
                s: std::array::from_fn(|i| v(18 + i)),
                s_xy: std::array::from_fn(|i| v(24 + i)),
                s_z_alt: [v(27), v(28)],
                free: None,
                loose: v(32),
                elements: v(33) as usize,
                iterations: v(34) as usize,
                converged: f[35] == "true",
                case: c,
            })
        })
        .collect()
}

fn run_all(cases: Vec<Case>, done: &[Row], threads: usize, csv: Option<&str>) -> Vec<Row> {
    let next = AtomicUsize::new(0);
    let rows: Mutex<Vec<(usize, Row)>> = Mutex::new(vec![]);
    let header = "pattern,setting,shape,voxels_per_bead,voxels_per_layer,block_x,block_z,rho,solid,Ex,Ey,Ez,Gxy,Gyz,Gzx,Exy_mean,Exy_min,Exy_max,Sx,Sy,Sz,Sxy,Syz,Szx,Sin_mean,Sin_min,Sin_max,Sz_1pct,Sz_5pct,free_Ex,free_Ey,free_Ez,loose,elements,iterations,converged";
    let file = csv.map(|p| Mutex::new(std::fs::File::create(p).expect("csv")));
    if let Some(f) = &file {
        writeln!(f.lock().unwrap(), "{header}").unwrap();
    }
    // Two rayon threads per case keep memory in check.
    std::thread::scope(|s| {
        for _ in 0..threads.div_ceil(2) {
            s.spawn(|| {
                let pool = rayon::ThreadPoolBuilder::new().num_threads(2.min(threads)).build().unwrap();
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(c) = cases.get(i) else { return };
                    let t = std::time::Instant::now();
                    let old = done.iter().find(|r| (r.case.pattern, r.case.density, r.case.shape) == (c.pattern, c.density, c.shape));
                    let Some(r) = old.cloned().or_else(|| pool.install(|| run(c))) else {
                        eprintln!("{} {}% {}: no connected structure", c.pattern, c.density, c.shape);
                        continue;
                    };
                    eprintln!("{}/{} {} {}% {}: rho {:.3}, {} elements, {} iterations, {:.0} s", i + 1, cases.len(), c.pattern, c.density, c.shape, r.rho, r.elements, r.iterations, t.elapsed().as_secs_f64());
                    if let Some(f) = &file {
                        let v: Vec<String> = [r.rho, r.solid].iter().chain(&r.e).chain(&r.e_xy).chain(&r.s).chain(&r.s_xy).chain(&r.s_z_alt).map(|x| format!("{x:.5}")).collect();
                        let fr = r.free.map_or(",,".into(), |f| f.map(|x| format!("{x:.5}")).join(","));
                        writeln!(f.lock().unwrap(), "{},{},{},{},{},{},{},{},{fr},{:.4},{},{},{}", c.pattern, c.density, c.shape, c.fine.0, c.fine.1, c.size[0], c.size[2], v.join(","), r.loose, r.elements, r.iterations, r.converged).unwrap();
                    }
                    rows.lock().unwrap().push((i, r));
                }
            });
        }
    });
    let mut v = rows.into_inner().unwrap();
    v.sort_by_key(|r| r.0);
    v.into_iter().map(|r| r.1).collect()
}

/// Least squares for `log y = log c + n log x`, with the largest relative error.
fn fit(p: &[(f64, f64)]) -> (f64, f64, f64) {
    let l: Vec<(f64, f64)> = p.iter().map(|&(x, y)| (x.ln(), y.max(1e-6).ln())).collect();
    let k = l.len() as f64;
    let (mx, my) = (l.iter().map(|a| a.0).sum::<f64>() / k, l.iter().map(|a| a.1).sum::<f64>() / k);
    let n = l.iter().map(|a| (a.0 - mx) * (a.1 - my)).sum::<f64>() / l.iter().map(|a| (a.0 - mx).powi(2)).sum::<f64>().max(1e-12);
    let c = (my - n * mx).exp();
    let err = p.iter().map(|&(x, y)| (c * x.powf(n) / y - 1.0).abs()).fold(0.0, f64::max);
    (c, n, err)
}
type Law = [(f64, f64, f64); 6];
/// Values in the order of `strength::InfillLaw`.
fn law_values(r: &Row) -> [f64; 6] {
    [r.e_xy[0], r.e[2], 2.0 / (1.0 / r.e[4] + 1.0 / r.e[5]), r.s_xy[0], r.s[2], r.s[4].min(r.s[5])]
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |f: &str| args.iter().any(|a| a == f);
    let value = |f: &str| args.iter().position(|a| a == f).and_then(|i| args.get(i + 1)).map(String::as_str);
    let threads = value("--threads").map_or(10, |v| v.parse().expect("--threads N"));
    if flag("--directions") {
        return directions(threads, value("--pattern"));
    }
    if flag("--checks") {
        return checks(threads, value("--csv"), value("--pattern"));
    }
    let quick = flag("--quick");
    let mut cases = vec![];
    if quick {
        for p in ["gyroid", "cubic", "grid"] {
            cases.extend([25.0, 40.0].map(|d| case(p, d, "planar")));
            cases.push(case(p, 40.0, "wave 0.6/12"));
        }
        cases.iter_mut().for_each(|c| c.size = [12.0, 12.0, 8.0]);
    } else {
        // `--all` runs every density everywhere, which takes hours. The default
        // skips densities that only refine secondary results.
        let all = flag("--all");
        for s in SHAPES {
            for p in CURVED {
                let main = p == "gyroid" || p == "cubic";
                cases.extend(DENSITIES.iter().filter(|&&d| all || d == 25.0 || (main && d == 15.0)).map(|&d| case(p, d, s)));
            }
        }
        for &p in INFILLS {
            let minor = ["concentric", "hilbertcurve", "archimedeanchords", "octagramspiral", "lightning"].contains(&p);
            cases.extend(DENSITIES.iter().filter(|&&d| all || !minor || d != 15.0).map(|&d| case(p, d, "planar")));
        }
    }
    let done = value("--reuse").map_or(vec![], load);
    let rows = run_all(cases, &done, threads, value("--csv"));

    println!("## Planar layers\n\n| Pattern | Setting % | Deposited % | Ex | Ey | Ez | Gxy | Gyz | Gzx | E in layer min-max | S in layer | S across | S shear |\n|---|---|---|---|---|---|---|---|---|---|---|---|---|");
    let pc = |x: f64| format!("{:.2}", x * 100.0);
    for r in rows.iter().filter(|r| r.case.shape == "planar") {
        let v = law_values(r);
        println!(
            "| {} | {} | {:.1} | {} | {}-{} | {} | {} | {} |",
            r.case.pattern, r.case.density, r.rho * 100.0, r.e.map(pc).join(" | "), pc(r.e_xy[1]), pc(r.e_xy[2]), pc(v[3]), pc(v[4]), pc(v[5])
        );
    }
    println!("\n## Fitted laws: c * density^n\n");
    let mut laws: BTreeMap<&str, Law> = BTreeMap::new();
    for &p in INFILLS {
        let v: Vec<(f64, [f64; 6])> = rows.iter().filter(|r| r.case.shape == "planar" && r.case.pattern == p && r.converged).map(|r| (r.rho, law_values(r))).collect();
        if v.len() < 2 {
            continue;
        }
        let l: Law = std::array::from_fn(|k| fit(&v.iter().map(|x| (x.0, x.1[k])).collect::<Vec<_>>()));
        let of: Vec<f64> = rows.iter().filter(|r| r.case.shape == "planar" && r.case.pattern == p && r.converged).map(|r| r.rho * 100.0 / r.case.density).collect();
        let fill = of.iter().sum::<f64>() / of.len() as f64;
        println!("    {:24}{fill:.2}, {}", format!("\"{p}\""), l.map(|(c, n, _)| format!("({c:.3}, {n:.2})")).join(", ") + ";");
        println!("    // largest fit error: {}", l.map(|x| format!("{:.0}%", x.2 * 100.0)).join(", "));
        laws.insert(p, l);
    }
    // Geometric means over directions, scaled to exactly 25% deposited density.
    println!("\n## Overall ranking at 25% deposited density\n\n| Pattern | Shape | Stiffness, mean | Stiffness, weakest | Strength, mean | Strength, weakest |\n|---|---|---|---|---|---|");
    for shape in ["planar"].iter().chain(&SHAPES) {
        for r in rows.iter().filter(|r| r.case.shape == *shape && r.case.density == 25.0) {
            let Some(l) = laws.get(r.case.pattern) else { continue };
            let v = law_values(r);
            let at: [f64; 6] = std::array::from_fn(|k| v[k] * (0.25 / r.rho).powf(l[k].1) * 100.0);
            let mean = |v: &[f64]| (v.iter().map(|x| x.ln()).sum::<f64>() / 3.0).exp();
            let low = |v: &[f64]| v.iter().cloned().fold(f64::MAX, f64::min);
            println!("| {} | {shape} | {:.1} | {:.1} | {:.1} | {:.1} |", r.case.pattern, mean(&at[..3]), low(&at[..3]), mean(&at[3..]), low(&at[3..]));
        }
    }
    println!("\n## Curved layers relative to planar at equal deposited mass\n\n| Pattern | Shape | Setting % | Deposited % | Ex | Ey | Ez | Gxy | Gyz | Gzx | Sx | Sy | Sz | Sxy | Syz | Szx |\n|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|");
    for r in rows.iter().filter(|r| r.case.shape != "planar") {
        let Some(q) = rows.iter().find(|q| q.case.shape == "planar" && q.case.pattern == r.case.pattern && q.case.density == r.case.density) else { continue };
        let Some(l) = laws.get(r.case.pattern) else { continue };
        // Small density differences are removed with the planar exponent.
        let ex = [l[0].1, l[0].1, l[1].1, l[0].1, l[2].1, l[2].1, l[3].1, l[3].1, l[4].1, l[3].1, l[5].1, l[5].1];
        let v: Vec<String> = r.e.iter().chain(&r.s).zip(q.e.iter().chain(&q.s)).zip(ex).map(|((a, b), n)| format!("{:.2}", a / b / (r.rho / q.rho).powf(n))).collect();
        println!("| {} | {} | {} | {:.1} | {} |", r.case.pattern, r.case.shape, r.case.density, r.rho * 100.0, v.join(" | "));
    }
}

/// Stiffness and strength in the layer against load direction, relative to solid, in percent.
fn directions(threads: usize, only: Option<&str>) {
    use rayon::prelude::*;
    let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
    let list: Vec<&'static str> = ["gyroid", "cubic", "quartercubic", "tpmsd", "tpmsp", "3dhoneycomb", "crosshatch", "grid", "rectilinear", "triangles", "honeycomb"].into_iter().filter(|p| only.is_none_or(|o| o == *p)).collect();
    println!("| Pattern | Quantity | 0 | 15 | 30 | 45 | 60 | 75 | 90 |\n|---|---|---|---|---|---|---|---|---|");
    let out: Vec<String> = pool.install(|| {
        list.par_iter()
            .filter_map(|p| {
                let (b, _) = beads(&case(p, 25.0, "planar"));
                let law = Phase::solid(&material());
                let stop = AtomicBool::new(false);
                let r = homogenize(&b, &law, 1.5, &Control::new(&stop, &|_, _| {})).ok()?;
                let row = |f: &dyn Fn(V3) -> f64| (0..7).map(|k| (k as f64 * 15.0).to_radians()).map(|a| format!("{:.1}", f([a.cos(), a.sin(), 0.0]) * 100.0)).collect::<Vec<_>>().join(" | ");
                Some(format!("| {p} | E | {} |\n| {p} | S | {} |", row(&|d| r.young(d) / law.e_xy), row(&|d| r.strength(pull(d), SHARE) / law.s_xy)))
            })
            .collect()
    });
    out.iter().for_each(|l| println!("{l}"));
}

/// Sensitivity to voxel size, block size and boundary conditions.
fn checks(threads: usize, csv: Option<&str>, only: Option<&str>) {
    let mut v = vec![];
    for (p, d, s) in [("gyroid", 25.0, "planar"), ("cubic", 25.0, "planar"), ("grid", 25.0, "planar"), ("rectilinear", 25.0, "planar"), ("gyroid", 25.0, "wave 0.6/12"), ("cubic", 25.0, "tilt 20"), ("3dhoneycomb", 25.0, "planar"), ("3dhoneycomb", 25.0, "wave 0.6/12")] {
        if only.is_some_and(|o| o != p) {
            continue;
        }
        let base = Case { free: true, size: [14.0, 14.0, 10.0], ..case(p, d, s) };
        for fine in [(2.0, 1), (3.0, 1), (4.0, 2)] {
            v.push(Case { fine, free: fine == (2.0, 1), ..base.clone() });
        }
        for size in [[20.0, 20.0, 14.0], [28.0, 28.0, 20.0]] {
            v.push(Case { size, ..base.clone() });
        }
    }
    let rows = run_all(v, &[], threads, csv);
    println!("| Pattern | Shape | Voxels per bead, layer | Block mm | Deposited % | Voxelized % | Ex | Ez | Gxy | Gzx | Sx | Sz | Sz at 1%, 5% | Free sides Ex, Ez |\n|---|---|---|---|---|---|---|---|---|---|---|---|---|---|");
    for r in rows {
        let p = |x: f64| format!("{:.2}", x * 100.0);
        println!(
            "| {} | {} | {}, {} | {}x{} | {} | {} | {} | {} | {} | {} | {} | {} | {}, {} | {} |",
            r.case.pattern, r.case.shape, r.case.fine.0, r.case.fine.1, r.case.size[0], r.case.size[2], p(r.rho), p(r.solid), p(r.e[0]), p(r.e[2]), p(r.e[3]), p(r.e[5]), p(r.s[0]), p(r.s[2]), p(r.s_z_alt[0]), p(r.s_z_alt[1]),
            r.free.map_or("-".into(), |f| format!("{}, {}", p(f[0]), p(f[2])))
        );
    }
}
