//! Layer fields: the shape of a curved layer and the limits a toolhead puts on it.
//!
//! A curved layer is the surface `z = zeta + g(x, y)`. Subtracting `g` from every
//! mesh vertex turns curved slicing into planar slicing, so the whole 2D
//! toolpath pipeline is shared. Curved layers sit between a planar base (bed
//! adhesion) and an optional planar cap (flat tops); where they meet those planes
//! their thickness is clamped, which conserves volume exactly.

use crate::geom::*;
use crate::mesh::{Mesh, V3};
use serde::{Deserialize, Serialize};
use std::f64::consts::TAU;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FieldMode {
    #[default]
    Planar,
    /// Planar body, conformal shells on gently sloped top surfaces.
    TopSurface,
    /// Every layer follows the (slope-limited) top surface.
    Conformal,
    /// Interlocking egg-crate waves.
    Wave,
    /// Uniformly inclined layers.
    Tilt,
    /// Cones around the part centre (positive = rising outwards).
    Cone,
    /// Low-order polynomial surface, normally chosen by the strength optimiser.
    Freeform,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FieldSpec {
    pub mode: FieldMode,
    /// Tilt/cone angle in degrees.
    pub angle: f64,
    /// Tilt direction in degrees, counter-clockwise from +X.
    pub azimuth: f64,
    pub wave_amplitude: f64,
    pub wave_length: f64,
    /// Polynomial coefficients over normalised coordinates: x, y, x2, xy, y2, x3, x2y, xy2, y3 (mm).
    pub poly: Vec<f64>,
    pub max_angle: f64,
}
impl Default for FieldSpec {
    fn default() -> Self {
        FieldSpec {
            mode: FieldMode::Planar,
            angle: 10.0,
            azimuth: 0.0,
            wave_amplitude: 0.6,
            wave_length: 12.0,
            poly: vec![],
            max_angle: 30.0,
        }
    }
}

/// What hangs around the nozzle tip, as clearance height against radius.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct ToolShape {
    /// Radius of the flat ring around the orifice.
    pub tip_radius: f64,
    /// Slope of the nozzle cone above horizontal, degrees.
    pub cone_angle: f64,
    /// Outer radius of the nozzle body.
    pub nozzle_radius: f64,
    /// Tip to the lowest part of the heater block, sock or fan duct.
    pub nozzle_height: f64,
    /// Radius of the toolhead underside.
    pub head_radius: f64,
    /// Tip to gantry rods or lid.
    pub gantry_height: f64,
}
impl Default for ToolShape {
    fn default() -> Self {
        ToolShape { tip_radius: 0.5, cone_angle: 50.0, nozzle_radius: 3.5, nozzle_height: 4.0, head_radius: 45.0, gantry_height: 25.0 }
    }
}
impl ToolShape {
    /// Highest obstacle (relative to the tip) tolerated at horizontal distance `r`.
    pub fn clearance(&self, r: f64) -> f64 {
        if r <= self.tip_radius {
            0.0
        } else if r <= self.nozzle_radius {
            ((r - self.tip_radius) * self.cone_angle.to_radians().tan()).min(self.nozzle_height)
        } else if r <= self.head_radius {
            self.nozzle_height
        } else {
            self.gantry_height
        }
    }
}

/// Curved shells on top of a planar body.
#[derive(Clone, Debug)]
pub struct Shell {
    pub region: Region,
    pub count: usize,
    pub dz: f64,
    /// Height of the body's first layer; body layers end at `first + k * dz`.
    pub first: f64,
    /// Depth of the shell stack. Shrinks towards taller planar neighbours so that
    /// the nozzle cone can reach the bottom of the pocket.
    depth: Grid,
}

