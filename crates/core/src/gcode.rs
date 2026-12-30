//! Lifts planned paths onto their curved layers and writes G-code.

use crate::collide::{self, Collision, HMap};
use crate::estimate;
use crate::field::Local;
use crate::geom::*;
use crate::plan::{Ex, Job, Plan, PlanLayer, Progress, Role};
use crate::settings::{Filament, Printer, Process};
use crate::startvars::{self, PrintFacts};
use crate::{template, walls, Error, Result};
use serde::Serialize;
use std::collections::BTreeMap;
use std::f64::consts::PI;
use std::fmt::Write;

#[derive(Clone, Debug)]
pub struct Move {
    pub to: [f64; 3],
    /// Filament fed, mm (negative = retraction).
    pub e: f64,
    /// Speed along the path, mm/s.
    pub f: f64,
    pub accel: f64,
    pub role: Role,
    pub slot: u8,
    pub layer: u32,
    pub w: f32,
    pub h: f32,
    /// Axes to state even if they did not change: bits 1, 2, 4 for X, Y, Z.
    pub sync: u8,
}

#[derive(Clone, Debug)]
pub enum Cmd {
    Move(Move),
    Raw(String),
    /// Seconds, G-code.
    Dwell(f64, String),
    /// Fan percent.
    Fan(f64),
    /// Layer start: index, height, thickness.
    Layer(u32, f64, f64),
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct Usage {
    pub slot: u8,
    pub mm: f64,
    pub g: f64,
    pub cost: f64,
}
#[derive(Clone, Debug, Serialize)]
pub struct FieldInfo {
    pub mode: crate::field::FieldMode,
    pub limited: f64,
    pub max_slope_deg: f64,
}
#[derive(Clone, Debug, Serialize)]
pub struct Summary {
    pub layers: usize,
    pub time_s: f64,
    pub filament: Vec<Usage>,
    pub cost: f64,
    pub changes: usize,
    pub manual_pauses: usize,
    pub warnings: Vec<String>,
    pub field: FieldInfo,
    pub collisions: Vec<Collision>,
    pub can_export: bool,
    pub time_by_role: BTreeMap<String, f64>,
}

pub struct Output {
    pub cmds: Vec<Cmd>,
    pub start: [f64; 3],
    pub layer_z: Vec<f64>,
    pub summary: Summary,
    pub gcode: String,
}

/// Point on a lifted path.
#[derive(Clone, Copy, Debug)]
struct Pt {
    p: [f64; 3],
    w: f64,
    th: f64,
    flow: f64,
    /// Requested speed of the segment that ends here; 0 = role speed.
    v: f64,
}

struct Writer<'a> {
    job: &'a Job,
    plan: &'a Plan,
    ps: &'a Process,
    /// Settings of the path being printed.
    style: &'a Process,
    retraction: Option<f64>,
    /// Other G-code may have moved the head since the last own move.
    lost: bool,
    mc: &'a Printer,
    cmds: Vec<Cmd>,
    pos: [f64; 3],
    slot: u8,
    layer: u32,
    retracted: f64,
    /// Retraction left in each nozzle of a tool changer when it was put away.
    parked: Vec<f64>,
    map: HMap,
    curved: bool,
    /// Tail of the last extrusion, for wiping.
    tail: Vec<[f64; 3]>,
    facts: PrintFacts,
    vars: template::Vars,
    changes: usize,
    pauses: usize,
    fan_over: bool,
    tower_z: f64,
    /// Object label currently open.
    object: u16,
    labels: Vec<String>,
}

pub fn bead_area(w: f64, h: f64) -> f64 {
    // Rectangle with rounded sides, or a round strand when the bead is taller than wide.
    if w > h { (w - h) * h + PI * h * h / 4.0 } else { PI * w * w / 4.0 }
}

pub fn write(job: &Job, plan: &Plan, pr: &Progress) -> Result<Output> {
    let (ps, mc) = (&job.process.settings, &job.printer.settings);
    let bed = BBox2 { min: p2(mc.bed_origin_x, mc.bed_origin_y), max: p2(mc.bed_origin_x + mc.bed_x, mc.bed_origin_y + mc.bed_y) };
    let first = plan.layers.iter().flat_map(|l| &l.groups).next().map_or(1, |g| g.slot);
    let mut used: Vec<u8> = plan.layers.iter().flat_map(|l| l.groups.iter().map(|g| g.slot)).collect();
    used.sort();
    used.dedup();
    if ps.color_change_mode == "auto" {
        if let Some(s) = used.iter().find(|&&s| s as i64 > mc.filament_slots) {
            return Err(Error::Slice(if mc.filament_slots <= 1 {
                "This printer cannot change filament by itself. Set filament changes to Manual to pause for each swap.".into()
            } else {
                format!("Slot {s} is used but the printer has {} automatic slots.", mc.filament_slots)
            }));
        }
    }
    let changes = {
        let mut s = first;
        plan.layers.iter().flat_map(|l| &l.groups).filter(|g| std::mem::replace(&mut s, g.slot) != g.slot).count()
    };
    let top = plan.layers.last().map_or(0.0, |l| l.z);
    let facts = PrintFacts {
        bbox: plan.bbox,
        first_layer: plan.first_layer,
        bed,
        layers: plan.layers.len(),
        max_z: top,
        used: used.clone(),
        initial: first,
        current: first,
        next: first,
        changes,
        ..Default::default()
    };
    let vars = startvars::base_vars(&job.printer, &job.process, &job.filaments, &facts);
    let sequence = crate::plan::by_object(job);
    let curved = sequence || plan.layers.iter().any(|l| !l.planar);
    let mut w = Writer {
        job,
        plan,
        ps, style: ps,
        retraction: None,
        lost: true,
        mc,
        cmds: vec![],
        pos: [bed.min.x, bed.min.y, 10.0],
        slot: first,
        layer: 0,
        retracted: 0.0,
        parked: vec![0.0; job.filaments.len()],
        map: HMap::new(bed, 0.5),
        curved,
        tail: vec![],
        facts,
        vars,
        changes: 0,
        pauses: 0,
        fan_over: false,
        tower_z: 0.0,
        object: 0,
        labels: vec![],
    };
    let start = w.pos;
    w.start()?;
    w.define_objects();
    let n = plan.layers.len();
    let mut passes: Vec<Option<u16>> = vec![None];
    if sequence {
        // Lowest first, so finished objects are in the way as little as possible.
        let mut o: Vec<u16> = (1..=job.objects.len() as u16).collect();
        o.sort_by(|a, b| { let h = |k: &u16| job.objects[*k as usize - 1].mesh.bounds().1[2]; h(a).total_cmp(&h(b)) });
        passes = o.into_iter().map(Some).collect();
    }
    let total = n * passes.len();
    for (k, pass) in passes.iter().enumerate() {
        let mut fresh = true;
        for (i, l) in plan.layers.iter().enumerate() {
            if i % 32 == 0 {
                pr.check()?;
                (pr.report)("Writing G-code", 0.85 + 0.08 * (k * n + i) as f64 / total as f64);
            }
            let Some(o) = pass else {
                w.layer(i, l)?;
                continue;
            };
            let mut one = l.clone();
            // Shared paths, such as the skirt, go with the first object.
            one.groups.iter_mut().for_each(|g| g.paths.retain(|e| e.object == *o || (k == 0 && e.object == 0)));
            one.groups.retain(|g| !g.paths.is_empty());
            if !one.groups.is_empty() {
                if fresh && k > 0 {
                    // Layer G-code may move Z, so it must not run above the last object.
                    if let Some(p) = one.groups.iter().flat_map(|g| &g.paths).flat_map(|e| &e.pts).next() {
                        w.above(*p, 0.0);
                    }
                    let t = w.fil().nozzle_temperature_initial_layer;
                    w.raw(format!("M104 S{t}"));
                }
                fresh = false;
                w.layer(i, &one)?;
            }
        }
    }
    w.end()?;

    (pr.report)("Checking clearance", 0.94);
    let mut warnings = plan.warnings.clone();
    w.bounds(start)?;
    // Flat layers may brush each other by up to a layer, for example at scarf seams.
    let step = if curved { ps.layer_height } else { plan.layers.iter().map(|l| l.layer.dz).fold(ps.layer_height, f64::max) * 1.5 };
    let collisions = collide::verify(&w.cmds, start, bed, &mc.tool(), step, plan.field.max_slope_deg);
    if !collisions.is_empty() {
        warnings.push(if sequence {
            format!("The toolhead would touch a finished object in {} places. Move the objects further apart or print by layer.", collisions.len())
        } else { format!("The toolhead would touch the print in {} places (deepest {:.2} mm). Lower the slope or amplitude, or correct the toolhead clearance.", collisions.len(), collisions[0].depth) });
    }
    let can_export = collisions.is_empty() || ps.np_collision_policy == "warn";
    (pr.report)("Estimating time", 0.97);
    let t = estimate::times(&w.cmds, start, mc);
    let mut by: BTreeMap<String, f64> = BTreeMap::new();
    let mut mm: BTreeMap<u8, f64> = BTreeMap::new();
    for (c, s) in w.cmds.iter().zip(&t) {
        match c {
            Cmd::Move(m) => {
                *by.entry(m.role.name().into()).or_default() += s;
                *mm.entry(m.slot).or_default() += m.e;
            }
            _ if *s > 0.0 => *by.entry("filament change".into()).or_default() += s,
            _ => {}
        }
    }
    // Heating, homing and levelling are firmware dependent; allow for typical values.
    let prep = if mc.is_bambu() { 360.0 } else { 240.0 };
    by.insert("preparation".into(), prep);
    let time: f64 = by.values().sum();
    let filament: Vec<Usage> = mm
        .into_iter()
        .filter(|x| x.1 > 0.0)
        .map(|(slot, mm)| {
            let f = &job.filaments[slot as usize - 1].settings;
            let g = mm * area_of(f) * f.filament_density / 1000.0;
            Usage { slot, mm, g, cost: g * f.filament_cost / 1000.0 }
        })
        .collect();
    if w.pauses > 20 {
        warnings.push(format!("This print stops {} times for manual filament swaps.", w.pauses));
    }
    let summary = Summary {
        layers: n,
        time_s: time,
        cost: filament.iter().map(|f| f.cost).sum(),
        filament,
        changes: w.changes,
        manual_pauses: w.pauses,
        warnings,
        field: FieldInfo { mode: plan.field.spec.mode, limited: plan.field.limited, max_slope_deg: plan.field.max_slope_deg },
        collisions,
        can_export,
        time_by_role: by,
    };
    let gcode = emit(&w, start, &t, prep, &summary);
    Ok(Output { layer_z: plan.layers.iter().map(|l| l.z).collect(), cmds: w.cmds, start, summary, gcode })
}

