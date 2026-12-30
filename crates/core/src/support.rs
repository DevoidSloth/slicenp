//! Support structures, generated per layer in field space.
//!
//! Overhang is measured between consecutive layers, so curved layers need no
//! special handling. `normal(auto)` drops columns straight down; `tree(auto)`
//! grows branches that lean and merge on their way to the bed.

use crate::geom::*;
use crate::infill::{fill, Ctx, Near};
use crate::settings::Process;
use crate::walls::{centerlines, spacing};
use rayon::prelude::*;
use std::collections::HashMap;
use std::f64::consts::TAU;

/// Longest gap printed as a bridge instead of being supported, mm.
const BRIDGE: f64 = 5.0;
/// Clearances are grown by this much and then simplified by the same amount.
const TOL: f64 = 0.01;
/// Neighbouring branches farther apart than this do not seek each other, mm.
const ATTRACT: f64 = 20.0;

pub struct Input<'a> {
    /// Per layer, union of all objects in print order.
    pub part: &'a [Region],
    /// Layer thickness.
    pub dz: &'a [f64],
    pub settings: &'a Process,
    /// Support line width, mm.
    pub line_w: f64,
    /// Printable area. Empty means unlimited.
    pub bed: Region,
    /// Per layer or empty.
    pub blockers: &'a [Region],
    /// Per layer or empty. Any downward facing area inside is supported, even
    /// when automatic supports are off.
    pub enforcers: &'a [Region],
}

#[derive(Default, Clone)]
pub struct SupportLayer {
    pub interface: Region,
    pub base: Region,
    pub tree_walls: bool,
}

/// Area of one layer that needs holding up.
#[derive(Default, Clone)]
struct Need {
    area: Region,
    /// Subset that starts in mid-air and cannot be printed at all without support.
    air: Region,
}

/// Layer distances and the space supports must stay out of.
struct Space {
    /// Top support layer below each part layer, if one fits.
    contact: Vec<Option<usize>>,
    avoid: Vec<Region>,
}

/// Supports for the whole print, one entry per part layer. Without
/// `enable_support`, only enforced areas are supported.
pub fn generate(inp: &Input) -> Vec<SupportLayer> {
    let n = inp.part.len();
    assert_eq!(n, inp.dz.len(), "one thickness per layer");
    let mut out = vec![SupportLayer::default(); n];
    let needs: Vec<Need> = (0..n).into_par_iter().map(|i| need(inp, i)).collect();
    let Some(top) = (0..n).rev().find(|&i| !needs[i].area.is_empty()) else {
        return out;
    };
    let sp = space(inp, top);
    let mut contact = vec![Need::default(); n];
    for (i, nd) in needs.into_iter().enumerate() {
        if let (Some(c), false) = (sp.contact[i], nd.area.is_empty()) {
            if contact[c].area.is_empty() {
                contact[c] = nd;
            } else {
                contact[c].area = union(&contact[c].area, &nd.area);
                contact[c].air = union(&contact[c].air, &nd.air);
            }
        }
    }
    let done = if inp.settings.support_type.starts_with("tree") { tree(inp, &sp, &contact) } else { columns(inp, &sp, &contact) };
    for (o, d) in out.iter_mut().zip(done) {
        *o = d;
    }
    drop_floating(inp, &mut out[..=top]);
    out
}

/// Removes slivers. Never reaches outside `a`, unlike a plain opening.
fn trim(a: &Region, d: f64) -> Region {
    let o = opening(a, d);
    if o.is_empty() { o } else { intersect(&o, a) }
}

/// Runs `f` on groups of rings whose bounding boxes touch and joins the results.
/// Many small booleans are far cheaper than one over thousands of branches.
fn by_group(rings: &[Path], mut f: impl FnMut(Region, BBox2) -> Region) -> Region {
    let mut items: Vec<(BBox2, &Path)> = rings.iter().map(|p| (BBox2::of([p]), p)).collect();
    items.sort_by(|a, b| a.0.min.x.total_cmp(&b.0.min.x));
    let mut root: Vec<usize> = (0..items.len()).collect();
    fn find(root: &mut [usize], mut i: usize) -> usize {
        while root[i] != i {
            root[i] = root[root[i]];
            i = root[i];
        }
        i
    }
    for i in 0..items.len() {
        for k in i + 1..items.len() {
            if items[k].0.min.x > items[i].0.max.x {
                break;
            }
            if touch(&items[i].0, &items[k].0) {
                let (a, b) = (find(&mut root, i), find(&mut root, k));
                root[a.max(b)] = a.min(b);
            }
        }
    }
    let mut groups: Vec<Region> = vec![vec![]; items.len()];
    for i in 0..items.len() {
        groups[find(&mut root, i)].push(items[i].1.clone());
    }
    groups
        .into_iter()
        .filter(|g| !g.is_empty())
        .flat_map(|g| {
            let b = BBox2::of(&g);
            f(g, b)
        })
        .collect()
}
fn touch(a: &BBox2, b: &BBox2) -> bool {
    a.min.x <= b.max.x && b.min.x <= a.max.x && a.min.y <= b.max.y && b.min.y <= a.max.y
}
/// Rings that can matter inside `b`.
fn around(rings: &[(BBox2, &Path)], b: &BBox2) -> Region {
    rings.iter().filter(|r| touch(&r.0, b)).map(|r| r.1.clone()).collect()
}
fn boxed<'a>(rings: impl IntoIterator<Item = &'a Path>) -> Vec<(BBox2, &'a Path)> {
    rings.into_iter().map(|p| (BBox2::of([p]), p)).collect()
}

/// Clipping can leave bits with nothing below them. Trims those to what the
/// layer below or the part can carry, bottom up.
fn drop_floating(inp: &Input, out: &mut [SupportLayer]) {
    let (s, lw) = (inp.settings, inp.line_w);
    let grow = lw * 0.55;
    // The layer with everything loose removed, or None if all of it is held.
    let settle = |j: usize, l: &SupportLayer, prev: &SupportLayer| -> Option<SupportLayer> {
        if l.base.is_empty() && l.interface.is_empty() {
            return None;
        }
        let below = boxed(prev.base.iter().chain(&prev.interface));
        let beside = s.support_object_xy_distance + grow;
        let k = j - 1 - gap_layers(s.support_bottom_z_distance, inp.dz[..j].iter().rev().copied()).min(j - 1);
        let part = if s.support_on_build_plate_only { vec![] } else { boxed(inp.part[k..j].iter().flatten()) };
        let mut cut = false;
        let mut one = |r: &Region| {
            by_group(r, |g, b| {
                let mut held = offset_round(&union_all(&around(&below, &b.grown(grow))), grow);
                held.extend(offset_round(&union_all(&around(&part, &b.grown(beside))), beside));
                let held = union_all(&held);
                if area(&diff(&g, &held)) < 1e-4 {
                    return g;
                }
                cut = true;
                trim(&intersect(&g, &held), lw * 0.3)
            })
        };
        let (base, interface) = (one(&l.base), one(&l.interface));
        cut.then_some(SupportLayer { base, interface, tree_walls: l.tree_walls })
    };
    let mut fixed: Vec<Option<SupportLayer>> = (0..out.len()).into_par_iter().map(|j| if j == 0 { None } else { settle(j, &out[j], &out[j - 1]) }).collect();
    let mut changed = false;
    for j in 1..out.len() {
        // The first pass compared with an untrimmed layer below.
        let f = if changed { settle(j, &out[j], &out[j - 1]) } else { fixed[j].take() };
        changed = f.is_some();
        if let Some(l) = f {
            out[j] = l;
        }
    }
}

