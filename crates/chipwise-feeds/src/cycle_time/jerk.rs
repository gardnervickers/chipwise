//! Scalar S-curve timing along a continuous run of Cartesian tip motion.
//!
//! The run starts and ends at rest. Junctions carry speed but assume zero
//! tangential acceleration, which permits a forward/backward reachability
//! pass and independently solvable seven-phase profiles. The limits apply to
//! tangential acceleration and jerk and separately to their constant-speed
//! geometric components. This estimates time without reproducing a specific
//! controller's look-ahead, servo limits or blend trajectory.

use crate::FeedsError;

/// Path limits shared by a continuous run.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Maximum tangential acceleration and allowable normal acceleration in mm/s².
    pub acceleration_mm_s2: f64,
    /// Maximum tangential jerk and allowable constant-speed geometric jerk in mm/s³.
    pub jerk_mm_s3: f64,
    /// Maximum corner rounding from the vertex in mm. Zero requires exact path.
    pub deviation_mm: f64,
}

/// One motion block, expressed in arc length.
#[derive(Debug, Clone, Copy)]
pub struct Segment {
    /// Travel length in mm.
    pub length_mm: f64,
    /// Commanded or machine-limited maximum speed along the path in mm/s.
    pub speed_mm_s: f64,
    /// Unit forward tangent at each end.
    pub tangents: [[f64; 3]; 2],
    /// Upper bound on |dT/ds| for unit tangent T, in 1/mm.
    pub curvature_per_mm: f64,
    /// Upper bound on |d²T/ds²|, in 1/mm².
    pub curvature_vector_rate_per_mm2: f64,
}

impl Segment {
    fn valid(self) -> bool {
        self.length_mm.is_finite()
            && self.length_mm > 0.0
            && self.speed_mm_s.is_finite()
            && self.speed_mm_s > 0.0
            && self.tangents.into_iter().all(|tangent| {
                let square: f64 = tangent.into_iter().map(|v| v * v).sum();
                (square - 1.0).abs() <= 1e-9
            })
            && [self.curvature_per_mm, self.curvature_vector_rate_per_mm2]
                .into_iter()
                .all(|value| value.is_finite() && value >= 0.0)
    }
}

impl Limits {
    fn geometric_speed(self, curvature: f64, curvature_rate: f64) -> f64 {
        // At steady speed, a_normal = v² dT/ds and jerk = v³ d²T/ds².
        (self.acceleration_mm_s2 / curvature)
            .sqrt()
            .min((self.jerk_mm_s3 / curvature_rate).cbrt())
    }

    fn junction_speed(self, before: Segment, after: Segment) -> f64 {
        let cosine: f64 = before.tangents[1]
            .into_iter()
            .zip(after.tangents[0])
            .map(|(a, b)| a * b)
            .sum();
        if cosine >= 1.0 - 1e-14 {
            return f64::INFINITY;
        }
        if self.deviation_mm == 0.0 || cosine <= -1.0 + 1e-14 {
            return 0.0;
        }

        // A tangent circular fillet of radius r misses the vertex by
        // r (sec(turn / 2) - 1). Each side supplies at most half its
        // length, so two adjacent blends cannot overlap on a straight
        // block. The fillet sets only a speed cap. Timing uses the nominal
        // block lengths and does not add or subtract the fillet length.
        let sin_half = ((1.0 - cosine) / 2.0).sqrt();
        let cos_half = ((1.0 + cosine) / 2.0).sqrt();
        let angular = self.deviation_mm * cos_half * (1.0 + cos_half) / sin_half.powi(2);
        let setback = 0.5 * before.length_mm.min(after.length_mm) * cos_half / sin_half;
        let curvature = angular.min(setback).recip();
        self.geometric_speed(curvature, curvature * curvature)
    }

    fn ramp_time(self, delta: f64) -> f64 {
        let to_accel = self.acceleration_mm_s2 / self.jerk_mm_s3;
        if delta < self.acceleration_mm_s2 * to_accel {
            2.0 * (delta / self.jerk_mm_s3).sqrt()
        } else {
            delta / self.acceleration_mm_s2 + to_accel
        }
    }

    fn ramp_distance(self, low: f64, high: f64) -> f64 {
        self.ramp_time(high - low) * low.midpoint(high)
    }

    fn reachable(self, start: f64, cap: f64, distance: f64) -> f64 {
        if cap <= start {
            return cap;
        }
        search_max(start, cap, distance, |end| self.ramp_distance(start, end))
    }