/// Regular grid of heights with bilinear lookup.
#[derive(Clone, Debug)]
pub struct Grid {
    pub o: P2,
    pub cell: f64,
    pub nx: usize,
    pub ny: usize,
    pub h: Vec<f64>,
}
impl Grid {
    pub fn new(b: BBox2, cell: f64, fill: f64) -> Grid {
        let s = b.size();
        let nx = (s.x / cell).ceil().max(1.0) as usize + 1;
        let ny = (s.y / cell).ceil().max(1.0) as usize + 1;
        Grid { o: b.min, cell, nx, ny, h: vec![fill; nx * ny] }
    }
    pub fn pos(&self, i: usize, j: usize) -> P2 {
        p2(self.o.x + i as f64 * self.cell, self.o.y + j as f64 * self.cell)
    }
    pub fn at(&self, p: P2) -> f64 {
        let x = ((p.x - self.o.x) / self.cell).clamp(0.0, (self.nx - 1) as f64);
        let y = ((p.y - self.o.y) / self.cell).clamp(0.0, (self.ny - 1) as f64);
        let (i, j) = ((x as usize).min(self.nx.saturating_sub(2)), (y as usize).min(self.ny.saturating_sub(2)));
        let (u, v) = (x - i as f64, y - j as f64);
        let g = |a: usize, b: usize| self.h[b.min(self.ny - 1) * self.nx + a.min(self.nx - 1)];
        (g(i, j) * (1.0 - u) + g(i + 1, j) * u) * (1.0 - v) + (g(i, j + 1) * (1.0 - u) + g(i + 1, j + 1) * u) * v
    }
    /// Highest mesh surface above each node; `fill` where there is no mesh.
    pub fn top_of(mesh: &Mesh, b: BBox2, cell: f64, fill: f64) -> Grid {
        let mut g = Grid::new(b, cell, fill);
        for t in &mesh.t {
            let [a, bb, c] = mesh.tri(t);
            let den = (bb[1] - c[1]) * (a[0] - c[0]) + (c[0] - bb[0]) * (a[1] - c[1]);
            if den.abs() < 1e-12 {
                continue;
            }
            let lo = |k: usize, o: f64| ((a[k].min(bb[k]).min(c[k]) - o) / cell).ceil().max(0.0) as usize;
            let hi = |k: usize, o: f64, n: usize| (((a[k].max(bb[k]).max(c[k]) - o) / cell).floor().max(-1.0) + 1.0).min(n as f64) as usize;
            for j in lo(1, g.o.y)..hi(1, g.o.y, g.ny) {
                for i in lo(0, g.o.x)..hi(0, g.o.x, g.nx) {
                    let p = g.pos(i, j);
                    let u = ((bb[1] - c[1]) * (p.x - c[0]) + (c[0] - bb[0]) * (p.y - c[1])) / den;
                    let v = ((c[1] - a[1]) * (p.x - c[0]) + (a[0] - c[0]) * (p.y - c[1])) / den;
                    let w = 1.0 - u - v;
                    if u >= -1e-9 && v >= -1e-9 && w >= -1e-9 {
                        let k = j * g.nx + i;
                        g.h[k] = g.h[k].max(u * a[2] + v * bb[2] + w * c[2]);
                    }
                }
            }
        }
        g
    }
    /// Smallest surface above this one whose slope never exceeds `slope`.
    fn slope_limit(&mut self, slope: f64) {
        let (nx, ny) = (self.nx as isize, self.ny as isize);
        let (s1, s2) = (slope * self.cell, slope * self.cell * std::f64::consts::SQRT_2);
        for _ in 0..2 {
            for pass in 0..2 {
                for n in 0..nx * ny {
                    let k = if pass == 0 { n } else { nx * ny - 1 - n };
                    let (i, j) = (k % nx, k / nx);
                    let sg = if pass == 0 { -1 } else { 1 };
                    for (di, dj, s) in [(sg, 0, s1), (0, sg, s1), (sg, sg, s2), (-sg, sg, s2)] {
                        let (a, b) = (i + di, j + dj);
                        if a >= 0 && a < nx && b >= 0 && b < ny {
                            let v = self.h[(b * nx + a) as usize] - s;
                            if v > self.h[k as usize] {
                                self.h[k as usize] = v;
                            }
                        }
                    }
                }
            }
        }
    }
    fn smooth(&mut self, iters: usize) {
        for _ in 0..iters {
            let o = self.h.clone();
            for j in 0..self.ny {
                for i in 0..self.nx {
                    let g = |a: isize, b: isize| {
                        let x = (i as isize + a).clamp(0, self.nx as isize - 1) as usize;
                        let y = (j as isize + b).clamp(0, self.ny as isize - 1) as usize;
                        o[y * self.nx + x]
                    };
                    self.h[j * self.nx + i] = 0.5 * g(0, 0) + 0.125 * (g(1, 0) + g(-1, 0) + g(0, 1) + g(0, -1));
                }
            }
        }
    }
}

