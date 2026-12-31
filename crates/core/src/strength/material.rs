//! Material model of a printed part and its failure criterion.
//!
//! Both solid shells and infill are transversely isotropic about the local
//! layer normal: in-layer directions are treated as equal, the direction across
//! layers differs. Voigt order is xx, yy, zz, xy, yz, zx with engineering shear.

use crate::mesh::V3;
use crate::settings::Filament;
use serde::{Deserialize, Serialize};

pub type M6 = [[f64; 6]; 6];
pub type S6 = [f64; 6];

/// `c * density^n` over deposited density: property of the infill relative to solid printed material.
pub type Law = (f64, f64);

/// Homogenised infill coefficients, relative to the solid value of the same quantity.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct InfillLaw {
    pub pattern: &'static str,
    /// Deposited volume fraction divided by the density setting.
    pub fill: f64,
    pub e_xy: Law,
    pub e_z: Law,
    /// Shear between layers, relative to the solid interlayer shear modulus.
    pub g_z: Law,
    pub s_xy: Law,
    pub s_z: Law,
    pub s_shear: Law,
}

macro_rules! laws {
    ($($p:literal $q:expr, $a:expr, $b:expr, $c:expr, $d:expr, $e:expr, $f:expr;)*) => {
        &[$(InfillLaw { pattern: $p, fill: $q, e_xy: $a, e_z: $b, g_z: $c, s_xy: $d, s_z: $e, s_shear: $f }),*]
    };
}

/// Fits to finite-element homogenisation of this slicer's own toolpaths, printed
/// flat at settings of 10 to 40%. Method, errors and limits: `docs/infill-study.md`;
/// regenerate with the `infill_study` example. Bonds and crossings are taken as
/// perfect. Published values differ by up to about two times, mostly downwards for stiffness.
///
/// In-layer values are harmonic means over all directions, because the load
/// direction relative to the lines is unknown here. The last six patterns barely
/// connect in plane: their strength is held to their stiffness, and lightning is
/// treated as non-structural.
pub const INFILL_LAWS: &[InfillLaw] = laws! {
    //                      fill  E in layer      E across        G across        S in layer      S across        S shear
    "gyroid"                0.98, (0.687, 1.43), (0.749, 1.29), (0.776, 1.32), (0.410, 1.31), (0.424, 0.97), (0.456, 1.13);
    "tpmsd"                 0.97, (0.687, 1.35), (0.773, 1.21), (0.797, 1.40), (0.418, 1.21), (0.546, 1.07), (0.535, 1.31);
    "tpmsp"                 0.98, (0.776, 1.57), (0.851, 1.60), (0.776, 1.18), (0.430, 1.33), (0.324, 1.01), (0.546, 1.17);
    "cubic"                 1.00, (0.520, 1.12), (0.507, 1.12), (0.635, 1.05), (0.375, 0.98), (0.355, 0.81), (0.482, 1.01);
    "quartercubic"          1.00, (0.527, 1.11), (0.508, 1.12), (0.636, 0.98), (0.390, 0.91), (0.341, 0.78), (0.466, 0.88);
    "adaptivecubic"         0.86, (0.498, 1.14), (0.562, 1.19), (0.665, 1.10), (0.365, 1.03), (0.407, 0.91), (0.442, 1.02);
    "supportcubic"          0.40, (0.636, 1.19), (0.501, 1.23), (0.666, 1.18), (0.444, 1.09), (0.378, 0.97), (0.389, 1.00);
    "triangles"             1.02, (0.457, 1.09), (0.832, 0.93), (0.585, 1.06), (0.344, 0.97), (0.833, 0.93), (0.383, 0.89);
    "tri-hexagon"           0.98, (0.473, 1.11), (0.842, 0.95), (0.597, 1.07), (0.362, 1.01), (0.842, 0.95), (0.398, 0.94);
    "grid"                  1.01, (0.510, 1.72), (0.867, 0.96), (0.617, 1.08), (0.270, 0.89), (0.867, 0.96), (0.365, 0.81);
    "honeycomb"             1.07, (0.624, 1.76), (0.970, 0.98), (0.671, 1.14), (0.295, 1.22), (0.970, 0.98), (0.421, 1.05);
    "3dhoneycomb"           1.05, (0.707, 1.42), (1.111, 1.94), (1.165, 1.90), (0.448, 1.30), (0.347, 1.22), (0.506, 1.52);
    "line"                  1.00, (1.964, 2.39), (1.530, 1.96), (2.058, 3.15), (0.480, 1.28), (0.853, 1.88), (0.580, 1.88);
    "rectilinear"           1.00, (1.680, 2.16), (1.477, 1.96), (2.038, 3.14), (0.465, 1.27), (0.853, 1.92), (0.825, 2.07);
    "zigzag"                1.00, (1.680, 2.16), (1.477, 1.96), (2.038, 3.14), (0.465, 1.27), (0.853, 1.92), (0.825, 2.07);
    "crosshatch"            1.06, (0.556, 1.43), (1.360, 1.67), (0.630, 1.64), (0.318, 1.27), (0.465, 1.26), (0.240, 1.11);
    "alignedrectilinear"    1.00, (0.069, 1.36), (0.913, 0.96), (0.115, 1.47), (0.069, 1.36), (0.913, 0.96), (0.115, 1.47);
    "concentric"            1.01, (0.116, 1.44), (0.912, 0.93), (0.364, 0.93), (0.116, 1.44), (0.912, 0.93), (0.384, 0.95);
    "hilbertcurve"          0.98, (0.092, 1.27), (0.972, 1.00), (0.191, 0.83), (0.092, 1.27), (0.972, 1.00), (0.210, 0.85);
    "archimedeanchords"     1.00, (0.166, 1.26), (1.000, 1.00), (0.435, 1.00), (0.166, 1.26), (1.000, 1.00), (0.482, 1.04);
    "octagramspiral"        1.02, (0.202, 1.58), (1.000, 1.00), (0.449, 1.13), (0.202, 1.58), (1.000, 1.00), (0.447, 1.10);
    "lightning"             1.00, (0.0, 1.0), (0.0, 1.0), (0.0, 1.0), (0.0, 1.0), (0.0, 1.0), (0.0, 1.0);
};

