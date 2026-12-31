//! Turns a job into ordered 2D toolpaths per layer.

use crate::field::{Field, FieldMode, Layer};
use crate::lines::LineZone;
use crate::geom::*;
use crate::infill::{self, Ctx, Lightning, Near};
use crate::mesh::Mesh;
use crate::profiles::{Preset, Raw};
use crate::region::{self, Modifier, Purpose, Style, Styles};
use crate::settings::{Filament, Printer, Process};
use crate::{slice, support, walls, Error, Result};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Debug, Default)]
pub struct Object {
    pub name: String,
    /// Plate coordinates.
    pub mesh: Mesh,
    /// 1-based filament slot.
    pub slot: u8,
    /// Settings that differ from the print's; see `region::local_keys`.
    pub settings: Raw,
    /// Later modifiers win where they overlap.
    pub mods: Vec<Modifier>,
    /// Directions of solid lines, in plate coordinates.
    pub lines: Vec<LineZone>,
}

/// From height `z` on, switch filament, pause, run G-code or change retraction.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Change {
    pub z: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot: Option<u8>,
    #[serde(default)]
    pub pause: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gcode: Option<String>,
    /// Retraction length in mm, used by the retraction test.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retraction: Option<f64>,
}

#[derive(Clone, Debug, Default)]
pub struct Job {
    pub printer: Preset<Printer>,
    pub process: Preset<Process>,
    pub filaments: Vec<Preset<Filament>>,
    pub objects: Vec<Object>,
    pub changes: Vec<Change>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Role {
    Travel,
    OuterWall,
    InnerWall,
    OverhangWall,
    SparseInfill,
    SolidInfill,
    TopSurface,
    BottomSurface,
    Bridge,
    GapInfill,
    Ironing,
    Support,
    SupportInterface,
    Brim,
    Skirt,
    PrimeTower,
    Custom,
}
impl Role {
    pub const NAMES: [&'static str; 17] = [
        "travel", "outer wall", "inner wall", "overhang wall", "sparse infill", "internal solid infill", "top surface", "bottom surface",
        "bridge", "gap infill", "ironing", "support", "support interface", "brim", "skirt", "prime tower", "custom",
    ];
    pub fn name(self) -> &'static str {
        Self::NAMES[self as usize]
    }
}

/// One continuous extrusion in the XY plane of its layer.
#[derive(Clone, Debug)]
pub struct Ex {
    pub role: Role,
    /// Closed loops repeat their first point.
    pub pts: Path,
    /// One width for the whole path, or one per point.
    pub w: Vec<f64>,
    /// Vertical shift and thickness scale, in units of local layer thickness.
    pub shift: f64,
    pub thick: f64,
    pub flow: f64,
    /// Speed per segment; empty = role speed.
    pub speed: Vec<f64>,
    pub spiral: bool,
    /// Index into `Plan::styles`.
    pub style: usize,
    /// Position in the job's object list plus one; 0 = shared.
    pub object: u16,
}
impl Ex {
    pub fn new(role: Role, pts: Path, w: f64) -> Ex {
        Ex { role, pts, w: vec![w], shift: 0.0, thick: 1.0, flow: 1.0, speed: vec![], spiral: false, style: 0, object: 0 }
    }
    pub fn width(&self, i: usize) -> f64 {
        self.w[i.min(self.w.len() - 1)]
    }
    pub fn closed(&self) -> bool {
        self.pts.len() > 2 && self.pts[0].dist(self.pts[self.pts.len() - 1]) < 1e-6
    }
}

/// Everything one filament prints in one layer.
#[derive(Clone, Debug)]
pub struct Group {
    pub slot: u8,
    pub paths: Vec<Ex>,
}

#[derive(Clone, Debug)]
pub struct PlanLayer {
    pub layer: Layer,
    /// Nominal height, for display and height-based changes.
    pub z: f64,
    /// Raft offset added to every nozzle height.
    pub lift: f64,
    pub groups: Vec<Group>,
    /// Part outline, used to decide whether a travel needs a retraction.
    pub outline: Region,
    pub pause: Option<String>,
    /// User G-code run at the start of the layer.
    pub gcode: Vec<String>,
    pub retraction: Option<f64>,
    /// Slot changes forced at the start of this layer by the user.
    pub planar: bool,
}

#[derive(Clone, Debug)]
pub struct Tower {
    pub rect: BBox2,
    /// Room reserved for each filament change, along Y.
    pub band: f64,
    pub last_layer: usize,
}

pub struct Plan {
    pub field: Field,
    pub layers: Vec<PlanLayer>,
    pub tower: Option<Tower>,
    pub warnings: Vec<String>,
    pub first_layer: BBox2,
    pub bbox: BBox2,
    pub widths: Widths,
    pub styles: Vec<Style>,
}

#[derive(Clone, Copy, Debug)]
pub struct Widths {
    pub first: f64,
    pub outer: f64,
    pub inner: f64,
    pub top: f64,
    pub sparse: f64,
    pub solid: f64,
    pub support: f64,
}
impl Widths {
    pub fn new(p: &Process, d: f64) -> Widths {
        let def = if p.line_width > 0.0 { p.line_width } else { d * 1.08 };
        let g = |x: f64, k: f64| if x > 0.0 { x } else if p.line_width > 0.0 { p.line_width } else { d * k };
        Widths {
            first: if p.initial_layer_line_width > 0.0 { p.initial_layer_line_width } else { (d * 1.22).max(def) },
            outer: g(p.outer_wall_line_width, 1.05),
            inner: g(p.inner_wall_line_width, 1.12),
            top: g(p.top_surface_line_width, 1.05),
            sparse: g(p.sparse_infill_line_width, 1.12),
            solid: g(p.internal_solid_infill_line_width, 1.08),
            support: g(p.support_line_width, 1.05),
        }
    }
}

pub struct Progress<'a> {
    pub cancel: &'a AtomicBool,
    pub report: &'a (dyn Fn(&str, f64) + Sync),
}
impl Progress<'_> {
    pub fn check(&self) -> Result<()> {
        if self.cancel.load(Ordering::Relaxed) { Err(Error::Slice("Cancelled.".into())) } else { Ok(()) }
    }
}

/// Region of one filament in one layer of one object.
struct Cell {
    object: u16,
    slot: u8,
    /// Style of the walls.
    style: usize,
    region: Region,
    /// Styles of the interior; together they cover `region`.
    fills: Vec<(usize, Region)>,
}
impl Cell {
    /// Splits by a modifier. `f` maps a style to its changed version.
    fn split(self, r: &Region, walls: bool, slot: Option<u8>, f: &dyn Fn(usize) -> usize) -> Vec<Cell> {
        let inside = opening(&intersect(&self.region, r), 0.05);
        if inside.is_empty() {
            return vec![self];
        }
        let mut fin = vec![];
        let mut fout = vec![];
        for (st, a) in self.fills {
            fin.push((f(st), intersect(&a, r)));
            fout.push((st, diff(&a, r)));
        }
        fin.retain(|x| !x.1.is_empty());
        fout.retain(|x| !x.1.is_empty());
        if !walls {
            fout.extend(fin);
            return vec![Cell { object: self.object, slot: self.slot, style: self.style, region: self.region, fills: fout }];
        }
        let outside = opening(&diff(&self.region, r), 0.05);
        let mut v = vec![Cell { object: self.object, slot: slot.unwrap_or(self.slot), style: f(self.style), region: inside, fills: fin }];
        if !outside.is_empty() {
            v.push(Cell { object: self.object, slot: self.slot, style: self.style, region: outside, fills: fout });
        }
        v
    }
}