fn area_of(f: &Filament) -> f64 {
    PI * f.filament_diameter * f.filament_diameter / 4.0
}

impl<'a> Writer<'a> {
    fn fil(&self) -> &'a Filament {
        &self.job.filaments[self.slot as usize - 1].settings
    }
    fn raw(&mut self, s: impl Into<String>) {
        let s = s.into();
        if !s.trim().is_empty() {
            self.lost |= moves(&s);
            self.cmds.push(Cmd::Raw(s.trim_end().to_string()));
        }
    }
    fn render(&mut self, what: &str, t: &str) -> Result<String> {
        if t.trim().is_empty() {
            return Ok(String::new());
        }
        startvars::update(&mut self.vars, &self.job.printer, &self.job.process, &self.job.filaments, &self.facts);
        template::render_keep(t, &mut self.vars).map_err(|e| Error::Template(format!("{what} G-code, {}", e.to_string().trim_start_matches("Template error: "))))
    }
    fn klipper(&self) -> bool {
        self.mc.gcode_flavor == "klipper"
    }

    fn start(&mut self) -> Result<()> {
        let f = self.fil();
        let g = self.render("Start", &self.mc.machine_start_gcode.clone())?;
        // Heat up here only if the start G-code does not.
        let has = |c: &[&str]| g.lines().any(|l| c.iter().any(|c| l.trim_start().starts_with(c)));
        if !has(&["M140", "M190", "PRINT_START", "START_PRINT", "print_start"]) && f.bed_temperature_initial_layer > 0 {
            self.raw(format!("M190 S{}", f.bed_temperature_initial_layer));
        }
        if !has(&["M104", "M109", "PRINT_START", "START_PRINT", "print_start"]) {
            self.raw(format!("M109 S{}", f.nozzle_temperature_initial_layer));
        }
        let waits = has(&["M109", "PRINT_START", "START_PRINT", "print_start", "TEMPERATURE_WAIT"]) || !has(&["M104"]);
        self.raw(g);
        if !waits {
            // It sets a temperature but never waits for it.
            self.raw(format!("M109 S{}", f.nozzle_temperature_initial_layer));
        }
        self.raw("; MACHINE_START_GCODE_END");
        self.restore();
        self.filament_start()?;
        self.raw(if self.mc.is_bambu() { "M106 P1 S0" } else { "M107" });
        Ok(())
    }
    fn restore(&mut self) {
        self.raw(format!("G90\nG21\n{}\nG92 E0", if self.mc.use_relative_e_distances { "M83" } else { "M82" }));
    }
    /// Adds user or profile G-code and undoes any change of positioning or extruder mode.
    fn custom(&mut self, g: String) {
        let modal = g.lines().any(|l| ["G90", "G91", "G92", "G20", "M82", "M83"].contains(&word(l)));
        self.raw(g);
        if modal {
            self.restore();
        }
    }
    /// Limits a lift to what the machine can reach, but never below the print.
    fn ceil(&self, z: f64) -> f64 {
        z.min((self.mc.printable_height - self.mc.z_offset.max(0.0)).max(self.map.top))
    }
    /// Goes straight up from wherever the head is, then across above everything printed.
    fn above(&mut self, p: P2, over: f64) {
        self.retract(true);
        self.lost = false;
        let z = self.ceil(self.map.top.max(over) + self.retraction().2.max(2.0)).max(over);
        for (at, f, sync) in [([self.pos[0], self.pos[1], z], self.mc.machine_max_speed_z, 4), ([p.x, p.y, z], self.ps.travel_speed, 7)] {
            self.push(at, 0.0, f, Role::Travel, 0.0, 0.0);
            if let Some(Cmd::Move(m)) = self.cmds.last_mut() {
                m.sync = sync;
            }
        }
    }
    /// Refuses toolpaths that leave the space the machine can print in.
    fn bounds(&self, start: [f64; 3]) -> Result<()> {
        let mc = self.mc;
        let bed = crate::plan::bed_region(mc);
        let grown = offset(&bed, 0.01);
        let mut pos = start;
        for c in &self.cmds {
            let Cmd::Move(m) = c else { continue };
            let (a, b) = (p2(pos[0], pos[1]), p2(m.to[0], m.to[1]));
            let what = if m.role == Role::Travel { "A head movement".into() } else { format!("{} on layer {}", m.role.name(), m.layer + 1) };
            let z = m.to[2] + mc.z_offset;
            if !(z > 0.0 && z <= mc.printable_height + 0.01) {
                return Err(Error::Slice(format!("{what} would go to a height of {z:.2} mm. This printer can use 0 to {:.0} mm. Check the model height, the Z offset and the layer settings.", mc.printable_height)));
            }
            // Travel only has to end inside; printing must stay inside all the way.
            let n = if m.role == Role::Travel || mc.bed_exclude_area.is_empty() { 1 } else { a.dist(b).ceil().max(1.0) as usize };
            if a.dist(b) > 1e-6 || m.sync & 3 != 0 {
                if let Some(p) = (1..=n).map(|k| a.lerp(b, k as f64 / n as f64)).find(|&p| !p.x.is_finite() || !p.y.is_finite() || !contains(&grown, p)) {
                    return Err(Error::Slice(format!("{what} would leave the usable build plate at X{:.1} Y{:.1}. Move or shrink the model, its brim, skirt or raft, or check positions set by hand.", p.x, p.y)));
                }
            }
            pos = m.to;
        }
        Ok(())
    }
    fn filament_start(&mut self) -> Result<()> {
        let f = self.fil();
        if f.enable_pressure_advance {
            self.raw(crate::calibrate::pa_command(self.mc, f.pressure_advance));
        }
        let g = self.render("Filament start", &f.filament_start_gcode.clone())?;
        self.custom(g);
        Ok(())
    }
    fn end(&mut self) -> Result<()> {
        self.retract(false);
        let z = self.ceil(self.map.top.max(self.pos[2]) + 1.0);
        self.go([self.pos[0], self.pos[1], z], self.mc.machine_max_speed_z);
        self.facts.top_z = self.map.top;
        self.raw("; MACHINE_END_GCODE_START");
        let g = self.render("Filament end", &self.fil().filament_end_gcode.clone())?;
        self.raw(g);
        let g = self.render("End", &self.mc.machine_end_gcode.clone())?;
        self.raw(g);
        // End G-code usually turns off the active nozzle only.
        if !self.mc.single_extruder_multi_material && !self.mc.is_bambu() && self.ps.color_change_mode == "auto" && self.facts.used.len() > 1 {
            let off: Vec<String> = self.facts.used.iter().map(|s| format!("M104 T{} S0", s - 1)).collect();
            self.raw(off.join("\n"));
        }
        Ok(())
    }

    fn push(&mut self, to: [f64; 3], e: f64, f: f64, role: Role, w: f64, h: f64) {
        let accel = self.accel(role);
        self.cmds.push(Cmd::Move(Move { to, e, f, accel, role, slot: self.slot, layer: self.layer, w: w as f32, h: h as f32, sync: 0 }));
        self.pos = to;
    }
    fn go(&mut self, to: [f64; 3], f: f64) {
        if (0..3).any(|k| (to[k] - self.pos[k]).abs() > 1e-6) {
            self.push(to, 0.0, f, Role::Travel, 0.0, 0.0);
        }
    }
    fn accel(&self, r: Role) -> f64 {
        let p = self.style;
        let d = p.default_acceleration;
        let or = |x: f64| if x > 0.0 { x } else { d };
        let a = if r == Role::Travel {
            or(p.travel_acceleration)
        } else if self.layer == 0 {
            or(p.initial_layer_acceleration)
        } else {
            match r {
                Role::OuterWall | Role::OverhangWall | Role::Bridge => or(p.outer_wall_acceleration),
                Role::InnerWall => or(p.inner_wall_acceleration),
                Role::TopSurface | Role::Ironing => or(p.top_surface_acceleration),
                Role::SparseInfill => or(p.sparse_infill_acceleration),
                _ => d,
            }
        };
        let cap = if r == Role::Travel { self.mc.machine_max_acceleration_travel } else { self.mc.machine_max_acceleration_extruding };
        a.min(cap.max(1.0))
    }
    fn speed(&self, r: Role) -> f64 {
        let p = self.style;
        let k = p.speed_factor / 100.0;
        if self.layer == 0 {
            return k * match r {
                Role::SolidInfill | Role::SparseInfill | Role::BottomSurface | Role::TopSurface | Role::Support => p.initial_layer_infill_speed,
                _ => p.initial_layer_speed,
            };
        }
        k * match r {
            Role::OuterWall | Role::OverhangWall => p.outer_wall_speed,
            Role::InnerWall => p.inner_wall_speed,
            Role::SparseInfill => p.sparse_infill_speed,
            Role::SolidInfill | Role::BottomSurface => p.internal_solid_infill_speed,
            Role::TopSurface => p.top_surface_speed,
            Role::Bridge => p.bridge_speed,
            Role::GapInfill => p.gap_infill_speed,
            Role::Ironing => p.ironing_speed,
            Role::Support => p.support_speed,
            Role::SupportInterface => p.support_interface_speed,
            Role::PrimeTower => p.inner_wall_speed.min(120.0),
            _ => p.initial_layer_speed,
        }
    }

    fn retraction(&self) -> (f64, f64, f64) {
        let (f, m) = (self.fil(), self.mc);
        let or = |a: f64, b: f64| if a >= 0.0 { a } else { b };
        (self.retraction.unwrap_or(or(f.filament_retraction_length, m.retraction_length)), or(f.filament_retraction_speed, m.retraction_speed).max(1.0), or(f.filament_z_hop, m.z_hop))
    }
    fn retract(&mut self, wipe: bool) {
        let (len, v, _) = self.retraction();
        let mut left = len - self.retracted;
        if left <= 1e-6 {
            return;
        }
        if wipe && !self.lost && self.mc.wipe && self.mc.wipe_distance > 0.0 && self.tail.len() > 1 {
            // Pull most of the filament while retracing the last bead.
            let mut dist = self.mc.wipe_distance;
            let share = left * 0.7;
            let tail = std::mem::take(&mut self.tail);
            for q in tail.iter().rev().skip(1) {
                let d = ((q[0] - self.pos[0]).powi(2) + (q[1] - self.pos[1]).powi(2) + (q[2] - self.pos[2]).powi(2)).sqrt();
                if d < 1e-6 {
                    continue;
                }
                let t = (dist / d).min(1.0);
                let to = std::array::from_fn(|k| self.pos[k] + (q[k] - self.pos[k]) * t);
                let e = share * (d * t) / self.mc.wipe_distance;
                // Slow enough that the extruder keeps up.
                let f = (v * d * t / e.max(1e-6)).min(self.ps.travel_speed * 0.5).min(self.slope_cap(self.pos, to));
                self.push(to, -e, f, Role::Travel, 0.0, 0.0);
                left -= e;
                self.retracted += e;
                dist -= d * t;
                if dist <= 1e-6 {
                    break;
                }
            }
        }
        if left > 1e-6 {
            self.push(self.pos, -left, v, Role::Travel, 0.0, 0.0);
            self.retracted += left;
        }
    }
    fn unretract(&mut self) {
        if self.retracted > 1e-6 {
            let v = if self.mc.deretraction_speed > 0.0 { self.mc.deretraction_speed } else { self.retraction().1 };
            self.push(self.pos, self.retracted, v, Role::Travel, 0.0, 0.0);
            self.retracted = 0.0;
        }
    }
    /// Path speed at which the Z axis reaches its limit.
    fn slope_cap(&self, a: [f64; 3], b: [f64; 3]) -> f64 {
        let dz = (b[2] - a[2]).abs();
        if dz < 1e-6 {
            return f64::INFINITY;
        }
        let l = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2) + dz * dz).sqrt();
        self.mc.machine_max_speed_z * 0.95 * l / dz
    }

    fn travel(&mut self, to: [f64; 3], outline: Option<&EdgeIndex>) {
        let (a, b) = (p2(self.pos[0], self.pos[1]), p2(to[0], to[1]));
        let d = a.dist(b);
        let v = self.ps.travel_speed;
        if self.lost {
            // Straight up from wherever the head is, across above everything printed, then down.
            self.above(b, to[2]);
            self.go(to, self.mc.machine_max_speed_z);
            self.unretract();
            return;
        }
        if d < 0.05 && (to[2] - self.pos[2]).abs() < 0.05 {
            self.go(to, v.min(self.slope_cap(self.pos, to)));
            return;
        }
        let inside = outline.is_some_and(|o| self.ps.reduce_infill_retraction && o.contains(a) && o.contains(b) && !o.crosses(a, b));
        let hop = self.retraction().2;
        let zmax = self.ceil(f64::INFINITY).max(to[2]);
        let low = self.pos[2].max(to[2]);
        // On curved layers the straight line between two points can cut through a crest.
        let blocked = self.curved && d > 0.6 && !self.clear(a, b, self.pos[2], to[2]);
        if (d < self.mc.retraction_minimum_travel || inside) && !blocked {
            let f = v.min(self.slope_cap(self.pos, to));
            self.go(to, f);
            self.unretract();
            return;
        }
        self.retract(true);
        let mut z = low + hop;
        if self.curved {
            // Lift only as far as this move needs.
            let top = self.map.top + hop.max(0.3);
            z = low + hop.max(0.2);
            while z < top && !self.clear(a, b, z, z) {
                z += 0.2;
            }
            z = z.min(top.max(low));
        }
        let z = z.min(zmax.max(low));
        let vz = self.mc.machine_max_speed_z;
        if z > self.pos[2] + 1e-6 {
            self.go([self.pos[0], self.pos[1], z], vz);
        }
        let over = [to[0], to[1], z];
        self.go(over, v.min(self.slope_cap(self.pos, over)));
        self.go(to, vz);
        self.unretract();
    }

    /// Whether the toolhead passes between two points without touching the print.
    fn clear(&self, a: P2, b: P2, za: f64, zb: f64) -> bool {
        let mut t = self.mc.tool();
        // Half of what the final check tolerates.
        let slack = 0.4 * collide::tolerance(&t, self.ps.layer_height, self.plan.field.max_slope_deg);
        // This grid is coarser than the one of the final check. Widen the tip by its error,
        // or thin walls slip through here and are only caught there.
        t.tip_radius += 0.35;
        t.nozzle_radius = t.nozzle_radius.max(t.tip_radius);
        let n = (a.dist(b) / 0.4).ceil().max(1.0) as usize;
        (0..=n).all(|k| {
            let u = k as f64 / n as f64;
            self.map.hit(a.lerp(b, u), za + (zb - za) * u, &t, slack).is_none()
        })
    }

    /// Lifts a path onto its layer. Splits where the layer has no thickness.
    fn lift(&self, e: &Ex, l: &PlanLayer) -> Vec<Vec<Pt>> {
        let f = &self.plan.field;
        let step = if l.layer.curved { f.step() } else { f64::INFINITY };
        let total = path_len(&e.pts, false);
        let mut out = vec![];
        let mut cur: Vec<Pt> = vec![];
        let mut run = 0.0;
        let comp = self.ps.np_tip_compensation / 100.0;
        let mut add = |q: P2, w: f64, v: f64, s: f64, cur: &mut Vec<Pt>| {
            let Local { mut z, mut th } = f.local(&l.layer, q);
            if th <= 0.0 {
                if cur.len() > 1 {
                    out.push(std::mem::take(cur));
                }
                cur.clear();
                return;
            }
            if !self.ps.np_flow_compensation {
                th = l.layer.dz;
            }
            z += e.shift * th;
            if comp > 0.0 && l.layer.curved {
                z += comp * self.mc.np_tip_radius * f.grad(q).len();
            }
            if e.spiral {
                z += l.layer.dz * (s / total - 1.0);
            }
            cur.push(Pt { p: [q.x, q.y, z + l.lift], w, th: th * e.thick, flow: e.flow, v });
        };
        add(e.pts[0], e.width(0), 0.0, 0.0, &mut cur);
        for k in 1..e.pts.len() {
            let (a, b) = (e.pts[k - 1], e.pts[k]);
            let d = a.dist(b);
            let n = (d / step).ceil().max(1.0) as usize;
            let v = e.speed.get(k - 1).copied().unwrap_or(0.0);
            for j in 1..=n {
                let t = j as f64 / n as f64;
                add(a.lerp(b, t), e.width(k - 1) + (e.width(k) - e.width(k - 1)) * t, v, run + d * t, &mut cur);
            }
            run += d;
        }
        if cur.len() > 1 {
            out.push(cur);
        }
        out
    }

    fn extrude(&mut self, e: &Ex, l: &PlanLayer, outline: Option<&EdgeIndex>) {
        if e.pts.len() < 2 {
            return;
        }
        self.style = &self.plan.styles[e.style].ps;
        let closed = e.closed();
        let over = matches!(e.role, Role::Bridge | Role::OverhangWall);
        for mut pts in self.lift(e, l) {
            if closed && !e.spiral && matches!(e.role, Role::OuterWall | Role::InnerWall | Role::OverhangWall) {
                let outer = e.role != Role::InnerWall;
                if outer && self.ps.seam_slope && !l.layer.curved && self.layer > 0 {
                    pts = scarf(&pts, self.ps.seam_slope_min_length);
                } else {
                    shorten(&mut pts, self.mc.nozzle_diameter * self.ps.seam_gap / 100.0);
                }
            }
            if pts.len() < 2 {
                continue;
            }
            self.travel(pts[0].p, outline);
            if over != self.fan_over {
                self.fan_over = over;
                self.cmds.push(Cmd::Fan(if over { -2.0 } else { -1.0 }));
            }
            let small = closed && matches!(e.role, Role::OuterWall) && path_len(&e.pts, false) < 2.0 * PI * self.ps.small_perimeter_threshold;
            let fil = self.fil();
            let ratio = fil.filament_flow_ratio * self.style.print_flow_ratio / area_of(fil);
            let mut base = self.speed(e.role);
            if small && self.layer > 0 {
                base = base.min(self.style.small_perimeter_speed);
            }
            self.tail.clear();
            self.tail.push(pts[0].p);
            for w in pts.windows(2) {
                let (a, b) = (w[0], w[1]);
                // Volume per XY length: constant thickness is measured vertically, so
                // slopes need no extra factor.
                let xy = (b.p[0] - a.p[0]).hypot(b.p[1] - a.p[1]);
                if xy < 1e-6 {
                    continue;
                }
                let dz = b.p[2] - a.p[2];
                let len = (xy * xy + dz * dz).sqrt();
                let (bw, th) = ((a.w + b.w) * 0.5, (a.th + b.th) * 0.5);
                let ar = if e.role == Role::Bridge && self.style.thick_bridges {
                    PI * self.mc.nozzle_diameter * self.mc.nozzle_diameter / 4.0
                } else {
                    bead_area(bw, th)
                } * (a.flow + b.flow) * 0.5;
                let vol = ar * xy;
                let mut v = if b.v > 0.0 { b.v.min(base) } else { base };
                if dz.abs() > 0.02 * xy {
                    v = v.min(self.ps.np_speed);
                }
                v = v.min(self.slope_cap(a.p, b.p)).min(fil.filament_max_volumetric_speed * len / vol.max(1e-9)).max(0.5);
                self.push(b.p, vol * ratio, v, e.role, bw, th);
                if self.curved {
                    self.map.line(a.p, b.p, bw);
                }
                self.map.top = self.map.top.max(b.p[2]);
                self.tail.push(b.p);
                if self.tail.len() > 64 {
                    self.tail.drain(..32);
                }
            }
        }
    }

    fn layer(&mut self, i: usize, l: &PlanLayer) -> Result<()> {
        self.layer = i as u32;
        self.facts.layer_num = i;
        self.facts.layer_z = l.z;
        self.facts.top_z = self.map.top.max(l.z);
        let g = self.render("Before layer change", &self.mc.before_layer_change_gcode.clone())?;
        self.custom(g);
        self.cmds.push(Cmd::Layer(i as u32, l.z, l.layer.dz));
        let begin = self.cmds.len();
        let g = self.render("Layer change", &self.mc.layer_change_gcode.clone())?;
        self.custom(g);
        if i == 1 {
            let (f, mut s) = (self.fil(), String::new());
            if f.nozzle_temperature != f.nozzle_temperature_initial_layer {
                let _ = writeln!(s, "M104 S{}", f.nozzle_temperature);
            }
            if f.bed_temperature != f.bed_temperature_initial_layer {
                let _ = writeln!(s, "M140 S{}", f.bed_temperature);
            }
            self.raw(s);
        }
        self.retraction = l.retraction.or(self.retraction);
        for g in &l.gcode {
            let g = self.render("Custom", g)?;
            self.custom(format!("; CUSTOM_GCODE\n{g}"));
        }
        if let Some(m) = &l.pause {
            self.pause(m, None)?;
        }
        let outline = EdgeIndex::new(&l.outline);
        let mut k = 0;
        let tower = self.plan.tower.clone().filter(|t| i <= t.last_layer);
        let changes = {
            let mut s = self.slot;
            l.groups.iter().filter(|g| std::mem::replace(&mut s, g.slot) != g.slot).count()
        };
        // Slices (top, thickness) that bring the tower level with this layer.
        let mut slices: Vec<(f64, f64)> = vec![];
        if tower.is_some() {
            let (dz, rise) = (l.layer.dz, l.z - self.tower_z);
            if rise >= dz * 0.5 {
                let n = (rise / dz.max(self.mc.nozzle_diameter * 0.7) - 1e-6).ceil().max(1.0);
                slices = (1..=n as usize).map(|j| (self.tower_z + rise * j as f64 / n, rise / n)).collect();
            } else if changes > 0 {
                // Curved layers can share a height; the new color still needs its purge.
                slices = vec![(self.tower_z + dz, dz)];
            }
            self.tower_z = slices.last().map_or(self.tower_z, |s| s.0);
        }
        let base = slices.len().saturating_sub(1);
        for g in &l.groups {
            if g.slot != self.slot {
                self.change(g.slot, l)?;
                if let (Some(t), Some(&top)) = (&tower, slices.last()) {
                    if k == 0 {
                        slices[..base].iter().for_each(|&s| self.tower(t, 0, 0, l, s));
                    }
                    self.tower(t, k, changes, l, top);
                }
                k += 1;
            } else if let (Some(t), 0, 0) = (&tower, k, changes) {
                slices.iter().for_each(|&s| self.tower(t, 0, 0, l, s));
            }
            for e in &g.paths {
                self.label(e.object);
                self.extrude(e, l, Some(&outline));
            }
            self.label(0);
        }
        self.cool(begin, i);
        Ok(())
    }

    /// Announces the objects to firmware that can skip them.
    fn define_objects(&mut self) {
        let f = self.mc.gcode_flavor.as_str();
        if !self.ps.exclude_object || self.mc.is_bambu() || !["klipper", "marlin2", "reprapfirmware"].contains(&f) {
            return;
        }
        for (i, o) in self.job.objects.iter().enumerate() {
            let name: String = o.name.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
            self.labels.push(format!("{name}_{}", i + 1));
        }
        let g = if self.klipper() {
            self.job.objects.iter().zip(&self.labels).map(|(o, n)| {
                let (l, h) = o.mesh.bounds();
                format!("EXCLUDE_OBJECT_DEFINE NAME={n} CENTER={:.2},{:.2} POLYGON=[[{x0:.2},{y0:.2}],[{x1:.2},{y0:.2}],[{x1:.2},{y1:.2}],[{x0:.2},{y1:.2}]]", (l[0] + h[0]) / 2.0, (l[1] + h[1]) / 2.0, x0 = l[0], y0 = l[1], x1 = h[0], y1 = h[1])
            }).collect::<Vec<_>>().join("\n")
        } else {
            format!("M486 T{}", self.labels.len())
        };
        self.cmds.push(Cmd::Raw(g));
    }
    fn label(&mut self, to: u16) {
        if self.labels.is_empty() || to == self.object {
            return;
        }
        let g = if self.klipper() {
            let mut g = vec![];
            if self.object > 0 { g.push(format!("EXCLUDE_OBJECT_END NAME={}", self.labels[self.object as usize - 1])) }
            if to > 0 { g.push(format!("EXCLUDE_OBJECT_START NAME={}", self.labels[to as usize - 1])) }
            g.join("\n")
        } else {
            format!("M486 S{}", to as i64 - 1)
        };
        self.object = to;
        self.cmds.push(Cmd::Raw(g));
    }

    /// Prime tower slice: frame plus dense bands for this layer's changes.
    fn tower(&mut self, t: &crate::plan::Tower, k: usize, changes: usize, l: &PlanLayer, (top, h): (f64, f64)) {
        let w = self.plan.widths.support;
        let flat = PlanLayer { layer: crate::field::Layer { curved: false, zeta: top, dz: h }, lift: 0.0, groups: vec![], outline: vec![], pause: None, ..l.clone() };
        let r = t.rect;
        let s = walls::spacing(w, h);
        if k == 0 {
            for d in [0.5, 1.5] {
                let mut p = BBox2 { min: r.min + p2(d * s, d * s), max: r.max - p2(d * s, d * s) }.rect();
                p.push(p[0]);
                self.extrude(&Ex::new(Role::PrimeTower, p, w), &flat, None);
            }
        }
        let bands = ((r.size().y - 4.0 * s) / t.band.min(r.size().y - 4.0 * s)).floor().max(1.0) as usize;
        let height = (r.size().y - 4.0 * s) / bands as f64;
        let fill = |me: &mut Self, b: usize, gap: f64| {
            let (y0, y1) = (r.min.y + 2.0 * s + b as f64 * height, r.min.y + 2.0 * s + (b + 1) as f64 * height);
            let (x0, x1) = (r.min.x + 1.7 * s, r.max.x - 1.7 * s);
            let mut p = vec![];
            let mut y = y0 + gap * 0.5;
            while y < y1 {
                let row = [p2(x0, y), p2(x1, y)];
                if (p.len() / 2) % 2 == 0 { p.extend(row) } else { p.extend([row[1], row[0]]) }
                y += gap;
            }
            me.extrude(&Ex::new(Role::PrimeTower, p, w), &flat, None);
        };
        if changes > 0 {
            fill(self, k.min(bands - 1), s);
        }
        if k + 1 >= changes {
            (changes..bands).for_each(|b| fill(self, b, s * 5.0));
        }
    }

    fn change(&mut self, to: u8, l: &PlanLayer) -> Result<()> {
        let from = self.slot;
        self.changes += 1;
        self.facts.current = from;
        self.facts.next = to;
        self.facts.change_index = self.changes;
        self.facts.top_z = self.map.top.max(l.z);
        let g = self.render("Filament end", &self.fil().filament_end_gcode.clone())?;
        if self.ps.color_change_mode == "manual" {
            self.raw(g);
            let f = &self.job.filaments[to as usize - 1].settings;
            self.pause(&format!("Load filament {to}: {} {}", f.filament_type, f.filament_colour), Some(to))?;
            self.slot = to;
            self.facts.current = to;
            return self.filament_start();
        }
        self.retract(true);
        let z = self.ceil(self.map.top.max(self.pos[2]) + 1.0);
        self.go([self.pos[0], self.pos[1], z], self.mc.machine_max_speed_z);
        self.raw(g);
        self.facts.pos = self.pos;
        let c = self.render("Filament change", &self.mc.change_filament_gcode.clone())?;
        let has_tool = c.lines().any(|x| word(x) == format!("T{}", to - 1));
        let c = if has_tool { c } else { format!("{c}\nT{}", to - 1) };
        let secs = self.job.printer.raw.get("machine_load_filament_time").and_then(<f64 as crate::settings::Setting>::parse).unwrap_or(0.0)
            + self.job.printer.raw.get("machine_unload_filament_time").and_then(<f64 as crate::settings::Setting>::parse).unwrap_or(0.0);
        // The change moves the head, and its last position is not known here.
        self.lost = true;
        let primes = c.lines().any(|l| matches!(word(l), "G0" | "G1") && l.split_whitespace().skip(1).any(|p| p.starts_with('E')));
        self.cmds.push(Cmd::Dwell(if secs > 0.0 { secs } else { 20.0 }, c));
        self.slot = to;
        self.facts.current = to;
        self.restore();
        let f = self.fil();
        let t = if self.layer == 0 { f.nozzle_temperature_initial_layer } else { f.nozzle_temperature };
        if self.ps.ooze_prevention && !self.mc.is_bambu() && !self.mc.single_extruder_multi_material {
            let idle = self.job.filaments[from as usize - 1].settings.nozzle_temperature + self.ps.standby_temperature_delta;
            self.raw(format!("M104 T{} S{}", from - 1, idle.max(0)));
        }
        self.raw(format!("M109 S{t}"));
        // A single nozzle leaves the change primed. A tool comes back as it was put away.
        self.parked[from as usize - 1] = self.retracted;
        self.retracted = if self.mc.single_extruder_multi_material || primes { 0.0 } else { self.parked[to as usize - 1] };
        self.tail.clear();
        self.filament_start()
    }

    /// Parks, stops, and gets the nozzle ready again. `swap` = new slot for a manual change.
    fn pause(&mut self, msg: &str, swap: Option<u8>) -> Result<()> {
        let (ps, mc) = (self.ps, self.mc);
        self.pauses += 1;
        self.retract(true);
        let back = self.pos;
        let z = self.ceil(self.map.top.max(self.pos[2]) + ps.manual_park_lift);
        self.go([back[0], back[1], z], mc.machine_max_speed_z);
        let corner = park(mc, &self.plan.bbox);
        let px = if ps.manual_park_x >= 0.0 { ps.manual_park_x } else { corner.x };
        let py = if ps.manual_park_y >= 0.0 { ps.manual_park_y } else { corner.y };
        self.go([px, py, z], ps.travel_speed);
        let t = if ps.manual_change_gcode.trim().is_empty() { mc.machine_pause_gcode.clone() } else { ps.manual_change_gcode.clone() };
        // M600 unloads, loads and purges by itself.
        let own = !t.lines().any(|l| l.trim_start().starts_with("M600"));
        if own && swap.is_some() && ps.manual_unload_length > 0.0 {
            // Short push first so the tip comes out clean.
            let to = if mc.use_relative_e_distances { 0.0 } else { 5.0 } - ps.manual_unload_length;
            self.raw(format!("G92 E0\nG1 E5 F300\nG1 E{to:.1} F1500\nG92 E0"));
        }
        let clean: String = msg.chars().filter(|c| !c.is_control() && *c != ';').collect();
        let mut g = format!("; {clean}\n; PAUSE_PRINTING\n");
        if !mc.is_bambu() {
            let _ = writeln!(g, "M117 {clean}");
        }
        let t = self.render("Pause", &t)?;
        let prusa = mc.printer_model.contains("Prusa") || self.job.printer.raw.get("printer_settings_id").is_some_and(|v| v.to_string().contains("Prusa"));
        if !crate::profiles::stops(&t, &mc.gcode_flavor, prusa, true) {
            return Err(Error::Slice(format!("The pause G-code \"{}\" does not stop a printer with {} firmware, so the print would run on without the pause. Set the pause G-code to {}.", t.trim().replace('\n', " / "), mc.gcode_flavor, crate::profiles::pause_default(&mc.gcode_flavor, prusa))));
        }
        g += &t;
        self.lost = true;
        self.cmds.push(Cmd::Dwell(if swap.is_some() { 120.0 } else { 30.0 }, g));
        self.restore();
        {
            let f = &self.job.filaments[swap.unwrap_or(self.slot) as usize - 1].settings;
            let t = if self.layer == 0 { f.nozzle_temperature_initial_layer } else { f.nozzle_temperature };
            let mut g = format!("M109 S{t}\n");
            if own && swap.is_some() && ps.manual_purge_length > 0.0 {
                let r = self.retraction().0;
                let v = (f.filament_max_volumetric_speed * 0.5 / area_of(f) * 60.0).min(600.0);
                let _ = writeln!(g, "; purge\nG1 E{:.2} F{v:.0}\nG4 P2000\nG1 E{:.2} F{:.0}\nG92 E0", ps.manual_purge_length, if mc.use_relative_e_distances { 0.0 } else { ps.manual_purge_length } - r, self.retraction().1 * 60.0);
                self.retracted = r;
            }
            self.raw(g);
        }
        self.tail.clear();
        Ok(())
    }

    /// Enforces minimum layer time and resolves fan speeds for the finished layer.
    fn cool(&mut self, begin: usize, i: usize) {
        let f = self.fil();
        let (mut te, mut tt) = (0.0, 0.0);
        let mut p: Option<[f64; 3]> = None;
        for c in &self.cmds[begin..] {
            if let Cmd::Move(m) = c {
                if let Some(q) = p {
                    let d = ((m.to[0] - q[0]).powi(2) + (m.to[1] - q[1]).powi(2) + (m.to[2] - q[2]).powi(2)).sqrt();
                    let t = d.max(if d < 1e-9 { m.e.abs() } else { 0.0 }) / m.f.max(0.1);
                    if m.role == Role::Travel { tt += t } else { te += t }
                }
                p = Some(m.to);
            }
        }
        let min = f.slow_down_layer_time;
        if te + tt < min && te > 0.0 && i > 0 {
            let k = te / (min - tt).max(te);
            for c in &mut self.cmds[begin..] {
                if let Cmd::Move(m) = c {
                    if m.role != Role::Travel {
                        m.f = (m.f * k).max(f.slow_down_min_speed.min(m.f));
                    }
                }
            }
        }
        let time = (te + tt).max(1e-3);
        let off = (i as i64) < f.close_fan_the_first_x_layers;
        let normal = if off {
            0.0
        } else {
            let t = ((f.fan_cooling_layer_time - time) / (f.fan_cooling_layer_time - min).max(1e-3)).clamp(0.0, 1.0);
            if time > f.fan_cooling_layer_time { f.fan_min_speed } else { f.fan_min_speed + (f.fan_max_speed - f.fan_min_speed) * t }
        };
        let over = if off { 0.0 } else { f.overhang_fan_speed.max(normal) };
        self.cmds.insert(begin, Cmd::Fan(if self.first_fan(begin) { over } else { normal }));
        for c in &mut self.cmds[begin + 1..] {
            if let Cmd::Fan(v) = c {
                *v = if *v == -2.0 { over } else if *v == -1.0 { normal } else { *v };
            }
        }
    }
    /// Whether the layer starts in overhang state carried over from the previous one.
    fn first_fan(&self, begin: usize) -> bool {
        self.cmds[begin..].iter().find_map(|c| if let Cmd::Fan(v) = c { Some(*v == -1.0) } else { None }).unwrap_or(self.fan_over)
    }
}

