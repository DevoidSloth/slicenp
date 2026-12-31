//! Stateful JSON API shared by the desktop app, the CLI and the MCP server.
//! See docs/architecture.md for the method table.

use crate::gcode::{self, Cmd, Output};
use crate::lines::LineZone;
use crate::geom::*;
use crate::mesh::{self, cross, dot, normalize, sub, Mesh, V3};
use crate::plan::{self, Change, Job, Object, Progress, Role};
use crate::profiles::{Catalog, Preset, Raw};
use crate::user::{self, Kind, Store, UserPreset};
use crate::calibrate;
use crate::send::Host;
use crate::region::{self, Modifier, Volume};
use crate::settings::{Filament, Printer, Process};
use crate::{strength, threemf, Error, Result};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path as FsPath, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Transform {
    /// Centre of the footprint on the plate.
    pub translate: [f64; 2],
    pub rotate: [f64; 3],
    pub scale: [f64; 3],
}
impl Default for Transform {
    fn default() -> Self {
        Transform { translate: [0.0; 2], rotate: [0.0; 3], scale: [1.0; 3] }
    }
}

#[derive(Clone)]
struct Item {
    id: u32,
    name: String,
    slot: u8,
    /// Centred on the origin, before the transform.
    mesh: Arc<Mesh>,
    t: Transform,
    settings: Raw,
    /// Volumes are relative to the object's plate position, z from the bed.
    mods: Vec<Modifier>,
    /// Line plan, relative to the plate position like `mods`. It belongs to the part as
    /// it lies, so turning or scaling the object drops it.
    lines: Vec<LineZone>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Overrides {
    printer: Raw,
    process: Raw,
    filaments: Vec<Raw>,
}

#[derive(Clone, Default)]
struct State {
    printer: String,
    process: String,
    filaments: Vec<String>,
    over: Overrides,
    changes: Vec<Change>,
    /// Loads of the last analysis, reused by "Optimize for strength".
    case: Option<strength::LoadCase>,
    items: Vec<Item>,
    next: u32,
    output: Option<Arc<(Job, Output)>>,
    /// The user's work, set aside while a calibration print is on the plate.
    aside: Option<Box<State>>,
}

pub struct Session {
    catalog: Catalog,
    pub pack_errors: Vec<String>,
    state: Mutex<State>,
    progress: Mutex<(String, f64)>,
    cancel: AtomicBool,
    /// Counts project edits, so a slice that finishes late is not taken for the current one.
    edits: AtomicU64,
    /// One slice or analysis at a time.
    busy: Mutex<()>,
}

fn bad(m: impl Into<String>) -> Error {
    Error::Config(m.into())
}
fn arg<T: serde::de::DeserializeOwned>(p: &Value, k: &str) -> Result<T> {
    opt(p, k)?.ok_or_else(|| bad(format!("Missing parameter '{k}'.")))
}
fn opt<T: serde::de::DeserializeOwned>(p: &Value, k: &str) -> Result<Option<T>> {
    match p.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => serde_json::from_value(v.clone()).map(Some).map_err(|e| bad(format!("Parameter '{k}': {e}"))),
    }
}
fn f32s(it: impl Iterator<Item = f64>) -> String {
    B64.encode(it.flat_map(|x| (x as f32).to_le_bytes()).collect::<Vec<u8>>())
}
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // A panic in one call must not brick the session.
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn rotation(r: &[f64; 3]) -> [[f64; 3]; 3] {
    let (sx, cx) = r[0].to_radians().sin_cos();
    let (sy, cy) = r[1].to_radians().sin_cos();
    let (sz, cz) = r[2].to_radians().sin_cos();
    // Z * Y * X
    [
        [cz * cy, cz * sy * sx - sz * cx, cz * sy * cx + sz * sx],
        [sz * cy, sz * sy * sx + cz * cx, sz * sy * cx - cz * sx],
        [-sy, cy * sx, cy * cx],
    ]
}
fn euler(m: &[[f64; 3]; 3]) -> [f64; 3] {
    let sy = -m[2][0];
    let r = if sy.abs() < 0.999_999 {
        [m[2][1].atan2(m[2][2]), sy.asin(), m[1][0].atan2(m[0][0])]
    } else {
        [0.0, sy.signum() * std::f64::consts::FRAC_PI_2, (-m[0][1]).atan2(m[1][1])]
    };
    r.map(f64::to_degrees)
}
fn mul(a: &[[f64; 3]; 3], b: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum()))
}
/// Rotation that turns unit vector `d` to point straight down.
fn to_down(d: V3) -> [[f64; 3]; 3] {
    let t = [0.0, 0.0, -1.0];
    let v = cross(d, t);
    let c = dot(d, t);
    if c < -0.999_999 {
        return [[1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, -1.0]];
    }
    let k = 1.0 / (1.0 + c);
    let [x, y, z] = v;
    [
        [1.0 - k * (y * y + z * z), k * x * y - z, k * x * z + y],
        [k * x * y + z, 1.0 - k * (x * x + z * z), k * y * z - x],
        [k * x * z - y, k * y * z + x, 1.0 - k * (x * x + y * y)],
    ]
}

fn moved(m: &Modifier, d: [f64; 2]) -> Modifier {
    let mut m = m.clone();
    let add = |c: &mut V3| (c[0], c[1]) = (c[0] + d[0], c[1] + d[1]);
    match &mut m.volume {
        Volume::Box { min, max } => {
            add(min);
            add(max);
        }
        Volume::Cylinder { center, .. } | Volume::Sphere { center, .. } => add(center),
        Volume::Height { .. } | Volume::Facets { .. } => {}
    }
    m
}

fn find(st: &mut State, id: u32) -> Result<&mut Item> {
    st.items.iter_mut().find(|i| i.id == id).ok_or_else(|| bad(format!("There is no object {id}.")))
}

impl Item {
    /// Takes a line plan in plate coordinates.
    fn set_lines(&mut self, l: &[LineZone]) {
        self.lines = l.iter().map(|z| z.moved(self.t.translate.map(|x| -x))).collect();
    }
    fn world(&self) -> Mesh {
        let r = rotation(&self.t.rotate);
        let s = self.t.scale;
        let m: [f64; 12] = std::array::from_fn(|i| if i % 4 == 3 { 0.0 } else { r[i / 4][i % 4] * s[i % 4] });
        let mut w = (*self.mesh).clone();
        w.transform(&m);
        w.place(self.t.translate);
        w
    }
    fn json(&self) -> Value {
        json!({"id": self.id, "name": self.name, "slot": self.slot, "info": self.world().info(), "transform": self.t, "settings": self.settings, "modifiers": self.mods, "lines": self.lines})
    }
}

impl Session {
    pub fn new(pack_dirs: Vec<PathBuf>) -> Session {
        Session::with_user(pack_dirs, None)
    }
    /// `user` is the folder for the user's own presets. Without it they last as long as the session.
    pub fn with_user(pack_dirs: Vec<PathBuf>, user: Option<PathBuf>) -> Session {
        let dirs: Vec<&FsPath> = pack_dirs.iter().map(|p| p.as_path()).collect();
        let (mut catalog, mut pack_errors) = Catalog::load(&dirs);
        if let Some(d) = user {
            let (store, e) = Store::open(d);
            pack_errors.extend(e);
            catalog.user = store.into();
        }
        let s = Session { catalog, pack_errors, state: Default::default(), progress: Default::default(), cancel: AtomicBool::new(false), edits: AtomicU64::new(0), busy: Mutex::new(()) };
        {
            let mut st = lock(&s.state);
            st.next = 1;
            st.printer = "native/Bambu Lab/P1S 0.4".into();
            s.defaults(&mut st, true, true);
        }
        s
    }

    fn defaults(&self, st: &mut State, process: bool, filaments: bool) {
        if process {
            st.process = self.catalog.processes(&st.printer).into_iter().find(|p| p.default).map_or("native/process/Balanced".into(), |p| p.id);
        }
        if filaments {
            let l = self.catalog.filaments(&st.printer);
            let id = l.iter().find(|f| f.default).or(l.iter().find(|f| f.id == "native/filament/PLA")).or(l.iter().find(|f| f.kind == "PLA")).map_or("native/filament/PLA".into(), |f| f.id.clone());
            let n = st.filaments.len().max(1);
            // Built-in filaments work on every printer; keep those.
            st.filaments.resize(n, id.clone());
            st.filaments.iter_mut().filter(|f| !f.starts_with("native/") && !f.starts_with("user/")).for_each(|f| *f = id.clone());
        }
    }

