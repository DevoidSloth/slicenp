//! Strength of printed parts: voxel finite elements with layered material,
//! a failure criterion resolved in local layer axes, and a search for the layer
//! shape and settings that carry the most load.
//!
//! What the numbers mean:
//! * Material is linear elastic and transversely isotropic about the local
//!   layer normal `Field::normal`. Shell and infill share the strain of a voxel
//!   and are checked against failure separately.
//! * The safety factor is the load multiplier at which `SHELL_SHARE` of the
//!   shell volume or `INFILL_SHARE` of the infill volume (at least
//!   `CRITICAL_VOXELS` voxels) reaches its limit. A plain maximum would grow
//!   without bound at sharp inner corners as voxels shrink. The infill share is
//!   larger because a few yielding infill lines hand their load to the walls,
//!   while a cracked shell does not recover.
//! * Voxels touching a fixture or a near-point load are not evaluated: idealised
//!   supports create stress peaks there that a real joint does not have.
//! * Not modelled: plasticity, creep, fatigue, impact, buckling, residual
//!   stress, print defects, or any bonus for interlocking curved layers.

mod fea;
pub mod homog;
mod material;
mod search;
pub mod surface;
mod voxel;
#[cfg(test)]
mod tests;

pub use material::{infill_law, InfillLaw, Law, Mode, Phase, INFILL_LAWS};
pub use search::{optimize, sweep, Best, Candidate, OptimizeParams, OptimizeReport, Orientation, SweepParams, SweepReport, SweepRow};

use crate::field::{Field, FieldMode, FieldSpec};
use crate::lines::LineZone;
use crate::mesh::{Mesh, V3};
use crate::settings::{Filament, Printer, Process};
use crate::walls::spacing;
use crate::{Error, Result};
use fea::{Element, Problem};
use material::{bin, mul6, von_mises, Plies, M6, S6};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use voxel::{Shell, Voxels};

/// Share of the shell and infill volume that must reach its limit to count as failure.
pub const SHELL_SHARE: f64 = 2e-3;
pub const INFILL_SHARE: f64 = 0.03;
pub const CRITICAL_VOXELS: f64 = 3.0;
const MAX_CASES: usize = 12;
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
    /// The face of the mesh that holds this triangle: the flat area around it, or with
    /// `curved` everything up to the next sharp edge, such as the whole wall of a hole.
    Surface {
        triangle: u32,
        #[serde(default)]
        curved: bool,
    },
}

/// A total force in newtons, spread evenly over the picked surface.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Load {
    pub pick: Pick,
    pub force: V3,
    /// Loads with the same number act together. Different numbers are separate
    /// situations: the part must survive each of them on its own.
    #[serde(default)]
    pub case: u32,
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
        let n = self.numbers();
        if n.len() > MAX_CASES {
            return bad("At most 12 separate load cases can be analyzed together.");
        }
        if let Some(k) = n.iter().find(|n| self.loads.iter().filter(|l| l.case == **n).all(|l| l.force == [0.0; 3])) {
            return bad(&format!("Load case {k} has no force."));
        }
        Ok(())
    }
    /// Loads in one case that add up to almost nothing, which hides them from the result
    /// unless the user really means to squeeze or stretch the part.
    fn cancelled(&self) -> Option<String> {
        self.numbers().into_iter().find_map(|k| {
            let l: Vec<V3> = self.loads.iter().filter(|l| l.case == k).map(|l| l.force).collect();
            let size = |f: V3| crate::mesh::dot(f, f).sqrt();
            let sum = l.iter().fold([0.0; 3], |s, f| [s[0] + f[0], s[1] + f[1], s[2] + f[2]]);
            (l.len() > 1 && size(sum) < 0.1 * l.iter().map(|f| size(*f)).sum::<f64>())
                .then(|| "Loads that act together almost cancel out. If they happen at different moments, set them to act one at a time, or this result is far too optimistic.".into())
        })
    }
    /// Load case numbers in use, ascending.
    fn numbers(&self) -> Vec<u32> {
        let mut v: Vec<u32> = self.loads.iter().map(|l| l.case).collect();
        v.sort_unstable();
        v.dedup();
        v
    }
}

/// The part and the settings it is printed with. The mesh is in plate coordinates.
#[derive(Clone, Copy)]
pub struct Setup<'a> {
    pub mesh: &'a Mesh,
    pub process: &'a Process,
    pub filament: &'a Filament,
    pub printer: &'a Printer,
    /// Line directions of this part, in plate coordinates. Empty: as set in the print settings.
    pub lines: &'a [LineZone],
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Region {
    Shell,
    Infill,
}

