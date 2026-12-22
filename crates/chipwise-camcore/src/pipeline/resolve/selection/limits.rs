//! Extremal signed height and outward-normal angle on a linear witness.
//! Neither the tool-tip path nor angular coordinates at the seam are used.

use super::{Point3, StandardChart, in_range};
use crate::select::{Selection, TrackBreak};
use chipwise_geom::{PointIn, Unit3, UnitIn};

/// The vector from the nearest axis point. A second cross product removes
/// the axial component without subtracting large nearly equal distances.
fn radial(axis: Unit3, offset: Point3) -> Point3 {
    axis.get().cross(offset).cross(axis.get())
}

pub(super) fn at(chart: StandardChart, p: Point3) -> (f64, Option<Unit3>) {
    match chart {
        StandardChart::Plane(frame) => {
            let origin = frame.apply_point(PointIn::new(Point3::ZERO)).into_inner();
            let n = frame.apply_unit(UnitIn::new(Unit3::Z)).into_inner();
            ((p - origin).dot(n.get()), Some(n))
        }
        StandardChart::Cylinder {
            origin,
            axis,
            radius,
            ..
        } => {
            let r = radial(axis, p - origin);
            (r.length() - radius, Unit3::new(r))
        }
    }
}

pub(super) struct Run {
    chart: StandardChart,
    ends: [Point3; 2],
    normal: Unit3,
    turns: [f64; 2],
    min_radius: f64,
}

impl Run {
    pub(super) fn new(chart: StandardChart, ends: [Point3; 2], normal: Unit3) -> Self {
        let mut run = Self {
            chart,
            ends,
            normal,
            turns: [0., 0.],
            min_radius: f64::INFINITY,
        };
        if let StandardChart::Cylinder { origin, axis, .. } = chart {
            let [a, b] = ends.map(|p| radial(axis, p - origin));
            let d = b - a;
            // Radius is convex and its only possible stationary point
            // is the closest approach of the line to the axis.
            let near = if d.length_squared() > 0. {
                (-a.dot(d) / d.length_squared()).clamp(0., 1.)
            } else {
                0.
            };
            run.min_radius = a.lerp(b, near).length();
            // A radial unit vector turns monotonically on a line missing
            // the axis. Its dot with a fixed facet normal is stationary
            // only at alignment or anti-alignment in the transverse plane.
            let transverse = axis.get().cross(normal.get());
            let rate = d.dot(transverse);
            let align = if rate != 0. {
                (-a.dot(transverse) / rate).clamp(0., 1.)
            } else {
                0.
            };
            run.turns = [near, align];
        }
        run
    }

    fn height(&self, t: f64) -> f64 {
        at(self.chart, self.ends[0].lerp(self.ends[1], t)).0
    }

    fn slope(&self, t: f64) -> Option<f64> {
        let p = self.ends[0].lerp(self.ends[1], t);
        at(self.chart, p).1.map(|n| self.normal.angle_to(&n))
    }

    /// Strict separation, stronger than failure of the inclusion test.
    /// On either side of the alignment station slope is monotone. An
    /// interval straddling the band is not empty even if both ends miss.
    pub(super) fn misses_slope(&self, range: (f64, f64), error: f64) -> bool {
        if self.min_radius <= error {
            return false;
        }
        let spread = chipwise_trig::asin(error / self.min_radius);
        let mut below = true;
        let mut above = true;
        for t in [0., self.turns[1], 1.] {
            let Some(angle) = self.slope(t) else {
                return false;
            };
            let (lo, hi) = (angle - spread, angle + spread);
            below &= hi < range.0 && !in_range(hi, range);
            above &= lo > range.1 && !in_range(lo, range);
        }
        below || above
    }

    pub(super) fn check(&self, selection: &Selection, error: f64) -> Result<(), TrackBreak> {
        let [near, align] = self.turns;
        if let Some(range) = selection.height {
            // Signed plane depth and radial distance are 1-Lipschitz.
            for t in [0., near, 1.] {
                let h = self.height(t);
                if !h.is_finite() {
                    return Err(TrackBreak::Unresolved);
                }
                if !in_range(h - error, range) || !in_range(h + error, range) {
                    return Err(TrackBreak::Height);
                }
            }
        }
        if let Some(range) = selection.slope {
            // No unique outward normal at the axis. A source tube reaching
            // it cannot certify the angular test, even with regular ends.
            if self.min_radius <= error || self.slope(near).is_none() {
                return Err(TrackBreak::Unresolved);
            }
            let spread = chipwise_trig::asin(error / self.min_radius);
            for t in [0., align, 1.] {
                let slope = self.slope(t).ok_or(TrackBreak::Unresolved)?;
                if !in_range((slope - spread).max(0.), range)
                    || !in_range((slope + spread).min(std::f64::consts::PI), range)
                {
                    return Err(TrackBreak::Slope);
                }
            }
        }
        Ok(())
    }

    /// Each half of each field is monotone. Bracket every entry and exit
    /// and keep the endpoint on the authorized side of the limit. These
    /// are candidate partitions only. Each piece is independently retraced.
    pub(super) fn crossings(&self, selection: &Selection) -> Vec<f64> {
        let mut out = Vec::new();
        for (index, range) in [selection.height, selection.slope].into_iter().enumerate() {
            let Some((min, max)) = range else { continue };
            if index == 1 && self.slope(self.turns[0]).is_none() {
                continue;
            }
            let value = |t| {
                if index == 0 {
                    self.height(t)
                } else {
                    self.slope(t).unwrap_or(f64::NAN)
                }
            };
            let turn = self.turns[index];
            for (a, b) in [(0., turn), (turn, 1.)] {
                if a == b {
                    continue;
                }
                let (x, y) = (value(a), value(b));
                if !x.is_finite() || !y.is_finite() || x == y {
                    continue;
                }
                for (limit, lower) in [(min, true), (max, false)] {
                    if limit < x.min(y) || limit > x.max(y) {
                        continue;
                    }
                    if limit == x {
                        out.push(a);
                        continue;
                    }
                    if limit == y {
                        out.push(b);
                        continue;
                    }
                    let (mut low, mut high) = if x < y { (a, b) } else { (b, a) };
                    for _ in 0..64 {
                        let mid = low.midpoint(high);
                        if mid == low || mid == high {
                            break;
                        }
                        if value(mid) < limit {
                            low = mid;
                        } else {
                            high = mid;
                        }
                    }
                    out.push(if lower { high } else { low });
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chart::{ChartGeometry, CylinderChart};

    #[test]
    fn the_whole_rim_tube_needs_clearance_from_both_limits() {
        let chart = CylinderChart::with_seam(Point3::ZERO, Unit3::X, 2., Unit3::Z)
            .unwrap()
            .standard()
            .unwrap();
        let run = Run::new(
            chart,
            [-0.02, 0.02].map(|y| Point3::new(0., y, 2.)),
            Unit3::Z,
        );
        let height = Selection {
            height: Some((-0.0001, 0.1)),
            ..Selection::default()
        };
        let slope = Selection {
            slope: Some((0., 0.0101)),
            ..Selection::default()
        };
        assert!(run.check(&height, 0.).is_ok());
        assert!(run.check(&slope, 0.).is_ok());
        assert_eq!(run.check(&height, 0.001), Err(TrackBreak::Height));
        assert_eq!(run.check(&slope, 0.001), Err(TrackBreak::Slope));

        let singular = Run::new(chart, [-Point3::Y, Point3::Y], Unit3::Z);
        assert_eq!(singular.check(&slope, 0.), Err(TrackBreak::Unresolved));
    }
}