// ---------------------------------------------------------------- detection

fn need(inp: &Input, i: usize) -> Need {
    if i == 0 || inp.part[i].is_empty() || inp.part[i.saturating_sub(8)..i].iter().all(|p| *p == inp.part[i]) {
        return Need::default();
    }
    let s = inp.settings;
    let (cur, prev, lw) = (&inp.part[i], &inp.part[i - 1], inp.line_w);
    let fresh = diff(cur, &offset_round(prev, TOL));
    let mut out = Need::default();
    if s.enable_support {
        if !fresh.is_empty() {
            for isl in islands(cur) {
                let held = intersect(&isl, prev);
                // A foothold too thin to print counts as none.
                if area(&held) < 1e-4 || (area(&held) < 0.5 * area(&isl) && opening(&held, lw * 0.25).is_empty()) {
                    out.air.extend(isl);
                }
            }
        }
        out.area = out.air.clone();
        out.area.extend(steep(inp, i, 1));
        // Thin layers shift by less than a printable width, so compare over several.
        let t = s.support_threshold_angle.min(89.9).to_radians().tan();
        let k = (0.5 * lw * t / inp.dz[i]).ceil().clamp(1.0, 8.0) as usize;
        let k = k.min(i);
        if k > 1 {
            out.area.extend(steep(inp, i, k));
        }
    }
    if let Some(e) = inp.enforcers.get(i).filter(|e| !e.is_empty()) {
        out.area.extend(opening(&intersect(&fresh, e), 0.01));
    }
    if out.area.is_empty() {
        return out;
    }
    out.area = union_all(&out.area);
    if let Some(b) = inp.blockers.get(i).filter(|b| !b.is_empty()) {
        out.area = diff(&out.area, b);
        out.air = diff(&out.air, b);
    }
    // Strips too narrow for a printable column get a wider one.
    let mut wide = vec![];
    for isl in islands(&out.area) {
        let thin = opening(&isl, lw).is_empty();
        wide.extend(if thin { offset_round(&isl, lw * 0.75) } else { isl });
    }
    out.area = union_all(&wide);
    if s.support_expansion != 0.0 {
        out.area = union(&offset_round(&out.area, s.support_expansion), &out.air);
    }
    if !inp.bed.is_empty() {
        out.area = intersect(&out.area, &inp.bed);
        out.air = intersect(&out.air, &inp.bed);
    }
    out
}

/// Parts of layer `i` that overhang layer `i - k` beyond the threshold angle.
fn steep(inp: &Input, i: usize, k: usize) -> Region {
    let a = inp.settings.support_threshold_angle;
    if a <= 0.0 {
        return vec![];
    }
    // Rise between the mid-planes the layers were cut at.
    let rise: f64 = (i - k..i).map(|j| 0.5 * (inp.dz[j] + inp.dz[j + 1])).sum();
    let reach = rise / a.min(89.9).to_radians().tan() + TOL;
    let (cur, prev) = (&inp.part[i], &inp.part[i - k]);
    let held = offset_round(prev, reach);
    let raw = opening(&diff(cur, &held), 0.015);
    if raw.is_empty() {
        return raw;
    }
    let anchor = offset_round(&held, 0.03);
    let idx = EdgeIndex::new(&anchor);
    let bad: Region = islands(&raw).into_iter().filter(|r| !is_bridge(r, &idx, BRIDGE - 2.0 * reach)).flatten().collect();
    if bad.is_empty() {
        return bad;
    }
    // Extend back to the edge that is really held, then drop unprintable slivers.
    let strip = intersect(&diff(cur, &offset_round(prev, TOL)), &offset_round(&bad, reach + 0.1));
    opening(&strip, inp.line_w * 0.25)
}

/// True when parallel lines in some direction cross `r` with every line short
/// and resting on `anchor` at both ends.
fn is_bridge(r: &Region, anchor: &EdgeIndex, max: f64) -> bool {
    let b = BBox2::of(r);
    if max <= 0.0 {
        return false;
    }
    let mut edges: Vec<(f64, P2)> = r[0].iter().zip(r[0].iter().cycle().skip(1)).map(|(a, c)| (a.dist(*c), (*c - *a).norm())).collect();
    edges.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut dirs = vec![p2(1.0, 0.0), p2(0.0, 1.0), p2(1.0, 1.0).norm(), p2(1.0, -1.0).norm()];
    for (_, d) in edges.into_iter().take(6) {
        dirs.extend([d, d.perp()]);
    }
    let idx = EdgeIndex::new(r);
    let half = b.size().len() * 0.5 + 1.0;
    dirs.into_iter().any(|d| {
        let (n, c) = (d.perp(), b.center());
        let (lo, hi) = r[0].iter().fold((f64::MAX, f64::MIN), |(l, h), p| (l.min((*p - c).dot(n)), h.max((*p - c).dot(n))));
        let m = ((hi - lo) / 0.4).ceil().clamp(3.0, 400.0) as usize;
        (0..m).all(|k| {
            let o = c + n * (lo + (hi - lo) * (k as f64 + 0.5) / m as f64);
            idx.clip(&[vec![o - d * half, o + d * half]]).iter().all(|l| {
                let (p, q) = (l[0], l[l.len() - 1]);
                p.dist(q) <= max && anchor.contains(p - d * 0.02) && anchor.contains(q + d * 0.02)
            })
        })
    })
}

fn tidy(r: Region, eps: f64) -> Region {
    r.iter().filter(|p| ring_area(p).abs() > 1e-3).map(|p| simplify(p, eps, true)).collect()
}

/// Whole layers that make up `gap`, walking over `dz`. May fall short by up to
/// a quarter of a layer.
fn gap_layers(gap: f64, dz: impl Iterator<Item = f64>) -> usize {
    let (mut sum, mut n) = (0.0, 0);
    for h in dz {
        if sum >= gap - 0.25 * h - 1e-9 || gap <= 0.0 {
            break;
        }
        sum += h;
        n += 1;
    }
    n
}

