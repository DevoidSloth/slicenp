//! Strength of printed parts: voxel finite elements with layered material,
//! a failure criterion resolved in local layer axes, and a search for the layer
//! shape and settings that carry the most load.
//!
//! What the numbers mean:
//! * Material is linear elastic and transversely isotropic about the local
//!   layer normal `Field::normal`. Shell and infill share the strain of a voxel
//!   and are checked against failure separately.
//! * The safety factor is the load multiplier at which the worst
//!   `CRITICAL_SHARE` of the evaluated volume (at least `CRITICAL_VOXELS`
//!   voxels) reaches its limit. A plain maximum would grow without bound at
//!   sharp inner corners as voxels shrink.
//! * Voxels touching a fixture or load patch are not evaluated: idealised
//!   supports create stress peaks there that a real joint does not have.
//! * Not modelled: plasticity, creep, fatigue, impact, buckling, residual
//!   stress, print defects, or any bonus for interlocking curved layers.

mod fea;
mod material;
mod search;
mod voxel;
#[cfg(test)]
mod tests;

pub use material::{infill_law, InfillLaw, Law, Mode, Phase, INFILL_LAWS};
pub use search::{optimize, sweep, Best, Candidate, OptimizeParams, OptimizeReport, Orientation, SweepParams, SweepReport, SweepRow};

use crate::field::{Field, FieldMode, FieldSpec};
use crate::mesh::{Mesh, V3};
use crate::settings::{Filament, Printer, Process};
use crate::walls::spacing;
use crate::{Error, Result};
use fea::{Element, Problem};
use material::{mul6, von_mises, M6, S6};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use voxel::{Shell, Voxels};

/// Share of the evaluated volume that must reach its limit to count as failure.
pub const CRITICAL_SHARE: f64 = 5e-4;
pub const CRITICAL_VOXELS: f64 = 3.0;
/// Reported when the loads cause no meaningful stress.
pub const MAX_SAFETY: f64 = 1000.0;
/// Default element count for `analyze` and final checks.
const FINE: f64 = 90_000.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Face {
    #[serde(rename = "+x")]
    PosX,
    #[serde(rename = "-x")]
    NegX,
    #[serde(rename = "+y")]
    PosY,
    #[serde(rename = "-y")]
    NegY,
    #[serde(rename = "+z")]
    PosZ,
    #[serde(rename = "-z")]
    NegZ,
}
impl Face {
    fn index(self) -> usize {
        self as usize
    }
}

/// Selects surface voxels, in plate coordinates. `Face` is the outermost layer
/// of the part in that direction.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Pick {
    Face(Face),
    Box { min: V3, max: V3 },
    Sphere { center: V3, radius: f64 },
}

/// A total force in newtons, spread evenly over the picked surface.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Load {
    pub pick: Pick,
    pub force: V3,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LoadCase {
    pub fixtures: Vec<Pick>,
    pub loads: Vec<Load>,
    /// Voxel edge in mm. Chosen for about 90k elements when absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub voxel: Option<f64>,
    /// Object id; resolved by the caller.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub object: Option<serde_json::Value>,
}
impl LoadCase {
    fn check(&self) -> Result<()> {
        let bad = |m: &str| Err(Error::Config(m.into()));
        if self.fixtures.is_empty() {
            return bad("Add at least one fixture: a place where the part is held.");
        }
        if self.loads.is_empty() {
            return bad("Add at least one load.");
        }
        if self.loads.iter().any(|l| l.force.iter().any(|f| !f.is_finite())) {
            return bad("Load forces must be finite numbers.");
        }
        if self.loads.iter().all(|l| l.force == [0.0; 3]) {
            return bad("All loads are zero.");
        }
        Ok(())
    }
}

/// The part and the settings it is printed with. The mesh is in plate coordinates.
#[derive(Clone, Copy)]
pub struct Setup<'a> {
    pub mesh: &'a Mesh,
    pub process: &'a Process,
    pub filament: &'a Filament,
    pub printer: &'a Printer,
}