#[derive(Clone, Debug, Serialize)]
pub struct Cloud {
    pub count: usize,
    /// Base64 little-endian f32, as in the rest of the session API.
    pub positions: String,
    /// Local share of the failure load, worse of shell and infill. Single voxels can
    /// exceed the inverse of the safety factor, which needs a critical volume.
    pub utilization: String,
    /// Of the load case that governs.
    pub displacement: String,
}

/// Result for one load case on its own.
#[derive(Clone, Debug, Serialize)]
pub struct CaseResult {
    pub case: u32,
    pub safety_factor: f64,
    pub failure_mode: Mode,
    pub failure_region: Region,
    pub critical_point: V3,
    pub max_displacement: f64,
}

/// Everything outside `cases` is for the load case with the lowest safety factor.
#[derive(Clone, Debug, Serialize)]
pub struct StrengthReport {
    pub safety_factor: f64,
    pub failure_mode: Mode,
    pub failure_region: Region,
    pub case: u32,
    pub cases: Vec<CaseResult>,
    /// Most loaded voxel of the failing region.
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
    solid: Fill,
}
/// Directions of the solid lines inside the walls.
#[derive(Clone, Debug, PartialEq)]
enum Fill {
    Angles(Vec<f64>),
    Outline,
    Mixed,
}
impl Fill {
    fn of(z: &LineZone) -> Fill {
        if z.outline { Fill::Outline } else { Fill::Angles(z.angles.clone()) }
    }
}
/// What `plan` prints in solid areas without a line plan. Top and bottom surfaces
/// may use another pattern; the inner solid layers outnumber them.
fn default_fill(p: &Process) -> Fill {
    let a = p.infill_direction;
    match p.internal_solid_infill_pattern.as_str() {
        "alignedrectilinear" => Fill::Angles(vec![a]),
        "concentric" => Fill::Outline,
        "monotonic" | "monotonicline" | "rectilinear" | "zigzag" => Fill::Angles(vec![a, a + 90.0]),
        _ => Fill::Mixed,
    }
}
/// Directions of the solid material in one voxel.
fn plies(c: &voxel::Cell, fill: &Fill) -> Plies {
    let mut p = Plies::default();
    let round = c[3].hypot(c[4]) > 0.35;
    let along = bin((0.5 * c[4].atan2(c[3])).to_degrees() as f64);
    let outline = |p: &mut Plies, w: f64| {
        if round { p.add(along, w) } else { (0..4).for_each(|k| p.add(k * 6, w / 4.0)) }
    };
    let wall = if c[1] > 0.0 { (c[2] / c[1]).clamp(0.0, 1.0) as f64 } else { 0.0 };
    match fill {
        Fill::Outline => outline(&mut p, 1.0),
        Fill::Angles(a) => {
            outline(&mut p, wall);
            a.iter().for_each(|x| p.add(bin(*x), (1.0 - wall) / a.len() as f64));
        }
        Fill::Mixed => {
            outline(&mut p, wall);
            Plies::even().iter().for_each(|(b, w)| p.add(b, w * (1.0 - wall)));
        }
    }
    p
}
impl Layout {
    fn new(p: &Process, printer: &Printer) -> Layout {
        let w = crate::plan::Widths::new(p, printer.nozzle_diameter);
        let h = p.layer_height;
        let skin = |n: i64, min: f64| if n <= 0 { 0.0 } else { (n as f64 * h).max(min) };
        Layout {
            shell: Shell {
                wall: if p.wall_loops <= 0 { 0.0 } else { w.outer + (p.wall_loops - 1) as f64 * spacing(w.inner, h) },
                top: skin(p.top_shell_layers, p.top_shell_thickness),
                bottom: skin(p.bottom_shell_layers, p.bottom_shell_thickness),
            },
            density: (p.sparse_infill_density / 100.0).clamp(0.0, 1.0),
            pattern: p.sparse_infill_pattern.clone(),
            solid: default_fill(p),
        }
    }
}