fn space(inp: &Input, top: usize) -> Space {
    let (n, s) = (inp.part.len(), inp.settings);
    let above: Vec<usize> = (0..n).map(|i| gap_layers(s.support_top_z_distance, inp.dz[..i].iter().rev().copied())).collect();
    let below: Vec<usize> = (0..n).map(|i| gap_layers(s.support_bottom_z_distance, inp.dz[i + 1..].iter().copied())).collect();
    let contact = (0..n).map(|i| i.checked_sub(1 + above[i])).collect();
    let far = above.iter().chain(&below).copied().max().unwrap_or(0);
    let xy = s.support_object_xy_distance;
    let avoid = (0..n)
        .into_par_iter()
        .map(|j| {
            if j > top {
                return vec![];
            }
            let mut near: Region = vec![];
            for i in j + 1..(j + far + 1).min(n) {
                if i - above[i] <= j && inp.part[i] != inp.part[j] {
                    near.extend_from_slice(&inp.part[i]);
                }
            }
            for i in j.saturating_sub(far)..j {
                if i + below[i] >= j && inp.part[i] != inp.part[j] {
                    near.extend_from_slice(&inp.part[i]);
                }
            }
            let mut a = offset_round(&inp.part[j], xy + TOL);
            if !near.is_empty() {
                a.extend(offset_round(&union_all(&near), TOL));
                a = union_all(&a);
            }
            tidy(a, TOL)
        })
        .collect();
    Space { contact, avoid }
}

// ------------------------------------------------------------------ columns

fn columns(inp: &Input, sp: &Space, contact: &[Need]) -> Vec<SupportLayer> {
    let (n, s, lw) = (contact.len(), inp.settings, inp.line_w);
    // Everything below a layer that a falling column would hit.
    let mut below: Vec<Region> = vec![];
    if s.support_on_build_plate_only {
        let mut acc: Region = vec![];
        for (j, a) in sp.avoid.iter().enumerate() {
            if !a.is_empty() && (j == 0 || *a != sp.avoid[j - 1]) {
                acc = tidy(union(&acc, a), 0.002);
            }
            below.push(acc.clone());
        }
    }
    let join = 0.5 * (s.support_base_pattern_spacing + lw);
    let mut cur: Region = vec![];
    let mut all = vec![vec![]; n];
    for j in (0..n).rev() {
        if !contact[j].area.is_empty() {
            cur = closing(&union(&cur, &contact[j].area), join);
            if !inp.bed.is_empty() {
                cur = intersect(&cur, &inp.bed);
            }
            if s.support_on_build_plate_only {
                cur = diff(&cur, &below[j]);
            }
        }
        if !cur.is_empty() {
            cur = tidy(diff(&cur, &sp.avoid[j]), 0.002);
        }
        all[j] = cur.clone();
    }
    let tops = s.support_interface_top_layers.max(0) as usize;
    (0..n)
        .into_par_iter()
        .map(|j| {
            if all[j].is_empty() {
                return SupportLayer::default();
            }
            // Simplifying may have moved edges by a hair, so clip once more.
            let body = trim(&diff(&all[j], &sp.avoid[j]), lw * 0.3);
            let roof: Region = contact[j..(j + tops).min(n)].iter().flat_map(|c| c.area.iter().cloned()).collect();
            let interface = if roof.is_empty() { vec![] } else { trim(&intersect(&body, &closing(&union_all(&roof), lw)), lw * 0.3) };
            let base = if interface.is_empty() { body } else { trim(&diff(&body, &interface), lw * 0.3) };
            SupportLayer { interface, base, tree_walls: false }
        })
        .collect()
}

// -------------------------------------------------------------------- trees

#[derive(Clone, Debug)]
struct Node {
    p: P2,
    r: f64,
    /// Vertical distance to the highest tip this branch carries.
    h: f64,
    /// Layers below that tip.
    age: usize,
    /// Tips carried.
    tips: f64,
    /// A collision-free way to the bed exists.
    bed: bool,
    down: Option<usize>,
    ups: Vec<usize>,
}

struct Tree<'a> {
    /// Closed to branch centres on their way to the bed: core and full width.
    core: Vec<EdgeIndex<'a>>,
    full: Vec<EdgeIndex<'a>>,
    full_region: &'a [Region],
    core_region: &'a [Region],
    /// Closed only because the part is right there.
    solid: Vec<EdgeIndex<'a>>,
    avoid: &'a [Region],
    radius: f64,
    plate_only: bool,
}

fn disc(c: P2, r: f64) -> Path {
    let n = ((TAU / (2.0 * (1.0 - 0.01 / r.max(0.02)).acos())).ceil() as usize).clamp(16, 96);
    (0..n).map(|k| c + p2(r, 0.0).rot(TAU * k as f64 / n as f64)).collect()
}

fn nearest(r: &[Path], p: P2) -> Option<P2> {
    let mut best = (f64::MAX, None);
    for l in r {
        let mut a = *l.last()?;
        for &b in l {
            let q = closest_on_seg(p, a, b).0;
            let d = (q - p).dot(q - p);
            if d < best.0 {
                best = (d, Some(q));
            }
            a = b;
        }
    }
    best.1
}

/// Centre positions from which a branch of radius `r` cannot reach the bed.
fn dead_ends(solid: &[Region], frame: &Region, step: &[f64]) -> Vec<Region> {
    let mut out: Vec<Region> = Vec::with_capacity(solid.len());
    for (j, c) in solid.iter().enumerate() {
        let mut u = c.clone();
        u.extend_from_slice(frame);
        if j > 0 {
            // Slightly less than a full step leaves slack for the search below.
            u.extend(offset_round(&out[j - 1], -0.9 * step[j]));
        }
        out.push(tidy(union_all(&u), 0.004));
    }
    out
}

