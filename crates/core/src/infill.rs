//! Infill patterns.
//!
//! Every pattern is generated in field coordinates (x, y, zeta). On curved
//! layers the structure therefore bends with the layers, and each line keeps the
//! same support from the line below it as in a planar print.

use crate::geom::*;
use std::f64::consts::{PI, TAU};
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug)]
pub struct Ctx {
    pub z: f64,
    pub index: usize,
    /// Layer thickness.
    pub h: f64,
    /// Bead spacing.
    pub s: f64,
    /// 0..1
    pub density: f64,
    pub angle: f64,
    /// Join neighbouring line ends when closer than this many bead spacings.
    pub anchor: f64,
}

/// Parallel lines `d . n = off + k * gap` covering `b`.
fn family(b: &BBox2, dir: f64, gap: f64, off: f64) -> Vec<(i64, Path)> {
    let d = p2(1.0, 0.0).rot(dir);
    let n = d.perp();
    let c = b.center();
    let r = b.size().len() * 0.5 + gap;
    let k0 = ((c.dot(n) - r - off) / gap).ceil() as i64;
    let k1 = ((c.dot(n) + r - off) / gap).floor() as i64;
    let t = c.dot(d);
    (k0..=k1)
        .map(|k| {
            let o = n * (off + k as f64 * gap);
            (k, vec![o + d * (t - r), o + d * (t + r)])
        })
        .collect()
}

/// Joins consecutive parallel lines into zigzags where ends are close and the
/// connection stays inside the region.
pub fn zigzag(lines: Vec<Vec<Path>>, max: f64, idx: &EdgeIndex) -> Vec<Path> {
    let mut done = vec![];
    let mut open: Vec<Path> = vec![];
    for row in lines {
        let mut next = vec![];
        for seg in row {
            let hit = open
                .iter()
                .enumerate()
                .filter_map(|(i, c)| {
                    let e = *c.last().unwrap();
                    let (d0, d1) = (e.dist(seg[0]), e.dist(seg[seg.len() - 1]));
                    let (d, rev) = if d0 <= d1 { (d0, false) } else { (d1, true) };
                    let to = if rev { seg[seg.len() - 1] } else { seg[0] };
                    // Pull both ends in slightly: they lie exactly on the boundary.
                    let (a, b) = (e.lerp(to, 0.02), to.lerp(e, 0.02));
                    (d <= max && !crosses_deep(idx, a, b)).then_some((i, d, rev))
                })
                .min_by(|a, b| a.1.total_cmp(&b.1));
            match hit {
                Some((i, _, rev)) => {
                    let mut c = open.swap_remove(i);
                    if rev { c.extend(seg.into_iter().rev()) } else { c.extend(seg) }
                    next.push(c);
                }
                None => next.push(seg),
            }
        }
        done.append(&mut open);
        open = next;
    }
    done.append(&mut open);
    done
}
/// True when a connection leaves the region by more than a sliver.
fn crosses_deep(idx: &EdgeIndex, a: P2, b: P2) -> bool {
    [0.25, 0.5, 0.75].iter().any(|&t| {
        let p = a.lerp(b, t);
        !idx.contains(p) && [(0.15, 0.0), (-0.15, 0.0), (0.0, 0.15), (0.0, -0.15)].iter().all(|&(x, y)| !idx.contains(p + p2(x, y)))
    })
}

fn straight(b: &BBox2, idx: &EdgeIndex, dir: f64, gap: f64, off: f64, join: f64) -> Vec<Path> {
    let d = p2(1.0, 0.0).rot(dir);
    let rows = family(b, dir, gap, off)
        .into_iter()
        .map(|(_, l)| {
            let mut v = idx.clip(&[l]);
            v.sort_by(|a, b| a[0].dot(d).total_cmp(&b[0].dot(d)));
            v
        })
        .collect::<Vec<_>>();
    if join > 0.0 { zigzag(rows, join, idx) } else { rows.into_iter().flatten().collect() }
}

