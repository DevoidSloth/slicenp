//! Linear elasticity on voxels: hex8 with incompatible bending modes, applied
//! element by element, solved by conjugate gradients with a geometric multigrid
//! V-cycle as preconditioner.

use super::material::{M6, S6};
use super::voxel::{number_nodes, NONE};
use super::Control;
use crate::mesh::V3;
use crate::Result;
use rayon::prelude::*;
use std::ops::{Add, AddAssign, Mul, Range, Sub};

pub trait Real: Copy + Default + Send + Sync + Add<Output = Self> + Sub<Output = Self> + Mul<Output = Self> + AddAssign {
    fn of(x: f64) -> Self;
    fn f(self) -> f64;
}
impl Real for f64 {
    fn of(x: f64) -> f64 {
        x
    }
    fn f(self) -> f64 {
        self
    }
}
impl Real for f32 {
    fn of(x: f64) -> f32 {
        x as f32
    }
    fn f(self) -> f64 {
        self as f64
    }
}

/// Element matrix stored by columns, and the map from node to bending-mode values.
pub struct Element {
    pub ke: Box<[f64; 576]>,
    modes: [[f64; 24]; 9],
}

/// Strain caused by displacement component `c` with gradient `g`.
fn strain_of(g: V3, c: usize) -> S6 {
    match c {
        0 => [g[0], 0.0, 0.0, g[1], 0.0, g[2]],
        1 => [0.0, g[1], 0.0, g[0], g[2], 0.0],
        _ => [0.0, 0.0, g[2], 0.0, g[1], g[0]],
    }
}
/// Gradient of shape function `a` at local point `x` in [-1, 1]^3.
fn shape_grad(a: usize, x: V3, h: V3) -> V3 {
    let s: V3 = std::array::from_fn(|k| if a >> k & 1 == 1 { 1.0 } else { -1.0 });
    let f: V3 = std::array::from_fn(|k| 0.5 * (1.0 + s[k] * x[k]));
    [s[0] * f[1] * f[2] / h[0], s[1] * f[0] * f[2] / h[1], s[2] * f[0] * f[1] / h[2]]
}
/// Gradient of bending mode `1 - x_k^2`.
fn mode_grad(k: usize, x: V3, h: V3) -> V3 {
    let mut g = [0.0; 3];
    g[k] = -4.0 * x[k] / h[k];
    g
}

impl Element {
    /// The nine quadratic modes are condensed out here, so bending is exact even
    /// with one element through the thickness and solving costs nothing extra.
    pub fn new(c: &M6, h: V3) -> Element {
        const N: usize = 33;
        let mut k = vec![[0.0; N]; N];
        let w = h[0] * h[1] * h[2] / 8.0;
        let q = 1.0 / 3f64.sqrt();
        for g in 0..8 {
            let x: V3 = std::array::from_fn(|i| if g >> i & 1 == 1 { q } else { -q });
            let b: Vec<S6> = (0..N)
                .map(|i| if i < 24 { strain_of(shape_grad(i / 3, x, h), i % 3) } else { strain_of(mode_grad((i - 24) / 3, x, h), i % 3) })
                .collect();
            let cb: Vec<S6> = b.iter().map(|b| super::material::mul6(c, b)).collect();
            for i in 0..N {
                for j in 0..N {
                    k[i][j] += w * (0..6).map(|m| b[i][m] * cb[j][m]).sum::<f64>();
                }
            }
        }
        // Eliminate the modes from the last row up; what remains is the Schur complement.
        for p in (24..N).rev() {
            let d = 1.0 / k[p][p];
            k[p].iter_mut().for_each(|v| *v *= d);
            let row = k[p];
            for i in 0..p {
                let f = k[i][p];
                (0..=p).for_each(|j| k[i][j] -= f * row[j]);
            }
        }
        // Back-substitute: mode p = -(row p) . (nodes, earlier modes).
        let mut modes = [[0.0; 24]; 9];
        for p in 0..9 {
            for j in 0..24 {
                modes[p][j] = -k[24 + p][j] - (0..p).map(|m| k[24 + p][24 + m] * modes[m][j]).sum::<f64>();
            }
        }
        let mut ke = Box::new([0.0; 576]);
        for j in 0..24 {
            for i in 0..24 {
                ke[j * 24 + i] = 0.5 * (k[i][j] + k[j][i]);
            }
        }
        Element { ke, modes }
    }