impl Layout {
    fn deposited(&self) -> f64 {
        infill_law(&self.pattern).deposited(self.density)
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
    /// Volume of shell and infill in units of a full voxel.
    weight: Vec<[f64; 2]>,
    /// Shell and infill stress; `None` where a phase is absent.
    phase: Vec<[Option<Stress>; 2]>,
    /// Line directions of the shell.
    plies: Vec<Plies>,
    law: [Phase; 2],
    /// Volume of each phase that must fail.
    critical: [f64; 2],
}

struct Verdict {
    utilization: f64,
    mode: Mode,
    region: Region,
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
    fn check(&self, e: usize, k: usize, n: V3) -> Option<(f64, Mode)> {
        self.phase[e][k].as_ref().map(|s| worst(s, |s| if k == 0 { self.law[0].laid_utilization(s, n, &self.plies[e]) } else { self.law[1].utilization(s, n) }))
    }
    /// Worst utilization of either phase.
    fn element(&self, e: usize, n: V3) -> f64 {
        (0..2).filter_map(|k| self.check(e, k, n)).fold(0.0, |a, r| a.max(r.0))
    }
    /// Utilization of one phase that its critical volume exceeds.
    fn phase_quantile(&self, k: usize, f: impl Fn(usize) -> Option<f64>) -> f64 {
        let mut v: Vec<(f64, f64)> = (0..self.pos.len()).filter_map(|e| f(e).map(|u| (u, self.weight[e][k]))).collect();
        quantile(&mut v, self.critical[k])
    }
    fn judge(&self, normal: impl Fn(V3) -> V3 + Sync) -> Verdict {
        let all: Vec<[Option<(f64, Mode)>; 2]> = (0..self.pos.len())
            .into_par_iter()
            .with_min_len(2048)
            .map(|e| {
                let n = normal(self.pos[e]);
                [self.check(e, 0, n), self.check(e, 1, n)]
            })
            .collect();
        let q: [f64; 2] = std::array::from_fn(|k| self.phase_quantile(k, |e| all[e][k].map(|r| r.0)));
        let k = (q[1] > q[0]) as usize;
        // Mode by volume among everything at or beyond the limit; place by the peak.
        let mut votes = [(Mode::InPlane, 0.0), (Mode::Lines, 0.0), (Mode::Tension, 0.0), (Mode::Shear, 0.0)];
        let mut peak = (0.0, [0.0; 3]);
        for (e, r) in all.iter().enumerate() {
            let Some((u, m)) = r[k] else { continue };
            if u >= q[k] {
                votes.iter_mut().filter(|v| v.0 == m).for_each(|v| v.1 += self.weight[e][k]);
            }
            if u > peak.0 {
                peak = (u, self.pos[e]);
            }
        }
        let mode = votes.iter().fold(votes[0], |b, v| if v.1 > b.1 { *v } else { b }).0;
        Verdict { utilization: q[k], mode, region: if k == 0 { Region::Shell } else { Region::Infill }, at: peak.1 }
    }
    /// Drops voxels that cannot matter for any orientation: shell yielding does
    /// not depend on layers, so its quantile bounds the result from below.
    fn prune(&self) -> Stresses {
        let l = &self.law[0];
        let yielding: Vec<Option<f64>> = self.phase.par_iter().map(|p| p[0].as_ref().map(|s| worst(s, |s| (von_mises(s) / l.s_xy, Mode::InPlane)).0)).collect();
        let floor = self.phase_quantile(0, |e| yielding[e]) * 0.999;
        let reach = |e: usize| -> f64 {
            let bound = |(s, l): (&Option<Stress>, &Phase)| -> f64 {
                // The Frobenius norm bounds the traction on any plane, and von Mises to sqrt(3/2).
                // Twice that covers the directional scaling of infill.
                let weakest = l.s_z.min(l.s_shear).min(l.s_xy / 2.5).min(l.y_z / 2.5).min(l.y_shear / 1.5).min(l.line_s * l.s_xy * 0.64);
                s.as_ref().map_or(0.0, |s| worst(s, |s| ((0..6).map(|i| s[i] * s[i] * if i < 3 { 1.0 } else { 2.0 }).sum::<f64>().sqrt() / weakest, Mode::InPlane)).0)
            };
            self.phase[e].iter().zip(&self.law).map(bound).fold(0.0, f64::max)
        };
        let keep: Vec<usize> = (0..self.pos.len()).into_par_iter().filter(|&e| reach(e) >= floor).collect();
        Stresses {
            pos: keep.iter().map(|&e| self.pos[e]).collect(),
            weight: keep.iter().map(|&e| self.weight[e]).collect(),
            phase: keep.iter().map(|&e| self.phase[e]).collect(),
            plies: keep.iter().map(|&e| self.plies[e]).collect(),
            ..*self
        }
    }
}

/// The solved stresses of every load case.
struct Cases(Vec<Stresses>);
impl Cases {
    /// The case that comes closest to failure, by position, with its verdict.
    fn judge(&self, normal: impl Fn(V3) -> V3 + Sync) -> (usize, Verdict) {
        self.0.iter().map(|s| s.judge(&normal)).enumerate().reduce(|a, b| if b.1.utilization > a.1.utilization { b } else { a }).unwrap()
    }
    fn safety(&self, normal: impl Fn(V3) -> V3 + Sync) -> f64 {
        self.judge(normal).1.safety()
    }
    fn prune(&self) -> Cases {
        Cases(self.0.iter().map(Stresses::prune).collect())
    }
    /// The same stresses with other line directions, one per kept element of a case.
    fn with_plies(&self, plies: impl Fn(usize, usize) -> Plies) -> Cases {
        Cases(self.0.iter().enumerate().map(|(c, s)| Stresses { plies: (0..s.pos.len()).map(|e| plies(c, e)).collect(), pos: s.pos.clone(), weight: s.weight.clone(), phase: s.phase.clone(), ..*s }).collect())
    }
}

struct Solution {
    /// Displacements per load case.
    u: Vec<Vec<f64>>,
    iterations: usize,
    converged: bool,
    stresses: Cases,
    /// Elements that `stresses` holds.
    keep: Vec<usize>,
    /// Worst utilization of every element over all cases, for display.
    all: Vec<f64>,
    von_mises: f64,
    /// Verdict of each case, and the one that governs.
    verdicts: Vec<Verdict>,
    worst: usize,
    mass_g: f64,
}
impl Solution {
    fn verdict(&self) -> &Verdict {
        &self.verdicts[self.worst]
    }
}

/// One part with its load cases on one voxel grid.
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
    /// `density` is the printed volume fraction of the infill.
    fn mass_of(&self, phases: &[voxel::Cell], density: f64) -> f64 {
        let v: f64 = phases.iter().map(|p| p[0] as f64 * (p[1] as f64 + (1.0 - p[1] as f64) * density)).sum();
        v * self.vox.cell_volume() * self.setup.filament.filament_density / 1000.0
    }