fn tree(inp: &Input, sp: &Space, contact: &[Need]) -> Vec<SupportLayer> {
    let (n, s, lw) = (contact.len(), inp.settings, inp.line_w);
    let radius = (s.tree_support_branch_diameter * 0.5).max(lw);
    let tip = (radius * 0.7).max(lw);
    let core_r = lw.max(0.4).min(tip);
    let Some(top) = (0..n).rev().find(|&j| !contact[j].area.is_empty()) else {
        return vec![SupportLayer::default(); n];
    };
    let avoid = &sp.avoid[..=top];
    let lean = s.tree_support_branch_angle.clamp(1.0, 80.0).to_radians().tan();
    // Horizontal travel into each layer from the one above. Walls of hollow
    // branches must overlap the walls below, whatever the angle.
    let step: Vec<f64> = (0..=top).map(|j| (0.5 * (inp.dz[j] + inp.dz[j.saturating_sub(1)]) * lean).min(0.5 * lw)).collect();
    let mut z = vec![0.0];
    inp.dz.iter().for_each(|h| z.push(z[z.len() - 1] + h));

    let frame = |r: f64| -> Region {
        if inp.bed.is_empty() {
            return vec![];
        }
        let mut b = BBox2::of(&inp.bed);
        avoid.iter().flatten().flatten().for_each(|&p| b.add(p));
        diff(&[b.grown(50.0).rect()], &offset(&inp.bed, -r))
    };
    let grow = |r: f64| -> Vec<Region> { avoid.par_iter().map(|a| tidy(offset_round(a, r), TOL)).collect() };
    let solid = grow(core_r);
    let (core, full) = rayon::join(
        || dead_ends(&solid, &frame(core_r), &step),
        || dead_ends(&grow(radius), &frame(radius), &step),
    );
    let t = Tree {
        core: core.par_iter().map(|r| EdgeIndex::new(r)).collect(),
        full: full.par_iter().map(|r| EdgeIndex::new(r)).collect(),
        solid: solid.par_iter().map(|r| EdgeIndex::new(r)).collect(),
        core_region: &core,
        full_region: &full,
        avoid,
        radius,
        plate_only: s.support_on_build_plate_only,
    };

    let mut layers = tips(&t, contact, &z, tip, core_r);
    for j in (1..=top).rev() {
        let next = descend(&t, &layers[j], j, step[j], lean, z[j], inp.dz[j - 1]);
        // Fresh tips of the layer below come after the arriving branches.
        let fresh = std::mem::take(&mut layers[j - 1]);
        let mut down: Vec<Node> = vec![];
        for (k, nx) in next.into_iter().enumerate() {
            let Some(mut nx) = nx else { continue };
            let to = match down.iter().position(|d| (d.p - nx.p).dot(d.p - nx.p) < 1e-3) {
                Some(m) => {
                    let d = &mut down[m];
                    d.r = d.r.max(nx.r);
                    d.h = d.h.max(nx.h);
                    d.age = d.age.max(nx.age);
                    d.tips += nx.tips;
                    d.bed |= nx.bed;
                    m
                }
                None => {
                    nx.ups.clear();
                    down.push(nx);
                    down.len() - 1
                }
            };
            down[to].ups.push(k);
            layers[j][k].down = Some(to);
        }
        down.extend(fresh);
        layers[j - 1] = down;
    }
    smooth(&t, &mut layers, &step);

    let foot = (radius * 1.2).clamp(1.5, 4.0);
    let tops = s.support_interface_top_layers.max(0) as usize;
    let clean = |r: Vec<Path>, j: usize| -> Region {
        if r.is_empty() {
            return r;
        }
        let near = boxed(&avoid[j]);
        by_group(&r, |g, b| {
            let mut r = diff(&union_all(&g), &around(&near, &b));
            if !inp.bed.is_empty() {
                r = intersect(&r, &inp.bed);
            }
            trim(&r, lw * 0.3)
        })
    };
    let mut out: Vec<SupportLayer> = (0..=top)
        .into_par_iter()
        .map(|j| {
            let (mut roof, mut body) = (vec![], vec![]);
            for nd in &layers[j] {
                let spread = if nd.bed { (foot - z[j]).max(0.0) } else { 0.0 };
                if nd.age < tops {
                    // Tips flare into the interface so neighbouring contacts nearly meet.
                    let flare = (0.3 * lw * (tops - nd.age) as f64).min(0.4 * radius);
                    roof.push(disc(nd.p, nd.r + flare));
                } else {
                    body.push(disc(nd.p, nd.r + spread));
                }
            }
            let base = clean(body, j);
            let mut interface = clean(roof, j);
            if !interface.is_empty() && !base.is_empty() {
                let near = boxed(&base);
                interface = by_group(&interface, |g, b| {
                    let n = around(&near, &b);
                    if n.is_empty() { g } else { trim(&diff(&g, &n), lw * 0.3) }
                });
            }
            SupportLayer { tree_walls: !(base.is_empty() && interface.is_empty()), interface, base }
        })
        .collect();
    out.resize(n, SupportLayer::default());
    out
}

/// Contact points under overhangs, spread evenly over each surface.
fn tips(t: &Tree, contact: &[Need], z: &[f64], tip: f64, core_r: f64) -> Vec<Vec<Node>> {
    let gap = (t.radius * 2.4).clamp(2.0, 5.0);
    let top = t.avoid.len();
    let points: Vec<(Vec<P2>, Vec<Vec<P2>>)> = contact[..top]
        .par_iter()
        .zip(t.avoid)
        .map(|(c, a)| {
            if c.area.is_empty() {
                return (vec![], vec![]);
            }
            let must = islands(&diff(&c.air, a)).iter().map(|i| samples(i, gap, tip)).collect();
            (islands(&diff(&c.area, a)).iter().flat_map(|i| samples(i, gap, tip)).collect(), must)
        })
        .collect();
    let cell = |p: P2| ((p.x / gap).floor() as i64, (p.y / gap).floor() as i64);
    let mut grid: HashMap<(i64, i64), Vec<(P2, f64)>> = HashMap::new();
    let mut out: Vec<Vec<Node>> = vec![vec![]; top];
    for j in (0..top).rev() {
        let zt = z[j + 1];
        // Points on one gentle slope share spacing; stacked surfaces do not.
        let taken = |grid: &HashMap<(i64, i64), Vec<(P2, f64)>>, p: P2, d: f64| {
            let c = cell(p);
            (-1..=1).any(|x| {
                (-1..=1).any(|y| {
                    grid.get(&(c.0 + x, c.1 + y)).is_some_and(|v| {
                        v.iter().any(|(q, qz)| {
                            let l = q.dist(p);
                            l < d && (qz - zt).abs() <= 0.6 * l + 1.5 * (z[j + 1] - z[j])
                        })
                    })
                })
            })
        };
        let mut add = |grid: &mut HashMap<(i64, i64), Vec<(P2, f64)>>, p: P2| -> bool {
            // Next to a wall the core starts slightly off the sampled point.
            let mut q = p;
            let mut bed = !t.core[j].contains(q);
            if !bed {
                if let Some(e) = nearest(&t.core_region[j], p).filter(|e| e.dist(p) < core_r + 0.05) {
                    let e = e + (e - p).norm() * 0.01;
                    if !t.core[j].contains(e) {
                        (q, bed) = (e, true);
                    }
                }
            }
            if !bed && t.plate_only {
                return false;
            }
            grid.entry(cell(p)).or_default().push((p, zt));
            out[j].push(Node { p: q, r: tip, h: 0.0, age: 0, tips: 1.0, bed, down: None, ups: vec![] });
            true
        };
        for isl in &points[j].1 {
            if !isl.iter().any(|&p| taken(&grid, p, tip * 0.8)) {
                // The first usable point is enough.
                for &p in isl {
                    if add(&mut grid, p) {
                        break;
                    }
                }
            }
        }
        for &p in &points[j].0 {
            if !taken(&grid, p, gap) {
                add(&mut grid, p);
            }
        }
    }
    out
}