/// Region where `f > 0`, traced by marching squares with linear interpolation.
pub fn level_region(b: BBox2, cell: f64, f: impl Fn(P2) -> f64) -> Region {
    let mut g = Grid::new(b.grown(cell), cell, 0.0);
    for j in 0..g.ny {
        for i in 0..g.nx {
            let p = g.pos(i, j);
            g.h[j * g.nx + i] = if i == 0 || j == 0 || i == g.nx - 1 || j == g.ny - 1 { -1e-9 } else { f(p) };
        }
    }
    level_region_grid(&g)
}
fn level_region_grid(g: &Grid) -> Region {
    // Emit each cell's inside polygon run-length merged, then union.
    let v = |i: usize, j: usize| g.h[j * g.nx + i];
    let mut out: Region = vec![];
    for j in 0..g.ny - 1 {
        let mut run: Option<usize> = None;
        for i in 0..g.nx {
            let full = i + 1 < g.nx && v(i, j) > 0.0 && v(i + 1, j) > 0.0 && v(i, j + 1) > 0.0 && v(i + 1, j + 1) > 0.0;
            if full {
                run.get_or_insert(i);
                continue;
            }
            if let Some(s) = run.take() {
                out.push(BBox2 { min: g.pos(s, j), max: g.pos(i, j + 1) }.rect());
            }
            if i + 1 >= g.nx {
                continue;
            }
            let c = [(i, j), (i + 1, j), (i + 1, j + 1), (i, j + 1)];
            let mut p = vec![];
            for k in 0..4 {
                let (a, b) = (c[k], c[(k + 1) % 4]);
                let (va, vb) = (v(a.0, a.1), v(b.0, b.1));
                let (pa, pb) = (g.pos(a.0, a.1), g.pos(b.0, b.1));
                if va > 0.0 {
                    p.push(pa);
                }
                if (va > 0.0) != (vb > 0.0) {
                    p.push(pa.lerp(pb, va / (va - vb)));
                }
            }
            if p.len() > 2 {
                out.push(p);
            }
        }
    }
    // Close the hairline seams that integer rounding leaves between cells.
    closing(&union_all(&out), 0.002)
}

#[derive(Clone, Debug)]
enum Shape {
    Flat,
    Tilt(P2),
    Cone(f64),
    Wave { amp: f64, k: f64 },
    Grid(Box<Grid>),
    Poly { c: Vec<f64>, r: f64 },
}

/// A field resolved for one plate: concrete shape, scaled to what the tool can reach.
#[derive(Clone, Debug)]
pub struct Field {
    pub spec: FieldSpec,
    shape: Shape,
    scale: f64,
    center: P2,
    pub base: f64,
    pub cap: f64,
    pub shell: Option<Shell>,
    /// Fraction of the requested shape kept after clearance limiting (1 = unchanged).
    pub limited: f64,
    pub max_slope_deg: f64,
}

/// Local geometry of a layer at a point: nozzle height and deposited thickness.
#[derive(Clone, Copy, Debug)]
pub struct Local {
    pub z: f64,
    pub th: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layer {
    pub curved: bool,
    /// Top of the layer: z for planar layers, field coordinate for curved ones.
    pub zeta: f64,
    pub dz: f64,
}

fn raw(shape: &Shape, c: P2, p: P2) -> f64 {
    let q = p - c;
    match shape {
        Shape::Flat => 0.0,
        Shape::Tilt(d) => q.dot(*d),
        Shape::Cone(t) => q.len() * t,
        Shape::Wave { amp, k } => amp * (q.x * k).sin() * (q.y * k).sin(),
        Shape::Grid(g) => g.at(p),
        Shape::Poly { c, r } => {
            let (x, y) = (q.x / r, q.y / r);
            let m = [x, y, x * x, x * y, y * y, x * x * x, x * x * y, x * y * y, y * y * y];
            m.iter().zip(c).map(|(a, b)| a * b).sum()
        }
    }
}

impl Field {
    pub fn planar() -> Field {
        Field {
            spec: FieldSpec::default(),
            shape: Shape::Flat,
            scale: 1.0,
            center: p2(0.0, 0.0),
            base: 0.0,
            cap: f64::INFINITY,
            shell: None,
            limited: 1.0,
            max_slope_deg: 0.0,
        }
    }

