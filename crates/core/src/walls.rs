//! Wall loops and variable-width centre lines for gaps and thin features.

use crate::geom::*;
use crate::geom::EdgeIndex;
use boostvoronoi::prelude::Builder;
use std::collections::HashMap;

/// Distance between adjacent beads of width `w` at height `h`.
pub fn spacing(w: f64, h: f64) -> f64 {
    (w - h * (1.0 - std::f64::consts::FRAC_PI_4)).max(w * 0.5)
}

pub struct Loop {
    pub pts: Path,
    /// 0 = outermost.
    pub depth: usize,
    pub hole: bool,
    /// Extra bead width per vertex where neighbouring loops leave a sliver.
    pub extra: Option<Vec<f64>>,
}
/// Open line with a width at every vertex.
pub struct VarLine {
    pub pts: Path,
    pub w: Vec<f64>,
}
pub struct Walls {
    pub loops: Vec<Loop>,
    pub gaps: Vec<VarLine>,
    /// Area left for infill, measured to the inner edge of the innermost wall.
    pub inner: Region,
}

pub struct WallSpec {
    pub count: usize,
    pub outer_w: f64,
    pub inner_w: f64,
    pub h: f64,
    pub gaps: bool,
    pub min_w: f64,
}

pub fn walls(region: &[Path], s: &WallSpec) -> Walls {
    let mut out = Walls { loops: vec![], gaps: vec![], inner: region.to_vec() };
    if s.count == 0 {
        return out;
    }
    let (so, si) = (spacing(s.outer_w, s.h), spacing(s.inner_w, s.h));
    let mut gaps: Region = vec![];
    let mut edge = region.to_vec();
    for d in 0..s.count {
        let (w, sp) = if d == 0 { (s.outer_w, so) } else { (s.inner_w, si) };
        // Opening by almost half a bead drops places where the loop would overlap itself.
        let half = if d == 0 { w * 0.5 } else { sp * 0.5 };
        let core = offset(&edge, -(half + sp * 0.49));
        let center = offset(&core, sp * 0.49);
        if s.gaps {
            let covered = offset(&core, sp * 0.49 + half);
            gaps.extend(diff(&edge, &covered));
        }
        if center.is_empty() {
            edge.clear();
            break;
        }
        out.loops.extend(center.iter().map(|p| widen(p, d, &center, sp, s.min_w)));
        edge = offset(&center, -sp * 0.5);
    }
    if s.gaps && !gaps.is_empty() {
        let g = opening(&union_all(&gaps), s.min_w * 0.45);
        out.gaps = centerlines(&g, s.min_w, s.outer_w * 2.2);
    }
    out.inner = edge;
    out
}

/// Gaps too thin for their own line are absorbed by the beads on either side.
/// Beads grow inwards only, so outer dimensions do not change.
fn widen(ring: &Path, depth: usize, centers: &[Path], sp: f64, min_w: f64) -> Loop {
    let hole = ring_area(ring) < 0.0;
    let plain = || Loop { pts: ring.clone(), depth, hole, extra: None };
    let idx = EdgeIndex::new(centers);
    let reach = sp + min_w * 1.1;
    // Rings keep material on their left, so the inward normal is `perp`.
    let gap = |p: P2, n: P2| idx.first_hit(p + n * 0.02, p + n * reach).map_or(0.0, |d| (d + 0.02 - sp).max(0.0));
    let n = ring.len();
    let any = (0..n).any(|i| {
        let (a, b) = (ring[i], ring[(i + 1) % n]);
        gap(a.lerp(b, 0.5), (b - a).norm().perp()) > 0.02
    });
    if !any {
        return plain();
    }
    let (mut pts, mut ex) = (vec![], vec![]);
    for i in 0..n {
        let (a, b) = (ring[i], ring[(i + 1) % n]);
        let nn = (b - a).norm().perp();
        let k = (a.dist(b) / 1.0).ceil().clamp(1.0, 5000.0) as usize;
        for j in 0..k {
            // Sample segment interiors; exact corners see their neighbours edge-on.
            let q = a.lerp(b, (j as f64 + 0.5) / k as f64);
            let g = gap(q, nn) * 0.5;
            pts.push(q + nn * (g * 0.5));
            ex.push(g);
            if j == k - 1 {
                pts.push(b);
                ex.push(0.0);
            }
        }
    }
    Loop { pts, depth, hole, extra: Some(ex) }
}