pub fn plan(job: &Job, pr: &Progress) -> Result<Plan> {
    let ps = &job.process.settings;
    let mc = &job.printer.settings;
    let mut warnings = vec![];
    validate(job, &mut warnings)?;
    let wd = Widths::new(ps, mc.nozzle_diameter);
    (pr.report)("Shaping layers", 0.0);

    let mut all = Mesh::default();
    job.objects.iter().for_each(|o| all.append(&o.mesh));
    let mut spec = ps.field()?;
    if ps.spiral_mode && spec.mode != FieldMode::Planar {
        warnings.push("Spiral vase prints planar layers only. The layer shape was ignored.".into());
        spec.mode = FieldMode::Planar;
    }
    let lh = ps.layer_height;
    let first = ps.initial_layer_print_height;
    let base = ps.np_base_height.max(first);
    let mut field = Field::build(&spec, &all, &mc.tool(), base, ps.np_cap_height, ps.np_shell_layers as usize, lh);
    if let Some(s) = &mut field.shell {
        s.first = first;
    }
    field_warnings(&field, mc, &mut warnings);
    let adaptive = ps.adaptive_layers && field.is_planar();
    let profile = if adaptive { Some(adaptive_heights(&all, ps, mc)) } else { None };
    let layers = field.layers(&all, first, &|z| profile.as_ref().map_or(lh, |p| p(z)));
    if layers.is_empty() {
        return Err(Error::Slice("The model is thinner than one layer.".into()));
    }
    if layers.len() > 100_000 {
        return Err(Error::Slice("More than 100,000 layers. Check the model scale and layer height.".into()));
    }
    pr.check()?;

    (pr.report)("Cutting the model", 0.05);
    let (lo, hi) = all.bounds();
    let bb = BBox2 { min: p2(lo[0], lo[1]), max: p2(hi[0], hi[1]) };
    let windows: Vec<Option<Region>> = layers.par_iter().map(|l| field.window(l, bb)).collect();
    let n = layers.len();
    let nominal: Vec<f64> = {
        let mid = field.g(bb.center());
        layers.iter().map(|l| if l.curved { (l.zeta + mid).clamp(field.base, hi[2]) } else { l.zeta }).collect()
    };
    // Unwindowed part per layer, and printable cells per layer.
    let mut full: Vec<Region> = vec![vec![]; n];
    let mut cells: Vec<Vec<Cell>> = (0..n).map(|_| vec![]).collect();
    let mut broken = 0;
    let styles = Styles::new(ps, mc.nozzle_diameter);
    let mut hold: Vec<Vec<Region>> = vec![vec![]; 4];
    let any_support = job.objects.iter().any(|o| supported(o, ps));
    for (oi, o) in job.objects.iter().enumerate() {
        let shrink = job.filaments.get(o.slot as usize - 1).map_or(100.0, |f| f.settings.filament_shrink);
        let mut mesh = o.mesh.clone();
        if (shrink - 100.0).abs() > 1e-6 {
            let (l, h) = mesh.bounds();
            let c = [(l[0] + h[0]) / 2.0, (l[1] + h[1]) / 2.0];
            let k = 100.0 / shrink;
            mesh.map(|p| [c[0] + (p[0] - c[0]) * k, c[1] + (p[1] - c[1]) * k, p[2]]);
        }
        let mut secs: Vec<slice::Section> = vec![Default::default(); n];
        for curved in [false, true] {
            let ids: Vec<usize> = (0..n).filter(|&i| layers[i].curved == curved).collect();
            if ids.is_empty() {
                continue;
            }
            let m = if curved { field.flatten(&mesh) } else { mesh.clone() };
            let zs: Vec<f64> = ids.iter().map(|&i| layers[i].zeta - layers[i].dz * 0.5).collect();
            for (i, s) in ids.iter().zip(slice::slice(&m, &zs, ps.slice_closing_radius)) {
                secs[*i] = s;
            }
        }
        broken += secs.iter().map(|s| s.open).sum::<usize>();
        let base = styles.derive(0, oi << 16, &o.settings);
        let areas: Vec<Vec<Region>> = o.mods.iter().map(|m| region::areas(&m.volume, &o.mesh, &field, &layers, bb)).collect();
        for (m, a) in o.mods.iter().zip(&areas) {
            let k = match m.purpose {
                Purpose::Settings => continue,
                Purpose::SupportEnforcer => 0,
                Purpose::SupportBlocker => 1,
                Purpose::SeamEnforcer => 2,
                Purpose::SeamBlocker => 3,
            };
            add(&mut hold[k], a);
        }
        if any_support && !supported(o, ps) {
            // Nothing under this object: block its whole footprint.
            let foot = offset(&union_all(&secs.iter().flat_map(|s| s.region.iter().cloned()).collect::<Vec<_>>()), 1.0);
            add(&mut hold[1], &vec![foot; n]);
        }
        let earlier: Vec<Region> = if oi > 0 { full.clone() } else { vec![] };
        let done: Vec<(Region, Vec<Cell>)> = secs
            .par_iter()
            .enumerate()
            .map(|(i, s)| {
                let mut s = s.clone();
                s.region = compensate(&s.region, ps, i == 0);
                if oi > 0 {
                    // Overlapping objects: the first one listed keeps the shared volume.
                    s.region = diff(&s.region, &earlier[i]);
                }
                let forced = job.changes.iter().filter(|c| c.slot.is_some() && c.z <= nominal[i] + 1e-6).max_by(|a, b| a.z.total_cmp(&b.z)).and_then(|c| c.slot);
                let split = match forced {
                    Some(f) => vec![(f, s.region.clone())],
                    None => slice::split_paint(&s, o.slot, ps.paint_depth),
                };
                let c = split
                    .into_iter()
                    .map(|(slot, r)| (slot, windows[i].as_ref().map_or_else(|| r.clone(), |w| opening(&intersect(&r, w), 0.05))))
                    .filter(|c| !c.1.is_empty())
                    .map(|(slot, r)| Cell { object: oi as u16 + 1, slot, style: base, fills: vec![(base, r.clone())], region: r })
                    .collect::<Vec<_>>();
                let c = o.mods.iter().zip(&areas).enumerate().filter(|(_, (m, a))| m.purpose == Purpose::Settings && !a[i].is_empty()).fold(c, |c, (k, (m, a))| {
                    let f = |st| styles.derive(st, (oi << 16) + k + 1, &m.settings);
                    // A change by height is the user's explicit choice of filament for the layer.
                    let slot = m.slot.filter(|_| forced.is_none());
                    c.into_iter().flat_map(|c| c.split(&a[i], region::splits_walls(m), slot, &f)).collect()
                });
                (s.region, c)
            })
            .collect();
        for (i, (r, c)) in done.into_iter().enumerate() {
            if full[i].is_empty() { full[i] = r } else if !r.is_empty() { full[i] = union(&full[i], &r) }
            cells[i].extend(c);
        }
    }
    if broken > 0 {
        warnings.push(format!("The mesh has holes: {broken} contours could not be closed. If the preview looks wrong, repair the model in a mesh editor and load it again."));
    }
    pr.check()?;

    // Curved layers are laid out over the whole footprint; above the part they hold nothing.
    let n = (0..n).rev().find(|&i| !cells[i].is_empty()).map_or(0, |i| i + 1);
    if n == 0 {
        return Err(Error::Slice("Nothing to print: the model has no solid layers.".into()));
    }
    let (mut layers, mut nominal, mut windows) = (layers, nominal, windows);
    layers.truncate(n);
    nominal.truncate(n);
    windows.truncate(n);
    full.truncate(n);
    cells.truncate(n);
    hold.iter_mut().for_each(|h| h.truncate(n));
    // Body layers that the curved skin replaces completely.
    let n = if field.shell.is_some() {
        let end = layers.iter().position(|l| l.curved).unwrap_or(n);
        let from = (0..end).rev().find(|&i| !cells[i].is_empty()).map_or(0, |i| i + 1);
        layers.drain(from..end);
        nominal.drain(from..end);
        windows.drain(from..end);
        full.drain(from..end);
        cells.drain(from..end);
        hold.iter_mut().filter(|h| h.len() >= end).for_each(|h| { h.drain(from..end); });
        layers.len()
    } else {
        n
    };

    (pr.report)("Finding surfaces", 0.2);
    let cover = coverage(&field, &layers, &full, &windows, bb);
    let [enforce, block, seam_on, seam_off]: [Vec<Region>; 4] = hold.try_into().unwrap();
    let supports = if any_support || !enforce.is_empty() {
        (pr.report)("Building supports", 0.25);
        let dz: Vec<f64> = layers.iter().map(|l| l.dz).collect();
        // Shells of TopSurface mode sit on the body and never need support.
        let end = if field.shell.is_some() { layers.iter().position(|l| l.curved).unwrap_or(n) } else { n };
        let mut sp = ps.clone();
        sp.enable_support = any_support;
        let cut = |v: &'_ Vec<Region>| v.get(..end).map_or(vec![], |v| v.to_vec());
        let (block, enforce) = (cut(&block), cut(&enforce));
        let mut s = support::generate(&support::Input {
            part: &cover[..end],
            dz: &dz[..end],
            settings: &sp,
            line_w: wd.support,
            bed: bed_region(mc),
            blockers: &block,
            enforcers: &enforce,
        });
        s.resize(n, Default::default());
        s
    } else {
        vec![Default::default(); n]
    };
    pr.check()?;

    let styles = styles.finish();
    let lightning = styles.iter().find(|s| s.ps.sparse_infill_pattern == "lightning").map_or(vec![], |s| lightning_layers(&layers, &cover, &s.ps, &s.wd));
    let cx = LayerCx { ps, wd: &wd, styles: &styles, field: &field, layers: &layers, cover: &cover, supports: &supports, lightning: &lightning, lines: job.objects.iter().map(|o| &o.lines[..]).collect(), nozzle: mc.nozzle_diameter };
    let done = std::sync::atomic::AtomicUsize::new(0);
    let units: Vec<Vec<Unit>> = (0..n)
        .into_par_iter()
        .map(|i| {
            if pr.cancel.load(Ordering::Relaxed) {
                return vec![];
            }
            let r = cx.units(i, &cells[i]);
            let k = done.fetch_add(1, Ordering::Relaxed);
            if k % 16 == 0 {
                (pr.report)("Generating toolpaths", 0.35 + 0.45 * k as f64 / n as f64);
            }
            r
        })
        .collect();
    pr.check()?;

    (pr.report)("Ordering toolpaths", 0.8);
    assemble(job, field, layers, nominal, cover, units, wd, warnings, bb, styles, [seam_on, seam_off])
}