/// Candidate points in one island: centre if small, then its rim, then a lattice.
fn samples(isl: &Region, gap: f64, r: f64) -> Vec<P2> {
    let mut out = vec![];
    let b = BBox2::of(isl);
    if b.size().x.max(b.size().y) < gap && contains(isl, b.center()) {
        out.push(b.center());
    }
    for inset in [r * 0.7, r * 0.3, 0.1, 0.02] {
        let q = offset(isl, -inset);
        if q.is_empty() {
            continue;
        }
        for ring in &q {
            let l = path_len(ring, true);
            let m = (l / (gap * 0.34)).ceil().max(1.0) as usize;
            let (mut k, mut run) = (0, 0.0);
            for i in 0..ring.len() {
                let (a, c) = (ring[i], ring[(i + 1) % ring.len()]);
                let d = a.dist(c);
                while k < m && l * k as f64 / m as f64 <= run + d {
                    out.push(a.lerp(c, ((l * k as f64 / m as f64 - run) / d.max(1e-9)).clamp(0.0, 1.0)));
                    k += 1;
                }
                run += d;
            }
        }
        let idx = EdgeIndex::new(&q);
        let dy = gap * 0.75f64.sqrt();
        for v in (b.min.y / dy).ceil() as i64..=(b.max.y / dy).floor() as i64 {
            let shift = 0.5 * v.rem_euclid(2) as f64;
            for u in (b.min.x / gap - shift).ceil() as i64..=(b.max.x / gap - shift).floor() as i64 {
                let p = p2((u as f64 + shift) * gap, v as f64 * dy);
                if idx.contains(p) {
                    out.push(p);
                }
            }
        }
        break;
    }
    out
}

/// Moves every branch of layer `j` one layer down. `None` means it ends here,
/// resting on the part.
fn descend(t: &Tree, nodes: &[Node], j: usize, step: f64, lean: f64, z: f64, dz: f64) -> Vec<Option<Node>> {
    let sight = EdgeIndex::new(&t.avoid[j - 1]);
    // Nearest visible neighbour within reach before the bed.
    let mate: Vec<Option<usize>> = nodes
        .par_iter()
        .enumerate()
        .map(|(i, a)| {
            let mut near: [(f64, usize); 4] = [(f64::MAX, 0); 4];
            for (k, b) in nodes.iter().enumerate() {
                let v = a.p - b.p;
                let d = v.dot(v);
                if k != i && d < near[3].0 && d < ATTRACT * ATTRACT {
                    near[3] = (d, k);
                    near.sort_by(|x, y| x.0.total_cmp(&y.0));
                }
            }
            near.iter()
                .filter(|x| x.0 < f64::MAX)
                .map(|&(d, k)| (d.sqrt(), k))
                .find(|&(d, k)| {
                    let pace = 1.0 + (a.tips / nodes[k].tips).min(nodes[k].tips / a.tips);
                    d < lean * (z - 1.0) * pace && !sight.crosses(a.p, nodes[k].p)
                })
                .map(|x| x.1)
        })
        .collect();
    nodes
        .par_iter()
        .enumerate()
        .map(|(i, a)| {
            let goal = match mate[i] {
                None => a.p,
                Some(k) => {
                    let b = &nodes[k];
                    let d = a.p.dist(b.p);
                    if mate[k] == Some(i) && d <= 2.0 * step {
                        a.p.lerp(b.p, 0.5)
                    } else {
                        // Heavy trunks stay put and let light branches come to them.
                        a.p + (b.p - a.p).norm() * (step * (b.tips / a.tips).min(1.0)).min(d)
                    }
                }
            };
            let mut nx = a.clone();
            nx.down = None;
            nx.h += dz;
            nx.age += 1;
            let want = t.radius * (0.7 + 0.3 * (nx.h / 1.5).min(1.0) + 0.25 * (a.tips.sqrt() - 1.0)) + 0.03 * nx.h;
            nx.r = a.r.max(want.min((3.0 * t.radius).max(a.r)).min(a.r + 0.6 * dz));
            nx.bed |= !t.core[j - 1].contains(a.p);
            nx.p = advance(t, a.p, goal, j - 1, step, nx.bed);
            if nx.bed && t.core[j - 1].contains(nx.p) {
                nx.bed = t.plate_only;
            }
            if t.solid[j - 1].contains(nx.p) {
                // Sliding down past the part: stop once most of the branch rests on it.
                let d = disc(nx.p, nx.r);
                let whole = ring_area(&d);
                if area(&diff(&[d], &t.avoid[j - 1])) < 0.25 * whole {
                    return None;
                }
            }
            Some(nx)
        })
        .collect()
}

/// Best centre within `step` of `p` on layer `j`: near `goal`, never where the
/// core gets stuck, and clear for the full branch width when possible.
fn advance(t: &Tree, p: P2, goal: P2, j: usize, step: f64, bed: bool) -> P2 {
    let shut = if bed { &t.core[j] } else { &t.solid[j] };
    let roomy = |q: P2| if bed { !t.full[j].contains(q) } else { !shut.contains(q) };
    if roomy(goal) {
        return goal;
    }
    let exit = if bed { nearest(&t.full_region[j], p) } else { None };
    let exit = exit.filter(|e| e.dist(p) < 2.0 * t.radius);
    let cost = |q: P2| q.dist(goal) + if roomy(q) { 0.0 } else { exit.map_or(0.0, |e| 0.05 + 4.0 * q.dist(e)) };
    let mut c = vec![p, goal];
    if let Some(e) = exit {
        let d = e.dist(p);
        c.push(p + (e - p).norm() * (d + 0.005).min(step));
    }
    for k in 0..16 {
        let v = p2(step, 0.0).rot(TAU * k as f64 / 16.0);
        c.extend([p + v, p + v * 0.5]);
    }
    if let Some(q) = c.into_iter().filter(|&q| !shut.contains(q)).min_by(|a, b| cost(*a).total_cmp(&cost(*b))) {
        return q;
    }
    let out = if bed { nearest(&t.core_region[j], p) } else { None };
    out.map_or(p, |e| p + (e - p).norm() * (e.dist(p) + 0.005).min(step))
}

/// Straightens branches without breaking clearance or the lean limit.
fn smooth(t: &Tree, layers: &mut [Vec<Node>], step: &[f64]) {
    for _ in 0..10 {
        for j in 1..layers.len().saturating_sub(1) {
            let (lo, hi) = layers.split_at_mut(j + 1);
            let (lo, cur) = lo.split_at_mut(j);
            for nd in cur[0].iter_mut() {
                let Some(d) = nd.down else { continue };
                if nd.ups.is_empty() {
                    continue;
                }
                let below = lo[j - 1][d].p;
                let sum = nd.ups.iter().fold(p2(0.0, 0.0), |s, &u| s + hi[0][u].p);
                let q = nd.p.lerp((below + sum * (1.0 / nd.ups.len() as f64)) * 0.5, 0.7);
                let free = |p: P2| if nd.bed { !t.core[j].contains(p) && (!t.full[j].contains(p) || t.full[j].contains(nd.p)) } else { !t.solid[j].contains(p) };
                if q.dist(below) <= step[j] && nd.ups.iter().all(|&u| hi[0][u].p.dist(q) <= step[j + 1]) && free(q) {
                    nd.p = q;
                }
            }
        }
    }
}

