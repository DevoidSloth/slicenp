//! Voxel model of a part: fill and shell fractions per cell, loads and fixtures.

use super::surface::{Faces, Patch};
use super::{LoadCase, Pick};
use crate::geom::{p2, BBox2};
use crate::mesh::{Mesh, V3};
use crate::{Error, Result};
use rayon::prelude::*;

pub const NONE: u32 = u32::MAX;
/// Emptier cells are dropped: they add conditioning trouble, not stiffness.
const MIN_FILL: f32 = 0.1;
/// Load patches with fewer voxel faces than this act like point forces.
const POINT_LOAD: usize = 16;
const MAX_FINE: f64 = 6e7;
const MAX_ELEMENTS: f64 = 1.5e6;

/// Shell thicknesses in mm: walls measured in the layer plane, top and bottom vertically.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shell {
    pub wall: f64,
    pub top: f64,
    pub bottom: f64,
}

impl Shell {
    pub const NONE: Shell = Shell { wall: 0.0, top: 0.0, bottom: 0.0 };
}

/// Solid intervals along z for every column of a grid `sub` times finer than the voxels.
pub struct Columns {
    pub n: [usize; 3],
    pub h: V3,
    pub o: V3,
    sub: usize,
    start: Vec<u32>,
    runs: Vec<(f32, f32)>,
}

/// Filled fraction of a voxel; the share of that fill made of solid shell; the share
/// that is wall loops; and the direction of the nearest outline as the mean of
/// (cos 2a, sin 2a), whose length falls towards 0 where directions mix.
pub type Cell = [f32; 5];

