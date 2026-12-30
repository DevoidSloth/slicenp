//! Splits a mesh along a plane and closes both halves.

use crate::geom::{contains, p2, ring_area, P2};
use crate::mesh::{cross, dot, normalize, Mesh, V3};
use crate::{Error, Result};
use std::collections::HashMap;

/// The parts below and above the plane, seen along its normal. The plane may move by up to
/// 0.1 mm where the model has details too fine to close.
pub fn cut(m: &Mesh, point: V3, normal: V3) -> Result<(Mesh, Mesh)> {
    let first = once(m, point, normal, 0.0)?;
    let good = |c: &(Mesh, Mesh)| c.0.info().watertight && c.1.info().watertight;
    if let Some(c) = first.filter(|c| good(c)) {
        return Ok(c);
    }
    if !m.info().watertight {
        return Err(Error::Mesh("The model has holes or overlapping faces. Repair it in a mesh editor, then load it again.".into()));
    }
    for o in [0.013, -0.013, 0.027, -0.027, 0.045, -0.045, 0.07, -0.07, 0.1, -0.1] {
        if let Some(c) = once(m, point, normal, o).ok().flatten().filter(|c| good(c)) {
            return Ok(c);
        }
    }
    Err(Error::Mesh("The cut surface could not be closed. Move the plane slightly.".into()))
}

