//! 2D polygon primitives in millimetres. Booleans and offsets run on an integer
//! grid (0.1 um) through Clipper2; everything else in the crate stays in f64.

use clipper2_rust as c2;
use c2::{EndType, FillRule, JoinType, Path64, Paths64, Point64, PolyTree64};

const SCALE: f64 = 10_000.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct P2 {
    pub x: f64,
    pub y: f64,
}

pub const fn p2(x: f64, y: f64) -> P2 {
    P2 { x, y }
}

impl std::ops::Add for P2 {
    type Output = P2;
    fn add(self, o: P2) -> P2 {
        p2(self.x + o.x, self.y + o.y)
    }
}
impl std::ops::Sub for P2 {
    type Output = P2;
    fn sub(self, o: P2) -> P2 {
        p2(self.x - o.x, self.y - o.y)
    }
}
impl std::ops::Mul<f64> for P2 {
    type Output = P2;
    fn mul(self, k: f64) -> P2 {
        p2(self.x * k, self.y * k)
    }
}
impl P2 {
    pub fn dot(self, o: P2) -> f64 {
        self.x * o.x + self.y * o.y
    }
    pub fn cross(self, o: P2) -> f64 {
        self.x * o.y - self.y * o.x
    }
    pub fn len(self) -> f64 {
        self.x.hypot(self.y)
    }
    pub fn dist(self, o: P2) -> f64 {
        (self - o).len()
    }
    pub fn norm(self) -> P2 {
        let l = self.len();
        if l > 1e-12 { self * (1.0 / l) } else { p2(0.0, 0.0) }
    }
    pub fn perp(self) -> P2 {
        p2(-self.y, self.x)
    }
    pub fn rot(self, a: f64) -> P2 {
        let (s, c) = a.sin_cos();
        p2(self.x * c - self.y * s, self.x * s + self.y * c)
    }
    pub fn lerp(self, o: P2, t: f64) -> P2 {
        self + (o - self) * t
    }
}

/// Closed ring (last point not repeated) or open polyline, depending on context.
pub type Path = Vec<P2>;
/// A region: outer rings counter-clockwise, holes clockwise.
pub type Region = Vec<Path>;

#[derive(Clone, Copy, Debug)]
pub struct BBox2 {
    pub min: P2,
    pub max: P2,
}
impl BBox2 {
    pub const EMPTY: BBox2 = BBox2 {
        min: p2(f64::INFINITY, f64::INFINITY),
        max: p2(f64::NEG_INFINITY, f64::NEG_INFINITY),
    };
    pub fn add(&mut self, p: P2) {
        self.min = p2(self.min.x.min(p.x), self.min.y.min(p.y));
        self.max = p2(self.max.x.max(p.x), self.max.y.max(p.y));
    }
    pub fn of<'a>(paths: impl IntoIterator<Item = &'a Path>) -> BBox2 {
        let mut b = BBox2::EMPTY;
        paths.into_iter().flatten().for_each(|&p| b.add(p));
        b
    }
    pub fn is_empty(&self) -> bool {
        self.min.x > self.max.x
    }
    pub fn center(&self) -> P2 {
        (self.min + self.max) * 0.5
    }
    pub fn size(&self) -> P2 {
        self.max - self.min
    }
    pub fn grown(&self, d: f64) -> BBox2 {
        BBox2 { min: self.min - p2(d, d), max: self.max + p2(d, d) }
    }
    pub fn rect(&self) -> Path {
        vec![self.min, p2(self.max.x, self.min.y), self.max, p2(self.min.x, self.max.y)]
    }
}

fn to64(r: &[Path]) -> Paths64 {
    r.iter()
        .map(|p| {
            p.iter()
                .map(|q| Point64 { x: (q.x * SCALE).round() as i64, y: (q.y * SCALE).round() as i64 })
                .collect::<Path64>()
        })
        .collect()
}

