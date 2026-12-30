//! Small software renderer: toolpaths as a PNG, for the CLI and AI models.

use crate::gcode::{Cmd, Output};
use crate::plan::Role;
use std::io::Write;

pub fn png(w: usize, h: usize, rgb: &[u8]) -> Vec<u8> {
    let mut o = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |k: &[u8], d: &[u8]| {
        o.extend((d.len() as u32).to_be_bytes());
        let mut c = flate2::Crc::new();
        c.update(k);
        c.update(d);
        o.extend(k);
        o.extend(d);
        o.extend(c.sum().to_be_bytes());
    };
    let mut head = vec![];
    head.extend((w as u32).to_be_bytes());
    head.extend((h as u32).to_be_bytes());
    head.extend([8, 2, 0, 0, 0]);
    chunk(b"IHDR", &head);
    let mut z = flate2::write::ZlibEncoder::new(vec![], flate2::Compression::default());
    for r in rgb.chunks(w * 3) {
        let _ = z.write_all(&[0]);
        let _ = z.write_all(r);
    }
    chunk(b"IDAT", &z.finish().unwrap_or_default());
    chunk(b"IEND", &[]);
    o
}

pub fn color(r: Role) -> [f64; 3] {
    match r {
        Role::OuterWall => [0.95, 0.55, 0.20],
        Role::InnerWall => [0.96, 0.80, 0.35],
        Role::OverhangWall => [0.35, 0.45, 0.95],
        Role::SparseInfill => [0.70, 0.28, 0.25],
        Role::SolidInfill => [0.62, 0.40, 0.78],
        Role::TopSurface => [0.90, 0.35, 0.40],
        Role::BottomSurface => [0.45, 0.60, 0.80],
        Role::Bridge => [0.40, 0.65, 0.95],
        Role::Support | Role::SupportInterface => [0.35, 0.72, 0.45],
        Role::PrimeTower => [0.60, 0.70, 0.60],
        _ => [0.70, 0.70, 0.70],
    }
}

/// Views: "iso", "top", "front", "side" or "section" (cut at the middle of Y).
pub fn view(o: &Output, view: &str, upto: Option<u32>, size: usize) -> Vec<u8> {
    let last = upto.unwrap_or(u32::MAX);
    let mut segs = vec![];
    let mut pos = o.start;
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for c in &o.cmds {
        let Cmd::Move(m) = c else { continue };
        if m.e > 0.0 && m.w > 0.0 && m.layer <= last && !matches!(m.role, Role::Skirt | Role::Brim | Role::PrimeTower) {
            segs.push((pos, m.to, m.w as f64, m.h as f64, m.role));
            for k in 0..3 {
                lo[k] = lo[k].min(m.to[k]);
                hi[k] = hi[k].max(m.to[k]);
            }
        }
        pos = m.to;
    }
    let mid = (lo[1] + hi[1]) / 2.0;
    if view == "section" {
        segs.retain(|s| s.0[1].min(s.1[1]) > mid - 0.01);
    }
    // Rows: right, up, towards the viewer.
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let m: [[f64; 3]; 3] = match view {
        "top" => [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
        "front" | "section" => [[1., 0., 0.], [0., 0., 1.], [0., -1., 0.]],
        "side" => [[0., 1., 0.], [0., 0., 1.], [1., 0., 0.]],
        _ => [[s, s, 0.], [-0.5 * s, 0.5 * s, 0.866], [0.866 * s, -0.866 * s, 0.5]],
    };
    let c: [f64; 3] = std::array::from_fn(|k| (lo[k] + hi[k]) / 2.0);
    let pr = |p: [f64; 3]| -> [f64; 3] { std::array::from_fn(|r| (0..3).map(|k| m[r][k] * (p[k] - c[k])).sum()) };
    let mut ext = 1.0f64;
    for k in 0..8 {
        let q = pr(std::array::from_fn(|a| if k >> a & 1 == 1 { hi[a] } else { lo[a] }));
        ext = ext.max(q[0].abs()).max(q[1].abs());
    }
    let sc = size as f64 * 0.47 / ext;
    let mut z = vec![f64::NEG_INFINITY; size * size];
    let mut rgb = vec![250u8; size * size * 3];
    for (a, b, w, h, role) in segs {
        let (p, q) = (pr(a), pr(b));
        let n = (((p[0] - q[0]).hypot(p[1] - q[1])) * sc).ceil().max(1.0) as usize;
        let rad = (if view == "top" { w } else { h.max(w * 0.4) } * 0.5 * sc).max(0.6);
        let base = color(role);
        for i in 0..=n {
            let t = i as f64 / n as f64;
            let at: [f64; 3] = std::array::from_fn(|k| p[k] + (q[k] - p[k]) * t);
            let (x, y) = (size as f64 / 2.0 + at[0] * sc, size as f64 / 2.0 - at[1] * sc);
            let r = rad.ceil() as i64;
            for dy in -r..=r {
                for dx in -r..=r {
                    let d = (dx as f64).hypot(dy as f64) / rad;
                    let (px, py) = (x as i64 + dx, y as i64 + dy);
                    if d > 1.0 || px < 0 || py < 0 || px >= size as i64 || py >= size as i64 {
                        continue;
                    }
                    let k = py as usize * size + px as usize;
                    // Round bead profile gives both depth and shading.
                    let bulge = (1.0 - d * d).sqrt();
                    let depth = at[2] + bulge * h * 0.5;
                    if depth > z[k] {
                        z[k] = depth;
                        let l = 0.45 + 0.55 * bulge;
                        (0..3).for_each(|j| rgb[k * 3 + j] = (base[j] * l * 255.0) as u8);
                    }
                }
            }
        }
    }
    png(size, size, &rgb)
}
