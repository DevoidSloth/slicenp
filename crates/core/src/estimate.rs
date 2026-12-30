//! Print time from a trapezoidal look-ahead motion model.

use crate::gcode::Cmd;
use crate::settings::Printer;

/// Seconds per command.
pub fn times(cmds: &[Cmd], start: [f64; 3], mc: &Printer) -> Vec<f64> {
    struct B {
        i: usize,
        len: f64,
        v: f64,
        a: f64,
        /// Highest speed allowed when entering this block.
        jv: f64,
    }
    let mut out = vec![0.0; cmds.len()];
    let mut blocks: Vec<B> = vec![];
    let mut pos = start;
    let mut last: Option<([f64; 4], f64)> = None;
    let vmax = [mc.machine_max_speed_x, mc.machine_max_speed_y, mc.machine_max_speed_z, mc.machine_max_speed_e];
    let amax = [mc.machine_max_acceleration_x, mc.machine_max_acceleration_y, mc.machine_max_acceleration_z, 5000.0];
    let jerk = [mc.machine_max_jerk_x.max(1.0), mc.machine_max_jerk_x.max(1.0), mc.machine_max_jerk_z.max(0.2), 5.0];
    let flush = |bl: &mut Vec<B>, out: &mut Vec<f64>| {
        let n = bl.len();
        if n == 0 {
            return;
        }
        // Backward pass: be able to stop at the end; forward pass: be able to get there.
        let mut enter: Vec<f64> = bl.iter().map(|b| b.jv.min(b.v)).collect();
        enter[0] = 0.0;
        let mut next = 0.0;
        for k in (0..n).rev() {
            enter[k] = f64::min(enter[k], (next * next + 2.0 * bl[k].a * bl[k].len).sqrt());
            next = enter[k];
        }
        for k in 0..n {
            let v0 = enter[k];
            let reach = (v0 * v0 + 2.0 * bl[k].a * bl[k].len).sqrt();
            let v1 = if k + 1 < n { enter[k + 1].min(reach) } else { 0.0 };
            if k + 1 < n {
                enter[k + 1] = v1;
            }
            let (a, l) = (bl[k].a, bl[k].len);
            let vp = ((v0 * v0 + v1 * v1) * 0.5 + a * l).sqrt().min(bl[k].v).max(v0.max(v1)).max(1e-6);
            let ramps = ((vp * vp - v0 * v0) + (vp * vp - v1 * v1)) / (2.0 * a);
            out[bl[k].i] = (2.0 * vp - v0 - v1) / a + (l - ramps).max(0.0) / vp;
        }
        bl.clear();
    };
    for (i, c) in cmds.iter().enumerate() {
        match c {
            Cmd::Move(m) => {
                let d = [m.to[0] - pos[0], m.to[1] - pos[1], m.to[2] - pos[2], m.e];
                pos = m.to;
                let xyz = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                let len = if xyz > 1e-9 { xyz } else { d[3].abs() };
                if len < 1e-9 {
                    continue;
                }
                let u = d.map(|x| x / len);
                let mut v = m.f.max(0.1);
                let mut a = if m.accel > 0.0 { m.accel } else { mc.machine_max_acceleration_extruding };
                for k in 0..4 {
                    if u[k].abs() > 1e-9 {
                        v = v.min(vmax[k] / u[k].abs());
                        a = a.min(amax[k] / u[k].abs());
                    }
                }
                let jv = match last {
                    Some((pu, pv)) => {
                        // Largest common speed whose per-axis step stays within jerk.
                        let c = v.min(pv);
                        (0..4).fold(c, |s, k| {
                            let dv = (u[k] - pu[k]).abs() * c;
                            if dv > jerk[k] { s.min(c * jerk[k] / dv) } else { s }
                        })
                    }
                    None => 0.0,
                };
                last = Some((u, v));
                blocks.push(B { i, len, v, a, jv });
                if blocks.len() > 200_000 {
                    flush(&mut blocks, &mut out);
                    last = None;
                }
            }
            Cmd::Dwell(s, _) => {
                flush(&mut blocks, &mut out);
                last = None;
                out[i] = *s;
            }
            _ => {}
        }
    }
    flush(&mut blocks, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gcode::Move;
    use crate::plan::Role;
    #[test]
    fn single_and_joined_moves_match_kinematics() {
        let mc = Printer { machine_max_speed_x: 1000.0, machine_max_acceleration_x: 1e5, machine_max_acceleration_extruding: 1e5, ..Default::default() };
        let mv = |x: f64| Cmd::Move(Move { to: [x, 0.0, 0.0], e: 0.0, f: 100.0, accel: 1000.0, role: Role::Travel, slot: 1, layer: 0, w: 0.0, h: 0.0, sync: 0 });
        // 100 mm at 100 mm/s with 1000 mm/s2: 0.9 s cruise + 2 * 0.1 s ramps.
        let t: f64 = times(&[mv(100.0)], [0.0; 3], &mc).iter().sum();
        assert!((t - 1.1).abs() < 1e-6, "{t}");
        let t2: f64 = times(&[mv(50.0), mv(100.0)], [0.0; 3], &mc).iter().sum();
        assert!((t2 - 1.1).abs() < 1e-6, "{t2}");
        let short: f64 = times(&[mv(2.0)], [0.0; 3], &mc).iter().sum();
        assert!((short - 2.0 * (2.0f64 / 1000.0).sqrt()).abs() < 1e-6);
    }
}