// -------------------------------------------------------------------- paths

/// Toolpaths for one layer: closed loops repeat their first point.
pub struct SupportPaths {
    pub base: Vec<Path>,
    pub interface: Vec<Path>,
}

fn closed(r: Region) -> impl Iterator<Item = Path> {
    r.into_iter().map(|mut p| {
        p.push(p[0]);
        p
    })
}

/// Outline loops, or centre lines where the region is one bead wide.
fn outline(r: &[Path], count: usize, lw: f64, h: f64) -> Vec<Path> {
    let mut out = vec![];
    for isl in islands(r) {
        let first = offset(&isl, -lw * 0.5);
        if first.is_empty() {
            out.extend(centerlines(&isl, lw * 0.4, lw * 2.0).into_iter().map(|l| l.pts));
            continue;
        }
        out.extend(closed(first));
        for k in 1..count {
            out.extend(closed(offset(&isl, -lw * 0.5 - k as f64 * spacing(lw, h))));
        }
    }
    out
}

pub fn paths(l: &SupportLayer, index: usize, z: f64, h: f64, line_w: f64, s: &Process) -> SupportPaths {
    let lw = line_w;
    let ctx = |gap: f64, angle: f64| {
        let bead = spacing(lw, h);
        Ctx { z, index, h, s: bead, density: if gap <= 0.0 { 1.0 } else { bead / (gap + lw) }, angle, anchor: 2.0 }
    };
    let thin = |isl: &Region, gap: f64| opening(isl, 0.5 * (gap + lw)).is_empty();
    let pattern = s.support_base_pattern.as_str();
    let mut out = SupportPaths { base: vec![], interface: vec![] };

    // Spacings are the clear gap between lines, so 0 is solid.
    let gap = s.support_interface_spacing.max(0.0);
    let across = if pattern == "rectilinear-grid" { 45.0 } else { 90.0 };
    for isl in islands(&l.interface) {
        let inner = offset(&isl, -lw * 0.5);
        let lines = fill("alignedrectilinear", &inner, &ctx(gap, across), &Near::default());
        if l.tree_walls {
            // Tips are too small for bare lines to hold together.
            out.interface.extend(outline(&isl, 1, lw, h));
            out.interface.extend(fill("alignedrectilinear", &offset(&inner, -spacing(lw, h)), &ctx(gap, across), &Near::default()));
        } else if lines.is_empty() || thin(&isl, gap) {
            out.interface.extend(outline(&isl, 1, lw, h));
        } else {
            out.interface.extend(lines);
        }
    }

    // The first layer is denser so it holds on to the bed.
    let gap = if index == 0 { s.support_base_pattern_spacing.min(lw) } else { s.support_base_pattern_spacing };
    if l.tree_walls {
        let count = s.tree_support_wall_count.max(1) as usize;
        out.base = outline(&l.base, count, lw, h);
        if index == 0 {
            let inner = offset(&l.base, -lw * 0.5 - count as f64 * spacing(lw, h));
            out.base.extend(fill("alignedrectilinear", &inner, &ctx(gap, 0.0), &Near::default()));
        }
        return out;
    }
    for isl in islands(&l.base) {
        let walled = index == 0 || pattern == "hollow" || thin(&isl, gap);
        if walled {
            out.base.extend(outline(&isl, 1, lw, h));
        }
        if pattern == "hollow" && index > 0 {
            continue;
        }
        let inner = offset(&isl, -lw * 0.5 - if walled { spacing(lw, h) } else { 0.0 });
        if inner.is_empty() {
            continue;
        }
        let c = ctx(gap, 0.0);
        out.base.extend(match pattern {
            _ if index == 0 => fill("alignedrectilinear", &inner, &c, &Near::default()),
            "rectilinear-grid" => fill("rectilinear", &inner, &c, &Near::default()),
            "gyroid" => fill("gyroid", &inner, &c, &Near::default()),
            "honeycomb" => honeycomb(&inner, &c),
            _ => fill("alignedrectilinear", &inner, &c, &Near::default()),
        });
    }
    out
}

/// `fill` centres its honeycomb on the region, which changes between layers.
/// Filling a square centred on a cell keeps the walls stacked.
fn honeycomb(r: &Region, c: &Ctx) -> Vec<Path> {
    let side = c.s / c.density * 4.0 / 3.0;
    let (px, py) = (side * 3.0, side * 3f64.sqrt());
    let b = BBox2::of(r);
    let o = p2((b.center().x / px).round() * px, (b.center().y / py).round() * py);
    let m = 0.5 * b.size().x.max(b.size().y) + px + py;
    let sq = BBox2 { min: o - p2(m, m), max: o + p2(m, m) };
    EdgeIndex::new(r).clip(&fill("honeycomb", &[sq.rect()], c, &Near::default()))
}

#[cfg(test)]
mod tests {
    use super::*;
    const LW: f64 = 0.42;

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Region {
        vec![BBox2 { min: p2(x0, y0), max: p2(x1, y1) }.rect()]
    }
    fn round(x: f64, y: f64, r: f64) -> Region {
        vec![disc(p2(x, y), r)]
    }
    fn settings(kind: &str) -> Process {
        Process { enable_support: true, support_type: kind.into(), ..Default::default() }
    }
    fn run(part: &[Region], s: &Process) -> Vec<SupportLayer> {
        run_dz(part, s, 0.2)
    }
    fn run_dz(part: &[Region], s: &Process, dz: f64) -> Vec<SupportLayer> {
        let dz = vec![dz; part.len()];
        generate(&Input { part, dz: &dz, settings: s, line_w: LW, bed: rect(-100., -100., 100., 100.), blockers: &[], enforcers: &[] })
    }
    fn body(l: &SupportLayer) -> Region {
        union(&l.base, &l.interface)
    }
    fn total(s: &[SupportLayer]) -> f64 {
        s.iter().map(|l| area(&l.base) + area(&l.interface)).sum()
    }
    /// 4 mm leg under a 30 mm plate whose underside is at layer 50.
    fn table() -> Vec<Region> {
        (0..60).map(|i| if i < 50 { rect(-2., -2., 2., 2.) } else { rect(-15., -15., 15., 15.) }).collect()
    }
    /// XY distance on every layer and one layer of air above and below.
    fn check_clear(part: &[Region], s: &[SupportLayer], xy: f64) {
        for (j, l) in s.iter().enumerate() {
            let b = body(l);
            assert!(area(&intersect(&l.base, &l.interface)) < 1e-2, "base and interface overlap on {j}");
            assert!(area(&intersect(&b, &offset_round(&part[j], xy - 0.02))) < 1e-3, "too close on layer {j}");
            for k in [j.wrapping_sub(1), j + 1] {
                if let Some(p) = part.get(k) {
                    assert!(area(&intersect(&b, p)) < 1e-3, "no Z gap at layer {j}");
                }
            }
        }
    }
    /// Nothing hangs in the air by more than `slack` beyond what lies below.
    fn check_held(part: &[Region], s: &[SupportLayer], slack: f64) {
        for j in 1..s.len() {
            let mut under = body(&s[j - 1]);
            (j.saturating_sub(2)..j).for_each(|k| under.extend_from_slice(&part[k]));
            let loose = diff(&body(&s[j]), &offset_round(&union_all(&under), slack));
            assert!(area(&loose) < 0.02, "layer {j} floats: {} mm2 at {:?}", area(&loose), BBox2::of(&loose).center());
        }
    }