    /// Fill of each island under a line plan.
    fn fills(&self, layout: &Layout, lines: &[LineZone]) -> Vec<Fill> {
        let v = &self.vox;
        v.islands.iter().map(|i| crate::lines::find(lines, &i.bounds, v.height(i.layer)).map_or(layout.solid.clone(), Fill::of)).collect()
    }

    fn solve(&self, field: &Field, layout: &Layout, guess: Option<&[Vec<f64>]>, ctl: &Control) -> Result<Solution> {
        self.solve_lines(field, layout, self.setup.lines, guess, ctl)
    }

    fn solve_lines(&self, field: &Field, layout: &Layout, lines: &[LineZone], guess: Option<&[Vec<f64>]>, ctl: &Control) -> Result<Solution> {
        ctl.check()?;
        let (v, h) = (&self.vox, self.vox.cols.h);
        let phases = v.cols.phases(&layout.shell);
        let mass_g = self.mass_of(&phases, layout.deposited());
        let law = [Phase::solid(self.setup.filament), Phase::infill(self.setup.filament, &layout.pattern, layout.density)];
        let void = law[1].e_xy.min(law[1].e_z).min(law[1].g_z) < VOID * law[0].e_xy;
        let filler = Phase {
            e_xy: law[1].e_xy.max(VOID * law[0].e_xy),
            e_z: law[1].e_z.max(VOID * law[0].e_z),
            g_z: law[1].g_z.max(VOID * law[0].g_z),
            ..law[1]
        };
        // Fully dense infill is the same solid as the shell.
        let share = |e: usize| if layout.density >= 0.99 { 1.0 } else { phases[v.cell[e] as usize][1] as f64 };
        let fills = self.fills(layout, lines);
        let laid: Vec<Plies> = (0..v.cell.len()).into_par_iter().map(|e| plies(&phases[v.cell[e] as usize], &fills[v.island[e] as usize])).collect();
        let normals: Vec<V3> = (0..v.cell.len()).into_par_iter().map(|e| field.normal(v.center(e))).collect();

        // Elements with nearly equal normal and shell share reuse one matrix.
        // Rounding affects stiffness only; failure uses exact normals.
        let mut index: HashMap<(i32, i32, i32, u64), u32> = HashMap::new();
        let mut kinds: Vec<(V3, f64, Plies)> = vec![];
        let directed = law[0].line_e <= 0.999;
        let mat: Vec<u32> = (0..v.cell.len())
            .map(|e| {
                let (n, s) = (normals[e], (share(e) * 12.0).round());
                let (rough, mark) = if directed { rough(&laid[e]) } else { Default::default() };
                let key = ((n[0] / n[2] / 0.04).round() as i32, (n[1] / n[2] / 0.04).round() as i32, s as i32, mark);
                *index.entry(key).or_insert_with(|| {
                    kinds.push((n, s / 12.0, rough));
                    kinds.len() as u32 - 1
                })
            })
            .collect();
        let made: Vec<(Element, [M6; 2])> = kinds
            .par_iter()
            .map(|(n, s, p)| {
                let (n, s) = (*n, *s);
                let (a, b) = (law[0].laid(p, n), filler.stiffness(n));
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
            elements: &elements,
            mat: &mat,
            scale: &scale,
        };
        let mut system = fea::System::new(&problem);
        let count = v.force.len();
        let (mut u, mut iterations, mut converged) = (vec![], 0, true);
        for (k, f) in v.force.iter().enumerate() {
            let c = ctl.part(ctl.stage, k as f64 / count as f64, (k + 1) as f64 / count as f64);
            let r = system.solve(f, guess.and_then(|g| g.get(k)).map(Vec::as_slice), fea::TOLERANCE, &c)?;
            iterations += r.iterations;
            converged &= r.converged;
            u.push(r.u);
        }
        drop(system);

        // Mostly empty voxels repeat what their neighbours show, with more noise.
        let mut keep: Vec<usize> = (0..v.cell.len()).filter(|&e| v.fill[e] >= 0.5 && !v.near_bc[e]).collect();
        if keep.is_empty() {
            keep = (0..v.cell.len()).collect();
        }
        let mut all = vec![0.0f64; v.cell.len()];
        let mut cases = vec![];
        for u in &u {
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
            weight: (0..v.cell.len()).map(|e| [share(e), 1.0 - share(e)].map(|s| s * v.fill[e] as f64)).collect(),
            phase,
            plies: laid.clone(),
            law,
            critical: [0.0; 2],
        };
        all.par_iter_mut().enumerate().for_each(|(e, a)| *a = a.max(full.element(e, normals[e])));
        let weight: Vec<[f64; 2]> = keep.iter().map(|&e| full.weight[e]).collect();
        cases.push(Stresses {
            critical: std::array::from_fn(|k| (weight.iter().map(|w| w[k]).sum::<f64>() * [SHELL_SHARE, INFILL_SHARE][k]).max(CRITICAL_VOXELS)),
            pos: keep.iter().map(|&e| full.pos[e]).collect(),
            phase: keep.iter().map(|&e| full.phase[e]).collect(),
            plies: keep.iter().map(|&e| full.plies[e]).collect(),
            weight,
            law,
        });
        }
        let verdicts: Vec<Verdict> = cases.iter().map(|s| s.judge(|p| field.normal(p))).collect();
        let worst = (0..count).fold(0, |b, k| if verdicts[k].utilization > verdicts[b].utilization { k } else { b });
        let stresses = &cases[worst];
        let von_mises = stresses.phase_quantile(0, |e| stresses.phase[e][0].as_ref().map(|s| self::worst(s, |s| (von_mises(s), Mode::InPlane)).0));
        Ok(Solution { u, iterations, converged, stresses: Cases(cases), keep, all, von_mises, verdicts, worst, mass_g })
    }
}

