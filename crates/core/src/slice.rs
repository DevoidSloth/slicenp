//! Cuts a mesh with planes and assembles closed regions.

use crate::geom::*;
use crate::mesh::Mesh;
use rayon::prelude::*;
use std::collections::HashMap;

#[derive(Clone, Debug, Default)]
pub struct Section {
    pub region: Region,
    /// Boundary segments that carry an explicit paint slot.
    pub paint: Vec<(u8, P2, P2)>,
    /// Loops that could not be closed (holes in the mesh).
    pub open: usize,
}

struct Seg {
    a: P2,
    b: P2,
    start: (u32, u32),
    end: (u32, u32),
    paint: u8,
}

/// Slices at each height of `zs` (ascending).
pub fn slice(mesh: &Mesh, zs: &[f64], close: f64) -> Vec<Section> {
    let mut buckets: Vec<Vec<u32>> = vec![vec![]; zs.len()];
    for (i, t) in mesh.t.iter().enumerate() {
        let z = t.map(|k| mesh.v[k as usize][2]);
        let lo = z[0].min(z[1]).min(z[2]);
        let hi = z[0].max(z[1]).max(z[2]);
        let s = zs.partition_point(|&h| h <= lo);
        let e = zs.partition_point(|&h| h <= hi);
        buckets[s..e].iter_mut().for_each(|b| b.push(i as u32));
    }
    buckets.par_iter().zip(zs).map(|(b, &h)| cut(mesh, b, h, close)).collect()
}

fn cut(mesh: &Mesh, tris: &[u32], h: f64, close: f64) -> Section {
    let mut segs = Vec::with_capacity(tris.len());
    for &ti in tris {
        let t = mesh.t[ti as usize];
        let (mut s, mut e) = (None, None);
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            // Interpolate from the lower index so shared edges give identical points.
            let (lo, hi) = (a.min(b), a.max(b));
            let (p, q) = (mesh.v[lo as usize], mesh.v[hi as usize]);
            let (za, zb) = (mesh.v[a as usize][2], mesh.v[b as usize][2]);
            if (za < h) == (zb < h) {
                continue;
            }
            let u = (h - p[2]) / (q[2] - p[2]);
            let pt = p2(p[0] + (q[0] - p[0]) * u, p[1] + (q[1] - p[1]) * u);
            if za >= h { s = Some(((lo, hi), pt)) } else { e = Some(((lo, hi), pt)) }
        }
        if let (Some(s), Some(e)) = (s, e) {
            segs.push(Seg { a: s.1, b: e.1, start: s.0, end: e.0, paint: mesh.paint.get(ti as usize).copied().unwrap_or(0) });
        }
    }
    let mut next: HashMap<(u32, u32), Vec<usize>> = HashMap::with_capacity(segs.len());
    segs.iter().enumerate().for_each(|(i, s)| next.entry(s.start).or_default().push(i));
    let mut used = vec![false; segs.len()];
    let mut loops: Region = vec![];
    let mut opened: Vec<Path> = vec![];
    let mut has_prev: HashMap<(u32, u32), i32> = HashMap::new();
    segs.iter().for_each(|s| *has_prev.entry(s.end).or_default() += 1);
    // Chains without a predecessor first, so open chains are traced end to end.
    let mut order: Vec<usize> = (0..segs.len()).collect();
    order.sort_by_key(|&i| has_prev.contains_key(&segs[i].start));
    for i in order {
        if used[i] {
            continue;
        }
        let first = segs[i].start;
        let mut cur = i;
        let mut p = vec![];
        let mut closed = false;
        loop {
            used[cur] = true;
            p.push(segs[cur].a);
            if segs[cur].end == first {
                closed = true;
                break;
            }
            match next.get(&segs[cur].end).and_then(|v| v.iter().copied().find(|&n| !used[n])) {
                Some(n) => cur = n,
                None => {
                    p.push(segs[cur].b);
                    break;
                }
            }
        }
        if closed { loops.push(p) } else { opened.push(p) }
    }
    let open = join_open(opened, &mut loops);
    let r = union_positive(&loops);
    let r = if close > 0.0 && !r.is_empty() { closing(&r, close) } else { r };
    Section { region: r, paint: segs.iter().filter(|s| s.paint > 0 && s.a.dist(s.b) > 1e-6).map(|s| (s.paint, s.a, s.b)).collect(), open }
}