/// None if the halves cannot be closed at this height.
fn once(m: &Mesh, point: V3, normal: V3, shift: f64) -> Result<Option<(Mesh, Mesh)>> {
    if dot(normal, normal).sqrt() < 1e-9 || point.iter().chain(&normal).any(|x| !x.is_finite()) {
        return Err(Error::Mesh("The cutting plane needs a direction.".into()));
    }
    let n = normalize(normal);
    let x = normalize(cross(if n[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] }, n));
    let y = cross(n, x);
    let mut h = dot(point, n) + shift;
    let (lo, hi) = m.v.iter().fold((f64::MAX, f64::MIN), |a, v| (a.0.min(dot(*v, n)), a.1.max(dot(*v, n))));
    if h <= lo + 1e-3 || h >= hi - 1e-3 {
        return Err(Error::Mesh("The plane does not pass through the object.".into()));
    }
    // Corners on the plane would leave slivers. Within an invisible distance, take the height
    // that stays furthest from all corners.
    let near: Vec<f64> = m.v.iter().map(|v| dot(*v, n) - h).filter(|d| d.abs() < 0.05).collect();
    let gap = |o: f64| near.iter().map(|d| (d - o).abs()).fold(0.01, f64::min);
    if gap(0.0) < 0.002 {
        let tries = (1..=40).flat_map(|k| [k as f64 * 5e-4, k as f64 * -5e-4]).filter(|o| h + o > lo && h + o < hi);
        h += tries.fold((gap(0.0), 0.0), |b, o| if gap(o) > b.0 + 1e-9 { (gap(o), o) } else { b }).1;
    }
    while m.v.iter().any(|v| dot(*v, n) == h) {
        h += 1e-7;
    }

    let mut out = [Mesh { v: m.v.clone(), ..Default::default() }, Mesh { v: m.v.clone(), ..Default::default() }];
    let mut on: HashMap<(u32, u32), u32> = HashMap::new();
    // From each cut point to the next, with the material on the left seen against the normal.
    let mut next: HashMap<u32, u32> = HashMap::new();
    let high = |i: u32| dot(m.v[i as usize], n) > h;
    let mut broken = false;
    for (t, &paint) in m.t.iter().zip(&m.paint) {
        let up = t.map(high);
        if up[0] == up[1] && up[1] == up[2] {
            let o = &mut out[up[0] as usize];
            o.t.push(*t);
            o.paint.push(paint);
            continue;
        }
        let mut poly: [Vec<u32>; 2] = Default::default();
        let (mut leave, mut enter) = (0, 0);
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            poly[high(a) as usize].push(a);
            if high(a) != high(b) {
                let key = (a.min(b), a.max(b));
                let id = *on.entry(key).or_insert_with(|| {
                    let (p, q) = (m.v[key.0 as usize], m.v[key.1 as usize]);
                    let (dp, dq) = (dot(p, n) - h, dot(q, n) - h);
                    let v: V3 = std::array::from_fn(|i| p[i] + (q[i] - p[i]) * dp / (dp - dq));
                    out.iter_mut().for_each(|o| o.v.push(v));
                    out[0].v.len() as u32 - 1
                });
                poly.iter_mut().for_each(|p| p.push(id));
                if high(b) { leave = id } else { enter = id }
            }
        }
        for (o, p) in out.iter_mut().zip(&poly) {
            for k in 1..p.len() - 1 {
                o.t.push([p[0], p[k], p[k + 1]]);
                o.paint.push(paint);
            }
        }
        broken |= next.insert(enter, leave).is_some();
    }

    let mut loops: Vec<Vec<u32>> = vec![];
    while let Some(&start) = next.keys().min() {
        let mut l = vec![];
        let mut at = start;
        while let Some(to) = next.remove(&at) {
            l.push(at);
            at = to;
        }
        broken |= at != start;
        loops.push(l);
    }
    if broken {
        return Ok(None);
    }
    let flat = |i: u32| -> P2 { let v = out[0].v[i as usize]; p2(dot(v, x), dot(v, y)) };
    let rings: Vec<Vec<P2>> = loops.iter().map(|l| l.iter().map(|&i| flat(i)).collect()).collect();
    let area: Vec<f64> = rings.iter().map(|r| ring_area(r)).collect();
    let mut cap: Vec<[u32; 3]> = vec![];
    let outer: Vec<usize> = (0..loops.len()).filter(|&k| area[k] > 0.0).collect();
    let mut holes: HashMap<usize, Vec<usize>> = HashMap::new();
    for k in (0..loops.len()).filter(|&k| area[k] <= 0.0) {
        let home = outer.iter().copied().filter(|&o| area[o] >= -area[k] && contains(&[rings[o].clone()], rings[k][0])).min_by(|&a, &b| area[a].total_cmp(&area[b]));
        // Rings without area close themselves below.
        if let Some(o) = home { holes.entry(o).or_default().push(k) }
    }
    for o in outer {
        let mut group = vec![o];
        group.extend(holes.remove(&o).unwrap_or_default());
        let ids: Vec<u32> = group.iter().flat_map(|&g| loops[g].iter().copied()).collect();
        let pts: Vec<[f64; 2]> = group.iter().flat_map(|&g| rings[g].iter().map(|p| [p.x, p.y])).collect();
        let starts: Vec<u32> = group.iter().scan(0, |s, &g| { let r = *s; *s += loops[g].len() as u32; Some(r) }).skip(1).collect();
        let mut t: Vec<u32> = vec![];
        earcut::Earcut::new().earcut_slice(&pts, &starts, &mut t);
        // One direction for the whole cap: rounding decides the sign of very thin triangles.
        let total: f64 = t.chunks_exact(3).map(|t| ring_area(&[t[0], t[1], t[2]].map(|i| p2(pts[i as usize][0], pts[i as usize][1])))).sum();
        for t in t.chunks_exact(3) {
            let t = if total < 0.0 { [t[0], t[2], t[1]] } else { [t[0], t[1], t[2]] };
            cap.push(t.map(|i| ids[i as usize]));
        }
    }
    // The triangulation skips points on straight lines. Flat fillers join them to the cap,
    // so both halves stay closed.
    let mut edges: HashMap<(u32, u32), i32> = HashMap::new();
    for t in &cap {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            if let Some(c) = edges.get_mut(&(b, a)).filter(|c| **c > 0) { *c -= 1 } else { *edges.entry((a, b)).or_default() += 1 }
        }
    }
    let place: HashMap<u32, (usize, usize)> = loops.iter().enumerate().flat_map(|(l, v)| v.iter().enumerate().map(move |(i, &p)| (p, (l, i)))).collect();
    let mut open: Vec<(u32, u32)> = edges.into_iter().filter(|e| e.1 > 0).map(|e| e.0).collect();
    open.sort();
    for (a, b) in open {
        let ((la, i), (lb, _)) = (place[&a], place[&b]);
        if la != lb {
            return Ok(None);
        }
        let l = &loops[la];
        let mut k = (i + 1) % l.len();
        while l[k] != b {
            let to = l[(k + 1) % l.len()];
            cap.push([a, l[k], to]);
            k = (k + 1) % l.len();
        }
    }
    for t in cap {
        out[0].t.push(t);
        out[1].t.push([t[0], t[2], t[1]]);
        out.iter_mut().for_each(|o| o.paint.push(0));
    }
    let [a, b] = out.map(compact);
    Ok(Some((a, b)))
}