impl Columns {
    /// `target` elements unless `voxel` fixes the cell size. Cells are stretched
    /// slightly per axis so that the bounding box is filled exactly.
    pub fn new(mesh: &Mesh, voxel: Option<f64>, target: f64) -> Result<Columns> {
        let vol = mesh.volume();
        if mesh.t.is_empty() || !(vol > 1e-9) {
            return Err(Error::Mesh("The part has no enclosed volume, so its strength cannot be analyzed.".into()));
        }
        let (lo, hi) = mesh.bounds();
        let size = crate::mesh::sub(hi, lo);
        let mut h = match voxel {
            Some(v) if !(v.is_finite() && v > 0.0) => return Err(Error::Config("Voxel size must be positive.".into())),
            Some(v) if vol / v.powi(3) > MAX_ELEMENTS => {
                return Err(Error::Config(format!("Voxel size {v} mm is too fine for this part. Use at least {:.2} mm.", (vol / MAX_ELEMENTS).cbrt())))
            }
            Some(v) => v,
            None => (vol / target).cbrt(),
        };
        let count = |h: f64| size.map(|s| (s / h - 0.02).ceil().max(1.0));
        let mut sub = 3;
        loop {
            let c: f64 = count(h).iter().product::<f64>() * (sub * sub * sub) as f64;
            if c <= MAX_FINE {
                break;
            }
            if sub > 2 { sub = 2 } else { h *= 1.1 }
        }
        let n = count(h).map(|c| c as usize);
        let h: V3 = std::array::from_fn(|k| size[k] / n[k] as f64);
        let (nx, ny) = (n[0] * sub, n[1] * sub);
        let (sx, sy) = (h[0] / sub as f64, h[1] / sub as f64);
        // Rays are nudged off mesh edges, which often sit on round coordinates.
        let (ox, oy) = (lo[0] + sx * 0.500_137, lo[1] + sy * 0.500_271);
        let mut hits: Vec<(u32, f32, i8)> = vec![];
        for t in &mesh.t {
            let [a, b, c] = mesh.tri(t);
            let den = (b[1] - c[1]) * (a[0] - c[0]) + (c[0] - b[0]) * (a[1] - c[1]);
            if den.abs() < 1e-14 {
                continue;
            }
            let range = |k: usize, o: f64, s: f64, n: usize| {
                let (l, u) = (a[k].min(b[k]).min(c[k]), a[k].max(b[k]).max(c[k]));
                let i0 = ((l - o) / s).ceil().max(0.0) as usize;
                let i1 = ((u - o) / s).floor() + 1.0;
                i0..(i1.max(0.0) as usize).min(n)
            };
            for j in range(1, oy, sy, ny) {
                let y = oy + j as f64 * sy;
                for i in range(0, ox, sx, nx) {
                    let x = ox + i as f64 * sx;
                    let u = ((b[1] - c[1]) * (x - c[0]) + (c[0] - b[0]) * (y - c[1])) / den;
                    let v = ((c[1] - a[1]) * (x - c[0]) + (a[0] - c[0]) * (y - c[1])) / den;
                    let w = 1.0 - u - v;
                    if u >= 0.0 && v >= 0.0 && w >= 0.0 {
                        let z = u * a[2] + v * b[2] + w * c[2] - lo[2];
                        // `den` is the z component of the normal: up-facing leaves the solid.
                        hits.push(((j * nx + i) as u32, z as f32, if den > 0.0 { -1 } else { 1 }));
                    }
                }
            }
        }
        hits.par_sort_unstable_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then(b.2.cmp(&a.2)));
        let mut start = vec![0u32; nx * ny + 1];
        let mut runs = vec![];
        let (mut k, mut col) = (0, 0);
        while col < nx * ny {
            start[col] = runs.len() as u32;
            let (mut w, mut from) = (0i32, 0.0);
            while k < hits.len() && hits[k].0 as usize == col {
                let before = w;
                w += hits[k].2 as i32;
                if before <= 0 && w > 0 {
                    from = hits[k].1;
                } else if before > 0 && w <= 0 && hits[k].1 - from > 1e-4 {
                    runs.push((from, hits[k].1));
                }
                k += 1;
            }
            col += 1;
        }
        start[nx * ny] = runs.len() as u32;
        if runs.is_empty() {
            return Err(Error::Mesh("The part could not be voxelized. Check that the mesh is closed.".into()));
        }
        Ok(Columns { n, h, o: lo, sub, start, runs })
    }

    pub fn phases(&self, sh: &Shell) -> Vec<Cell> {
        let layered = *sh != Shell::NONE;
        let s = self.sub;
        let (nx, ny) = (self.n[0] * s, self.n[1] * s);
        let f: V3 = self.h.map(|h| h / s as f64);
        let layer = self.n[0] * self.n[1];
        let mut out = vec![[0f32; 5]; layer * self.n[2]];
        let pitch = (f[0] + f[1]) * 0.5;
        out.par_chunks_mut(layer).enumerate().for_each(|(kz, out)| {
            let mut cell = vec![(0f32, 0f32); nx * ny];
            let mut d2 = vec![0f64; (nx + 2) * (ny + 2)];
            for q in 0..s {
                let (z0, z1) = ((kz * s + q) as f64 * f[2], (kz * s + q + 1) as f64 * f[2]);
                let zc = 0.5 * (z0 + z1);
                d2.fill(0.0);
                let mut any = false;
                for c in 0..nx * ny {
                    let (mut fill, mut skin) = (0.0, 0.0);
                    for &(a, b) in &self.runs[self.start[c] as usize..self.start[c + 1] as usize] {
                        let (a, b) = (a as f64, b as f64);
                        let lap = |lo: f64, hi: f64| (hi.min(z1) - lo.max(z0)).max(0.0) / f[2];
                        fill += lap(a, b);
                        skin += if b - a <= sh.top + sh.bottom { lap(a, b) } else { lap(a, a + sh.bottom) + lap(b - sh.top, b) };
                        if a <= zc && zc < b {
                            d2[(c / nx + 1) * (nx + 2) + c % nx + 1] = f64::INFINITY;
                            any = true;
                        }
                    }
                    cell[c] = (fill as f32, skin as f32);
                }
                if any && layered {
                    distance2(&mut d2, nx + 2, ny + 2, f[0], f[1]);
                }
                for c in 0..nx * ny {
                    let (fill, skin) = cell[c];
                    if fill <= 0.0 {
                        continue;
                    }
                    // d: distance from the cell centre to the contour.
                    let d = d2[(c / nx + 1) * (nx + 2) + c % nx + 1].sqrt() - 0.5 * pitch;
                    let wall = if sh.wall > 0.0 { ((sh.wall - d) / pitch + 0.5).clamp(0.0, 1.0) as f32 } else { 0.0 };
                    let o = &mut out[(c / nx / s) * self.n[0] + c % nx / s];
                    o[0] += fill;
                    o[1] += fill - (fill - skin).max(0.0) * (1.0 - wall);
                    o[2] += fill * wall;
                    if layered {
                        let k = (c / nx + 1) * (nx + 2) + c % nx + 1;
                        let (gx, gy) = ((d2[k + 1].sqrt() - d2[k - 1].sqrt()) / f[0], (d2[k + nx + 2].sqrt() - d2[k - nx - 2].sqrt()) / f[1]);
                        let g = gx * gx + gy * gy;
                        // The outline runs at right angles to the way out, which flips the doubled angle.
                        if g > 1e-9 && g.is_finite() {
                            o[3] += fill * ((gy * gy - gx * gx) / g) as f32;
                            o[4] -= fill * (2.0 * gx * gy / g) as f32;
                        }
                    }
                }
            }
            for o in out {
                if o[0] > 0.0 {
                    let t = o[0];
                    o[1..].iter_mut().for_each(|x| *x /= t);
                    (o[1], o[2]) = (o[1].clamp(0.0, 1.0), o[2].clamp(0.0, 1.0));
                    o[0] = (o[0] / (s * s * s) as f32).min(1.0);
                }
            }
        });
        out
    }
}