/// Zero contour of `f`, traced as polylines on a grid.
pub fn contour(b: &BBox2, cell: f64, f: impl Fn(P2) -> f64) -> Vec<Path> {
    use std::collections::HashMap;
    let nx = (b.size().x / cell).ceil() as usize + 1;
    let ny = (b.size().y / cell).ceil() as usize + 1;
    let pos = |i: usize, j: usize| b.min + p2(i as f64 * cell, j as f64 * cell);
    let v: Vec<f64> = (0..nx * ny).map(|k| f(pos(k % nx, k / nx)) + 1e-9).collect();
    // Edge id: 2 * node + (0 = +x edge, 1 = +y edge)
    let mut link: HashMap<usize, Vec<usize>> = HashMap::new();
    let cross = |a: usize, c: usize| (v[a] > 0.0) != (v[c] > 0.0);
    for j in 0..ny - 1 {
        for i in 0..nx - 1 {
            let n = j * nx + i;
            let (sw, se, nw, ne) = (n, n + 1, n + nx, n + nx + 1);
            let e = [(sw, se, 2 * sw), (se, ne, 2 * se + 1), (nw, ne, 2 * nw), (sw, nw, 2 * sw + 1)];
            let hit: Vec<usize> = e.iter().filter(|x| cross(x.0, x.1)).map(|x| x.2).collect();
            let mut add = |a: usize, c: usize| {
                link.entry(a).or_default().push(c);
                link.entry(c).or_default().push(a);
            };
            match hit.len() {
                2 => add(hit[0], hit[1]),
                4 => {
                    // Saddle: resolve with the centre value.
                    let mid = v[sw] + v[se] + v[nw] + v[ne];
                    if (mid > 0.0) == (v[sw] > 0.0) {
                        add(hit[0], hit[1]);
                        add(hit[2], hit[3]);
                    } else {
                        add(hit[0], hit[3]);
                        add(hit[1], hit[2]);
                    }
                }
                _ => {}
            }
        }
    }
    let point = |e: usize| {
        let n = e / 2;
        let m = if e % 2 == 0 { n + 1 } else { n + nx };
        pos(n % nx, n / nx).lerp(pos(m % nx, m / nx), v[n] / (v[n] - v[m]))
    };
    let mut keys: Vec<usize> = link.keys().copied().collect();
    keys.sort_by_key(|k| (link[k].len() != 1, *k));
    let mut seen = std::collections::HashSet::new();
    let mut out = vec![];
    for k in keys {
        if !seen.insert(k) {
            continue;
        }
        let mut p = vec![point(k)];
        let mut cur = k;
        while let Some(&n) = link[&cur].iter().find(|n| !seen.contains(n)) {
            seen.insert(n);
            p.push(point(n));
            cur = n;
        }
        if link[&cur].contains(&k) && p.len() > 3 {
            p.push(p[0]);
        }
        if p.len() > 1 {
            out.push(p);
        }
    }
    out
}

fn tpms(kind: u8, x: f64, y: f64, z: f64) -> f64 {
    match kind {
        0 => x.sin() * y.cos() + y.sin() * z.cos() + z.sin() * x.cos(),
        1 => x.cos() + y.cos() + z.cos(),
        _ => x.sin() * y.sin() * z.sin() + x.sin() * y.cos() * z.cos() + x.cos() * y.sin() * z.cos() + x.cos() * y.cos() * z.sin(),
    }
}
/// Mean contour length per area for a unit cell, so density comes out right.
fn tpms_length(kind: u8) -> f64 {
    static C: [OnceLock<f64>; 3] = [OnceLock::new(), OnceLock::new(), OnceLock::new()];
    *C[kind as usize].get_or_init(|| {
        let b = BBox2 { min: p2(0., 0.), max: p2(2. * TAU, 2. * TAU) };
        let n = 24;
        let l: f64 = (0..n).map(|k| contour(&b, TAU / 40.0, |p| tpms(kind, p.x, p.y, TAU * k as f64 / n as f64)).iter().map(|p| path_len(p, false)).sum::<f64>()).sum();
        l / n as f64 / (4.0 * TAU * TAU)
    })
}

