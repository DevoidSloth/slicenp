//! Typed settings with UI metadata. Every key carries a label, range, tip and
//! visibility level, so the app builds its forms from this one table. Keys match
//! the names common to Bambu Studio / OrcaSlicer / PrusaSlicer-style profiles
//! where the meaning is the same.

use serde::Serialize;
use serde_json::{json, Map, Value};

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    Simple,
    Advanced,
    Expert,
}

#[derive(Clone, Debug, Serialize)]
pub struct Def {
    pub key: &'static str,
    pub kind: &'static str,
    pub default: Value,
    pub level: Level,
    pub category: &'static str,
    pub group: &'static str,
    pub label: &'static str,
    pub unit: &'static str,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub options: Vec<&'static str>,
    pub tip: &'static str,
}

pub trait Setting: Clone {
    const KIND: &'static str;
    fn parse(v: &Value) -> Option<Self>;
    fn json(&self) -> Value;
}
fn scalar(v: &Value) -> Option<&Value> {
    match v {
        Value::Array(a) => a.first(),
        Value::Null => None,
        v => Some(v),
    }
}
impl Setting for f64 {
    const KIND: &'static str = "float";
    fn parse(v: &Value) -> Option<f64> {
        let x = match scalar(v)? {
            Value::Number(n) => n.as_f64(),
            Value::String(s) => s.trim().trim_end_matches('%').parse().ok(),
            Value::Bool(b) => Some(*b as i32 as f64),
            _ => None,
        };
        x.filter(|x| x.is_finite())
    }
    fn json(&self) -> Value {
        json!(self)
    }
}
impl Setting for i64 {
    const KIND: &'static str = "int";
    fn parse(v: &Value) -> Option<i64> {
        f64::parse(v).map(|x| x.round() as i64)
    }
    fn json(&self) -> Value {
        json!(self)
    }
}
impl Setting for bool {
    const KIND: &'static str = "bool";
    fn parse(v: &Value) -> Option<bool> {
        match scalar(v)? {
            Value::Bool(b) => Some(*b),
            Value::Number(n) => n.as_f64().map(|x| x != 0.0),
            Value::String(s) => match s.trim() {
                "1" | "true" => Some(true),
                "0" | "false" | "" => Some(false),
                _ => None,
            },
            _ => None,
        }
    }
    fn json(&self) -> Value {
        json!(self)
    }
}
impl Setting for String {
    const KIND: &'static str = "string";
    fn parse(v: &Value) -> Option<String> {
        match scalar(v)? {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            Value::Bool(b) => Some((*b as i32).to_string()),
            _ => None,
        }
    }
    fn json(&self) -> Value {
        json!(self)
    }
}

pub enum Lim {
    Any,
    R(f64, f64),
    O(&'static [&'static str]),
}
use Level::*;
use Lim::*;

macro_rules! settings {
    ($name:ident { $( [$cat:literal / $grp:literal] $( $key:ident : $ty:ty = $def:expr, $lvl:ident, $label:literal, $unit:literal, $lim:expr, $tip:literal; )* )* }) => {
        #[derive(Clone, Debug, PartialEq)]
        pub struct $name { $($( pub $key: $ty, )*)* }
        impl Default for $name { fn default() -> Self { $name { $($( $key: $def.into(), )*)* } } }
        impl $name {
            pub fn defs() -> Vec<Def> {
                let d = $name::default();
                let mut v = vec![];
                $($({
                    let (min, max, options) = match $lim { Any => (None, None, vec![]), R(a, b) => (Some(a), Some(b), vec![]), O(o) => (None, None, o.to_vec()) };
                    let kind = if options.is_empty() { <$ty>::KIND } else { "enum" };
                    v.push(Def { key: stringify!($key), kind, default: d.$key.json(), level: $lvl, category: $cat, group: $grp, label: $label, unit: $unit, min, max, options, tip: $tip });
                })*)*
                v
            }
            /// Sets one key, clamping to its range. Returns false if the key is unknown or the value unusable.
            pub fn set(&mut self, key: &str, v: &Value) -> bool {
                match key {
                    $($( stringify!($key) => {
                        let Some(x) = <$ty>::parse(v) else { return false };
                        let ok = match $lim {
                            Any => true,
                            R(a, b) => { if let Some(n) = f64::parse(&x.json()) { if n < a || n > b { return <$ty>::parse(&json!(n.clamp(a, b))).map(|y| self.$key = y).is_some(); } } true }
                            O(o) => x.json().as_str().is_some_and(|s| o.contains(&s)),
                        };
                        if ok { self.$key = x; }
                        ok
                    } )*)*
                    _ => false,
                }
            }
            pub fn to_map(&self) -> Map<String, Value> {
                let mut m = Map::new();
                $($( m.insert(stringify!($key).into(), self.$key.json()); )*)*
                m
            }
            /// Applies every recognised key and returns the ones that were not usable.
            pub fn apply(&mut self, m: &Map<String, Value>) -> Vec<String> {
                m.iter().filter(|(k, v)| !self.set(k, v)).map(|(k, _)| k.clone()).collect()
            }
        }
    };
}

