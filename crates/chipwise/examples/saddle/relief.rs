//! Sample local crest relief on fixed interior transects of each coupon.
//!
//! At each XY point, project the signed vertical error of the decoded swept
//! ball envelope onto the analytic surface normal. The projection approximates
//! normal distance near the design. Between adjacent valleys, take the greatest
//! height above the line through those valleys. This removes a locally linear
//! offset and leaves an estimate of inter-pass relief.
//!
//! A bracket wider than 1.7 times the programmed pitch is a gap. This admits
//! crossings of a 45-degree raster on either axis and rejects a skipped row
//! on the perpendicular traces of a regular raster. Flat traces and truncated
//! end brackets contribute no crests. Fixed stations, finite sampling and the
//! width test can miss crests or gaps on irregular paths. The part margins and
//! absolute errors remain the responsibility of the full-surface comparison.
//! Coverage is the fraction of classified bracket length included in the
//! relief statistic. Sweep coverage counts finite envelope samples separately.

use serde_json::{Value, json};

use super::envelope::Envelope;

type Segment = ([f64; 3], [f64; 3]);

const TRACE_EXTENT_MM: f64 = 4.5;
const STATION_EXTENT_MM: f64 = 4.0;
const STATIONS: usize = 11;

#[derive(Default)]
struct Observations {
    relief_mm: Vec<f64>,
    bracketed_length_mm: f64,
    gap_length_mm: f64,
    gap_count: usize,
    largest_gap_mm: Option<f64>,
    max_gap_relief_mm: Option<f64>,
    uncovered_samples: usize,
    sampled_transects: usize,
    bracketed_transects: usize,
}

pub(super) fn measure(
    segments: &[Segment],
    radius: f64,
    pitch: f64,
    target: f64,
    design: impl Fn(f64, f64) -> (f64, f64),
    step: f64,
) -> Value {
    measure_axes(segments, radius, pitch, target, design, step, 0..2)
}

// A feed-aligned profile can contain large brackets unrelated to pass spacing.
// For an axial raster also report only the perpendicular traces. Keep the
// original pooled statistic and selection rules intact.
pub(super) fn measure_axes(
    segments: &[Segment],
    radius: f64,
    pitch: f64,
    target: f64,
    design: impl Fn(f64, f64) -> (f64, f64),
    step: f64,
    axes: std::ops::Range<usize>,
) -> Value {
    let tree = Envelope::new(segments);
    let mut observations = Observations::default();
    let valid = [radius, pitch, target, step]
        .into_iter()
        .all(|value| value.is_finite() && value > 0.0);
    let ripple_mm = (0.05 * target).clamp(0.00025, 0.001);
    let mut actual_step = None;
    let mut samples_per_trace = 0;
    if valid {
        let intervals = ((2.0 * TRACE_EXTENT_MM / step).ceil() as usize).clamp(2, 4096);
        let step = 2.0 * TRACE_EXTENT_MM / intervals as f64;
        actual_step = Some(step);
        samples_per_trace = intervals + 1;
        for across in axes {
            for station in 0..STATIONS {
                let fixed = -STATION_EXTENT_MM
                    + 2.0 * STATION_EXTENT_MM * station as f64 / (STATIONS - 1) as f64;
                let mut profile = trace(&tree, across, fixed, radius, samples_per_trace, step);
                for (index, value) in profile.iter_mut().enumerate() {
                    let coordinate = index as f64 * step - TRACE_EXTENT_MM;
                    let [x, y] = if across == 0 {
                        [coordinate, fixed]
                    } else {
                        [fixed, coordinate]
                    };
                    let (nominal_z, normal_z) = design(x, y);
                    *value = (*value - nominal_z) * normal_z;
                }
                observations.record(&profile, pitch, step, ripple_mm);
            }
        }
    }
    let heights = &mut observations.relief_mm;
    heights.sort_by(f64::total_cmp);
    let p95 = heights
        .len()
        .checked_sub(1)
        .map(|last| heights[((heights.len() as f64 * 0.95).ceil() as usize - 1).min(last)]);
    let compared = observations.bracketed_length_mm + observations.gap_length_mm;
    let samples = observations.sampled_transects * samples_per_trace;
    json!({
        "p95_mm": p95,
        "max_mm": heights.last(),
        "count": heights.len(),
        "coverage": (compared > 0.0).then(|| observations.bracketed_length_mm / compared),
        "sweep_coverage": (samples > 0).then(|| 1.0 - observations.uncovered_samples as f64 / samples as f64),
        "gap_count": observations.gap_count,
        "largest_gap_mm": observations.largest_gap_mm,
        "max_gap_relief_mm": observations.max_gap_relief_mm,
        "sampled_transects": observations.sampled_transects,
        "bracketed_transects": observations.bracketed_transects,
        "sample_step_mm": actual_step,
        "ripple_threshold_mm": valid.then_some(ripple_mm),
    })
}

fn trace(
    tree: &Envelope<'_>,
    across: usize,
    fixed: f64,
    radius: f64,
    samples: usize,
    step: f64,
) -> Vec<f64> {
    (0..samples)
        .map(|i| {
            let mut point = [fixed; 2];
            point[across] = i as f64 * step - TRACE_EXTENT_MM;
            tree.probe(point, radius, f64::INFINITY)
        })
        .collect()
}