fn from64(r: Paths64) -> Region {
    r.into_iter()
        .filter(|p| p.len() > 2)
        .map(|p| p.into_iter().map(|q| p2(q.x as f64 / SCALE, q.y as f64 / SCALE)).collect())
        .collect()
}

pub fn union(a: &[Path], b: &[Path]) -> Region {
    from64(c2::union_64(&to64(a), &to64(b), FillRule::NonZero))
}
pub fn union_all(a: &[Path]) -> Region {
    from64(c2::union_subjects_64(&to64(a), FillRule::NonZero))
}
/// Used on raw slice loops: positive winding tolerates overlapping shells.
pub fn union_positive(a: &[Path]) -> Region {
    from64(c2::union_subjects_64(&to64(a), FillRule::Positive))
}
pub fn intersect(a: &[Path], b: &[Path]) -> Region {
    if a.is_empty() || b.is_empty() {
        return vec![];
    }
    from64(c2::intersect_64(&to64(a), &to64(b), FillRule::NonZero))
}
pub fn diff(a: &[Path], b: &[Path]) -> Region {
    if a.is_empty() {
        return vec![];
    }
    if b.is_empty() {
        return a.to_vec();
    }
    from64(c2::difference_64(&to64(a), &to64(b), FillRule::NonZero))
}

/// Mitred offset, for walls: keeps sharp corners sharp.
pub fn offset(a: &[Path], d: f64) -> Region {
    if a.is_empty() || d == 0.0 {
        return a.to_vec();
    }
    from64(c2::inflate_paths_64(&to64(a), d * SCALE, JoinType::Miter, EndType::Polygon, 2.0, 0.0))
}
/// Rounded offset, for clearances and support growth.
pub fn offset_round(a: &[Path], d: f64) -> Region {
    if a.is_empty() || d == 0.0 {
        return a.to_vec();
    }
    from64(c2::inflate_paths_64(&to64(a), d * SCALE, JoinType::Round, EndType::Polygon, 2.0, 0.02 * SCALE))
}
/// Thickens open polylines into a region of half-width `d`.
pub fn stroke(a: &[Path], d: f64) -> Region {
    if a.is_empty() {
        return vec![];
    }
    from64(c2::inflate_paths_64(&to64(a), d * SCALE, JoinType::Round, EndType::Round, 2.0, 0.02 * SCALE))
}
/// Morphological opening: removes slivers narrower than `2 d`.
pub fn opening(a: &[Path], d: f64) -> Region {
    offset(&offset(a, -d), d)
}
/// Morphological closing: bridges gaps narrower than `2 d`.
pub fn closing(a: &[Path], d: f64) -> Region {
    offset(&offset(a, d), -d)
}

pub fn ring_area(p: &[P2]) -> f64 {
    let mut s = 0.0;
    for i in 0..p.len() {
        s += p[i].cross(p[(i + 1) % p.len()]);
    }
    s * 0.5
}
pub fn area(r: &[Path]) -> f64 {
    r.iter().map(|p| ring_area(p)).sum()
}
pub fn path_len(p: &[P2], closed: bool) -> f64 {
    let mut l: f64 = p.windows(2).map(|w| w[0].dist(w[1])).sum();
    if closed && p.len() > 1 {
        l += p[p.len() - 1].dist(p[0]);
    }
    l
}

/// Even-odd point containment, which matches non-zero for oriented regions.
pub fn contains(r: &[Path], q: P2) -> bool {
    let mut inside = false;
    for p in r {
        let mut j = p.len().wrapping_sub(1);
        for i in 0..p.len() {
            let (a, b) = (p[i], p[j]);
            if (a.y > q.y) != (b.y > q.y) && q.x < (b.x - a.x) * (q.y - a.y) / (b.y - a.y) + a.x {
                inside = !inside;
            }
            j = i;
        }
    }
    inside
}