fn supported(o: &Object, ps: &Process) -> bool {
    let mut p = Process { enable_support: ps.enable_support, ..Default::default() };
    if let Some(v) = o.settings.get("enable_support") {
        p.set("enable_support", v);
    }
    p.enable_support
}
fn add(to: &mut Vec<Region>, a: &[Region]) {
    to.resize(a.len(), vec![]);
    for (t, r) in to.iter_mut().zip(a) {
        *t = if t.is_empty() { r.clone() } else { union(t, r) };
    }
}

/// Whether objects are printed one after the other.
pub fn by_object(job: &Job) -> bool {
    job.process.settings.print_sequence == "by object" && job.objects.len() > 1
}

fn validate(job: &Job, w: &mut Vec<String>) -> Result<()> {
    let (pp, mc) = (&job.process.settings, &job.printer.settings);
    let set = p2(pp.manual_park_x, pp.manual_park_y);
    if set.x >= 0.0 && set.y >= 0.0 && contains(&exclude_region(mc), set) {
        return Err(Error::Slice(format!("The park position {:.0}, {:.0} lies in an area this printer reserves. Choose another, or set it to -1 for automatic.", set.x, set.y)));
    }
    if by_object(job) {
        if job.process.settings.raft_layers > 0 {
            return Err(Error::Slice("Printing by object does not work with a raft. Turn off the raft or print by layer.".into()));
        }
        let mut h: Vec<f64> = job.objects.iter().map(|o| o.mesh.bounds().1[2]).collect();
        h.sort_by(f64::total_cmp);
        let limit = job.printer.settings.np_gantry_height;
        if h[h.len() - 2] > limit {
            return Err(Error::Slice(format!("Printing by object allows only the tallest object to be higher than {limit:.0} mm, the space below the gantry. Print by layer instead.")));
        }
    }
    let (ps, mc) = (&job.process.settings, &job.printer.settings);
    let e = |m: String| Err(Error::Slice(m));
    if job.objects.is_empty() {
        return e("Add a model first.".into());
    }
    if job.filaments.is_empty() {
        return e("Choose a filament first.".into());
    }
    let ns = job.filaments.len();
    let used = job.objects.iter().map(|o| o.slot).chain(job.changes.iter().filter_map(|c| c.slot)).chain(job.objects.iter().flat_map(|o| o.mesh.paint.iter().copied().chain(o.mods.iter().filter_map(|m| m.slot))));
    if let Some(s) = used.max().filter(|&s| s as usize > ns) {
        return e(format!("Filament slot {s} is used but only {ns} filaments are set up."));
    }
    if job.objects.iter().any(|o| o.slot == 0) {
        return e("Every object needs a filament slot.".into());
    }
    if ps.layer_height > mc.nozzle_diameter * 0.8 + 1e-9 {
        return e(format!("Layer height {:.2} mm is too thick for a {:.1} mm nozzle. Use {:.2} mm or less.", ps.layer_height, mc.nozzle_diameter, mc.nozzle_diameter * 0.8));
    }
    if ps.initial_layer_print_height > mc.nozzle_diameter * 0.9 {
        return e("The first layer is too thick for this nozzle.".into());
    }
    if ps.layer_height > mc.max_layer_height + 1e-9 {
        w.push(format!("Layer height is above the printer's {:.2} mm maximum.", mc.max_layer_height));
    }
    let raft = raft_height(ps);
    if ps.initial_layer_print_height + mc.z_offset < 0.05 {
        return e(format!("A Z offset of {:.2} mm would press the nozzle into the build plate on the {:.2} mm first layer. Set offsets this large in the printer's firmware.", mc.z_offset, ps.initial_layer_print_height));
    }
    let top = job.objects.iter().map(|o| o.mesh.bounds().1[2]).fold(0.0, f64::max);
    if job.changes.iter().any(|c| c.z > top) {
        w.push(format!("A color change or pause lies above the {top:.1} mm tall print and is skipped."));
    }
    for o in &job.objects {
        region::check(&o.settings, true)?;
        for m in &o.mods {
            region::check(&m.settings, false)?;
            if m.slot == Some(0) {
                return e("A modifier's filament slot starts at 1.".into());
            }
        }
        let (lo, hi) = o.mesh.bounds();
        let eps = 1e-3;
        let (x0, y0) = (mc.bed_origin_x, mc.bed_origin_y);
        let mut out = lo[0] < x0 - eps || lo[1] < y0 - eps || hi[0] > x0 + mc.bed_x + eps || hi[1] > y0 + mc.bed_y + eps;
        if mc.bed_round {
            let c = p2(x0 + mc.bed_x / 2.0, y0 + mc.bed_y / 2.0);
            out |= o.mesh.v.iter().any(|v| p2(v[0], v[1]).dist(c) > mc.bed_x / 2.0 + eps);
        }
        if out {
            return e(format!("'{}' is outside the build plate.", o.name));
        }
        if hi[2] + raft + mc.z_offset.max(0.0) > mc.printable_height + eps {
            return e(format!("'{}' is {:.1} mm tall; the printer can reach {:.1} mm.", o.name, hi[2], mc.printable_height));
        }
        let ex = exclude_region(mc);
        if !ex.is_empty() && !intersect(&[BBox2 { min: p2(lo[0], lo[1]), max: p2(hi[0], hi[1]) }.rect()], &ex).is_empty() {
            w.push(format!("'{}' may touch the printer's excluded bed area.", o.name));
        }
    }
    let temps: Vec<i64> = job.filaments.iter().map(|f| f.settings.bed_temperature).collect();
    if let (Some(a), Some(b)) = (temps.iter().min(), temps.iter().max()) {
        if b - a > 20 {
            w.push(format!("Filaments want bed temperatures from {a} to {b} °C. The first filament's value is used."));
        }
    }
    Ok(())
}

fn field_warnings(f: &Field, mc: &Printer, w: &mut Vec<String>) {
    if f.is_planar() {
        return;
    }
    if f.limited < 0.98 {
        w.push(format!(
            "The layer shape was reduced to {:.0}% of the request so the toolhead clears the part (nozzle protrusion {:.1} mm). Steepest slope: {:.1}°.",
            f.limited * 100.0, mc.np_nozzle_height, f.max_slope_deg
        ));
    }
    if f.shell.as_ref().is_some_and(|s| s.region.is_empty()) {
        w.push("No top surface is both sloped and reachable, so everything prints planar.".into());
    } else {
        w.push("Curved layers rely on the toolhead clearance values of the printer profile. Measure your nozzle protrusion before the first curved print and watch it start.".into());
    }
}

pub fn bed_region(mc: &Printer) -> Region {
    let o = p2(mc.bed_origin_x, mc.bed_origin_y);
    let r = BBox2 { min: o, max: o + p2(mc.bed_x, mc.bed_y) };
    let bed = if mc.bed_round {
        (0..90).map(|k| r.center() + p2(mc.bed_x / 2.0, 0.0).rot(k as f64 * std::f64::consts::TAU / 90.0)).collect()
    } else {
        r.rect()
    };
    diff(&[bed], &exclude_region(mc))
}
fn exclude_region(mc: &Printer) -> Region {
    let p: Path = mc.bed_exclude_area.split(',').filter_map(|s| s.split_once('x')).filter_map(|(a, b)| Some(p2(a.trim().parse().ok()?, b.trim().parse().ok()?))).collect();
    if p.len() < 3 { vec![] } else { union_all(&[if ring_area(&p) < 0.0 { p.into_iter().rev().collect() } else { p }]) }
}
fn raft_height(ps: &Process) -> f64 {
    if ps.raft_layers == 0 { 0.0 } else { ps.initial_layer_print_height + (ps.raft_layers - 1) as f64 * ps.layer_height + ps.raft_contact_distance }
}

fn compensate(r: &[Path], ps: &Process, first: bool) -> Region {
    let mut r = r.to_vec();
    if ps.xy_contour_compensation != 0.0 || ps.xy_hole_compensation != 0.0 {
        r = islands(&r)
            .into_iter()
            .flat_map(|isl| {
                let outer = offset(&isl[..1], ps.xy_contour_compensation);
                let holes: Region = isl[1..].iter().map(|h| h.iter().rev().copied().collect()).collect();
                diff(&outer, &offset(&holes, ps.xy_hole_compensation))
            })
            .collect();
    }
    if first && ps.elefant_foot_compensation > 0.0 {
        let s = offset(&r, -ps.elefant_foot_compensation);
        // Do not erase features that are thinner than the compensation.
        if area(&s) > area(&r) * 0.3 {
            r = s;
        }
    }
    r.iter().map(|p| simplify(p, ps.resolution, true)).filter(|p| p.len() > 2).collect()
}

