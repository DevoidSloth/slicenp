//! Faces of a mesh, found by growing from a triangle, and which voxel faces lie on them.

use crate::mesh::{cross, dot, normalize, sub, Mesh, V3};
use std::collections::HashMap;

const NONE: u32 = u32::MAX;

/// Which triangles share edges. `app/src/three/regions.ts` highlights the same regions.
pub struct Faces {
    near: Vec<[u32; 3]>,
    pub normals: Vec<V3>,
    pub areas: Vec<f64>,
}

impl Faces {
    pub fn new(m: &Mesh) -> Faces {
        let mut ids: HashMap<[i64; 3], u32> = HashMap::new();
        let weld: Vec<u32> = m
            .v
            .iter()
            .map(|p| {
                let n = ids.len() as u32;
                *ids.entry(p.map(|x| (x * 1e3).round() as i64)).or_insert(n)
            })
            .collect();
        let mut out = Faces { near: vec![[NONE; 3]; m.t.len()], normals: vec![], areas: vec![] };
        let mut open: HashMap<(u32, u32), (usize, usize)> = HashMap::new();
        for (i, t) in m.t.iter().enumerate() {
            let [a, b, c] = m.tri(t);
            let n = cross(sub(b, a), sub(c, a));
            let l = dot(n, n).sqrt();
            out.areas.push(l / 2.0);
            out.normals.push(if l > 0.0 { normalize(n) } else { [0.0; 3] });
            for e in 0..3 {
                let (p, q) = (weld[t[e] as usize], weld[t[(e + 1) % 3] as usize]);
                let k = (p.min(q), p.max(q));
                match open.remove(&k) {
                    Some((j, f)) => {
                        out.near[i][e] = j as u32;
                        out.near[j][f] = i as u32;
                    }
                    None => {
                        open.insert(k, (i, e));
                    }
                }
            }
        }
        out
    }

    /// The flat face around a triangle, or with `curved` everything reachable without crossing a sharp edge.
    pub fn grow(&self, seed: usize, curved: bool) -> Vec<usize> {
        let mut seen = std::collections::HashSet::from([seed]);
        let mut out = vec![seed];
        let mut i = 0;
        while i < out.len() {
            for t in self.near[out[i]] {
                let t = t as usize;
                if t == NONE as usize || seen.contains(&t) {
                    continue;
                }
                let n = self.normals[t];
                if if curved { dot(self.normals[out[i]], n) > 0.86 } else { dot(self.normals[seed], n) > 0.9995 } {
                    seen.insert(t);
                    out.push(t);
                }
            }
            i += 1;
        }
        out
    }
}

/// Tells whether a voxel face lies on a set of triangles rather than on their neighbours.
pub struct Patch {
    tris: Vec<([V3; 3], V3, bool)>,
    cells: HashMap<[i32; 3], Vec<u32>>,
    size: f64,
    reach: f64,
}

impl Patch {
    /// `h` is the largest voxel edge.
    pub fn new(m: &Mesh, f: &Faces, set: &[usize], h: f64) -> Patch {
        let reach = 1.5 * h;
        let size = 2.0 * h;
        let mut inside = vec![false; m.t.len()];
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for &t in set {
            inside[t] = true;
            for p in m.tri(&m.t[t]) {
                for k in 0..3 {
                    lo[k] = lo[k].min(p[k] - 2.0 * reach);
                    hi[k] = hi[k].max(p[k] + 2.0 * reach);
                }
            }
        }
        let mut out = Patch { tris: vec![], cells: HashMap::new(), size, reach };
        for (i, t) in m.t.iter().enumerate() {
            let q = m.tri(t);
            let n = f.normals[i];
            let a: V3 = std::array::from_fn(|k| q.iter().fold(f64::INFINITY, |a, p| a.min(p[k])).max(lo[k] + reach) - reach);
            let b: V3 = std::array::from_fn(|k| q.iter().fold(f64::NEG_INFINITY, |a, p| a.max(p[k])).min(hi[k] - reach) + reach);
            if n == [0.0; 3] || (0..3).any(|k| a[k] > b[k]) {
                continue;
            }
            let id = out.tris.len() as u32;
            out.tris.push((q, n, inside[i]));
            let (a, b) = (out.key(a), out.key(b));
            for x in a[0]..=b[0] {
                for y in a[1]..=b[1] {
                    for z in a[2]..=b[2] {
                        let c = [x, y, z].map(|v| (v as f64 + 0.5) * size);
                        if dot(n, sub(c, q[0])).abs() <= reach + size * 0.87 {
                            out.cells.entry([x, y, z]).or_default().push(id);
                        }
                    }
                }
            }
        }
        out
    }
    fn key(&self, p: V3) -> [i32; 3] {
        p.map(|x| (x / self.size).floor() as i32)
    }
    /// `dir` is the outward direction of the voxel face. With `loose`, nearby triangles outside the set do not compete.
    pub fn holds(&self, p: V3, dir: V3, loose: bool) -> bool {
        let mut best = (f64::INFINITY, false);
        for &i in self.cells.get(&self.key(p)).into_iter().flatten() {
            let (q, n, inside) = &self.tris[i as usize];
            let along = dot(*n, dir);
            if along <= if loose { 0.0 } else { 0.25 } || (loose && !inside) {
                continue;
            }
            let d = distance(p, q);
            // Next to an edge two faces are equally close; the one facing the same way wins.
            let score = d + 0.2 * self.reach * (1.0 - along);
            if d <= self.reach && score < best.0 {
                best = (score, *inside);
            }
        }
        best.1
    }
}

fn distance(p: V3, [a, b, c]: &[V3; 3]) -> f64 {
    let (ab, ac) = (sub(*b, *a), sub(*c, *a));
    let n = cross(ab, ac);
    let nn = dot(n, n);
    let ap = sub(p, *a);
    let (v, w) = (dot(cross(ap, ac), n) / nn, dot(cross(ab, ap), n) / nn);
    if v >= 0.0 && w >= 0.0 && v + w <= 1.0 {
        return dot(ap, n).abs() / nn.sqrt();
    }
    let edge = |a: V3, b: V3| {
        let (d, q) = (sub(b, a), sub(p, a));
        let t = (dot(q, d) / dot(d, d).max(1e-30)).clamp(0.0, 1.0);
        let r = sub(q, d.map(|x| x * t));
        dot(r, r).sqrt()
    };
    edge(*a, *b).min(edge(*b, *c)).min(edge(*c, *a))
}