    /// Strain at the centre and its half-difference between opposite faces along x, y, z.
    pub fn strain(&self, u: &[f64; 24], h: V3) -> [S6; 4] {
        let at = |x: V3| -> S6 {
            let mut e = [0.0; 6];
            let mut add = |s: S6, v: f64| (0..6).for_each(|i| e[i] += s[i] * v);
            for i in 0..24 {
                add(strain_of(shape_grad(i / 3, x, h), i % 3), u[i]);
            }
            for (i, m) in self.modes.iter().enumerate() {
                let v: f64 = m.iter().zip(u).map(|(a, b)| a * b).sum();
                add(strain_of(mode_grad(i / 3, x, h), i % 3), v);
            }
            e
        };
        let mut out = [at([0.0; 3]), [0.0; 6], [0.0; 6], [0.0; 6]];
        for k in 0..3 {
            let mut x = [0.0; 3];
            x[k] = 1.0;
            let hi = at(x);
            x[k] = -1.0;
            let lo = at(x);
            out[k + 1] = std::array::from_fn(|i| 0.5 * (hi[i] - lo[i]));
        }
        out
    }
}

struct Shared<T>(*mut T);
// SAFETY: elements of one color share no nodes, so parallel writes never overlap.
unsafe impl<T: Send> Send for Shared<T> {}
unsafe impl<T: Send> Sync for Shared<T> {}

/// Matrix-free operator: `y = sum over elements of scale * ke * x`.
struct Op<T> {
    nodes: Vec<[u32; 8]>,
    mat: Vec<u32>,
    scale: Vec<T>,
    ke: Vec<[T; 576]>,
    colors: Vec<Range<usize>>,
    /// Nodes held at zero.
    fixed: Vec<bool>,
}

const SERIAL: usize = 600;

impl<T: Real> Op<T> {
    fn new(coord: &[[u32; 3]], nodes: &[[u32; 8]], mat: &[u32], scale: &[T], ke: Vec<[T; 576]>, fixed: Vec<bool>) -> Op<T> {
        let color = |e: usize| coord[e].iter().enumerate().map(|(k, c)| ((c & 1) as usize) << k).sum::<usize>();
        let mut order: Vec<usize> = (0..nodes.len()).collect();
        order.sort_by_key(|&e| color(e));
        let mut colors = vec![];
        let mut a = 0;
        for c in 0..8 {
            let b = a + order[a..].iter().take_while(|&&e| color(e) == c).count();
            colors.push(a..b);
            a = b;
        }
        Op {
            nodes: order.iter().map(|&e| nodes[e]).collect(),
            mat: order.iter().map(|&e| mat[e]).collect(),
            scale: order.iter().map(|&e| scale[e]).collect(),
            ke,
            colors,
            fixed,
        }
    }
    fn apply(&self, x: &[T], y: &mut [T]) {
        y.fill(T::default());
        let out = Shared(y.as_mut_ptr());
        let len = y.len();
        let run = |r: Range<usize>| {
            let out = &out;
            for e in r {
                let n = &self.nodes[e];
                let k = &self.ke[self.mat[e] as usize];
                let mut f = [T::default(); 24];
                for a in 0..8 {
                    let i = n[a] as usize * 3;
                    for c in 0..3 {
                        let v = x[i + c] * self.scale[e];
                        let col: &[T; 24] = k[(a * 3 + c) * 24..][..24].try_into().unwrap();
                        for m in 0..24 {
                            f[m] += col[m] * v;
                        }
                    }
                }
                for a in 0..8 {
                    let i = n[a] as usize * 3;
                    debug_assert!(i + 2 < len);
                    for c in 0..3 {
                        // SAFETY: in bounds, and no other element of this color has this node.
                        unsafe { *out.0.add(i + c) += f[a * 3 + c] };
                    }
                }
            }
        };
        if self.nodes.len() < SERIAL {
            run(0..self.nodes.len());
        } else {
            for c in &self.colors {
                let step = 128;
                (0..c.len().div_ceil(step)).into_par_iter().for_each(|i| run(c.start + i * step..(c.start + (i + 1) * step).min(c.end)));
            }
        }
        for (v, _) in self.fixed.iter().enumerate().filter(|x| *x.1) {
            y[v * 3..v * 3 + 3].fill(T::default());
        }
    }
    /// Inverted 3x3 diagonal blocks; zero where a node has no stiffness.
    fn block_diag(&self, nn: usize) -> Vec<[T; 9]> {
        let mut d = vec![[0.0f64; 9]; nn];
        for (e, n) in self.nodes.iter().enumerate() {
            let (k, s) = (&self.ke[self.mat[e] as usize], self.scale[e].f());
            for a in 0..8 {
                for c in 0..9 {
                    d[n[a] as usize][c] += s * k[(a * 3 + c / 3) * 24 + a * 3 + c % 3].f();
                }
            }
        }
        d.iter()
            .enumerate()
            .map(|(v, m)| if self.fixed.get(v) == Some(&true) { [T::default(); 9] } else { inv3(m).map(T::of) })
            .collect()
    }
}