    fn resolve(&self, st: &State) -> Result<(Preset<Printer>, Preset<Process>, Vec<Preset<Filament>>)> {
        fn over<T>(p: &mut Preset<T>, o: &Raw, apply: impl Fn(&mut T, &Raw) -> Vec<String>) -> Result<()> {
            let bad_keys = apply(&mut p.settings, o);
            if let Some(k) = bad_keys.first() {
                return Err(bad(format!("Setting '{k}' does not exist or does not accept {}.", o[k])));
            }
            p.raw.extend(o.clone());
            Ok(())
        }
        let mut pr = self.catalog.printer(&st.printer)?;
        over(&mut pr, &st.over.printer, |s, m| s.apply(m))?;
        let mut ps = self.catalog.process(&st.process, &pr.settings)?;
        over(&mut ps, &st.over.process, |s, m| s.apply(m))?;
        let mut fs = vec![];
        for (i, f) in st.filaments.iter().enumerate() {
            let mut f = self.catalog.filament(f, &pr.settings.curr_bed_type)?;
            // A visible difference between slots until the user picks colors.
            const C: [&str; 8] = ["#2F7FD0", "#E8743B", "#3FA66B", "#D9B43A", "#8C5BB5", "#D1495B", "#E6E6E6", "#3A3A3A"];
            f.settings.filament_colour = C[i % C.len()].into();
            if let Some(o) = st.over.filaments.get(i) {
                over(&mut f, o, |s, m| s.apply(m))?;
            }
            fs.push(f);
        }
        Ok((pr, ps, fs))
    }

    fn job(&self, st: &State) -> Result<Job> {
        let (printer, process, filaments) = self.resolve(st)?;
        Ok(Job {
            printer,
            process,
            filaments,
            objects: st.items.iter().map(|i| Object { name: i.name.clone(), mesh: i.world(), slot: i.slot, settings: i.settings.clone(), mods: i.mods.iter().map(|m| moved(m, i.t.translate)).collect(), lines: i.lines.iter().map(|z| z.moved(i.t.translate)).collect() }).collect(),
            changes: st.changes.clone(),
        })
    }

    fn project(&self, st: &State) -> Result<Value> {
        let (p, q, f) = self.resolve(st)?;
        Ok(json!({
            "printer": st.printer, "process": st.process, "filaments": st.filaments, "overrides": st.over,
            "resolved": {"printer": p.settings.to_map(), "process": q.settings.to_map(), "filaments": f.iter().map(|f| f.settings.to_map()).collect::<Vec<_>>()},
            "changes": st.changes, "objects": objects(st), "calibrating": st.aside.is_some(),
        }))
    }

    fn set(&self, p: &Value) -> Result<Value> {
        let mut st = lock(&self.state).clone();
        let (process, filaments): (Option<String>, Option<Vec<String>>) = (opt(p, "process")?, opt(p, "filaments")?);
        if let Some(x) = opt::<String>(p, "printer")? {
            if x != st.printer {
                self.catalog.printer(&x)?;
                st.printer = x;
                st.over.printer.clear();
                self.defaults(&mut st, process.is_none(), filaments.is_none());
                let (pr, ..) = self.resolve(&State { over: Default::default(), ..st.clone() })?;
                recentre(&mut st, &pr.settings);
            }
        }
        if let Some(x) = process {
            if x != st.process {
                st.process = x;
                st.over.process.clear();
            }
        }
        if let Some(x) = filaments {
            if x.is_empty() || x.len() > 64 {
                return Err(bad("Set between 1 and 64 filaments."));
            }
            for (i, id) in x.iter().enumerate() {
                // A different preset drops that slot's overrides except its color.
                if st.filaments.get(i).is_some_and(|o| o != id) {
                    if let Some(o) = st.over.filaments.get_mut(i) {
                        o.retain(|k, _| k == "filament_colour");
                    }
                }
            }
            st.over.filaments.truncate(x.len());
            st.filaments = x;
            let n = st.filaments.len() as u8;
            st.items.iter_mut().for_each(|i| {
                i.slot = i.slot.min(n);
                i.mods.iter_mut().for_each(|m| m.slot = m.slot.map(|s| s.min(n)));
            });
        }
        if let Some(o) = p.get("overrides") {
            if let Some(x) = opt(o, "printer")? {
                st.over.printer = x;
            }
            if let Some(x) = opt(o, "process")? {
                st.over.process = x;
            }
            if let Some(x) = opt(o, "filaments")? {
                st.over.filaments = x;
            }
        }
        if let Some(mut x) = opt::<Vec<Change>>(p, "changes")? {
            if x.iter().any(|c| !c.z.is_finite() || c.slot == Some(0)) {
                return Err(bad("A change needs a height and a slot of 1 or more."));
            }
            x.sort_by(|a, b| a.z.total_cmp(&b.z));
            st.changes = x;
        }
        let r = self.project(&st)?;
        st.output = None;
        self.replace(st);
        Ok(r)
    }
    fn replace(&self, st: State) {
        let mut s = lock(&self.state);
        *s = st;
        self.edits.fetch_add(1, Ordering::SeqCst);
    }
    /// Presets changed, so the last result may no longer match them.
    fn stale(&self) {
        lock(&self.state).output = None;
        self.edits.fetch_add(1, Ordering::SeqCst);
    }

    fn edit<T>(&self, f: impl FnOnce(&mut State) -> Result<T>) -> Result<T> {
        let mut st = lock(&self.state);
        // Even a failed edit may have changed something.
        st.output = None;
        self.edits.fetch_add(1, Ordering::SeqCst);
        let r = f(&mut st)?;
        Ok(r)
    }

    fn load(&self, p: &Value) -> Result<Value> {
        let (name, data) = match opt::<String>(p, "path")? {
            Some(f) => (f.clone(), std::fs::read(&f).map_err(|e| bad(format!("Cannot read {f}: {e}")))?),
            None => (arg(p, "name")?, B64.decode(arg::<String>(p, "data")?).map_err(|_| bad("The file data is not valid base64."))?),
        };
        let parts = mesh::load(&name, &data)?;
        self.end_calibration()?;
        let bed = self.resolve(&lock(&self.state))?.0.settings;
        self.edit(|st| {
            let c = [bed.bed_origin_x + bed.bed_x / 2.0, bed.bed_origin_y + bed.bed_y / 2.0];
            let had = !st.items.is_empty();
            // Parts of one file keep their relative placement.
            let mut all = BBox2::EMPTY;
            for p in &parts {
                let (lo, hi) = p.mesh.bounds();
                all.add(p2(lo[0], lo[1]));
                all.add(p2(hi[0], hi[1]));
            }
            let mid = all.center();
            let slots = st.filaments.len() as u8;
            for p in parts {
                let mut m = p.mesh;
                let (lo, hi) = m.bounds();
                let o: V3 = std::array::from_fn(|k| (lo[k] + hi[k]) / 2.0);
                m.map(|v| sub(v, o));
                m.paint.iter_mut().filter(|x| **x > slots).for_each(|x| *x = 0);
                st.items.push(Item {
                    id: st.next,
                    name: p.name,
                    slot: p.slot.unwrap_or(1).clamp(1, slots),
                    mesh: Arc::new(m),
                    t: Transform { translate: [c[0] + o[0] - mid.x, c[1] + o[1] - mid.y], ..Default::default() },
                    settings: Raw::new(),
                    mods: vec![], lines: vec![],
                });
                st.next += 1;
            }
            if had {
                arrange(st, &bed);
            }
            Ok(json!(objects(st)))
        })
    }

