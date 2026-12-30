//! Layer-angle sweep and strength optimizer.
//!
//! Stress in a part depends only weakly on the layer direction, while strength
//! depends on it strongly. Candidates are therefore screened by judging one
//! solved stress field under many layer shapes, and the best are solved again
//! with their own stiffness. Every shape passes through `Field::build`, so what
//! is judged is always the shape the toolhead can reach.

use super::*;
use serde_json::{json, Map, Value};
use std::f64::consts::TAU;

/// Element count of the grid used while searching; winners are checked on the fine grid.
const COARSE: f64 = 20_000.0;
/// A shape counts as printable as requested when at least this share of it survives limiting.
const FULL_SHAPE: f64 = 0.99;
/// Improvements below this are within model noise and are not reported as a win.
const MIN_GAIN: f64 = 0.01;
/// Curved layers print slower and risk collisions, so they must beat the best flat
/// result by this much and reach this slope in degrees. Basis: over four parts and
/// five grids (30k to 180k elements) the largest false gain of a tilt was 1.9%, and
/// no tilt of 2 degrees changed strength upwards by more than 0.8%. See the ignored
/// test `shape_gain_noise`.
const CURVE_GAIN: f64 = 0.03;
const CURVE_SLOPE: f64 = 2.0;
fn curve_pays(safety: f64, slope: f64, flat: f64) -> bool {
    slope >= CURVE_SLOPE && safety > flat * (1.0 + CURVE_GAIN)
}

/// Patterns the optimizer may switch to. Left out: patterns that do not connect in
/// plane, whose density depends on the part, or whose lines cross at the same spot
/// in every layer (grid, triangles). The model rates the last group highly, but
/// published tests rank it lowest. Honeycomb is out because it halves its strength
/// on tilted layers, which the flat-layer laws miss. See `docs/infill-study.md`.
const CHOICES: [&str; 7] = ["cubic", "quartercubic", "gyroid", "tpmsd", "tpmsp", "3dhoneycomb", "crosshatch"];

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SweepParams {
    #[serde(flatten)]
    pub case: LoadCase,
    pub angles: Option<Vec<f64>>,
    pub azimuths: Option<Vec<f64>>,
}