fn inv3(m: &[f64; 9]) -> [f64; 9] {
    let tr = m[0] + m[4] + m[8];
    if !(tr > 1e-20) {
        return [0.0; 9];
    }
    let mut a = *m;
    for i in [0, 4, 8] {
        a[i] += tr * 1e-7;
    }
    let c = [
        a[4] * a[8] - a[5] * a[7], a[2] * a[7] - a[1] * a[8], a[1] * a[5] - a[2] * a[4],
        a[5] * a[6] - a[3] * a[8], a[0] * a[8] - a[2] * a[6], a[2] * a[3] - a[0] * a[5],
        a[3] * a[7] - a[4] * a[6], a[1] * a[6] - a[0] * a[7], a[0] * a[4] - a[1] * a[3],
    ];
    let det = a[0] * c[0] + a[1] * c[3] + a[2] * c[6];
    c.map(|x| x / det)
}

const CHUNK: usize = 3 * 2048;

fn zip<T: Real>(y: &mut [T], x: &[T], f: impl Fn(&mut T, T) + Sync) {
    if y.len() < CHUNK * 2 {
        y.iter_mut().zip(x).for_each(|(a, b)| f(a, *b));
    } else {
        y.par_chunks_mut(CHUNK).zip(x.par_chunks(CHUNK)).for_each(|(y, x)| y.iter_mut().zip(x).for_each(|(a, b)| f(a, *b)));
    }
}
fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.par_chunks(CHUNK).zip(b.par_chunks(CHUNK)).map(|(a, b)| a.iter().zip(b).map(|(x, y)| x * y).sum::<f64>()).sum()
}

/// Sparse node-to-node weights in row form.
struct Links {
    start: Vec<u32>,
    item: Vec<(u32, f32)>,
}
impl Links {
    fn new(rows: usize, mut t: Vec<(u32, u32, f32)>) -> Links {
        t.par_sort_unstable_by_key(|x| (x.0, x.1));
        let mut start = vec![0u32; rows + 1];
        t.iter().for_each(|x| start[x.0 as usize + 1] += 1);
        (0..rows).for_each(|i| start[i + 1] += start[i]);
        Links { start, item: t.into_iter().map(|x| (x.1, x.2)).collect() }
    }
    fn apply(&self, x: &[f32], y: &mut [f32], add: bool) {
        let row = |i: usize, y: &mut [f32]| {
            let mut s = [0f32; 3];
            for &(j, w) in &self.item[self.start[i] as usize..self.start[i + 1] as usize] {
                (0..3).for_each(|c| s[c] += w * x[j as usize * 3 + c]);
            }
            (0..3).for_each(|c| y[c] = if add { y[c] + s[c] } else { s[c] });
        };
        if y.len() < CHUNK {
            y.chunks_mut(3).enumerate().for_each(|(i, y)| row(i, y));
        } else {
            y.par_chunks_mut(3).with_min_len(512).enumerate().for_each(|(i, y)| row(i, y));
        }
    }
}

struct Level {
    op: Op<f32>,
    dinv: Vec<[f32; 9]>,
    /// Largest eigenvalue of the block-Jacobi preconditioned operator.
    top: f32,
    /// To this level from the next coarser one, and back.
    up: Option<(Links, Links)>,
}