    /// Runs a long job with progress and cancellation.
    fn run<T>(&self, f: impl FnOnce(&Progress) -> Result<T>) -> Result<T> {
        let _one = match self.busy.try_lock() {
            Ok(g) => g,
            Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
            Err(_) => return Err(bad("Another calculation is still running.")),
        };
        self.cancel.store(false, Ordering::Relaxed);
        let report = |s: &str, x: f64| *lock(&self.progress) = (s.to_string(), x);
        let p = Progress { cancel: &self.cancel, report: &report };
        // A bug in one calculation must not take the app and unsaved work down.
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&p))).unwrap_or_else(|_| Err(bad("An internal error stopped the calculation. Your project is unchanged. Please report the model and settings.")));
        *lock(&self.progress) = (String::new(), 0.0);
        r
    }

    fn slice(&self) -> Result<Value> {
        let edits = self.edits.load(Ordering::SeqCst);
        let st = lock(&self.state).clone();
        let mut job = self.job(&st)?;
        let auto = if job.process.settings.np_auto_strength {
            let case = st.case.clone().ok_or_else(|| bad("\"Optimize for strength\" needs to know the loads. Set them in the strength view, or turn the setting off."))?;
            let id = case.object.as_ref().and_then(Value::as_u64);
            let at = id.map_or(Some(0), |id| st.items.iter().position(|i| i.id as u64 == id));
            Some((self.subject(&json!({"object": case.object}))?, case, at))
        } else {
            None
        };
        let (job, out) = self.run(|pr| {
            let mut note = None;
            if let Some(((mesh, sub), case, at)) = &auto {
                let ctl = strength::Control::new(pr.cancel, pr.report);
                let r = strength::optimize(setup(mesh, sub), &strength::OptimizeParams { case: case.clone(), ..Default::default() }, &ctl)?;
                r.best.apply(&mut job.process.settings);
                if let (Some(l), Some(k)) = (r.best.lines, *at) {
                    job.objects[k].lines = l;
                }
                note = Some(format!("Strength optimizer: predicted safety factor {:.2}, up from {:.2}.", r.best.safety_factor, r.baseline.safety_factor));
            }
            let p = plan::plan(&job, pr)?;
            let mut o = gcode::write(&job, &p, pr)?;
            o.summary.warnings.extend(note);
            Ok((job, o))
        })?;
        let s = json!(out.summary);
        let mut st = lock(&self.state);
        if self.edits.load(Ordering::SeqCst) != edits {
            return Err(bad("The project changed while it was being sliced. Slice it again."));
        }
        st.output = Some(Arc::new((job, out)));
        Ok(s)
    }
    fn output(&self) -> Result<Arc<(Job, Output)>> {
        lock(&self.state).output.clone().ok_or_else(|| bad("Slice the model first."))
    }

    fn preview(&self) -> Result<Value> {
        let o = self.output()?;
        let o = &o.1;
        let mut pos = o.start;
        let (mut a, mut b, mut w, mut h, mut v) = (vec![], vec![], vec![], vec![], vec![]);
        let (mut role, mut slot, mut layer) = (vec![], vec![], vec![]);
        for c in &o.cmds {
            let Cmd::Move(m) = c else { continue };
            if m.to != pos {
                a.extend(pos);
                b.extend(m.to);
                w.push(m.w as f64);
                h.push(m.h as f64);
                v.push(m.f);
                role.push(m.role as u8);
                slot.push(m.slot);
                layer.extend(m.layer.to_le_bytes());
            }
            pos = m.to;
        }
        Ok(json!({
            "count": role.len(), "start": f32s(a.into_iter()), "end": f32s(b.into_iter()), "width": f32s(w.into_iter()), "height": f32s(h.into_iter()),
            "speed": f32s(v.into_iter()), "role": B64.encode(role), "slot": B64.encode(slot), "layer": B64.encode(layer), "roles": Role::NAMES, "layer_z": o.layer_z,
        }))
    }

    /// File content for a name ending in .gcode or .gcode.3mf.
    fn package(&self, path: &str, picture: Option<Vec<u8>>) -> Result<Vec<u8>> {
        let o = self.output()?;
        let (job, out) = (&o.0, &o.1);
        if !out.summary.can_export {
            return Err(bad("The toolpath collides with the print, so it was not exported. Lower the slope or correct the toolhead clearance."));
        }
        let l = path.to_lowercase();
        let bytes = if l.ends_with(".3mf") {
            if !job.printer.settings.is_bambu() {
                return Err(bad("Only Bambu Lab printers use .gcode.3mf. Export .gcode instead."));
            }
            let bb = job.objects.iter().fold(BBox2::EMPTY, |mut b, o| {
                let (lo, hi) = o.mesh.bounds();
                b.add(p2(lo[0], lo[1]));
                b.add(p2(hi[0], hi[1]));
                b
            });
            let filaments = out
                .summary
                .filament
                .iter()
                .map(|u| {
                    let f = &job.filaments[u.slot as usize - 1].settings;
                    threemf::FilamentUse { slot: u.slot as usize, kind: &f.filament_type, color: &f.filament_colour, mm: u.mm, g: u.g }
                })
                .collect();
            threemf::package(
                &out.gcode,
                &threemf::PlateMeta {
                    printer_model: &job.printer.settings.printer_model,
                    nozzle: job.printer.settings.nozzle_diameter,
                    bed_type: &job.printer.settings.curr_bed_type,
                    time_s: out.summary.time_s,
                    weight_g: out.summary.filament.iter().map(|f| f.g).sum(),
                    filaments,
                    objects: job.objects.iter().map(|o| o.name.clone()).collect(),
                    bbox: [bb.min.x, bb.min.y, bb.max.x, bb.max.y],
                    layers: out.summary.layers,
                    thumbnail_png: Some(&picture.unwrap_or_else(|| crate::render::view(out, "iso", None, 512))),
                },
            )?
        } else if l.ends_with(".gcode") {
            let mut s = String::new();
            for n in [32, 300] {
                let b = B64.encode(crate::render::view(out, "iso", None, n));
                s += &format!("; thumbnail begin {n}x{n} {}\n", b.len());
                b.as_bytes().chunks(78).for_each(|c| s += &format!("; {}\n", std::str::from_utf8(c).unwrap_or_default()));
                s += "; thumbnail end\n\n";
            }
            let at = out.gcode.find("; EXECUTABLE_BLOCK_START").unwrap_or(0);
            format!("{}{s}{}", &out.gcode[..at], &out.gcode[at..]).into_bytes()
        } else {
            return Err(bad("Use a file name ending in .gcode or .gcode.3mf."));
        };
        Ok(bytes)
    }
    fn export(&self, path: &str, picture: Option<Vec<u8>>) -> Result<Value> {
        let bytes = self.package(path, picture)?;
        std::fs::write(path, &bytes).map_err(|e| bad(format!("Cannot write {path}: {e}")))?;
        Ok(json!({"path": path, "bytes": bytes.len()}))
    }

    /// Mesh under analysis with its settings.
    fn subject(&self, p: &Value) -> Result<(Mesh, Job)> {
        let st = lock(&self.state).clone();
        let id: Option<u32> = opt(p, "object")?;
        let it = match id {
            Some(i) => st.items.iter().find(|x| x.id == i),
            None => st.items.first(),
        };
        let it = it.ok_or_else(|| bad("Add a model first."))?;
        let mut job = self.job(&st)?;
        let k = st.items.iter().position(|x| x.id == it.id).unwrap_or(0);
        job.objects = vec![job.objects.swap_remove(k)];
        let f = job.filaments[it.slot as usize - 1].clone();
        job.filaments = vec![f];
        Ok((it.world(), job))
    }

    fn strength(&self, method: &str, p: &Value) -> Result<Value> {
        let (mesh, job) = self.subject(p)?;
        let case: strength::LoadCase = serde_json::from_value(p.clone()).map_err(|e| bad(format!("Loads: {e}")))?;
        let parse = |e: serde_json::Error| bad(format!("Parameters: {e}"));
        let r = self.run(|pr| {
            let ctl = strength::Control::new(pr.cancel, pr.report);
            let s = setup(&mesh, &job);
            Ok(match method {
                "strength.analyze" => json!(strength::analyze(s, &case, &ctl)?),
                "strength.sweep" => json!(strength::sweep(s, &serde_json::from_value(p.clone()).map_err(parse)?, &ctl)?),
                _ => {
                    let q: strength::OptimizeParams = serde_json::from_value(p.clone()).map_err(parse)?;
                    let r = strength::optimize(s, &q, &ctl)?;
                    if q.apply {
                        let mut ps = job.process.settings.clone();
                        r.best.apply(&mut ps);
                        let (old, new) = (job.process.settings.to_map(), ps.to_map());
                        let id = opt::<u32>(p, "object")?;
                        self.edit(|st| {
                            if let Some(l) = &r.best.lines {
                                let i = match id {
                                    Some(id) => find(st, id)?,
                                    None => st.items.first_mut().ok_or_else(|| bad("Add a model first."))?,
                                };
                                i.set_lines(l);
                            }
                            st.over.process.extend(new.into_iter().filter(|(k, v)| old.get(k) != Some(v)));
                            Ok(())
                        })?;
                    }
                    json!(r)
                }
            })
        })?;
        lock(&self.state).case = Some(case);
        Ok(r)
    }

    pub fn call(&self, method: &str, p: Value) -> Result<Value> {
        let id = |p: &Value| arg::<u32>(p, "id");
        match method {
            "catalog.printers" => Ok(json!(self.catalog.printers())),
            "catalog.filaments" => Ok(json!(self.catalog.filaments(&arg::<String>(&p, "printer")?))),
            "catalog.processes" => Ok(json!(self.catalog.processes(&arg::<String>(&p, "printer")?))),
            "catalog.packs" => Ok(json!(self.catalog.packs())),
            "preset.list" => Ok(json!(self.store().list().iter().map(|u| json!({"id": u.id(), "kind": u.kind, "name": u.name, "base": u.base, "values": u.values})).collect::<Vec<_>>())),
            "preset.save" => self.preset_save(&p),
            "preset.delete" => self.preset_delete(&p),
            "preset.import" => self.preset_import(&p),
            "preset.sources" => Ok(json!(user::other_slicers().into_iter().map(|(n, d)| {
                let mut f = vec![];
                user::json_files(&d, 6, &mut f);
                json!({"name": n, "path": d, "files": f.len()})
            }).collect::<Vec<_>>())),
            "preset.export" => {
                let (id, path): (String, String) = (arg(&p, "id")?, arg(&p, "path")?);
                let u = self.store().get(&id).cloned().ok_or_else(|| bad(format!("There is no preset '{id}'.")))?;
                std::fs::write(&path, serde_json::to_vec_pretty(&u)?).map_err(|e| bad(format!("Cannot write {path}: {e}")))?;
                Ok(json!({"path": path}))
            }
            "settings.defs" => Ok(json!({"local": region::local_keys(), "process": Process::defs(), "filament": Filament::defs(), "printer": Printer::defs()})),
            "project.new" => {
                self.end_calibration()?;
                let mut st = lock(&self.state).clone();
                (st.items, st.changes, st.case, st.output) = (vec![], vec![], None, None);
                let r = self.project(&st)?;
                self.replace(st);
                Ok(r)
            }
            "project.get" => self.project(&lock(&self.state).clone()),
            "project.set" => self.set(&p),
            "project.save" => self.save(&arg::<String>(&p, "path")?),
            "project.open" => self.open(&arg::<String>(&p, "path")?),
            "model.load" => self.load(&p),
            "model.mesh" => {
                let m = find(&mut lock(&self.state), id(&p)?)?.world();
                Ok(json!({"positions": f32s(m.t.iter().flat_map(|t| m.tri(t)).flatten()), "paint": B64.encode(&m.paint)}))
            }
            "model.update" => self.edit(|st| {
                let slots = st.filaments.len();
                let i = find(st, id(&p)?)?;
                if let Some(s) = opt::<u8>(&p, "slot")? {
                    if s == 0 || s as usize > slots {
                        return Err(bad(format!("Slot {s} is not set up.")));
                    }
                    i.slot = s;
                }
                if let Some(n) = opt(&p, "name")? {
                    i.name = n;
                }
                if let Some(t) = opt::<Transform>(&p, "transform")? {
                    if t.scale.iter().any(|s| !s.is_finite() || s.abs() < 1e-4) || t.rotate.iter().chain(&t.translate).any(|x| !x.is_finite()) {
                        return Err(bad("The transform is not valid."));
                    }
                    if (i.t.rotate, i.t.scale) != (t.rotate, t.scale) {
                        i.lines.clear();
                    }
                    i.t = t;
                }
                if let Some(l) = opt::<Vec<LineZone>>(&p, "lines")? {
                    l.iter().try_for_each(LineZone::check)?;
                    i.lines = l;
                }
                if let Some(s) = opt::<Raw>(&p, "settings")? {
                    region::check(&s, true)?;
                    i.settings = s;
                }
                if let Some(m) = opt::<Vec<Modifier>>(&p, "modifiers")? {
                    for m in &m {
                        region::check(&m.settings, false)?;
                        if m.slot.is_some_and(|s| s == 0 || s as usize > slots) {
                            return Err(bad(format!("The modifier '{}' uses a filament slot that is not set up.", m.name)));
                        }
                    }
                    i.mods = m;
                }
                Ok(i.json())
            }),
            "model.paint" => self.edit(|st| {
                let slot: u8 = arg(&p, "slot")?;
                if slot as usize > st.filaments.len() {
                    return Err(bad(format!("Slot {slot} is not set up.")));
                }
                let i = find(st, id(&p)?)?;
                let m = Arc::make_mut(&mut i.mesh);
                for t in arg::<Vec<usize>>(&p, "triangles")? {
                    if let Some(x) = m.paint.get_mut(t) {
                        *x = slot;
                    }
                }
                Ok(i.json())
            }),
            "model.duplicate" => {
                let bed = self.resolve(&lock(&self.state))?.0.settings;
                self.edit(|st| {
                    let mut c = find(st, id(&p)?)?.clone();
                    c.id = st.next;
                    st.next += 1;
                    st.items.push(c);
                    arrange(st, &bed);
                    Ok(json!(objects(st)))
                })
            }
            "model.cut" => {
                let k = id(&p)?;
                let bed = self.resolve(&lock(&self.state))?.0.settings;
                let (z, normal): (Option<f64>, Option<V3>) = (opt(&p, "z")?, opt(&p, "normal")?);
                let point: Option<V3> = opt(&p, "point")?;
                let keep = opt::<String>(&p, "keep")?.unwrap_or_else(|| "both".into());
                if !["both", "lower", "upper"].contains(&keep.as_str()) {
                    return Err(bad("'keep' is both, lower or upper."));
                }
                let point = point.or(z.map(|z| [0.0, 0.0, z])).ok_or_else(|| bad("Give a height 'z', or a 'point' and a 'normal'."))?;
                self.edit(|st| {
                    let i = find(st, k)?.clone();
                    if !i.mods.is_empty() {
                        return Err(bad("Remove the modifiers and the painted supports or seams of this object before cutting it. Painted colors can stay."));
                    }
                    let (a, b) = crate::cut::cut(&i.world(), point, normal.unwrap_or([0.0, 0.0, 1.0]))?;
                    st.items.retain(|x| x.id != k);
                    for (part, label) in [(a, "lower"), (b, "upper")] {
                        if keep != "both" && keep != label {
                            continue;
                        }
                        let (lo, hi) = part.bounds();
                        let o: V3 = std::array::from_fn(|k| (lo[k] + hi[k]) / 2.0);
                        let mut m = part;
                        m.map(|v| sub(v, o));
                        st.items.push(Item { id: st.next, name: format!("{} {label}", i.name), mesh: Arc::new(m), t: Transform { translate: [o[0], o[1]], ..Default::default() }, lines: vec![], ..i.clone() });
                        st.next += 1;
                    }
                    if keep == "both" {
                        arrange(st, &bed);
                    }
                    Ok(json!(objects(st)))
                })
            }
            "model.remove" => self.edit(|st| {
                let k = id(&p)?;
                find(st, k)?;
                st.items.retain(|i| i.id != k);
                Ok(json!(objects(st)))
            }),
            "model.arrange" => {
                let bed = self.resolve(&lock(&self.state))?.0.settings;
                self.edit(|st| {
                    arrange(st, &bed);
                    Ok(json!(objects(st)))
                })
            }
            "model.faces" => Ok(json!(faces(&find(&mut lock(&self.state), id(&p)?)?.world()))),
            "slice.image" => {
                let o = self.output()?;
                let v: String = opt(&p, "view")?.unwrap_or("iso".into());
                let n = opt::<usize>(&p, "size")?.unwrap_or(900).clamp(64, 2400);
                Ok(json!({"mime": "image/png", "data": B64.encode(crate::render::view(&o.1, &v, opt(&p, "layer")?, n))}))
            }
            "model.orient" => self.edit(|st| {
                let i = find(st, id(&p)?)?;
                let w = i.world();
                let d = match opt::<usize>(&p, "triangle")? {
                    Some(t) => {
                        let [a, b, c] = w.tri(w.t.get(t).ok_or_else(|| bad("There is no such triangle."))?);
                        normalize(cross(sub(b, a), sub(c, a)))
                    }
                    None => best_down(&w),
                };
                i.lines.clear();
                i.t.rotate = euler(&mul(&to_down(d), &rotation(&i.t.rotate)));
                Ok(i.json())
            }),
            "slice.run" => self.slice(),
            "slice.summary" => Ok(lock(&self.state).output.as_ref().map_or(Value::Null, |o| json!(o.1.summary))),
            "slice.preview" => self.preview(),
            "slice.export" => {
                let pic = opt::<String>(&p, "thumbnail")?.map(|t| B64.decode(t).map_err(|_| bad("The thumbnail is not valid base64."))).transpose()?;
                self.export(&arg::<String>(&p, "path")?, pic)
            }
            "printer.test" => serde_json::from_value::<Host>(p).map_err(|e| bad(format!("Printer: {e}")))?.test(),
            "printer.send" => {
                let h: Host = serde_json::from_value(p.clone()).map_err(|e| bad(format!("Printer: {e}")))?;
                let name = lock(&self.state).items.first().map_or("print".into(), |i| i.name.clone()) + ".gcode";
                h.upload(&name, &self.package(&name, None)?, opt(&p, "start")?.unwrap_or(false))
            }
            "calibration.end" => self.end_calibration(),
            "calibration.create" => self.calibrate(&p),
            "strength.analyze" | "strength.sweep" | "strength.optimize" => self.strength(method, &p),
            "progress" => {
                let g = lock(&self.progress);
                Ok(json!({"stage": g.0, "fraction": g.1}))
            }
            "cancel" => {
                self.cancel.store(true, Ordering::Relaxed);
                Ok(Value::Null)
            }
            m => Err(bad(format!("Unknown method '{m}'."))),
        }
    }

    /// Puts back what was on the plate before a calibration print.
    fn end_calibration(&self) -> Result<Value> {
        let mut st = lock(&self.state);
        if let Some(a) = st.aside.take() {
            // Printer and filament choices made meanwhile stay.
            let over = if a.filaments == st.filaments { a.over.filaments.clone() } else { vec![] };
            let printer = st.over.printer.clone();
            *st = State { printer: st.printer.clone(), filaments: st.filaments.clone(), over: Overrides { printer, filaments: over, process: a.over.process.clone() }, process: if a.printer == st.printer { a.process.clone() } else { st.process.clone() }, ..*a };
            // Sliced before the test print, maybe for another printer.
            st.output = None;
            self.edits.fetch_add(1, Ordering::SeqCst);
        }
        self.project(&st)
    }

    fn calibrate(&self, p: &Value) -> Result<Value> {
        self.end_calibration()?;
        let mut st = lock(&self.state).clone();
        st.aside = Some(Box::new(st.clone()));
        let (pr, _, fs) = self.resolve(&st)?;
        let t = calibrate::create(arg(p, "kind")?, opt(p, "from")?, opt(p, "to")?, opt(p, "step")?, &pr.settings, &fs[0].settings)?;
        st.items.clear();
        st.output = None;
        st.case = None;
        st.changes = t.changes;
        // Test settings replace earlier ones; the filament keeps its own.
        st.over.process = t.process;
        st.over.filaments.resize(st.over.filaments.len().max(1), Raw::new());
        st.over.filaments[0].extend(t.filament);
        let c = [pr.settings.bed_origin_x + pr.settings.bed_x / 2.0, pr.settings.bed_origin_y + pr.settings.bed_y / 2.0];
        for q in t.parts {
            let mut m = q.mesh;
            let (lo, hi) = m.bounds();
            let o: V3 = std::array::from_fn(|k| (lo[k] + hi[k]) / 2.0);
            m.map(|v| sub(v, o));
            st.items.push(Item { id: st.next, name: q.name, slot: 1, mesh: Arc::new(m), t: Transform { translate: [c[0] + q.at[0] + o[0], c[1] + q.at[1] + o[1]], ..Default::default() }, settings: q.settings, mods: q.mods, lines: vec![] });
            st.next += 1;
        }
        let mut r = self.project(&st)?;
        r["guide"] = json!(t.guide);
        r["calibrating"] = json!(true);
        self.replace(st);
        Ok(r)
    }

    fn store(&self) -> std::sync::RwLockReadGuard<'_, Store> {
        self.catalog.user.read().unwrap_or_else(|e| e.into_inner())
    }
    fn store_mut(&self) -> std::sync::RwLockWriteGuard<'_, Store> {
        self.catalog.user.write().unwrap_or_else(|e| e.into_inner())
    }
    /// Stores the current preset with its changes under a new name and switches to it.
    fn preset_save(&self, p: &Value) -> Result<Value> {
        let kind: Kind = arg(p, "kind")?;
        let slot = opt::<usize>(p, "slot")?.unwrap_or(1);
        let name = user::check_name(&arg::<String>(p, "name")?)?;
        let mut st = lock(&self.state).clone();
        self.resolve(&st)?;
        let id = match kind {
            Kind::Printer => st.printer.clone(),
            Kind::Process => st.process.clone(),
            Kind::Filament => st.filaments.get(slot.wrapping_sub(1)).cloned().ok_or_else(|| bad(format!("There is no filament slot {slot}.")))?,
        };
        let mut over = match kind {
            Kind::Printer => std::mem::take(&mut st.over.printer),
            Kind::Process => std::mem::take(&mut st.over.process),
            Kind::Filament => st.over.filaments.get_mut(slot - 1).map(std::mem::take).unwrap_or_default(),
        };
        // Color is a property of the slot, not of the material.
        let color = if kind == Kind::Filament { over.remove("filament_colour") } else { None };
        let old = self.store().get(&id).cloned();
        let mut u = old.unwrap_or(UserPreset { kind, name: String::new(), base: id, values: Raw::new(), extra: Raw::new() });
        u.name = name;
        u.values.extend(over);
        let new = u.id();
        self.store_mut().put(u, opt(p, "overwrite")?.unwrap_or(false))?;
        match kind {
            Kind::Printer => st.printer = new,
            Kind::Process => st.process = new,
            Kind::Filament => {
                st.filaments[slot - 1] = new;
                if let Some(c) = color {
                    st.over.filaments[slot - 1].insert("filament_colour".into(), c);
                }
            }
        }
        let r = self.project(&st)?;
        self.replace(st);
        Ok(r)
    }
    /// Replaces a user preset by its base plus overrides wherever the project uses it.
    fn unfold(st: &mut State, u: &UserPreset) {
        let id = u.id();
        let merge = |o: &mut Raw| {
            let mut v = u.values.clone();
            v.extend(std::mem::take(o));
            *o = v;
        };
        if st.printer == id {
            st.printer = u.base.clone();
            merge(&mut st.over.printer);
        }
        if st.process == id {
            st.process = u.base.clone();
            merge(&mut st.over.process);
        }
        for i in 0..st.filaments.len() {
            if st.filaments[i] == id {
                st.filaments[i] = u.base.clone();
                if st.over.filaments.len() <= i {
                    st.over.filaments.resize(i + 1, Raw::new());
                }
                merge(&mut st.over.filaments[i]);
            }
        }
        if let Some(a) = &mut st.aside {
            Self::unfold(a, u);
        }
    }
    fn preset_delete(&self, p: &Value) -> Result<Value> {
        let u = self.store_mut().remove(&arg::<String>(p, "id")?)?;
        let mut st = lock(&self.state);
        Self::unfold(&mut st, &u);
        self.project(&st)
    }
    /// Reads preset files of SliceNP, Bambu Studio or OrcaSlicer, or a folder of them.
    fn preset_import(&self, p: &Value) -> Result<Value> {
        let path: PathBuf = arg(p, "path")?;
        let overwrite = opt(p, "overwrite")?.unwrap_or(false);
        let mut files = vec![];
        user::json_files(&path, 6, &mut files);
        if files.is_empty() {
            return Err(bad(format!("No preset files found in {}.", path.display())));
        }
        let (mut done, mut skipped, mut notes, mut generic) = (vec![], vec![], vec![], false);
        // Presets may build on others in the same folder: retry while that helps.
        while !files.is_empty() {
            let before = files.len();
            skipped.clear();
            // Names still waiting, so that no stand-in replaces a parent that is about to come.
            let waiting: Vec<String> = if generic { files.iter().filter_map(|f| {
                let b = std::fs::read(f).ok()?;
                let m: Raw = serde_json::from_str(String::from_utf8_lossy(&b).trim_start_matches('\u{feff}')).ok()?;
                Some(m.get("name").and_then(Value::as_str).map_or_else(|| f.file_stem().unwrap_or_default().to_string_lossy().into_owned(), String::from))
            }).collect() } else { vec![] };
            files.retain(|f| {
                let mut one = || -> Result<String> {
                    let b = std::fs::read(f)?;
                    let s = String::from_utf8_lossy(&b);
                    let m: Raw = serde_json::from_str(s.trim_start_matches('\u{feff}')).map_err(|_| bad("not a JSON preset"))?;
                    if let Some(p) = m.get("inherits").and_then(Value::as_str).filter(|p| waiting.iter().any(|w| w == p)) {
                        return Err(bad(format!("needs the preset '{p}', which could not be imported")));
                    }
                    let u = match serde_json::from_value::<UserPreset>(Value::Object(m.clone())) {
                        Ok(mut u) if !u.base.starts_with("user/") => {
                            u.name = user::check_name(&u.name)?;
                            u
                        }
                        _ => {
                            let stem = f.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                            self.catalog.import(&m, m.get("name").and_then(Value::as_str).unwrap_or(&stem), generic)?
                        }
                    };
                    let id = u.id();
                    if let Some(parent) = m.get("inherits").and_then(Value::as_str).filter(|p| generic && !p.is_empty() && !u.base.ends_with(&format!("/{p}")) && self.store().get(&format!("user/{}/{p}", u.kind.name())).is_none()) {
                        notes.push(format!("{}: '{parent}' is not installed, so values it would have set come from {} instead.", u.name, u.base.rsplit('/').next().unwrap_or("")));
                    }
                    self.store_mut().put(u, overwrite)?;
                    Ok(id)
                };
                match one() {
                    Ok(id) => {
                        done.push(id);
                        false
                    }
                    Err(e) => {
                        skipped.push(json!({"file": f, "reason": e.to_string()}));
                        true
                    }
                }
            });
            if files.len() == before {
                if generic {
                    break;
                }
                generic = true;
            } else {
                // A stand-in may be the parent of the rest.
                generic = false;
            }
        }
        self.stale();
        Ok(json!({"imported": done, "skipped": skipped, "notes": notes}))
    }

    fn save(&self, path: &str) -> Result<Value> {
        let st = lock(&self.state).clone();
        // During a calibration print, the project is what it interrupted.
        let st = st.aside.clone().map_or(st, |a| *a);
        // Included so the project opens the same elsewhere.
        let used: Vec<UserPreset> = self.store().list().iter().filter(|u| { let id = u.id(); st.printer == id || st.process == id || st.filaments.contains(&id) }).cloned().collect();
        let items: Vec<Value> = st
            .items
            .iter()
            .map(|i| {
                json!({"name": i.name, "slot": i.slot, "transform": i.t, "vertices": f32s(i.mesh.v.iter().flatten().copied()),
                       "triangles": B64.encode(i.mesh.t.iter().flatten().flat_map(|x| x.to_le_bytes()).collect::<Vec<_>>()), "paint": B64.encode(&i.mesh.paint), "settings": i.settings, "modifiers": i.mods, "lines": i.lines})
            })
            .collect();
        let v = json!({"format": "slicenp-project", "version": 1, "printer": st.printer, "process": st.process, "filaments": st.filaments, "overrides": st.over, "changes": st.changes, "loads": st.case, "items": items, "presets": used});
        std::fs::write(path, serde_json::to_vec(&v)?).map_err(|e| bad(format!("Cannot write {path}: {e}")))?;
        Ok(json!({"path": path}))
    }
    fn open(&self, path: &str) -> Result<Value> {
        let v: Value = serde_json::from_slice(&std::fs::read(path).map_err(|e| bad(format!("Cannot read {path}: {e}")))?).map_err(|_| bad("This is not a SliceNP project."))?;
        if v["format"] != "slicenp-project" {
            return Err(bad("This is not a SliceNP project."));
        }
        let raw = |v: &Value, k: &str| B64.decode(arg::<String>(v, k)?).map_err(|_| bad("The project file is damaged."));
        let mut st = State { printer: arg(&v, "printer")?, process: arg(&v, "process")?, filaments: arg(&v, "filaments")?, over: arg(&v, "overrides")?, changes: arg(&v, "changes")?, case: opt(&v, "loads")?, next: 1, ..Default::default() };
        for u in opt::<Vec<UserPreset>>(&v, "presets")?.unwrap_or_default() {
            // Missing here, or changed since: keep the values the project was made with.
            if self.store().get(&u.id()) != Some(&u) {
                Self::unfold(&mut st, &u);
            }
        }
        for i in arg::<Vec<Value>>(&v, "items")? {
            let f: Vec<f64> = raw(&i, "vertices")?.chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap()) as f64).collect();
            let t: Vec<u32> = raw(&i, "triangles")?.chunks_exact(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).collect();
            let m = Mesh { v: f.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect(), t: t.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect(), paint: raw(&i, "paint")? };
            if m.paint.len() != m.t.len() || m.t.iter().flatten().any(|&k| k as usize >= m.v.len()) || m.v.iter().flatten().any(|c| !c.is_finite()) {
                return Err(bad("The project file is damaged."));
            }
            let lines: Vec<LineZone> = opt(&i, "lines")?.unwrap_or_default();
            lines.iter().try_for_each(LineZone::check)?;
            st.items.push(Item { id: st.next, name: arg(&i, "name")?, slot: arg(&i, "slot")?, mesh: Arc::new(m), t: arg(&i, "transform")?, settings: opt(&i, "settings")?.unwrap_or_default(), mods: opt(&i, "modifiers")?.unwrap_or_default(), lines });
            st.next += 1;
        }
        let r = self.project(&st)?;
        self.replace(st);
        Ok(r)
    }
}