fn shorten(p: &mut Vec<Pt>, mut d: f64) {
    while d > 0.0 && p.len() > 2 {
        let (a, b) = (p[p.len() - 2], p[p.len() - 1]);
        let l = (b.p[0] - a.p[0]).hypot(b.p[1] - a.p[1]);
        if l > d {
            let t = 1.0 - d / l;
            let k = p.len() - 1;
            (0..3).for_each(|i| p[k].p[i] = a.p[i] + (b.p[i] - a.p[i]) * t);
            return;
        }
        d -= l;
        p.pop();
    }
}

/// Start ramps up from the previous layer; the end runs over it with fading flow.
fn scarf(p: &[Pt], want: f64) -> Vec<Pt> {
    let dist = |a: &Pt, b: &Pt| (b.p[0] - a.p[0]).hypot(b.p[1] - a.p[1]);
    let total: f64 = p.windows(2).map(|w| dist(&w[0], &w[1])).sum();
    let len = want.min(total * 0.4);
    if len < 2.0 {
        return p.to_vec();
    }
    let mut head = vec![];
    let mut tail = vec![];
    let mut rest = vec![];
    let mut s = 0.0;
    let mix = |a: &Pt, b: &Pt, t: f64| Pt { p: std::array::from_fn(|k| a.p[k] + (b.p[k] - a.p[k]) * t), w: a.w + (b.w - a.w) * t, ..*b };
    for w in p.windows(2) {
        let l = dist(&w[0], &w[1]);
        let n = if s < len { (l / 1.0).ceil().max(1.0) as usize } else { 1 };
        for j in 0..n {
            let a = mix(&w[0], &w[1], j as f64 / n as f64);
            let at = s + l * j as f64 / n as f64;
            if at < len {
                let t = at / len;
                let mut up = a;
                up.p[2] -= a.th * (1.0 - t);
                up.th = (a.th * t).max(a.th * 0.1);
                head.push(up);
                tail.push(Pt { flow: a.flow * (1.0 - t).max(0.05), ..a });
            } else {
                rest.push(a);
            }
        }
        s += l;
    }
    head.extend(rest);
    head.extend(tail);
    head
}