/// Exact squared distance to the nearest zero cell (Felzenszwalb-Huttenlocher).
fn distance2(f: &mut [f64], nx: usize, ny: usize, sx: f64, sy: f64) {
    let m = nx.max(ny);
    let (mut line, mut v, mut z) = (vec![0.0; m], vec![0usize; m], vec![0.0; m + 1]);
    let mut pass = |f: &mut [f64], o: usize, step: usize, n: usize, s: f64| {
        let mut k = 0usize;
        let mut have = false;
        for q in 0..n {
            let fq = f[o + q * step];
            line[q] = fq;
            if fq.is_infinite() {
                continue;
            }
            if !have {
                have = true;
                (v[0], z[0], z[1]) = (q, f64::NEG_INFINITY, f64::INFINITY);
                continue;
            }
            loop {
                let p = v[k];
                let x = ((fq - line[p]) / (s * s) + (q * q) as f64 - (p * p) as f64) / (2.0 * (q - p) as f64);
                if x <= z[k] && k > 0 {
                    k -= 1;
                    continue;
                }
                k += 1;
                (v[k], z[k], z[k + 1]) = (q, x, f64::INFINITY);
                break;
            }
        }
        if !have {
            return;
        }
        k = 0;
        for q in 0..n {
            while z[k + 1] < q as f64 {
                k += 1;
            }
            let d = (q as f64 - v[k] as f64) * s;
            f[o + q * step] = d * d + line[v[k]];
        }
    };
    for j in 0..ny {
        pass(f, j * nx, 1, nx, sx);
    }
    for i in 0..nx {
        pass(f, i, nx, ny, sy);
    }
}

/// Active elements with boundary conditions. Local node `a` has offset bits x, y, z.
pub struct Voxels {
    pub cols: Columns,
    /// Grid index of each element.
    pub cell: Vec<u32>,
    pub coord: Vec<[u32; 3]>,
    pub fill: Vec<f32>,
    pub nodes: Vec<[u32; 8]>,
    pub node_coord: Vec<[u32; 3]>,
    pub fixed: Vec<bool>,
    /// Nodal forces of every load case, and the number the user gave each.
    pub force: Vec<Vec<f64>>,
    pub case: Vec<u32>,
    /// Connected areas of each voxel layer, and the one each element is in.
    pub islands: Vec<Island>,
    pub island: Vec<u32>,
    /// Elements touching a fixture or a near-point load, where stress is singular.
    pub near_bc: Vec<bool>,
    pub warnings: Vec<String>,
}

/// One connected area of a voxel layer.
#[derive(Clone, Debug)]
pub struct Island {
    pub layer: usize,
    pub bounds: BBox2,
}

const DIRS: [(usize, i32); 6] = [(0, 1), (0, -1), (1, 1), (1, -1), (2, 1), (2, -1)];