pub const INFILLS: &[&str] = &[
    "gyroid", "cubic", "adaptivecubic", "supportcubic", "grid", "line", "rectilinear", "alignedrectilinear", "zigzag",
    "triangles", "tri-hexagon", "honeycomb", "3dhoneycomb", "tpmsd", "tpmsp", "crosshatch", "concentric",
    "hilbertcurve", "archimedeanchords", "octagramspiral", "lightning", "quartercubic",
];
const SOLIDS: &[&str] = &["monotonic", "monotonicline", "rectilinear", "alignedrectilinear", "concentric", "hilbertcurve", "archimedeanchords", "octagramspiral"];

settings!(Process {
    ["Non-planar" / "Layer shape"]
    np_mode: String = "planar", Simple, "Layer shape", "", O(&["planar", "top_surface", "conformal", "wave", "tilt", "cone", "freeform"]), "How layers curve. Top surface smooths shallow slopes. Wave interlocks layers and suits stock toolheads. Tilt, cone and freeform redirect strength but need nozzle clearance.";
    np_auto_strength: bool = false, Simple, "Optimize for strength", "", Any, "Searches layer shapes with the strength solver and picks the one with the highest predicted safety factor for your loads.";
    np_angle: f64 = 10.0, Advanced, "Tilt or cone angle", "°", R(-60.0, 60.0), "Requested layer inclination. Reduced automatically when the toolhead would collide.";
    np_azimuth: f64 = 0.0, Advanced, "Tilt direction", "°", R(-360.0, 360.0), "Direction in which layers rise, counter-clockwise from +X.";
    np_wave_amplitude: f64 = 0.6, Advanced, "Wave amplitude", "mm", R(0.0, 5.0), "Height of each crest above the mean layer.";
    np_wave_length: f64 = 12.0, Advanced, "Wave length", "mm", R(3.0, 100.0), "Crest-to-crest distance.";
    np_poly: String = "", Expert, "Freeform coefficients", "", Any, "Comma-separated polynomial coefficients x, y, x², xy, y², x³, x²y, xy², y³ in mm. Written by the strength optimizer.";
    ["Non-planar" / "Limits"]
    np_max_angle: f64 = 20.0, Advanced, "Maximum slope", "°", R(1.0, 60.0), "Hard limit on layer slope, on top of the toolhead clearance limit. Surface quality drops above about 20°.";
    np_base_height: f64 = 0.8, Advanced, "Planar base", "mm", R(0.2, 20.0), "Flat layers printed first for bed adhesion.";
    np_cap_height: f64 = 0.8, Advanced, "Planar cap", "mm", R(0.0, 20.0), "Flat layers at the very top so flat tops stay flat. 0 disables.";
    np_shell_layers: i64 = 4, Advanced, "Curved shell layers", "", R(1.0, 20.0), "Number of curved layers in Top surface mode.";
    np_tip_compensation: f64 = 0.0, Expert, "Tip compensation", "%", R(0.0, 100.0), "Raises the nozzle on slopes so the flat tip does not dig into the uphill side.";
    np_flow_compensation: bool = true, Expert, "Thickness flow compensation", "", Any, "Scales extrusion to the local layer thickness.";
    np_collision_policy: String = "error", Expert, "If a collision is found", "", O(&["error", "warn"]), "The finished toolpath is checked against the toolhead shape. Error blocks export.";
    ["Quality" / "Layer height"]
    layer_height: f64 = 0.2, Simple, "Layer height", "mm", R(0.03, 1.5), "Thickness of each layer.";
    initial_layer_print_height: f64 = 0.2, Advanced, "First layer height", "mm", R(0.05, 1.5), "A thicker first layer sticks better.";
    adaptive_layers: bool = false, Advanced, "Adaptive layer height", "", Any, "Thinner layers on shallow slopes, thicker on vertical walls. Planar mode only.";
    adaptive_quality: f64 = 0.5, Advanced, "Adaptive quality", "", R(0.0, 1.0), "0 favours speed, 1 favours surface quality.";
    ["Quality" / "Line width"]
    line_width: f64 = 0.0, Advanced, "Default", "mm", R(0.0, 3.0), "0 = automatic from nozzle size.";
    initial_layer_line_width: f64 = 0.0, Expert, "First layer", "mm", R(0.0, 3.0), "0 = automatic.";
    outer_wall_line_width: f64 = 0.0, Expert, "Outer wall", "mm", R(0.0, 3.0), "0 = automatic.";
    inner_wall_line_width: f64 = 0.0, Expert, "Inner wall", "mm", R(0.0, 3.0), "0 = automatic.";
    top_surface_line_width: f64 = 0.0, Expert, "Top surface", "mm", R(0.0, 3.0), "0 = automatic.";
    sparse_infill_line_width: f64 = 0.0, Expert, "Sparse infill", "mm", R(0.0, 3.0), "0 = automatic.";
    internal_solid_infill_line_width: f64 = 0.0, Expert, "Solid infill", "mm", R(0.0, 3.0), "0 = automatic.";
    support_line_width: f64 = 0.0, Expert, "Support", "mm", R(0.0, 3.0), "0 = automatic.";
    ["Quality" / "Seam"]
    seam_position: String = "aligned", Advanced, "Seam position", "", O(&["nearest", "aligned", "back", "random"]), "Where each wall loop starts and ends.";
    seam_gap: f64 = 10.0, Expert, "Seam gap", "%", R(0.0, 50.0), "Shortens loops by this share of the nozzle size to hide the seam.";
    seam_slope: bool = false, Expert, "Scarf seam", "", Any, "Ramps the loop start and end over each other for a less visible seam.";
    seam_slope_min_length: f64 = 15.0, Expert, "Scarf length", "mm", R(1.0, 50.0), "Length of the scarf ramp.";
    ["Quality" / "Precision"]
    resolution: f64 = 0.012, Expert, "Resolution", "mm", R(0.001, 0.5), "Toolpaths are simplified to this tolerance.";
    slice_closing_radius: f64 = 0.049, Expert, "Gap closing radius", "mm", R(0.0, 1.0), "Closes cracks up to twice this width while slicing.";
    xy_contour_compensation: f64 = 0.0, Advanced, "XY contour compensation", "mm", R(-2.0, 2.0), "Grows or shrinks outer contours.";
    xy_hole_compensation: f64 = 0.0, Advanced, "XY hole compensation", "mm", R(-2.0, 2.0), "Positive values enlarge holes.";
    elefant_foot_compensation: f64 = 0.1, Advanced, "Elephant foot compensation", "mm", R(0.0, 2.0), "Shrinks the first layer to offset squish.";
    detect_thin_wall: bool = true, Advanced, "Print thin walls", "", Any, "Fills walls narrower than two lines with a variable-width centre line.";
    ["Quality" / "Ironing"]
    ironing_type: String = "no ironing", Advanced, "Ironing", "", O(&["no ironing", "top", "topmost", "solid"]), "Smooths top surfaces with a second low-flow pass. Follows curved shells too.";
    ironing_flow: f64 = 10.0, Expert, "Ironing flow", "%", R(0.0, 100.0), "Share of normal flow used while ironing.";
    ironing_spacing: f64 = 0.15, Expert, "Ironing spacing", "mm", R(0.05, 1.0), "Distance between ironing lines.";
    ironing_speed: f64 = 30.0, Expert, "Ironing speed", "mm/s", R(1.0, 500.0), "";
    ["Quality" / "Flow"]
    print_flow_ratio: f64 = 1.0, Expert, "Object flow ratio", "", R(0.01, 2.0), "";
    top_solid_infill_flow_ratio: f64 = 1.0, Expert, "Top surface flow ratio", "", R(0.01, 2.0), "";
    bottom_solid_infill_flow_ratio: f64 = 1.0, Expert, "Bottom surface flow ratio", "", R(0.01, 2.0), "";
    bridge_density: f64 = 100.0, Expert, "Bridge density", "%", R(10.0, 100.0), "Below 100 % leaves gaps between bridge lines, so they cannot push each other down.";
    thick_bridges: bool = true, Expert, "Thick bridges", "", Any, "Round strands as wide as the nozzle. They span further but look rougher.";
    bridge_flow: f64 = 1.0, Expert, "Bridge flow ratio", "", R(0.01, 2.0), "";
    ["Strength" / "Walls"]
    wall_loops: i64 = 3, Simple, "Walls", "", R(0.0, 1000.0), "More walls add more strength per gram than more infill for most parts.";
    wall_sequence: String = "inner wall/outer wall", Advanced, "Wall order", "", O(&["inner wall/outer wall", "outer wall/inner wall", "inner-outer-inner wall"]), "Inner first supports overhangs. Outer first improves dimensional accuracy.";
    brick_layers: bool = false, Advanced, "Brick layers", "", Any, "Offsets alternate inner walls by half a layer so walls interlock like masonry. Experimental: published tests range from a 14% gain to a loss.";
    alternate_extra_wall: bool = false, Advanced, "Alternate extra wall", "", Any, "Adds one wall on every other layer to wedge infill between walls.";
    only_one_wall_top: bool = false, Advanced, "One wall on top surfaces", "", Any, "";
    ["Strength" / "Shells"]
    top_shell_layers: i64 = 5, Simple, "Top layers", "", R(0.0, 1000.0), "";
    top_shell_thickness: f64 = 0.8, Advanced, "Minimum top thickness", "mm", R(0.0, 50.0), "Adds top layers until this thickness is reached.";
    bottom_shell_layers: i64 = 3, Simple, "Bottom layers", "", R(0.0, 1000.0), "";
    bottom_shell_thickness: f64 = 0.6, Advanced, "Minimum bottom thickness", "mm", R(0.0, 50.0), "";
    top_surface_pattern: String = "monotonicline", Advanced, "Top pattern", "", O(SOLIDS), "";
    bottom_surface_pattern: String = "monotonic", Advanced, "Bottom pattern", "", O(SOLIDS), "";
    internal_solid_infill_pattern: String = "monotonic", Expert, "Internal solid pattern", "", O(SOLIDS), "";
    ["Strength" / "Infill"]
    sparse_infill_density: f64 = 15.0, Simple, "Infill density", "%", R(0.0, 100.0), "";
    sparse_infill_pattern: String = "gyroid", Simple, "Infill pattern", "", O(INFILLS), "See the infill study in the documentation for predicted stiffness per gram on flat and curved layers.";
    infill_wall_overlap: f64 = 15.0, Advanced, "Infill/wall overlap", "%", R(0.0, 100.0), "";
    infill_direction: f64 = 45.0, Advanced, "Infill direction", "°", R(0.0, 360.0), "";
    minimum_sparse_infill_area: f64 = 15.0, Expert, "Solid infill threshold", "mm²", R(0.0, 1000.0), "Smaller sparse areas become solid.";
    infill_combination: bool = false, Expert, "Combine infill", "", Any, "Prints sparse infill every second layer at double thickness. Planar mode only.";
    infill_anchor: f64 = 2.0, Expert, "Infill anchor length", "mm", R(0.0, 50.0), "Joins infill line ends along the wall for a stronger bond.";
    ["Speed" / "First layer"]
    initial_layer_speed: f64 = 50.0, Advanced, "First layer walls", "mm/s", R(1.0, 1000.0), "";
    initial_layer_infill_speed: f64 = 80.0, Advanced, "First layer infill", "mm/s", R(1.0, 1000.0), "";
    ["Speed" / "Speeds"]
    speed_factor: f64 = 100.0, Simple, "Print speed", "%", R(10.0, 200.0), "Scales all printing speeds. Volumetric and machine limits still apply.";
    outer_wall_speed: f64 = 150.0, Advanced, "Outer wall", "mm/s", R(1.0, 1000.0), "";
    inner_wall_speed: f64 = 250.0, Advanced, "Inner wall", "mm/s", R(1.0, 1000.0), "";
    small_perimeter_speed: f64 = 75.0, Expert, "Small perimeters", "mm/s", R(1.0, 1000.0), "";
    small_perimeter_threshold: f64 = 6.0, Expert, "Small perimeter radius", "mm", R(0.0, 100.0), "";
    sparse_infill_speed: f64 = 250.0, Advanced, "Sparse infill", "mm/s", R(1.0, 1000.0), "";
    internal_solid_infill_speed: f64 = 220.0, Advanced, "Solid infill", "mm/s", R(1.0, 1000.0), "";
    top_surface_speed: f64 = 150.0, Advanced, "Top surface", "mm/s", R(1.0, 1000.0), "";
    gap_infill_speed: f64 = 150.0, Expert, "Gap infill", "mm/s", R(1.0, 1000.0), "";
    bridge_speed: f64 = 40.0, Advanced, "Bridges", "mm/s", R(1.0, 1000.0), "";
    support_speed: f64 = 120.0, Advanced, "Support", "mm/s", R(1.0, 1000.0), "";
    support_interface_speed: f64 = 80.0, Expert, "Support interface", "mm/s", R(1.0, 1000.0), "";
    travel_speed: f64 = 300.0, Advanced, "Travel", "mm/s", R(1.0, 1500.0), "";
    np_speed: f64 = 50.0, Advanced, "Curved layers", "mm/s", R(1.0, 1000.0), "Upper limit on sloped moves. The Z axis limit is enforced separately.";
    ["Speed" / "Overhangs"]
    enable_overhang_speed: bool = true, Advanced, "Slow down for overhangs", "", Any, "";
    overhang_2_4_speed: f64 = 50.0, Expert, "Overhang 25-50%", "mm/s", R(0.0, 1000.0), "0 = no slowdown.";
    overhang_3_4_speed: f64 = 30.0, Expert, "Overhang 50-75%", "mm/s", R(0.0, 1000.0), "0 = no slowdown.";
    overhang_4_4_speed: f64 = 10.0, Expert, "Overhang 75-100%", "mm/s", R(0.0, 1000.0), "0 = no slowdown.";
    ["Speed" / "Acceleration"]
    default_acceleration: f64 = 5000.0, Advanced, "Default", "mm/s²", R(0.0, 50000.0), "0 = leave at firmware value.";
    initial_layer_acceleration: f64 = 500.0, Expert, "First layer", "mm/s²", R(0.0, 50000.0), "";
    outer_wall_acceleration: f64 = 3000.0, Expert, "Outer wall", "mm/s²", R(0.0, 50000.0), "";
    inner_wall_acceleration: f64 = 5000.0, Expert, "Inner wall", "mm/s²", R(0.0, 50000.0), "";
    top_surface_acceleration: f64 = 2000.0, Expert, "Top surface", "mm/s²", R(0.0, 50000.0), "";
    sparse_infill_acceleration: f64 = 0.0, Expert, "Sparse infill", "mm/s²", R(0.0, 50000.0), "0 = default.";
    travel_acceleration: f64 = 0.0, Expert, "Travel", "mm/s²", R(0.0, 50000.0), "0 = default.";
    default_jerk: f64 = 0.0, Expert, "Jerk", "mm/s", R(0.0, 100.0), "0 = leave at firmware value.";
    ["Support" / "Support"]
    enable_support: bool = false, Simple, "Supports", "", Any, "";
    support_type: String = "tree(auto)", Advanced, "Type", "", O(&["normal(auto)", "tree(auto)"]), "";
    support_threshold_angle: f64 = 30.0, Advanced, "Threshold angle", "°", R(0.0, 90.0), "Surfaces flatter than this above the layer plane get support. Curved layers move the plane, so they often need less.";
    support_on_build_plate_only: bool = false, Advanced, "On build plate only", "", Any, "";
    support_top_z_distance: f64 = 0.2, Advanced, "Top Z distance", "mm", R(0.0, 5.0), "";
    support_bottom_z_distance: f64 = 0.2, Expert, "Bottom Z distance", "mm", R(0.0, 5.0), "";
    support_object_xy_distance: f64 = 0.35, Advanced, "XY distance", "mm", R(0.0, 10.0), "";
    support_expansion: f64 = 0.0, Expert, "Expansion", "mm", R(-5.0, 20.0), "";
    support_base_pattern: String = "rectilinear", Expert, "Base pattern", "", O(&["rectilinear", "rectilinear-grid", "honeycomb", "gyroid", "hollow"]), "";
    support_base_pattern_spacing: f64 = 2.5, Expert, "Base spacing", "mm", R(0.2, 20.0), "";
    support_interface_top_layers: i64 = 2, Advanced, "Interface layers", "", R(0.0, 20.0), "";
    support_interface_spacing: f64 = 0.5, Expert, "Interface spacing", "mm", R(0.0, 10.0), "";
    support_filament: i64 = 0, Advanced, "Support filament", "", R(0.0, 64.0), "0 = same as the part.";
    support_interface_filament: i64 = 0, Advanced, "Interface filament", "", R(0.0, 64.0), "0 = same as the part. A soluble or non-bonding filament releases cleanly.";
    tree_support_branch_angle: f64 = 40.0, Expert, "Branch angle", "°", R(5.0, 70.0), "";
    tree_support_branch_diameter: f64 = 2.5, Expert, "Branch diameter", "mm", R(0.8, 15.0), "";
    tree_support_wall_count: i64 = 1, Expert, "Tree walls", "", R(1.0, 5.0), "";
    raft_layers: i64 = 0, Advanced, "Raft layers", "", R(0.0, 50.0), "";
    raft_expansion: f64 = 3.0, Expert, "Raft expansion", "mm", R(0.0, 50.0), "";
    raft_contact_distance: f64 = 0.1, Expert, "Raft contact gap", "mm", R(0.0, 2.0), "";
    ["Multi-material" / "Changing filament"]
    color_change_mode: String = "auto", Simple, "Filament changes", "", O(&["auto", "manual"]), "Auto uses the printer's AMS, MMU or tool changer. Manual parks, pauses and waits for you to swap filament.";
    manual_change_scope: String = "layer", Advanced, "Manual swaps allowed", "", O(&["layer", "any"]), "Layer only swaps between layers; more than one color inside a layer is an error. Any allows swaps inside layers, which can mean hundreds of pauses.";
    manual_park_x: f64 = -1.0, Expert, "Park X", "mm", R(-50.0, 2000.0), "Negative = the bed corner with the most room next to the print.";
    manual_park_y: f64 = -1.0, Expert, "Park Y", "mm", R(-50.0, 2000.0), "";
    manual_park_lift: f64 = 20.0, Advanced, "Park lift", "mm", R(1.0, 200.0), "";
    manual_unload_length: f64 = 0.0, Advanced, "Unload length", "mm", R(0.0, 1000.0), "Filament pulled back before the pause. 0 leaves unloading to you or the printer.";
    manual_purge_length: f64 = 30.0, Advanced, "Purge after swap", "mm", R(0.0, 500.0), "Extruded into the prime tower or at the park position after you resume.";
    manual_change_gcode: String = "", Expert, "Manual change G-code", "", Any, "Replaces the printer's pause command. Supports template variables.";
    ["Multi-material" / "Several nozzles"]
    ooze_prevention: bool = false, Expert, "Cool idle nozzles", "", Any, "For printers with several nozzles. Bambu Lab printers do this in their own change G-code.";
    standby_temperature_delta: i64 = -40, Expert, "Idle nozzle temperature change", "°C", R(-150.0, 0.0), "";
    ["Multi-material" / "Prime tower"]
    enable_prime_tower: bool = true, Advanced, "Prime tower", "", Any, "";
    prime_tower_width: f64 = 35.0, Advanced, "Width", "mm", R(5.0, 200.0), "";
    prime_volume: f64 = 45.0, Advanced, "Prime volume", "mm³", R(0.0, 500.0), "Printed on the tower after each filament change.";
    wipe_tower_x: f64 = -1.0, Advanced, "Tower X", "mm", R(-1.0, 2000.0), "Negative = automatic.";
    wipe_tower_y: f64 = -1.0, Advanced, "Tower Y", "mm", R(-1.0, 2000.0), "";
    flush_multiplier: f64 = 1.0, Advanced, "Flush multiplier", "", R(0.0, 3.0), "";
    flush_into_infill: bool = false, Advanced, "Flush into infill", "", Any, "Prints infill first after a change so remaining old color stays hidden.";
    paint_depth: f64 = 1.6, Advanced, "Painted color depth", "mm", R(0.4, 20.0), "How far a painted color reaches into the part.";
    ["Others" / "Bed adhesion"]
    brim_type: String = "auto_brim", Simple, "Brim", "", O(&["auto_brim", "outer_only", "no_brim"]), "";
    brim_width: f64 = 5.0, Advanced, "Brim width", "mm", R(0.0, 100.0), "";
    brim_object_gap: f64 = 0.1, Expert, "Brim gap", "mm", R(0.0, 2.0), "";
    skirt_loops: i64 = 0, Advanced, "Skirt loops", "", R(0.0, 10.0), "";
    skirt_distance: f64 = 3.0, Expert, "Skirt distance", "mm", R(0.0, 60.0), "";
    ["Others" / "Special"]
    spiral_mode: bool = false, Advanced, "Spiral vase", "", Any, "One continuous wall with no seam. Planar mode only.";
    fuzzy_skin: String = "none", Advanced, "Fuzzy skin", "", O(&["none", "external", "all", "allwalls"]), "";
    fuzzy_skin_thickness: f64 = 0.3, Expert, "Fuzzy thickness", "mm", R(0.0, 2.0), "";
    fuzzy_skin_point_distance: f64 = 0.8, Expert, "Fuzzy point distance", "mm", R(0.1, 5.0), "";
    reduce_infill_retraction: bool = true, Expert, "Skip retraction inside the part", "", Any, "Travel moves that never leave the part do not retract. Saves time; may ooze into infill.";
    print_sequence: String = "by layer", Advanced, "Print sequence", "", O(&["by layer", "by object"]), "By object finishes one object before the next. Objects need enough distance for the toolhead; this is checked.";
    exclude_object: bool = true, Advanced, "Allow skipping objects", "", Any, "Labels objects so Klipper, Marlin and RepRapFirmware can cancel one of them during the print. Not available on Bambu Lab printers.";
    enable_arc_fitting: bool = false, Expert, "Arc fitting", "", Any, "Writes G2/G3 arcs on flat layers for smaller files. Klipper needs [gcode_arcs].";
    gcode_comments: bool = false, Expert, "Verbose G-code", "", Any, "";
});