fn objects(st: &State) -> Vec<Value> {
    st.items.iter().map(Item::json).collect()
}

fn recentre(st: &mut State, bed: &Printer) {
    let mut b = BBox2::EMPTY;
    for i in &st.items {
        let (lo, hi) = i.world().bounds();
        b.add(p2(lo[0], lo[1]));
        b.add(p2(hi[0], hi[1]));
    }
    if !b.is_empty() {
        let d = p2(bed.bed_origin_x + bed.bed_x / 2.0, bed.bed_origin_y + bed.bed_y / 2.0) - b.center();
        st.items.iter_mut().for_each(|i| i.t.translate = [i.t.translate[0] + d.x, i.t.translate[1] + d.y]);
    }
}

/// Shelf packing by footprint, centred on the plate.
fn arrange(st: &mut State, bed: &Printer) {
    const GAP: f64 = 6.0;
    let mut s: Vec<(usize, f64, f64)> = st
        .items
        .iter()
        .enumerate()
        .map(|(k, i)| {
            let (lo, hi) = i.world().bounds();
            (k, hi[0] - lo[0] + GAP, hi[1] - lo[1] + GAP)
        })
        .collect();
    s.sort_by(|a, b| b.2.total_cmp(&a.2).then(a.0.cmp(&b.0)));
    let total: f64 = s.iter().map(|x| x.1 * x.2).sum();
    let widest = s.iter().map(|x| x.1).fold(0.0, f64::max);
    let width = (total.sqrt() * 1.15).max(widest).min(bed.bed_x.max(widest));
    let (mut x, mut y, mut row) = (0.0, 0.0, 0.0f64);
    let mut at = vec![];
    for &(k, w, h) in &s {
        if x + w > width + 1e-9 && x > 0.0 {
            y += row;
            (x, row) = (0.0, 0.0);
        }
        at.push((k, x + w / 2.0, y + h / 2.0));
        x += w;
        row = row.max(h);
    }
    for (k, x, y) in at {
        st.items[k].t.translate = [x, y];
    }
    recentre(st, bed);
}