/// Splits a region into connected islands, each one outer ring plus its holes.
pub fn islands(r: &[Path]) -> Vec<Region> {
    if r.is_empty() {
        return vec![];
    }
    let mut tree = PolyTree64::new();
    c2::boolean_op_tree_64(c2::ClipType::Union, FillRule::NonZero, &to64(r), &vec![], &mut tree);
    c2::poly_tree_to_faces64(&tree)
        .into_iter()
        .map(|f| {
            let mut v = vec![f.outer];
            v.extend(f.holes);
            from64(v)
        })
        .filter(|r| !r.is_empty())
        .collect()
}

/// Douglas-Peucker simplification with tolerance `eps`.
pub fn simplify(p: &[P2], eps: f64, closed: bool) -> Path {
    if p.len() < 4 {
        return p.to_vec();
    }
    if closed {
        // Anchor on the point farthest from p[0] so both halves are non-degenerate.
        let far = (1..p.len()).max_by(|&a, &b| p[a].dist(p[0]).total_cmp(&p[b].dist(p[0]))).unwrap();
        let mut a = simplify(&p[..=far], eps, false);
        let mut tail = p[far..].to_vec();
        tail.push(p[0]);
        let b = simplify(&tail, eps, false);
        a.pop();
        a.extend(&b[..b.len() - 1]);
        return if a.len() > 2 { a } else { p.to_vec() };
    }
    let mut keep = vec![false; p.len()];
    keep[0] = true;
    keep[p.len() - 1] = true;
    let mut stack = vec![(0, p.len() - 1)];
    while let Some((s, e)) = stack.pop() {
        let (mut best, mut idx) = (eps, 0);
        for i in s + 1..e {
            let d = seg_dist(p[i], p[s], p[e]);
            if d > best {
                best = d;
                idx = i;
            }
        }
        if idx > 0 {
            keep[idx] = true;
            stack.push((s, idx));
            stack.push((idx, e));
        }
    }
    p.iter().zip(keep).filter(|(_, k)| *k).map(|(q, _)| *q).collect()
}

pub fn closest_on_seg(p: P2, a: P2, b: P2) -> (P2, f64) {
    let d = b - a;
    let l2 = d.dot(d);
    let t = if l2 > 0.0 { ((p - a).dot(d) / l2).clamp(0.0, 1.0) } else { 0.0 };
    (a + d * t, t)
}
pub fn seg_dist(p: P2, a: P2, b: P2) -> f64 {
    closest_on_seg(p, a, b).0.dist(p)
}

/// Uniform bucket index over region edges, for clipping many polylines quickly.
pub struct EdgeIndex<'a> {
    region: &'a [Path],
    edges: Vec<(P2, P2)>,
    rows: Vec<Vec<u32>>,
    y0: f64,
    cell: f64,
}