impl InfillLaw {
    /// Printed volume fraction for a density setting (both 0 to 1).
    pub fn deposited(&self, setting: f64) -> f64 {
        if setting >= 0.99 { 1.0 } else { (setting * self.fill).clamp(0.0, 1.0) }
    }
}
pub fn infill_law(pattern: &str) -> &'static InfillLaw {
    INFILL_LAWS.iter().find(|l| l.pattern == pattern).unwrap_or(&INFILL_LAWS[0])
}
/// Capped at the density itself, the limit for perfectly aligned material. The
/// second term only matters above ~60% density and brings the law to 1 at 100%.
fn law((c, n): Law, d: f64) -> f64 {
    let d = d.clamp(0.0, 1.0);
    (c * d.powf(n) + (1.0 - c) * d.powi(8)).clamp(0.0, d)
}

/// Transversely isotropic elasticity plus strengths of one phase (shell or infill).
#[derive(Clone, Copy, Debug)]
pub struct Phase {
    pub e_xy: f64,
    pub e_z: f64,
    /// Interlayer shear modulus.
    pub g_z: f64,
    pub nu: f64,
    pub s_xy: f64,
    pub s_z: f64,
    pub s_shear: f64,
    /// Yield across layers and in interlayer shear with the bond intact. Equal to
    /// `s_xy` and `s_xy / sqrt(3)` for solid material, where yielding has no direction.
    pub y_z: f64,
    pub y_shear: f64,
    /// Strength and stiffness across neighbouring lines relative to along them.
    /// 1 where direction in the layer is not modelled.
    pub line_s: f64,
    pub line_e: f64,
}

/// Line directions are kept in steps of 7.5 degrees; between them strength changes by under 1%.
pub const BINS: usize = 24;
pub fn bin(deg: f64) -> u8 {
    (deg.rem_euclid(180.0) / 180.0 * BINS as f64).round() as u8 % BINS as u8
}
pub fn bin_angle(b: u8) -> f64 {
    b as f64 * 180.0 / BINS as f64
}