/// Directions rounded for the stiffness, so that elements can share matrices: steps of
/// 15 degrees and shares of a quarter. Failure uses the exact directions.
fn rough(p: &Plies) -> (Plies, u64) {
    let mut parts = [0.0f64; 12];
    p.iter().for_each(|(b, w)| parts[(b as usize).div_ceil(2) % 12] += w);
    let (mut out, mut mark) = (Plies::default(), 0);
    let q = parts.map(|w| (w * 4.0).round());
    let sum: f64 = q.iter().sum();
    if sum == 0.0 {
        return (Plies::even(), 1);
    }
    for (i, w) in q.iter().enumerate() {
        out.add(i as u8 * 2, w / sum);
        mark |= (*w as u64) << (i * 4);
    }
    (out, mark)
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
            disp.push((v.nodes[e].iter().map(|&i| s.u[s.worst][i as usize * 3 + k]).sum::<f64>() / 8.0) as f32);
        }
    }
    let mut warnings = v.warnings.clone();
    warnings.extend(case.cancelled());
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
    let q = setup.process;
    if q.sparse_infill_pattern == "honeycomb" && q.sparse_infill_density < 99.0 && field.max_slope_deg > 10.0 && field.spec.mode != FieldMode::Wave {
        warnings.push("Honeycomb infill loses up to half its strength across steeply tilted layers. This result does not include that loss; cubic or gyroid are safer here.".into());
    }
    warnings.extend(material_note(setup.filament));
    ctl.part("Solving", 0.95, 1.0).step(1.0);
    let moves = |k: usize| s.u[k].chunks(3).map(|u| crate::mesh::dot([u[0], u[1], u[2]], [u[0], u[1], u[2]]).sqrt()).fold(0.0, f64::max);
    let w = s.verdict();
    Ok(StrengthReport {
        safety_factor: w.safety(),
        failure_mode: w.mode,
        failure_region: w.region,
        case: v.case[s.worst],
        cases: s
            .verdicts
            .iter()
            .enumerate()
            .map(|(k, r)| CaseResult { case: v.case[k], safety_factor: r.safety(), failure_mode: r.mode, failure_region: r.region, critical_point: r.at, max_displacement: moves(k) })
            .collect(),
        critical_point: w.at,
        max_displacement: moves(s.worst),
        max_von_mises: s.von_mises,
        mass_g: s.mass_g,
        voxel: v.cols.h.iter().sum::<f64>() / 3.0,
        elements: n,
        iterations: s.iterations,
        converged: s.converged,
        hint: hint(w, &field),
        warnings,
        cloud: Cloud {
            count: n,
            positions: base64(&pos),
            utilization: base64(&s.all.iter().map(|&x| x as f32).collect::<Vec<_>>()),
            displacement: base64(&disp),
        },
    })
}