    /// Builds a printable field for `mesh`. `base` is the planar foot, `cap` the
    /// planar lid thickness (0 = none), `shells`/`dz` apply to `TopSurface`.
    pub fn build(spec: &FieldSpec, mesh: &Mesh, tool: &ToolShape, base: f64, cap: f64, shells: usize, dz: f64) -> Field {
        let mut f = Field { spec: spec.clone(), ..Field::planar() };
        if spec.mode == FieldMode::Planar {
            return f;
        }
        let (lo, hi) = mesh.bounds();
        let bb = BBox2 { min: p2(lo[0], lo[1]), max: p2(hi[0], hi[1]) };
        f.center = bb.center();
        f.base = base;
        f.cap = if cap > 0.0 { (hi[2] - cap).max(base) } else { f64::INFINITY };
        let slope = spec.max_angle.clamp(0.0, 80.0).to_radians().tan();
        let t = spec.angle.to_radians().tan();
        let cell = (bb.size().x.max(bb.size().y) / 200.0).clamp(0.25, 1.0);
        f.shape = match spec.mode {
            FieldMode::Planar => unreachable!(),
            FieldMode::Tilt => Shape::Tilt(p2(1.0, 0.0).rot(spec.azimuth.to_radians()) * t),
            FieldMode::Cone => Shape::Cone(t),
            FieldMode::Wave => Shape::Wave { amp: spec.wave_amplitude, k: TAU / spec.wave_length.max(1.0) },
            FieldMode::Freeform => Shape::Poly { c: spec.poly.clone(), r: (bb.size().len() * 0.5).max(1.0) },
            FieldMode::Conformal => {
                let mut g = Grid::top_of(mesh, bb.grown(2.0), cell, 0.0);
                g.slope_limit(slope);
                g.smooth(2);
                let m = g.h.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
                g.h.iter_mut().for_each(|h| *h -= m);
                f.cap = f64::INFINITY;
                Shape::Grid(Box::new(g))
            }
            FieldMode::TopSurface => {
                let g = Grid::top_of(mesh, bb.grown(2.0), cell, f64::NEG_INFINITY);
                let (region, depth) = shell_region(&g, slope, tool, base, dz * shells as f64, dz);
                let mut g2 = g;
                // Extend heights past the silhouette so edge lookups stay smooth.
                for _ in 0..4 {
                    let o = g2.h.clone();
                    for k in 0..o.len() {
                        if o[k] == f64::NEG_INFINITY {
                            let (i, j) = (k % g2.nx, k / g2.nx);
                            let mut best = f64::NEG_INFINITY;
                            for (a, b) in [(i.wrapping_sub(1), j), (i + 1, j), (i, j.wrapping_sub(1)), (i, j + 1)] {
                                if a < g2.nx && b < g2.ny {
                                    best = best.max(o[b * g2.nx + a]);
                                }
                            }
                            g2.h[k] = best;
                        }
                    }
                }
                g2.h.iter_mut().filter(|h| **h == f64::NEG_INFINITY).for_each(|h| *h = 0.0);
                f.cap = f64::INFINITY;
                f.shell = Some(Shell { region, count: shells, dz, first: dz, depth });
                Shape::Grid(Box::new(g2))
            }
        };
        if f.shell.is_none() {
            f.limit(mesh, bb, slope, tool);
        }
        f.max_slope_deg = f.measure_slope(bb);
        f
    }