/// Drops unused vertices.
fn compact(m: Mesh) -> Mesh {
    let mut new = vec![u32::MAX; m.v.len()];
    let mut v = vec![];
    let t = m.t.iter().map(|t| t.map(|i| {
        let n = &mut new[i as usize];
        if *n == u32::MAX {
            *n = v.len() as u32;
            v.push(m.v[i as usize]);
        }
        *n
    })).collect();
    Mesh { v, t, paint: m.paint }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::shapes;
    fn check(m: &Mesh, p: V3, n: V3) -> (Mesh, Mesh) {
        let (a, b) = cut(m, p, n).unwrap();
        for h in [&a, &b] {
            let i = h.info();
            assert!(i.watertight, "{i:?}");
            assert!(h.volume() > 0.0);
        }
        assert!((a.volume() + b.volume() - m.volume()).abs() < 1e-3 * m.volume(), "{} {} {}", a.volume(), b.volume(), m.volume());
        (a, b)
    }
    #[test]
    fn halves_are_closed_and_keep_the_volume() {
        let c = shapes::cuboid(20., 10., 8.);
        let (a, _) = check(&c, [0., 0., 2.], [0., 0., 1.]);
        assert!((a.volume() - 400.0).abs() < 0.01);
        check(&c, [10., 5., 4.], [1., 1., 1.]);
        let d = shapes::dome(30., 4., 5.);
        for z in [0.5, 4.0, 5.0, 7.3] {
            check(&d, [0., 0., z], [0., 0., 1.]);
        }
        let b = shapes::l_bracket(30., 25., 12., 5.);
        check(&b, [0., 0., 12.], [0., 0., 1.]);
        check(&b, [0., 6., 0.], [0., 1., 0.]);
        assert!(cut(&c, [0., 0., 9.], [0., 0., 1.]).is_err());
        assert!(cut(&c, [0., 0., 2.], [0., 0., 0.]).is_err());
    }
    #[test]
    fn rings_get_holes_and_paint_stays() {
        // A box with a square channel, from two nested boxes, the inner one inside out.
        let mut m = shapes::cuboid(20., 20., 10.);
        let mut i = shapes::cuboid(8., 8., 6.);
        let (lo, hi) = m.bounds();
        let (l2, h2) = i.bounds();
        i.map(|p| std::array::from_fn(|k| p[k] + (lo[k] + hi[k] - l2[k] - h2[k]) / 2.0));
        i.t.iter_mut().for_each(|t| t.swap(1, 2));
        m.append(&i);
        m.paint.iter_mut().for_each(|p| *p = 2);
        let (a, _) = check(&m, [0., 0., 5.], [0., 0., 1.]);
        assert!((a.volume() - (2000.0 - 192.0)).abs() < 0.01);
        assert!(a.paint.contains(&2) && a.paint.contains(&0));
    }
}