    fn duration(self, length: f64, cap: f64, entry: f64, exit: f64) -> f64 {
        let ramps = |peak| self.ramp_distance(entry, peak) + self.ramp_distance(exit, peak);
        let peak = search_max(entry.max(exit), cap, length, ramps);
        self.ramp_time(peak - entry)
            + self.ramp_time(peak - exit)
            + (length - ramps(peak)).max(0.0) / peak
    }
}

fn search_max(mut low: f64, mut high: f64, distance: f64, needed: impl Fn(f64) -> f64) -> f64 {
    if needed(high) <= distance {
        return high;
    }
    // A feasible speed always starts at low. Stop when no representable
    // midpoint remains, or after a bounded number of iterations.
    for _ in 0..64 {
        let speed = low.midpoint(high);
        if speed == low || speed == high {
            break;
        }
        if needed(speed) <= distance {
            low = speed;
        } else {
            high = speed;
        }
    }
    low
}

/// Estimate the duration of one run, with zero speed at both ends.
///
/// Supply each geometric block once, with continuous endpoints. The caller
/// splits runs at dwells, discontinuities or machine events that stop motion.
pub fn estimate(segments: &[Segment], limits: Limits) -> Result<f64, FeedsError> {
    Ok(durations(segments, limits, |_| limits.deviation_mm)?
        .into_iter()
        .sum())
}

