//! Effective properties of a periodic-looking block, such as sparse infill, by
//! numerical homogenisation.
//!
//! The block boundary follows a uniform strain (kinematic uniform boundary
//! conditions). This gives an upper bound that tightens as the block grows
//! relative to the infill cell; see `docs/infill-study.md` for its size.

use super::fea::{Element, Problem, System};
use super::material::{mul6, Phase, M6, S6};
use super::voxel::{number_nodes, NONE};
use super::{quantile, worst, Control, Stress};
use crate::mesh::V3;
use crate::{Error, Result};
use rayon::prelude::*;
use std::collections::HashMap;

/// Voxelized block. Cells are x-fastest.
pub struct Block {
    pub n: [usize; 3],
    pub h: V3,
    /// Filled volume fraction per cell.
    pub fill: Vec<f32>,
    /// Layer normal per cell.
    pub normal: Vec<V3>,
}

pub struct Effective {
    /// Volume-averaged stress per unit macroscopic strain, Voigt order xx, yy, zz, xy, yz, zx.
    pub stiffness: M6,
    pub compliance: M6,
    pub elements: usize,
    pub iterations: usize,
    pub converged: bool,
    /// Filled volume fraction of the block after discarding loose material.
    pub solid: f64,
    /// Share of material not connected to the block boundary.
    pub loose: f64,
    law: Phase,
    normal: Vec<V3>,
    weight: Vec<f64>,
    /// Stress of each evaluated cell for each unit strain.
    cells: Vec<[Stress; 6]>,
}

const TOLERANCE: f64 = 1e-5;

fn unit_strain(m: usize) -> impl Fn(V3) -> V3 {
    move |p| match m {
        0 => [p[0], 0.0, 0.0],
        1 => [0.0, p[1], 0.0],
        2 => [0.0, 0.0, p[2]],
        3 => [0.5 * p[1], 0.5 * p[0], 0.0],
        4 => [0.0, 0.5 * p[2], 0.5 * p[1]],
        _ => [0.5 * p[2], 0.0, 0.5 * p[0]],
    }
}

struct Grid<'a> {
    b: &'a Block,
    coord: Vec<[u32; 3]>,
    cell: Vec<usize>,
    nodes: Vec<[u32; 8]>,
    node_coord: Vec<[u32; 3]>,
    fixed: Vec<bool>,
    elements: Vec<Element>,
    stiff: Vec<M6>,
    mat: Vec<u32>,
    scale: Vec<f64>,
    loose: f64,
}