struct Multigrid {
    levels: Vec<Level>,
    chol: Vec<f64>,
    n: usize,
}

const DEGREE: usize = 3;

impl Level {
    fn new(op: Op<f32>, nn: usize) -> Level {
        let dinv = op.block_diag(nn);
        let mut l = Level { op, dinv, top: 1.0, up: None };
        let mut x: Vec<f32> = (0..nn * 3).map(|i| ((i * 7919 + 13) % 101) as f32 / 50.0 - 1.0).collect();
        let mut y = vec![0f32; nn * 3];
        let mut lam = 1.0;
        for _ in 0..20 {
            l.op.apply(&x, &mut y);
            l.precondition(&y, &mut x, |a, b| *a = b);
            lam = x.par_iter().map(|v| (*v as f64).powi(2)).sum::<f64>().sqrt();
            let s = (1.0 / lam.max(1e-30)) as f32;
            x.par_iter_mut().with_min_len(4096).for_each(|v| *v *= s);
        }
        // Power iteration approaches from below, and an underestimate would make
        // the smoother amplify errors. Regular grids of cubes sit near 3.4.
        l.top = (lam as f32 * 1.15).max(3.6);
        l
    }
    fn precondition(&self, r: &[f32], out: &mut [f32], f: impl Fn(&mut f32, f32) + Sync) {
        let one = |(y, (r, d)): (&mut [f32], (&[f32], &[f32; 9]))| {
            for i in 0..3 {
                f(&mut y[i], d[i * 3] * r[0] + d[i * 3 + 1] * r[1] + d[i * 3 + 2] * r[2]);
            }
        };
        if out.len() < CHUNK {
            out.chunks_mut(3).zip(r.chunks(3).zip(&self.dinv)).for_each(one);
        } else {
            out.par_chunks_mut(3).with_min_len(1024).zip(r.par_chunks(3).zip(&self.dinv)).for_each(one);
        }
    }
    /// Chebyshev smoothing of the upper spectrum. `r` holds the residual on entry
    /// and is not updated by the final step.
    fn smooth(&self, x: &mut [f32], r: &mut [f32], t: &mut [f32]) {
        let (hi, lo) = (self.top, self.top / 12.0);
        let (theta, delta) = ((hi + lo) * 0.5, (hi - lo) * 0.5);
        let sigma = theta / delta;
        let mut rho = 1.0 / sigma;
        let mut d = vec![0f32; x.len()];
        self.precondition(r, &mut d, |a, b| *a = b / theta);
        for k in 0..DEGREE {
            zip(x, &d, |a, b| *a += b);
            if k + 1 == DEGREE {
                break;
            }
            self.op.apply(&d, t);
            zip(r, t, |a, b| *a = *a - b);
            let next = 1.0 / (2.0 * sigma - rho);
            let (p, q) = (next * rho, 2.0 * next / delta);
            self.precondition(r, &mut d, |a, b| *a = p * *a + q * b);
            rho = next;
        }
    }
}

