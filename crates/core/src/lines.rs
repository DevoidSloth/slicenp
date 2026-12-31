//! Line plans: which way the solid lines of an object run, by height and place.
//!
//! The strength optimizer writes these; people and models may write them too.

use crate::geom::BBox2;
use crate::{Error, Result};
use serde::{Deserialize, Serialize};

/// Solid areas of one part of an object, over a range of heights.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LineZone {
    /// From and to, mm above the bed.
    pub z: [f64; 2],
    /// `[x0, y0, x1, y1]` around the area this zone is for. The whole layer when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub area: Option<[f64; 4]>,
    /// Line angles in degrees from the plate's x axis, one per layer, repeated upwards.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub angles: Vec<f64>,
    /// Lines follow the outline instead.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub outline: bool,
}

impl LineZone {
    pub fn check(&self) -> Result<()> {
        let bad = |m: &str| Err(Error::Config(m.into()));
        let all = self.z.iter().chain(&self.angles).chain(self.area.iter().flatten());
        if !all.clone().all(|x| x.is_finite()) {
            return bad("Line directions must be finite numbers.");
        }
        if self.z[1] <= self.z[0] || self.area.is_some_and(|a| a[2] <= a[0] || a[3] <= a[1]) {
            return bad("A line zone needs a height range and area with size: from first, then to.");
        }
        if self.outline != self.angles.is_empty() || self.angles.len() > 32 {
            return bad("A line zone needs either 1 to 32 angles or 'outline'.");
        }
        Ok(())
    }
    pub fn moved(&self, d: [f64; 2]) -> LineZone {
        LineZone { area: self.area.map(|a| [a[0] + d[0], a[1] + d[1], a[2] + d[0], a[3] + d[1]]), ..self.clone() }
    }
    pub fn angle(&self, layer: usize) -> f64 {
        self.angles[layer % self.angles.len()]
    }
}

/// The zone for an area with bounds `b` at height `z`: the one that covers most of
/// it, and the smallest of those, so that a part inside another's bounds keeps its own.
pub fn find<'a>(zones: &'a [LineZone], b: &BBox2, z: f64) -> Option<&'a LineZone> {
    let size = |lo: f64, hi: f64| (hi - lo).max(1e-6);
    zones
        .iter()
        .filter(|q| q.z[0] <= z && z < q.z[1])
        .filter_map(|q| {
            let Some(a) = q.area else { return Some((q, 0.5, f64::MAX)) };
            let lap = |lo: f64, hi: f64, l: f64, h: f64| ((hi.min(h) - lo.max(l)) / size(lo, hi)).clamp(0.0, 1.0);
            let share = lap(b.min.x, b.max.x, a[0], a[2]) * lap(b.min.y, b.max.y, a[1], a[3]);
            (share > 0.5).then_some((q, (share * 50.0).round() / 50.0, (a[2] - a[0]) * (a[3] - a[1])))
        })
        .max_by(|a, b| a.1.total_cmp(&b.1).then(b.2.total_cmp(&a.2)))
        .map(|x| x.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::p2;

    #[test]
    fn the_tightest_matching_zone_wins() {
        let zone = |area, a| LineZone { z: [0.0, 5.0], area, angles: vec![a], outline: false };
        let zones = [zone(None, 1.0), zone(Some([0.0, 0.0, 50.0, 50.0]), 2.0), zone(Some([20.0, 20.0, 30.0, 30.0]), 3.0)];
        let at = |a: f64, b: f64, z: f64| find(&zones, &BBox2 { min: p2(a, a), max: p2(b, b) }, z).map(|q| q.angles[0]);
        assert_eq!(at(21.0, 29.0, 1.0), Some(3.0));
        assert_eq!(at(1.0, 49.0, 1.0), Some(2.0));
        assert_eq!(at(70.0, 90.0, 1.0), Some(1.0));
        assert_eq!(at(21.0, 29.0, 5.0), None);
        assert_eq!(zones[2].moved([5.0, 0.0]).area, Some([25.0, 20.0, 35.0, 30.0]));
        assert!(LineZone { angles: vec![], ..zones[0].clone() }.check().is_err() && zones[1].check().is_ok());
    }
}