/// Faces of a mesh, largest first, so callers can place loads on real surfaces.
/// Curved ones, such as the wall of a hole, are listed whole.
fn faces(m: &Mesh) -> Vec<Value> {
    let f = strength::surface::Faces::new(m);
    let total: f64 = f.areas.iter().sum();
    let mut done = vec![false; m.t.len()];
    let mut v: Vec<(f64, Value)> = vec![];
    let r = |x: V3| x.map(|c| (c * 1000.0).round() / 1000.0);
    for i in 0..m.t.len() {
        if done[i] || f.areas[i] == 0.0 {
            continue;
        }
        let all = f.grow(i, true);
        let flat = f.grow(i, false);
        let area = |s: &[usize]| s.iter().map(|&t| f.areas[t]).sum::<f64>();
        // A flat face can carry stray slivers or a fillet; it still counts as flat.
        let curved = area(&flat) < 0.9 * area(&all);
        for &t in &all {
            done[t] = true;
        }
        let a = area(&all);
        if a <= total * 0.002 {
            continue;
        }
        let (mut lo, mut hi, mut n) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3], [0.0; 3]);
        for &t in &all {
            for p in m.tri(&m.t[t]) {
                for k in 0..3 {
                    lo[k] = lo[k].min(p[k]);
                    hi[k] = hi[k].max(p[k]);
                }
            }
            (0..3).for_each(|k| n[k] += f.normals[t][k] * f.areas[t]);
        }
        let mut o = json!({"kind": if curved { "curved" } else { "flat" }, "area_mm2": (a * 100.0).round() / 100.0, "min": r(lo), "max": r(hi), "pick": {"surface": {"triangle": i, "curved": curved}}});
        // A hole faces every way at once, so it has no useful direction.
        if dot(n, n).sqrt() > 0.3 * a {
            o["normal"] = json!(r(normalize(n)));
        }
        v.push((a, o));
    }
    v.sort_by(|a, b| b.0.total_cmp(&a.0));
    v.truncate(40);
    v.into_iter().map(|x| x.1).collect()
}