/// Seconds spent on each block of one run, with zero speed at both ends.
///
/// `deviation_after(i)` is the corner rounding allowed where block `i` ends,
/// like a controller's path mode in force when that block is queued, and
/// may be infinite.
/// [Limits::deviation_mm] is not used.
pub fn durations(
    segments: &[Segment],
    limits: Limits,
    deviation_after: impl Fn(usize) -> f64,
) -> Result<Vec<f64>, FeedsError> {
    if !limits.acceleration_mm_s2.is_finite()
        || limits.acceleration_mm_s2 <= 0.0
        || !limits.jerk_mm_s3.is_finite()
        || limits.jerk_mm_s3 <= 0.0
        || !limits.deviation_mm.is_finite()
        || limits.deviation_mm < 0.0
    {
        return Err(FeedsError::new(
            "Expected positive acceleration and jerk and nonnegative deviation",
        ));
    }
    if !segments.iter().all(|segment| segment.valid()) {
        return Err(FeedsError::new("Invalid Cartesian timing segment"));
    }
    let caps: Vec<_> = segments
        .iter()
        .map(|segment| {
            segment.speed_mm_s.min(limits.geometric_speed(
                segment.curvature_per_mm,
                segment.curvature_vector_rate_per_mm2,
            ))
        })
        .collect();
    let mut speeds = vec![0.0; segments.len() + 1];
    for (i, pair) in segments.windows(2).enumerate() {
        // An infinite deviation leaves only the blocks' lengths to bound
        // the corner, like a controller blending without a tolerance.
        let deviation_mm = deviation_after(i);
        if deviation_mm.is_nan() || deviation_mm < 0.0 {
            return Err(FeedsError::new("Expected nonnegative deviation"));
        }
        speeds[i + 1] = Limits {
            deviation_mm,
            ..limits
        }
        .junction_speed(pair[0], pair[1])
        .min(caps[i])
        .min(caps[i + 1]);
    }
    for (i, segment) in segments.iter().enumerate().rev() {
        speeds[i] = limits.reachable(speeds[i + 1], speeds[i], segment.length_mm);
    }
    for (i, segment) in segments.iter().enumerate() {
        speeds[i + 1] = limits.reachable(speeds[i], speeds[i + 1], segment.length_mm);
    }
    let seconds: Vec<_> = segments
        .iter()
        .enumerate()
        .map(|(i, segment)| limits.duration(segment.length_mm, caps[i], speeds[i], speeds[i + 1]))
        .collect();
    if !seconds.iter().sum::<f64>().is_finite() {
        return Err(FeedsError::new(
            "Cartesian cycle time exceeds the supported range",
        ));
    }
    Ok(seconds)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(length_mm: f64, speed_mm_s: f64, tangent: [f64; 3]) -> Segment {
        Segment {
            length_mm,
            speed_mm_s,
            tangents: [tangent; 2],
            curvature_per_mm: 0.0,
            curvature_vector_rate_per_mm2: 0.0,
        }
    }

    fn near(actual: f64, expected: f64) {
        assert!((actual - expected).abs() < 1e-9, "{actual} != {expected}");
    }

    #[test]
    fn straight_s_curve_matches_closed_forms_and_trapezoid_limit() {
        let mut limits = Limits {
            acceleration_mm_s2: 100.0,
            jerk_mm_s3: 1000.0,
            deviation_mm: 0.0,
        };
        let x = [1.0, 0.0, 0.0];
        // A short move has four 0.05-second jerk phases, peak acceleration
        // 50 mm/s² and peak speed 2.5 mm/s.
        near(estimate(&[line(0.25, 20.0, x)], limits).unwrap(), 0.2);
        // Cruise at 20 mm/s. The two 0.3-second ramps consume 6 mm.
        near(estimate(&[line(50.0, 20.0, x)], limits).unwrap(), 2.8);
        // Here the peak reaches full acceleration but there is no cruise.
        near(estimate(&[line(6.0, 50.0, x)], limits).unwrap(), 0.6);
        limits.jerk_mm_s3 = 1e15;
        near(estimate(&[line(50.0, 20.0, x)], limits).unwrap(), 2.7);
    }

    #[test]
    fn square_junctions_obey_deviation_and_exact_path_stops() {
        let mut limits = Limits {
            acceleration_mm_s2: 100.0,
            jerk_mm_s3: 10_000.0,
            deviation_mm: 0.1,
        };
        let edges = [
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [-1.0, 0.0, 0.0],
            [0.0, -1.0, 0.0],
        ]
        .map(|direction| line(10.0, 10.0, direction));
        let radius = 0.1 / (2.0_f64.sqrt() - 1.0);
        let corner = (100.0 * radius).sqrt();
        near(limits.junction_speed(edges[0], edges[1]), corner);
        // All edges are long enough to cruise. There are two ramps
        // between zero and 10 mm/s and six between corner and cruise.
        let expected = 4.0 + 0.11 + 6.0 * ((10.0 - corner) / 100.0 + 0.01) * (10.0 - corner) / 20.0;
        near(estimate(&edges, limits).unwrap(), expected);
        limits.deviation_mm = 0.0;
        near(estimate(&edges, limits).unwrap(), 4.44);
    }

    #[test]
    fn each_corner_takes_the_deviation_of_the_block_it_ends() {
        let limits = Limits {
            acceleration_mm_s2: 100.0,
            jerk_mm_s3: 10_000.0,
            deviation_mm: 0.0,
        };
        let edges = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]]
            .map(|direction| line(10.0, 10.0, direction));
        let blended = durations(&edges, limits, |_| 0.1).unwrap();
        let exact = durations(&edges, limits, |_| 0.0).unwrap();
        // Blend only the first corner: the first block matches the blended
        // run and the last matches the exact one.
        let mixed = durations(&edges, limits, |i| if i == 0 { 0.1 } else { 0.0 }).unwrap();
        near(mixed[0], blended[0]);
        near(mixed[2], exact[2]);
        near(
            blended.iter().sum(),
            estimate(
                &edges,
                Limits {
                    deviation_mm: 0.1,
                    ..limits
                },
            )
            .unwrap(),
        );
        assert!(mixed.iter().sum::<f64>() < exact.iter().sum::<f64>());
    }

    #[test]
    fn circle_speed_is_limited_by_normal_acceleration_and_geometric_jerk() {
        let mut limits = Limits {
            acceleration_mm_s2: 25.0,
            jerk_mm_s3: 1000.0,
            deviation_mm: 0.0,
        };
        let circle = Segment {
            length_mm: 4.0 * std::f64::consts::TAU,
            curvature_per_mm: 0.25,
            curvature_vector_rate_per_mm2: 0.0625,
            ..line(1.0, 50.0, [0.0, 1.0, 0.0])
        };
        near(
            estimate(&[circle], limits).unwrap(),
            circle.length_mm / 10.0 + 0.425,
        );
        limits.acceleration_mm_s2 = 100.0;
        limits.jerk_mm_s3 = 32.0;
        // The geometric cap is 8 mm/s, with triangular acceleration ramps.
        near(
            estimate(&[circle], limits).unwrap(),
            circle.length_mm / 8.0 + 1.0,
        );
    }

    #[test]
    fn lookahead_brakes_through_short_collinear_blocks() {
        let limits = Limits {
            acceleration_mm_s2: 100.0,
            jerk_mm_s3: 1000.0,
            deviation_mm: 0.0,
        };
        let forward = [1.0, 0.0, 0.0];
        let reverse = [-1.0, 0.0, 0.0];
        let blocks = [
            line(100.0, 50.0, forward),
            line(0.1, 50.0, forward),
            line(0.1, 50.0, reverse),
            line(100.0, 50.0, reverse),
        ];
        let one_side = estimate(&blocks[..2], limits).unwrap();
        near(estimate(&blocks, limits).unwrap(), 2.0 * one_side);
        assert!(
            one_side
                < estimate(&blocks[..1], limits).unwrap()
                    + estimate(&blocks[1..2], limits).unwrap()
        );
    }
}
