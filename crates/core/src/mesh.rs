//! Triangle meshes: STL / OBJ / 3MF import, validation, transforms, refinement.

use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{Cursor, Read};

pub type V3 = [f64; 3];

pub fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
pub fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn normalize(a: V3) -> V3 {
    let l = dot(a, a).sqrt();
    if l > 1e-15 { [a[0] / l, a[1] / l, a[2] / l] } else { [0.0, 0.0, 1.0] }
}

#[derive(Clone, Debug, Default)]
pub struct Mesh {
    pub v: Vec<V3>,
    pub t: Vec<[u32; 3]>,
    /// Filament slot per triangle: 0 = inherit from the object, n = slot n.
    pub paint: Vec<u8>,
}

/// One importable part. 3MF files can hold several, each with its own slot.
#[derive(Clone, Debug)]
pub struct Part {
    pub name: String,
    pub mesh: Mesh,
    pub slot: Option<u8>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MeshInfo {
    pub triangles: usize,
    pub size: V3,
    pub min: V3,
    pub max: V3,
    pub volume_mm3: f64,
    pub open_edges: usize,
    pub nonmanifold_edges: usize,
    pub watertight: bool,
}

fn bad(m: impl Into<String>) -> Error {
    Error::Mesh(m.into())
}

impl Mesh {
    pub fn from_triangles(tris: impl IntoIterator<Item = [V3; 3]>) -> Mesh {
        let mut m = Mesh::default();
        let mut map: HashMap<[i64; 3], u32> = HashMap::new();
        for tri in tris {
            let idx = tri.map(|p| {
                let k = p.map(|c| (c * 1e5).round() as i64);
                *map.entry(k).or_insert_with(|| {
                    m.v.push(p);
                    (m.v.len() - 1) as u32
                })
            });
            if idx[0] != idx[1] && idx[1] != idx[2] && idx[0] != idx[2] {
                m.t.push(idx);
            }
        }
        m.paint = vec![0; m.t.len()];
        m
    }
    pub fn bounds(&self) -> (V3, V3) {
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for p in &self.v {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        (lo, hi)
    }
    pub fn volume(&self) -> f64 {
        self.t.iter().map(|t| self.tri(t)).map(|[a, b, c]| dot(a, cross(b, c)) / 6.0).sum()
    }
    pub fn tri(&self, t: &[u32; 3]) -> [V3; 3] {
        t.map(|i| self.v[i as usize])
    }
    pub fn info(&self) -> MeshInfo {
        let (min, max) = self.bounds();
        let mut e: HashMap<(u32, u32), (i32, i32)> = HashMap::new();
        for t in &self.t {
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                let s = e.entry((a.min(b), a.max(b))).or_default();
                if a < b { s.0 += 1 } else { s.1 += 1 }
            }
        }
        let open = e.values().filter(|c| c.0 + c.1 == 1).count();
        let nm = e.values().filter(|c| c.0 + c.1 != 1 && c.0 != c.1).count();
        MeshInfo {
            triangles: self.t.len(),
            size: sub(max, min),
            min,
            max,
            volume_mm3: self.volume(),
            open_edges: open,
            nonmanifold_edges: nm,
            watertight: open == 0 && nm == 0,
        }
    }
    pub fn map(&mut self, f: impl Fn(V3) -> V3) {
        self.v.iter_mut().for_each(|p| *p = f(*p));
    }
    /// Applies a row-major 3x4 affine matrix; mirrors keep outward normals.
    pub fn transform(&mut self, m: &[f64; 12]) {
        self.map(|p| {
            std::array::from_fn(|r| m[r * 4] * p[0] + m[r * 4 + 1] * p[1] + m[r * 4 + 2] * p[2] + m[r * 4 + 3])
        });
        let det = dot([m[0], m[1], m[2]], cross([m[4], m[5], m[6]], [m[8], m[9], m[10]]));
        if det < 0.0 {
            self.t.iter_mut().for_each(|t| t.swap(1, 2));
        }
    }
    /// Moves the mesh so its XY centre is at `c` and it rests on z = 0.
    pub fn place(&mut self, c: [f64; 2]) {
        let (lo, hi) = self.bounds();
        let d = [c[0] - (lo[0] + hi[0]) * 0.5, c[1] - (lo[1] + hi[1]) * 0.5, -lo[2]];
        self.map(|p| [p[0] + d[0], p[1] + d[1], p[2] + d[2]]);
    }
    pub fn append(&mut self, o: &Mesh) {
        let b = self.v.len() as u32;
        self.v.extend(&o.v);
        self.t.extend(o.t.iter().map(|t| t.map(|i| i + b)));
        self.paint.extend(&o.paint);
    }
    /// Splits edges longer than `max_len` in XY so a curved field is followed
    /// closely. Splitting is decided per edge, so neighbours stay watertight.
    pub fn refine(&self, max_len: f64) -> Mesh {
        let mut m = self.clone();
        for _ in 0..14 {
            let mut mid: HashMap<(u32, u32), u32> = HashMap::new();
            let mut nt = Vec::with_capacity(m.t.len() * 2);
            let mut np = Vec::with_capacity(m.t.len() * 2);
            let mut split = false;
            for ti in 0..m.t.len() {
                let t = m.t[ti];
                let mut mm = [u32::MAX; 3];
                for k in 0..3 {
                    let (a, b) = (t[k], t[(k + 1) % 3]);
                    let (pa, pb) = (m.v[a as usize], m.v[b as usize]);
                    if (pa[0] - pb[0]).hypot(pa[1] - pb[1]) > max_len {
                        split = true;
                        mm[k] = *mid.entry((a.min(b), a.max(b))).or_insert_with(|| {
                            m.v.push(std::array::from_fn(|i| (pa[i] + pb[i]) * 0.5));
                            (m.v.len() - 1) as u32
                        });
                    }
                }
                let n = mm.iter().filter(|&&x| x != u32::MAX).count();
                let before = nt.len();
                match n {
                    0 => nt.push(t),
                    3 => nt.extend([[t[0], mm[0], mm[2]], [mm[0], t[1], mm[1]], [mm[2], mm[1], t[2]], mm]),
                    1 => {
                        let k = mm.iter().position(|&x| x != u32::MAX).unwrap();
                        let (a, b, c) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
                        nt.extend([[a, mm[k], c], [mm[k], b, c]]);
                    }
                    _ => {
                        let k = mm.iter().position(|&x| x == u32::MAX).unwrap();
                        let (a, b, c) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
                        let (bc, ca) = (mm[(k + 1) % 3], mm[(k + 2) % 3]);
                        nt.extend([[bc, c, ca], [a, b, bc], [a, bc, ca]]);
                    }
                }
                np.extend(std::iter::repeat_n(m.paint[ti], nt.len() - before));
            }
            m.t = nt;
            m.paint = np;
            if !split || m.t.len() > 6_000_000 {
                break;
            }
        }
        m
    }
    pub fn to_stl(&self) -> Vec<u8> {
        let mut o = vec![0u8; 80];
        o.extend((self.t.len() as u32).to_le_bytes());
        for t in &self.t {
            let [a, b, c] = self.tri(t);
            let n = normalize(cross(sub(b, a), sub(c, a)));
            for p in [n, a, b, c] {
                p.iter().for_each(|&x| o.extend((x as f32).to_le_bytes()));
            }
            o.extend([0, 0]);
        }
        o
    }
}

pub fn load(name: &str, data: &[u8]) -> Result<Vec<Part>> {
    let lower = name.to_lowercase();
    let stem = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let stem = stem.rsplit_once('.').map_or(stem, |x| x.0).to_string();
    let mut parts = if lower.ends_with(".stl") {
        vec![Part { name: stem, mesh: load_stl(data)?, slot: None }]
    } else if lower.ends_with(".obj") {
        vec![Part { name: stem, mesh: load_obj(data)?, slot: None }]
    } else if lower.ends_with(".3mf") {
        load_3mf(data)?
    } else {
        return Err(bad("Unsupported file type. Use STL, OBJ or 3MF."));
    };
    parts.retain(|p| !p.mesh.t.is_empty());
    if parts.is_empty() {
        return Err(bad("The file contains no triangles."));
    }
    for p in &mut parts {
        if p.mesh.v.iter().flatten().any(|c| !c.is_finite()) {
            return Err(bad("The mesh contains invalid (non-finite) coordinates."));
        }
        if p.mesh.volume() < 0.0 {
            p.mesh.t.iter_mut().for_each(|t| t.swap(1, 2));
        }
    }
    Ok(parts)
}

fn load_stl(d: &[u8]) -> Result<Mesh> {
    if d.len() >= 84 {
        let n = u32::from_le_bytes(d[80..84].try_into().unwrap()) as usize;
        if n.checked_mul(50).and_then(|x| x.checked_add(84)).is_some_and(|x| x <= d.len()) && (n > 0 || !d.starts_with(b"solid")) {
            let f = |o: usize| f32::from_le_bytes(d[o..o + 4].try_into().unwrap()) as f64;
            return Ok(Mesh::from_triangles((0..n).map(|i| {
                let b = 84 + i * 50 + 12;
                std::array::from_fn(|v| std::array::from_fn(|k| f(b + v * 12 + k * 4)))
            })));
        }
    }
    let s = String::from_utf8_lossy(d);
    let mut pts: Vec<V3> = vec![];
    for l in s.lines() {
        let mut w = l.split_whitespace();
        if w.next() == Some("vertex") {
            let c: Vec<f64> = w.filter_map(|x| x.parse().ok()).collect();
            if c.len() != 3 {
                return Err(bad("Malformed vertex in ASCII STL."));
            }
            pts.push([c[0], c[1], c[2]]);
        }
    }
    if pts.is_empty() {
        return Err(bad("Not a valid STL file (truncated or empty)."));
    }
    Ok(Mesh::from_triangles(pts.chunks_exact(3).map(|c| [c[0], c[1], c[2]])))
}

fn load_obj(d: &[u8]) -> Result<Mesh> {
    let s = String::from_utf8_lossy(d);
    let mut v: Vec<V3> = vec![];
    let mut tris = vec![];
    for l in s.lines() {
        let mut w = l.split_whitespace();
        match w.next() {
            Some("v") => {
                let c: Vec<f64> = w.take(3).filter_map(|x| x.parse().ok()).collect();
                if c.len() != 3 {
                    return Err(bad("Malformed vertex in OBJ."));
                }
                v.push([c[0], c[1], c[2]]);
            }
            Some("f") => {
                let mut f = vec![];
                for x in w {
                    let i: i64 = x.split('/').next().unwrap_or("").parse().map_err(|_| bad("Malformed face in OBJ."))?;
                    let i = if i < 0 { v.len() as i64 + i } else { i - 1 };
                    f.push(*v.get(i as usize).ok_or_else(|| bad("OBJ face refers to a missing vertex."))?);
                }
                (1..f.len().saturating_sub(1)).for_each(|k| tris.push([f[0], f[k], f[k + 1]]));
            }
            _ => {}
        }
    }
    Ok(Mesh::from_triangles(tris))
}

const IDENTITY: [f64; 12] = [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0.];

/// 3MF stores a 4x3 column-vector matrix; convert to our row-major 3x4.
fn matrix(s: &str) -> Result<[f64; 12]> {
    let m: Vec<f64> = s.split_whitespace().filter_map(|x| x.parse().ok()).collect();
    if m.len() != 12 {
        return Err(bad("Malformed transform in 3MF."));
    }
    Ok(std::array::from_fn(|i| m[(i % 4) * 3 + i / 4]))
}
fn compose(a: &[f64; 12], b: &[f64; 12]) -> [f64; 12] {
    std::array::from_fn(|i| {
        let (r, c) = (i / 4, i % 4);
        (0..3).map(|k| a[r * 4 + k] * b[k * 4 + c]).sum::<f64>() + if c == 3 { a[r * 4 + 3] } else { 0.0 }
    })
}

#[derive(Default)]
struct Obj3mf {
    name: String,
    mesh: Mesh,
    comps: Vec<(String, String, [f64; 12])>,
}

fn load_3mf(d: &[u8]) -> Result<Vec<Part>> {
    use quick_xml::events::Event;
    let mut z = zip::ZipArchive::new(Cursor::new(d)).map_err(|e| bad(format!("Not a valid 3MF: {e}")))?;
    let names: Vec<String> = z.file_names().map(String::from).collect();
    let mut objs: HashMap<(String, String), Obj3mf> = HashMap::new();
    let mut build: Vec<(String, String, [f64; 12])> = vec![];
    let mut slots: HashMap<String, u8> = HashMap::new();
    for n in names {
        let model = n.to_lowercase().ends_with(".model");
        let settings = n.ends_with("model_settings.config");
        if !model && !settings {
            continue;
        }
        let mut s = String::new();
        // Bound decompression so a crafted archive cannot exhaust memory.
        z.by_name(&n).map_err(|e| bad(e.to_string()))?.take(2 << 30).read_to_string(&mut s).map_err(|e| bad(e.to_string()))?;
        let path = format!("/{}", n.trim_start_matches('/'));
        let mut r = quick_xml::Reader::from_str(&s);
        let mut cur: Option<(String, Obj3mf)> = None;
        let mut unit = 1.0;
        let mut set_id = String::new();
        loop {
            match r.read_event().map_err(|e| bad(format!("3MF XML error: {e}")))? {
                Event::Eof => break,
                Event::Start(e) | Event::Empty(e) => {
                    let at: HashMap<String, String> = e
                        .attributes()
                        .flatten()
                        .map(|a| {
                            let k = String::from_utf8_lossy(a.key.local_name().as_ref()).into_owned();
                            (k, a.unescape_value().unwrap_or_default().into_owned())
                        })
                        .collect();
                    let g = |k: &str| at.get(k).cloned().unwrap_or_default();
                    let num = |k: &str| g(k).parse::<f64>().map_err(|_| bad("Malformed number in 3MF."));
                    let idx = |k: &str| g(k).parse::<u32>().map_err(|_| bad("Malformed index in 3MF."));
                    let tf = || at.get("transform").map_or(Ok(IDENTITY), |t| matrix(t));
                    let p = || at.get("path").cloned().unwrap_or_else(|| path.clone());
                    match e.local_name().as_ref() {
                        b"model" => {
                            unit = match g("unit").as_str() {
                                "micron" => 0.001,
                                "centimeter" => 10.0,
                                "inch" => 25.4,
                                "foot" => 304.8,
                                "meter" => 1000.0,
                                _ => 1.0,
                            }
                        }
                        b"object" if model => cur = Some((g("id"), Obj3mf { name: g("name"), ..Default::default() })),
                        b"vertex" => {
                            if let Some((_, o)) = &mut cur {
                                o.mesh.v.push([num("x")? * unit, num("y")? * unit, num("z")? * unit]);
                            }
                        }
                        b"triangle" => {
                            if let Some((_, o)) = &mut cur {
                                o.mesh.t.push([idx("v1")?, idx("v2")?, idx("v3")?]);
                                // Whole-triangle paint codes "4","8","0C","1C".. = slots 1,2,3,4..
                                let c = at.get("paint_color").or(at.get("mmu_segmentation")).map_or("", |s| s);
                                o.mesh.paint.push(match c {
                                    "4" => 1,
                                    "8" => 2,
                                    s if s.len() == 2 && s.ends_with('C') => u8::from_str_radix(&s[..1], 16).map_or(0, |x| x + 3),
                                    _ => 0,
                                });
                            }
                        }
                        b"component" => {
                            if let Some((_, o)) = &mut cur {
                                o.comps.push((p(), g("objectid"), tf()?));
                            }
                        }
                        b"item" if model => build.push((p(), g("objectid"), tf()?)),
                        b"object" | b"part" if settings => set_id = g("id"),
                        b"metadata" if settings && g("key") == "extruder" => {
                            if let Ok(x) = g("value").parse() {
                                slots.insert(set_id.clone(), x);
                            }
                        }
                        _ => {}
                    }
                }
                Event::End(e) if e.local_name().as_ref() == b"object" => {
                    if let Some((id, o)) = cur.take() {
                        let n = o.mesh.v.len() as u32;
                        if o.mesh.t.iter().flatten().any(|&i| i >= n) {
                            return Err(bad("3MF triangle refers to a missing vertex."));
                        }
                        objs.insert((path.clone(), id), o);
                    }
                }
                _ => {}
            }
        }
    }
    let mut out = vec![];
    for (p, id, t) in &build {
        flatten(&objs, &slots, p, id, t, None, "", 0, &mut out);
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn flatten(
    objs: &HashMap<(String, String), Obj3mf>, slots: &HashMap<String, u8>, path: &str, id: &str, t: &[f64; 12],
    slot: Option<u8>, name: &str, depth: usize, out: &mut Vec<Part>,
) {
    let Some(o) = objs.get(&(path.to_string(), id.to_string())) else { return };
    if depth > 16 {
        return;
    }
    let slot = slots.get(id).copied().or(slot);
    let name = if o.name.is_empty() { name } else { &o.name };
    if !o.mesh.t.is_empty() {
        let mut mesh = o.mesh.clone();
        mesh.transform(t);
        let name = if name.is_empty() { format!("Object {id}") } else { name.to_string() };
        out.push(Part { name, mesh, slot });
    }
    for (p, cid, ct) in &o.comps {
        flatten(objs, slots, p, cid, &compose(t, ct), slot, name, depth + 1, out);
    }
}

/// Procedural solids for tests, demos and the infill study.
pub mod shapes {
    use super::*;
    use std::f64::consts::TAU;

    /// Closed solid over a grid with height `h(x, y)`; flat bottom at z = 0.
    pub fn heightfield(sx: f64, sy: f64, nx: usize, ny: usize, h: impl Fn(f64, f64) -> f64) -> Mesh {
        let p = |i: usize, j: usize, top: bool| -> V3 {
            let (x, y) = (sx * i as f64 / nx as f64, sy * j as f64 / ny as f64);
            [x, y, if top { h(x, y) } else { 0.0 }]
        };
        let mut t = vec![];
        let mut quad = |a: V3, b: V3, c: V3, d: V3| t.extend([[a, b, c], [a, c, d]]);
        for i in 0..nx {
            for j in 0..ny {
                quad(p(i, j, true), p(i + 1, j, true), p(i + 1, j + 1, true), p(i, j + 1, true));
                quad(p(i, j, false), p(i, j + 1, false), p(i + 1, j + 1, false), p(i + 1, j, false));
            }
        }
        for i in 0..nx {
            quad(p(i, 0, false), p(i + 1, 0, false), p(i + 1, 0, true), p(i, 0, true));
            quad(p(i + 1, ny, false), p(i, ny, false), p(i, ny, true), p(i + 1, ny, true));
        }
        for j in 0..ny {
            quad(p(0, j + 1, false), p(0, j, false), p(0, j, true), p(0, j + 1, true));
            quad(p(nx, j, false), p(nx, j + 1, false), p(nx, j + 1, true), p(nx, j, true));
        }
        Mesh::from_triangles(t)
    }
    pub fn cuboid(x: f64, y: f64, z: f64) -> Mesh {
        heightfield(x, y, 1, 1, |_, _| z)
    }
    /// Domed block: a flat base with a smooth crown on top.
    pub fn dome(size: f64, base: f64, rise: f64) -> Mesh {
        heightfield(size, size, 48, 48, |x, y| {
            let r = ((x - size / 2.0).hypot(y - size / 2.0) / (size / 2.0)).min(1.0);
            base + rise * 0.5 * (1.0 + (r * TAU / 2.0).cos())
        })
    }
    /// L-shaped bracket extruded along Y.
    pub fn l_bracket(len: f64, height: f64, width: f64, thick: f64) -> Mesh {
        extrude_y(&[[0., 0.], [len, 0.], [len, thick], [thick, thick], [thick, height], [0., height]], &[[0, 1, 2], [0, 2, 3], [0, 3, 4], [0, 4, 5]], width)
    }
    fn extrude_y(p: &[[f64; 2]], tri: &[[usize; 3]], w: f64) -> Mesh {
        let v = |i: usize, y: f64| -> V3 { [p[i][0], y, p[i][1]] };
        let mut t = vec![];
        for &[a, b, c] in tri {
            t.push([v(a, 0.), v(b, 0.), v(c, 0.)]);
            t.push([v(a, w), v(c, w), v(b, w)]);
        }
        for i in 0..p.len() {
            let j = (i + 1) % p.len();
            t.push([v(i, 0.), v(j, w), v(j, 0.)]);
            t.push([v(i, 0.), v(i, w), v(j, w)]);
        }
        Mesh::from_triangles(t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shapes_are_watertight_and_refine_keeps_them_so() {
        for m in [shapes::cuboid(10., 20., 5.), shapes::dome(30., 5., 4.), shapes::l_bracket(40., 30., 10., 6.)] {
            assert!(m.info().watertight && m.volume() > 0.0, "{:?}", m.info());
            let r = m.refine(1.0);
            assert!(r.info().watertight);
            assert!((r.volume() - m.volume()).abs() < 1e-6 * m.volume());
        }
    }
    #[test]
    fn stl_round_trip() {
        let m = shapes::cuboid(10., 20., 5.);
        let p = load("a.stl", &m.to_stl()).unwrap();
        assert!((p[0].mesh.volume() - 1000.0).abs() < 1e-6);
        assert!(load("a.stl", b"garbage").is_err());
    }
}