/// Height profile from surface slope: cusp height stays below a tolerance.
fn adaptive_heights(m: &Mesh, ps: &Process, mc: &Printer) -> impl Fn(f64) -> f64 {
    let (_, hi) = m.bounds();
    let step = 0.05;
    let n = (hi[2] / step).ceil() as usize + 1;
    let mut flat = vec![0f64; n];
    for t in &m.t {
        let [a, b, c] = m.tri(t);
        let nz = crate::mesh::normalize(crate::mesh::cross(crate::mesh::sub(b, a), crate::mesh::sub(c, a)))[2].abs();
        // Perfectly flat faces have no staircase.
        if nz > 0.999 {
            continue;
        }
        let z0 = a[2].min(b[2]).min(c[2]);
        let z1 = a[2].max(b[2]).max(c[2]);
        for v in &mut flat[(z0 / step).max(0.0) as usize..=((z1 / step).max(0.0) as usize).min(n - 1)] {
            *v = v.max(nz);
        }
    }
    let (lo, up) = (mc.min_layer_height, mc.max_layer_height.min(mc.nozzle_diameter * 0.75));
    let cusp = ps.layer_height * (0.9 - 0.75 * ps.adaptive_quality);
    let mut h: Vec<f64> = flat.iter().map(|&f| if f < 1e-3 { up } else { (cusp / f).clamp(lo, up) }).collect();
    // Neighbouring layers may differ by a limited amount.
    let g = 0.25 * step;
    (1..n).for_each(|i| h[i] = h[i].min(h[i - 1] + g));
    (0..n - 1).rev().for_each(|i| h[i] = h[i].min(h[i + 1] + g));
    move |z: f64| {
        let mut k = h[((z / step) as usize).min(n - 1)];
        // A thick layer must not reach into a zone that wants thin ones.
        for _ in 0..3 {
            let e = (((z + k) / step) as usize).min(n - 1);
            k = h[(z / step) as usize % n..=e.max((z / step) as usize % n)].iter().cloned().fold(k, f64::min);
        }
        (k / 0.01).round() * 0.01
    }
}

/// Part area per layer as seen from its neighbours. Outside a curved layer's
/// window the adjacent planar zone stands in for it.
fn coverage(f: &Field, layers: &[Layer], full: &[Region], win: &[Option<Region>], bb: BBox2) -> Vec<Region> {
    if f.is_planar() || f.shell.is_some() {
        return full.to_vec();
    }
    let base = layers.iter().rposition(|l| !l.curved && l.zeta <= f.base + 1e-6);
    let cap = layers.iter().position(|l| !l.curved && l.zeta > f.cap);
    (0..layers.len())
        .into_par_iter()
        .map(|i| {
            let (l, Some(w)) = (&layers[i], &win[i]) else { return full[i].clone() };
            let mut r = intersect(&full[i], w);
            let outside = diff(&[bb.grown(1.0).rect()], w);
            for isl in islands(&outside) {
                // Decide by height which planar zone fills this gap.
                let c = isl[0].iter().fold(p2(0.0, 0.0), |a, &b| a + b) * (1.0 / isl[0].len() as f64);
                let low = l.zeta + f.g(c) < (f.base + f.cap.min(f.base + 1e6)) * 0.5;
                if let Some(k) = if low { base } else { cap } {
                    r.extend(intersect(&full[k], &isl));
                }
            }
            closing(&union_all(&r), 0.01)
        })
        .collect()
}

struct LayerCx<'a> {
    styles: &'a [Style],
    ps: &'a Process,
    wd: &'a Widths,
    field: &'a Field,
    layers: &'a [Layer],
    cover: &'a [Region],
    supports: &'a [support::SupportLayer],
    lightning: &'a [Vec<Path>],
    /// Line plans by object.
    lines: Vec<&'a [LineZone]>,
    nozzle: f64,
}

/// An island with its walls and fills, printed as one block.
struct Unit {
    slot: u8,
    style: usize,
    at: P2,
    walls: Vec<(usize, Ex)>,
    gaps: Vec<Ex>,
    fills: Vec<Ex>,
    ironing: Vec<Ex>,
    support: bool,
}