/// Shares of the solid material at one place that run in each direction.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Plies {
    n: u8,
    dir: [u8; 8],
    share: [f32; 8],
}
impl Plies {
    /// Adds `w` in direction `b`. Beyond eight directions the nearest one takes it.
    pub fn add(&mut self, b: u8, w: f64) {
        if w <= 0.0 {
            return;
        }
        let n = self.n as usize;
        let gap = |a: u8| { let d = (a as i32 - b as i32).abs(); d.min(BINS as i32 - d) };
        let k = match (0..n).find(|&i| self.dir[i] == b) {
            Some(i) => i,
            None if n < 8 => {
                (self.dir[n], self.n) = (b, n as u8 + 1);
                n
            }
            None => (0..n).min_by_key(|&i| gap(self.dir[i])).unwrap(),
        };
        self.share[k] += w as f32;
    }
    pub fn iter(&self) -> impl Iterator<Item = (u8, f64)> + '_ {
        (0..self.n as usize).map(|i| (self.dir[i], self.share[i] as f64))
    }
    pub fn even() -> Plies {
        let mut p = Plies::default();
        (0..4).for_each(|k| p.add(k * (BINS / 4) as u8, 0.25));
        p
    }
}

/// Unit vectors along and across a line that runs at `b` on a layer with normal `n`.
/// A layer that stands upright has no plate direction, so one is chosen on it.
pub fn axes(b: u8, n: V3) -> (V3, V3) {
    let (s, c) = bin_angle(b).to_radians().sin_cos();
    let along = if n[2].abs() > 0.05 {
        [c, s, -(c * n[0] + s * n[1]) / n[2]]
    } else {
        let u = crate::mesh::normalize(crate::mesh::cross([0.0, 0.0, 1.0], n));
        [u[0] * c, u[1] * c, s]
    };
    let along = crate::mesh::normalize(along);
    (along, crate::mesh::cross(n, along))
}
/// Fitted to the 45 degree coupons of the same source: shear between lines holds
/// this much more than the von Mises share of the tensile bond. Range 1.02 to 1.23.
const LINE_SHEAR: f64 = 1.12;

impl Phase {
    /// The interlayer shear modulus has no setting of its own; Huber's
    /// estimate `sqrt(Exy * Ez) / 2(1 + nu)` is used.
    pub fn solid(f: &Filament) -> Phase {
        Phase {
            e_xy: f.mech_e_xy,
            e_z: f.mech_e_z,
            g_z: (f.mech_e_xy * f.mech_e_z).sqrt() / (2.0 * (1.0 + f.mech_poisson)),
            nu: f.mech_poisson,
            s_xy: f.mech_s_xy,
            s_z: f.mech_s_z,
            s_shear: f.mech_s_shear,
            y_z: f.mech_s_xy,
            y_shear: f.mech_s_xy / 3f64.sqrt(),
            line_s: f.mech_line_strength / 100.0,
            line_e: f.mech_line_stiffness / 100.0,
        }
    }
    pub fn infill(f: &Filament, pattern: &str, density: f64) -> Phase {
        let (s, l) = (Phase::solid(f), infill_law(pattern));
        let density = l.deposited(density);
        Phase {
            e_xy: s.e_xy * law(l.e_xy, density),
            e_z: s.e_z * law(l.e_z, density),
            g_z: s.g_z * law(l.g_z, density),
            nu: s.nu,
            s_xy: s.s_xy * law(l.s_xy, density),
            s_z: s.s_z * law(l.s_z, density),
            s_shear: s.s_shear * law(l.s_shear, density),
            y_z: s.y_z * law(l.s_z, density),
            y_shear: s.y_shear * law(l.s_shear, density),
            line_s: 1.0,
            line_e: 1.0,
        }
    }