fn emit(w: &Writer, start: [f64; 3], t: &[f64], prep: f64, sum: &Summary) -> String {
    let (ps, mc) = (w.ps, w.mc);
    let bambu = mc.is_bambu();
    let mut o = String::with_capacity(w.cmds.len() * 34);
    let total = sum.time_s;
    let hms = |s: f64| {
        let s = s.round() as u64;
        if s >= 3600 { format!("{}h {}m {}s", s / 3600, s / 60 % 60, s % 60) } else { format!("{}m {}s", s / 60, s % 60) }
    };
    let join = |f: &dyn Fn(&Usage) -> String| sum.filament.iter().map(f).collect::<Vec<_>>().join(",");
    let fils: Vec<&Filament> = w.job.filaments.iter().map(|f| &f.settings).collect();
    let _ = writeln!(o, "; HEADER_BLOCK_START");
    let _ = writeln!(o, "; SliceNP {}{}", env!("CARGO_PKG_VERSION"), if bambu { " (BambuStudio compatible)" } else { "" });
    let _ = writeln!(o, "; model printing time: {}; total estimated time: {}", hms(total - prep), hms(total));
    let _ = writeln!(o, "; total layer number: {}", sum.layers);
    let _ = writeln!(o, "; total filament length [mm] : {}", join(&|u| format!("{:.2}", u.mm)));
    let _ = writeln!(o, "; total filament volume [cm^3] : {}", join(&|u| format!("{:.2}", u.mm * area_of(fils[u.slot as usize - 1]))));
    let _ = writeln!(o, "; total filament weight [g] : {}", join(&|u| format!("{:.2}", u.g)));
    let _ = writeln!(o, "; filament_density: {}", fils.iter().map(|f| f.filament_density.to_string()).collect::<Vec<_>>().join(","));
    let _ = writeln!(o, "; filament_diameter: {}", fils.iter().map(|f| f.filament_diameter.to_string()).collect::<Vec<_>>().join(","));
    let _ = writeln!(o, "; max_z_height: {:.2}\n; filament: {}\n; HEADER_BLOCK_END\n", w.plan.layers.last().map_or(0.0, |l| l.z), sum.filament.iter().map(|u| u.slot.to_string()).collect::<Vec<_>>().join(","));
    let _ = writeln!(o, "; CONFIG_BLOCK_START");
    for (k, v) in mc.to_map().into_iter().chain(ps.to_map()) {
        let _ = writeln!(o, "; {k} = {}", v.as_str().map(clean).unwrap_or_else(|| v.to_string()));
    }
    // Keys that other tools read from sliced files.
    let raw = |r: &crate::profiles::Raw, k: &str| -> Option<String> {
        r.get(k).map(|v| clean(&match v {
            serde_json::Value::Array(a) => a.iter().map(|x| x.as_str().map_or_else(|| x.to_string(), String::from)).collect::<Vec<_>>().join(","),
            serde_json::Value::String(s) => s.clone(),
            v => v.to_string(),
        }))
    };
    let area = raw(&w.job.printer.raw, "printable_area").unwrap_or_else(|| {
        let (x, y) = (mc.bed_origin_x, mc.bed_origin_y);
        format!("{x}x{y},{}x{y},{}x{},{x}x{}", x + mc.bed_x, x + mc.bed_x, y + mc.bed_y, y + mc.bed_y)
    });
    let _ = writeln!(o, "; printable_area = {area}");
    let _ = writeln!(o, "; printer_settings_id = {}", raw(&w.job.printer.raw, "printer_settings_id").unwrap_or_else(|| clean(&mc.printer_model)));
    let _ = writeln!(o, "; print_settings_id = {}", raw(&w.job.process.raw, "print_settings_id").unwrap_or_else(|| "SliceNP".into()));
    for (k, _) in Filament::default().to_map() {
        let v: Vec<String> = fils.iter().map(|f| f.to_map()[&k].clone()).map(|v| v.as_str().map(clean).unwrap_or_else(|| v.to_string())).collect();
        let _ = writeln!(o, "; {k} = {}", v.join(";"));
    }
    let _ = writeln!(o, "; CONFIG_BLOCK_END\n\n; EXECUTABLE_BLOCK_START\nM73 P0 R{}", (total / 60.0).round());
    if bambu {
        let _ = writeln!(o, "; FEATURE: Custom");
    }

    let mut pos = start;
    let (mut e_abs, mut feed, mut acc, mut jerk) = (0.0f64, 0.0f64, 0.0f64, false);
    let mut role = Role::Custom;
    let (mut width, mut height) = (0f32, 0f32);
    let mut elapsed = prep;
    let mut shown = u64::MAX;
    let num = |o: &mut String, c: char, v: f64, d: usize| {
        let s = format!("{v:.d$}");
        let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.') } else { &s };
        let _ = write!(o, " {c}{}", if s == "-0" { "0" } else { s });
    };
    let arcs = ps.enable_arc_fitting && ["marlin", "marlin2", "bambu", "klipper", "reprapfirmware"].contains(&mc.gcode_flavor.as_str());
    let mut done = 0;
    for (ci, (c, dt)) in w.cmds.iter().zip(t).enumerate() {
        elapsed += dt;
        if ci < done {
            continue;
        }
        match c {
            Cmd::Raw(s) | Cmd::Dwell(_, s) => {
                if role != Role::Custom && s.contains('T') && !s.starts_with("EXCLUDE_OBJECT") && !s.starts_with("M486") {
                    let _ = writeln!(o, "{}", if bambu { "; FEATURE: Custom" } else { ";TYPE:Custom" });
                    role = Role::Custom;
                }
                o.push_str(s);
                o.push('\n');
                (feed, acc) = (0.0, 0.0);
                if s.contains("G92 E0") {
                    e_abs = 0.0;
                }
            }
            Cmd::Fan(p) => {
                let v = (p / 100.0 * 255.0).round() as i64;
                let _ = writeln!(o, "{}", if v == 0 && !bambu { "M107".into() } else { format!("M106 {}S{v}", if bambu { "P1 " } else { "" }) });
            }
            Cmd::Layer(i, z, h) => {
                if bambu {
                    let _ = writeln!(o, "; CHANGE_LAYER\n; Z_HEIGHT: {z:.3}\n; LAYER_HEIGHT: {h:.3}");
                } else {
                    let _ = writeln!(o, ";LAYER_CHANGE\n;Z:{z:.3}\n;HEIGHT:{h:.3}");
                }
                let left = ((total - elapsed) / 60.0).round().max(0.0) as u64;
                let pc = (elapsed / total * 100.0).clamp(0.0, 100.0) as u64;
                if pc * 100_000 + left != shown {
                    shown = pc * 100_000 + left;
                    let _ = writeln!(o, "M73 P{pc} R{left}");
                }
                if bambu && !mc.layer_change_gcode.contains("M73 L") {
                    let _ = writeln!(o, "M73 L{}", i + 1);
                } else if w.klipper() {
                    let _ = writeln!(o, "SET_PRINT_STATS_INFO CURRENT_LAYER={}", i + 1);
                }
                if !mc.use_relative_e_distances {
                    let _ = writeln!(o, "G92 E0");
                    e_abs = 0.0;
                }
            }
            Cmd::Move(m) => {
                if m.role != Role::Travel && m.role != role {
                    role = m.role;
                    let _ = writeln!(o, "{}{}", if bambu { "; FEATURE: " } else { ";TYPE:" }, feature(role));
                }
                if m.role != Role::Travel && ((m.w - width).abs() > 0.02 || (m.h - height).abs() > 0.015) {
                    if (m.w - width).abs() > 0.02 {
                        width = m.w;
                        let _ = writeln!(o, "{}{width:.3}", if bambu { "; LINE_WIDTH: " } else { ";WIDTH:" });
                    }
                    if (m.h - height).abs() > 0.015 {
                        height = m.h;
                        let _ = writeln!(o, "{}{height:.3}", if bambu { "; LAYER_HEIGHT: " } else { ";HEIGHT:" });
                    }
                }
                if ps.default_acceleration > 0.0 && (m.accel - acc).abs() > 0.5 && m.accel > 0.0 {
                    acc = m.accel;
                    let a = acc.round();
                    let _ = match mc.gcode_flavor.as_str() {
                        "klipper" => writeln!(o, "SET_VELOCITY_LIMIT ACCEL={a}"),
                        "marlin2" => writeln!(o, "M204 {}{a}", if m.role == Role::Travel { "T" } else { "P" }),
                        "reprapfirmware" => writeln!(o, "M204 P{a} T{a}"),
                        "repetier" => writeln!(o, "M201 X{a} Y{a}"),
                        "ultimaker" | "makerware" | "sailfish" => Ok(()),
                        _ => writeln!(o, "M204 S{a}"),
                    };
                }
                if !jerk && ps.default_jerk > 0.0 {
                    jerk = true;
                    let j = ps.default_jerk;
                    let _ = if w.klipper() { writeln!(o, "SET_VELOCITY_LIMIT SQUARE_CORNER_VELOCITY={j}") } else { writeln!(o, "M205 X{j} Y{j}") };
                }
                let mv = [0, 1, 2].map(|k| (m.to[k] - pos[k]).abs() > 5e-4);
                if !mv.iter().any(|x| *x) && m.e.abs() < 1e-6 && m.sync == 0 {
                    continue;
                }
                if let Some((j, q, ccw)) = if arcs { arc(&w.cmds, ci, pos, 0.02) } else { None } {
                    let run = w.cmds[ci..=j].iter().filter_map(|c| if let Cmd::Move(m) = c { Some(m) } else { None });
                    let (e, to) = run.fold((0.0, pos), |a, m| (a.0 + m.e, m.to));
                    e_abs += e;
                    o.push_str(if ccw { "G3" } else { "G2" });
                    num(&mut o, 'X', to[0], 3);
                    num(&mut o, 'Y', to[1], 3);
                    num(&mut o, 'I', q.x - pos[0], 3);
                    num(&mut o, 'J', q.y - pos[1], 3);
                    num(&mut o, 'E', if mc.use_relative_e_distances { e } else { e_abs }, 5);
                    feed = (m.f * 60.0).round().max(1.0);
                    num(&mut o, 'F', feed, 0);
                    o.push('\n');
                    pos = to;
                    done = j + 1;
                    continue;
                }
                o.push_str(if m.e == 0.0 { "G0" } else { "G1" });
                for (k, c) in ['X', 'Y', 'Z'].into_iter().enumerate() {
                    if mv[k] || m.sync >> k & 1 == 1 {
                        num(&mut o, c, m.to[k] + if k == 2 { mc.z_offset } else { 0.0 }, 3);
                    }
                }
                if m.e != 0.0 {
                    e_abs += m.e;
                    num(&mut o, 'E', if mc.use_relative_e_distances { m.e } else { e_abs }, 5);
                }
                // Bambu and Klipper take F along XYZ; so does Marlin.
                let f = (m.f * 60.0).round().max(1.0);
                if (f - feed).abs() > 0.5 {
                    feed = f;
                    num(&mut o, 'F', f, 0);
                }
                o.push('\n');
                pos = m.to;
            }
        }
    }
    let _ = writeln!(o, "M73 P100 R0\n; EXECUTABLE_BLOCK_END");
    let _ = writeln!(o, "; filament used [mm] = {}\n; filament used [g] = {}\n; estimated printing time (normal mode) = {}", join(&|u| format!("{:.2}", u.mm)), join(&|u| format!("{:.2}", u.g)), hms(total));
    o
}