impl LayerCx<'_> {
    fn units(&self, i: usize, cells: &[Cell]) -> Vec<Unit> {
        let mut out: Vec<Unit> = cells.iter().flat_map(|c| islands(&c.region).into_iter().map(|isl| {
            let mut u = self.island(i, c, &isl);
            u.walls.iter_mut().map(|w| &mut w.1).chain(&mut u.gaps).chain(&mut u.fills).chain(&mut u.ironing).for_each(|e| e.object = c.object);
            u
        }).collect::<Vec<_>>()).collect();
        out.extend(self.support_units(i));
        out
    }

    fn island(&self, i: usize, cell: &Cell, region: &Region) -> Unit {
        let slot = cell.slot;
        let Style { ps, wd } = &self.styles[cell.style];
        let l = &self.layers[i];
        let n = self.layers.len();
        let h = l.dz;
        let first = i == 0;
        let shell = self.field.shell.is_some() && l.curved;
        let w = |x: f64| if first { wd.first } else { x };
        let mut u = Unit { slot, style: cell.style, at: region[0][0], walls: vec![], gaps: vec![], fills: vec![], ironing: vec![], support: false };

        let spiral = ps.spiral_mode && i >= ps.bottom_shell_layers.max(1) as usize;
        let mut count = ps.wall_loops as usize;
        if ps.alternate_extra_wall && i % 2 == 1 && !ps.spiral_mode {
            count += 1;
        }
        if ps.spiral_mode {
            count = 1;
        }
        let above = self.cover.get(i + 1).filter(|_| !shell);
        let is_top = |r: &Region| above.is_none_or(|a| area(&diff(r, a)) > area(r) * 0.95);
        if ps.only_one_wall_top && (shell || is_top(region)) {
            count = count.min(1);
        }
        let ws = walls::walls(
            region,
            &walls::WallSpec { count, outer_w: w(wd.outer), inner_w: w(wd.inner), h, gaps: ps.detect_thin_wall && !spiral, min_w: self.nozzle * 0.35 },
        );
        let below = if i > 0 { Some(&self.cover[i - 1]) } else { None };
        let over = below.filter(|_| !shell).and_then(|b| Overhang::new(region, b, w(wd.outer), ps));
        let brick_top = above.map(|a| offset(a, -wd.inner * 0.5));
        let brick_low = below.map(|b| offset(b, -wd.inner * 0.5));
        for lp in ws.loops {
            let ww = if lp.depth == 0 { w(wd.outer) } else { w(wd.inner) };
            let mut e = Ex::new(if lp.depth == 0 { Role::OuterWall } else { Role::InnerWall }, lp.pts, ww);
            if let Some(x) = lp.extra {
                e.w = x.iter().map(|x| ww + x).collect();
                e.w.push(e.w[0]);
            }
            e.pts.push(e.pts[0]);
            if fuzzy(ps, lp.depth) && !first {
                fuzz(&mut e, ps, i as u64);
            }
            if spiral {
                e.spiral = true;
            } else if ps.brick_layers && lp.depth % 2 == 1 && !first && !shell {
                // Raised half a layer; full thickness, except where the column starts or ends.
                let inside = |r: &Option<Region>| r.as_ref().is_some_and(|r| {
                    let x = EdgeIndex::new(r);
                    e.pts.iter().all(|&p| x.contains(p))
                });
                let (up, dn) = (inside(&brick_top), inside(&brick_low) && i > 1);
                (e.shift, e.thick) = match (up, dn) {
                    (true, true) => (0.5, 1.0),
                    (true, false) => (0.5, 1.5),
                    (false, true) => (0.0, 0.5),
                    (false, false) => (0.0, 1.0),
                };
            }
            if let Some(o) = &over {
                o.apply(&mut e);
            }
            u.walls.push((lp.depth, e));
        }
        for g in ws.gaps {
            let mut e = Ex::new(Role::GapInfill, g.pts, 0.0);
            e.w = g.w;
            u.gaps.push(e);
        }
        u.walls.iter_mut().for_each(|w| w.1.style = cell.style);
        u.gaps.iter_mut().for_each(|g| g.style = cell.style);
        if spiral || ws.inner.is_empty() {
            return u;
        }
        let zones = self.lines[cell.object as usize - 1];
        if let [(st, _)] = cell.fills[..] {
            self.fills(i, n, shell, &ws.inner, st, zones, &mut u);
        } else {
            for (st, r) in &cell.fills {
                self.fills(i, n, shell, &intersect(&ws.inner, r), *st, zones, &mut u);
            }
        }
        u
    }

    fn fills(&self, i: usize, n: usize, shell: bool, inner: &Region, style: usize, zones: &[LineZone], u: &mut Unit) {
        let Style { ps, wd } = &self.styles[style];
        let (f0, i0) = (u.fills.len(), u.ironing.len());
        let l = &self.layers[i];
        let h = l.dz;
        let first = i == 0;
        let sliver = wd.solid * 0.35;
        let (top, mut bottom, mut internal): (Region, Region, Region);
        if shell {
            let last = i + 1 == n;
            top = if last { inner.clone() } else { vec![] };
            bottom = vec![];
            internal = vec![];
        } else {
            let shells = |cnt: i64, th: f64| -> usize {
                if cnt == 0 { 0 } else { cnt.max((th / ps.layer_height - 0.01).ceil() as i64) as usize }
            };
            let nt = shells(ps.top_shell_layers, ps.top_shell_thickness);
            let nb = shells(ps.bottom_shell_layers, ps.bottom_shell_thickness);
            let none: Region = vec![];
            let at = |k: isize| if k < 0 || k as usize >= n || (self.field.shell.is_some() && self.layers[k as usize].curved) { &none } else { &self.cover[k as usize] };
            top = if nt > 0 { opening(&diff(inner, at(i as isize + 1)), sliver) } else { vec![] };
            bottom = if nb > 0 { opening(&diff(inner, at(i as isize - 1)), sliver) } else { vec![] };
            internal = inner.clone();
            if ps.sparse_infill_density < 99.5 {
                for k in (1..=nt as isize).map(|k| i as isize + k).chain((1..=nb as isize).map(|k| i as isize - k)) {
                    if internal.is_empty() {
                        break;
                    }
                    internal = intersect(&internal, at(k));
                }
            } else {
                internal = vec![];
            }
            if let Some(s) = self.field.shell.as_ref().filter(|s| !s.region.is_empty()) {
                // Two solid body layers under the curved shells carry them over the infill.
                let bb = BBox2::of(inner);
                let near = crate::field::level_region(bb, 0.8, |p| l.zeta + 2.0 * l.dz - (self.field.g(p) - s.count as f64 * s.dz));
                internal = diff(&internal, &intersect(&s.region, &near));
            }
        }
        // Solid areas grow into the sparse infill so their edges rest on something.
        let mut solid = diff(inner, &opening(&internal, sliver));
        if !internal.is_empty() {
            solid = intersect(&offset(&solid, wd.solid), inner);
        }
        let mut sparse = opening(&diff(inner, &solid), sliver);
        if ps.minimum_sparse_infill_area > 0.0 && !sparse.is_empty() {
            let (keep, small): (Vec<Region>, Vec<Region>) = islands(&sparse).into_iter().partition(|r| area(r) > ps.minimum_sparse_infill_area);
            if !small.is_empty() {
                solid = closing(&union(&solid, &small.concat()), 0.02);
            }
            sparse = keep.concat();
        }
        if top.is_empty() && bottom.is_empty() && sparse.is_empty() && solid.is_empty() {
            return;
        }
        bottom = diff(&bottom, &top);
        // Bottom surfaces hanging in air are bridges, unless support carries them.
        let mut bridge: Region = vec![];
        if !first && !bottom.is_empty() {
            let held: Region = [&self.supports[i.saturating_sub(1)], &self.supports[i.saturating_sub(2)]].iter().flat_map(|s| s.interface.iter().chain(&s.base).cloned()).collect();
            bridge = if held.is_empty() { bottom.clone() } else { opening(&diff(&bottom, &offset(&union_all(&held), 1.0)), sliver) };
            // Curved layers creep outwards by small steps; those are not bridges.
            bridge = islands(&bridge).into_iter().filter(|r| !offset(r, -wd.solid * 1.5).is_empty()).flatten().collect();
            bottom = opening(&diff(&bottom, &bridge), sliver);
        }
        let plain = opening(&diff(&diff(&diff(&solid, &top), &bottom), &bridge), sliver);

        let clip = |r: &Region, w: f64| offset(r, -(w * 0.5 - w * ps.infill_wall_overlap / 100.0));
        let ctx = |w: f64, d: f64, a: f64| Ctx { z: l.zeta, index: i, h, s: walls::spacing(w, h), density: d, angle: a, anchor: ps.infill_anchor };
        let near = Near::default();
        let mut push = |role: Role, r: &Region, pat: &str, w: f64, a: f64, flow: f64| {
            for isl in islands(&clip(r, w)) {
                // Bridges keep the direction that spans the gap.
                let zone = if role == Role::Bridge || zones.is_empty() { None } else { crate::lines::find(zones, &BBox2::of(&isl), l.zeta - 0.5 * h) };
                if zone.is_some_and(|z| z.outline) {
                    // Like walls all the way in, so the middle is closed with lines of varying width.
                    let spec = walls::WallSpec { count: usize::MAX, outer_w: w, inner_w: w, h, gaps: true, min_w: self.nozzle * 0.35 };
                    let ws = walls::walls(&offset(&isl, w * 0.5), &spec);
                    for lp in ws.loops {
                        let mut e = Ex::new(role, lp.pts, w);
                        if let Some(x) = lp.extra {
                            e.w = x.iter().map(|x| w + x).collect();
                            e.w.push(e.w[0]);
                        }
                        e.pts.push(e.pts[0]);
                        e.flow = flow;
                        u.fills.push(e);
                    }
                    for g in ws.gaps {
                        let mut e = Ex::new(role, g.pts, 0.0);
                        (e.w, e.flow) = (g.w, flow);
                        u.fills.push(e);
                    }
                    continue;
                }
                let (pat, a) = match zone {
                    Some(z) if pat == "monotonicline" => ("alignedline", z.angle(i)),
                    Some(z) => ("alignedrectilinear", z.angle(i)),
                    None => (pat, a),
                };
                for p in infill::fill(pat, &isl, &ctx(w, if role == Role::Bridge { ps.bridge_density / 100.0 } else { 1.0 }, a), &near) {
                    if path_len(&p, false) > w * 0.3 {
                        let mut e = Ex::new(role, p, w);
                        e.flow = flow;
                        u.fills.push(e);
                    }
                }
            }
        };
        let ww = |x: f64| if first { wd.first } else { x };
        for isl in islands(&bridge) {
            let a = bridge_angle(&isl, &self.cover[i - 1], wd.solid).unwrap_or(ps.infill_direction);
            push(Role::Bridge, &isl, "alignedrectilinear", self.nozzle.max(wd.solid * 0.95), a, ps.bridge_flow);
        }
        push(Role::BottomSurface, &bottom, &ps.bottom_surface_pattern, ww(wd.solid), ps.infill_direction, ps.bottom_solid_infill_flow_ratio);
        push(Role::SolidInfill, &plain, &ps.internal_solid_infill_pattern, ww(wd.solid), ps.infill_direction, 1.0);
        push(Role::TopSurface, &top, &ps.top_surface_pattern, ww(wd.top), ps.infill_direction, ps.top_solid_infill_flow_ratio);

        if !sparse.is_empty() && ps.sparse_infill_density > 0.0 {
            let d = ps.sparse_infill_density / 100.0;
            let combine = ps.infill_combination && self.field.is_planar() && 2.0 * h <= self.nozzle * 0.8;
            let skip = combine && i % 2 == 0 && i + 1 < n && !first;
            let lines = if ps.sparse_infill_pattern == "lightning" {
                EdgeIndex::new(&clip(&sparse, wd.sparse)).clip(self.lightning.get(i).map_or(&[][..], |v| v))
            } else if skip {
                vec![]
            } else {
                let mut near = Near::default();
                if ps.sparse_infill_pattern == "supportcubic" {
                    let k = ((6.0 / h) as usize).max(1);
                    let top = self.cover.get(i + k).cloned().unwrap_or_default();
                    near.below_top = diff(&sparse, &top);
                }
                infill::fill(&ps.sparse_infill_pattern, &clip(&sparse, wd.sparse), &ctx(wd.sparse, d, ps.infill_direction), &near)
            };
            for p in lines.into_iter().filter(|p| path_len(p, false) > wd.sparse) {
                let mut e = Ex::new(Role::SparseInfill, p, wd.sparse);
                if combine && !first && i > 1 && i % 2 == 1 {
                    e.thick = 2.0;
                }
                u.fills.push(e);
            }
        }
        let iron = match ps.ironing_type.as_str() {
            "top" => !top.is_empty(),
            "topmost" => !top.is_empty() && i + 1 == n,
            "solid" => !solid.is_empty() && i > 0,
            _ => false,
        };
        if iron {
            let r = offset(if ps.ironing_type == "solid" { &solid } else { &top }, -self.nozzle * 0.4);
            let sp = ps.ironing_spacing;
            let c = Ctx { s: sp, density: 1.0, ..ctx(sp, 1.0, ps.infill_direction + 90.0) };
            for isl in islands(&r) {
                for p in infill::fill("alignedrectilinear", &isl, &c, &near) {
                    let mut e = Ex::new(Role::Ironing, p, sp + h * (1.0 - std::f64::consts::FRAC_PI_4));
                    e.flow = ps.ironing_flow / 100.0;
                    u.ironing.push(e);
                }
            }
        }
        u.fills[f0..].iter_mut().chain(&mut u.ironing[i0..]).for_each(|e| e.style = style);
    }

    fn support_units(&self, i: usize) -> Vec<Unit> {
        let s = &self.supports[i];
        if s.base.is_empty() && s.interface.is_empty() {
            return vec![];
        }
        let l = &self.layers[i];
        let w = if i == 0 { self.wd.first } else { self.wd.support };
        let p = support::paths(s, i, l.zeta, l.dz, w, self.ps);
        let mk = |v: Vec<Path>, role: Role, slot: i64| -> Option<Unit> {
            let at = v.first()?.first().copied()?;
            Some(Unit { slot: slot as u8, style: 0, at, walls: vec![], gaps: vec![], fills: v.into_iter().map(|p| Ex::new(role, p, w)).collect(), ironing: vec![], support: true })
        };
        // Slot 0 = whatever filament is loaded.
        [mk(p.base, Role::Support, self.ps.support_filament), mk(p.interface, Role::SupportInterface, self.ps.support_interface_filament)].into_iter().flatten().collect()
    }
}

fn fuzzy(ps: &Process, depth: usize) -> bool {
    match ps.fuzzy_skin.as_str() {
        "none" => false,
        "allwalls" => true,
        _ => depth == 0,
    }
}