    #[test]
    fn support_goes_under_the_table_and_nowhere_else() {
        let part = table();
        for kind in ["normal(auto)", "tree(auto)"] {
            let s = run(&part, &settings(kind));
            assert!(s[49..].iter().all(|l| body(l).is_empty()), "{kind}: support inside the gap or above");
            assert!((0..49).all(|j| !body(&s[j]).is_empty()), "{kind}: column is interrupted");
            assert!(!s[48].interface.is_empty() && !s[47].interface.is_empty() && s[46].interface.is_empty());
            let grown = offset(&part[55], 1.5);
            assert!(s[8..].iter().all(|l| area(&diff(&body(l), &grown)) < 1e-3), "{kind}: outside the overhang");
            check_clear(&part, &s, 0.35);
            check_held(&part, &s, LW * 0.6);
            // No spot of the underside is far from a contact.
            let bare = diff(&part[55], &offset_round(&union(&body(&s[48]), &part[40]), 2.5));
            assert!(area(&bare) < 1.0, "{kind}: {} mm2 uncovered", area(&bare));
        }
    }

    #[test]
    fn trees_use_less_and_stand_on_a_foot() {
        let part = table();
        let (n, t) = (run(&part, &settings("normal(auto)")), run(&part, &settings("tree(auto)")));
        assert!(total(&t) < total(&n) * 0.8);
        assert!(islands(&t[10].base).len() < islands(&body(&t[48])).len());
        assert!(area(&t[0].base) > area(&t[12].base) * 1.2);
        assert!(t[0].tree_walls && !n[0].tree_walls);
    }

    #[test]
    fn nothing_without_overhang_or_when_disabled() {
        let cube = vec![rect(0., 0., 20., 20.); 40];
        // 45 degree flare.
        let flare: Vec<Region> = (0..40).map(|i| offset(&rect(0., 0., 20., 20.), i as f64 * 0.2)).collect();
        for kind in ["normal(auto)", "tree(auto)"] {
            assert_eq!(total(&run(&cube, &settings(kind))), 0.0);
            assert_eq!(total(&run(&flare, &settings(kind))), 0.0);
            assert_eq!(total(&run(&table(), &Process { enable_support: false, ..settings(kind) })), 0.0);
            assert_eq!(total(&run(&vec![vec![]; 5], &settings(kind))), 0.0);
        }
        assert!(run(&[], &settings("tree(auto)")).is_empty());
    }

    #[test]
    fn threshold_angle_holds_for_any_layer_height() {
        for dz in [0.08, 0.2, 0.28] {
            for (deg, expect) in [(20.0f64, true), (26.0, true), (34.0, false), (45.0, false)] {
                let n = (6.0 / dz) as usize;
                let part: Vec<Region> = (0..n).map(|i| rect(0., 0., 10. + (i as f64 - n as f64 / 2.0).max(0.0) * dz / deg.to_radians().tan(), 20.)).collect();
                for kind in ["normal(auto)", "tree(auto)"] {
                    let s = run_dz(&part, &settings(kind), dz);
                    assert_eq!(total(&s) > 5.0, expect, "{kind} {deg} deg at {dz}");
                    check_clear(&part, &s, 0.35);
                }
            }
        }
    }

    #[test]
    fn short_bridges_are_skipped_and_long_ones_are_not() {
        let gate = |span: f64, turn: f64| -> Vec<Region> {
            let r = |v: Region| -> Region { v.into_iter().map(|p| p.into_iter().map(|q| q.rot(turn)).collect()).collect() };
            (0..40).map(|i| if i < 30 { r(union(&rect(-5., 0., 0., 10.), &rect(span, 0., span + 5., 10.))) } else { r(rect(-5., 0., span + 5., 10.)) }).collect()
        };
        for kind in ["normal(auto)", "tree(auto)"] {
            for turn in [0.0, 0.4] {
                assert_eq!(total(&run(&gate(4.0, turn), &settings(kind))), 0.0);
                assert!(total(&run(&gate(12.0, turn), &settings(kind))) > 10.0);
            }
            // Same span, held on one side only.
            let ledge: Vec<Region> = (0..40).map(|i| if i < 30 { rect(-5., 0., 0., 10.) } else { rect(-5., 0., 4., 10.) }).collect();
            assert!(total(&run(&ledge, &settings(kind))) > 10.0);
        }
    }

    #[test]
    fn islands_in_mid_air_are_always_supported() {
        // Two pins hang from a beam, 2 mm apart, starting at layer 20.
        let mut part: Vec<Region> = vec![rect(-10., -3., -6., 3.); 60];
        let pins = union(&round(5., 0., 0.4), &round(7., 0., 0.4));
        part[20..50].iter_mut().for_each(|p| *p = union(p, &pins));
        part[50..].iter_mut().for_each(|p| *p = rect(-10., -3., 10., 3.));
        for kind in ["normal(auto)", "tree(auto)"] {
            let s = run(&part, &Process { support_threshold_angle: 0.0, ..settings(kind) });
            assert!((0..19).all(|j| !body(&s[j]).is_empty()));
            for x in [5., 7.] {
                assert!(area(&intersect(&body(&s[18]), &round(x, 0., 0.4))) > 0.2, "{kind}: pin at {x}");
            }
            check_held(&part, &s, LW * 0.6);
            check_clear(&part, &s, 0.35);
        }
    }

    /// A shelf above a wide floor slab: only its outer end hangs over the bed.
    fn shelf(floor: f64) -> Vec<Region> {
        (0..100)
            .map(|i| match i {
                0..=19 => rect(0., 0., floor, 20.),
                20..=79 => rect(0., 0., 5., 20.),
                _ => rect(0., 0., 30., 20.),
            })
            .collect()
    }