fn hilbert(order: u32) -> Vec<(i64, i64)> {
    let n = 1i64 << order;
    (0..n * n)
        .map(|d| {
            let (mut x, mut y, mut t, mut s) = (0, 0, d, 1);
            while s < n {
                let rx = 1 & (t / 2);
                let ry = 1 & (t ^ rx);
                if ry == 0 {
                    if rx == 1 {
                        x = s - 1 - x;
                        y = s - 1 - y;
                    }
                    std::mem::swap(&mut x, &mut y);
                }
                x += s * rx;
                y += s * ry;
                t /= 4;
                s *= 2;
            }
            (x, y)
        })
        .collect()
}

/// Regions a density-varying pattern needs beyond the fill area itself.
#[derive(Default)]
pub struct Near {
    /// Fill area that lies shortly below a top surface.
    pub below_top: Region,
}

pub fn fill(pattern: &str, region: &[Path], c: &Ctx, near: &Near) -> Vec<Path> {
    if region.is_empty() || c.density <= 0.0 {
        return vec![];
    }
    let b = BBox2::of(region);
    let idx = EdgeIndex::new(region);
    let gap = c.s / c.density.min(1.0);
    let a = c.angle.to_radians();
    let alt = a + if c.index % 2 == 1 { PI / 2.0 } else { 0.0 };
    let solid = c.density > 0.99;
    let join = if solid { gap * 2.5 } else if c.anchor > 0.0 { gap * 1.6 } else { 0.0 };
    // Plane families that drift with height; `slope` is horizontal drift per mm.
    let planes = |dirs: &[(f64, f64)], gap: f64, idx: &EdgeIndex, keep: &dyn Fn(i64) -> bool| -> Vec<Path> {
        dirs.iter()
            .flat_map(|&(d, sl)| {
                let l: Vec<Path> = family(&b, a + d, gap, c.z * sl).into_iter().filter(|(k, _)| keep(*k)).map(|x| x.1).collect();
                idx.clip(&l)
            })
            .collect()
    };
    let t3 = TAU / 3.0;
    // Cube faces standing on a corner cut the layer in three directions.
    let cubic = [(0.0, FRAC), (t3, FRAC), (2.0 * t3, FRAC)];
    const FRAC: f64 = std::f64::consts::FRAC_1_SQRT_2;
    let resample = |p: Vec<Path>| -> Vec<Path> { p.iter().map(|l| simplify(l, 0.02, false)).collect() };
    match pattern {
        "alignedrectilinear" => straight(&b, &idx, a, gap, 0.0, join),
        "alignedline" => straight(&b, &idx, a, gap, 0.0, 0.0),
        "monotonicline" => straight(&b, &idx, alt, gap, 0.0, 0.0),
        "rectilinear" | "zigzag" | "monotonic" => straight(&b, &idx, alt, gap, 0.0, join.max(if pattern == "zigzag" { gap * 2.0 } else { 0.0 })),
        // Two crossing directions per layer, slightly skewed so crossings do not stack.
        "line" => straight(&b, &idx, a + if c.index % 2 == 1 { PI / 2.0 + 0.25 } else { -0.25 }, gap, 0.0, 0.0),
        "grid" => planes(&[(0.0, 0.0), (PI / 2.0, 0.0)], gap * 2.0, &idx, &|_| true),
        "triangles" => planes(&[(0.0, 0.0), (t3, 0.0), (2.0 * t3, 0.0)], gap * 3.0, &idx, &|_| true),
        "tri-hexagon" => {
            // Shifting each family by a third of its gap opens triangles into hexagons.
            let g = gap * 3.0;
            [0.0, t3, 2.0 * t3].iter().flat_map(|&d| idx.clip(&family(&b, a + d, g, g / 2.0).into_iter().map(|x| x.1).collect::<Vec<_>>())).collect()
        }
        "cubic" => planes(&cubic, gap * 3.0, &idx, &|_| true),
        "quartercubic" => {
            let q = FRAC;
            planes(&[(0.0, q), (PI, q), (PI / 2.0, q), (1.5 * PI, q)], gap * 4.0, &idx, &|_| true)
        }
        "adaptivecubic" => {
            // Average density matches the request on parts tens of mm wide.
            let g = gap * 3.0 * 0.75;
            let ring = |d: f64| diff(region, &offset(region, -d));
            let (r1, r2) = (ring(g * 1.2), ring(g * 3.0));
            let (i1, i2) = (EdgeIndex::new(&r1), EdgeIndex::new(&r2));
            let mut o = planes(&cubic, g, &idx, &|k| k.rem_euclid(4) == 0);
            o.extend(planes(&cubic, g, &i2, &|k| k.rem_euclid(4) == 2));
            o.extend(planes(&cubic, g, &i1, &|k| k.rem_euclid(2) == 1));
            o
        }
        "supportcubic" => {
            let i1 = EdgeIndex::new(&near.below_top);
            let mut o = planes(&cubic, gap * 3.0, &idx, &|k| k.rem_euclid(4) == 0);
            o.extend(planes(&cubic, gap * 3.0, &i1, &|k| k.rem_euclid(4) != 0));
            o
        }
        "gyroid" | "tpmsp" | "tpmsd" => {
            let k = match pattern {
                "gyroid" => 0,
                "tpmsp" => 1,
                _ => 2,
            };
            let period = tpms_length(k) * TAU * gap;
            let w = TAU / period;
            let ang = a - PI / 4.0;
            let cell = (period / 24.0).clamp(0.12, 1.0);
            let l = contour(&b.grown(cell * 2.0), cell, |p| {
                let q = p.rot(-ang);
                tpms(k, q.x * w, q.y * w, c.z * w)
            });
            idx.clip(&resample(l))
        }
        "honeycomb" => {
            // Hexagon walls as offset zigzags; each shared wall is printed twice.
            let side = gap * 4.0 / 3.0;
            let (dx, dy) = (side * 1.5, side * 3f64.sqrt() / 2.0);
            let ctr = b.center();
            let r = b.size().len() * 0.5 + side * 3.0;
            let n = (r / dx).ceil() as i64;
            let m = (r / (2.0 * dy)).ceil() as i64;
            let rows = (-m..=m)
                .flat_map(|j| [0, 1].map(|half| (j, half)))
                .map(|(j, half)| {
                    let l: Path = (-n..=n)
                        .flat_map(|i| {
                            let up = (i + half).rem_euclid(2) == 0;
                            let y = (2 * j + half) as f64 * dy + if up { dy * 0.5 } else { -dy * 0.5 };
                            let e = c.s * 0.5 * if up { 1.0 } else { -1.0 } * -1.0;
                            let x = i as f64 * dx;
                            [p2(x - side * 0.5, y + e), p2(x + side * 0.5, y + e)]
                        })
                        .map(|p| p.rot(a) + ctr)
                        .collect();
                    idx.clip(&[l])
                })
                .collect::<Vec<_>>();
            zigzag(rows, join * 0.7, &idx)
        }
        "3dhoneycomb" => {
            // Truncated octahedra: octagon-like waves whose amplitude cycles with height.
            let cell = gap * 1.12;
            let ph = (c.z / (cell * 2.0)).rem_euclid(1.0);
            let amp = cell * 0.5 * (1.0 - (4.0 * (ph - 0.5).abs() - 1.0).abs()).clamp(0.0, 1.0);
            let dir = a + if ph < 0.5 { 0.0 } else { PI / 2.0 };
            let wave = |t: f64| (tri(t) * 1.6).clamp(-1.0, 1.0);
            idx.clip(&waves(&b, dir, cell, amp, cell * 2.0, wave))
        }
        "crosshatch" => {
            // Straight walls that turn by 90 degrees through a growing triangle wave.
            let block = gap * 1.6;
            let q = c.z / block;
            let dir = a + if (q.floor() as i64).rem_euclid(2) == 0 { 0.0 } else { PI / 2.0 };
            let f = q.rem_euclid(1.0);
            let amp = if f < 0.6 { 0.0 } else { (f - 0.6) / 0.4 * gap * 0.5 };
            idx.clip(&waves(&b, dir, gap, amp, gap * 2.0, tri))
        }
        "concentric" => {
            let mut o = vec![];
            let mut r = offset(region, -if solid { c.s * 0.5 } else { gap * 0.5 });
            while !r.is_empty() && o.len() < 20_000 {
                for l in &r {
                    let mut l = l.clone();
                    l.push(l[0]);
                    o.push(l);
                }
                r = offset(&r, -gap);
            }
            o
        }
        "hilbertcurve" => {
            let n = ((b.size().x.max(b.size().y) / gap).max(2.0)).log2().ceil().min(9.0) as u32;
            let g = gap.max(b.size().x.max(b.size().y) / (1u64 << n) as f64 * 1.0001);
            let l: Path = hilbert(n).iter().map(|&(x, y)| b.min + p2(x as f64 * g, y as f64 * g)).collect();
            idx.clip(&[l])
        }
        "archimedeanchords" => {
            let r = b.size().len() * 0.5 + gap;
            let k = gap / TAU;
            let mut th: f64 = 0.0;
            let mut l = vec![];
            while k * th < r && l.len() < 400_000 {
                l.push(b.center() + p2(k * th, 0.0).rot(th));
                th += (1.0 / (k * th).max(gap * 0.5)).min(0.5);
            }
            idx.clip(&[l])
        }
        "octagramspiral" => {
            let r = b.size().len() * 0.75 + gap;
            let mut l = vec![];
            let mut q = gap;
            while q < r * 1.5 {
                for k in 0..16 {
                    let rad = if k % 2 == 0 { q } else { q * 0.765 };
                    l.push(b.center() + p2(rad, 0.0).rot(k as f64 * PI / 8.0));
                }
                // Star rings hold 1.416 times more line per area than their pitch suggests.
                q += gap * 1.416;
            }
            idx.clip(&[l])
        }
        _ => straight(&b, &idx, alt, gap, 0.0, join),
    }
}