/// Where to stop for a manual change: the usable bed corner with the most room, front first.
pub fn park(mc: &Printer, part: &BBox2) -> P2 {
    let (o, x, y) = (p2(mc.bed_origin_x, mc.bed_origin_y), mc.bed_x, mc.bed_y);
    let c = if mc.bed_round { [p2(x / 2.0, 8.0), p2(x - 8.0, y / 2.0), p2(8.0, y / 2.0), p2(x / 2.0, y - 8.0)] } else { [p2(5.0, 5.0), p2(x - 5.0, 5.0), p2(x - 5.0, y - 5.0), p2(5.0, y - 5.0)] };
    let bed = crate::plan::bed_region(mc);
    let mut best = (f64::NEG_INFINITY, o + c[1]);
    for p in c.map(|p| o + p) {
        let room = p.dist(p2(p.x.clamp(part.min.x, part.max.x), p.y.clamp(part.min.y, part.max.y))).min(20.0);
        if contains(&bed, p) && room > best.0 {
            best = (room, p);
        }
    }
    best.1
}

/// Longest run of flat extrusions from `i` that lies on one arc: end index, centre, direction.
fn arc(cmds: &[Cmd], i: usize, from: [f64; 3], tol: f64) -> Option<(usize, P2, bool)> {
    let Cmd::Move(a) = &cmds[i] else { return None };
    let mut pts = vec![p2(from[0], from[1])];
    let mut best = None;
    if a.e <= 0.0 || a.sync != 0 {
        return None;
    }
    let density = |m: &Move, l: f64| m.e / l.max(1e-9);
    let d0 = density(a, pts[0].dist(p2(a.to[0], a.to[1])));
    for (j, c) in cmds.iter().enumerate().skip(i).take(200) {
        let Cmd::Move(m) = c else { break };
        let (p, last) = (p2(m.to[0], m.to[1]), pts[pts.len() - 1]);
        let same = m.role == a.role && (m.f - a.f).abs() < 0.01 && m.accel == a.accel && (m.w - a.w).abs() < 0.01 && (m.h - a.h).abs() < 0.005;
        if !same || m.e <= 0.0 || (m.to[2] - from[2]).abs() > 1e-6 || (density(m, last.dist(p)) / d0 - 1.0).abs() > 0.02 {
            break;
        }
        pts.push(p);
        if pts.len() < 5 {
            continue;
        }
        let (u, v) = (pts[pts.len() / 2] - pts[0], p - pts[0]);
        let k = 2.0 * (u.x * v.y - u.y * v.x);
        if k.abs() < 1e-6 {
            break;
        }
        let (uu, vv) = (u.x * u.x + u.y * u.y, v.x * v.x + v.y * v.y);
        let q = pts[0] + p2((v.y * uu - u.y * vv) / k, (u.x * vv - v.x * uu) / k);
        let r = q.dist(pts[0]);
        let ccw = k > 0.0;
        let mut sweep = 0.0;
        let ok = (0.5..500.0).contains(&r) && pts.windows(2).all(|w| {
            let (s, t) = (w[0] - q, w[1] - q);
            let da = (s.x * t.y - s.y * t.x).atan2(s.x * t.x + s.y * t.y);
            sweep += da.abs();
            (da > 0.0) == ccw && (q.dist(w[1]) - r).abs() < tol && (q.dist(w[0].lerp(w[1], 0.5)) - r).abs() < tol
        });
        if !ok || sweep > 5.0 {
            break;
        }
        best = Some((j, q, ccw));
    }
    best
}