settings!(Filament {
    ["Filament" / "Basic"]
    filament_type: String = "PLA", Simple, "Material", "", Any, "";
    filament_colour: String = "#2AA7DE", Simple, "Color", "", Any, "";
    filament_diameter: f64 = 1.75, Advanced, "Diameter", "mm", R(1.0, 3.5), "";
    filament_density: f64 = 1.24, Advanced, "Density", "g/cm³", R(0.1, 12.0), "";
    filament_cost: f64 = 20.0, Advanced, "Cost", "per kg", R(0.0, 5000.0), "";
    filament_flow_ratio: f64 = 0.98, Advanced, "Flow ratio", "", R(0.5, 1.5), "";
    filament_max_volumetric_speed: f64 = 12.0, Advanced, "Max volumetric speed", "mm³/s", R(0.1, 200.0), "";
    enable_pressure_advance: bool = false, Expert, "Set pressure advance", "", Any, "";
    pressure_advance: f64 = 0.02, Expert, "Pressure advance", "", R(0.0, 5.0), "";
    filament_shrink: f64 = 100.0, Expert, "Shrinkage", "%", R(80.0, 110.0), "Size after cooling. 99 scales XY up by about 1%.";
    filament_soluble: bool = false, Expert, "Soluble", "", Any, "";
    ["Filament" / "Temperature"]
    nozzle_temperature: i64 = 215, Simple, "Nozzle", "°C", R(0.0, 550.0), "";
    nozzle_temperature_initial_layer: i64 = 220, Advanced, "Nozzle, first layer", "°C", R(0.0, 550.0), "";
    bed_temperature: i64 = 60, Simple, "Bed", "°C", R(0.0, 200.0), "";
    bed_temperature_initial_layer: i64 = 60, Advanced, "Bed, first layer", "°C", R(0.0, 200.0), "";
    chamber_temperature: i64 = 0, Advanced, "Chamber", "°C", R(0.0, 120.0), "";
    ["Filament" / "Cooling"]
    fan_min_speed: f64 = 60.0, Advanced, "Fan minimum", "%", R(0.0, 100.0), "";
    fan_max_speed: f64 = 100.0, Advanced, "Fan maximum", "%", R(0.0, 100.0), "";
    overhang_fan_speed: f64 = 100.0, Expert, "Fan on overhangs", "%", R(0.0, 100.0), "";
    close_fan_the_first_x_layers: i64 = 1, Expert, "No fan for first layers", "", R(0.0, 100.0), "";
    fan_cooling_layer_time: f64 = 80.0, Expert, "Minimum fan above layer time", "s", R(0.0, 1000.0), "";
    slow_down_layer_time: f64 = 6.0, Advanced, "Minimum layer time", "s", R(0.0, 1000.0), "";
    slow_down_min_speed: f64 = 20.0, Expert, "Slowest cooling speed", "mm/s", R(1.0, 500.0), "";
    ["Filament" / "Retraction override"]
    filament_retraction_length: f64 = -1.0, Expert, "Retraction length", "mm", R(-1.0, 20.0), "-1 = printer value.";
    filament_retraction_speed: f64 = -1.0, Expert, "Retraction speed", "mm/s", R(-1.0, 200.0), "-1 = printer value.";
    filament_z_hop: f64 = -1.0, Expert, "Z hop", "mm", R(-1.0, 10.0), "-1 = printer value.";
    ["Filament" / "Mechanical properties"]
    mech_e_xy: f64 = 2600.0, Expert, "Stiffness in layer", "MPa", R(1.0, 100000.0), "Young's modulus along printed lines. Used only by strength analysis.";
    mech_e_z: f64 = 2200.0, Expert, "Stiffness across layers", "MPa", R(1.0, 100000.0), "";
    mech_s_xy: f64 = 48.0, Expert, "Strength in layer", "MPa", R(0.1, 2000.0), "";
    mech_s_z: f64 = 26.0, Expert, "Strength across layers", "MPa", R(0.1, 2000.0), "";
    mech_s_shear: f64 = 24.0, Expert, "Interlayer shear strength", "MPa", R(0.1, 2000.0), "";
    mech_line_strength: f64 = 83.0, Expert, "Strength between lines", "%", R(5.0, 100.0), "Strength across neighboring lines in a layer, compared with along them. Fiber-filled plastics are near 60%.";
    mech_line_stiffness: f64 = 91.0, Expert, "Stiffness between lines", "%", R(5.0, 100.0), "Stiffness across the lines in a layer, compared with along them. Fiber-filled plastics are near 43%.";
    mech_poisson: f64 = 0.35, Expert, "Poisson ratio", "", R(0.0, 0.49), "";
    ["Filament" / "G-code"]
    filament_start_gcode: String = "", Expert, "Filament start G-code", "", Any, "";
    filament_end_gcode: String = "", Expert, "Filament end G-code", "", Any, "";
});

