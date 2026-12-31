//! Built-in printer catalog. Written for this project from public machine
//! specifications; contains no third-party profile data. Start G-code is
//! deliberately plain. Toolhead clearances are conservative estimates.

use crate::settings::Printer;

struct Row(&'static str, &'static str, [f64; 3], &'static str, [f64; 3], f64, i64, [f64; 3]);

const M: &str = "marlin2";
const K: &str = "klipper";
const B: &str = "bambu";
const R: &str = "reprapfirmware";

// vendor, model, build volume, firmware, [XY speed, XY accel, Z speed], retraction, auto slots,
// [nozzle protrusion, toolhead radius, gantry height]
#[rustfmt::skip]
const ROWS: &[Row] = &[
    Row("Bambu Lab", "X1 Carbon", [256.,256.,250.], B, [500.,20000.,20.], 0.8, 16, [4.0,57.,34.]),
    Row("Bambu Lab", "X1", [256.,256.,250.], B, [500.,20000.,20.], 0.8, 16, [4.0,57.,34.]),
    Row("Bambu Lab", "X1E", [256.,256.,250.], B, [500.,20000.,20.], 0.8, 16, [4.0,57.,34.]),
    Row("Bambu Lab", "P1S", [256.,256.,250.], B, [500.,20000.,20.], 0.8, 16, [4.0,57.,34.]),
    Row("Bambu Lab", "P1P", [256.,256.,250.], B, [500.,20000.,20.], 0.8, 16, [4.0,57.,34.]),
    Row("Bambu Lab", "P2S", [256.,256.,256.], B, [600.,20000.,20.], 0.8, 16, [4.0,57.,34.]),
    Row("Bambu Lab", "A1", [256.,256.,256.], B, [500.,10000.,30.], 0.8, 4, [4.0,73.,25.]),
    Row("Bambu Lab", "A1 mini", [180.,180.,180.], B, [500.,10000.,30.], 0.8, 4, [4.0,73.,25.]),
    Row("Bambu Lab", "H2S", [340.,320.,340.], B, [600.,20000.,20.], 0.8, 16, [4.0,65.,40.]),
    Row("Bambu Lab", "H2D", [325.,320.,325.], B, [600.,20000.,20.], 0.8, 16, [1.5,70.,40.]),
    Row("Prusa", "MK4S", [250.,210.,220.], M, [300.,4000.,12.], 0.7, 5, [5.0,45.,14.]),
    Row("Prusa", "MK4", [250.,210.,220.], M, [300.,4000.,12.], 0.7, 5, [5.0,45.,14.]),
    Row("Prusa", "MK3S+", [250.,210.,210.], M, [200.,1250.,12.], 0.8, 5, [1.5,45.,20.]),
    Row("Prusa", "MINI+", [180.,180.,180.], M, [180.,1250.,12.], 3.2, 1, [1.5,35.,20.]),
    Row("Prusa", "CORE One", [250.,220.,270.], M, [350.,5000.,12.], 0.7, 5, [5.0,45.,20.]),
    Row("Prusa", "XL", [360.,360.,360.], M, [300.,5000.,12.], 0.8, 5, [5.0,67.,20.]),
    Row("Creality", "Ender-3", [220.,220.,250.], M, [150.,500.,5.], 5.0, 1, [5.0,45.,25.]),
    Row("Creality", "Ender-3 V2", [220.,220.,250.], M, [150.,500.,5.], 5.0, 1, [5.0,45.,25.]),
    Row("Creality", "Ender-3 S1", [220.,220.,270.], M, [160.,1500.,10.], 0.8, 1, [5.0,45.,25.]),
    Row("Creality", "Ender-3 V3", [220.,220.,250.], K, [500.,12000.,20.], 0.8, 1, [4.0,45.,25.]),
    Row("Creality", "Ender-3 V3 SE", [220.,220.,250.], M, [250.,2500.,10.], 0.8, 1, [4.5,45.,25.]),
    Row("Creality", "Ender-3 V3 KE", [220.,220.,240.], K, [500.,8000.,20.], 0.8, 1, [4.5,45.,25.]),
    Row("Creality", "Ender-5 S1", [220.,220.,280.], M, [250.,2000.,10.], 0.8, 1, [5.0,45.,25.]),
    Row("Creality", "K1", [220.,220.,250.], K, [600.,20000.,20.], 0.5, 1, [4.0,55.,30.]),
    Row("Creality", "K1C", [220.,220.,250.], K, [600.,20000.,20.], 0.5, 1, [4.0,55.,30.]),
    Row("Creality", "K1 Max", [300.,300.,300.], K, [600.,20000.,20.], 0.5, 1, [4.0,55.,30.]),
    Row("Creality", "K2 Plus", [350.,350.,350.], K, [600.,20000.,20.], 0.5, 16, [4.0,60.,35.]),
    Row("Creality", "CR-10", [300.,300.,400.], M, [150.,500.,5.], 5.0, 1, [5.0,45.,25.]),
    Row("Creality", "Hi", [260.,260.,300.], K, [500.,12000.,20.], 0.8, 16, [4.0,50.,25.]),
    Row("Anycubic", "Kobra 2", [220.,220.,250.], M, [300.,2500.,10.], 0.8, 1, [4.5,45.,25.]),
    Row("Anycubic", "Kobra 3", [250.,250.,260.], K, [600.,10000.,20.], 0.8, 4, [4.0,50.,25.]),
    Row("Anycubic", "Kobra S1", [250.,250.,250.], K, [600.,20000.,20.], 0.8, 4, [4.0,55.,30.]),
    Row("Anycubic", "Mega S", [210.,210.,205.], M, [100.,500.,5.], 5.0, 1, [5.0,45.,25.]),
    Row("Anycubic", "Vyper", [245.,245.,260.], M, [180.,1000.,8.], 4.0, 1, [5.0,45.,25.]),
    Row("Elegoo", "Neptune 3 Pro", [225.,225.,280.], M, [180.,1500.,10.], 0.8, 1, [4.5,45.,25.]),
    Row("Elegoo", "Neptune 4", [225.,225.,265.], K, [500.,12000.,12.], 0.8, 1, [4.5,45.,25.]),
    Row("Elegoo", "Neptune 4 Pro", [225.,225.,265.], K, [500.,12000.,12.], 0.8, 1, [4.5,45.,25.]),
    Row("Elegoo", "Neptune 4 Max", [420.,420.,480.], K, [500.,8000.,12.], 0.8, 1, [4.5,45.,25.]),
    Row("Elegoo", "Centauri Carbon", [256.,256.,256.], K, [500.,20000.,20.], 0.8, 1, [4.0,55.,30.]),
    Row("Sovol", "SV06", [220.,220.,250.], M, [200.,2000.,10.], 0.8, 1, [5.0,45.,25.]),
    Row("Sovol", "SV07", [220.,220.,250.], K, [500.,8000.,12.], 0.8, 1, [4.5,45.,25.]),
    Row("Sovol", "SV08", [350.,350.,345.], K, [700.,20000.,20.], 0.5, 1, [4.0,55.,30.]),
    Row("Qidi", "Q1 Pro", [245.,245.,240.], K, [600.,20000.,20.], 0.8, 1, [4.0,55.,30.]),
    Row("Qidi", "Plus4", [305.,305.,280.], K, [600.,20000.,20.], 0.8, 16, [4.0,55.,30.]),
    Row("Qidi", "X-Max 3", [325.,325.,315.], K, [600.,20000.,20.], 0.8, 1, [4.0,55.,30.]),
    Row("Qidi", "X-Plus 3", [280.,280.,270.], K, [600.,20000.,20.], 0.8, 1, [4.0,55.,30.]),
    Row("Flashforge", "Adventurer 5M", [220.,220.,220.], K, [600.,20000.,20.], 0.8, 1, [4.0,55.,30.]),
    Row("Flashforge", "AD5X", [220.,220.,220.], K, [600.,20000.,20.], 0.8, 4, [4.0,55.,30.]),
    Row("Voron", "0.2", [120.,120.,120.], K, [500.,15000.,15.], 0.5, 1, [6.0,30.,25.]),
    Row("Voron", "Trident 250", [250.,250.,240.], K, [500.,15000.,15.], 0.5, 1, [5.5,45.,30.]),
    Row("Voron", "Trident 300", [300.,300.,240.], K, [500.,15000.,15.], 0.5, 1, [5.5,45.,30.]),
    Row("Voron", "2.4 250", [250.,250.,230.], K, [500.,15000.,30.], 0.5, 1, [5.5,45.,30.]),
    Row("Voron", "2.4 300", [300.,300.,280.], K, [500.,15000.,30.], 0.5, 1, [5.5,45.,30.]),
    Row("Voron", "2.4 350", [350.,350.,330.], K, [500.,15000.,30.], 0.5, 1, [5.5,45.,30.]),
    Row("RatRig", "V-Core 4 300", [300.,300.,300.], K, [600.,20000.,20.], 0.5, 1, [5.5,50.,30.]),
    Row("RatRig", "V-Core 4 400", [400.,400.,400.], K, [600.,20000.,20.], 0.5, 1, [5.5,50.,30.]),
    Row("RatRig", "V-Minion", [180.,180.,180.], K, [300.,8000.,20.], 0.5, 1, [5.5,45.,30.]),
    Row("Artillery", "Sidewinder X2", [300.,300.,400.], M, [180.,1000.,10.], 1.0, 1, [5.0,45.,25.]),
    Row("Artillery", "Sidewinder X4 Plus", [300.,300.,400.], K, [500.,10000.,12.], 0.8, 1, [4.5,45.,25.]),
    Row("FLSun", "QQ-S Pro", [255.,255.,360.], M, [300.,1500.,150.], 5.0, 1, [6.0,35.,60.]),
    Row("FLSun", "V400", [300.,300.,410.], K, [600.,20000.,300.], 0.8, 1, [6.0,35.,60.]),
    Row("FLSun", "S1", [320.,320.,430.], K, [1200.,40000.,400.], 0.8, 1, [6.0,40.,60.]),
    Row("FLSun", "T1", [260.,260.,330.], K, [1000.,30000.,400.], 0.8, 1, [6.0,40.,60.]),
    Row("UltiMaker", "S5", [330.,240.,300.], "ultimaker", [300.,3500.,25.], 6.5, 2, [5.0,45.,40.]),
    Row("UltiMaker", "2+", [223.,223.,205.], "ultimaker", [300.,3000.,40.], 6.5, 1, [5.0,45.,40.]),
    Row("LulzBot", "TAZ 6", [280.,280.,250.], M, [300.,500.,3.], 1.5, 1, [6.0,50.,30.]),
    Row("LulzBot", "Mini 2", [160.,160.,180.], M, [300.,2000.,25.], 1.0, 1, [6.0,50.,30.]),
    Row("Snapmaker", "J1", [300.,200.,200.], M, [350.,10000.,12.], 0.8, 2, [4.5,45.,30.]),
    Row("Snapmaker", "U1", [270.,270.,270.], K, [500.,20000.,20.], 0.8, 4, [4.5,50.,30.]),
    Row("Raise3D", "Pro3", [300.,300.,300.], M, [150.,1000.,20.], 1.5, 2, [5.0,50.,40.]),
    Row("BIQU", "Hurakan", [235.,235.,270.], K, [180.,4000.,12.], 0.8, 1, [5.0,45.,25.]),
    Row("Kingroon", "KP3S Pro", [200.,200.,200.], K, [250.,5000.,12.], 0.8, 1, [5.0,40.,25.]),
    Row("Tronxy", "X5SA", [330.,330.,400.], M, [150.,1000.,8.], 4.0, 1, [5.0,45.,30.]),
    Row("Two Trees", "SK1", [256.,256.,256.], K, [700.,20000.,20.], 0.8, 1, [4.0,55.,30.]),
    Row("E3D", "ToolChanger", [300.,200.,300.], R, [300.,3000.,12.], 0.8, 4, [6.0,40.,45.]),
    Row("Jubilee", "Jubilee", [300.,300.,300.], R, [300.,3000.,12.], 0.8, 4, [6.0,40.,45.]),
    Row("Generic", "Marlin 220", [220.,220.,250.], M, [200.,1500.,8.], 1.0, 1, [4.0,50.,25.]),
    Row("Generic", "Klipper 300", [300.,300.,300.], K, [400.,10000.,12.], 0.8, 1, [4.0,50.,25.]),
    Row("Generic", "RepRapFirmware 300", [300.,300.,300.], R, [300.,5000.,12.], 0.8, 1, [4.0,50.,25.]),
    Row("Generic", "Open-nozzle conversion 220", [220.,220.,220.], M, [200.,1500.,10.], 1.0, 1, [18.0,45.,40.]),
];

pub const NOZZLES: [f64; 4] = [0.2, 0.4, 0.6, 0.8];

pub fn list() -> impl Iterator<Item = (&'static str, &'static str)> {
    ROWS.iter().map(|r| (r.0, r.1))
}

/// A line of filament near the front edge, clear of reserved corners and inside round beds.
fn prime(from: [f64; 2], len: f64) -> String {
    let [x, y] = from;
    format!("G1 Z2 F600\nG1 X{x:.1} Y{y:.1} F6000\nG1 Z0.3 F600\nG1 X{:.1} E{:.1} F900\nG1 X{:.1} E{:.1} F900\nG92 E0\nG1 Z2 F600\n", x + len * 0.6, len * 0.09, x + len, len * 0.09)
}

fn start(flavor: &str, prime: &str) -> String {
    let heat = "M140 S[bed_temperature_initial_layer_single]\nM104 S150\n";
    let wait = "M190 S[bed_temperature_initial_layer_single]\nM109 S[nozzle_temperature_initial_layer]\n";
    match flavor {
        // Plain Bambu start: homes, heats, enables the stored mesh, loads the first AMS slot.
        "bambu" => format!("{heat}M190 S[bed_temperature_initial_layer_single]\nG90\nM83\nM109 S150\nG28\nG29.2 S1\n{{if filament_slots > 1 && color_change_mode == \"auto\"}}M620 S[initial_extruder]A\nM109 S[nozzle_temperature_initial_layer]\nT[initial_extruder]\nM621 S[initial_extruder]A\n{{endif}}M109 S[nozzle_temperature_initial_layer]\nM975 S1\n{prime}"),
        "klipper" => format!("{heat}G90\nM83\nG28\n{wait}{prime}"),
        "reprapfirmware" => format!("G21\nG90\nM83\n{heat}G28\n{wait}{prime}"),
        _ => format!("G21\nG90\nM83\n{heat}G28\nM420 S1\n{wait}{prime}"),
    }
}

fn end(flavor: &str, park: [f64; 2]) -> String {
    let up = format!("G90\nM83\nG1 E-2 F1800\nG1 Z{{min(max_layer_z + 10, printable_height)}} F600\nG1 X{:.1} Y{:.1} F6000\n", park[0], park[1]);
    let motors = if flavor == "bambu" { "M106 P2 S0\nM17 S\n" } else { "" };
    format!("{up}M104 S0\nM140 S0\nM106 S0\n{motors}M84\n")
}

pub fn printer(vendor: &str, model: &str, nozzle: f64) -> Option<Printer> {
    let r = ROWS.iter().find(|r| r.0 == vendor && r.1 == model)?;
    let [x, y, z] = r.2;
    let round = vendor == "FLSun";
    let toolchanger = matches!((vendor, model), ("E3D", _) | ("Jubilee", _) | ("Prusa", "XL") | ("UltiMaker", "S5") | ("Snapmaker", _) | ("Raise3D", _));
    let corner = matches!(model, "X1 Carbon" | "X1" | "X1E" | "P1S" | "P1P");
    let r2 = x / 2.0;
    let (line, len, park) = if round {
        ([-r2 * 0.35, -r2 * 0.85], r2 * 0.7, [0.0, r2 * 0.85])
    } else {
        let x0 = if corner { 25.0 } else { 5.0 };
        ([x0, 5.0], (x - x0 - 5.0).min(100.0), [5.0, y - 10.0])
    };
    Some(Printer {
        printer_model: format!("{vendor} {model}"),
        nozzle_diameter: nozzle,
        bed_x: x,
        bed_y: y,
        bed_origin_x: if round { -x / 2.0 } else { 0.0 },
        bed_origin_y: if round { -y / 2.0 } else { 0.0 },
        bed_round: round,
        printable_height: z,
        bed_exclude_area: if corner { "0x0,18x0,18x28,0x28".into() } else { String::new() },
        gcode_flavor: r.3.into(),
        single_extruder_multi_material: !toolchanger,
        filament_slots: r.6,
        min_layer_height: nozzle * 0.2,
        max_layer_height: nozzle * 0.7,
        np_nozzle_height: r.7[0],
        np_head_radius: r.7[1],
        np_gantry_height: r.7[2],
        np_tip_radius: (nozzle * 1.25).max(0.4),
        machine_max_speed_x: r.4[0],
        machine_max_speed_y: r.4[0],
        machine_max_speed_z: r.4[2],
        machine_max_acceleration_x: r.4[1],
        machine_max_acceleration_y: r.4[1],
        machine_max_acceleration_extruding: r.4[1],
        machine_max_acceleration_travel: r.4[1],
        machine_max_acceleration_z: if r.4[2] > 100.0 { r.4[1] } else { 500.0 },
        retraction_length: r.5,
        machine_start_gcode: start(r.3, &prime(line, len)),
        machine_end_gcode: end(r.3, park),
        change_filament_gcode: if r.3 == "bambu" {
            "M620 S[next_extruder]A\nG1 Z{max_layer_z + 3} F1200\nM109 S[new_filament_temp]\nT[next_extruder]\nM621 S[next_extruder]A\n".into()
        } else {
            "T[next_extruder]\n".into()
        },
        machine_pause_gcode: match r.3 {
            "bambu" => "M400 U1".into(),
            "klipper" => "PAUSE".into(),
            "reprapfirmware" => "M226".into(),
            _ if vendor == "Prusa" => "M601".into(),
            _ => "M0".into(),
        },
        ..Printer::default()
    })
}

#[cfg(test)]
mod tests {
    /// The app looks printers up by this exact name, so a missing or misspelled line would never count.
    #[test]
    fn tested_list_names_every_printer() {
        let text = include_str!("../../../TESTED_PRINTERS.md");
        let listed: Vec<&str> = text.lines().filter_map(|l| l.strip_prefix("- [ ] ").or(l.strip_prefix("- [x] "))).collect();
        for (v, m) in super::list() {
            assert_eq!(listed.iter().filter(|l| **l == format!("{v} {m}")).count(), 1, "{v} {m} in TESTED_PRINTERS.md");
        }
    }
}