impl Voxels {
    pub fn new(mesh: &Mesh, case: &LoadCase, target: f64) -> Result<Voxels> {
        case.check()?;
        let cols = Columns::new(mesh, case.voxel, target)?;
        let n = cols.n;
        let fill = cols.phases(&Shell::NONE);
        let mut id: Vec<u32> = fill.iter().map(|f| if f[0] >= MIN_FILL { 0 } else { NONE }).collect();
        let xyz = |c: usize| [c % n[0], c / n[0] % n[1], c / (n[0] * n[1])];
        let step = [1, n[0], n[0] * n[1]];
        let next = |c: usize, (k, s): (usize, i32)| -> Option<usize> {
            let x = xyz(c)[k] as i32 + s;
            (x >= 0 && x < n[k] as i32).then(|| (c as isize + s as isize * step[k] as isize) as usize)
        };
        let mut warnings = vec![];

        // Exposed voxel faces, as (cell, direction index).
        let faces = |id: &[u32], keep: &dyn Fn(usize, usize) -> bool| -> Vec<(usize, usize)> {
            (0..id.len())
                .filter(|&c| id[c] != NONE)
                .flat_map(|c| (0..6).map(move |d| (c, d)))
                .filter(|&(c, d)| next(c, DIRS[d]).is_none_or(|m| id[m] == NONE) && keep(c, d))
                .collect()
        };
        let center = |c: usize, d: usize| -> V3 {
            let x = xyz(c);
            let (k, s) = DIRS[d];
            std::array::from_fn(|a| cols.o[a] + cols.h[a] * (x[a] as f64 + 0.5 + if a == k { 0.5 * s as f64 } else { 0.0 }))
        };
        for p in case.fixtures.iter().chain(case.loads.iter().map(|l| &l.pick)) {
            if let Pick::Surface { triangle, .. } = p {
                if *triangle as usize >= mesh.t.len() {
                    return Err(Error::Config(format!("The part has no triangle {triangle}. Pick the face again.")));
                }
            }
        }
        // Faces touched by each pick.
        let select = |id: &[u32], p: &Pick| -> Vec<(usize, usize)> {
            let grow = cols.h.iter().fold(0.0f64, |a, &b| a.max(b));
            // Small or flat picks can fall between face centres, so retry one voxel wider.
            let retry = |f: &dyn Fn(V3, f64) -> bool| {
                let r = faces(id, &|c, d| f(center(c, d), 1e-6));
                if r.is_empty() { faces(id, &|c, d| f(center(c, d), grow)) } else { r }
            };
            match p {
                Pick::Face(f) => {
                    let (k, s) = DIRS[f.index()];
                    let solid = |c: usize| id[c] != NONE && fill[c][0] >= 0.3;
                    let ends = (0..id.len()).filter(|&c| solid(c)).map(|c| xyz(c)[k]);
                    let Some(end) = (if s > 0 { ends.max() } else { ends.min() }) else { return vec![] };
                    faces(id, &|c, d| d == f.index() && xyz(c)[k] == end)
                }
                Pick::Box { min, max } => retry(&|p, g| (0..3).all(|k| p[k] >= min[k] - g && p[k] <= max[k] + g)),
                Pick::Surface { .. } => vec![],
                Pick::Sphere { center: o, radius } => retry(&|p, g| {
                    let d = crate::mesh::sub(p, *o);
                    crate::mesh::dot(d, d).sqrt() <= radius + g
                }),
            }
        };

        let mesh_faces = std::cell::OnceCell::new();
        let select = |id: &[u32], p: &Pick| -> Vec<(usize, usize)> {
            let Pick::Surface { triangle, curved } = *p else { return select(id, p) };
            let f = mesh_faces.get_or_init(|| Faces::new(mesh));
            let grow = cols.h.iter().fold(0.0f64, |a, &b| a.max(b));
            let patch = Patch::new(mesh, f, &f.grow(triangle as usize, curved), grow);
            let on = |loose: bool| faces(id, &|c, d| {
                let mut dir = [0.0; 3];
                dir[DIRS[d].0] = DIRS[d].1 as f64;
                patch.holds(center(c, d), dir, loose)
            });
            let r = on(false);
            if r.is_empty() { on(true) } else { r }
        };

        let mut held = vec![];
        for (i, p) in case.fixtures.iter().enumerate() {
            let f = select(&id, p);
            if f.is_empty() {
                return Err(Error::Config(format!("Fixture {} does not touch the part.", i + 1)));
            }
            held.extend(f);
        }
        // Keep only material connected to a fixture through cell faces.
        let mut stack: Vec<usize> = held.iter().map(|f| f.0).collect();
        let mut seen = vec![false; id.len()];
        stack.iter().for_each(|&c| seen[c] = true);
        while let Some(c) = stack.pop() {
            for d in DIRS {
                if let Some(m) = next(c, d) {
                    if id[m] != NONE && !seen[m] {
                        seen[m] = true;
                        stack.push(m);
                    }
                }
            }
        }
        let pushes: Vec<Vec<(usize, usize)>> = case.loads.iter().map(|l| select(&id, &l.pick)).collect();
        for (i, f) in pushes.iter().enumerate() {
            if f.is_empty() {
                return Err(Error::Config(format!("Load {} does not touch the part.", i + 1)));
            }
            if !f.iter().all(|x| seen[x.0]) {
                return Err(Error::Config(format!(
                    "Load {} acts on material that is not connected to a fixture, or the connection is thinner than the voxel size. Use a smaller voxel or check the picks.",
                    i + 1
                )));
            }
        }
        let vol = |keep: &dyn Fn(usize) -> bool| -> f64 { (0..id.len()).filter(|&c| keep(c)).map(|c| fill[c][0] as f64).sum() };
        let lost = 1.0 - vol(&|c| seen[c]) / vol(&|_| true).max(1e-12);
        if lost > 0.02 {
            warnings.push(format!("{:.0}% of the material is loose or thinner than a voxel and was left out.", lost * 100.0));
        }

        let mut out = Voxels {
            cell: vec![],
            coord: vec![],
            fill: vec![],
            nodes: vec![],
            node_coord: vec![],
            fixed: vec![],
            force: vec![],
            case: case.numbers(),
            islands: vec![],
            island: vec![],
            near_bc: vec![],
            warnings: vec![],
            cols: Columns { n, h: [0.0; 3], o: [0.0; 3], sub: 1, start: vec![], runs: vec![] },
        };
        for c in 0..id.len() {
            id[c] = NONE;
            if seen[c] {
                id[c] = out.cell.len() as u32;
                out.cell.push(c as u32);
                out.coord.push(xyz(c).map(|x| x as u32));
                out.fill.push(fill[c][0]);
            }
        }
        (out.nodes, out.node_coord) = number_nodes(&out.coord, n);
        let nn = out.node_coord.len();
        out.fixed = vec![false; nn];
        out.force = vec![vec![0.0; nn * 3]; out.case.len()];
        let mut touched = vec![false; nn];
        let corners = |c: usize, d: usize| {
            let (k, s) = DIRS[d];
            let e = out.nodes[id[c] as usize];
            (0..8).filter(move |a| (a >> k & 1 == 1) == (s > 0)).map(move |a| e[a] as usize)
        };
        for &(c, d) in &held {
            for v in corners(c, d) {
                out.fixed[v] = true;
                touched[v] = true;
            }
        }
        for (i, (l, faces)) in case.loads.iter().zip(&pushes).enumerate() {
            let area = |&(c, d): &(usize, usize)| {
                let k = DIRS[d].0;
                cols.h[(k + 1) % 3] * cols.h[(k + 2) % 3] * fill[c][0] as f64
            };
            let total: f64 = faces.iter().map(area).sum();
            let mut free = false;
            let force = &mut out.force[out.case.iter().position(|c| *c == l.case).unwrap_or(0)];
            for f in faces {
                let w = area(f) / total * 0.25;
                for v in corners(f.0, f.1) {
                    touched[v] |= faces.len() < POINT_LOAD;
                    free |= !out.fixed[v];
                    (0..3).for_each(|k| force[v * 3 + k] += l.force[k] * w);
                }
            }
            if !free {
                return Err(Error::Config(format!("Load {} acts only on fixed material.", i + 1)));
            }
        }
        out.near_bc = out.nodes.iter().map(|e| e.iter().any(|&v| touched[v as usize])).collect();
        let thin = thin_share(&id, &fill, n);
        if thin > 0.02 {
            let h = cols.h.iter().sum::<f64>() / 3.0;
            warnings.push(format!(
                "{:.0}% of the part is less than two voxels ({:.2} mm) thick. Results there are approximate; use a smaller voxel.",
                thin * 100.0,
                h * 2.0
            ));
        }
        out.warnings = warnings;
        out.cols = cols;
        out.find_islands(&id);
        Ok(out)
    }