impl Observations {
    fn record(&mut self, profile: &[f64], pitch: f64, step: f64, ripple_mm: f64) {
        self.sampled_transects += 1;
        self.uncovered_samples += profile.iter().filter(|value| !value.is_finite()).count();
        let mut bracketed = false;
        for swept in profile.split(|value| !value.is_finite()) {
            for pair in valleys(swept, ripple_mm).windows(2) {
                let [low, high] = [pair[0], pair[1]];
                let width = (high - low) as f64 * step;
                if width < 0.45 * pitch {
                    continue;
                }
                let floor_step = (swept[high] - swept[low]) / (high - low) as f64;
                let relief = swept[low + 1..high]
                    .iter()
                    .enumerate()
                    .map(|(i, z)| z - (swept[low] + (i + 1) as f64 * floor_step))
                    .fold(0.0, f64::max);
                if relief < ripple_mm {
                    continue;
                }
                bracketed = true;
                if width > 1.7 * pitch {
                    self.gap_count += 1;
                    self.max_gap_relief_mm =
                        Some(self.max_gap_relief_mm.map_or(relief, |h| h.max(relief)));
                    self.gap_length_mm += width;
                    self.largest_gap_mm = Some(self.largest_gap_mm.map_or(width, |d| d.max(width)));
                } else {
                    self.bracketed_length_mm += width;
                    self.relief_mm.push(relief);
                }
            }
        }
        self.bracketed_transects += usize::from(bracketed);
    }
}

/// Keep turning points confirmed by a rise or fall larger than one ripple.
fn valleys(heights: &[f64], ripple_mm: f64) -> Vec<usize> {
    let mut lows = Vec::new();
    let mut finding_valley = true;
    let mut extreme = 0;
    for (index, &height) in heights.iter().enumerate().skip(1) {
        if finding_valley {
            if height < heights[extreme] {
                extreme = index;
            } else if height - heights[extreme] >= ripple_mm {
                if extreme > 0 {
                    lows.push(extreme);
                }
                finding_valley = false;
                extreme = index;
            }
        } else if height > heights[extreme] {
            extreme = index;
        } else if heights[extreme] - height >= ripple_mm {
            finding_valley = true;
            extreme = index;
        }
    }
    lows
}

#[cfg(test)]
mod tests {
    use super::*;

    const PITCH: f64 = 0.35;
    const RADIUS: f64 = 3.0;

    fn plane(allowance: f64, missing_row: bool) -> Value {
        let rows: Vec<_> = (-14..=14)
            .filter(|&row| !missing_row || row != 0)
            .map(|row| {
                let y = f64::from(row) * PITCH;
                ([-5.0, y, allowance], [5.0, y, allowance])
            })
            .collect();
        measure(&rows, RADIUS, PITCH, 0.01, |_, _| (0.0, 1.0), 0.005)
    }

    #[test]
    fn planar_relief_matches_ball_geometry_and_ignores_uniform_allowance() {
        let expected = RADIUS - (RADIUS * RADIUS - (PITCH / 2.0).powi(2)).sqrt();
        let baseline = plane(0.0, false);
        let raised = plane(0.02, false);
        for metric in ["p95_mm", "max_mm"] {
            let plain = baseline[metric].as_f64().unwrap();
            assert!((plain - expected).abs() < 0.00025);
            assert!((plain - raised[metric].as_f64().unwrap()).abs() < 1e-12);
        }
        assert_eq!(baseline["coverage"], 1.0);
        assert_eq!(baseline["bracketed_transects"], STATIONS);
    }

    #[test]
    fn missing_row_is_counted_as_a_gap_and_excluded_from_relief() {
        let baseline = plane(0.0, false);
        let missing = plane(0.0, true);
        assert_eq!(missing["gap_count"], STATIONS);
        assert!(missing["coverage"].as_f64().unwrap() < 1.0);
        assert_eq!(missing["max_mm"], baseline["max_mm"]);
    }

    #[test]
    fn only_cross_feed_traces_measure_the_crest_of_parallel_rows() {
        let rows: Vec<_> = (-14..=14)
            .map(|row| {
                let x = f64::from(row) * PITCH;
                ([x, -5., 0.], [x, 5., 0.])
            })
            .collect();
        let trace = |axis| {
            measure_axes(
                &rows,
                RADIUS,
                PITCH,
                0.01,
                |_, _| (0., 1.),
                0.005,
                axis..axis + 1,
            )
        };
        assert_eq!(trace(0)["bracketed_transects"], STATIONS);
        assert_eq!(trace(1)["count"], 0);
        assert_eq!(trace(0)["max_mm"], plane(0., false)["max_mm"]);
    }

    #[test]
    fn no_bracket_yields_no_relief_statistic() {
        let empty = measure(&[], RADIUS, PITCH, 0.01, |_, _| (0.0, 1.0), 0.01);
        assert_eq!(empty["count"], 0);
        assert_eq!(empty["sweep_coverage"], 0.0);
        assert!(empty["coverage"].is_null());
        assert!(empty["p95_mm"].is_null());
        assert!(empty["max_mm"].is_null());
    }
}
