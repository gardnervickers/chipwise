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
//!
//! A pass whose contact sits above both neighbours by more than its cusp
//! depth still cuts, but leaves no confirmed valley and widens the bracket
//! around it. So a wide bracket is not a gap when other passes cut inside it,
//! each removing at least a ripple, at stations no more than 1.7 pitches
//! apart. Such a bracket keeps its width and relief and counts as recovered.
//! A row that cuts nothing leaves no evidence, and a near-tangent touch
//! removes less than a ripple.

use serde_json::{Value, json};

use super::envelope::{Envelope, Pose};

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
    recovered_count: usize,
    max_recovered_relief_mm: Option<f64>,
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
    let cuts = Cuts {
        tree: Envelope::new(segments),
        passes: Passes::new(segments),
        radius,
    };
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
                let profile: Vec<_> = (0..samples_per_trace)
                    .map(|index| {
                        let mut xy = [fixed; 2];
                        xy[across] = index as f64 * step - TRACE_EXTENT_MM;
                        let (z, owner) = cuts.tree.owner(xy, radius);
                        let (nominal_z, normal_z) = design(xy[0], xy[1]);
                        Sample {
                            xy,
                            z,
                            normal_z,
                            error: (z - nominal_z) * normal_z,
                            owner,
                        }
                    })
                    .collect();
                observations.record(&profile, across, pitch, step, ripple_mm, &cuts);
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
        "recovered_count": observations.recovered_count,
        "max_recovered_relief_mm": observations.max_recovered_relief_mm,
        "sampled_transects": observations.sampled_transects,
        "bracketed_transects": observations.bracketed_transects,
        "sample_step_mm": actual_step,
        "ripple_threshold_mm": valid.then_some(ripple_mm),
    })
}

struct Sample {
    xy: [f64; 2],
    z: f64,
    normal_z: f64,
    error: f64,
    owner: Option<Pose>,
}

// Decoded chords in motion order, numbered by unbroken stretch of motion
// with the plan length travelled before each one.
struct Passes<'a> {
    segments: &'a [Segment],
    stretch: Vec<usize>,
    travelled: Vec<f64>,
}

impl<'a> Passes<'a> {
    fn new(segments: &'a [Segment]) -> Self {
        let (mut stretch, mut travelled) = (Vec::new(), Vec::new());
        let (mut id, mut length) = (0, 0.);
        for (i, &(a, b)) in segments.iter().enumerate() {
            // Decoded consecutive moves share endpoints up to rounding.
            if i > 0 && (0..3).any(|k| (segments[i - 1].1[k] - a[k]).abs() > 1e-6) {
                id += 1;
            }
            stretch.push(id);
            travelled.push(length);
            length += (b[0] - a[0]).hypot(b[1] - a[1]);
        }
        Self {
            segments,
            stretch,
            travelled,
        }
    }

    fn locate(&self, (i, t): Pose) -> (usize, f64, [f64; 2]) {
        let (a, b) = self.segments[i];
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let xy = [a[0] + t * dx, a[1] + t * dy];
        (self.stretch[i], self.travelled[i] + t * dx.hypot(dy), xy)
    }

    // Two poses belong to one pass when unbroken motion joins them along at
    // most twice their straight distance, that is without turning back. Rows
    // joined at their ends fail this inside the traces: the path between
    // them is at least the row spacing plus twice the 0.5 mm or more from a
    // trace to the part edge, so it exceeds twice the spacing for any rows
    // under 1 mm apart, and wider rows are gaps whatever this decides.
    fn same(&self, p: Pose, q: Pose) -> bool {
        let ((sp, lp, xp), (sq, lq, xq)) = (self.locate(p), self.locate(q));
        sp == sq && (lp - lq).abs() <= 2. * (xp[0] - xq[0]).hypot(xp[1] - xq[1]) + 1e-9
    }

    // Rows crossing a trace at angle θ lie s/sin θ apart along it. Below
    // sin θ = 1/1.7 even a full raster spans a gap, so such a pass is no
    // evidence of spacing. This keeps feed-aligned traces as they were.
    fn crosses(&self, (i, _): Pose, across: usize) -> bool {
        let (a, b) = self.segments[i];
        let d = [b[0] - a[0], b[1] - a[1]];
        let length = d[0].hypot(d[1]);
        length > 0. && 1.7 * d[1 - across].abs() >= length
    }
}

struct Cuts<'a> {
    tree: Envelope<'a>,
    passes: Passes<'a>,
    radius: f64,
}