settings!(Printer {
    ["Printer" / "Basic"]
    printer_model: String = "Generic", Advanced, "Model", "", Any, "";
    nozzle_diameter: f64 = 0.4, Simple, "Nozzle diameter", "mm", R(0.1, 3.0), "";
    bed_x: f64 = 220.0, Advanced, "Bed width", "mm", R(20.0, 5000.0), "";
    bed_y: f64 = 220.0, Advanced, "Bed depth", "mm", R(20.0, 5000.0), "";
    bed_origin_x: f64 = 0.0, Expert, "Bed minimum X", "mm", R(-3000.0, 3000.0), "Printer coordinate of the left bed edge. Delta printers use negative values.";
    bed_origin_y: f64 = 0.0, Expert, "Bed minimum Y", "mm", R(-3000.0, 3000.0), "";
    bed_round: bool = false, Expert, "Round bed", "", Any, "";
    printable_height: f64 = 250.0, Advanced, "Build height", "mm", R(20.0, 5000.0), "";
    bed_exclude_area: String = "", Expert, "Excluded bed area", "", Any, "Polygon as 0x0,18x0,18x28,0x28.";
    gcode_flavor: String = "marlin", Advanced, "Firmware", "", O(&["marlin", "marlin2", "klipper", "bambu", "reprapfirmware", "repetier", "smoothie", "ultimaker", "makerware", "sailfish"]), "";
    curr_bed_type: String = "Textured PEI Plate", Simple, "Build plate", "", O(&["Textured PEI Plate", "High Temp Plate", "Cool Plate", "Engineering Plate", "Supertack Plate"]), "Selects the bed temperature from filaments that define one per plate.";
    use_relative_e_distances: bool = true, Expert, "Relative extrusion", "", Any, "";
    single_extruder_multi_material: bool = true, Expert, "One nozzle for all filaments", "", Any, "Turn off for tool changers and multi-nozzle machines.";
    filament_slots: i64 = 1, Advanced, "Automatic filament slots", "", R(1.0, 64.0), "Slots an AMS, MMU or tool changer can load by itself.";
    min_layer_height: f64 = 0.08, Expert, "Minimum layer height", "mm", R(0.01, 2.0), "";
    max_layer_height: f64 = 0.28, Expert, "Maximum layer height", "mm", R(0.05, 3.0), "";
    z_offset: f64 = 0.0, Expert, "Z offset", "mm", R(-5.0, 5.0), "";
    ["Printer" / "Toolhead clearance"]
    np_nozzle_height: f64 = 4.0, Advanced, "Nozzle protrusion", "mm", R(0.5, 200.0), "Distance from nozzle tip to the lowest heater, sock or fan duct. MEASURE THIS on your printer: it decides how steep curved layers may be.";
    np_nozzle_radius: f64 = 3.5, Expert, "Nozzle body radius", "mm", R(0.5, 50.0), "";
    np_cone_angle: f64 = 50.0, Expert, "Nozzle cone angle", "°", R(5.0, 89.0), "Slope of the nozzle cone above horizontal.";
    np_tip_radius: f64 = 0.5, Expert, "Nozzle tip flat radius", "mm", R(0.05, 5.0), "";
    np_head_radius: f64 = 45.0, Expert, "Toolhead radius", "mm", R(1.0, 300.0), "";
    np_gantry_height: f64 = 25.0, Expert, "Gantry height", "mm", R(1.0, 1000.0), "Tip to gantry rods or other wide parts.";
    ["Printer" / "Motion limits"]
    machine_max_speed_x: f64 = 300.0, Expert, "Max speed X", "mm/s", R(1.0, 3000.0), "";
    machine_max_speed_y: f64 = 300.0, Expert, "Max speed Y", "mm/s", R(1.0, 3000.0), "";
    machine_max_speed_z: f64 = 12.0, Advanced, "Max speed Z", "mm/s", R(0.1, 1000.0), "Limits speed on slopes in curved layers.";
    machine_max_speed_e: f64 = 50.0, Expert, "Max speed E", "mm/s", R(1.0, 1000.0), "";
    machine_max_acceleration_x: f64 = 5000.0, Expert, "Max accel X", "mm/s²", R(1.0, 100000.0), "";
    machine_max_acceleration_y: f64 = 5000.0, Expert, "Max accel Y", "mm/s²", R(1.0, 100000.0), "";
    machine_max_acceleration_z: f64 = 300.0, Advanced, "Max accel Z", "mm/s²", R(1.0, 100000.0), "";
    machine_max_acceleration_extruding: f64 = 5000.0, Expert, "Max accel printing", "mm/s²", R(1.0, 100000.0), "";
    machine_max_acceleration_travel: f64 = 5000.0, Expert, "Max accel travel", "mm/s²", R(1.0, 100000.0), "";
    machine_max_jerk_x: f64 = 9.0, Expert, "Max jerk X/Y", "mm/s", R(0.0, 100.0), "";
    machine_max_jerk_z: f64 = 1.0, Expert, "Max jerk Z", "mm/s", R(0.0, 100.0), "";
    ["Printer" / "Retraction"]
    retraction_length: f64 = 0.8, Advanced, "Length", "mm", R(0.0, 20.0), "";
    retraction_speed: f64 = 35.0, Advanced, "Speed", "mm/s", R(1.0, 200.0), "";
    deretraction_speed: f64 = 30.0, Expert, "Return speed", "mm/s", R(0.0, 200.0), "0 = same as retraction.";
    retraction_minimum_travel: f64 = 1.5, Expert, "Minimum travel", "mm", R(0.0, 50.0), "";
    z_hop: f64 = 0.4, Advanced, "Z hop", "mm", R(0.0, 10.0), "Travels over curved layers always clear the printed surface, whatever this is set to.";
    wipe: bool = true, Expert, "Wipe while retracting", "", Any, "";
    wipe_distance: f64 = 2.0, Expert, "Wipe distance", "mm", R(0.0, 20.0), "";
    ["Printer" / "Custom G-code"]
    machine_start_gcode: String = "", Expert, "Start", "", Any, "";
    machine_end_gcode: String = "", Expert, "End", "", Any, "";
    before_layer_change_gcode: String = "", Expert, "Before layer change", "", Any, "";
    layer_change_gcode: String = "", Expert, "After layer change", "", Any, "";
    change_filament_gcode: String = "", Expert, "Automatic filament change", "", Any, "";
    machine_pause_gcode: String = "M0", Advanced, "Pause", "", Any, "Sent when a manual filament change or pause is due.";
});

