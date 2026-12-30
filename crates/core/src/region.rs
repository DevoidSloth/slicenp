//! Per-object settings and modifiers: parts of a model with their own settings,
//! filament, supports or seams.

use crate::field::{level_region, Field, Layer};
use crate::geom::*;
use crate::mesh::{Mesh, V3};
use crate::plan::Widths;
use crate::profiles::Raw;
use crate::settings::Process;
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Mutex;

/// Coordinates are plate coordinates inside a `Job`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Volume {
    Height { from: f64, to: f64 },
    Box { min: V3, max: V3 },
    Cylinder { center: V3, radius: f64, height: f64 },
    Sphere { center: V3, radius: f64 },
    /// Painted triangles of the object.
    Facets { triangles: Vec<u32> },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Purpose {
    #[default]
    Settings,
    SupportEnforcer,
    SupportBlocker,
    SeamEnforcer,
    SeamBlocker,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Modifier {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub purpose: Purpose,
    pub volume: Volume,
    #[serde(default)]
    pub settings: Raw,
    #[serde(default)]
    pub slot: Option<u8>,
}

/// Settings that shape walls; changing one gives the region its own walls.
const WALLS: [&str; 21] = [
    "wall_loops", "wall_sequence", "brick_layers", "alternate_extra_wall", "only_one_wall_top", "detect_thin_wall", "outer_wall_line_width", "inner_wall_line_width", "line_width",
    "fuzzy_skin", "fuzzy_skin_thickness", "fuzzy_skin_point_distance", "outer_wall_speed", "inner_wall_speed", "small_perimeter_speed", "seam_position", "print_flow_ratio", "outer_wall_acceleration",
    "inner_wall_acceleration", "enable_overhang_speed", "gap_infill_speed",
];
/// Settings that only affect what is inside the walls.
const FILLS: [&str; 33] = [
    "sparse_infill_density", "sparse_infill_pattern", "infill_wall_overlap", "infill_direction", "minimum_sparse_infill_area", "infill_anchor", "top_shell_layers", "top_shell_thickness", "bottom_shell_layers",
    "bottom_shell_thickness", "top_surface_pattern", "bottom_surface_pattern", "internal_solid_infill_pattern", "ironing_type", "ironing_flow", "ironing_spacing", "ironing_speed",
    "top_solid_infill_flow_ratio", "bottom_solid_infill_flow_ratio", "bridge_flow", "bridge_speed", "sparse_infill_speed", "internal_solid_infill_speed", "top_surface_speed", "top_surface_line_width",
    "sparse_infill_line_width", "internal_solid_infill_line_width", "top_surface_acceleration", "sparse_infill_acceleration", "speed_factor", "overhang_2_4_speed", "overhang_3_4_speed", "overhang_4_4_speed",
];

/// Keys that may differ inside one print.
pub fn local_keys() -> Vec<&'static str> {
    WALLS.iter().chain(&FILLS).copied().chain(["enable_support"]).collect()
}
pub fn check(s: &Raw, object: bool) -> Result<()> {
    for (k, v) in s {
        let known = WALLS.contains(&k.as_str()) || FILLS.contains(&k.as_str()) || (object && k == "enable_support");
        if !known {
            return Err(Error::Config(format!("'{k}' applies to the whole print and cannot be set for one object or region.")));
        }
        if !Process::default().set(k, v) {
            return Err(Error::Config(format!("Setting '{k}' does not accept {v}.")));
        }
    }
    Ok(())
}
pub fn splits_walls(m: &Modifier) -> bool {
    m.slot.is_some() || m.settings.keys().any(|k| WALLS.contains(&k.as_str()) || k == "speed_factor")
}

pub struct Style {
    pub ps: Process,
    pub wd: Widths,
}

/// All combinations of settings in use; index 0 is the print's own.
pub struct Styles {
    nozzle: f64,
    list: Mutex<(Vec<Style>, HashMap<(usize, usize), usize>)>,
}
impl Styles {
    pub fn new(ps: &Process, nozzle: f64) -> Styles {
        Styles { nozzle, list: Mutex::new((vec![Style { ps: ps.clone(), wd: Widths::new(ps, nozzle) }], HashMap::new())) }
    }
    /// Style `base` changed by `s`; `key` identifies the source of `s`.
    pub fn derive(&self, base: usize, key: usize, s: &Raw) -> usize {
        if s.is_empty() {
            return base;
        }
        let mut l = self.list.lock().unwrap();
        if let Some(&k) = l.1.get(&(base, key)) {
            return k;
        }
        let mut ps = l.0[base].ps.clone();
        ps.apply(s);
        let k = l.0.len();
        l.0.push(Style { wd: Widths::new(&ps, self.nozzle), ps });
        l.1.insert((base, key), k);
        k
    }
    pub fn finish(self) -> Vec<Style> {
        self.list.into_inner().unwrap().0
    }
}