    #[test]
    fn build_plate_only_never_lands_on_the_part() {
        let part = shelf(18.0);
        for kind in ["normal(auto)", "tree(auto)"] {
            let free = run(&part, &settings(kind));
            let only = run(&part, &Process { support_on_build_plate_only: true, ..settings(kind) });
            for s in [&free, &only] {
                check_clear(&part, s, 0.35);
                check_held(&part, s, 0.35 + LW);
                assert!(!body(&s[78]).is_empty());
            }
            assert!(total(&only) > 10.0);
            // Without the part to stand on, each layer rests on support alone.
            check_held(&vec![vec![]; 100], &only, LW * 0.6);
            // Fully covered bed: nothing can be supported from it.
            let mut all = shelf(60.0);
            all[..20].iter_mut().for_each(|p| *p = rect(-40., -40., 60., 60.));
            assert_eq!(total(&run(&all, &Process { support_on_build_plate_only: true, ..settings(kind) })), 0.0);
            let on = run(&all, &settings(kind));
            assert!(total(&on) > 10.0 && on[..21].iter().all(|l| body(l).is_empty()) && !body(&on[21]).is_empty());
            check_held(&all, &on, 0.35 + LW);
        }
    }

    #[test]
    fn trees_route_around_obstacles() {
        // A ball floats between bed and plate; branches must pass or land on it.
        let part: Vec<Region> = (0..200)
            .map(|i| {
                let z = i as f64 * 0.2 - 20.0;
                let mut r = rect(-20., -2., -16., 2.);
                if z.abs() < 5.9 {
                    r = union(&r, &round(0., 0., (36.0 - z * z).sqrt()));
                    r = union(&r, &rect(-18., -1., 0., 1.));
                }
                if i > 190 { rect(-20., -12., 12., 12.) } else { r }
            })
            .collect();
        for only in [false, true] {
            let s = run(&part, &Process { support_on_build_plate_only: only, ..settings("tree(auto)") });
            check_clear(&part, &s, 0.35);
            check_held(&part, &s, 0.35 + LW);
            // At this height a branch can lean out past the ball from its very top.
            assert!(area(&intersect(&body(&s[189]), &round(0., 0., 3.))) > 1.0, "only={only}");
            if only {
                check_held(&vec![vec![]; 200], &s, LW * 0.75);
            }
        }
    }

    #[test]
    fn enforcers_and_blockers_apply() {
        let part = table();
        let dz = vec![0.2; 60];
        let half = vec![rect(0., -50., 50., 50.); 60];
        for kind in ["normal(auto)", "tree(auto)"] {
            let s = settings(kind);
            let off = Process { enable_support: false, ..settings(kind) };
            let bed = rect(-100., -100., 100., 100.);
            let b = generate(&Input { part: &part, dz: &dz, settings: &s, line_w: LW, bed: bed.clone(), blockers: &half, enforcers: &[] });
            let e = generate(&Input { part: &part, dz: &dz, settings: &off, line_w: LW, bed, blockers: &[], enforcers: &half });
            let right = |l: &SupportLayer| area(&intersect(&body(l), &rect(1.5, -50., 50., 50.)));
            assert!(right(&b[48]) < 1e-3 && area(&body(&b[48])) > 50.0, "{kind}");
            assert!(right(&e[48]) > 50.0 && area(&intersect(&body(&e[48]), &rect(-50., -50., -1.5, 50.))) < 1e-3, "{kind}");
        }
    }

    #[test]
    fn output_is_deterministic() {
        for kind in ["normal(auto)", "tree(auto)"] {
            let (a, b) = (run(&shelf(18.0), &settings(kind)), run(&shelf(18.0), &settings(kind)));
            assert!(a.iter().zip(&b).all(|(x, y)| x.base == y.base && x.interface == y.interface));
        }
    }

    #[test]
    fn paths_stay_inside_and_follow_settings() {
        let l = SupportLayer { interface: rect(0., 0., 20., 10.), base: rect(0., 12., 20., 32.), tree_walls: false };
        let len = |v: &[Path]| v.iter().map(|p| path_len(p, false)).sum::<f64>();
        for pat in ["rectilinear", "rectilinear-grid", "honeycomb", "gyroid", "hollow"] {
            let s = Process { support_base_pattern: pat.into(), ..settings("normal(auto)") };
            for i in [0, 7, 8] {
                let p = paths(&l, i, 1.6, 0.2, LW, &s);
                assert!(!p.base.is_empty() && !p.interface.is_empty(), "{pat}");
                let cover = |r: &Region, v: &[Path]| area(&diff(&stroke(v, LW * 0.5), &offset(r, 0.05)));
                assert!(cover(&l.base, &p.base) < 0.1 && cover(&l.interface, &p.interface) < 0.1, "{pat} leaves the region");
            }
        }
        let s = settings("normal(auto)");
        let p = paths(&l, 7, 1.4, 0.2, LW, &s);
        assert!((len(&p.base) - 400.0 / 2.92).abs() < 45.0, "{}", len(&p.base));
        assert!((len(&p.interface) - 200.0 / 0.92).abs() < 30.0, "{}", len(&p.interface));
        let axis = |v: &[Path]| v.iter().flat_map(|p| p.windows(2)).fold((0.0, 0.0), |a, w| (a.0 + (w[0].x - w[1].x).abs(), a.1 + (w[0].y - w[1].y).abs()));
        assert!(axis(&p.base).0 > axis(&p.base).1 * 3.0 && axis(&p.interface).1 > axis(&p.interface).0 * 3.0);

        let t = SupportLayer { interface: vec![], base: round(0., 0., 3.), tree_walls: true };
        let p = paths(&t, 5, 1.0, 0.2, LW, &Process { tree_support_wall_count: 2, ..s.clone() });
        assert_eq!(p.base.len(), 2);
        assert!(p.base.iter().all(|l| l[0] == l[l.len() - 1]));
        assert!(paths(&t, 0, 0.2, 0.2, LW, &s).base.len() > 1);
        // Columns thinner than the line pitch still print.
        let slim = SupportLayer { interface: rect(0., 5., 9., 5.5), base: rect(0., 1., 9., 1.6), tree_walls: false };
        let p = paths(&slim, 5, 1.0, 0.2, LW, &s);
        assert!(len(&p.base) > 7.0 && len(&p.interface) > 7.0);
    }

    #[test]
    fn support_large_case_is_fast() {
        // Lobed bowl, 100 mm wide and 500 layers tall, flaring past the threshold twice.
        let part: Vec<Region> = (0..500)
            .map(|i| {
                let z = i as f64 * 0.2;
                let r = 14.0 + 12.0 * (z * 0.12).sin() + 24.0 * (z / 100.0) + if i > 380 { 10.0 } else { 0.0 };
                vec![(0..720)
                    .map(|k| {
                        let a = TAU * k as f64 / 720.0;
                        p2(r * (1.0 + 0.12 * (7.0 * a + z * 0.03).sin()), 0.0).rot(a)
                    })
                    .collect()]
            })
            .collect();
        for kind in ["normal(auto)", "tree(auto)"] {
            let t = std::time::Instant::now();
            let s = run(&part, &settings(kind));
            let el = t.elapsed();
            println!("{kind}: {el:?}");
            assert!(total(&s) > 100.0 && el.as_secs_f64() < 20.0, "{el:?}");
            check_clear(&part, &s, 0.35);
            check_held(&part, &s, 0.35 + LW);
        }
    }
}
