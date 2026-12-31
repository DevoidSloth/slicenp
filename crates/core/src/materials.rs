//! Built-in filament library.
//!
//! Temperatures are mid-range starting points. Mechanical values are typical
//! printed-coupon figures (MPa) rounded from public datasheets and test
//! reports; brands differ by 20% or more, so users can override every value.

use crate::settings::Filament;

pub struct Material {
    pub name: &'static str,
    pub kind: &'static str,
    /// nozzle, bed, chamber (C)
    pub temp: [i64; 3],
    /// minimum and maximum part cooling (%)
    pub fan: [f64; 2],
    /// max volumetric speed for a 0.4 mm standard hotend (mm3/s)
    pub mvs: f64,
    pub density: f64,
    pub cost: f64,
    /// E in layer, E across layers, strength in layer, across layers, interlayer shear
    pub mech: [f64; 5],
    /// Glass transition or service limit used for warnings (C)
    pub softening: i64,
    pub note: &'static str,
}

macro_rules! mats {
    ($($n:literal $k:literal [$($t:expr),*] [$($f:expr),*] $m:literal $d:literal $c:literal [$($e:expr),*] $s:literal $note:literal;)*) => {
        pub const MATERIALS: &[Material] = &[$(Material { name: $n, kind: $k, temp: [$($t),*], fan: [$($f as f64),*], mvs: $m, density: $d, cost: $c, mech: [$($e as f64),*], softening: $s, note: $note }),*];
    };
}
mats! {
    "PLA" "PLA" [215,60,0] [80,100] 14.0 1.24 20.0 [2700,2200,50,27.5,26] 58 "";
    "PLA+" "PLA" [220,60,0] [70,100] 14.0 1.23 22.0 [2300,2050,46,32,27] 58 "";
    "PLA Tough" "PLA" [225,60,0] [60,100] 14.0 1.22 28.0 [2100,1900,42,32,26] 58 "";
    "PLA High Speed" "PLA" [225,60,0] [80,100] 21.0 1.24 22.0 [2600,2250,46,29,26] 57 "";
    "PLA Silk" "PLA" [225,60,0] [80,100] 9.0 1.25 25.0 [2300,1800,36,17,16] 57 "Weak layer bonds. Not for load-bearing parts.";
    "PLA Matte" "PLA" [215,60,0] [80,100] 14.0 1.31 22.0 [2600,2100,35,20,18] 57 "";
    "PLA Marble" "PLA" [215,60,0] [80,100] 10.0 1.26 25.0 [2500,2100,40,23,21] 57 "";
    "PLA Wood" "PLA" [205,55,0] [80,100] 8.0 1.18 30.0 [2300,1700,28,14,14] 55 "Use a 0.6 mm nozzle to avoid clogs.";
    "PLA Metal Fill" "PLA" [215,60,0] [80,100] 7.0 2.6 60.0 [3200,2200,28,14,14] 57 "Abrasive. Use a hardened nozzle.";
    "PLA Glow" "PLA" [215,60,0] [80,100] 9.0 1.27 28.0 [2500,2000,38,22,20] 57 "Abrasive. Use a hardened nozzle.";
    "PLA Lightweight" "PLA-AERO" [240,55,0] [80,100] 6.0 0.6 45.0 [900,700,14,8,7] 55 "Foams with temperature. Tune flow and temperature together.";
    "PLA Conductive" "PLA" [220,60,0] [80,100] 7.0 1.24 60.0 [2300,1700,30,15,15] 55 "";
    "PLA High Temp" "PLA" [225,65,0] [70,100] 12.0 1.25 30.0 [2900,2400,50,28,26] 60 "Anneal for heat resistance.";
    "PLA-CF" "PLA-CF" [225,60,0] [70,100] 12.0 1.28 35.0 [4600,2600,52,24,24] 57 "Abrasive. Use a hardened nozzle.";
    "PLA-GF" "PLA-GF" [225,60,0] [70,100] 12.0 1.33 32.0 [4000,2500,50,24,24] 57 "Abrasive. Use a hardened nozzle.";
    "PHA" "PHA" [205,45,0] [90,100] 8.0 1.25 40.0 [2000,1700,32,20,18] 50 "";
    "PETG" "PETG" [245,75,0] [30,60] 10.0 1.27 20.0 [2000,1600,45,25,25] 78 "";
    "PETG High Flow" "PETG" [245,75,0] [40,80] 19.0 1.28 22.0 [2000,1750,42,27,25] 76 "";
    "PETG-CF" "PETG-CF" [255,75,0] [20,50] 9.0 1.25 38.0 [4000,2100,52,24,24] 76 "Abrasive. Use a hardened nozzle.";
    "PETG-GF" "PETG-GF" [255,75,0] [20,50] 9.0 1.36 34.0 [3500,2100,50,24,24] 76 "Abrasive. Use a hardened nozzle.";
    "PCTG" "PCTG" [260,75,0] [20,50] 10.0 1.23 26.0 [1800,1700,44,34,28] 78 "";
    "CPE" "CPE" [260,80,0] [10,40] 9.0 1.27 45.0 [1900,1700,45,32,27] 80 "";
    "PET-CF" "PET-CF" [285,80,45] [0,30] 8.0 1.29 70.0 [5300,2700,70,34,33] 140 "Dry before use. Hardened nozzle.";
    "PET-GF" "PET-GF" [285,80,45] [0,30] 8.0 1.4 60.0 [4600,2600,65,32,31] 130 "Dry before use. Hardened nozzle.";
    "ABS" "ABS" [255,100,50] [0,30] 14.0 1.05 20.0 [2000,1780,37,20,20] 98 "Enclosure recommended.";
    "ABS-GF" "ABS-GF" [260,100,55] [0,30] 12.0 1.08 32.0 [2900,2000,38,20,19] 99 "Enclosure and hardened nozzle.";
    "ABS-CF" "ABS-CF" [260,100,55] [0,30] 12.0 1.11 38.0 [3600,2000,42,20,19] 99 "Enclosure and hardened nozzle.";
    "ASA" "ASA" [255,100,50] [5,35] 13.0 1.07 26.0 [2050,1800,38,21,21] 100 "UV stable. Enclosure recommended.";
    "ASA-CF" "ASA-CF" [265,100,55] [0,30] 11.0 1.1 40.0 [3700,2000,42,21,20] 100 "Enclosure and hardened nozzle.";
    "ASA-GF" "ASA-GF" [265,100,55] [0,30] 11.0 1.15 36.0 [3000,2000,40,21,20] 100 "Enclosure and hardened nozzle.";
    "ASA Lightweight" "ASA-AERO" [260,95,50] [0,30] 6.0 0.65 55.0 [900,750,14,8,8] 95 "Foams with temperature.";
    "HIPS" "HIPS" [240,95,45] [0,30] 11.0 1.04 22.0 [1800,1600,24,15,14] 90 "Dissolves in limonene. Support for ABS.";
    "SBS" "SBS" [230,70,0] [20,60] 9.0 1.01 30.0 [1200,1100,24,18,15] 75 "";
    "PC" "PC" [280,110,60] [0,20] 12.0 1.2 35.0 [2200,2050,62,40,36] 113 "Dry before use. Hot chamber recommended.";
    "PC-ABS" "PC-ABS" [275,105,55] [0,25] 11.0 1.13 38.0 [2100,1900,48,30,27] 108 "Enclosure recommended.";
    "PC-PBT" "PC-PBT" [275,105,55] [0,25] 10.0 1.2 50.0 [2000,1850,46,31,27] 110 "Enclosure recommended.";
    "PC-CF" "PC-CF" [290,110,65] [0,20] 9.0 1.24 60.0 [4600,2400,68,32,31] 115 "Hot chamber and hardened nozzle.";
    "PC-FR" "PC" [280,110,60] [0,20] 10.0 1.22 45.0 [2300,1600,58,20,24] 108 "Flame retardant grade.";
    "PA6" "PA" [275,95,50] [0,20] 9.0 1.14 50.0 [2300,2000,60,42,36] 70 "Very hygroscopic. Dry before use.";
    "PA12" "PA" [260,90,45] [0,20] 9.0 1.02 60.0 [1400,1300,44,35,28] 60 "Dry before use.";
    "PA6-CF" "PA6-CF" [285,95,50] [0,20] 8.0 1.17 75.0 [5500,2500,95,42,40] 180 "Dry before use. Hardened nozzle.";
    "PA6-GF" "PA6-GF" [285,95,50] [0,20] 8.0 1.22 65.0 [4200,2050,80,29,32] 175 "Dry before use. Hardened nozzle.";
    "PA12-CF" "PA12-CF" [275,95,50] [0,20] 8.0 1.07 85.0 [4500,1900,72,38,34] 150 "Dry before use. Hardened nozzle.";
    "PAHT-CF" "PAHT-CF" [290,100,55] [0,20] 8.0 1.06 95.0 [4200,2000,85,42,38] 185 "Dry before use. Hardened nozzle.";
    "PPA-CF" "PPA-CF" [300,110,60] [0,15] 7.0 1.17 120.0 [8000,3200,120,46,44] 200 "Dry before use. Hardened nozzle.";
    "PPA-GF" "PPA-GF" [300,110,60] [0,15] 7.0 1.3 100.0 [6200,3000,105,44,42] 195 "Dry before use. Hardened nozzle.";
    "PP" "PP" [235,85,0] [10,50] 7.0 0.9 45.0 [1100,1000,24,20,15] 100 "Bonds only to PP tape or a PP plate.";
    "PP-CF" "PP-CF" [245,90,0] [10,40] 7.0 0.95 60.0 [2800,1300,30,17,15] 105 "Bonds only to PP tape or a PP plate.";
    "PP-GF" "PP-GF" [245,90,0] [10,40] 7.0 1.03 55.0 [2400,1300,30,17,15] 105 "Bonds only to PP tape or a PP plate.";
    "HDPE" "PE" [225,90,45] [0,40] 6.0 0.95 40.0 [800,700,20,15,12] 80 "Severe warping. Print on HDPE sheet.";
    "PE-CF" "PE-CF" [240,90,45] [0,40] 6.0 1.0 55.0 [1900,950,24,14,12] 85 "";
    "POM" "POM" [220,110,60] [0,10] 5.0 1.41 60.0 [2300,1900,50,25,24] 100 "Releases formaldehyde when overheated. Ventilate well.";
    "PVDF" "PVDF" [255,95,50] [0,30] 5.0 1.78 250.0 [1500,1300,38,26,21] 110 "Releases toxic gas when overheated. Ventilate well.";
    "PMMA" "PMMA" [250,100,50] [0,20] 6.0 1.18 45.0 [2700,2400,52,25,25] 100 "";
    "PVB" "PVB" [215,70,0] [80,100] 8.0 1.1 40.0 [1700,1500,36,22,20] 62 "Smooths with isopropyl alcohol.";
    "TPU 95A" "TPU" [228,45,0] [60,100] 3.6 1.21 30.0 [60,50,35,26,20] 80 "Do not feed through an AMS.";
    "TPU 90A" "TPU" [228,45,0] [60,100] 2.8 1.2 35.0 [30,26,30,22,17] 75 "Direct-drive extruder. Do not feed through an AMS.";
    "TPU 85A" "TPU" [228,45,0] [60,100] 2.2 1.19 40.0 [18,15,26,18,15] 70 "Direct-drive extruder. Do not feed through an AMS.";
    "TPU 64D" "TPU" [235,50,0] [40,80] 6.0 1.22 38.0 [180,160,42,32,25] 85 "";
    "TPE" "TPE" [230,45,0] [40,80] 2.0 1.15 40.0 [15,12,14,9,8] 65 "Direct-drive extruder.";
    "PEBA" "PEBA" [235,60,0] [20,60] 3.0 1.01 90.0 [90,80,38,30,23] 90 "Dry before use.";
    "EVA" "EVA" [215,40,0] [50,100] 2.5 0.94 45.0 [20,17,12,8,7] 50 "";
    "PCL" "PCL" [130,35,0] [100,100] 3.0 1.14 60.0 [350,300,16,11,9] 45 "Very low temperature. Check firmware cold-extrusion limits.";
    "PVA" "PVA" [215,55,0] [60,100] 5.0 1.23 70.0 [2200,1500,40,15,15] 55 "Water soluble support. Dry before use.";
    "BVOH" "BVOH" [215,60,0] [60,100] 6.0 1.14 95.0 [2000,1500,35,16,15] 58 "Water soluble support. Dry before use.";
    "PPS" "PPS" [320,115,80] [0,10] 6.0 1.35 130.0 [3000,2300,65,28,28] 210 "High-temperature printer required.";
    "PPS-CF" "PPS-CF" [325,115,80] [0,10] 6.0 1.3 160.0 [8500,2980,95,27,30] 230 "High-temperature printer required. Hardened nozzle.";
    "PSU" "PSU" [370,150,100] [0,10] 5.0 1.24 200.0 [2400,2100,68,38,36] 187 "High-temperature printer required.";
    "PPSU" "PPSU" [380,160,110] [0,10] 5.0 1.29 260.0 [2300,2050,68,40,37] 220 "High-temperature printer required.";
    "PEI 1010" "PEI" [390,170,120] [0,10] 5.0 1.27 220.0 [2900,2400,90,42,42] 217 "High-temperature printer required.";
    "PEI 9085" "PEI" [370,155,110] [0,10] 5.0 1.34 230.0 [2300,1950,72,25,32] 186 "High-temperature printer required.";
    "PEEK" "PEEK" [420,150,120] [0,10] 4.5 1.3 500.0 [3600,2900,95,45,45] 143 "High-temperature printer required.";
    "PEEK-CF" "PEEK-CF" [425,150,120] [0,10] 4.5 1.39 650.0 [9000,3600,135,46,46] 143 "High-temperature printer required. Hardened nozzle.";
    "PEKK" "PEKK" [375,140,100] [0,10] 5.0 1.29 480.0 [3100,2700,90,50,48] 160 "High-temperature printer required.";
    "TPI" "TPI" [420,170,130] [0,10] 4.0 1.33 550.0 [3000,2500,92,44,44] 250 "High-temperature printer required.";
}