/// Whether raw G-code can leave the head somewhere else.
fn word(l: &str) -> &str {
    l.split(';').next().unwrap_or("").split_whitespace().next().unwrap_or("")
}
/// Keeps a value on its comment line: a line break would start a command.
fn clean(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\n', "\\n").chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}

fn moves(s: &str) -> bool {
    s.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with(';')).any(|l| {
        let w = l.split_whitespace().next().unwrap_or("");
        match w.as_bytes()[0] {
            b'G' => {
                let still = ["G4", "G9", "G17", "G21", "G90", "G91", "G92"].contains(&w);
                let e_only = matches!(w, "G0" | "G1") && !l.split_whitespace().skip(1).any(|p| p.starts_with(['X', 'Y', 'Z']));
                !still && !e_only
            }
            b'M' => ["M0", "M1", "M25", "M226", "M600", "M601", "M620", "M621", "M701", "M702"].contains(&w) || l.starts_with("M400 U1"),
            // Macros can do anything, apart from Klipper's own setters.
            _ => !w.starts_with("SET_"),
        }
    })
}

fn feature(r: Role) -> &'static str {
    match r {
        Role::OuterWall => "Outer wall",
        Role::InnerWall => "Inner wall",
        Role::OverhangWall => "Overhang wall",
        Role::SparseInfill => "Sparse infill",
        Role::SolidInfill => "Internal solid infill",
        Role::TopSurface => "Top surface",
        Role::BottomSurface => "Bottom surface",
        Role::Bridge => "Bridge",
        Role::GapInfill => "Gap infill",
        Role::Ironing => "Ironing",
        Role::Support => "Support",
        Role::SupportInterface => "Support interface",
        Role::Brim => "Brim",
        Role::Skirt => "Skirt",
        Role::PrimeTower => "Prime tower",
        Role::Travel | Role::Custom => "Custom",
    }
}