    fn find_islands(&mut self, id: &[u32]) {
        let (n, h, o) = (self.cols.n, self.cols.h, self.cols.o);
        self.island = vec![NONE; self.cell.len()];
        for e in 0..self.cell.len() {
            if self.island[e] != NONE {
                continue;
            }
            let k = self.islands.len() as u32;
            let mut b = BBox2::EMPTY;
            let mut stack = vec![e];
            self.island[e] = k;
            while let Some(e) = stack.pop() {
                let c = self.cell[e] as usize;
                let (x, y) = (c % n[0], c / n[0] % n[1]);
                b.add(p2(o[0] + h[0] * x as f64, o[1] + h[1] * y as f64));
                b.add(p2(o[0] + h[0] * (x + 1) as f64, o[1] + h[1] * (y + 1) as f64));
                let near = [(x > 0).then(|| c - 1), (x + 1 < n[0]).then(|| c + 1), (y > 0).then(|| c - n[0]), (y + 1 < n[1]).then(|| c + n[0])];
                for m in near.into_iter().flatten().map(|c| id[c]).filter(|m| *m != NONE) {
                    if self.island[m as usize] == NONE {
                        self.island[m as usize] = k;
                        stack.push(m as usize);
                    }
                }
            }
            self.islands.push(Island { layer: self.coord[e][2] as usize, bounds: b });
        }
    }
    /// Height of the middle of a voxel layer.
    pub fn height(&self, layer: usize) -> f64 {
        self.cols.o[2] + self.cols.h[2] * (layer as f64 + 0.5)
    }