impl Multigrid {
    fn new(n: [usize; 3], coord: &[[u32; 3]], nodes: &[[u32; 8]], node_coord: &[[u32; 3]], mat: &[u32], scale: &[f64], ke: &[Element], fixed: &[bool]) -> Multigrid {
        let scale: Vec<f32> = scale.iter().map(|&x| x as f32).collect();
        let ke32: Vec<[f32; 576]> = ke.par_iter().map(|k| std::array::from_fn(|i| k.ke[i] as f32)).collect();
        // Grid arrays of the current level, in the caller's element order.
        let (mut n, mut coord, mut nodes, mut node_coord) = (n, coord.to_vec(), nodes.to_vec(), node_coord.to_vec());
        let (mut mat, mut scale, mut ke, mut fixed) = (mat.to_vec(), scale, ke32, fixed.to_vec());
        let mut levels: Vec<Level> = vec![];
        loop {
            let nn = node_coord.len();
            let last = nn <= 260 || n.iter().all(|&k| k == 1);
            let coarse = (!last).then(|| coarsen(n, &coord, &nodes, &node_coord, &mat, &scale, &ke, &fixed));
            levels.push(Level::new(Op::new(&coord, &nodes, &mat, &scale, ke, fixed), nn));
            let Some(c) = coarse else {
                let (chol, n) = factor(&levels.last().unwrap().op, nn);
                return Multigrid { levels, chol, n };
            };
            levels.last_mut().unwrap().up = Some(c.links);
            mat = (0..c.coord.len() as u32).collect();
            scale = vec![1.0; c.coord.len()];
            fixed = vec![];
            (n, coord, nodes, node_coord, ke) = (c.n, c.coord, c.nodes, c.node_coord, c.ke);
        }
    }
    fn cycle(&self, l: usize, b: &[f32], x: &mut [f32]) {
        let lv = &self.levels[l];
        let Some((up, down)) = &lv.up else {
            let mut y: Vec<f64> = b.iter().map(|&v| v as f64).collect();
            solve_factored(&self.chol, self.n, &mut y);
            x.iter_mut().zip(y).for_each(|(a, b)| *a = b as f32);
            return;
        };
        let mut t = vec![0f32; b.len()];
        let mut r = b.to_vec();
        x.fill(0.0);
        lv.smooth(x, &mut r, &mut t);
        lv.op.apply(x, &mut t);
        r.copy_from_slice(b);
        zip(&mut r, &t, |a, b| *a = *a - b);
        let nc = (down.start.len() - 1) * 3;
        let (mut bc, mut xc) = (vec![0f32; nc], vec![0f32; nc]);
        down.apply(&r, &mut bc, false);
        self.cycle(l + 1, &bc, &mut xc);
        up.apply(&xc, x, true);
        lv.op.apply(x, &mut t);
        r.copy_from_slice(b);
        zip(&mut r, &t, |a, b| *a = *a - b);
        lv.smooth(x, &mut r, &mut t);
    }
}

struct Coarse {
    n: [usize; 3],
    coord: Vec<[u32; 3]>,
    nodes: Vec<[u32; 8]>,
    node_coord: Vec<[u32; 3]>,
    ke: Vec<[f32; 576]>,
    links: (Links, Links),
}

/// Merges cells 2x2x2 with Galerkin element matrices `P' K P`. Axes that are
/// already one cell wide stay as they are.
fn coarsen(n: [usize; 3], coord: &[[u32; 3]], nodes: &[[u32; 8]], node_coord: &[[u32; 3]], mat: &[u32], scale: &[f32], ke: &[[f32; 576]], fixed: &[bool]) -> Coarse {
    let by: [u32; 3] = n.map(|k| if k > 1 { 2 } else { 1 });
    let m: [usize; 3] = std::array::from_fn(|k| n[k].div_ceil(by[k] as usize));
    let mut id = vec![NONE; m[0] * m[1] * m[2]];
    let mut cc: Vec<[u32; 3]> = vec![];
    let mut kids: Vec<Vec<u32>> = vec![];
    for (e, c) in coord.iter().enumerate() {
        let p: [u32; 3] = std::array::from_fn(|k| c[k] / by[k]);
        let g = p[0] as usize + m[0] * (p[1] as usize + m[1] * p[2] as usize);
        if id[g] == NONE {
            id[g] = cc.len() as u32;
            cc.push(p);
            kids.push(vec![]);
        }
        kids[id[g] as usize].push(e as u32);
    }
    let (cn, cnc) = number_nodes(&cc, m);
    let is_fixed = |v: u32| fixed.get(v as usize) == Some(&true);
    let ke = kids
        .par_iter()
        .map(|kids| {
            let mut out = [0f64; 576];
            for &e in kids {
                let e = e as usize;
                // w[i][a]: weight of coarse node a at fine node i.
                let w: [[f64; 8]; 8] = std::array::from_fn(|i| {
                    std::array::from_fn(|a| {
                        if is_fixed(nodes[e][i]) {
                            return 0.0;
                        }
                        (0..3)
                            .map(|k| {
                                let t = ((coord[e][k] % by[k]) as usize + (i >> k & 1)) as f64 / by[k] as f64;
                                if a >> k & 1 == 1 { t } else { 1.0 - t }
                            })
                            .product()
                    })
                });
                let (k, s) = (&ke[mat[e] as usize], scale[e] as f64);
                let mut half = [0f64; 576]; // K P, by columns
                for b in 0..8 {
                    for j in 0..8 {
                        let q = w[j][b] * s;
                        if q != 0.0 {
                            for c in 0..3 {
                                for r in 0..24 {
                                    half[(b * 3 + c) * 24 + r] += q * k[(j * 3 + c) * 24 + r] as f64;
                                }
                            }
                        }
                    }
                }
                for col in 0..24 {
                    for a in 0..8 {
                        for i in 0..8 {
                            let q = w[i][a];
                            for c in 0..3 {
                                out[col * 24 + a * 3 + c] += q * half[col * 24 + i * 3 + c];
                            }
                        }
                    }
                }
            }
            out.map(|x| x as f32)
        })
        .collect();
    let mut node_id = std::collections::HashMap::with_capacity(cnc.len());
    cnc.iter().enumerate().for_each(|(i, c)| {
        node_id.insert(*c, i as u32);
    });
    let mut t = vec![];
    for (i, c) in node_coord.iter().enumerate() {
        if is_fixed(i as u32) {
            continue;
        }
        for a in 0..8u32 {
            let mut w = 1.0;
            let p: [u32; 3] = std::array::from_fn(|k| {
                let hi = a >> k & 1;
                let odd = c[k] % by[k];
                w *= if odd == 1 { 0.5 } else if hi == 1 { 0.0 } else { 1.0 };
                c[k] / by[k] + hi
            });
            if w > 0.0 {
                t.push((i as u32, node_id[&p], w));
            }
        }
    }
    let flip = t.iter().map(|x| (x.1, x.0, x.2)).collect();
    let links = (Links::new(node_coord.len(), t), Links::new(cnc.len(), flip));
    Coarse { n: m, coord: cc, nodes: cn, node_coord: cnc, ke, links }
}