/// Cancellation and progress. `progress` receives a stage name and a fraction from 0 to 1.
#[derive(Clone, Copy)]
pub struct Control<'a> {
    pub cancel: &'a AtomicBool,
    pub progress: &'a (dyn Fn(&str, f64) + Sync),
    stage: &'a str,
    span: (f64, f64),
}
impl<'a> Control<'a> {
    pub fn new(cancel: &'a AtomicBool, progress: &'a (dyn Fn(&str, f64) + Sync)) -> Control<'a> {
        Control { cancel, progress, stage: "Analyzing", span: (0.0, 1.0) }
    }
    fn part(&self, stage: &'a str, a: f64, b: f64) -> Control<'a> {
        let (o, w) = (self.span.0, self.span.1 - self.span.0);
        let c = Control { stage, span: (o + a * w, o + b * w), ..*self };
        c.step(0.0);
        c
    }
    fn step(&self, f: f64) {
        let f = if f.is_finite() { f.clamp(0.0, 1.0) } else { 0.0 };
        (self.progress)(self.stage, self.span.0 + f * (self.span.1 - self.span.0));
    }
    fn check(&self) -> Result<()> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(Error::Slice("Cancelled.".into()));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Cloud {
    pub count: usize,
    /// Base64 little-endian f32, as in the rest of the session API.
    pub positions: String,
    pub utilization: String,
    pub displacement: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct StrengthReport {
    pub safety_factor: f64,
    pub failure_mode: Mode,
    pub critical_point: V3,
    /// Largest nodal displacement, mm.
    pub max_displacement: f64,
    /// Von Mises stress in the shell phase, by the same percentile as the safety factor, MPa.
    pub max_von_mises: f64,
    pub mass_g: f64,
    pub voxel: f64,
    pub elements: usize,
    pub iterations: usize,
    pub converged: bool,
    pub hint: String,
    pub warnings: Vec<String>,
    pub cloud: Cloud,
}

/// Print parameters that change the material layout, in physical units.
#[derive(Clone, Debug, PartialEq)]
struct Layout {
    shell: Shell,
    density: f64,
    pattern: String,
}
impl Layout {
    fn new(p: &Process, printer: &Printer) -> Layout {
        let width = |own: f64, auto: f64| {
            if own > 0.0 { own } else if p.line_width > 0.0 { p.line_width } else { auto * printer.nozzle_diameter }
        };
        let (outer, inner) = (width(p.outer_wall_line_width, 1.05), width(p.inner_wall_line_width, 1.125));
        let h = p.layer_height;
        let skin = |n: i64, min: f64| if n <= 0 { 0.0 } else { (n as f64 * h).max(min) };
        Layout {
            shell: Shell {
                wall: if p.wall_loops <= 0 { 0.0 } else { outer + (p.wall_loops - 1) as f64 * spacing(inner, h) },
                top: skin(p.top_shell_layers, p.top_shell_thickness),
                bottom: skin(p.bottom_shell_layers, p.bottom_shell_thickness),
            },
            density: (p.sparse_infill_density / 100.0).clamp(0.0, 1.0),
            pattern: p.sparse_infill_pattern.clone(),
        }
    }
}

fn build_field(s: &Setup, spec: &FieldSpec) -> Field {
    let p = s.process;
    Field::build(spec, s.mesh, &s.printer.tool(), p.np_base_height, p.np_cap_height, p.np_shell_layers.max(1) as usize, p.layer_height)
}

/// Stress of one phase at a voxel: centre value and half-differences along x, y, z.
type Stress = [[f32; 6]; 4];

/// Stress field of one solved configuration, ready to be judged under any layer orientation.
struct Stresses {
    pos: Vec<V3>,
    weight: Vec<f64>,
    /// Shell and infill stress; `None` where a phase is absent.
    phase: Vec<[Option<Stress>; 2]>,
    law: [Phase; 2],
    /// Volume that must fail.
    critical: f64,
}

struct Verdict {
    utilization: f64,
    mode: Mode,
    at: V3,
}
impl Verdict {
    fn safety(&self) -> f64 {
        (1.0 / self.utilization.max(1e-12)).min(MAX_SAFETY)
    }
}

/// Worst value over the six face centres of a voxel. Bending peaks at faces, and
/// face centres are less noisy than corners on stair-stepped surfaces.
fn worst(s: &Stress, mut f: impl FnMut(&S6) -> (f64, Mode)) -> (f64, Mode) {
    let mut best = (0.0, Mode::InPlane);
    for k in 1..4 {
        for sg in [1.0f32, -1.0] {
            let r = f(&std::array::from_fn(|i| (s[0][i] + sg * s[k][i]) as f64));
            if r.0 > best.0 {
                best = r;
            }
        }
    }
    best
}

/// Value exceeded by the worst `critical` volume.
fn quantile(v: &mut [(f64, f64)], critical: f64) -> f64 {
    v.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
    let mut sum = 0.0;
    for (u, w) in v.iter() {
        sum += w;
        if sum >= critical * 0.999 {
            return *u;
        }
    }
    v.last().map_or(0.0, |x| x.0)
}

impl Stresses {
    fn element(&self, e: usize, n: V3) -> (f64, Mode) {
        let mut best = (0.0, Mode::InPlane);
        for (s, law) in self.phase[e].iter().zip(&self.law) {
            if let Some(s) = s {
                let r = worst(s, |s| law.utilization(s, n));
                if r.0 > best.0 {
                    best = r;
                }
            }
        }
        best
    }
    fn judge(&self, normal: impl Fn(V3) -> V3 + Sync) -> Verdict {
        let all: Vec<(f64, Mode)> = (0..self.pos.len()).into_par_iter().with_min_len(2048).map(|e| self.element(e, normal(self.pos[e]))).collect();
        let mut v: Vec<(f64, f64)> = all.iter().zip(&self.weight).map(|(a, w)| (a.0, *w)).collect();
        let utilization = quantile(&mut v, self.critical);
        let top = (0..all.len()).max_by(|&a, &b| all[a].0.total_cmp(&all[b].0));
        Verdict { utilization, mode: top.map_or(Mode::InPlane, |e| all[e].1), at: top.map_or([0.0; 3], |e| self.pos[e]) }
    }
    /// Drops voxels that cannot matter for any orientation: yielding does not
    /// depend on layers, so its percentile bounds the result from below.
    fn prune(&self) -> Stresses {
        let bound: Vec<(f64, f64)> = (0..self.pos.len())
            .into_par_iter()
            .map(|e| {
                let (mut lo, mut hi) = (0.0f64, 0.0f64);
                for (s, l) in self.phase[e].iter().zip(&self.law) {
                    if let Some(s) = s {
                        lo = lo.max(worst(s, |s| (von_mises(s) / l.s_xy, Mode::InPlane)).0);
                        // The Frobenius norm bounds the traction on any plane, and von Mises to sqrt(3/2).
                        hi = hi.max(worst(s, |s| {
                            let f = (0..6).map(|i| s[i] * s[i] * if i < 3 { 1.0 } else { 2.0 }).sum::<f64>().sqrt();
                            (f / l.s_z.min(l.s_shear).min(l.s_xy / 1.5f64.sqrt()), Mode::InPlane)
                        }).0);
                    }
                }
                (lo, hi)
            })
            .collect();
        let mut v: Vec<(f64, f64)> = bound.iter().zip(&self.weight).map(|(b, w)| (b.0, *w)).collect();
        let floor = quantile(&mut v, self.critical) * 0.999;
        let keep: Vec<usize> = (0..self.pos.len()).filter(|&e| bound[e].1 >= floor).collect();
        Stresses {
            pos: keep.iter().map(|&e| self.pos[e]).collect(),
            weight: keep.iter().map(|&e| self.weight[e]).collect(),
            phase: keep.iter().map(|&e| self.phase[e]).collect(),
            ..*self
        }
    }
}

struct Solution {
    u: Vec<f64>,
    iterations: usize,
    converged: bool,
    stresses: Stresses,
    /// Utilization of every element, for display.
    all: Vec<f64>,
    von_mises: f64,
    verdict: Verdict,
    mass_g: f64,
}

/// One part with one load case on one voxel grid.
struct Model<'a> {
    setup: Setup<'a>,
    vox: Voxels,
}

/// Smallest share of a voxel for which a phase is checked against failure.
const MIN_PHASE: f64 = 0.05;
/// Void and near-void infill keep this relative stiffness so the system stays solvable.
const VOID: f64 = 1e-4;

impl<'a> Model<'a> {
    fn new(setup: Setup<'a>, case: &LoadCase, target: f64) -> Result<Model<'a>> {
        Ok(Model { setup, vox: Voxels::new(setup.mesh, case, target)? })
    }
    fn mass_of(&self, phases: &[[f32; 2]], density: f64) -> f64 {
        let v: f64 = phases.iter().map(|p| p[0] as f64 * (p[1] as f64 + (1.0 - p[1] as f64) * density)).sum();
        v * self.vox.cell_volume() * self.setup.filament.filament_density / 1000.0
    }

    fn solve(&self, field: &Field, layout: &Layout, guess: Option<&[f64]>, ctl: &Control) -> Result<Solution> {
        ctl.check()?;
        let (v, h) = (&self.vox, self.vox.cols.h);
        let phases = v.cols.phases(&layout.shell);
        let mass_g = self.mass_of(&phases, layout.density);
        let law = [Phase::solid(self.setup.filament), Phase::infill(self.setup.filament, &layout.pattern, layout.density)];
        let void = law[1].e_xy.min(law[1].e_z).min(law[1].g_z) < VOID * law[0].e_xy;
        let filler = Phase {
            e_xy: law[1].e_xy.max(VOID * law[0].e_xy),
            e_z: law[1].e_z.max(VOID * law[0].e_z),
            g_z: law[1].g_z.max(VOID * law[0].g_z),
            ..law[1]
        };
        let share = |e: usize| phases[v.cell[e] as usize][1] as f64;
        let normals: Vec<V3> = (0..v.cell.len()).into_par_iter().map(|e| field.normal(v.center(e))).collect();

        // Elements with nearly equal normal and shell share reuse one matrix.
        // Rounding affects stiffness only; failure uses exact normals.
        let mut index: HashMap<(i32, i32, i32), u32> = HashMap::new();
        let mut kinds: Vec<(V3, f64)> = vec![];
        let mat: Vec<u32> = (0..v.cell.len())
            .map(|e| {
                let (n, s) = (normals[e], (share(e) * 12.0).round());
                let key = ((n[0] / n[2] / 0.04).round() as i32, (n[1] / n[2] / 0.04).round() as i32, s as i32);
                *index.entry(key).or_insert_with(|| {
                    kinds.push((n, s / 12.0));
                    kinds.len() as u32 - 1
                })
            })
            .collect();
        let made: Vec<(Element, [M6; 2])> = kinds
            .par_iter()
            .map(|&(n, s)| {
                let (a, b) = (law[0].stiffness(n), filler.stiffness(n));
                let c: M6 = std::array::from_fn(|i| std::array::from_fn(|j| s * a[i][j] + (1.0 - s) * b[i][j]));
                (Element::new(&c, h), [a, b])
            })
            .collect();
        let (elements, stiff): (Vec<Element>, Vec<[M6; 2]>) = made.into_iter().unzip();
        let scale: Vec<f64> = v.fill.iter().map(|&f| f as f64).collect();
        let problem = Problem {
            n: v.cols.n,
            coord: &v.coord,
            nodes: &v.nodes,
            node_coord: &v.node_coord,
            fixed: &v.fixed,
            force: &v.force,
            elements: &elements,
            mat: &mat,
            scale: &scale,
        };
        let fea::Solved { u, iterations, converged } = fea::solve(&problem, guess, ctl)?;

        let phase: Vec<[Option<Stress>; 2]> = (0..v.cell.len())
            .into_par_iter()
            .map(|e| {
                let m = mat[e] as usize;
                let ue: [f64; 24] = std::array::from_fn(|i| u[v.nodes[e][i / 3] as usize * 3 + i % 3]);
                let strain = elements[m].strain(&ue, h);
                let stress = |c: &M6| -> Stress { strain.map(|s| mul6(c, &s).map(|x| x as f32)) };
                let s = share(e);
                [
                    (s >= MIN_PHASE).then(|| stress(&stiff[m][0])),
                    (1.0 - s >= MIN_PHASE && !void).then(|| stress(&stiff[m][1])),
                ]
            })
            .collect();
        let full = Stresses {
            pos: (0..v.cell.len()).map(|e| v.center(e)).collect(),
            weight: v.fill.iter().map(|&f| f as f64).collect(),
            phase,
            law,
            critical: 0.0,
        };
        let all: Vec<f64> = (0..v.cell.len()).into_par_iter().map(|e| full.element(e, normals[e]).0).collect();
        // Mostly empty voxels repeat what their neighbours show, with more noise.
        let mut keep: Vec<usize> = (0..all.len()).filter(|&e| v.fill[e] >= 0.5 && !v.near_bc[e]).collect();
        if keep.is_empty() {
            keep = (0..all.len()).collect();
        }
        let weight: Vec<f64> = keep.iter().map(|&e| full.weight[e]).collect();
        let stresses = Stresses {
            critical: (weight.iter().sum::<f64>() * CRITICAL_SHARE).max(CRITICAL_VOXELS),
            pos: keep.iter().map(|&e| full.pos[e]).collect(),
            phase: keep.iter().map(|&e| full.phase[e]).collect(),
            weight,
            law,
        };
        let mut vm: Vec<(f64, f64)> = stresses
            .phase
            .iter()
            .zip(&stresses.weight)
            .map(|(p, w)| (p[0].as_ref().map_or(0.0, |s| worst(s, |s| (von_mises(s), Mode::InPlane)).0), *w))
            .collect();
        let von_mises = quantile(&mut vm, stresses.critical);
        let verdict = stresses.judge(|p| field.normal(p));
        Ok(Solution { u, iterations, converged, stresses, all, von_mises, verdict, mass_g })
    }
}

/// Safety factor of the part as currently configured.
pub fn analyze(setup: Setup, case: &LoadCase, ctl: &Control) -> Result<StrengthReport> {
    let c = ctl.part("Building voxels", 0.0, 0.1);
    c.check()?;
    let model = Model::new(setup, case, FINE)?;
    let field = build_field(&setup, &setup.process.field()?);
    let layout = Layout::new(setup.process, setup.printer);
    let s = model.solve(&field, &layout, None, &ctl.part("Solving", 0.1, 0.95))?;
    let v = &model.vox;
    let n = v.cell.len();
    let mut pos = Vec::with_capacity(n * 3);
    let mut disp = Vec::with_capacity(n * 3);
    for e in 0..n {
        pos.extend(v.center(e).map(|x| x as f32));
        for k in 0..3 {
            disp.push((v.nodes[e].iter().map(|&i| s.u[i as usize * 3 + k]).sum::<f64>() / 8.0) as f32);
        }
    }
    let mut warnings = v.warnings.clone();
    if !s.converged {
        warnings.push("The solver did not converge. Treat this result as unreliable.".into());
    }
    if field.limited < 0.99 {
        warnings.push(format!(
            "The toolhead cannot reach the requested layer shape. It was scaled to {:.0}% (steepest slope {:.1}°).",
            field.limited * 100.0,
            field.max_slope_deg
        ));
    }
    if !setup.mesh.info().watertight {
        warnings.push("The mesh is not watertight, so the analyzed solid may be incomplete.".into());
    }
    ctl.part("Solving", 0.95, 1.0).step(1.0);
    Ok(StrengthReport {
        safety_factor: s.verdict.safety(),
        failure_mode: s.verdict.mode,
        critical_point: s.verdict.at,
        max_displacement: s.u.chunks(3).map(|u| crate::mesh::dot([u[0], u[1], u[2]], [u[0], u[1], u[2]]).sqrt()).fold(0.0, f64::max),
        max_von_mises: s.von_mises,
        mass_g: s.mass_g,
        voxel: v.cols.h.iter().sum::<f64>() / 3.0,
        elements: n,
        iterations: s.iterations,
        converged: s.converged,
        hint: hint(&s.verdict, &field),
        warnings,
        cloud: Cloud {
            count: n,
            positions: base64(&pos),
            utilization: base64(&s.all.iter().map(|&x| x as f32).collect::<Vec<_>>()),
            displacement: base64(&disp),
        },
    })
}

fn hint(v: &Verdict, field: &Field) -> String {
    let [x, y, z] = v.at;
    let place = format!("near x {x:.1}, y {y:.1}, z {z:.1}");
    let fix = match v.mode {
        Mode::Tension => "Rotating the part so the load runs along the layers helps most. Tilted layers help in part; run the optimizer to see how much.",
        Mode::Shear => "Turn the part so layers are not parallel to the shear direction, or add walls. Curved layers can help; run the optimizer to check.",
        Mode::InPlane if field.spec.mode == FieldMode::Planar => "Layer direction is not the limit here. Add walls or infill, thicken the part there, or use a stronger filament.",
        Mode::InPlane => "The layers already carry load along their strong direction. Add walls or infill, or thicken the part there.",
    };
    let state = match v.safety() {
        s if s < 1.0 => "Predicted to fail at this load",
        s if s < 2.0 => "Little margin",
        _ => "Weakest spot",
    };
    format!("{state}: {} {place}. {fix}", match v.mode {
        Mode::Tension => "layers pull apart",
        Mode::Shear => "layers slide",
        Mode::InPlane => "material yields",
    })
}

fn base64(v: &[f32]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let b: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
    let mut o = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            o.push(if i <= c.len() { A[(n >> (18 - 6 * i)) as usize & 63] as char } else { '=' });
        }
    }
    o
}