    pub fn center(&self, e: usize) -> V3 {
        std::array::from_fn(|k| self.cols.o[k] + self.cols.h[k] * (self.coord[e][k] as f64 + 0.5))
    }
    pub fn cell_volume(&self) -> f64 {
        self.cols.h.iter().product()
    }
}

/// Numbers the nodes used by a set of elements on an `n` grid.
pub fn number_nodes(coord: &[[u32; 3]], n: [usize; 3]) -> (Vec<[u32; 8]>, Vec<[u32; 3]>) {
    let (mx, my) = (n[0] + 1, n[1] + 1);
    let at = |e: &[u32; 3], a: usize| (e[0] as usize + (a & 1)) + mx * ((e[1] as usize + (a >> 1 & 1)) + my * (e[2] as usize + (a >> 2)));
    let mut id = vec![NONE; mx * my * (n[2] + 1)];
    for e in coord {
        (0..8).for_each(|a| id[at(e, a)] = 0);
    }
    let mut nc = vec![];
    for (k, i) in id.iter_mut().enumerate().filter(|x| *x.1 == 0) {
        *i = nc.len() as u32;
        nc.push([(k % mx) as u32, (k / mx % my) as u32, (k / (mx * my)) as u32]);
    }
    (coord.iter().map(|e| std::array::from_fn(|a| id[at(e, a)])).collect(), nc)
}

/// Volume share of cells that belong to a run shorter than two voxels along some axis.
fn thin_share(id: &[u32], fill: &[Cell], n: [usize; 3]) -> f64 {
    let step = [1, n[0], n[0] * n[1]];
    let (mut thin, mut all) = (0.0, 0.0);
    for c in (0..id.len()).filter(|&c| id[c] != NONE) {
        let x = [c % n[0], c / n[0] % n[1], c / step[2]];
        let short = (0..3).any(|k| {
            let get = |i: isize| if i < 0 || i >= n[k] as isize { 0.0 } else { fill[(c as isize + (i - x[k] as isize) * step[k] as isize) as usize][0] };
            let i = x[k] as isize;
            let (a, b) = (get(i - 1), get(i + 1));
            // Total thickness through this cell, if it ends within the neighbours.
            let sum = a + get(i) + b;
            let ends = (a < 0.99 || get(i - 2) == 0.0) && (b < 0.99 || get(i + 2) == 0.0);
            ends && sum < 1.95
        });
        all += fill[c][0] as f64;
        if short {
            thin += fill[c][0] as f64;
        }
    }
    thin / f64::max(all, 1e-12)
}
