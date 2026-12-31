//! Layer-angle sweep and strength optimizer.
//!
//! Stress in a part depends only weakly on the layer direction, while strength
//! depends on it strongly. Candidates are therefore screened by judging one
//! solved stress field under many layer shapes, and the best are solved again
//! with their own stiffness. Every shape passes through `Field::build`, so what
//! is judged is always the shape the toolhead can reach.

use super::*;
use material::BINS;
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
            let v = screen.judge(|p| f.normal(p)).1;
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
    rows[0].0.safety_factor = flat.verdict().safety();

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
        let v = model.solve(&rows[i].1, &layout, Some(&flat.u), &c)?;
        let v = v.verdict();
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
    /// Directions of the solid lines; empty for those of the print settings.
    pub lines: Vec<LineZone>,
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
    /// Line plan to set on the object. Absent when the current one stays.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lines: Option<Vec<LineZone>>,
    pub safety_factor: f64,
}
impl Best {
    /// Print settings only; `lines` belongs to the object.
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
pub(super) fn best_shape(setup: &Setup, stresses: &Cases, base: &FieldSpec, ctl: &Control) -> Result<FieldSpec> {
    let screen = stresses.prune();
    let score = |s: &FieldSpec| -> f64 {
        let f = build_field(setup, s);
        // Slight preference for gentle shapes that need no limiting.
        screen.safety(|p| f.normal(p)) * (1.0 - 0.02 * (1.0 - f.limited.min(1.0)) - 1e-4 * f.max_slope_deg)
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

/// Turned lines must add this much, or the ordinary crossed pattern stays: it copes
/// better with loads nobody mentioned.
const LINE_GAIN: f64 = 0.03;
/// Areas stressed below this share of the critical one keep the ordinary pattern.
const CALM: f64 = 0.85;
/// Concentric lines leave seams and gaps where they meet, which the model does not see.
const OUTLINE_LOSS: f64 = 0.95;
/// Two directions in turn must differ by at least 30 degrees to count as crossed.
const CROSS: usize = 4;

/// Sparse patterns that are about two to three times as strong along their lines as
/// between them (`infill_study --directions`). They are turned with the solid lines.
/// The gain is not counted, because the infill laws average over directions.
const DIRECTED: [&str; 5] = ["grid", "rectilinear", "zigzag", "line", "crosshatch"];

/// Best directions of the solid lines for solved stresses, by part and height.
///
/// Every choice repeats over a few layers: mostly along one direction with every
/// fourth layer across it, two directions in turn, or following the outline. Lines
/// never all run one way, so a knock from the side does not split the part.
pub(super) fn best_lines(model: &Model, layout: &Layout, field: &Field, sol: &Solution) -> Vec<LineZone> {
    let v = &model.vox;
    let phases = v.cols.phases(&layout.shell);
    let law = &sol.stresses.0[0].law[0];
    if law.line_s > 0.999 {
        return vec![];
    }
    struct Place {
        cell: voxel::Cell,
        weight: f64,
        /// Load share of the layer bond, and of lines in each direction.
        layer: f64,
        line: [f64; BINS],
    }
    let places: Vec<Option<Place>> = (0..sol.keep.len())
        .into_par_iter()
        .map(|q| {
            let e = sol.keep[q];
            let weight = sol.stresses.0[0].weight[q][0];
            sol.stresses.0[0].phase[q][0].as_ref()?;
            let n = field.normal(v.center(e));
            let mut p = Place { cell: phases[v.cell[e] as usize], weight, layer: 0.0, line: [0.0; BINS] };
            if layout.density >= 0.99 {
                p.cell[1] = 1.0;
            }
            for c in &sol.stresses.0 {
                let Some(s) = &c.phase[q][0] else { continue };
                for k in 1..4 {
                    for sg in [1.0f32, -1.0] {
                        let s: S6 = std::array::from_fn(|i| (s[0][i] + sg * s[k][i]) as f64);
                        let (all, mode) = law.utilization(&s, n);
                        if mode != Mode::InPlane {
                            p.layer = p.layer.max(all);
                        }
                        let bulk = law.bulk(&s, n);
                        for b in 0..BINS {
                            p.line[b] = p.line[b].max(bulk.max(law.between(&s, b as u8, n)));
                        }
                    }
                }
            }
            Some(p)
        })
        .collect();
    let mut members: Vec<Vec<usize>> = vec![vec![]; v.islands.len()];
    for (q, p) in places.iter().enumerate() {
        if p.is_some() {
            members[v.island[sol.keep[q]] as usize].push(q);
        }
    }
    let critical = sol.stresses.0[0].critical[0];
    let score = |set: &[usize], f: &Fill| -> f64 {
        let mut u: Vec<(f64, f64)> = set
            .iter()
            .filter_map(|&q| places[q].as_ref())
            .map(|p| {
                let hold: f64 = plies(&p.cell, f).iter().map(|(b, w)| w / p.line[b as usize].max(1e-9)).sum();
                (p.layer.max(1.0 / hold), p.weight)
            })
            .collect();
        quantile(&mut u, critical) / if *f == Fill::Outline { OUTLINE_LOSS } else { 1.0 }
    };
    let step = 180.0 / BINS as f64;
    let mut choices: Vec<Fill> = (0..BINS).map(|k| k as f64 * step).map(|a| Fill::Angles(vec![a, a, a, (a + 90.0) % 180.0])).collect();
    choices.extend((0..BINS).flat_map(|a| (a + 1..BINS).filter(move |b| (CROSS..=BINS - CROSS).contains(&(b - a))).map(move |b| Fill::Angles(vec![a as f64 * step, b as f64 * step]))));
    choices.push(Fill::Outline);
    let best = |set: &[usize]| -> (f64, usize) {
        let s: Vec<f64> = choices.par_iter().map(|f| score(set, f)).collect();
        // Near-ties go to the earlier choice, so noise does not decide.
        (0..s.len()).fold((s[0], 0), |b, k| if s[k] < b.0 * 0.995 { (s[k], k) } else { b })
    };

    // Follow each limb of the part upwards, joining heights that want the same lines.
    let overlap = |a: &crate::geom::BBox2, b: &crate::geom::BBox2| {
        let w = |lo: f64, hi: f64| (hi - lo).max(0.0);
        let i = w(a.min.x.max(b.min.x), a.max.x.min(b.max.x)) * w(a.min.y.max(b.min.y), a.max.y.min(b.max.y));
        let area = |b: &crate::geom::BBox2| b.size().x * b.size().y;
        i / (area(a) + area(b) - i).max(1e-9)
    };
    let layers = v.islands.iter().map(|i| i.layer).max().unwrap_or(0) + 1;
    let mut by_layer: Vec<Vec<usize>> = vec![vec![]; layers];
    v.islands.iter().enumerate().for_each(|(k, i)| by_layer[i.layer].push(k));
    let single = by_layer.iter().all(|l| l.len() <= 1);
    let mut used = vec![false; v.islands.len()];
    let mut bands: Vec<(Vec<usize>, Vec<usize>, f64, usize)> = vec![];
    let least = 8.0 * model.setup.process.layer_height;
    for start in 0..v.islands.len() {
        if used[start] {
            continue;
        }
        let mut chain = vec![start];
        used[start] = true;
        while let Some(next) = by_layer.get(v.islands[*chain.last().unwrap()].layer + 1).and_then(|l| {
            let b = &v.islands[*chain.last().unwrap()].bounds;
            l.iter().copied().filter(|&k| !used[k]).map(|k| (k, overlap(b, &v.islands[k].bounds))).filter(|x| x.1 > 0.6).max_by(|a, b| a.1.total_cmp(&b.1))
        }) {
            used[next.0] = true;
            chain.push(next.0);
        }
        let mut open: Option<(Vec<usize>, Vec<usize>, f64, usize, f64)> = None;
        for k in chain {
            let own = &members[k];
            if own.is_empty() {
                if let Some(o) = &mut open {
                    o.0.push(k);
                }
                continue;
            }
            let (s, f) = best(own);
            if let Some((isl, set, _, _, need)) = &mut open {
                let both: Vec<usize> = set.iter().chain(own).copied().collect();
                let (s2, f2) = best(&both);
                let need2 = need.max(s);
                if s2 <= need2 * 1.03 || (isl.len() as f64) * v.cols.h[2] < least {
                    isl.push(k);
                    let isl = std::mem::take(isl);
                    open = Some((isl, both, s2, f2, need2));
                    continue;
                }
            }
            if let Some((a, b, c, d, _)) = open.replace((vec![k], own.clone(), s, f, s)) {
                bands.push((a, b, c, d));
            }
        }
        if let Some((a, b, c, d, _)) = open {
            bands.push((a, b, c, d));
        }
    }
    let top = bands.iter().map(|b| b.2).fold(0.0, f64::max);
    let round = |x: f64| (x * 100.0).round() / 100.0;
    bands
        .into_iter()
        .filter(|(_, set, s, _)| {
            let plain = score(set, &layout.solid);
            plain > top * CALM && *s < plain * 0.99
        })
        .map(|(isl, _, _, f)| {
            let z = isl.iter().map(|&k| v.islands[k].layer).fold((usize::MAX, 0), |a, l| (a.0.min(l), a.1.max(l)));
            let mut b = crate::geom::BBox2::EMPTY;
            isl.iter().for_each(|&k| {
                b.add(v.islands[k].bounds.min);
                b.add(v.islands[k].bounds.max);
            });
            let half = 0.5 * v.cols.h[2];
            let (angles, outline) = match &choices[f] {
                Fill::Angles(a) => (a.clone(), false),
                _ => (vec![], true),
            };
            LineZone {
                // Layers near the top can end up slightly above the mesh.
                z: [round(v.height(z.0) - half), round(v.height(z.1) + half + if z.1 + 1 == layers { 1.0 } else { 0.0 })],
                area: (!single).then(|| [b.min.x - 0.5, b.min.y - 0.5, b.max.x + 0.5, b.max.y + 0.5].map(round)),
                angles,
                outline,
            }
        })
        .collect()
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
        let v = s.verdict().safety().max(s.stresses.safety(|p| base_field.normal(p)));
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
    let (tuned, mut tuned_solution, _) = chosen.map_or((process.clone(), None, 0.0), |c| (c.0, Some(c.1), c.2));
    let stresses = tuned_solution.as_ref().map_or(&quick.stresses, |s| &s.stresses);
    let shape2 = best_shape(&setup, stresses, &base_spec, &ctl.part("Refining layer shape", 0.5, 0.62))?;

    // Line directions for the current settings and for the tuned ones. New lines shift
    // the stress a little, so the search is repeated once on the result.
    let c = ctl.part("Turning lines along the load", 0.62, 0.65);
    let turn = |q: &Process, s: &Solution| -> Result<Vec<LineZone>> {
        let l = Layout::new(q, setup.printer);
        let first = best_lines(&coarse, &l, &base_field, s);
        if first.is_empty() {
            return Ok(first);
        }
        let quiet = Control { progress: &|_, _| {}, ..c };
        let a = coarse.solve_lines(&base_field, &l, &first, Some(&s.u), &quiet)?;
        let second = best_lines(&coarse, &l, &base_field, &a);
        if second == first || second.is_empty() {
            return Ok(first);
        }
        let b = coarse.solve_lines(&base_field, &l, &second, Some(&a.u), &quiet)?;
        Ok(if b.verdict().safety() > a.verdict().safety() * 1.005 { second } else { first })
    };
    let lines = turn(process, &quick)?;
    let tuned_lines = if tuned == *process { lines.clone() } else { tuned_solution.take().map_or(Ok(vec![]), |s| turn(&tuned, &s))? };

    let along = |q: &Process, l: &[LineZone]| {
        let mut q = q.clone();
        if let Some(a) = l.iter().find_map(|z| z.angles.first()).filter(|_| DIRECTED.contains(&q.sparse_infill_pattern.as_str())) {
            q.infill_direction = a.rem_euclid(90.0);
        }
        q
    };
    let (turned_process, turned_tuned) = (along(process, &lines), along(&tuned, &tuned_lines));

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
        if q.infill_direction != process.infill_direction {
            m.insert("infill_direction".into(), json!(q.infill_direction));
        }
        m
    };
    let check = |label: &str, spec: &FieldSpec, q: &Process, lines: &[LineZone], guess: Option<&[Vec<f64>]>, c: &Control| -> Result<(Candidate, Solution)> {
        let f = build_field(&setup, spec);
        let s = model.solve_lines(&f, &Layout::new(q, setup.printer), lines, guess, c)?;
        let cand = Candidate {
            label: label.into(),
            field: spec.clone(),
            settings: changed(q),
            lines: lines.to_vec(),
            safety_factor: s.verdict().safety(),
            failure_mode: s.verdict().mode,
            mass_g: s.mass_g,
            max_slope_deg: f.max_slope_deg,
            converged: s.converged,
        };
        Ok((cand, s))
    };
    let (baseline, base) = check("Current settings", &base_spec, process, setup.lines, None, &ctl.part("Verifying", 0.65, 0.75))?;
    // Part orientation: layers along each world axis, same stress as the baseline.
    // Which way lines would run on a turned part is unknown, so all ways count equally.
    let anyhow = base.stresses.with_plies(|_, _| Plies::even());
    let orientations: Vec<Orientation> = [Face::PosZ, Face::NegZ, Face::PosX, Face::NegX, Face::PosY, Face::NegY]
        .into_iter()
        .map(|up| {
            let mut n = [0.0; 3];
            n[up.index() / 2] = 1.0;
            Orientation { up, safety_factor: if up == Face::PosZ { &base.stresses } else { &anyhow }.safety(|_| n) }
        })
        .collect();

    let now = setup.lines;
    let mut jobs: Vec<(&str, &FieldSpec, &Process, &[LineZone])> = vec![];
    let has_settings = !changed(&tuned).is_empty();
    let flat = FieldSpec { mode: FieldMode::Planar, ..base_spec.clone() };
    if flat != base_spec {
        jobs.push(("Flat layers", &flat, process, now));
        if has_settings {
            jobs.push(("Flat layers, walls and infill", &flat, &tuned, now));
        }
    }
    if shape != base_spec && shape != flat {
        jobs.push(("Layer shape only", &shape, process, now));
    }
    if has_settings {
        jobs.push(("Walls and infill only", &base_spec, &tuned, now));
        if shape != base_spec && shape != flat {
            jobs.push(("Layer shape, walls and infill", &shape, &tuned, now));
        }
        if shape2 != base_spec && shape2 != shape && shape2 != flat {
            jobs.push(("Refined layer shape, walls and infill", &shape2, &tuned, now));
        }
    }
    if lines != now {
        jobs.push(("Line direction only", &base_spec, &turned_process, &lines));
    }
    if tuned_lines != now {
        if has_settings {
            jobs.push(("Line direction, walls and infill", &base_spec, &turned_tuned, &tuned_lines));
        }
        if flat != base_spec {
            jobs.push(("Flat layers, line direction, walls and infill", &flat, &turned_tuned, &tuned_lines));
        }
        if shape2 != base_spec && shape2 != flat {
            jobs.push(("Layer shape, line direction, walls and infill", &shape2, &turned_tuned, &tuned_lines));
        }
    }
    let mut candidates = vec![];
    let n = jobs.len() as f64;
    for (i, (label, spec, q, l)) in jobs.into_iter().enumerate() {
        let c = ctl.part("Verifying", 0.75 + 0.25 * i as f64 / n, 0.75 + 0.25 * (i + 1) as f64 / n);
        candidates.push(check(label, spec, q, l, Some(&base.u), &c)?.0);
    }
    candidates.sort_by(|a, b| b.safety_factor.total_cmp(&a.safety_factor));

    let mut notes = model.vox.warnings.clone();
    notes.push("Safety factors are model predictions from estimated material data, not measurements. Test critical parts.".into());
    let all: Vec<Candidate> = std::iter::once(&baseline).chain(&candidates).cloned().collect();
    let twin = |c: &Candidate| {
        let same = |a: &Map<String, Value>, b: &Map<String, Value>| a.iter().filter(|x| x.0 != "infill_direction").eq(b.iter().filter(|x| x.0 != "infill_direction"));
        all.iter().find(|t| t.lines == now && t.field == c.field && same(&t.settings, &c.settings)).unwrap_or(&all[0]).safety_factor
    };
    // Turned lines only count where they clearly beat the same setup without them.
    let worth: Vec<Candidate> = all
        .iter()
        .filter(|c| c.lines == now || c.safety_factor > twin(c) * (1.0 + LINE_GAIN))
        .cloned()
        .collect();
    let best = if baseline.converged { pick(&worth, &base_spec) } else { &worth[0] };
    let kept = std::ptr::eq(best, &worth[0]);
    let gain = best.safety_factor / baseline.safety_factor - 1.0;
    if kept {
        notes.push("No printable change improved the predicted strength by enough to matter, so the current settings are kept.".into());
    } else {
        notes.push(format!("Predicted safety factor goes from {:.2} to {:.2} with {:+.0}% filament.", baseline.safety_factor, best.safety_factor, (best.mass_g / baseline.mass_g - 1.0) * 100.0));
        if best.settings.contains_key("sparse_infill_pattern") {
            notes.push("The infill pattern was chosen from simulated coefficients that assume perfect bonds; differences between similar patterns are uncertain.".into());
        }
    }
    if best.lines != now {
        notes.push(format!("Turning the lines along the load accounts for {:+.0}%. This rests on how well neighboring lines bond, which varies between printers and filaments.", (best.safety_factor / twin(best) - 1.0) * 100.0));
    } else if setup.filament.mech_line_strength < 99.9 {
        notes.push("Turning the solid lines along the load would add less than 3% here, so their directions stay as they are.".into());
    }
    if best.field.mode == FieldMode::Planar {
        let steep = all.iter().filter(|c| c.field.mode != FieldMode::Planar && c.safety_factor > best.safety_factor * (1.0 + CURVE_GAIN)).map(|c| c.max_slope_deg).fold(None, |m: Option<f64>, v| Some(m.map_or(v, |m| m.max(v))));
        notes.push(match steep {
            Some(v) => format!("The strongest curve found is only {v:.1} degrees steep, which is within the model's error, so flat layers are recommended."),
            None => FLAT_NOTE.into(),
        });
    }
    let shape_gain = candidates.iter().filter(|c| c.settings.is_empty() && c.lines == now && c.field.mode != FieldMode::Planar).map(|c| c.safety_factor / baseline.safety_factor - 1.0).fold(0.0, f64::max);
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
    let best = Best { field: best.field.clone(), settings: best.settings.clone(), lines: (best.lines != now).then(|| best.lines.clone()), safety_factor: best.safety_factor };
    ctl.part("Verifying", 0.99, 1.0).step(1.0);
    Ok(OptimizeReport { baseline, candidates, best, gain, orientations, notes })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(mode: FieldMode, slope: f64, safety_factor: f64) -> Candidate {
        let field = FieldSpec { mode, angle: slope, ..Default::default() };
        Candidate { label: String::new(), field, settings: Map::new(), lines: vec![], safety_factor, failure_mode: Mode::InPlane, mass_g: 1.0, max_slope_deg: slope, converged: true }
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