impl Cuts<'_> {
    // Normal depth the owning pass removes here below every other pass.
    fn removal(&self, sample: &Sample, owner: Pose) -> f64 {
        let skip = |pose| self.passes.same(owner, pose);
        let (without, _) = self
            .tree
            .excluding(sample.xy, self.radius, f64::INFINITY, &skip);
        (without - sample.z) * sample.normal_z
    }

    // Find each crossing pass other than the two bounding the bracket that
    // cuts its interior, and keep the sample where it removes the most. The
    // bracket is covered when the passes removing at least a ripple there
    // leave stations, with both ends, no farther apart than `limit` samples.
    fn covered(&self, bracket: &[Sample], across: usize, limit: f64, ripple_mm: f64) -> bool {
        let last = bracket.len() - 1;
        let ends: Vec<Pose> = [bracket[0].owner, bracket[last].owner]
            .into_iter()
            .flatten()
            .collect();
        let mut stations = vec![0];
        let mut piece: Option<(Pose, f64, usize)> = None;
        for (index, sample) in bracket.iter().enumerate().take(last).skip(1) {
            let owner = sample.owner.filter(|&owner| {
                self.passes.crosses(owner, across)
                    && !ends.iter().any(|&end| self.passes.same(end, owner))
            });
            if let Some((first, removal, at)) = piece
                && owner.is_none_or(|owner| !self.passes.same(first, owner))
            {
                if removal >= ripple_mm {
                    stations.push(at);
                }
                piece = None;
            }
            if let Some(owner) = owner {
                let removal = self.removal(sample, owner);
                match &mut piece {
                    Some((_, best, at)) if removal > *best => (*best, *at) = (removal, index),
                    Some(_) => {}
                    None => piece = Some((owner, removal, index)),
                }
            }
        }
        if let Some((_, removal, at)) = piece
            && removal >= ripple_mm
        {
            stations.push(at);
        }
        stations.push(last);
        stations.windows(2).all(|w| (w[1] - w[0]) as f64 <= limit)
    }
}