/// Direction that should face the bed: large contact, little overhang, low height.
fn best_down(m: &Mesh) -> V3 {
    let tris: Vec<(V3, f64, V3)> = m
        .t
        .iter()
        .map(|t| {
            let [a, b, c] = m.tri(t);
            let n = cross(sub(b, a), sub(c, a));
            let ar = dot(n, n).sqrt() / 2.0;
            (normalize(n), ar, std::array::from_fn(|k| (a[k] + b[k] + c[k]) / 3.0))
        })
        .collect();
    let mut by: std::collections::HashMap<[i32; 3], (f64, V3)> = Default::default();
    for (n, a, _) in &tris {
        let e = by.entry(n.map(|x| (x * 50.0).round() as i32)).or_insert((0.0, *n));
        e.0 += a;
    }
    let mut c: Vec<(f64, V3)> = by.into_values().collect();
    c.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.partial_cmp(&b.1).unwrap()));
    c.truncate(24);
    let mut c: Vec<V3> = c.into_iter().map(|x| x.1).collect();
    // The current orientation wins ties.
    c.insert(0, [0.0, 0.0, -1.0]);
    c.extend([[1., 0., 0.], [-1., 0., 0.], [0., 1., 0.], [0., -1., 0.], [0., 0., 1.]]);
    let score = |d: V3| {
        let h: Vec<f64> = m.v.iter().map(|v| dot(*v, d)).collect();
        let floor = h.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        let top = h.iter().cloned().fold(f64::INFINITY, f64::min);
        let (mut contact, mut over) = (0.0, 0.0);
        for (n, a, c) in &tris {
            let f = dot(*n, d);
            if f > 0.99 && floor - dot(*c, d) < 0.05 {
                contact += a;
            } else if f > 0.7 {
                over += a * f;
            }
        }
        over - 0.5 * contact + 0.02 * (floor - top) * (floor - top) + if contact < 10.0 { 1e4 } else { 0.0 }
    };
    let mut best = (score(c[0]) - 1e-3, c[0]);
    for d in &c[1..] {
        let s = score(*d);
        if s < best.0 - 1e-6 {
            best = (s, *d);
        }
    }
    best.1
}