impl<'a> Grid<'a> {
    /// Keeps material connected to a held node; `held` marks boundary positions.
    fn new(b: &'a Block, law: &Phase, held: impl Fn([u32; 3]) -> bool) -> Result<Grid<'a>> {
        let n = b.n;
        let xyz = |c: usize| [c % n[0], c / n[0] % n[1], c / (n[0] * n[1])].map(|x| x as u32);
        let step = [1, n[0], n[0] * n[1]];
        let on = |c: usize| b.fill[c] >= 0.1;
        let touches = |c: usize| {
            let p = xyz(c);
            (0..8).any(|a| held([p[0] + (a & 1), p[1] + (a >> 1 & 1), p[2] + (a >> 2)]))
        };
        let mut seen: Vec<bool> = (0..b.fill.len()).map(|c| on(c) && touches(c)).collect();
        let mut stack: Vec<usize> = (0..seen.len()).filter(|&c| seen[c]).collect();
        while let Some(c) = stack.pop() {
            let p = xyz(c);
            for k in 0..3 {
                for (ok, m) in [(p[k] > 0, c.wrapping_sub(step[k])), (p[k] + 1 < n[k] as u32, c + step[k])] {
                    if ok && on(m) && !seen[m] {
                        seen[m] = true;
                        stack.push(m);
                    }
                }
            }
        }
        let cell: Vec<usize> = (0..seen.len()).filter(|&c| seen[c]).collect();
        if cell.is_empty() {
            return Err(Error::Slice("The block holds no connected material.".into()));
        }
        let all: f64 = b.fill.iter().map(|&f| f as f64).sum();
        let kept: f64 = cell.iter().map(|&c| b.fill[c] as f64).sum();
        let coord: Vec<[u32; 3]> = cell.iter().map(|&c| xyz(c)).collect();
        let (nodes, node_coord) = number_nodes(&coord, n);
        let mut index: HashMap<(i32, i32), u32> = HashMap::new();
        let mut stiff = vec![];
        let mat = cell
            .iter()
            .map(|&c| {
                let v = b.normal[c];
                let key = ((v[0] / v[2] / 0.03).round() as i32, (v[1] / v[2] / 0.03).round() as i32);
                *index.entry(key).or_insert_with(|| {
                    stiff.push(law.stiffness(v));
                    stiff.len() as u32 - 1
                })
            })
            .collect();
        debug_assert!(nodes.iter().flatten().all(|&v| v != NONE));
        Ok(Grid {
            b,
            fixed: node_coord.iter().map(|&p| held(p)).collect(),
            elements: stiff.par_iter().map(|c| Element::new(c, b.h)).collect(),
            scale: cell.iter().map(|&c| b.fill[c] as f64).collect(),
            loose: 1.0 - kept / all,
            coord,
            cell,
            nodes,
            node_coord,
            stiff,
            mat,
        })
    }
    fn system(&self) -> System {
        System::new(&Problem {
            n: self.b.n,
            coord: &self.coord,
            nodes: &self.nodes,
            node_coord: &self.node_coord,
            fixed: &self.fixed,
            force: &[],
            elements: &self.elements,
            mat: &self.mat,
            scale: &self.scale,
        })
    }
    /// Displacement whose held nodes follow unit strain `m`.
    fn respond(&self, sys: &mut System, m: usize, ctl: &Control) -> Result<(Vec<f64>, usize, bool)> {
        let f = unit_strain(m);
        let affine: Vec<f64> = self.node_coord.iter().flat_map(|p| f(std::array::from_fn(|k| p[k] as f64 * self.b.h[k]))).collect();
        let force: Vec<f64> = sys.internal_force(&affine).iter().map(|x| -x).collect();
        let s = sys.solve(&force, None, TOLERANCE, ctl)?;
        Ok((affine.iter().zip(&s.u).map(|(a, b)| a + b).collect(), s.iterations, s.converged))
    }
    fn stress(&self, u: &[f64], e: usize) -> Stress {
        let ue: [f64; 24] = std::array::from_fn(|i| u[self.nodes[e][i / 3] as usize * 3 + i % 3]);
        let m = self.mat[e] as usize;
        self.elements[m].strain(&ue, self.b.h).map(|s| mul6(&self.stiff[m], &s).map(|x| x as f32))
    }
    fn mean_stress(&self, u: &[f64]) -> S6 {
        let mut s = [0.0; 6];
        for e in 0..self.cell.len() {
            let t = self.stress(u, e);
            (0..6).for_each(|i| s[i] += t[0][i] as f64 * self.scale[e]);
        }
        s.map(|x| x / self.b.fill.len() as f64)
    }
}

/// Full stiffness tensor and local stress fields. Cells within `margin` mm of
/// the boundary are left out of the strength evaluation.
pub fn homogenize(b: &Block, law: &Phase, margin: f64, ctl: &Control) -> Result<Effective> {
    let n = b.n;
    let g = Grid::new(b, law, |p| (0..3).any(|k| p[k] == 0 || p[k] as usize == n[k]))?;
    let mut sys = g.system();
    let keep: Vec<usize> = (0..g.cell.len())
        .filter(|&e| b.fill[g.cell[e]] >= 0.5)
        .filter(|&e| (0..3).all(|k| { let x = (g.coord[e][k] as f64 + 0.5) * b.h[k]; x > margin && x < n[k] as f64 * b.h[k] - margin }))
        .collect();
    let mut cells = vec![[[[0f32; 6]; 4]; 6]; keep.len()];
    let mut c = [[0.0; 6]; 6];
    let (mut iterations, mut converged) = (0, true);
    for m in 0..6 {
        let (u, it, ok) = g.respond(&mut sys, m, ctl)?;
        iterations = iterations.max(it);
        converged &= ok;
        let s = g.mean_stress(&u);
        (0..6).for_each(|i| c[i][m] = s[i]);
        cells.par_iter_mut().zip(&keep).for_each(|(o, &e)| o[m] = g.stress(&u, e));
    }
    let stiffness: M6 = std::array::from_fn(|i| std::array::from_fn(|j| 0.5 * (c[i][j] + c[j][i])));
    Ok(Effective {
        compliance: invert(&stiffness),
        stiffness,
        elements: g.cell.len(),
        iterations,
        converged,
        solid: g.scale.iter().sum::<f64>() / b.fill.len() as f64,
        loose: g.loose,
        law: *law,
        normal: keep.iter().map(|&e| b.normal[g.cell[e]]).collect(),
        weight: keep.iter().map(|&e| g.scale[e]).collect(),
        cells,
    })
}

/// Modulus along axis `k` of the block pulled between two bonded plates with
/// free sides. Cut infill lines carry nothing, so this is a low estimate.
pub fn free_sided_modulus(b: &Block, law: &Phase, k: usize, ctl: &Control) -> Result<f64> {
    let g = Grid::new(b, law, |p| p[k] == 0 || p[k] as usize == b.n[k])?;
    let (u, _, _) = g.respond(&mut g.system(), k, ctl)?;
    Ok(g.mean_stress(&u)[k])
}

fn invert(m: &M6) -> M6 {
    let mut a = *m;
    let mut b: M6 = std::array::from_fn(|i| std::array::from_fn(|j| (i == j) as u8 as f64));
    for p in 0..6 {
        let d = 1.0 / a[p][p];
        for j in 0..6 {
            a[p][j] *= d;
            b[p][j] *= d;
        }
        for i in (0..6).filter(|&i| i != p) {
            let f = a[i][p];
            for j in 0..6 {
                a[i][j] -= f * a[p][j];
                b[i][j] -= f * b[p][j];
            }
        }
    }
    b
}

/// Unit uniaxial stress along `d`.
pub fn pull(d: V3) -> S6 {
    [d[0] * d[0], d[1] * d[1], d[2] * d[2], d[0] * d[1], d[1] * d[2], d[2] * d[0]]
}

impl Effective {
    /// Young's modulus along unit vector `d`.
    pub fn young(&self, d: V3) -> f64 {
        let s = pull(d);
        1.0 / mul6(&self.compliance, &s).iter().zip(&s).map(|(e, s)| e * s).sum::<f64>()
    }
    /// Shear modulus; `k` is 3 (xy), 4 (yz) or 5 (zx).
    pub fn shear(&self, k: usize) -> f64 {
        1.0 / self.compliance[k][k]
    }
    /// Macroscopic load multiplier on `stress` at which the worst `share` of the
    /// printed volume reaches the material's failure criterion.
    pub fn strength(&self, stress: S6, share: f64) -> f64 {
        let e = mul6(&self.compliance, &stress);
        let mut v: Vec<(f64, f64)> = self
            .cells
            .par_iter()
            .zip(&self.normal)
            .zip(&self.weight)
            .map(|((c, n), w)| {
                let s: Stress = std::array::from_fn(|k| std::array::from_fn(|i| (0..6).map(|m| c[m][k][i] * e[m] as f32).sum()));
                (worst(&s, |s| self.law.utilization(s, *n)).0, *w)
            })
            .collect();
        let total: f64 = self.weight.iter().sum();
        1.0 / quantile(&mut v, share * total).max(1e-12)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Filament;
    use std::sync::atomic::AtomicBool;

    fn block(fill: impl Fn([usize; 3]) -> f32) -> Block {
        let n = [16, 16, 16];
        let f = (0..4096).map(|c| fill([c % 16, c / 16 % 16, c / 256])).collect();
        Block { n, h: [0.5; 3], fill: f, normal: vec![[0.0, 0.0, 1.0]; 4096] }
    }
    #[test]
    fn solid_and_plate_stacks_match_theory() {
        let stop = AtomicBool::new(false);
        let ctl = Control::new(&stop, &|_, _| {});
        let law = Phase::solid(&Filament::default());
        let e = homogenize(&block(|_| 1.0), &law, 1.0, &ctl).unwrap();
        let near = |a: f64, b: f64, t: f64| assert!((a / b - 1.0).abs() < t, "{a} vs {b}");
        near(e.young([1.0, 0.0, 0.0]), law.e_xy, 1e-3);
        near(e.young([0.0, 0.0, 1.0]), law.e_z, 1e-3);
        near(e.shear(4), law.g_z, 1e-3);
        near(e.strength(pull([0.0, 0.0, 1.0]), 0.02), law.s_z, 1e-3);
        // Vertical plates normal to x, every fourth cell: full share along y and z.
        let p = homogenize(&block(|c| (c[0] % 4 == 1) as u8 as f32), &law, 1.0, &ctl).unwrap();
        near(p.solid, 0.25, 1e-6);
        near(p.young([0.0, 0.0, 1.0]), 0.25 * law.e_z, 0.02);
        near(p.strength(pull([0.0, 0.0, 1.0]), 0.02), 0.25 * law.s_z, 0.05);
        near(free_sided_modulus(&block(|c| (c[0] % 4 == 1) as u8 as f32), &law, 2, &ctl).unwrap(), 0.25 * law.e_z, 0.05);
        // Across the plates only the clamped rim resists: the bias of this boundary condition.
        assert!(p.young([1.0, 0.0, 0.0]) < 0.05 * law.e_xy, "{}", p.young([1.0, 0.0, 0.0]));
    }
}