impl Observations {
    fn record(
        &mut self,
        profile: &[Sample],
        across: usize,
        pitch: f64,
        step: f64,
        ripple_mm: f64,
        cuts: &Cuts<'_>,
    ) {
        self.sampled_transects += 1;
        self.uncovered_samples += profile.iter().filter(|s| !s.error.is_finite()).count();
        let mut bracketed = false;
        for run in profile.split(|s| !s.error.is_finite()) {
            let swept: Vec<f64> = run.iter().map(|s| s.error).collect();
            for pair in valleys(&swept, ripple_mm).windows(2) {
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
                let wide = width > 1.7 * pitch;
                let limit = 1.7 * pitch / step;
                if wide && !cuts.covered(&run[low..=high], across, limit, ripple_mm) {
                    self.gap_count += 1;
                    self.max_gap_relief_mm =
                        Some(self.max_gap_relief_mm.map_or(relief, |h| h.max(relief)));
                    self.gap_length_mm += width;
                    self.largest_gap_mm = Some(self.largest_gap_mm.map_or(width, |d| d.max(width)));
                } else {
                    self.bracketed_length_mm += width;
                    self.relief_mm.push(relief);
                    if wide {
                        self.recovered_count += 1;
                        self.max_recovered_relief_mm = Some(
                            self.max_recovered_relief_mm
                                .map_or(relief, |h| h.max(relief)),
                        );
                    }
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

    // Rows a third of a millimetre apart, guided to contacts on the cubic
    // z = a·y³ + b·y and lifted by the row-to-row normal offsets measured on
    // the #530 inflection finish. On the concave side the cusp between rows
    // is shallower than these differences, so some rows have no local minimum.
    // A row lifted by `stray` mm can be added halfway between rows 24 and 25.
    fn lifted_cubic_rows(
        (a, b): (f64, f64),
        shift: f64,
        step: f64,
        skipped: &[usize],
        stray: Option<f64>,
    ) -> Value {
        const LIFT_MM: [f64; 4] = [-0.0031, 0., 0.0061, 0.0023];
        let row = |k: f64, lift: f64| {
            let y = -5. + shift + k / 3.;
            let slope = 3. * a * y * y + b;
            let n = 1. / slope.hypot(1.);
            let cy = y - RADIUS * slope * n;
            let bottom = a * y.powi(3) + b * y + RADIUS * (n - 1.) + lift;
            ([-5., cy, bottom], [5., cy, bottom])
        };
        let rows: Vec<_> = (0..=30)
            .filter(|k| !skipped.contains(k))
            .map(|k| row(k as f64, LIFT_MM[k % 4]))
            .chain(stray.map(|lift| row(24.5, lift)))
            .collect();
        let target = 0.01;
        let pitch = 2. * (target * (2. * RADIUS - target)).sqrt();
        let design = |_, y: f64| (a * y.powi(3) + b * y, 1. / (3. * a * y * y + b).hypot(1.));
        measure(&rows, RADIUS, pitch, target, design, step)
    }

    #[test]
    fn rows_riding_above_their_neighbours_are_not_gaps_but_skipped_rows_are() {
        // The reported inflection, then another inflection with shifted rows
        // and sampling. Removing two adjacent concave-side rows is the
        // uncovered control at the same target; a row far above the envelope
        // between them cuts nothing and cannot hide it.
        let reported = (0.009, -0.135);
        for (curve, shift, step) in [(reported, 0., 0.005), ((0.012, -0.1), 0.11, 0.0037)] {
            let lifted = lifted_cubic_rows(curve, shift, step, &[], None);
            assert_eq!(lifted["gap_count"], 0);
            assert_eq!(lifted["coverage"], 1.0);
            let max = lifted["max_mm"].as_f64().unwrap();
            assert!(max < 0.01);
            if let Some(recovered) = lifted["max_recovered_relief_mm"].as_f64() {
                assert!(max >= recovered);
            }
            if curve == reported {
                // Each cross-feed trace merges the rows near y = 3.7 and 4.0.
                assert_eq!(lifted["recovered_count"], STATIONS);
            }
            for stray in [None, Some(0.2)] {
                let skipped = lifted_cubic_rows(curve, shift, step, &[24, 25], stray);
                assert_eq!(skipped["gap_count"], STATIONS);
                assert_eq!(skipped["recovered_count"], 0);
                assert!(skipped["coverage"].as_f64().unwrap() < 1.);
            }
        }
    }

    #[test]
    fn one_pass_runs_on_through_its_vertices_but_not_round_a_row_end() {
        // One row in two chords, a step-over at x = 5, and the return row.
        let zigzag = [
            ([-5., 0., 0.], [0., 0., 0.01]),
            ([0., 0., 0.01], [5., 0., 0.]),
            ([5., 0., 0.], [5., PITCH, 0.]),
            ([5., PITCH, 0.], [-5., PITCH, 0.]),
        ];
        let passes = Passes::new(&zigzag);
        assert!(passes.same((0, 1.), (1, 0.)));
        assert!(passes.same((0, 0.9), (1, 0.1)));
        assert!(!passes.same((1, 0.), (3, 0.5)));
        assert!(!passes.same((0, 0.9), (3, 0.6)));
        // The rows cross a trace along y, but run along one along x.
        assert!(passes.crosses((3, 0.5), 1));
        assert!(!passes.crosses((3, 0.5), 0));
        // A break in the motion separates passes even when they touch.
        let broken = [zigzag[0], ([0., 0., 0.02], [5., 0., 0.])];
        assert!(!Passes::new(&broken).same((0, 1.), (1, 0.)));
    }

    #[test]
    fn a_pass_must_remove_a_ripple_to_recover_a_skipped_row() {
        // Rows at ±0.35 leave this crest where row 0 is missing.
        let crest = RADIUS - (RADIUS * RADIUS - PITCH * PITCH).sqrt();
        let with_row_at = |z: f64| {
            let rows: Vec<_> = (-14..=14)
                .map(|row| {
                    let (y, z) = (f64::from(row) * PITCH, if row == 0 { z } else { 0. });
                    ([-5.0, y, z], [5.0, y, z])
                })
                .collect();
            measure(&rows, RADIUS, PITCH, 0.01, |_, _| (0.0, 1.0), 0.005)
        };
        // Tangent to within 0.1 µm, below the 0.5 µm ripple: still a gap.
        let tangent = with_row_at(crest - 0.0001);
        assert_eq!(tangent["gap_count"], STATIONS);
        assert_eq!(tangent["recovered_count"], 0);
        let missed = tangent["max_gap_relief_mm"].as_f64().unwrap();
        assert!((missed - crest).abs() < 0.0002);
        // Cutting 2 µm off the crest recovers the bracket but keeps its
        // relief, so the statistic still shows the missed row.
        let grazing = with_row_at(crest - 0.002);
        assert_eq!(grazing["gap_count"], 0);
        assert_eq!(grazing["recovered_count"], STATIONS);
        let recovered = grazing["max_recovered_relief_mm"].as_f64().unwrap();
        assert!((recovered - (crest - 0.002)).abs() < 0.0002);
        assert_eq!(grazing["max_mm"].as_f64().unwrap(), recovered);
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