    /// Scales the shape until no point of a layer reaches into the toolhead
    /// while the nozzle prints any other point.
    fn limit(&mut self, mesh: &Mesh, bb: BBox2, slope: f64, tool: &ToolShape) {
        let n = 36.0;
        let cell = (bb.size().x.max(bb.size().y) / n).max(0.2);
        let top = Grid::top_of(mesh, bb, cell, f64::NEG_INFINITY);
        let pts: Vec<(P2, f64)> = (0..top.h.len())
            .filter(|&k| top.h[k] > self.base)
            .map(|k| top.pos(k % top.nx, k / top.nx))
            .map(|p| (p, raw(&self.shape, self.center, p)))
            .collect();
        let steep = self.measure_slope(bb).to_radians().tan();
        let mut s: f64 = if steep > slope { slope / steep } else { 1.0 };
        for (i, a) in pts.iter().enumerate() {
            for b in &pts[..i] {
                let d = (a.1 - b.1).abs();
                // Closer than 1 mm the slope cap already governs.
                if d > 0.05 && a.0.dist(b.0) > 1.0 {
                    s = s.min(tool.clearance(a.0.dist(b.0)).max(0.05) * 0.95 / d);
                }
            }
        }
        // Waves are finer than the sampling grid; bound them by crest-to-trough.
        if let Shape::Wave { amp, k } = self.shape {
            let trough = std::f64::consts::PI / k;
            s = s.min(tool.clearance(trough).min(tool.clearance(tool.nozzle_radius + 0.01)) * 0.95 / (2.0 * amp).max(1e-9));
        }
        self.scale = s;
        self.limited = s;
    }

    fn measure_slope(&self, bb: BBox2) -> f64 {
        let n = 80;
        let mut m: f64 = 0.0;
        for i in 0..=n {
            for j in 0..=n {
                let p = bb.min + p2(bb.size().x * i as f64 / n as f64, bb.size().y * j as f64 / n as f64);
                if self.shell.as_ref().is_none_or(|s| contains(&s.region, p)) {
                    m = m.max(self.grad(p).len());
                }
            }
        }
        m.atan().to_degrees()
    }

    pub fn is_planar(&self) -> bool {
        matches!(self.shape, Shape::Flat)
    }
    /// Layer offset `g(x, y)`.
    pub fn g(&self, p: P2) -> f64 {
        self.scale * raw(&self.shape, self.center, p)
    }
    pub fn grad(&self, p: P2) -> P2 {
        let e = 0.05;
        p2(
            (self.g(p + p2(e, 0.0)) - self.g(p - p2(e, 0.0))) / (2.0 * e),
            (self.g(p + p2(0.0, e)) - self.g(p - p2(0.0, e))) / (2.0 * e),
        )
    }
    /// Unit layer normal at a point of the part (vertical in planar zones).
    pub fn normal(&self, p: V3) -> V3 {
        let q = p2(p[0], p[1]);
        let flat = [0.0, 0.0, 1.0];
        if self.is_planar() || p[2] < self.base || p[2] > self.cap {
            return flat;
        }
        if let Some(s) = &self.shell {
            if p[2] < self.g(q) - s.depth.at(q) || !contains(&s.region, q) {
                return flat;
            }
        }
        let g = self.grad(q);
        crate::mesh::normalize([-g.x, -g.y, 1.0])
    }
    /// Mesh in field coordinates, ready for planar slicing.
    pub fn flatten(&self, m: &Mesh) -> Mesh {
        let edge = match &self.shape {
            Shape::Flat | Shape::Tilt(_) => f64::INFINITY,
            Shape::Wave { k, .. } => TAU / k / 16.0,
            _ => 1.5,
        };
        let mut r = if edge.is_finite() { m.refine(edge) } else { m.clone() };
        r.map(|p| [p[0], p[1], p[2] - self.g(p2(p[0], p[1]))]);
        r
    }
    /// Longest XY step along which `g` may be treated as linear.
    pub fn step(&self) -> f64 {
        match &self.shape {
            Shape::Flat | Shape::Tilt(_) => 5.0,
            Shape::Wave { k, .. } => (TAU / k / 20.0).clamp(0.3, 1.0),
            _ => 0.8,
        }
    }