/// Medial axis of narrow areas via the segment Voronoi diagram.
pub fn centerlines(region: &[Path], min_w: f64, max_w: f64) -> Vec<VarLine> {
    islands(region).iter().flat_map(|r| medial(r, min_w, max_w).unwrap_or_default()).collect()
}

fn medial(region: &[Path], min_w: f64, max_w: f64) -> Option<Vec<VarLine>> {
    const K: f64 = 1000.0;
    let segments = |tol: f64| {
        let mut segs: Vec<[i32; 4]> = vec![];
        for p in region {
            let q: Vec<[i32; 2]> = simplify(p, tol, true).iter().map(|v| [(v.x * K).round() as i32, (v.y * K).round() as i32]).collect();
            for i in 0..q.len() {
                let (a, b) = (q[i], q[(i + 1) % q.len()]);
                if a != b {
                    segs.push([a[0], a[1], b[0], b[1]]);
                }
            }
        }
        segs
    };
    // Rounding can make neighbouring edges cross, which the diagram builder answers with a
    // panic or an error. Coarser outlines resolve that; without a diagram the gap stays unfilled.
    let (segs, d) = [0.01, 0.025, 0.05].into_iter().find_map(|tol| {
        let segs = segments(tol);
        if segs.len() < 3 {
            return None;
        }
        let d = std::panic::catch_unwind(|| Builder::<i32>::default().with_segments(segs.iter()).ok()?.build().ok()).ok()??;
        Some((segs, d))
    })?;
    let idx = EdgeIndex::new(region);
    let seg = |i: usize| {
        let s = segs[i];
        (p2(s[0] as f64 / K, s[1] as f64 / K), p2(s[2] as f64 / K, s[3] as f64 / K))
    };
    // Undirected medial edges with a clearance radius at each end.
    let mut nodes: Vec<(P2, f64)> = vec![];
    let mut ids: HashMap<(i64, i64), usize> = HashMap::new();
    let mut adj: Vec<Vec<usize>> = vec![];
    for e in d.edges() {
        let Ok(tw) = e.twin() else { continue };
        if !e.is_primary() || e.id().usize() > tw.usize() {
            continue;
        }
        let (Some(a), Ok(Some(b))) = (e.vertex0(), d.edge_get_vertex1(e.id())) else { continue };
        let (Ok(va), Ok(vb)) = (d.vertex(a), d.vertex(b)) else { continue };
        let (pa, pb) = (p2(va.x() / K, va.y() / K), p2(vb.x() / K, vb.y() / K));
        if !idx.contains(pa.lerp(pb, 0.5)) {
            continue;
        }
        let Ok(cell) = e.cell().and_then(|c| d.cell(c)) else { continue };
        let (s0, s1) = seg(cell.source_index().usize());
        let (ra, rb) = (seg_dist(pa, s0, s1), seg_dist(pb, s0, s1));
        let l = pa.dist(pb);
        // Steep radius change means the edge runs into a corner, not along the gap.
        if l < 1e-6 || (ra - rb).abs() > 0.62 * l || 2.0 * ra.max(rb) < min_w * 0.8 || 2.0 * ra.min(rb) > max_w {
            continue;
        }
        let mut id = |p: P2, r: f64| {
            *ids.entry(((p.x * 1e4).round() as i64, (p.y * 1e4).round() as i64)).or_insert_with(|| {
                nodes.push((p, r));
                adj.push(vec![]);
                nodes.len() - 1
            })
        };
        let (ia, ib) = (id(pa, ra), id(pb, rb));
        if ia != ib {
            adj[ia].push(ib);
            adj[ib].push(ia);
        }
    }
    let mut used: HashMap<(usize, usize), ()> = HashMap::new();
    let mut out = vec![];
    let key = |a: usize, b: usize| (a.min(b), a.max(b));
    let mut starts: Vec<usize> = (0..nodes.len()).filter(|&i| adj[i].len() != 2).collect();
    starts.extend((0..nodes.len()).filter(|&i| adj[i].len() == 2));
    for s in starts {
        for &n in &adj[s] {
            if used.contains_key(&key(s, n)) {
                continue;
            }
            let (mut prev, mut cur) = (s, n);
            let mut c = vec![s, n];
            used.insert(key(s, n), ());
            while adj[cur].len() == 2 {
                let nx = if adj[cur][0] == prev { adj[cur][1] } else { adj[cur][0] };
                if used.contains_key(&key(cur, nx)) {
                    break;
                }
                used.insert(key(cur, nx), ());
                c.push(nx);
                prev = cur;
                cur = nx;
            }
            let pts: Path = c.iter().map(|&i| nodes[i].0).collect();
            let w: Vec<f64> = c.iter().map(|&i| (2.0 * nodes[i].1).clamp(min_w, max_w)).collect();
            if path_len(&pts, false) > min_w {
                out.push(VarLine { pts, w });
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rect(w: f64, h: f64) -> Region {
        vec![vec![p2(0., 0.), p2(w, 0.), p2(w, h), p2(0., h)]]
    }
    fn spec(n: usize) -> WallSpec {
        WallSpec { count: n, outer_w: 0.42, inner_w: 0.45, h: 0.2, gaps: true, min_w: 0.15 }
    }
    #[test]
    fn square_gets_nested_loops_and_inner_area() {
        let w = walls(&rect(20., 20.), &spec(3));
        assert_eq!(w.loops.len(), 3);
        assert!((path_len(&w.loops[0].pts, true) - 4.0 * 19.58).abs() < 0.01);
        assert!(area(&w.inner) > 300.0 && area(&w.inner) < 320.0);
        assert!(w.gaps.is_empty());
    }
    #[test]
    fn thin_wall_becomes_one_variable_line() {
        let w = walls(&rect(20., 0.6), &spec(3));
        assert!(w.loops.is_empty());
        let l: f64 = w.gaps.iter().map(|g| path_len(&g.pts, false)).sum();
        assert!((l - 19.4).abs() < 1.0, "{l}");
        assert!(w.gaps.iter().flat_map(|g| &g.w).all(|&x| x <= 0.61));
    }
    #[test]
    fn material_volume_matches_area_for_awkward_widths() {
        // Total bead area should track the polygon area across wall thicknesses.
        for t in [0.9, 1.1, 1.3, 1.6, 2.0, 2.3] {
            let s = spec(4);
            let w = walls(&rect(40., t), &s);
            let mut a = 0.0;
            for l in &w.loops {
                let sp = spacing(if l.depth == 0 { s.outer_w } else { s.inner_w }, s.h);
                a += path_len(&l.pts, true) * sp;
                if let Some(e) = &l.extra {
                    a += (0..e.len()).map(|i| l.pts[i].dist(l.pts[(i + 1) % e.len()]) * (e[i] + e[(i + 1) % e.len()]) * 0.5).sum::<f64>();
                }
            }
            for g in &w.gaps {
                a += g.pts.windows(2).zip(g.w.windows(2)).map(|(p, w)| p[0].dist(p[1]) * (w[0] + w[1]) * 0.5).sum::<f64>();
            }
            a += area(&w.inner);
            let r = a / (40.0 * t);
            assert!(r > 0.86 && r < 1.08, "thickness {t}: fill ratio {r}");
        }
    }
}
