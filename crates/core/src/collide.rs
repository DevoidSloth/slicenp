//! Height map of deposited material, and a replay of the finished toolpath
//! against the toolhead shape.

use crate::field::ToolShape;
use crate::gcode::{Cmd, Move};
use crate::geom::*;
use serde::Serialize;

/// Highest deposited point per cell, with a coarse max-pyramid level.
pub struct HMap {
    o: P2,
    cell: f64,
    nx: usize,
    ny: usize,
    h: Vec<f32>,
    coarse: Vec<f32>,
    cx: usize,
    pub top: f64,
}
const K: usize = 8;

impl HMap {
    pub fn new(b: BBox2, cell: f64) -> HMap {
        let b = b.grown(cell * 2.0);
        let nx = ((b.size().x / cell).ceil() as usize + 1).div_ceil(K) * K;
        let ny = ((b.size().y / cell).ceil() as usize + 1).div_ceil(K) * K;
        HMap { o: b.min, cell, nx, ny, h: vec![0.0; nx * ny], coarse: vec![0.0; (nx / K) * (ny / K)], cx: nx / K, top: 0.0 }
    }
    fn range(&self, lo: f64, hi: f64, o: f64, n: usize, c: f64) -> std::ops::Range<usize> {
        let a = ((lo - o) / c).floor().clamp(0.0, n as f64) as usize;
        let b = (((hi - o) / c).floor() + 1.0).clamp(0.0, n as f64) as usize;
        a..b.max(a)
    }
    /// Raises cells within `r` of `p` to at least `z`.
    pub fn stamp(&mut self, p: P2, r: f64, z: f64) {
        self.top = self.top.max(z);
        let r = r.max(self.cell * 0.5);
        for j in self.range(p.y - r, p.y + r, self.o.y, self.ny, self.cell) {
            for i in self.range(p.x - r, p.x + r, self.o.x, self.nx, self.cell) {
                let k = j * self.nx + i;
                if (z as f32) > self.h[k] {
                    self.h[k] = z as f32;
                    let c = &mut self.coarse[(j / K) * self.cx + i / K];
                    *c = c.max(z as f32);
                }
            }
        }
    }
    pub fn line(&mut self, a: [f64; 3], b: [f64; 3], w: f64) {
        let (p, q) = (p2(a[0], a[1]), p2(b[0], b[1]));
        let n = (p.dist(q) / self.cell).ceil().max(1.0) as usize;
        (0..=n).for_each(|i| {
            let t = i as f64 / n as f64;
            self.stamp(p.lerp(q, t), w * 0.5, a[2] + (b[2] - a[2]) * t);
        });
    }
    /// Highest material within `r` of the segment.
    pub fn max_along(&self, a: P2, b: P2, r: f64) -> f64 {
        let n = (a.dist(b) / r.max(self.cell)).ceil().max(1.0) as usize;
        let mut m = 0f32;
        for k in 0..=n {
            let p = a.lerp(b, k as f64 / n as f64);
            for j in self.range(p.y - r, p.y + r, self.o.y, self.ny, self.cell) {
                for i in self.range(p.x - r, p.x + r, self.o.x, self.nx, self.cell) {
                    m = m.max(self.h[j * self.nx + i]);
                }
            }
        }
        m as f64
    }
    /// How far material reaches into the tool standing at `p`, beyond `slack`.
    pub fn hit(&self, p: P2, z: f64, t: &ToolShape, slack: f64) -> Option<f64> {
        if self.top <= z + slack {
            return None;
        }
        let mut worst = 0.0f64;
        let mut test = |q: P2, h: f32, half: f64| {
            // Nearest possible distance gives the least clearance; shrink by half a cell only.
            let r = (q.dist(p) - half).max(0.0);
            worst = worst.max(h as f64 - z - t.clearance(r) - slack);
        };
        let r = t.nozzle_radius;
        for j in self.range(p.y - r, p.y + r, self.o.y, self.ny, self.cell) {
            for i in self.range(p.x - r, p.x + r, self.o.x, self.nx, self.cell) {
                let q = self.o + p2((i as f64 + 0.5) * self.cell, (j as f64 + 0.5) * self.cell);
                if q.dist(p) <= r {
                    test(q, self.h[j * self.nx + i], 0.0);
                }
            }
        }
        if self.top > z + t.nozzle_height + slack {
            let c = self.cell * K as f64;
            let r = t.head_radius;
            for j in self.range(p.y - r, p.y + r, self.o.y, self.ny / K, c) {
                for i in self.range(p.x - r, p.x + r, self.o.x, self.cx, c) {
                    let q = self.o + p2((i as f64 + 0.5) * c, (j as f64 + 0.5) * c);
                    let h = self.coarse[j * self.cx + i];
                    if h as f64 > z + t.nozzle_height + slack && q.dist(p) <= r {
                        test(q, h, 0.0);
                    }
                }
            }
        }
        (worst > 0.0).then_some(worst)
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Collision {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    /// Overlap between tool and material, mm.
    pub depth: f64,
    pub layer: u32,
}

const CELL: f64 = 0.25;

/// Overlap that is not a collision. The flat tip always brushes the uphill neighbour on a
/// slope. Allow that, plus the grid's own error, so only contact with the cone, body or
/// head is reported.
pub fn tolerance(tool: &ToolShape, layer_h: f64, slope_deg: f64) -> f64 {
    layer_h * 0.75 + (tool.tip_radius + CELL + 0.1) * slope_deg.to_radians().tan() + 0.02
}

/// Replays every move. Returns the worst collision of each affected area, deepest first.
pub fn verify(cmds: &[Cmd], start: [f64; 3], b: BBox2, tool: &ToolShape, layer_h: f64, slope_deg: f64) -> Vec<Collision> {
    let mut m = HMap::new(b, CELL);
    let slack = tolerance(tool, layer_h, slope_deg);
    let mut pos = start;
    let mut found: std::collections::HashMap<(i64, i64, i64), Collision> = Default::default();
    for c in cmds {
        let Cmd::Move(Move { to, e, w, layer, .. }) = c else { continue };
        let (p, q) = (p2(pos[0], pos[1]), p2(to[0], to[1]));
        let l = p.dist(q);
        let n = (l / 0.8).ceil().max(1.0) as usize;
        for i in 1..=n {
            let t = i as f64 / n as f64;
            let z = pos[2] + (to[2] - pos[2]) * t;
            let pt = p.lerp(q, t);
            if let Some(d) = m.hit(pt, z, tool, slack) {
                let k = ((pt.x / 5.0) as i64, (pt.y / 5.0) as i64, (z / 2.0) as i64);
                let c = Collision { x: pt.x, y: pt.y, z, depth: d, layer: *layer };
                found.entry(k).and_modify(|o| if o.depth < d { *o = c.clone() }).or_insert(c);
            }
        }
        if *e > 0.0 && *w > 0.0 {
            m.line(pos, *to, *w as f64);
        }
        pos = *to;
    }
    let mut v: Vec<Collision> = found.into_values().collect();
    v.sort_by(|a, b| b.depth.total_cmp(&a.depth).then(a.z.total_cmp(&b.z)).then(a.x.total_cmp(&b.x)));
    v.truncate(500);
    v
}