fn setup<'a>(mesh: &'a Mesh, job: &'a Job) -> strength::Setup<'a> {
    strength::Setup { mesh, process: &job.process.settings, filament: &job.filaments[0].settings, printer: &job.printer.settings, lines: &job.objects[0].lines }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::shapes;
    #[test]
    fn user_presets_survive_and_travel_with_projects() {
        let dir = std::env::temp_dir().join(format!("slicenp-presets-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let open = || Session::with_user(vec![], Some(dir.join("presets")));
        let s = open();
        s.call("project.set", json!({"overrides": {"filaments": [{"nozzle_temperature": 233, "filament_colour": "#112233"}], "process": {"wall_loops": 7}}})).unwrap();
        let q = s.call("preset.save", json!({"kind": "filament", "name": "Shop: PLA/red"})).unwrap();
        assert_eq!((q["filaments"][0].as_str(), q["resolved"]["filaments"][0]["nozzle_temperature"].as_i64()), (Some("user/filament/Shop: PLA/red"), Some(233)));
        assert_eq!(q["overrides"]["filaments"][0], json!({"filament_colour": "#112233"}));
        assert!(s.call("preset.save", json!({"kind": "filament", "name": "shop: pla/RED"})).is_err());
        s.call("preset.save", json!({"kind": "process", "name": "Tough"})).unwrap();
        s.call("project.set", json!({"overrides": {"printer": {"np_nozzle_height": 9.0}}})).unwrap();
        let q = s.call("preset.save", json!({"kind": "printer", "name": "Long nozzle"})).unwrap();
        assert_eq!(q["filaments"][0], "user/filament/Shop: PLA/red");
        let f = dir.join("p.slicenp");
        s.call("project.save", json!({"path": f})).unwrap();
        // Another start of the program finds them.
        let t = open();
        assert!(t.pack_errors.is_empty(), "{:?}", t.pack_errors);
        assert_eq!(t.call("preset.list", json!({})).unwrap().as_array().unwrap().len(), 3);
        assert!(t.call("catalog.filaments", json!({"printer": "user/printer/Long nozzle"})).unwrap().as_array().unwrap().iter().any(|x| x["source"] == "Yours"));
        // A computer without them gets the same values.
        let q = Session::new(vec![]).call("project.open", json!({"path": f})).unwrap();
        let r = &q["resolved"];
        assert_eq!((r["process"]["wall_loops"].as_i64(), r["filaments"][0]["nozzle_temperature"].as_i64(), r["printer"]["np_nozzle_height"].as_f64()), (Some(7), Some(233), Some(9.0)));
        // Deleting one keeps the project as it was.
        t.call("project.open", json!({"path": f})).unwrap();
        let q = t.call("preset.delete", json!({"id": "user/process/Tough"})).unwrap();
        assert_eq!((q["process"].as_str().unwrap().starts_with("native/"), q["resolved"]["process"]["wall_loops"].as_i64()), (true, Some(7)));
        // Files of other slicers.
        let o = dir.join("other");
        std::fs::create_dir_all(&o).unwrap();
        std::fs::write(o.join("a.json"), r#"{"filament_settings_id":["Mine"],"name":"Mine PETG","inherits":"","filament_type":["PETG"],"nozzle_temperature":["251"],"filament_vendor":["X"]}"#).unwrap();
        std::fs::write(o.join("b.json"), "nonsense").unwrap();
        std::fs::write(o.join("Kid.json"), r#"{"filament_settings_id":["K"],"name":"Kid","inherits":"Mom","nozzle_temperature":["231"]}"#).unwrap();
        std::fs::write(o.join("Mom.json"), r#"{"filament_settings_id":["M"],"name":"Mom","inherits":"Gone @X","filament_flow_ratio":["0.91"]}"#).unwrap();
        let r = t.call("preset.import", json!({"path": o})).unwrap();
        assert_eq!((r["imported"][0].as_str(), r["skipped"].as_array().unwrap().len()), (Some("user/filament/Mine PETG"), 1), "{r}");
        assert!(r["notes"][0].as_str().unwrap().contains("Gone @X"), "{r}");
        let kid = t.call("project.set", json!({"filaments": ["user/filament/Kid"], "overrides": {"filaments": [{}]}})).unwrap();
        assert_eq!((kid["resolved"]["filaments"][0]["filament_flow_ratio"].as_f64(), kid["resolved"]["filaments"][0]["nozzle_temperature"].as_i64()), (Some(0.91), Some(231)));
        let q = t.call("project.set", json!({"filaments": ["user/filament/Mine PETG"], "overrides": {"filaments": [{}]}})).unwrap();
        assert_eq!((q["resolved"]["filaments"][0]["nozzle_temperature"].as_i64(), q["resolved"]["filaments"][0]["filament_type"].as_str()), (Some(251), Some("PETG")));
        std::fs::remove_dir_all(&dir).unwrap();
    }
    fn with(m: &Mesh) -> Session {
        let s = Session::new(vec![]);
        s.call("model.load", json!({"name": "a.stl", "data": B64.encode(m.to_stl())})).unwrap();
        s
    }
    #[test]
    fn line_plans_belong_to_the_part_as_it_lies() {
        let s = with(&shapes::cuboid(60., 15., 4.));
        s.call("project.set", json!({"overrides": {"process": {"sparse_infill_density": 100}}})).unwrap();
        let q = json!({"fixtures": [{"face": "-x"}], "loads": [{"pick": {"face": "+x"}, "force": [0, 0, -30]}], "voxel": 1.0, "apply": true});
        let r = s.call("strength.optimize", q).unwrap();
        let lines = |s: &Session| s.call("project.get", json!({})).unwrap()["objects"][0]["lines"].clone();
        let plan = lines(&s);
        assert!(plan[0]["angles"].as_array().is_some_and(|a| a.len() > 1), "{r}");
        assert!(r["gain"].as_f64().unwrap() > 0.03);
        // The next analysis and the next slice use them.
        let c = json!({"fixtures": [{"face": "-x"}], "loads": [{"pick": {"face": "+x"}, "force": [0, 0, -30]}], "voxel": 1.0});
        let again = s.call("strength.analyze", c).unwrap()["safety_factor"].as_f64().unwrap();
        assert!((again / r["best"]["safety_factor"].as_f64().unwrap() - 1.0).abs() < 0.02);
        assert_eq!(s.call("slice.run", json!({})).unwrap()["can_export"], true);
        let f = std::env::temp_dir().join(format!("slicenp-lines-{}.slicenp", std::process::id()));
        s.call("project.save", json!({"path": f})).unwrap();
        let t = Session::new(vec![]);
        t.call("project.open", json!({"path": f})).unwrap();
        std::fs::remove_file(&f).unwrap();
        assert_eq!(lines(&t), plan);
        t.call("model.update", json!({"id": 1, "transform": {"translate": [70, 70], "rotate": [0, 0, 0], "scale": [1, 1, 1]}})).unwrap();
        assert_eq!(lines(&t), plan);
        t.call("model.update", json!({"id": 1, "transform": {"translate": [70, 70], "rotate": [0, 0, 90], "scale": [1, 1, 1]}})).unwrap();
        assert_eq!(lines(&t), json!([]));
        assert!(t.call("model.update", json!({"id": 1, "lines": [{"z": [3, 1], "angles": [0]}]})).is_err());
    }
    #[test]
    fn edit_slice_and_export_round_trip() {
        let s = with(&shapes::cuboid(20., 10., 5.));
        let p = s.call("project.get", json!({})).unwrap();
        assert_eq!(p["objects"][0]["info"]["watertight"], true);
        assert_eq!(p["filaments"][0], "native/filament/PLA");
        s.call("project.set", json!({"overrides": {"process": {"np_mode": "wave", "wall_loops": 2}}})).unwrap();
        assert!(s.call("slice.export", json!({"path": "x.gcode"})).is_err());
        let sum = s.call("slice.run", json!({})).unwrap();
        assert!(sum["can_export"].as_bool().unwrap());
        let pv = s.call("slice.preview", json!({})).unwrap();
        let n = pv["count"].as_u64().unwrap() as usize;
        assert_eq!(B64.decode(pv["start"].as_str().unwrap()).unwrap().len(), n * 12);
        assert_eq!(B64.decode(pv["layer"].as_str().unwrap()).unwrap().len(), n * 4);
        let dir = std::env::temp_dir().join(format!("slicenp-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("p.snp");
        s.call("project.save", json!({"path": f})).unwrap();
        let t = Session::new(vec![]);
        let q = t.call("project.open", json!({"path": f})).unwrap();
        assert_eq!(q["overrides"]["process"]["np_mode"], "wave");
        let e = Session::new(vec![]);
        e.call("project.open", json!({"path": f})).unwrap();
        let e = e.call("project.new", json!({})).unwrap();
        assert_eq!((e["objects"].as_array().unwrap().len(), e["overrides"]["process"]["np_mode"].as_str()), (0, Some("wave")));
        assert_eq!(q["objects"][0]["info"]["triangles"], 12);
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn bad_values_are_rejected_without_changing_state() {
        let s = with(&shapes::cuboid(20., 10., 5.));
        let e = s.call("project.set", json!({"overrides": {"process": {"np_mode": "spiky"}}})).unwrap_err().to_string();
        assert!(e.contains("np_mode"), "{e}");
        assert_eq!(s.call("project.get", json!({})).unwrap()["resolved"]["process"]["np_mode"], "planar");
        assert!(s.call("model.update", json!({"id": 1, "slot": 4})).is_err());
        assert!(s.call("nope", json!({})).is_err());
    }
    #[test]
    fn every_calibration_print_slices() {
        let s = Session::new(vec![]);
        for (printer, kinds) in [("native/Bambu Lab/P1S 0.4", 5), ("native/Creality/Ender-3 0.4", 5)] {
            s.call("project.set", json!({"printer": printer})).unwrap();
            for k in ["temperature_tower", "flow", "pressure_advance", "max_flow", "retraction"].iter().take(kinds) {
                let r = s.call("calibration.create", json!({"kind": k, "to": if *k == "max_flow" { json!(9) } else { Value::Null }})).unwrap();
                assert!(r["guide"].as_str().unwrap().len() > 40);
                let v = s.call("slice.run", json!({})).unwrap_or_else(|e| panic!("{printer} {k}: {e}"));
                assert_eq!(v["can_export"], true, "{printer} {k}");
                let o = s.output().unwrap();
                let g = &o.1.gcode;
                match *k {
                    "temperature_tower" => {
                        let t: Vec<&str> = g.lines().filter(|l| l.starts_with("M104 S")).collect();
                        assert!(t.contains(&"M104 S230") && t.contains(&"M104 S195"), "{t:?}");
                    }
                    "pressure_advance" => assert!(g.matches("M900 K").count() >= 20),
                    "max_flow" => {
                        // Straight sides must reach the requested flow.
                        let mut p = o.1.start;
                        let mut top = 0f64;
                        for c in &o.1.cmds {
                            if let Cmd::Move(m) = c {
                                let l = (0..3).map(|k| (m.to[k] - p[k]).powi(2)).sum::<f64>().sqrt();
                                if l > 5.0 && m.e > 0.0 {
                                    top = top.max(m.e * 2.405 / l * m.f);
                                }
                                p = m.to;
                            }
                        }
                        assert!((top - 9.0).abs() < 1.0, "{top}");
                    }
                    _ => {}
                }
            }
        }
        assert!(s.call("calibration.create", json!({"kind": "flow", "step": 0})).is_err());
        // Nothing of the tests may stay behind.
        s.call("calibration.create", json!({"kind": "temperature_tower"})).unwrap();
        let p = s.call("calibration.end", json!({})).unwrap();
        assert_eq!((p["resolved"]["filaments"][0]["nozzle_temperature"].as_i64(), p["objects"].as_array().unwrap().len()), (Some(215), 0));
        assert_eq!(p["overrides"]["process"], json!({}));
    }
    #[test]
    fn orient_lays_a_bracket_flat_and_faces_work() {
        let mut m = shapes::l_bracket(40., 30., 10., 6.);
        m.map(|p| {
            let (s, c) = 0.5f64.sin_cos();
            [p[0], p[1] * c - p[2] * s, p[1] * s + p[2] * c]
        });
        let s = with(&m);
        let o = s.call("model.orient", json!({"id": 1})).unwrap();
        let z = o["info"]["size"][2].as_f64().unwrap();
        assert!([6.0, 10.0, 30.0, 40.0].iter().any(|t| (z - t).abs() < 0.01), "{z}");
        let r = [[0., -1., 0.], [1., 0., 0.], [0., 0., 1.]];
        assert!((euler(&r)[2] - 90.0).abs() < 1e-9);
    }
    #[test]
    fn arrange_separates_copies() {
        let s = with(&shapes::cuboid(30., 30., 5.));
        for _ in 0..5 {
            s.call("model.duplicate", json!({"id": 1})).unwrap();
        }
        let n = s.call("project.get", json!({})).unwrap()["objects"].as_array().unwrap().len();
        let c = s.call("model.cut", json!({"id": 1, "z": 1.0})).unwrap();
        assert_eq!(c.as_array().unwrap().len(), n + 1);
        assert!(c.as_array().unwrap().iter().all(|o| o["info"]["min"][2].as_f64().unwrap().abs() < 1e-6 && o["info"]["watertight"] == true));
        assert!(s.call("model.cut", json!({"id": 2, "z": 1000.0})).is_err());
        let o = s.call("model.arrange", json!({})).unwrap();
        let b: Vec<(V3, V3)> = o.as_array().unwrap().iter().map(|o| (serde_json::from_value(o["info"]["min"].clone()).unwrap(), serde_json::from_value(o["info"]["max"].clone()).unwrap())).collect();
        for i in 0..b.len() {
            for j in 0..i {
                let overlap = (0..2).all(|k| b[i].0[k] < b[j].1[k] + 5.0 && b[j].0[k] < b[i].1[k] + 5.0);
                assert!(!overlap);
            }
        }
    }
}