/// Classifies wall segments by how much of the bead hangs over the layer below.
struct Overhang {
    levels: [Region; 3],
    speeds: [f64; 3],
}
impl Overhang {
    fn new(region: &Region, below: &Region, w: f64, ps: &Process) -> Option<Overhang> {
        if !ps.enable_overhang_speed || diff(region, &offset(below, w * 0.25)).is_empty() {
            return None;
        }
        // Center line position relative to the edge below: 25%, 50%, 75% unsupported.
        Some(Overhang {
            levels: [offset(below, -w * 0.25), below.clone(), offset(below, w * 0.25)],
            speeds: [ps.overhang_2_4_speed, ps.overhang_3_4_speed, ps.overhang_4_4_speed],
        })
    }
    fn apply(&self, e: &mut Ex) {
        let ix: Vec<EdgeIndex> = self.levels.iter().map(|r| EdgeIndex::new(r)).collect();
        let level = |p: P2| ix.iter().rposition(|x| !x.contains(p)).map_or(0, |k| k + 1);
        let (mut pts, mut w, mut sp, mut worst) = (vec![e.pts[0]], vec![e.width(0)], vec![], 0);
        for k in 1..e.pts.len() {
            let (a, b) = (e.pts[k - 1], e.pts[k]);
            let n = (a.dist(b) / 1.0).ceil().clamp(1.0, 2000.0) as usize;
            for j in 0..n {
                let (t0, t1) = (j as f64 / n as f64, (j + 1) as f64 / n as f64);
                let lv = level(a.lerp(b, (t0 + t1) * 0.5));
                worst = worst.max(lv);
                let v = if lv == 0 { 0.0 } else { self.speeds[lv - 1] };
                // Merge runs with the same speed.
                if j > 0 && sp.last() == Some(&v) {
                    *pts.last_mut().unwrap() = a.lerp(b, t1);
                    *w.last_mut().unwrap() = e.width(k - 1) + (e.width(k) - e.width(k - 1)) * t1;
                } else {
                    pts.push(a.lerp(b, t1));
                    w.push(e.width(k - 1) + (e.width(k) - e.width(k - 1)) * t1);
                    sp.push(v);
                }
            }
        }
        if worst > 0 {
            e.pts = pts;
            e.w = w;
            e.speed = sp;
            if worst == 3 {
                e.role = Role::OverhangWall;
            }
        }
    }
}

/// Direction that anchors the most bridge length on both ends.
fn bridge_angle(r: &Region, below: &Region, w: f64) -> Option<f64> {
    let grown = offset(r, w * 2.0);
    let anchors = intersect(&grown, below);
    if anchors.is_empty() {
        return None;
    }
    let ax = EdgeIndex::new(&anchors);
    let gx = EdgeIndex::new(&grown);
    let bb = BBox2::of(&grown);
    let mut best = (f64::NEG_INFINITY, 0.0);
    for k in 0..18 {
        let a = k as f64 * 10.0;
        let d = p2(1.0, 0.0).rot(a.to_radians());
        let rad = bb.size().len();
        let gap = (rad / 40.0).max(w);
        let lines: Vec<Path> = (0..(2.0 * rad / gap) as i64)
            .map(|j| bb.center() + d.perp() * (j as f64 * gap - rad))
            .map(|o| vec![o - d * rad, o + d * rad])
            .collect();
        let (mut good, mut bad, mut longest) = (0.0, 0.0, 0f64);
        for s in gx.clip(&lines) {
            let (p, q) = (s[0], s[s.len() - 1]);
            let len = p.dist(q);
            let e = d * (w * 0.7);
            if ax.contains(p + e) && ax.contains(q - e) {
                good += len;
                longest = longest.max(len);
            } else {
                bad += len;
            }
        }
        // Prefer anchored lines, then short spans.
        let score = good / (good + bad + 1e-9) - 0.002 * longest;
        if score > best.0 {
            best = (score, a);
        }
    }
    Some(best.1)
}

fn fuzz(e: &mut Ex, ps: &Process, seed: u64) {
    let mut s = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (e.pts[0].x * 1e4) as u64 | 1;
    let mut rnd = || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        (s >> 11) as f64 / (1u64 << 53) as f64
    };
    let mut out = vec![];
    for w in e.pts.windows(2) {
        let n = (w[1] - w[0]).norm().perp();
        let l = w[0].dist(w[1]);
        let mut t = ps.fuzzy_skin_point_distance * (0.5 + rnd());
        while t < l {
            out.push(w[0].lerp(w[1], t / l) + n * ((rnd() - 0.5) * ps.fuzzy_skin_thickness));
            t += ps.fuzzy_skin_point_distance * (0.75 + 0.5 * rnd());
        }
    }
    if out.len() > 3 {
        out.push(out[0]);
        e.w = vec![e.w[0]];
        e.pts = out;
    }
}