/// Triangle wave with period 1 and range -1..1.
fn tri(t: f64) -> f64 {
    4.0 * ((t.rem_euclid(1.0)) - 0.5).abs() - 1.0
}
fn waves(b: &BBox2, dir: f64, gap: f64, amp: f64, len: f64, f: impl Fn(f64) -> f64) -> Vec<Path> {
    let d = p2(1.0, 0.0).rot(dir);
    let n = d.perp();
    family(b, dir, gap, 0.0)
        .into_iter()
        .map(|(k, l)| {
            if amp < 1e-3 {
                return l;
            }
            let (t0, t1) = (l[0].dot(d), l[1].dot(d));
            let o = l[0].dot(n);
            let s = len / 16.0;
            let sg = if k.rem_euclid(2) == 0 { 1.0 } else { -1.0 };
            let q: Path = ((t0 / s).floor() as i64..=(t1 / s).ceil() as i64).map(|i| i as f64 * s).map(|t| d * t + n * (o + sg * amp * f(t / len))).collect();
            simplify(&q, 0.01, false)
        })
        .collect()
}

/// Tree-shaped infill that only grows where a top surface needs holding up.
/// Layers are visited from the top down.
#[derive(Default)]
pub struct Lightning {
    /// Tip first, root (on a wall or another branch) last.
    branches: Vec<Path>,
}
impl Lightning {
    pub fn step(&mut self, region: &[Path], need: &[Path], gap: f64, h: f64) -> Vec<Path> {
        let idx = EdgeIndex::new(region);
        let trim = h * 0.84; // about 40 degrees of overhang per layer
        self.branches = std::mem::take(&mut self.branches)
            .into_iter()
            .filter_map(|mut b| {
                let mut left = trim;
                while b.len() > 1 {
                    let l = b[0].dist(b[1]);
                    if l > left {
                        b[0] = b[0].lerp(b[1], left / l);
                        return Some(b);
                    }
                    left -= l;
                    b.remove(0);
                }
                None
            })
            .collect();
        if !need.is_empty() {
            let nb = BBox2::of(need);
            let ni = EdgeIndex::new(need);
            let mut pts = vec![];
            let mut y = (nb.min.y / gap).ceil() * gap;
            while y < nb.max.y {
                let mut x = (nb.min.x / gap).ceil() * gap;
                while x < nb.max.x {
                    if ni.contains(p2(x, y)) {
                        pts.push(p2(x, y));
                    }
                    x += gap;
                }
                y += gap;
            }
            let near = |p: P2, set: &mut dyn Iterator<Item = (P2, P2)>| set.map(|(a, b)| closest_on_seg(p, a, b).0).min_by(|a, b| a.dist(p).total_cmp(&b.dist(p)));
            let wall = |p: P2| near(p, &mut region.iter().flat_map(|r| (0..r.len()).map(move |i| (r[i], r[(i + 1) % r.len()]))));
            // Closest to the wall first, so later points can lean on earlier branches.
            let mut q: Vec<(P2, P2)> = pts.into_iter().filter_map(|p| Some((p, wall(p)?))).collect();
            q.sort_by(|a, b| a.0.dist(a.1).total_cmp(&b.0.dist(b.1)));
            for (p, w) in q {
                let br = near(p, &mut self.branches.iter().flat_map(|b| b.windows(2).map(|s| (s[0], s[1]))));
                let to = match br {
                    Some(b) if b.dist(p) < w.dist(p) => b,
                    _ => w,
                };
                if to.dist(p) > gap * 0.45 {
                    self.branches.push(vec![p, to]);
                }
            }
        }
        idx.clip(&self.branches)
    }
}