    /// Floor under curved layers at `p`.
    fn floor(&self, p: P2) -> f64 {
        match &self.shell {
            None => self.base,
            Some(s) => {
                let under = self.g(p) - s.depth.at(p);
                (s.first + ((under - s.first) / s.dz - 1e-6).ceil() * s.dz).max(0.0)
            }
        }
    }
    /// Nozzle height and deposited thickness of `l` at `p`; `th == 0` where the layer is absent.
    pub fn local(&self, l: &Layer, p: P2) -> Local {
        if !l.curved {
            return Local { z: l.zeta, th: l.dz };
        }
        let mn = 0.3 * l.dz;
        let floor = self.floor(p);
        let mut z = l.zeta + self.g(p);
        if z > self.cap - mn {
            z = self.cap;
        }
        if z - floor < mn {
            return Local { z: floor.max(z), th: 0.0 };
        }
        let mut below = l.zeta - l.dz + self.g(p);
        if below - floor < mn {
            below = floor;
        }
        if below > self.cap - mn {
            return Local { z, th: 0.0 };
        }
        Local { z, th: z - below }
    }
    /// XY area in which a layer actually deposits material (None = everywhere).
    pub fn window(&self, l: &Layer, bb: BBox2) -> Option<Region> {
        if self.is_planar() {
            return None;
        }
        let cell = (bb.size().x.max(bb.size().y) / 160.0).clamp(0.3, 1.5);
        let bb = bb.grown(1.0);
        if let Some(s) = &self.shell {
            let r = &s.region;
            if l.curved {
                // Follow the smooth pocket depth, not the steps of the body below it.
                let lv = level_region(bb, cell, |p| l.zeta + s.depth.at(p) - 0.65 * l.dz);
                return Some(intersect(r, &lv));
            }
            // Body: drop what the shells will cover.
            let covered = level_region(bb, cell, |p| l.zeta - s.dz * 0.999 - (self.g(p) - s.depth.at(p)));
            let hole = intersect(r, &covered);
            return if hole.is_empty() { None } else { Some(diff(&[bb.rect()], &hole)) };
        }
        if !l.curved {
            return None;
        }
        let mn = 0.3 * l.dz;
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        let g = level_probe(bb, cell);
        g.iter().for_each(|&p| {
            let z = l.zeta + self.g(p);
            lo = lo.min(z);
            hi = hi.max(z);
        });
        if lo - self.base > mn + 0.05 && hi - l.dz < self.cap - mn - 0.05 {
            return None;
        }
        Some(level_region(bb, cell, |p| {
            let z = l.zeta + self.g(p);
            (z - self.base - mn).min(self.cap - mn - (z - l.dz))
        }))
    }