/// Repairs broken meshes by joining chain ends that lie close together.
fn join_open(mut ch: Vec<Path>, loops: &mut Region) -> usize {
    let mut lost = 0;
    while let Some(mut c) = ch.pop() {
        loop {
            let end = *c.last().unwrap();
            let own = end.dist(c[0]);
            let best = ch.iter().enumerate().map(|(i, o)| (i, o[0].dist(end))).min_by(|a, b| a.1.total_cmp(&b.1));
            match best {
                Some((i, d)) if d < own && d < 2.0 => c.extend(ch.swap_remove(i)),
                _ => {
                    if own < 2.0 || own < path_len(&c, false) * 0.3 {
                        if c.len() > 2 {
                            loops.push(c);
                        }
                    } else {
                        lost += 1;
                    }
                    break;
                }
            }
        }
    }
    lost
}

/// Splits a section by painted boundary. Each color owns the area within
/// `depth` of its own segments and nearer to them than to other colors.
pub fn split_paint(sec: &Section, base: u8, depth: f64) -> Vec<(u8, Region)> {
    if sec.paint.is_empty() {
        return vec![(base, sec.region.clone())];
    }
    let mut slots: Vec<u8> = sec.paint.iter().map(|p| p.0).filter(|&s| s != base).collect();
    slots.sort();
    slots.dedup();
    let mut rest = sec.region.clone();
    let mut out = vec![];
    for s in slots {
        let lines: Vec<Path> = sec.paint.iter().filter(|p| p.0 == s).map(|p| vec![p.1, p.2]).collect();
        // Butt-ended strips stop the color bleeding sideways past its boundary.
        let strips: Region = lines
            .iter()
            .map(|l| {
                let n = (l[1] - l[0]).norm().perp() * depth;
                let o = (l[1] - l[0]).norm() * 0.01;
                let q = vec![l[0] - o - n, l[1] + o - n, l[1] + o + n, l[0] - o + n];
                if ring_area(&q) < 0.0 { q.into_iter().rev().collect() } else { q }
            })
            .collect();
        let own = opening(&intersect(&closing(&union_all(&strips), 0.1), &rest), 0.1);
        if area(&own) > 0.05 {
            rest = opening(&diff(&rest, &own), 0.05);
            out.push((s, own));
        }
    }
    if !rest.is_empty() {
        out.insert(0, (base, rest));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::shapes;
    #[test]
    fn bracket_sections_have_exact_area() {
        let m = shapes::l_bracket(40.0, 30.0, 10.0, 6.0);
        let s = slice(&m, &[3.0, 6.0, 20.0], 0.0);
        assert!((area(&s[0].region) - 400.0).abs() < 0.01);
        assert!((area(&s[2].region) - 60.0).abs() < 0.01);
        assert!(s.iter().all(|s| s.open == 0));
    }
    #[test]
    fn missing_triangle_is_repaired() {
        let mut m = shapes::cuboid(10.0, 10.0, 10.0).refine(1.0);
        let k = m.t.iter().position(|t| t.iter().all(|&i| m.v[i as usize][0] < 1e-9)).unwrap();
        m.t.remove(k);
        m.paint.remove(k);
        let s = slice(&m, &(1..100).map(|i| i as f64 * 0.1).collect::<Vec<_>>(), 0.0);
        assert!(s.iter().all(|s| (area(&s.region) - 100.0).abs() < 1.0));
    }
    #[test]
    fn painted_side_gets_its_own_strip() {
        let mut m = shapes::cuboid(10.0, 10.0, 10.0);
        for (i, t) in m.t.iter().enumerate() {
            if t.iter().all(|&k| m.v[k as usize][0] < 1e-9) {
                m.paint[i] = 2;
            }
        }
        let s = slice(&m, &[5.0], 0.0);
        let p = split_paint(&s[0], 1, 2.0);
        assert_eq!(p.len(), 2);
        assert!((area(&p[1].1) - 20.0).abs() < 0.3 && p[1].0 == 2);
    }
}