/// True line-length density of a pattern: printed area share of the region.
pub fn measured_density(pattern: &str, c: Ctx, size: f64, layers: usize) -> f64 {
    let r: Region = vec![vec![p2(0., 0.), p2(size, 0.), p2(size, size), p2(0., size)]];
    let near = Near { below_top: r.clone() };
    let l: f64 = (0..layers)
        .map(|i| fill(pattern, &r, &Ctx { index: i, z: i as f64 * c.h, ..c }, &near).iter().map(|p| path_len(p, false)).sum::<f64>())
        .sum();
    l / layers as f64 * c.s / (size * size)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::INFILLS;
    fn ctx() -> Ctx {
        Ctx { z: 0.0, index: 0, h: 0.2, s: 0.41, density: 0.2, angle: 45.0, anchor: 0.0 }
    }
    #[test]
    fn every_pattern_hits_its_density() {
        let mut bad = vec![];
        for p in INFILLS.iter().filter(|p| !matches!(**p, "lightning" | "adaptivecubic" | "supportcubic")) {
            let d = measured_density(p, ctx(), 60.0, 100);
            if !(0.17..0.235).contains(&d) {
                bad.push(format!("{p}: {d:.3}"));
            }
        }
        assert!(bad.is_empty(), "{bad:?}");
    }
    #[test]
    fn solid_fill_covers_the_area_and_stays_inside() {
        let r: Region = vec![vec![p2(0., 0.), p2(20., 0.), p2(20., 10.), p2(10., 10.), p2(10., 20.), p2(0., 20.)]];
        let l = fill("monotonic", &r, &Ctx { density: 1.0, ..ctx() }, &Near::default());
        let len: f64 = l.iter().map(|p| path_len(p, false)).sum();
        assert!((len * 0.41 / 300.0 - 1.0).abs() < 0.08, "{}", len * 0.41 / 300.0);
        let grown = offset(&r, 0.2);
        assert!(l.iter().flatten().all(|&p| contains(&grown, p)));
        assert!(l.len() < 12, "{} pieces", l.len());
    }
    #[test]
    fn lightning_reaches_need_and_dies_out() {
        let r: Region = vec![vec![p2(0., 0.), p2(30., 0.), p2(30., 30.), p2(0., 30.)]];
        let mut l = Lightning::default();
        assert!(!l.step(&r, &r, 3.0, 0.2).is_empty());
        for _ in 0..120 {
            l.step(&r, &[], 3.0, 0.2);
        }
        assert!(l.step(&r, &[], 3.0, 0.2).is_empty());
    }
}