/// Dense Cholesky of the coarsest operator. Directions without stiffness get a zero pivot.
fn factor(op: &Op<f32>, nn: usize) -> (Vec<f64>, usize) {
    let n = nn * 3;
    let mut a = vec![0f64; n * n];
    for (e, nd) in op.nodes.iter().enumerate() {
        let (k, s) = (&op.ke[op.mat[e] as usize], op.scale[e] as f64);
        for j in 0..24 {
            for i in 0..24 {
                let (r, c) = (nd[i / 3] as usize, nd[j / 3] as usize);
                if op.fixed.get(r) != Some(&true) && op.fixed.get(c) != Some(&true) {
                    a[(r * 3 + i % 3) * n + c * 3 + j % 3] += s * k[j * 24 + i] as f64;
                }
            }
        }
    }
    let scale = (0..n).map(|i| a[i * n + i]).fold(0.0, f64::max);
    for j in 0..n {
        let (top, rest) = a.split_at_mut((j + 1) * n);
        let row = &mut top[j * n..];
        let d = row[j] - row[..j].iter().map(|x| x * x).sum::<f64>();
        let inv = if d > scale * 1e-7 { 1.0 / d.sqrt() } else { 0.0 };
        row[j] = inv; // reciprocal pivot
        let row = &row[..j];
        let update = |r: &mut [f64]| r[j] = inv * (r[j] - r[..j].iter().zip(row).map(|(a, b)| a * b).sum::<f64>());
        if (n - j) * j < 20_000 { rest.chunks_mut(n).for_each(update) } else { rest.par_chunks_mut(n).with_min_len(16).for_each(update) }
    }
    (a, n)
}
fn solve_factored(a: &[f64], n: usize, y: &mut [f64]) {
    for i in 0..n {
        let s: f64 = a[i * n..i * n + i].iter().zip(&y[..i]).map(|(a, b)| a * b).sum();
        y[i] = (y[i] - s) * a[i * n + i];
    }
    for i in (0..n).rev() {
        y[i] *= a[i * n + i];
        let v = y[i];
        a[i * n..i * n + i].iter().zip(&mut y[..i]).for_each(|(a, b)| *b -= a * v);
    }
}

pub struct Problem<'a> {
    pub n: [usize; 3],
    pub coord: &'a [[u32; 3]],
    pub nodes: &'a [[u32; 8]],
    pub node_coord: &'a [[u32; 3]],
    pub fixed: &'a [bool],
    pub force: &'a [f64],
    /// Distinct element matrices, and which one each element uses with what factor.
    pub elements: &'a [Element],
    pub mat: &'a [u32],
    pub scale: &'a [f64],
}