#[derive(Clone, Debug, Serialize)]
pub struct SweepRow {
    /// Requested steepest slope, degrees. Negative for cones that fall outwards.
    pub angle: f64,
    pub azimuth: f64,
    pub mode: FieldMode,
    /// For the shape actually reached (`limited_angle`), not the requested one.
    pub safety_factor: f64,
    pub printable: bool,
    pub limited_angle: f64,
    pub failure_mode: Mode,
    /// Solved with its own stiffness rather than screened.
    pub verified: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct SweepReport {
    pub rows: Vec<SweepRow>,
    /// Best verified row.
    pub best: SweepRow,
    pub notes: Vec<String>,
}

fn wave_number(len: f64) -> f64 {
    TAU / len.max(1.0)
}

/// Safety factor against layer inclination for tilt, cone and wave layers.
pub fn sweep(setup: Setup, p: &SweepParams, ctl: &Control) -> Result<SweepReport> {
    let list = |v: &Option<Vec<f64>>, d: &[f64], lim: f64| -> Result<Vec<f64>> {
        let v = v.clone().filter(|v| !v.is_empty()).unwrap_or_else(|| d.to_vec());
        if v.len() > 200 || v.iter().any(|a| !a.is_finite() || a.abs() > lim) {
            return Err(Error::Config(format!("Sweep angles must be at most 200 numbers within ±{lim}.")));
        }
        Ok(v)
    };
    let angles = list(&p.angles, &[0.0, 5.0, 10.0, 15.0, 20.0, 30.0, 45.0], 80.0)?;
    let azimuths = list(&p.azimuths, &[0.0, 45.0, 90.0, 135.0, 180.0, 225.0, 270.0, 315.0], 360.0)?;
    let base = setup.process.field()?;
    let mut specs = vec![(0.0, FieldSpec { mode: FieldMode::Planar, ..base.clone() })];
    for &a in angles.iter().filter(|a| a.abs() > 1e-6) {
        for &az in &azimuths {
            specs.push((a, FieldSpec { mode: FieldMode::Tilt, angle: a, azimuth: az, ..base.clone() }));
        }
        for a in [a, -a] {
            specs.push((a, FieldSpec { mode: FieldMode::Cone, angle: a, azimuth: 0.0, ..base.clone() }));
        }
        let wave_amplitude = a.abs().to_radians().tan() / wave_number(base.wave_length);
        specs.push((a, FieldSpec { mode: FieldMode::Wave, wave_amplitude, azimuth: 0.0, ..base.clone() }));
    }

    let model = Model::new(setup, &p.case, FINE)?;
    let layout = Layout::new(setup.process, setup.printer);
    let flat = model.solve(&Field::planar(), &layout, None, &ctl.part("Solving planar layers", 0.02, 0.4))?;
    let screen = flat.stresses.prune();
    ctl.part("Sweeping angles", 0.4, 0.5).check()?;
    let mut rows: Vec<(SweepRow, Field)> = specs
        .par_iter()
        .map(|(a, s)| {
            let f = build_field(&setup, s);
            let v = screen.judge(|p| f.normal(p));
            let row = SweepRow {
                angle: *a,
                azimuth: if s.mode == FieldMode::Tilt { s.azimuth } else { 0.0 },
                mode: s.mode,
                safety_factor: v.safety(),
                printable: f.limited >= FULL_SHAPE,
                limited_angle: f.max_slope_deg,
                failure_mode: v.mode,
                verified: false,
            };
            (row, f)
        })
        .collect();
    rows[0].0.verified = true;
    rows[0].0.safety_factor = flat.verdict.safety();

    let mut order: Vec<usize> = (1..rows.len()).collect();
    order.sort_by(|&a, &b| rows[b].0.safety_factor.total_cmp(&rows[a].0.safety_factor));
    // Requests beyond the limit collapse onto the same reachable shape.
    let same = |a: &SweepRow, b: &SweepRow| a.mode == b.mode && a.azimuth == b.azimuth && (a.limited_angle - b.limited_angle).abs() < 0.3 && (a.angle > 0.0) == (b.angle > 0.0);
    let mut tops: Vec<usize> = vec![];
    for i in order {
        if tops.len() < 3 && !tops.iter().any(|&t| same(&rows[t].0, &rows[i].0)) {
            tops.push(i);
        }
    }
    for (k, &i) in tops.iter().enumerate() {
        let c = ctl.part("Verifying best angles", 0.5 + k as f64 / 6.0, 0.5 + (k + 1) as f64 / 6.0);
        let v = model.solve(&rows[i].1, &layout, Some(&flat.u), &c)?.verdict;
        let done = rows[i].0.clone();
        for (r, _) in rows.iter_mut().filter(|r| same(&r.0, &done)) {
            (r.safety_factor, r.failure_mode, r.verified) = (v.safety(), v.mode, true);
        }
    }
    let rows: Vec<SweepRow> = rows.into_iter().map(|r| r.0).collect();
    // Curving layers must pay for itself; on ties prefer the gentler request.
    let top = rows[1..].iter().filter(|r| r.verified).reduce(|b, r| if r.safety_factor > b.safety_factor * 1.0001 { r } else { b });
    let best = top.filter(|r| curve_pays(r.safety_factor, r.limited_angle, rows[0].safety_factor)).unwrap_or(&rows[0]).clone();
    let mut notes = model.vox.warnings.clone();
    if best.mode == FieldMode::Planar {
        notes.push(FLAT_NOTE.into());
    }
    let cut = rows.iter().filter(|r| !r.printable).count();
    if cut > 0 {
        notes.push(format!("{cut} of {} shapes exceed the slope or toolhead clearance limit. Their safety factor is for the reachable angle shown.", rows.len()));
    }
    notes.push("Unverified rows reuse the planar stress field and are approximate.".into());
    Ok(SweepReport { rows, best, notes })
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct OptimizeParams {
    #[serde(flatten)]
    pub case: LoadCase,
    /// Handled by the caller: write the result back to the project.
    pub apply: bool,
    /// Extra filament allowed over the baseline, as a fraction. Default 0.15.
    pub mass_budget: Option<f64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Candidate {
    pub label: String,
    pub field: FieldSpec,
    /// Changed non-field process settings.
    pub settings: Map<String, Value>,
    pub safety_factor: f64,
    pub failure_mode: Mode,
    pub mass_g: f64,
    pub max_slope_deg: f64,
    pub converged: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Best {
    pub field: FieldSpec,
    pub settings: Map<String, Value>,
    pub safety_factor: f64,
}
impl Best {
    pub fn apply(&self, p: &mut Process) {
        p.set_field(&self.field);
        p.apply(&self.settings);
    }
}

/// Advisory: planar layers with the part turned so that `up` points up.
#[derive(Clone, Debug, Serialize)]
pub struct Orientation {
    pub up: Face,
    pub safety_factor: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct OptimizeReport {
    pub baseline: Candidate,
    /// Fully solved alternatives, strongest first.
    pub candidates: Vec<Candidate>,
    pub best: Best,
    /// Relative increase in predicted safety factor: 0.25 = 25% stronger.
    pub gain: f64,
    pub orientations: Vec<Orientation>,
    pub notes: Vec<String>,
}

/// Rewrites a limited shape as the reachable shape itself, so the result does
/// not depend on being cut down again later.
fn bake(f: &Field) -> FieldSpec {
    let mut s = f.spec.clone();
    if f.limited < 0.9999 {
        let k = f.limited * 0.998;
        s.angle = (s.angle.to_radians().tan() * k).atan().to_degrees();
        s.wave_amplitude *= k;
        s.poly.iter_mut().for_each(|c| *c *= k);
    }
    let round = |x: f64| (x * 1000.0).round() / 1000.0;
    (s.angle, s.azimuth, s.wave_amplitude, s.wave_length) = (round(s.angle), round(s.azimuth), round(s.wave_amplitude), round(s.wave_length));
    s.poly.iter_mut().for_each(|c| *c = (*c * 1e4).round() / 1e4);
    s
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// Differential evolution (current-to-best) inside a box; maximises `f`. Deterministic.
fn evolve(bounds: &[(f64, f64)], seeds: &[Vec<f64>], pop: usize, gens: usize, ctl: &Control, f: impl Fn(&[f64]) -> f64 + Sync) -> Result<(Vec<f64>, f64)> {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut x: Vec<Vec<f64>> = seeds.iter().take(pop).cloned().collect();
    while x.len() < pop {
        // Half the random starts stay near the middle, where shapes are gentle.
        let k = if x.len() % 2 == 0 { 1.0 } else { 0.3 };
        x.push(bounds.iter().map(|b| 0.5 * (b.0 + b.1) + k * (rng.next() - 0.5) * (b.1 - b.0)).collect());
    }
    let mut y: Vec<f64> = x.par_iter().map(|x| f(x)).collect();
    for _ in 0..gens {
        ctl.check()?;
        let top = (0..pop).max_by(|&a, &b| y[a].total_cmp(&y[b])).unwrap();
        let trial: Vec<Vec<f64>> = (0..pop)
            .map(|i| {
                let (a, b) = ((rng.next() * pop as f64) as usize, (rng.next() * pop as f64) as usize);
                let (w, force) = (0.4 + 0.5 * rng.next(), (rng.next() * bounds.len() as f64) as usize);
                (0..bounds.len())
                    .map(|k| {
                        if k != force && rng.next() > 0.8 {
                            return x[i][k];
                        }
                        let v = x[i][k] + 0.6 * (x[top][k] - x[i][k]) + w * (x[a][k] - x[b][k]);
                        v.clamp(bounds[k].0, bounds[k].1)
                    })
                    .collect()
            })
            .collect();
        let ty: Vec<f64> = trial.par_iter().map(|x| f(x)).collect();
        for (i, (t, v)) in trial.into_iter().zip(ty).enumerate() {
            if v >= y[i] {
                (x[i], y[i]) = (t, v);
            }
        }
    }
    let top = (0..pop).max_by(|&a, &b| y[a].total_cmp(&y[b])).unwrap();
    Ok((x.swap_remove(top), y[top]))
}

/// Strongest reachable layer shape for a given stress field.
fn best_shape(setup: &Setup, stresses: &Stresses, base: &FieldSpec, ctl: &Control) -> Result<FieldSpec> {
    let screen = stresses.prune();
    let score = |s: &FieldSpec| -> f64 {
        let f = build_field(setup, s);
        // Slight preference for gentle shapes that need no limiting.
        screen.judge(|p| f.normal(p)).safety() * (1.0 - 0.02 * (1.0 - f.limited.min(1.0)) - 1e-4 * f.max_slope_deg)
    };
    let with = |mode: FieldMode| FieldSpec { mode, ..base.clone() };
    let t = base.max_angle.clamp(1.0, 60.0).to_radians().tan();
    let tilt = |x: &[f64]| FieldSpec {
        angle: x[0].hypot(x[1]).atan().to_degrees().min(60.0),
        azimuth: x[1].atan2(x[0]).to_degrees(),
        ..with(FieldMode::Tilt)
    };
    let cone = |x: &[f64]| FieldSpec { angle: x[0].atan().to_degrees(), ..with(FieldMode::Cone) };
    let wave = |x: &[f64]| FieldSpec { wave_amplitude: x[0], wave_length: x[1], ..with(FieldMode::Wave) };
    let free = |x: &[f64]| FieldSpec { poly: x.to_vec(), ..with(FieldMode::Freeform) };

    let mut found: Vec<(FieldSpec, f64)> = [FieldMode::Planar, FieldMode::TopSurface, FieldMode::Conformal]
        .into_par_iter()
        .map(|m| (with(m), score(&with(m))))
        .collect();
    found.push((base.clone(), score(base)));
    let ring: Vec<Vec<f64>> = (0..8).map(|k| vec![0.7 * t * (k as f64 * TAU / 8.0).cos(), 0.7 * t * (k as f64 * TAU / 8.0).sin()]).collect();
    let (x, v) = evolve(&[(-t, t), (-t, t)], &ring, 20, 10, ctl, |x| score(&tilt(x)))?;
    let slope = x;
    found.push((tilt(&slope), v));
    let (x, v) = evolve(&[(-t, t)], &[vec![0.5 * t], vec![-0.5 * t]], 12, 6, ctl, |x| score(&cone(x)))?;
    found.push((cone(&x), v));
    let (x, v) = evolve(&[(0.0, 5.0), (6.0, 60.0)], &[vec![0.6, 12.0], vec![1.5, 25.0]], 16, 8, ctl, |x| score(&wave(x)))?;
    found.push((wave(&x), v));
    // Coefficients are heights at the part's corner radius, so tool clearance sets their scale.
    let (lo, hi) = setup.mesh.bounds();
    let r = 0.5 * (hi[0] - lo[0]).hypot(hi[1] - lo[1]);
    let m = (1.5 * setup.printer.np_nozzle_height).min(2.0 * r * t).max(0.5);
    let mut seeds = vec![{
        let k = (m / (r * slope[0].abs().max(slope[1].abs())).max(1e-9)).min(1.0);
        let mut s = vec![0.0; 9];
        (s[0], s[1]) = (slope[0] * r * k, slope[1] * r * k);
        s
    }];
    for k in 0..9 {
        for sg in [0.6, -0.6] {
            let mut s = vec![0.0; 9];
            s[k] = sg * m;
            seeds.push(s);
        }
    }
    let (x, v) = evolve(&[(-m, m); 9], &seeds, 40, 24, ctl, |x| score(&free(x)))?;
    // A freeform surface must earn its complexity.
    found.push((free(&x), v * 0.99));
    let best = found.iter().fold(&found[0], |b, c| if c.1 > b.1 * 1.0001 { c } else { b });
    Ok(bake(&build_field(setup, &best.0)))
}

const FLAT_NOTE: &str = "Curved layers would add less than 3% here, so flat layers are recommended.";

/// The candidate to recommend; `all[0]` is the current setup. Flat layers win unless
/// a curve pays for itself. A curve the user already has may stay when going flat
/// would cost strength, so the result is never weaker than the current setup.
fn pick<'a>(all: &'a [Candidate], current: &FieldSpec) -> &'a Candidate {
    let base = &all[0];
    let best = |keep: &dyn Fn(&Candidate) -> bool| all.iter().filter(|c| c.converged && keep(c)).max_by(|a, b| a.safety_factor.total_cmp(&b.safety_factor));
    let is_flat = |c: &Candidate| c.field.mode == FieldMode::Planar;
    let flat = best(&is_flat);
    let reference = flat.map_or(0.0, |c| c.safety_factor);
    if let Some(c) = best(&|c| !is_flat(c) && curve_pays(c.safety_factor, c.max_slope_deg, reference)) {
        // The current shape is kept if a new one adds next to nothing.
        let kept = best(&|k| k.field == *current && k.safety_factor * (1.0 + MIN_GAIN) > c.safety_factor);
        let c = kept.unwrap_or(c);
        return if c.safety_factor > base.safety_factor * (1.0 + MIN_GAIN) { c } else { base };
    }
    let enough = if is_flat(base) { 1.0 + MIN_GAIN } else { 1.0 };
    match flat {
        Some(c) if c.safety_factor > base.safety_factor * enough => c,
        _ => best(&|c| c.field == *current && c.safety_factor > base.safety_factor * (1.0 + MIN_GAIN)).unwrap_or(base),
    }
}

/// Finds the strongest printable layer shape and wall/infill settings within a
/// mass budget. The result is never worse than the baseline on the fine grid.
pub fn optimize(setup: Setup, p: &OptimizeParams, ctl: &Control) -> Result<OptimizeReport> {
    let budget = p.mass_budget.unwrap_or(0.15);
    if !(0.0..=10.0).contains(&budget) {
        return Err(Error::Config("The mass budget must be between 0 and 10 (0 to 1000% extra).".into()));
    }
    let mut coarse_case = p.case.clone();
    let coarse_size = (setup.mesh.volume().max(1e-9) / COARSE).cbrt();
    coarse_case.voxel = p.case.voxel.filter(|v| *v > coarse_size);
    let coarse = Model::new(setup, &coarse_case, COARSE)?;
    let process = setup.process;
    let base_spec = process.field()?;
    let base_field = build_field(&setup, &base_spec);
    let base_layout = Layout::new(process, setup.printer);
    let quick = coarse.solve(&base_field, &base_layout, None, &ctl.part("Solving baseline", 0.0, 0.05))?;

    let shape = best_shape(&setup, &quick.stresses, &base_spec, &ctl.part("Searching layer shapes", 0.05, 0.2))?;
    let shape_field = build_field(&setup, &shape);

    // Settings: for each wall count spend the whole budget on infill, then vary the pattern.
    let phases_of = |l: &Layout| coarse.vox.cols.phases(&l.shell);
    let limit = coarse.mass_of(&phases_of(&base_layout), base_layout.deposited()) * (1.0 + budget);
    let with = |walls: i64, density: f64, pattern: &str| {
        let mut q = process.clone();
        (q.wall_loops, q.sparse_infill_density, q.sparse_infill_pattern) = (walls, density, pattern.into());
        q
    };
    // Density setting that prints a given volume fraction. Only 100 means solid.
    let setting_for = |fraction: f64, pattern: &str| (fraction / infill_law(pattern).fill * 100.0).floor().min(95.0);
    let mut plans: Vec<Process> = vec![];
    for walls in (process.wall_loops - 1).max(1)..=process.wall_loops + 4 {
        let ph = phases_of(&Layout::new(&with(walls, 0.0, "gyroid"), setup.printer));
        let (empty, full) = (coarse.mass_of(&ph, 0.0), coarse.mass_of(&ph, 1.0));
        let d = if full <= limit { 100.0 } else { setting_for((limit - empty) / (full - empty), &process.sparse_infill_pattern) };
        if d >= process.sparse_infill_density.min(8.0) {
            plans.push(with(walls, d, &process.sparse_infill_pattern));
        }
        if d >= 100.0 {
            break;
        }
    }
    let c = ctl.part("Searching walls and infill", 0.2, 0.5);
    let mut chosen: Option<(Process, Solution, f64)> = None;
    let try_plan = |q: Process, chosen: &mut Option<(Process, Solution, f64)>| -> Result<()> {
        let s = coarse.solve(&shape_field, &Layout::new(&q, setup.printer), Some(&quick.u), &Control { progress: &|_, _| {}, ..c })?;
        // The new layout may favour another shape, so judge the original one as well.
        let v = s.verdict.safety().max(s.stresses.judge(|p| base_field.normal(p)).safety());
        if chosen.as_ref().is_none_or(|b| v > b.2 * 1.001) {
            *chosen = Some((q, s, v));
        }
        Ok(())
    };
    let steps = plans.len() as f64 + 3.0;
    for (i, q) in plans.into_iter().enumerate() {
        try_plan(q, &mut chosen)?;
        c.step((i + 1) as f64 / steps);
    }
    if let Some((q, ..)) = &chosen {
        let (q, d) = (q.clone(), infill_law(&q.sparse_infill_pattern).deposited(q.sparse_infill_density / 100.0));
        if d < 0.99 {
            // Best estimated stiffness-and-strength in each direction at this density.
            let mut names: Vec<&str> = vec![];
            for k in 0..3 {
                let value = |l: &InfillLaw| {
                    let f = Phase::infill(setup.filament, l.pattern, d / l.fill);
                    [f.s_xy * f.e_xy, f.s_z * f.e_z, f.s_shear * f.g_z][k]
                };
                let best = CHOICES.map(infill_law).into_iter().reduce(|b, l| if value(l) > value(b) { l } else { b }).unwrap();
                if !names.contains(&best.pattern) && best.pattern != q.sparse_infill_pattern {
                    names.push(best.pattern);
                }
            }
            for n in names {
                try_plan(with(q.wall_loops, setting_for(d, n), n), &mut chosen)?;
            }
        }
    }
    c.step(1.0);
    let (tuned, tuned_solution, _) = chosen.map_or((process.clone(), None, 0.0), |c| (c.0, Some(c.1), c.2));
    let stresses = tuned_solution.as_ref().map_or(&quick.stresses, |s| &s.stresses);
    let shape2 = best_shape(&setup, stresses, &base_spec, &ctl.part("Refining layer shape", 0.5, 0.65))?;

    // Final checks on the fine grid.
    let model = Model::new(setup, &p.case, FINE)?;
    let changed = |q: &Process| -> Map<String, Value> {
        let mut m = Map::new();
        if q.wall_loops != process.wall_loops {
            m.insert("wall_loops".into(), json!(q.wall_loops));
        }
        if q.sparse_infill_density != process.sparse_infill_density {
            m.insert("sparse_infill_density".into(), json!(q.sparse_infill_density));
        }
        if q.sparse_infill_pattern != process.sparse_infill_pattern {
            m.insert("sparse_infill_pattern".into(), json!(q.sparse_infill_pattern));
        }
        m
    };
    let check = |label: &str, spec: &FieldSpec, q: &Process, guess: Option<&[f64]>, c: &Control| -> Result<(Candidate, Solution)> {
        let f = build_field(&setup, spec);
        let s = model.solve(&f, &Layout::new(q, setup.printer), guess, c)?;
        let cand = Candidate {
            label: label.into(),
            field: spec.clone(),
            settings: changed(q),
            safety_factor: s.verdict.safety(),
            failure_mode: s.verdict.mode,
            mass_g: s.mass_g,
            max_slope_deg: f.max_slope_deg,
            converged: s.converged,
        };
        Ok((cand, s))
    };
    let (baseline, base) = check("Current settings", &base_spec, process, None, &ctl.part("Verifying", 0.65, 0.75))?;
    // Part orientation: layers along each world axis, same stress as the baseline.
    let orientations: Vec<Orientation> = [Face::PosZ, Face::NegZ, Face::PosX, Face::NegX, Face::PosY, Face::NegY]
        .into_iter()
        .map(|up| {
            let mut n = [0.0; 3];
            n[up.index() / 2] = 1.0;
            Orientation { up, safety_factor: base.stresses.judge(|_| n).safety() }
        })
        .collect();

    let mut jobs: Vec<(&str, &FieldSpec, &Process)> = vec![];
    let has_settings = !changed(&tuned).is_empty();
    let flat = FieldSpec { mode: FieldMode::Planar, ..base_spec.clone() };
    if flat != base_spec {
        jobs.push(("Flat layers", &flat, process));
        if has_settings {
            jobs.push(("Flat layers, walls and infill", &flat, &tuned));
        }
    }
    if shape != base_spec && shape != flat {
        jobs.push(("Layer shape only", &shape, process));
    }
    if has_settings {
        jobs.push(("Walls and infill only", &base_spec, &tuned));
        if shape != base_spec && shape != flat {
            jobs.push(("Layer shape, walls and infill", &shape, &tuned));
        }
        if shape2 != base_spec && shape2 != shape && shape2 != flat {
            jobs.push(("Refined layer shape, walls and infill", &shape2, &tuned));
        }
    }
    let mut candidates = vec![];
    let n = jobs.len() as f64;
    for (i, (label, spec, q)) in jobs.into_iter().enumerate() {
        let c = ctl.part("Verifying", 0.75 + 0.25 * i as f64 / n, 0.75 + 0.25 * (i + 1) as f64 / n);
        candidates.push(check(label, spec, q, Some(&base.u), &c)?.0);
    }
    candidates.sort_by(|a, b| b.safety_factor.total_cmp(&a.safety_factor));

    let mut notes = model.vox.warnings.clone();
    notes.push("Safety factors are model predictions from estimated material data, not measurements. Test critical parts.".into());
    let all: Vec<Candidate> = std::iter::once(&baseline).chain(&candidates).cloned().collect();
    let best = if baseline.converged { pick(&all, &base_spec) } else { &all[0] };
    let kept = std::ptr::eq(best, &all[0]);
    let gain = best.safety_factor / baseline.safety_factor - 1.0;
    if kept {
        notes.push("No printable change improved the predicted strength by enough to matter, so the current settings are kept.".into());
    } else {
        notes.push(format!("Predicted safety factor goes from {:.2} to {:.2} with {:+.0}% filament.", baseline.safety_factor, best.safety_factor, (best.mass_g / baseline.mass_g - 1.0) * 100.0));
        if best.settings.contains_key("sparse_infill_pattern") {
            notes.push("The infill pattern was chosen from simulated coefficients that assume perfect bonds; differences between similar patterns are uncertain.".into());
        }
    }
    if best.field.mode == FieldMode::Planar {
        let steep = all.iter().filter(|c| c.field.mode != FieldMode::Planar && c.safety_factor > best.safety_factor * (1.0 + CURVE_GAIN)).map(|c| c.max_slope_deg).fold(None, |m: Option<f64>, v| Some(m.map_or(v, |m| m.max(v))));
        notes.push(match steep {
            Some(v) => format!("The strongest curve found is only {v:.1} degrees steep, which is within the model's error, so flat layers are recommended."),
            None => FLAT_NOTE.into(),
        });
    }
    let shape_gain = candidates.iter().filter(|c| c.settings.is_empty() && c.field.mode != FieldMode::Planar).map(|c| c.safety_factor / baseline.safety_factor - 1.0).fold(0.0, f64::max);
    if !kept && best.field.mode != FieldMode::Planar && best.field != base_spec && shape_gain < 0.05 {
        notes.push(format!("Layer shape alone changes strength by {:+.0}%. Most of the gain comes from walls and infill.", shape_gain * 100.0));
    }
    let turned = orientations[2..].iter().max_by(|a, b| a.safety_factor.total_cmp(&b.safety_factor)).unwrap();
    let turn_gain = turned.safety_factor / baseline.safety_factor - 1.0;
    if 1.0 + turn_gain > (1.0 + shape_gain) * 1.05 {
        notes.insert(
            0,
            format!(
                "Turn the part first: with its {} side up and planar layers it is predicted about {:.0}% stronger, against {:.0}% from reshaping layers in this orientation. Check overhangs and bed contact.",
                json!(turned.up).as_str().unwrap_or(""),
                turn_gain * 100.0,
                shape_gain * 100.0
            ),
        );
    }
    notes.extend(material_note(setup.filament));
    let best = Best { field: best.field.clone(), settings: best.settings.clone(), safety_factor: best.safety_factor };
    ctl.part("Verifying", 0.99, 1.0).step(1.0);
    Ok(OptimizeReport { baseline, candidates, best, gain, orientations, notes })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(mode: FieldMode, slope: f64, safety_factor: f64) -> Candidate {
        let field = FieldSpec { mode, angle: slope, ..Default::default() };
        Candidate { label: String::new(), field, settings: Map::new(), safety_factor, failure_mode: Mode::InPlane, mass_g: 1.0, max_slope_deg: slope, converged: true }
    }

    #[test]
    fn curves_must_pay_for_themselves() {
        use FieldMode::{Planar, Tilt};
        let base = candidate(Planar, 0.0, 1.2);
        let choose = |rest: &[Candidate]| {
            let all: Vec<_> = std::iter::once(base.clone()).chain(rest.iter().cloned()).collect();
            let c = pick(&all, &base.field);
            (c.field.mode, c.safety_factor)
        };
        // The reported dome plate: a 0.137 degree tilt once won here.
        assert_eq!(choose(&[candidate(Tilt, 0.137, 1.765), candidate(Planar, 0.0, 1.74)]), (Planar, 1.74));
        assert_eq!(choose(&[candidate(Tilt, 0.137, 1.765), candidate(Planar, 0.0, 1.6)]), (Planar, 1.6));
        assert_eq!(choose(&[candidate(Tilt, 12.0, 1.765), candidate(Planar, 0.0, 1.74)]), (Planar, 1.74));
        assert_eq!(choose(&[candidate(Tilt, 12.0, 1.9), candidate(Planar, 0.0, 1.74)]), (Tilt, 1.9));
        assert_eq!(choose(&[candidate(Planar, 0.0, 1.205)]), (Planar, 1.2));
        // From a curved start: flat when it costs nothing, otherwise the curve stays.
        let start = candidate(Tilt, 10.0, 1.2);
        for (flat, want) in [(1.21, Planar), (1.19, Tilt)] {
            assert_eq!(pick(&[start.clone(), candidate(Planar, 0.0, flat)], &start.field).field.mode, want);
        }
    }
}