    /// Every layer needed to cover `mesh`, in print order.
    pub fn layers(&self, mesh: &Mesh, first: f64, heights: &dyn Fn(f64) -> f64) -> Vec<Layer> {
        let (lo, hi) = mesh.bounds();
        let top = hi[2];
        let mut out = vec![];
        let planar = |out: &mut Vec<Layer>, mut z: f64, end: f64, first: Option<f64>| {
            let mut h = first.unwrap_or_else(|| heights(z));
            // Keep a layer if at least a third of it is filled.
            while z + h * 0.34 < end {
                z += h;
                out.push(Layer { curved: false, zeta: z, dz: h });
                h = heights(z);
            }
            z
        };
        if self.is_planar() {
            planar(&mut out, 0.0, top, Some(first));
            return out;
        }
        if let Some(Shell { count: n, dz, .. }) = &self.shell {
            planar(&mut out, 0.0, top, Some(first));
            out.extend((1..=*n).map(|k| Layer { curved: true, zeta: -((*n - k) as f64) * dz, dz: *dz }));
            return out;
        }
        planar(&mut out, 0.0, self.base, Some(first));
        let bb = BBox2 { min: p2(lo[0], lo[1]), max: p2(hi[0], hi[1]) };
        let (mut gmin, mut gmax) = (f64::INFINITY, f64::NEG_INFINITY);
        for p in level_probe(bb, (bb.size().x.max(bb.size().y) / 160.0).max(0.2)) {
            let g = self.g(p);
            gmin = gmin.min(g);
            gmax = gmax.max(g);
        }
        let mut z = self.base - gmax;
        let end = top.min(self.cap) - gmin;
        while z < end {
            let h = heights((z + (gmin + gmax) * 0.5).max(self.base));
            z += h;
            out.push(Layer { curved: true, zeta: z, dz: h });
        }
        if self.cap.is_finite() {
            planar(&mut out, self.cap, top, None);
        }
        out
    }
}

fn level_probe(bb: BBox2, cell: f64) -> Vec<P2> {
    let g = Grid::new(bb, cell, 0.0);
    (0..g.h.len()).map(|k| g.pos(k % g.nx, k / g.nx)).collect()
}

/// Top-surface areas that are sloped, shallow enough, and reachable by the tool.
fn shell_region(g: &Grid, slope: f64, tool: &ToolShape, base: f64, depth: f64, dz: f64) -> (Region, Grid) {
    // Width of the tapered rim next to taller planar areas.
    // The flat tip needs a pocket shallower than the cone itself.
    let cone = tool.cone_angle.to_radians().tan() * 0.4;
    // Planar layers may end up to 2/3 of a layer above the surface.
    let round_up = dz * 0.67;
    let rim = tool.tip_radius + 0.25 + (depth + round_up) / cone + g.cell;
    let reach = (tool.head_radius / g.cell).ceil() as isize;
    let stride = (reach / 12).max(1) as usize;
    let ok = |i: usize, j: usize, mask: &[bool]| -> bool {
        let h = g.h[j * g.nx + i];
        if !(h.is_finite() && h > base + depth) {
            return false;
        }
        let mut s: f64 = 0.0;
        for (a, b) in [(1isize, 0isize), (-1, 0), (0, 1), (0, -1)] {
            let (x, y) = (i as isize + a, j as isize + b);
            if x >= 0 && y >= 0 && x < g.nx as isize && y < g.ny as isize {
                let q = g.h[y as usize * g.nx + x as usize];
                if q.is_finite() {
                    s = s.max((q - h).abs() / g.cell);
                }
            }
        }
        if s > slope {
            return false;
        }
        // Tool clearance against the finished part: dense near the nozzle, sparse under the head.
        let near = (tool.nozzle_radius / g.cell).ceil() as isize + 1;
        let test = |a: isize, b: isize| -> bool {
            let (x, y) = (i as isize + a, j as isize + b);
            if x < 0 || y < 0 || x >= g.nx as isize || y >= g.ny as isize {
                return true;
            }
            let r = (a as f64).hypot(b as f64) * g.cell;
            let k = y as usize * g.nx + x as usize;
            // When the lowest shell prints, everything outside the shell area already
            // stands at full height; inside, the body may exceed its floor by one layer.
            // Closer than the rim, the taper takes care of it.
            let ahead = if r < rim { 0.0 } else if mask[k] { dz } else { depth + round_up };
            let brush = r.min(1.0) * slope * if r < rim { 1.0 } else { 0.0 };
            g.h[k] - h + ahead <= tool.clearance(r) + brush
        };
        for b in -near..=near {
            for a in -near..=near {
                if !test(a, b) {
                    return false;
                }
            }
        }
        (-reach..=reach).step_by(stride).all(|b| (-reach..=reach).step_by(stride).all(|a| test(a, b)))
    };
    use rayon::prelude::*;
    // Each excluded cell becomes a taller obstacle for its neighbours, so repeat until stable.
    let mut mask = vec![true; g.h.len()];
    loop {
        let next: Vec<bool> = (0..g.h.len()).into_par_iter().map(|k| mask[k] && ok(k % g.nx, k / g.nx, &mask)).collect();
        if next == mask {
            break;
        }
        mask = next;
    }
    let mask: Vec<f64> = mask.into_iter().map(|m| if m { 1.0 } else { -1.0 }).collect();
    let r = level_region_grid(&Grid { h: mask, ..g.clone() });
    // Flat tops gain nothing from curved shells; keep islands that really slope.
    // The mask follows grid cells; round it off so walls along its edge stay smooth.
    // Shrinking only, because the area outside is not reachable.
    let r = opening(&r, (3.0 * g.cell).max(1.0));
    let r = offset_round(&offset_round(&r, -2.0), 1.5);
    let r: Region = r.iter().map(|p| simplify(p, 0.05, true)).filter(|p| p.len() > 2).collect();
    let r: Region = islands(&r)
        .into_iter()
        .filter(|isl| {
            let b = BBox2::of(isl);
            let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
            for p in level_probe(b, g.cell * 2.0) {
                if contains(isl, p) {
                    let h = g.at(p);
                    if h.is_finite() {
                        lo = lo.min(h);
                        hi = hi.max(h);
                    }
                }
            }
            hi - lo > 0.15
        })
        .flatten()
        .collect();
    let inside: Vec<bool> = (0..g.h.len()).into_par_iter().map(|k| contains(&r, g.pos(k % g.nx, k / g.nx))).collect();
    let n = (rim / g.cell).ceil() as isize;
    let taper = |k: usize| -> f64 {
        let (i, j) = ((k % g.nx) as isize, (k / g.nx) as isize);
        let mut d = depth;
        if !inside[k] {
            return d;
        }
        for b in -n..=n {
            for a in -n..=n {
                let (x, y) = (i + a, j + b);
                if x < 0 || y < 0 || x >= g.nx as isize || y >= g.ny as isize {
                    continue;
                }
                let q = y as usize * g.nx + x as usize;
                let dist = ((a as f64).hypot(b as f64) - 0.5) * g.cell;
                if !inside[q] && g.h[q].is_finite() && dist < rim {
                    d = d.min((dist - tool.tip_radius - 0.25).max(0.0) * cone + g.h[k] - g.h[q] - round_up);
                }
            }
        }
        d.max(0.0)
    };
    let h: Vec<f64> = (0..g.h.len()).into_par_iter().map(taper).collect();
    let mut d = Grid { h: h.clone(), ..g.clone() };
    d.smooth(3);
    // Smoothing may only make the pocket shallower.
    d.h.iter_mut().zip(h).for_each(|(a, b)| *a = a.min(b));
    (r, d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::shapes;

    #[test]
    fn curved_layers_conserve_volume() {
        let m = shapes::cuboid(30.0, 20.0, 12.0);
        for mode in [FieldMode::Tilt, FieldMode::Wave, FieldMode::Cone] {
            let spec = FieldSpec { mode, angle: 8.0, ..Default::default() };
            let f = Field::build(&spec, &m, &ToolShape::default(), 0.6, 0.6, 0, 0.2);
            let ls = f.layers(&m, 0.2, &|_| 0.2);
            for p in [p2(1.0, 1.0), p2(15.0, 10.0), p2(29.0, 3.0), p2(7.3, 18.0)] {
                let sum: f64 = ls.iter().map(|l| f.local(l, p).th).sum();
                assert!((sum - 12.0).abs() < 0.07, "{mode:?} at {p:?}: {sum}");
            }
        }
    }
    #[test]
    fn tilt_is_limited_by_nozzle_height_on_large_parts() {
        let tool = ToolShape::default();
        let spec = FieldSpec { mode: FieldMode::Tilt, angle: 20.0, ..Default::default() };
        let small = Field::build(&spec, &shapes::cuboid(8., 8., 8.), &tool, 0.6, 0.0, 0, 0.2);
        let large = Field::build(&spec, &shapes::cuboid(40., 40., 8.), &tool, 0.6, 0.0, 0, 0.2);
        assert!(small.max_slope_deg > 18.0);
        assert!(large.max_slope_deg < 6.5, "{}", large.max_slope_deg);
    }
    #[test]
    fn dome_gets_a_shell() {
        let m = shapes::dome(40.0, 6.0, 3.0);
        let spec = FieldSpec { mode: FieldMode::TopSurface, ..Default::default() };
        let f = Field::build(&spec, &m, &ToolShape::default(), 0.6, 0.0, 4, 0.2);
        let r = &f.shell.as_ref().unwrap().region;
        assert!(area(r) > 1000.0, "{}", area(r));
        let ls = f.layers(&m, 0.2, &|_| 0.2);
        let bb = BBox2 { min: p2(0., 0.), max: p2(40., 40.) };
        for p in [p2(20., 20.), p2(12., 20.), p2(25., 28.)] {
            let sum: f64 = ls
                .iter()
                .filter(|l| l.zeta - l.dz * 0.5 < f.g(p) || l.curved)
                .filter(|l| f.window(l, bb).is_none_or(|w| contains(&w, p)))
                .map(|l| f.local(l, p).th)
                .sum();
            assert!((sum - f.g(p)).abs() < 0.08, "{sum} vs {}", f.g(p));
        }
    }
    #[test]
    fn marching_squares_half_plane_is_exact() {
        let b = BBox2 { min: p2(0., 0.), max: p2(10., 10.) };
        let r = intersect(&level_region(b.grown(1.0), 0.7, |p| p.x + p.y - 10.0), &[b.rect()]);
        assert!((area(&r) - 50.0).abs() < 0.1, "{}", area(&r));
    }
}