pub struct Solved {
    pub u: Vec<f64>,
    pub iterations: usize,
    pub converged: bool,
}

pub const TOLERANCE: f64 = 1e-6;
const MAX_ITERATIONS: usize = 1500;

pub fn solve(p: &Problem, guess: Option<&[f64]>, ctl: &Control) -> Result<Solved> {
    System::new(p).solve(p.force, guess, TOLERANCE, ctl)
}

/// Assembled operator and preconditioner, reusable for several load vectors.
pub struct System {
    op: Op<f64>,
    mg: Multigrid,
}

impl System {
    pub fn new(p: &Problem) -> System {
        let ke: Vec<[f64; 576]> = p.elements.iter().map(|e| *e.ke).collect();
        System {
            op: Op::new(p.coord, p.nodes, p.mat, p.scale, ke, p.fixed.to_vec()),
            mg: Multigrid::new(p.n, p.coord, p.nodes, p.node_coord, p.mat, p.scale, p.elements, p.fixed),
        }
    }
    /// Internal forces of a displacement field; zero at fixed nodes.
    pub fn internal_force(&self, u: &[f64]) -> Vec<f64> {
        let mut f = vec![0.0; u.len()];
        self.op.apply(u, &mut f);
        f
    }

    /// Displacement under `force` with all fixed nodes at zero.
    pub fn solve(&mut self, force: &[f64], guess: Option<&[f64]>, tolerance: f64, ctl: &Control) -> Result<Solved> {
        ctl.check()?;
        let (op, mg) = (&self.op, &mut self.mg);
        let len = force.len();
        let mut r = force.to_vec();
        for (v, _) in op.fixed.iter().enumerate().filter(|x| *x.1) {
            r[v * 3..v * 3 + 3].fill(0.0);
        }
        let goal = dot(&r, &r).sqrt() * tolerance;
        let mut q = vec![0.0; len];
        let mut u = guess.filter(|g| g.len() == len).map_or_else(|| vec![0.0; len], <[f64]>::to_vec);
        if guess.is_some() {
            op.apply(&u, &mut q);
            zip(&mut r, &q, |a, b| *a -= b);
        }
        let first = dot(&r, &r).sqrt();
        let (mut z, mut d) = (vec![0.0; len], vec![0.0; len]);
        let (mut b32, mut x32) = (vec![0f32; len], vec![0f32; len]);
        let mut rz = 0.0;
        let mut widened = 0;
        let mut out = Solved { u: vec![], iterations: 0, converged: first <= goal };
        let mut best = first;
        while !out.converged && out.iterations < MAX_ITERATIONS {
            ctl.check()?;
            // The preconditioner works in f32, so scale the residual to order one.
            let s = 1.0 / best.max(1e-300);
            b32.par_iter_mut().with_min_len(4096).zip(&r).for_each(|(a, b)| *a = (b * s) as f32);
            mg.cycle(0, &b32, &mut x32);
            z.par_iter_mut().with_min_len(4096).zip(&x32).for_each(|(a, b)| *a = *b as f64 / s);
            let new = dot(&r, &z);
            if !(new > 0.0) && widened < 4 {
                // The smoother is not positive definite: its spectrum bound was too low.
                widened += 1;
                mg.levels.iter_mut().for_each(|l| l.top *= 1.3);
                rz = 0.0;
                continue;
            }
            let beta = if rz == 0.0 { 0.0 } else { new / rz };
            zip(&mut d, &z, |a, b| *a = b + beta * *a);
            rz = new;
            op.apply(&d, &mut q);
            let alpha = rz / dot(&d, &q);
            if !alpha.is_finite() {
                break;
            }
            zip(&mut u, &d, |a, b| *a += alpha * b);
            zip(&mut r, &q, |a, b| *a -= alpha * b);
            out.iterations += 1;
            best = dot(&r, &r).sqrt();
            out.converged = best <= goal;
            ctl.step((first / best.max(1e-300)).ln() / (first / goal).ln());
        }
        out.u = u;
        Ok(out)
    }
}