/// Set when strengths are library values rather than ones the user entered.
/// Data sheets for one product already disagree by up to 40%, and independent
/// tests across layers come out lower still (docs/research.md, section 2.1).
fn material_note(f: &Filament) -> Option<String> {
    let own = [f.mech_e_xy, f.mech_e_z, f.mech_s_xy, f.mech_s_z, f.mech_s_shear];
    let d = Filament::default();
    let generic = crate::materials::MATERIALS.iter().any(|m| m.mech == own) || own == [d.mech_e_xy, d.mech_e_z, d.mech_s_xy, d.mech_s_z, d.mech_s_shear];
    generic.then(|| {
        format!("Strength values for {} are generic. Brand, drying and print settings change them a lot, so take the safety factor as uncertain by roughly a factor of two. Enter measured values in the filament settings to narrow this.", f.filament_type)
    })
}

fn hint(v: &Verdict, field: &Field) -> String {
    let [x, y, z] = v.at;
    let place = format!("near x {x:.1}, y {y:.1}, z {z:.1}");
    let fix = match v.mode {
        Mode::Tension => "Rotating the part so the load runs along the layers helps most. Tilted layers help in part; run the optimizer to see how much.",
        Mode::Lines => "Neighboring lines pull apart. Run the optimizer to turn the lines along the load, or add walls.",
        Mode::Shear => "Turn the part so layers are not parallel to the shear direction, or add walls. Curved layers can help; run the optimizer to check.",
        Mode::InPlane if field.spec.mode == FieldMode::Planar => "Layer direction is not the limit here. Add walls or infill, thicken the part there, or use a stronger filament.",
        Mode::InPlane => "The layers already carry load along their strong direction. Add walls or infill, or thicken the part there.",
    };
    let fix = if v.region == Region::Infill { "The infill gives way first. Raise infill density or pick a stiffer pattern; more walls also relieve it." } else { fix };
    let state = match v.safety() {
        s if s < 1.0 => "Predicted to fail at this load",
        s if s < 2.0 => "Little margin",
        _ => "Weakest spot",
    };
    let what = match v.mode {
        Mode::Tension => "layers pull apart",
        Mode::Shear => "layers slide",
        Mode::InPlane => "material yields",
        Mode::Lines => "lines in a layer separate",
    };
    let part = if v.region == Region::Infill { "inside the infill, " } else { "" };
    format!("{state}: {part}{what} {place}. {fix}")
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