impl Printer {
    pub fn tool(&self) -> crate::field::ToolShape {
        crate::field::ToolShape {
            tip_radius: self.np_tip_radius,
            cone_angle: self.np_cone_angle,
            nozzle_radius: self.np_nozzle_radius,
            nozzle_height: self.np_nozzle_height,
            head_radius: self.np_head_radius,
            gantry_height: self.np_gantry_height,
        }
    }
    pub fn is_bambu(&self) -> bool {
        self.gcode_flavor == "bambu"
    }
}

impl Process {
    pub fn field(&self) -> crate::Result<crate::field::FieldSpec> {
        let mode = serde_json::from_value(json!(self.np_mode))?;
        let poly = self
            .np_poly
            .split(',')
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.trim().parse::<f64>().ok().filter(|x| x.is_finite()).ok_or_else(|| crate::Error::Config(format!("Freeform coefficient '{}' is not a number.", s.trim()))))
            .collect::<crate::Result<Vec<_>>>()?;
        Ok(crate::field::FieldSpec {
            mode,
            angle: self.np_angle,
            azimuth: self.np_azimuth,
            wave_amplitude: self.np_wave_amplitude,
            wave_length: self.np_wave_length,
            poly,
            max_angle: self.np_max_angle,
        })
    }
    pub fn set_field(&mut self, f: &crate::field::FieldSpec) {
        self.np_mode = json!(f.mode).as_str().unwrap_or("planar").into();
        self.np_angle = f.angle;
        self.np_azimuth = f.azimuth;
        self.np_wave_amplitude = f.wave_amplitude;
        self.np_wave_length = f.wave_length;
        self.np_max_angle = f.max_angle;
        self.np_poly = f.poly.iter().map(|x| format!("{x:.4}")).collect::<Vec<_>>().join(",");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parsing_clamping_and_unknown_keys() {
        let mut p = Process::default();
        assert!(p.set("sparse_infill_density", &json!("20%")) && p.sparse_infill_density == 20.0);
        assert!(p.set("wall_loops", &json!(["4"])) && p.wall_loops == 4);
        assert!(p.set("np_max_angle", &json!(900)) && p.np_max_angle == 60.0);
        assert!(!p.set("np_mode", &json!("nonsense")) && p.np_mode == "planar");
        assert!(!p.set("does_not_exist", &json!(1)));
        let mut q = Process::default();
        assert!(q.apply(&p.to_map()).is_empty() && q == p);
        assert!(Process::defs().iter().all(|d| d.options.is_empty() || d.options.contains(&d.default.as_str().unwrap())));
    }
}