impl Material {
    /// Strength and stiffness across neighbouring lines of a layer, in percent of the
    /// values along them. Measured on flat coupons without walls by Jiang and Smith
    /// (2016) for PLA, ABS, PETG and their carbon-filled versions; the rest take the
    /// mean of the filled or unfilled group. See `docs/research.md`, section 2.7.
    fn between_lines(&self) -> [f64; 2] {
        let filled = ["-CF", "-GF"].iter().any(|s| self.name.contains(s) || self.kind.contains(s));
        let is = |k: &str| self.kind.starts_with(k);
        match (filled, is("PLA"), is("ABS"), is("PETG")) {
            (false, true, ..) => [76.0, 90.0],
            (false, _, true, _) => [85.0, 90.0],
            (false, _, _, true) => [90.0, 92.0],
            (true, true, ..) => [64.0, 50.0],
            (true, _, true, _) => [54.0, 42.0],
            (true, _, _, true) => [62.0, 38.0],
            (false, ..) => [83.0, 91.0],
            (true, ..) => [60.0, 43.0],
        }
    }
    pub fn filament(&self) -> Filament {
        let [t, bed, chamber] = self.temp;
        let flexible = self.mech[0] < 250.0;
        Filament {
            filament_type: self.kind.into(),
            filament_density: self.density,
            filament_cost: self.cost,
            filament_max_volumetric_speed: self.mvs,
            filament_flow_ratio: if self.name.contains("Lightweight") { 0.55 } else if flexible { 1.0 } else { 0.98 },
            filament_soluble: matches!(self.kind, "PVA" | "BVOH"),
            nozzle_temperature: t,
            nozzle_temperature_initial_layer: t + if t < 300 { 5 } else { 0 },
            bed_temperature: bed,
            bed_temperature_initial_layer: bed,
            chamber_temperature: chamber,
            fan_min_speed: self.fan[0],
            fan_max_speed: self.fan[1],
            overhang_fan_speed: (self.fan[1] * 1.3).clamp(20.0, 100.0),
            close_fan_the_first_x_layers: if self.fan[1] < 60.0 { 3 } else { 1 },
            slow_down_layer_time: if self.fan[1] < 60.0 { 10.0 } else { 6.0 },
            filament_retraction_length: if flexible { 0.4 } else { -1.0 },
            mech_e_xy: self.mech[0],
            mech_e_z: self.mech[1],
            mech_s_xy: self.mech[2],
            mech_s_z: self.mech[3],
            mech_s_shear: self.mech[4],
            mech_line_strength: self.between_lines()[0],
            mech_line_stiffness: self.between_lines()[1],
            mech_poisson: if flexible { 0.45 } else { 0.35 },
            ..Filament::default()
        }
    }
}

/// Closest library entry for a profile's type string, e.g. "PLA-CF" or "PA".
pub fn by_kind(kind: &str) -> &'static Material {
    let k = kind.to_uppercase();
    MATERIALS
        .iter()
        .find(|m| m.kind == k)
        .or_else(|| MATERIALS.iter().find(|m| k.starts_with(m.kind) || m.kind.starts_with(&k)))
        .unwrap_or(&MATERIALS[0])
}