/// Area of `v` in every layer, measured in the middle of the layer.
pub fn areas(v: &Volume, mesh: &Mesh, field: &Field, layers: &[Layer], bb: BBox2) -> Vec<Region> {
    use rayon::prelude::*;
    if let Volume::Facets { triangles } = v {
        return facets(triangles, mesh, field, layers);
    }
    let bb = bb.grown(2.0);
    // Positive inside.
    let f = |p: P2, z: f64| match v {
        Volume::Height { from, to } => (z - from).min(to - z),
        Volume::Box { min, max } => (p.x - min[0]).min(max[0] - p.x).min(p.y - min[1]).min(max[1] - p.y).min(z - min[2]).min(max[2] - z),
        Volume::Cylinder { center: c, radius, height } => (radius - p.dist(p2(c[0], c[1]))).min(z - c[2]).min(c[2] + height - z),
        Volume::Sphere { center: c, radius } => radius - ((p.x - c[0]).powi(2) + (p.y - c[1]).powi(2) + (z - c[2]).powi(2)).sqrt(),
        Volume::Facets { .. } => -1.0,
    };
    let circle = |c: P2, r: f64| -> Region { vec![(0..96).map(|k| c + p2(r, 0.0).rot(k as f64 * std::f64::consts::TAU / 96.0)).collect()] };
    layers
        .par_iter()
        .map(|l| {
            let z = l.zeta - l.dz * 0.5;
            if l.curved {
                let cell = (bb.size().x.max(bb.size().y) / 250.0).clamp(0.2, 1.0);
                return level_region(bb, cell, |p| f(p, z + field.g(p)));
            }
            match v {
                Volume::Height { from, to } if z > *from && z < *to => vec![bb.rect()],
                Volume::Box { min, max } if z > min[2] && z < max[2] => vec![BBox2 { min: p2(min[0], min[1]), max: p2(max[0], max[1]) }.rect()],
                Volume::Cylinder { center: c, radius, height } if z > c[2] && z < c[2] + height => circle(p2(c[0], c[1]), *radius),
                Volume::Sphere { center: c, radius } if (z - c[2]).abs() < *radius => circle(p2(c[0], c[1]), (radius * radius - (z - c[2]).powi(2)).sqrt()),
                _ => vec![],
            }
        })
        .collect()
}

/// Footprint of each painted facet within the layers it passes through.
fn facets(tris: &[u32], mesh: &Mesh, field: &Field, layers: &[Layer]) -> Vec<Region> {
    use rayon::prelude::*;
    const REACH: f64 = 0.4;
    layers
        .par_iter()
        .map(|l| {
            let (lo, hi) = (l.zeta - 1.5 * l.dz, l.zeta + 0.5 * l.dz);
            let mut out: Region = vec![];
            for t in tris.iter().filter_map(|&k| mesh.t.get(k as usize)) {
                let p: Vec<V3> = mesh.tri(t).iter().map(|v| if l.curved { [v[0], v[1], v[2] - field.g(p2(v[0], v[1]))] } else { *v }).collect();
                let q = slab(slab(p, lo, 1.0), hi, -1.0);
                if q.len() > 1 {
                    let mut e: Path = q.iter().map(|v| p2(v[0], v[1])).collect();
                    if ring_area(&e).abs() > 0.01 {
                        out.push(if ring_area(&e) < 0.0 { e.iter().rev().copied().collect() } else { e.clone() });
                    }
                    e.push(e[0]);
                    out.extend(stroke(&[e], REACH));
                }
            }
            union_all(&out)
        })
        .collect()
}
/// Part of a polygon with `(z - h) * s >= 0`.
fn slab(p: Vec<V3>, h: f64, s: f64) -> Vec<V3> {
    let mut out = vec![];
    for i in 0..p.len() {
        let (a, b) = (p[i], p[(i + 1) % p.len()]);
        let (da, db) = ((a[2] - h) * s, (b[2] - h) * s);
        if da >= 0.0 {
            out.push(a);
        }
        if (da >= 0.0) != (db >= 0.0) {
            let t = da / (da - db);
            out.push(std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t));
        }
    }
    out
}