    /// Stiffness with layer normal `n`, in world axes.
    pub fn stiffness(&self, n: V3) -> M6 {
        // Compliance block for normal stresses, then its closed-form inverse.
        let (a, d) = (1.0 / self.e_xy, 1.0 / self.e_z);
        let b = -self.nu * a;
        let c = -self.nu / (self.e_xy * self.e_z).sqrt();
        let det = d * (a + b) - 2.0 * c * c;
        let c33 = (a + b) / det;
        let c13 = -c / det;
        let sum = d / det; // C11 + C12
        let gt = 0.5 / (a - b); // in-plane shear modulus = (C11 - C12) / 2
        let c12 = 0.5 * sum - gt;
        // Invariant form: isotropic part plus terms in the normal.
        let (lam, gl) = (c12, self.g_z);
        let al = c13 - lam;
        let be = c33 - lam - 2.0 * al - 4.0 * gl + 2.0 * gt;
        let k = |i: usize, j: usize| if i == j { 1.0 } else { 0.0 };
        const P: [(usize, usize); 6] = [(0, 0), (1, 1), (2, 2), (0, 1), (1, 2), (2, 0)];
        std::array::from_fn(|r| {
            std::array::from_fn(|s| {
                let ((i, j), (p, q)) = (P[r], P[s]);
                lam * k(i, j) * k(p, q)
                    + gt * (k(i, p) * k(j, q) + k(i, q) * k(j, p))
                    + al * (k(i, j) * n[p] * n[q] + n[i] * n[j] * k(p, q))
                    + be * n[i] * n[j] * n[p] * n[q]
                    + (gl - gt) * (n[i] * n[p] * k(j, q) + n[i] * n[q] * k(j, p) + n[j] * n[p] * k(i, q) + n[j] * n[q] * k(i, p))
            })
        })
    }

    /// Stiffness of material whose lines run in the directions of `plies`: the mean of
    /// the single directions, since stacked layers stretch together.
    pub fn laid(&self, plies: &Plies, n: V3) -> M6 {
        if self.line_e > 0.999 {
            return self.stiffness(n);
        }
        let mut out = [[0.0; 6]; 6];
        for (b, w) in plies.iter() {
            let c = self.ply(b, n);
            (0..36).for_each(|i| out[i / 6][i % 6] += w * c[i / 6][i % 6]);
        }
        out
    }
    /// Orthotropic stiffness of parallel lines, in world axes.
    fn ply(&self, b: u8, n: V3) -> M6 {
        let e = [self.e_xy, self.e_xy * self.line_e, self.e_z];
        let s: [[f64; 3]; 3] = std::array::from_fn(|i| std::array::from_fn(|j| if i == j { 1.0 / e[i] } else { -self.nu / (e[i] * e[j]).sqrt() }));
        let co = |i: usize, j: usize| {
            let (a, b, c, d) = ((i + 1) % 3, (i + 2) % 3, (j + 1) % 3, (j + 2) % 3);
            s[a][c] * s[b][d] - s[a][d] * s[b][c]
        };
        let det: f64 = (0..3).map(|j| s[0][j] * co(0, j)).sum();
        let mut local = [[0.0; 6]; 6];
        (0..9).for_each(|k| local[k / 3][k % 3] = co(k % 3, k / 3) / det);
        local[3][3] = (e[0] * e[1]).sqrt() / (2.0 * (1.0 + self.nu));
        (local[4][4], local[5][5]) = (self.g_z, self.g_z);
        let (d, t) = axes(b, n);
        let r = [d, t, n];
        const P: [(usize, usize); 6] = [(0, 0), (1, 1), (2, 2), (0, 1), (1, 2), (2, 0)];
        // Stress transformation from line axes to the world.
        let m: M6 = std::array::from_fn(|k| {
            std::array::from_fn(|l| {
                let ((i, j), (p, q)) = (P[k], P[l]);
                if l < 3 { r[p][i] * r[p][j] } else { r[p][i] * r[q][j] + r[q][i] * r[p][j] }
            })
        });
        let half: M6 = std::array::from_fn(|i| std::array::from_fn(|j| (0..6).map(|k| m[i][k] * local[k][j]).sum()));
        std::array::from_fn(|i| std::array::from_fn(|j| (0..6).map(|k| half[i][k] * m[j][k]).sum()))
    }