impl<'a> EdgeIndex<'a> {
    pub fn new(region: &'a [Path]) -> Self {
        let b = BBox2::of(region);
        let edges: Vec<(P2, P2)> =
            region.iter().flat_map(|p| (0..p.len()).map(move |i| (p[i], p[(i + 1) % p.len()]))).collect();
        if b.is_empty() {
            return EdgeIndex { region, edges, rows: vec![], y0: 0.0, cell: 1.0 };
        }
        let n = ((edges.len() as f64).sqrt() as usize * 4).clamp(1, 2048);
        let cell = (b.size().y / n as f64).max(1e-6);
        let mut rows = vec![vec![]; n + 1];
        for (i, (a, c)) in edges.iter().enumerate() {
            let lo = ((a.y.min(c.y) - b.min.y) / cell) as usize;
            let hi = (((a.y.max(c.y) - b.min.y) / cell) as usize).min(n);
            (lo..=hi).for_each(|r| rows[r].push(i as u32));
        }
        EdgeIndex { region, edges, rows, y0: b.min.y, cell }
    }
    fn row_range(&self, lo: f64, hi: f64) -> std::ops::Range<usize> {
        if self.rows.is_empty() || hi < self.y0 {
            return 0..0;
        }
        let a = ((lo - self.y0) / self.cell).max(0.0) as usize;
        let b = ((hi - self.y0) / self.cell) as usize + 1;
        a.min(self.rows.len())..b.min(self.rows.len())
    }
    pub fn contains(&self, q: P2) -> bool {
        let r = self.row_range(q.y, q.y);
        if q.y < self.y0 {
            return false;
        }
        let mut inside = false;
        if let Some(row) = self.rows.get(r.start) {
            for &e in row {
                let (a, b) = self.edges[e as usize];
                if (a.y > q.y) != (b.y > q.y) && q.x < (b.x - a.x) * (q.y - a.y) / (b.y - a.y) + a.x {
                    inside = !inside;
                }
            }
        }
        inside
    }
    /// Sorted parameters where segment `a..b` crosses the region boundary.
    fn crossings(&self, a: P2, b: P2, out: &mut Vec<f64>) {
        out.clear();
        let d = b - a;
        for r in self.row_range(a.y.min(b.y), a.y.max(b.y)) {
            for &ei in &self.rows[r] {
                let (p, q) = self.edges[ei as usize];
                let e = q - p;
                let den = d.cross(e);
                if den.abs() < 1e-14 {
                    continue;
                }
                let t = (p - a).cross(e) / den;
                let u = (p - a).cross(d) / den;
                if (0.0..1.0).contains(&u) && t > 0.0 && t < 1.0 {
                    out.push(t);
                }
            }
        }
        out.sort_by(f64::total_cmp);
        out.dedup_by(|x, y| (*x - *y).abs() < 1e-12);
    }
    /// Distance from `a` to the first boundary crossing on the way to `b`.
    pub fn first_hit(&self, a: P2, b: P2) -> Option<f64> {
        let mut v = vec![];
        self.crossings(a, b, &mut v);
        v.first().map(|t| t * a.dist(b))
    }
    pub fn crosses(&self, a: P2, b: P2) -> bool {
        let mut v = vec![];
        self.crossings(a, b, &mut v);
        !v.is_empty()
    }
    /// Keeps the parts of each polyline inside the region.
    pub fn clip(&self, lines: &[Path]) -> Vec<Path> {
        let mut out = vec![];
        if self.region.is_empty() {
            return out;
        }
        let mut ts = vec![];
        for l in lines {
            let mut cur: Path = vec![];
            for w in l.windows(2) {
                let (a, b) = (w[0], w[1]);
                self.crossings(a, b, &mut ts);
                let mut prev = 0.0;
                for k in 0..=ts.len() {
                    let t = if k < ts.len() { ts[k] } else { 1.0 };
                    if self.contains(a.lerp(b, (prev + t) * 0.5)) {
                        if cur.is_empty() {
                            cur.push(a.lerp(b, prev));
                        }
                        cur.push(a.lerp(b, t));
                    } else if cur.len() > 1 {
                        out.push(std::mem::take(&mut cur));
                    } else {
                        cur.clear();
                    }
                    prev = t;
                }
            }
            if cur.len() > 1 {
                out.push(cur);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sq(s: f64) -> Region {
        vec![vec![p2(0., 0.), p2(s, 0.), p2(s, s), p2(0., s)]]
    }
    #[test]
    fn boolean_and_offset_areas() {
        let a = sq(10.0);
        let hole = offset(&a, -3.0);
        assert!((area(&hole) - 16.0).abs() < 1e-3);
        let ring = diff(&a, &hole);
        assert!((area(&ring) - 84.0).abs() < 1e-3);
        assert_eq!(islands(&ring).len(), 1);
        assert_eq!(islands(&ring)[0].len(), 2);
        assert!(!contains(&ring, p2(5., 5.)) && contains(&ring, p2(1., 1.)));
    }
    #[test]
    fn clip_line_through_ring() {
        let ring = diff(&sq(10.0), &offset(&sq(10.0), -3.0));
        let c = EdgeIndex::new(&ring).clip(&[vec![p2(-5., 5.), p2(15., 5.)]]);
        assert_eq!(c.len(), 2);
        assert!((c.iter().map(|p| path_len(p, false)).sum::<f64>() - 6.0).abs() < 1e-6);
    }
}