fn lightning_layers(layers: &[Layer], cover: &[Region], ps: &Process, wd: &Widths) -> Vec<Vec<Path>> {
    let n = layers.len();
    let mut out = vec![vec![]; n];
    let mut l = Lightning::default();
    let wall = wd.outer + ps.wall_loops.max(1) as f64 * wd.inner;
    let gap = wd.sparse / (ps.sparse_infill_density / 100.0).max(0.02);
    let nt = ps.top_shell_layers.max(1) as usize;
    for i in (0..n).rev() {
        let inner = offset(&cover[i], -wall + wd.inner);
        // The lowest solid layer above starts at i + 1 where layer i + 1 + nt is missing.
        let hi = cover.get(i + 1 + nt).cloned().unwrap_or_default();
        let hi2 = cover.get(i + 2 + nt).cloned().unwrap_or_default();
        let need = if i + 1 + nt >= n && i + nt < n { inner.clone() } else { opening(&intersect(&diff(&hi, &hi2), &inner), gap * 0.1) };
        out[i] = l.step(&inner, &need, gap, layers[i].dz);
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn assemble(job: &Job, field: Field, layers: Vec<Layer>, nominal: Vec<f64>, cover: Vec<Region>, units: Vec<Vec<Unit>>, wd: Widths, mut warnings: Vec<String>, bb: BBox2, styles: Vec<Style>, seam_areas: [Vec<Region>; 2]) -> Result<Plan> {
    let ps = &job.process.settings;
    let mc = &job.printer.settings;
    let lift = raft_height(ps);
    let n = layers.len();
    let mut out: Vec<PlanLayer> = Vec::with_capacity(n);
    let mut pos = p2(mc.bed_origin_x, mc.bed_origin_y);
    let mut slot = 0u8;
    let mut seams: Vec<P2> = vec![];
    let first_region: Region = {
        let mut r = cover[0].clone();
        r.extend(units[0].iter().filter(|u| u.support).flat_map(|u| stroke(&u.fills.iter().map(|e| e.pts.clone()).collect::<Vec<_>>(), wd.first * 0.5)));
        union_all(&r)
    };

    // Raft goes first, as planar layers under everything else.
    if ps.raft_layers > 0 {
        let foot = closing(&offset_round(&first_region, ps.raft_expansion), 2.0);
        let mut z = 0.0;
        for k in 0..ps.raft_layers {
            let h = if k == 0 { ps.initial_layer_print_height } else { ps.layer_height };
            z += h;
            let dense = k + 1 == ps.raft_layers;
            let c = Ctx { z, index: k as usize, h, s: walls::spacing(wd.first, h), density: if dense || k == 0 { 0.9 } else { 0.5 }, angle: 0.0, anchor: 2.0 };
            let paths = infill::fill("rectilinear", &foot, &c, &Near::default()).into_iter().map(|p| Ex::new(Role::Support, p, wd.first)).collect();
            let s = if ps.support_filament > 0 { ps.support_filament as u8 } else { job.objects[0].slot };
            out.push(PlanLayer { layer: Layer { curved: false, zeta: z, dz: h }, z, lift: 0.0, groups: vec![Group { slot: s, paths }], outline: foot.clone(), pause: None, gcode: vec![], retraction: None, planar: true });
        }
    }

    let manual = ps.color_change_mode == "manual";
    let mut pauses: Vec<&Change> = job.changes.iter().filter(|c| c.pause || c.gcode.is_some() || c.retraction.is_some()).collect();
    pauses.sort_by(|a, b| a.z.total_cmp(&b.z));
    let mut pauses = pauses.into_iter().peekable();
    for (i, mut us) in units.into_iter().enumerate() {
        if slot == 0 {
            slot = us.iter().find(|u| u.slot > 0).map_or(1, |u| u.slot);
        }
        let mut order: Vec<u8> = us.iter().map(|u| u.slot).filter(|&s| s > 0).collect();
        order.sort();
        order.dedup();
        // Start with the loaded filament to save a change.
        if let Some(k) = order.iter().position(|&s| s == slot) {
            order.rotate_left(k);
        }
        if order.is_empty() {
            order.push(slot);
        }
        if manual && ps.manual_change_scope == "layer" && order.len() > 1 {
            return Err(Error::Slice(format!(
                "Layer {} (z = {:.2} mm) needs filaments {}. With manual swaps limited to layer changes each layer may use one filament. Change color by height, allow swaps inside layers, or use automatic changes.",
                i + 1, nominal[i], order.iter().map(u8::to_string).collect::<Vec<_>>().join(", ")
            )));
        }
        let hints = [0, 1].map(|k| seam_areas[k].get(i).filter(|r| !r.is_empty()).map(|r| EdgeIndex::new(r)));
        us.iter_mut().filter(|u| u.slot == 0).for_each(|u| u.slot = order[0]);
        let mut groups = vec![];
        for s in order {
            let changed = s != slot;
            slot = s;
            let mut rest: Vec<Unit> = vec![];
            us = us.into_iter().filter_map(|u| if u.slot == s { rest.push(u); None } else { Some(u) }).collect();
            let mut paths = vec![];
            if i == 0 && groups.is_empty() && ps.raft_layers == 0 {
                paths.extend(adhesion(job, &first_region, &wd, &nominal, &layers, &mut warnings));
            }
            while !rest.is_empty() {
                // Supports first: overhangs of this layer may rest on them.
                let k = (0..rest.len()).min_by(|&a, &b| (!rest[a].support, rest[a].at.dist(pos)).partial_cmp(&(!rest[b].support, rest[b].at.dist(pos))).unwrap()).unwrap();
                let u = rest.swap_remove(k);
                let sps = &styles[u.style].ps;
                emit(u, sps, changed && ps.flush_into_infill, i, &hints, &mut seams, &mut pos, &mut paths);
            }
            groups.push(Group { slot: s, paths });
        }
        let (mut pause, mut gcode, mut retraction) = (None, vec![], None);
        while pauses.peek().is_some_and(|c| c.z <= nominal[i] + 1e-6) {
            let c = pauses.next().unwrap();
            gcode.extend(c.gcode.clone());
            retraction = c.retraction.or(retraction);
            if c.pause {
                pause = Some(c.message.clone().unwrap_or_else(|| "Paused".into()));
            }
        }
        out.push(PlanLayer { layer: layers[i], z: nominal[i] + lift, lift, groups, outline: cover[i].clone(), pause, gcode, retraction, planar: !layers[i].curved });
    }

    // Supports and brims belong to the object they stand next to.
    let boxes: Vec<BBox2> = job.objects.iter().map(|o| { let (l, h) = o.mesh.bounds(); BBox2 { min: p2(l[0], l[1]), max: p2(h[0], h[1]) } }).collect();
    for e in out.iter_mut().flat_map(|l| &mut l.groups).flat_map(|g| &mut g.paths) {
        if e.object == 0 && matches!(e.role, Role::Support | Role::SupportInterface | Role::Brim) && !e.pts.is_empty() {
            let far = |b: &BBox2| e.pts[0].dist(p2(e.pts[0].x.clamp(b.min.x, b.max.x), e.pts[0].y.clamp(b.min.y, b.max.y)));
            e.object = (0..boxes.len()).min_by(|&a, &b| far(&boxes[a]).total_cmp(&far(&boxes[b]))).map_or(0, |k| k as u16 + 1);
        }
    }
    let mut plan = Plan { tower: None, first_layer: BBox2::of(&first_region), bbox: bb, layers: out, warnings: vec![], field, widths: wd, styles };
    if !by_object(job) {
        plan.tower = tower(job, &plan, &mut warnings);
    }
    if let Some(t) = &plan.tower {
        // Bed levelling must cover the tower as well.
        plan.first_layer.add(t.rect.min);
        plan.first_layer.add(t.rect.max);
    }
    plan.warnings = warnings;
    Ok(plan)
}

fn adhesion(job: &Job, foot: &Region, wd: &Widths, z: &[f64], layers: &[Layer], warnings: &mut Vec<String>) -> Vec<Ex> {
    let ps = &job.process.settings;
    let s = walls::spacing(wd.first, layers[0].dz);
    let mut out = vec![];
    let bed = bed_region(&job.printer.settings);
    let mut cut = false;
    let mut ring = |r: Region, role: Role, out: &mut Vec<Ex>| {
        for mut p in r {
            p.push(p[0]);
            let runs = inside_runs(&p, &bed);
            cut |= runs.len() != 1 || runs[0].len() != p.len();
            out.extend(runs.into_iter().map(|p| Ex::new(role, p, wd.first)));
        }
    };
    let reach = ps.brim_width;
    let need = match ps.brim_type.as_str() {
        "outer_only" => true,
        "auto_brim" => {
            // Tall, slim, or warp-prone parts get one.
            let kind = job.filaments.first().map_or("", |f| f.settings.filament_type.as_str());
            let warps = ["ABS", "ASA", "PC", "PA", "PP", "PE", "HIPS", "POM", "PPS", "PSU"].iter().any(|k| kind.starts_with(k));
            let h = z.last().copied().unwrap_or(0.0);
            islands(foot).iter().any(|r| {
                let a = area(r);
                h > 5.0 * a.sqrt() || (warps && a > 400.0) || a < 25.0
            })
        }
        _ => false,
    };
    for k in 0..ps.skirt_loops {
        let d = ps.skirt_distance + if need { reach } else { 0.0 } + s * (k as f64 + 0.5);
        ring(offset_round(&offset_round(foot, d + 10.0), -10.0), Role::Skirt, &mut out);
    }
    if need && reach > 0.0 {
        let n = (reach / s).round().max(1.0) as usize;
        let outer: Region = islands(foot).into_iter().map(|r| r[0].clone()).collect();
        for k in (0..n).rev() {
            ring(offset_round(&outer, ps.brim_object_gap + s * (k as f64 + 0.5)), Role::Brim, &mut out);
        }
    }
    if cut {
        warnings.push("The brim or skirt does not fit on the build plate and was cut at its edge.".into());
    }
    out
}

/// Parts of a path that lie inside a region. An untouched path keeps its points.
fn inside_runs(p: &[P2], r: &Region) -> Vec<Path> {
    let fine: Path = p.windows(2).flat_map(|w| {
        let n = w[0].dist(w[1]).ceil().max(1.0) as usize;
        (0..n).map(move |k| w[0].lerp(w[1], k as f64 / n as f64))
    }).chain(p.last().copied()).collect();
    if fine.iter().all(|&q| contains(r, q)) {
        return vec![p.to_vec()];
    }
    fine.split(|&q| !contains(r, q)).filter(|s| path_len(s, false) > 2.0).map(|s| s.to_vec()).collect()
}

fn emit(u: Unit, ps: &Process, infill_first: bool, layer: usize, hints: &Hints, seams: &mut Vec<P2>, pos: &mut P2, out: &mut Vec<Ex>) {
    let fills = |out: &mut Vec<Ex>, pos: &mut P2, f: Vec<Ex>| {
        // Structural layers before the visible one.
        let rank = |r: Role| match r {
            Role::Bridge => 0,
            Role::SolidInfill | Role::BottomSurface => 1,
            Role::SparseInfill => 2,
            _ => 3,
        };
        let mut by: std::collections::BTreeMap<i32, Vec<Ex>> = Default::default();
        f.into_iter().for_each(|e| by.entry(rank(e.role)).or_default().push(e));
        for (_, v) in by {
            nearest(v, pos, out);
        }
    };
    if infill_first {
        fills(out, pos, u.fills);
    } else {
        // Kept for after the walls.
        let Unit { walls, gaps, fills: f, ironing, .. } = u;
        emit_walls(walls, ps, layer, hints, seams, pos, out);
        nearest(gaps, pos, out);
        fills(out, pos, f);
        nearest(ironing, pos, out);
        return;
    }
    emit_walls(u.walls, ps, layer, hints, seams, pos, out);
    nearest(u.gaps, pos, out);
    nearest(u.ironing, pos, out);
}

/// Areas that attract and repel seams.
type Hints<'a> = [Option<EdgeIndex<'a>>; 2];

fn emit_walls(mut walls: Vec<(usize, Ex)>, ps: &Process, layer: usize, hints: &Hints, seams: &mut Vec<P2>, pos: &mut P2, out: &mut Vec<Ex>) {
    let max = walls.iter().map(|w| w.0).max().unwrap_or(0) as i64;
    let rank = |d: usize, e: &Ex| -> i64 {
        let d = d as i64;
        let r = match ps.wall_sequence.as_str() {
            "outer wall/inner wall" if layer > 0 => d,
            "inner-outer-inner wall" if layer > 0 && max > 0 => match d {
                0 => max,
                1 => max + 1,
                d => max - d,
            },
            _ => max - d,
        };
        // Raised brick walls last, so the nozzle never drags through them.
        if e.shift > 0.0 { r + 1000 } else { r }
    };
    while !walls.is_empty() {
        let k = (0..walls.len())
            .min_by(|&a, &b| {
                let f = |k: usize| (rank(walls[k].0, &walls[k].1), walls[k].1.pts.iter().map(|p| p.dist(*pos)).fold(f64::INFINITY, f64::min));
                f(a).partial_cmp(&f(b)).unwrap()
            })
            .unwrap();
        let (d, mut e) = walls.swap_remove(k);
        let hinted = d == 0 && hints.iter().any(Option::is_some);
        if hinted && e.w.len() == 1 && e.speed.is_empty() {
            // Painted areas may lie between corners.
            e.pts = subdivide(&e.pts, 1.0);
        }
        let s = match hinted.then(|| hinted_seam(&e.pts, hints, seams)).flatten() {
            Some(s) => s,
            None => seam(&e.pts, ps, *pos, if d == 0 { Some(seams) } else { None }, layer),
        };
        rotate(&mut e, s);
        *pos = e.pts[e.pts.len() - 1];
        out.push(e);
    }
}

fn subdivide(p: &[P2], step: f64) -> Path {
    let mut out = vec![p[0]];
    for w in p.windows(2) {
        let n = (w[0].dist(w[1]) / step).ceil().max(1.0) as usize;
        out.extend((1..=n).map(|k| w[0].lerp(w[1], k as f64 / n as f64)));
    }
    out
}

/// Seam inside a painted area, or outside a blocked one, close to the last seam.
fn hinted_seam(p: &[P2], hints: &Hints, mem: &mut Vec<P2>) -> Option<usize> {
    let n = p.len() - 1;
    let on: Vec<usize> = hints[0].as_ref().map_or(vec![], |h| (0..n).filter(|&i| h.contains(p[i])).collect());
    let ok: Vec<usize> = if on.is_empty() {
        let off = hints[1].as_ref()?;
        let free: Vec<usize> = (0..n).filter(|&i| !off.contains(p[i])).collect();
        if free.len() == n {
            return None;
        }
        free
    } else {
        on
    };
    let near = mem.iter().enumerate().flat_map(|(k, q)| ok.iter().map(move |&i| (p[i].dist(*q), k, i))).min_by(|a, b| a.0.total_cmp(&b.0)).filter(|x| x.0 < 3.0);
    let i = near.map_or_else(|| ok.get(ok.len() / 2).copied(), |x| Some(x.2))?;
    match near {
        Some((_, k, _)) => mem[k] = p[i],
        None => mem.push(p[i]),
    }
    Some(i)
}

fn seam(p: &[P2], ps: &Process, pos: P2, memory: Option<&mut Vec<P2>>, layer: usize) -> usize {
    let n = p.len() - 1;
    let near = |q: P2| (0..n).min_by(|&a, &b| p[a].dist(q).total_cmp(&p[b].dist(q))).unwrap_or(0);
    let Some(mem) = memory else { return near(pos) };
    match ps.seam_position.as_str() {
        "nearest" => near(pos),
        "random" => (layer.wrapping_mul(2654435761) ^ n.wrapping_mul(97)) % n.max(1),
        mode => {
            let prev = mem.iter().enumerate().map(|(i, q)| (i, p.iter().map(|x| x.dist(*q)).fold(f64::INFINITY, f64::min))).filter(|x| x.1 < 3.0).min_by(|a, b| a.1.total_cmp(&b.1)).map(|x| x.0);
            let score = |i: usize| {
                let (a, b, c) = (p[(i + n - 1) % n], p[i], p[(i + 1) % n]);
                let (u, v) = ((b - a).norm(), (c - b).norm());
                let turn = u.cross(v).atan2(u.dot(v));
                // Inner corners hide a seam best, outer corners next.
                let hide = if turn < -0.3 { 2.0 + (-turn).min(2.0) } else if turn > 0.5 { 1.0 + 0.3 * turn.min(2.0) } else { 0.0 };
                match (mode, prev) {
                    ("back", _) => b.y + 0.2 * hide,
                    (_, Some(k)) => 0.4 * hide - b.dist(mem[k]),
                    _ => hide + 0.002 * b.y,
                }
            };
            let best = (0..n).max_by(|&a, &b| score(a).total_cmp(&score(b))).unwrap_or(0);
            match prev {
                Some(k) => mem[k] = p[best],
                None => mem.push(p[best]),
            }
            best
        }
    }
}

fn rotate(e: &mut Ex, s: usize) {
    if s == 0 || !e.closed() {
        return;
    }
    e.pts.pop();
    let n = e.pts.len();
    e.pts.rotate_left(s % n);
    e.pts.push(e.pts[0]);
    if e.w.len() == n + 1 {
        e.w.pop();
        e.w.rotate_left(s % n);
        e.w.push(e.w[0]);
    }
    if e.speed.len() == n {
        e.speed.rotate_left(s % n);
    }
}

/// Greedy nearest-neighbour ordering on a bucket grid; may reverse open paths.
fn nearest(v: Vec<Ex>, pos: &mut P2, out: &mut Vec<Ex>) {
    let n = v.len();
    if n == 0 {
        return;
    }
    let mut b = BBox2::EMPTY;
    v.iter().for_each(|e| {
        b.add(e.pts[0]);
        b.add(e.pts[e.pts.len() - 1]);
    });
    let side = ((n as f64).sqrt().ceil() as i64).clamp(1, 256);
    let cell = (b.size().x.max(b.size().y) / side as f64).max(1e-3);
    let key = |p: P2| ((((p.x - b.min.x) / cell) as i64).clamp(0, side), (((p.y - b.min.y) / cell) as i64).clamp(0, side));
    let mut grid: std::collections::HashMap<(i64, i64), Vec<(usize, bool)>> = Default::default();
    for (i, e) in v.iter().enumerate() {
        grid.entry(key(e.pts[0])).or_default().push((i, false));
        if !e.closed() {
            grid.entry(key(e.pts[e.pts.len() - 1])).or_default().push((i, true));
        }
    }
    let mut v: Vec<Option<Ex>> = v.into_iter().map(Some).collect();
    for _ in 0..n {
        let c = key(*pos);
        let mut best: Option<(f64, usize, bool)> = None;
        for r in 0..=side + 1 {
            for x in c.0 - r..=c.0 + r {
                for y in c.1 - r..=c.1 + r {
                    if (x - c.0).abs().max((y - c.1).abs()) != r {
                        continue;
                    }
                    let Some(l) = grid.get_mut(&(x, y)) else { continue };
                    l.retain(|(i, _)| v[*i].is_some());
                    for &(i, rev) in l.iter() {
                        let e = v[i].as_ref().unwrap();
                        let d = pos.dist(if rev { e.pts[e.pts.len() - 1] } else { e.pts[0] });
                        if best.is_none_or(|b| d < b.0) {
                            best = Some((d, i, rev));
                        }
                    }
                }
            }
            if best.is_some_and(|b| b.0 <= r as f64 * cell) {
                break;
            }
        }
        let Some((_, i, rev)) = best else { break };
        let mut e = v[i].take().unwrap();
        if rev {
            e.pts.reverse();
            e.w.reverse();
            e.speed.reverse();
        }
        *pos = e.pts[e.pts.len() - 1];
        out.push(e);
    }
    out.extend(v.into_iter().flatten());
}

fn tower(job: &Job, plan: &Plan, warnings: &mut Vec<String>) -> Option<Tower> {
    let ps = &job.process.settings;
    let mc = &job.printer.settings;
    if !ps.enable_prime_tower || ps.prime_volume <= 0.0 {
        return None;
    }
    let mut slot = plan.layers.first()?.groups.first()?.slot;
    let (mut most, mut last, mut total) = (0usize, None, 0);
    let mut thin = f64::INFINITY;
    for (i, l) in plan.layers.iter().enumerate() {
        let mut c = 0;
        for g in &l.groups {
            if g.slot != slot {
                c += 1;
                slot = g.slot;
            }
        }
        if c > 0 {
            last = Some(i);
            most = most.max(c);
            thin = thin.min(l.layer.dz);
        }
        total += c;
    }
    let last_layer = last?;
    // Changes by hand at a few heights do not justify a tower.
    if ps.color_change_mode == "manual" && total <= 6 {
        return None;
    }
    let w = ps.prime_tower_width;
    let band = (ps.prime_volume / (thin * w)).max(2.0);
    let depth = (band * most as f64).max(8.0);
    let bed = offset(&bed_region(mc), -3.0);
    let foot = offset_round(&[plan.bbox.rect()], 5.0);
    let fits = |o: P2| {
        let r = BBox2 { min: o, max: o + p2(w, depth) }.rect();
        diff(&[r.clone()], &bed).is_empty() && intersect(&[r], &foot).is_empty()
    };
    let o = if ps.wipe_tower_x >= 0.0 && ps.wipe_tower_y >= 0.0 {
        let o = p2(ps.wipe_tower_x, ps.wipe_tower_y);
        if fits(o) {
            Some(o)
        } else {
            warnings.push("The prime tower does not fit at the position that is set, so a free spot was chosen.".into());
            None
        }
    } else {
        None
    };
    let o = o.or_else(|| {
        let c = plan.bbox.center();
        let (nx, ny) = (24, 24);
        (0..nx * ny)
            .map(|k| p2(mc.bed_origin_x + mc.bed_x * (k % nx) as f64 / nx as f64, mc.bed_origin_y + mc.bed_y * (k / nx) as f64 / ny as f64))
            .filter(|&o| fits(o))
            .min_by(|a, b| a.dist(c).total_cmp(&b.dist(c)))
    });
    match o {
        Some(o) => Some(Tower { rect: BBox2 { min: o, max: o + p2(w, depth) }, band, last_layer }),
        None => {
            warnings.push("There is no free space for a prime tower. Colors may mix after changes.".into());
            None
        }
    }
}
