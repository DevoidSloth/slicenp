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

/// `c * density^n`: property of the infill relative to solid printed material.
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

/// Engineering estimates from cellular-solid scaling, not measurements.
///
/// Patterns whose lines repeat in every layer form continuous vertical walls, so
/// across layers they scale with density. In plane, triangulated walls stretch
/// (E = density / 3), hexagons bend (E ~ density^3). Patterns that alternate
/// direction only touch where lines cross, hence density^2 across layers.
/// Sheet lattices (gyroid and relatives) and plate lattices (cubic) sit between.
/// Averages over in-plane directions are used where a pattern has a preferred one.
pub const INFILL_LAWS: &[InfillLaw] = laws! {
    //                      E in layer    E across      G across      S in layer    S across      S shear
    "gyroid"                1.00, (0.35, 1.3),  (0.40, 1.3),  (0.40, 1.3),  (0.35, 1.3),  (0.40, 1.3),  (0.38, 1.3);
    "tpmsd"                 1.00, (0.38, 1.3),  (0.42, 1.3),  (0.42, 1.3),  (0.37, 1.3),  (0.42, 1.3),  (0.40, 1.3);
    "tpmsp"                 1.00, (0.28, 1.3),  (0.32, 1.3),  (0.36, 1.3),  (0.28, 1.3),  (0.32, 1.3),  (0.34, 1.3);
    "cubic"                 1.00, (0.30, 1.05), (0.30, 1.05), (0.40, 1.05), (0.28, 1.1),  (0.28, 1.1),  (0.36, 1.1);
    "quartercubic"          1.00, (0.28, 1.05), (0.28, 1.05), (0.38, 1.05), (0.26, 1.1),  (0.26, 1.1),  (0.34, 1.1);
    "adaptivecubic"         1.00, (0.20, 1.05), (0.20, 1.05), (0.26, 1.05), (0.18, 1.1),  (0.18, 1.1),  (0.24, 1.1);
    "supportcubic"          1.00, (0.10, 1.05), (0.10, 1.05), (0.13, 1.05), (0.09, 1.1),  (0.09, 1.1),  (0.12, 1.1);
    "triangles"             1.00, (0.33, 1.0),  (0.90, 1.0),  (0.50, 1.0),  (0.30, 1.0),  (0.85, 1.0),  (0.45, 1.0);
    "tri-hexagon"           1.00, (0.33, 1.0),  (0.90, 1.0),  (0.50, 1.0),  (0.28, 1.0),  (0.85, 1.0),  (0.45, 1.0);
    "grid"                  1.00, (0.22, 1.0),  (0.90, 1.0),  (0.50, 1.0),  (0.20, 1.0),  (0.85, 1.0),  (0.45, 1.0);
    "honeycomb"             1.00, (1.00, 3.0),  (0.90, 1.0),  (0.50, 1.0),  (0.50, 2.0),  (0.85, 1.0),  (0.45, 1.0);
    "3dhoneycomb"           1.00, (0.25, 1.5),  (0.50, 1.3),  (0.40, 1.3),  (0.22, 1.5),  (0.45, 1.3),  (0.35, 1.3);
    "line"                  1.00, (0.22, 1.0),  (0.80, 2.0),  (0.45, 2.0),  (0.20, 1.0),  (0.70, 2.0),  (0.45, 2.0);
    "rectilinear"           1.00, (0.22, 1.0),  (0.80, 2.0),  (0.45, 2.0),  (0.20, 1.0),  (0.70, 2.0),  (0.45, 2.0);
    "zigzag"                1.00, (0.22, 1.0),  (0.80, 2.0),  (0.45, 2.0),  (0.20, 1.0),  (0.70, 2.0),  (0.45, 2.0);
    "crosshatch"            1.00, (0.20, 1.0),  (0.60, 1.3),  (0.40, 1.3),  (0.18, 1.0),  (0.55, 1.3),  (0.35, 1.3);
    "alignedrectilinear"    1.00, (0.10, 1.0),  (0.90, 1.0),  (0.40, 1.0),  (0.08, 1.0),  (0.85, 1.0),  (0.35, 1.0);
    "concentric"            1.00, (0.15, 1.0),  (0.90, 1.0),  (0.40, 1.0),  (0.12, 1.0),  (0.85, 1.0),  (0.35, 1.0);
    "hilbertcurve"          1.00, (0.10, 1.8),  (0.85, 1.0),  (0.40, 1.0),  (0.10, 1.6),  (0.80, 1.0),  (0.35, 1.0);
    "archimedeanchords"     1.00, (0.12, 1.4),  (0.90, 1.0),  (0.40, 1.0),  (0.10, 1.4),  (0.85, 1.0),  (0.35, 1.0);
    "octagramspiral"        1.00, (0.12, 1.4),  (0.90, 1.0),  (0.40, 1.0),  (0.10, 1.4),  (0.85, 1.0),  (0.35, 1.0);
    "lightning"             1.00, (0.02, 1.0),  (0.05, 1.0),  (0.03, 1.0),  (0.02, 1.0),  (0.05, 1.0),  (0.03, 1.0);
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
/// The second term only matters above ~60% density and brings the law to 1 at 100%.
fn law((c, n): Law, d: f64) -> f64 {
    let d = d.clamp(0.0, 1.0);
    c * d.powf(n) + (1.0 - c) * d.powi(8)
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
}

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