    /// Share of its load limit at which the bond beside lines with direction `b` stands.
    /// The same criterion as between layers, on the plane between two lines.
    pub fn between(&self, s: &S6, b: u8, n: V3) -> f64 {
        let (sn, tau) = traction(s, axes(b, n).1);
        let hold = self.line_s * self.s_xy;
        (sn.max(0.0) / hold).hypot(tau * 3f64.sqrt() / (hold * LINE_SHEAR))
    }
    /// `utilization` with line directions. Layers that run different ways share the
    /// load, so their strengths are averaged. That matches crossed coupons, which
    /// break between the values for lines along and across the pull.
    pub fn laid_utilization(&self, s: &S6, n: V3, plies: &Plies) -> (f64, Mode) {
        let (sn, tau) = traction(s, n);
        let (a, b) = (sn.max(0.0) / self.s_z, tau / self.s_shear);
        let bond = a.hypot(b);
        let bulk = self.yielding(s, sn, tau);
        if self.line_s > 0.999 || bulk <= 1e-12 {
            return self.utilization(s, n);
        }
        let hold: f64 = plies.iter().map(|(b, w)| w / bulk.max(self.between(s, b, n))).sum();
        let lines = 1.0 / hold;
        if bond > lines {
            (bond, if a >= b { Mode::Tension } else { Mode::Shear })
        } else if lines > bulk * 1.02 {
            (lines, Mode::Lines)
        } else {
            (lines, Mode::InPlane)
        }
    }

    /// Fraction of the failure load, with the governing mode.
    ///
    /// Two mechanisms, Hashin style, both linear in load:
    /// * delamination: `(sn+ / Z)^2 + (t / S)^2` on the layer plane. Compression
    ///   across layers closes the bond and contributes nothing.
    /// * yielding of the road material: von Mises stress over the in-layer strength.
    ///   Infill is stronger along its walls than across them, so its stresses are
    ///   first scaled per direction (Hill's criterion).
    pub fn utilization(&self, s: &S6, n: V3) -> (f64, Mode) {
        let (sn, tau) = traction(s, n);
        let (a, b) = (sn.max(0.0) / self.s_z, tau / self.s_shear);
        let bond = a.hypot(b);
        let bulk = self.yielding(s, sn, tau);
        if bulk >= bond {
            (bulk, Mode::InPlane)
        } else if a >= b {
            (bond, Mode::Tension)
        } else {
            (bond, Mode::Shear)
        }
    }
    /// The yielding part of `utilization` alone.
    pub fn bulk(&self, s: &S6, n: V3) -> f64 {
        let (sn, tau) = traction(s, n);
        self.yielding(s, sn, tau)
    }
    fn yielding(&self, s: &S6, sn: f64, tau: f64) -> f64 {
        let (kz, ks) = (self.s_xy / self.y_z, self.s_xy / self.y_shear / 3f64.sqrt());
        // With p = in-layer stress sum, von Mises^2 = [in-layer part] - sn p + sn^2 + 3 tau^2.
        let p = s[0] + s[1] + s[2] - sn;
        let flat = von_mises(s).powi(2) + sn * p - sn * sn - 3.0 * tau * tau;
        let q = sn * kz;
        (flat - q * p + q * q + 3.0 * (tau * ks).powi(2)).max(0.0).sqrt() / self.s_xy
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    #[serde(rename = "tension across layers")]
    Tension,
    #[serde(rename = "interlayer shear")]
    Shear,
    #[serde(rename = "in-plane")]
    InPlane,
    #[serde(rename = "between lines")]
    Lines,
}

/// Normal stress and shear magnitude on the plane with normal `n`.
pub fn traction(s: &S6, n: V3) -> (f64, f64) {
    let t = [
        s[0] * n[0] + s[3] * n[1] + s[5] * n[2],
        s[3] * n[0] + s[1] * n[1] + s[4] * n[2],
        s[5] * n[0] + s[4] * n[1] + s[2] * n[2],
    ];
    let sn = crate::mesh::dot(t, n);
    (sn, (crate::mesh::dot(t, t) - sn * sn).max(0.0).sqrt())
}
pub fn von_mises(s: &S6) -> f64 {
    let (a, b, c) = (s[0] - s[1], s[1] - s[2], s[2] - s[0]);
    (0.5 * (a * a + b * b + c * c) + 3.0 * (s[3] * s[3] + s[4] * s[4] + s[5] * s[5])).sqrt()
}
pub fn mul6(c: &M6, e: &S6) -> S6 {
    std::array::from_fn(|i| (0..6).map(|j| c[i][j] * e[j]).sum())
}
