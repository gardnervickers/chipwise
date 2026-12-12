//! Independent capsule and circular-arc oracles for chronological engagement.
mod support;

use chipwise_geom::{Curve3, Point2, Point3, Unit3, Vec3};
use chipwise_stockview::{
    BandResolution, CommitOptions, DexelStock, EngagementDensity, EngagementSample, Pose,
    StockBlank, measure::Engage,
};
use chipwise_toolpath::{Feed, InterpRule, MoveKind, PoseSample, Span};
use std::{
    f64::consts::{FRAC_PI_2, PI, TAU},
    hint::black_box,
    time::Instant,
};
use support::*;

const RADIUS: f64 = 2.0;
const SCAN: usize = 720;
const SECTORS: usize = 144;
const DENSITY: EngagementDensity = EngagementDensity {
    angular_samples: SECTORS,
    axial_step_mm: 1.0,
    path_step_mm: None,
};

fn blank(pitch: f64) -> DexelStock {
    DexelStock::new(
        StockBlank::Box(bounds(p(-14.0, -14.0, -3.0), p(14.0, 14.0, 1.0))),
        settings(pitch),
    )
    .unwrap()
}

fn polyline(count: usize, at: impl Fn(f64) -> Point3) -> Vec<Point3> {
    (0..=count).map(|i| at(i as f64 / count as f64)).collect()
}

fn circle(angle: f64) -> Point3 {
    let (s, c) = angle.sin_cos();
    p(6.0 * c, 6.0 * s, 0.0)
}

#[derive(Clone, Copy)]
struct Capsule {
    a: Point2,
    delta: Point2,
    inv_len2: f64,
}

impl Capsule {
    fn new(a: Point3, b: Point3) -> Self {
        let a = a.truncate();
        let delta = b.truncate() - a;
        Self {
            a,
            delta,
            inv_len2: delta.length_squared().recip(),
        }
    }

    fn distance2(self, p: Point2) -> f64 {
        let v = p - self.a;
        let t = (v.dot(self.delta) * self.inv_len2).clamp(0.0, 1.0);
        (v - t * self.delta).length_squared()
    }
}

fn capsules(points: &[Point3]) -> Vec<Capsule> {
    points
        .windows(2)
        .map(|w| Capsule::new(w[0], w[1]))
        .collect()
}

fn wobble(i: usize) -> Unit3 {
    axis(p(0.0, 0.001 * (i as f64 * 0.1).sin(), 1.0))
}

fn simultaneous(nodes: &[Point3]) -> Span {
    Span::Simultaneous {
        samples: nodes
            .iter()
            .enumerate()
            .map(|(i, &tip)| PoseSample {
                tip,
                axis: wobble(i),
                kind: MoveKind::Cut,
                feed: Feed::PerMinute(600.0),
                contact: None,
                tag: Default::default(),
            })
            .collect(),
        rule: InterpRule::TipLinearAxisSlerp,
    }
}

fn ring_angle(sample: &EngagementSample) -> f64 {
    let ring = sample
        .engagement
        .bands
        .iter()
        .find(|ring| ring.sample_z_mm == 0.5)
        .unwrap();
    assert_eq!(ring.resolution, BandResolution::Resolved);
    let angle: f64 = ring.angles.iter().map(|a| a.end_rad - a.start_rad).sum();
    if angle > 0.0 {
        assert!(!sample.engagement.summary_uses_unresolved);
        check(sample.engagement.max_angle_rad, angle, 1e-10);
    }
    angle
}

#[derive(Clone, Copy, Default)]
struct ErrorStats {
    signed: f64,
    absolute: f64,
    worst: f64,
    worst_under: f64,
    count: usize,
}

impl ErrorStats {
    fn add(&mut self, actual: f64, expected: f64) {
        let error = actual - expected;
        self.signed += error;
        self.absolute += error.abs();
        self.worst = self.worst.max(error.abs());
        self.worst_under = self.worst_under.max(-error);
        self.count += 1;
    }

    fn mean(self) -> f64 {
        self.signed / self.count as f64
    }

    fn mean_abs(self) -> f64 {
        self.absolute / self.count as f64
    }
}

struct Oracle {
    stencil: Vec<(f64, f64)>,
    projection: f64,
}

impl Oracle {
    fn new(pitch: f64) -> Self {
        Self {
            stencil: (0..SCAN)
                .map(|i| (-FRAC_PI_2 + PI * (i as f64 + 0.5) / SCAN as f64).sin_cos())
                .collect(),
            projection: pitch / 2.0_f64.sqrt(),
        }
    }

    // Compare against planar capsule distance, then separately against erosion
    // and dilation by the maximal dexel projection. The 0.5 mm ring is above
    // every preceding floor and below the blank top, including the tiny wobble.
    fn evaluate(
        &self,
        tip: Point3,
        heading: Vec3,
        new_axis: Unit3,
        previous_distance: impl Fn(Point2, f64) -> f64,
        motion_error: f64,
    ) -> [f64; 3] {
        let forward = heading.normalize();
        let left = new_axis.get().cross(forward).normalize();
        let pitch_error = self.projection + motion_error;
        let mut counts = [0; 3];
        let footprint = RADIUS * RADIUS;
        let inner = (RADIUS - pitch_error).powi(2);
        let outer = (RADIUS + pitch_error).powi(2);
        for &(sin, cos) in &self.stencil {
            let probe = tip + new_axis.get() * 0.5 + RADIUS * (cos * forward + sin * left);
            let d2 = previous_distance(probe.truncate(), inner);
            counts[0] += usize::from(d2 > outer);
            counts[1] += usize::from(d2 >= footprint - 4e-9);
            counts[2] += usize::from(d2 >= inner);
        }
        counts.map(|n| PI * n as f64 / SCAN as f64)
    }

    fn check_sample(
        &self,
        case: &str,
        sample: usize,
        actual: f64,
        [lower, expected, upper]: [f64; 3],
        motion_error: f64,
    ) {
        let quadrature = 2.0 * TAU / SECTORS as f64 + 2.0 * PI / SCAN as f64;
        assert!(
            actual >= lower - quadrature && actual <= upper + quadrature,
            "{case} sample {sample}: {:.2}° outside [{:.2}°, {:.2}°] ±{:.2}°",
            actual.to_degrees(),
            lower.to_degrees(),
            upper.to_degrees(),
            quadrature.to_degrees(),
        );
        // A circle crossing a straight wall moves by at most acos(1-e/r)
        // per edge for a normal shift e, with the largest change at tangency.
        // Cap the broad spatial envelope for these coupon contours at twice
        // that change, so projection ambiguity near the live front cannot
        // excuse the missing sector on an entire fine chord.
        let cap = (1.0 - (self.projection + motion_error) / RADIUS).acos();
        assert!(
            (actual - expected).abs() <= 2.0 * cap + quadrature,
            "{case} sample {sample}: {:.2}° vs {:.2}°",
            actual.to_degrees(),
            expected.to_degrees(),
        );
    }

    fn check_mean(&self, case: &str, stats: ErrorStats, motion_error: f64) {
        let cap = (1.0 - (self.projection + motion_error) / RADIUS).acos();
        // These coupons also have a signed-bias budget of half one
        // projection-shifted edge, plus one sector for quadrature.
        let limit = 0.5 * cap + TAU / SECTORS as f64;
        assert!(
            stats.mean().abs() <= limit,
            "{case} mean signed error {:.2}° exceeds {:.2}° (mean abs {:.2}°, worst {:.2}°)",
            stats.mean().to_degrees(),
            limit.to_degrees(),
            stats.mean_abs().to_degrees(),
            stats.worst.to_degrees(),
        );
    }
}

fn compare_polyline(
    case: &str,
    pitch: f64,
    nodes: &[Point3],
    samples: &[EngagementSample],
    prefix: &[Capsule],
    skipped_moves: usize,
    wobbling: bool,
) -> ErrorStats {
    let sweep = capsules(nodes);
    let oracle = Oracle::new(pitch);
    // A 1 mrad axis swing changes the radial footprint at the tested height by
    // less than 0.001 mm. Use a 0.006 mm allowance including projection into the
    // tilted ring and the angular error of the flat-side velocity.
    let motion_error = if wobbling { 0.006 } else { 0.0 };
    let mut stats = ErrorStats::default();
    for sample in samples {
        let i = skipped_moves + sample.lowered_move;
        let tip = nodes[i].lerp(nodes[i + 1], 0.5);
        assert!(sample.pose.tip.distance(tip) < 1e-10);
        let tool_axis = if wobbling {
            axis(wobble(i).get() + wobble(i + 1).get())
        } else {
            Unit3::Z
        };
        assert!(sample.pose.axis.get().distance(tool_axis.get()) < 1e-9);
        let heading = nodes[i + 1] - nodes[i];
        // Drop old capsules whose AABB-independent centreline distance from
        // the current tool centre exceeds both radii plus the projection bound.
        let reach2 = (2.0 * RADIUS + oracle.projection + motion_error + 0.01).powi(2);
        let nearby: Vec<_> = prefix
            .iter()
            .chain(&sweep[..i])
            .rev()
            .copied()
            .filter(|cut| cut.distance2(tip.truncate()) <= reach2)
            .collect();
        let reference = oracle.evaluate(
            tip,
            heading,
            tool_axis,
            |point, inner| {
                let mut closest = f64::INFINITY;
                for cut in &nearby {
                    closest = closest.min(cut.distance2(point));
                    if closest < inner {
                        break;
                    }
                }
                closest
            },
            motion_error,
        );
        let actual = ring_angle(sample);
        oracle.check_sample(case, i, actual, reference, motion_error);
        stats.add(actual, reference[1]);
    }
    assert!(!samples.is_empty());
    oracle.check_mean(case, stats, motion_error);
    stats
}

fn run_polyline(
    case: &str,
    pitch: f64,
    nodes: &[Point3],
    preceding_slot: Option<[Point3; 2]>,
    wobbling: bool,
) {
    let tool = flat(RADIUS, 6.0);
    let tools = table(&[("t", tool)]);
    let mut stock = blank(pitch);
    let mut prefix = Vec::new();
    if let Some(points) = preceding_slot {
        stock = commit(
            &stock,
            &path("prior slot", "t", vec![lines(Unit3::Z, &points)]),
            &tools,
        );
        prefix = capsules(&points);
    }
    let job = path(
        case,
        "t",
        vec![if wobbling {
            simultaneous(nodes)
        } else {
            lines(Unit3::Z, nodes)
        }],
    );
    let (_, samples) = stock
        .commit_with_engagement(&job, &tools, CommitOptions::default(), DENSITY)
        .unwrap();
    assert_eq!(samples.len(), nodes.len() - 1);
    compare_polyline(case, pitch, nodes, &samples, &prefix, 0, wobbling);
}

#[test]
fn curved_polylines_side_cut_trochoid_and_raster_follow_the_swept_capsules() {
    for pitch in [0.2, 0.1] {
        for count in [20, 60, 200, 600] {
            let nodes = polyline(count, |u| circle(4.0 * u));
            run_polyline("radius 6 slot", pitch, &nodes, None, false);
        }
        let side_cut = polyline(400, |u| {
            p(-10.0 + 20.0 * u, 3.0 + 0.2 * (20.0 * u).sin(), 0.0)
        });
        run_polyline(
            "wavy neighboring slot",
            pitch,
            &side_cut,
            Some([p(-13.0, 0.0, -0.5), p(13.0, 0.0, -0.5)]),
            false,
        );
        let trochoid = polyline(1200, |u| {
            let (s, c) = (12.0 * TAU * u).sin_cos();
            p(-6.0 + 6.0 * u + 2.0 * c, 2.0 * s, 0.0)
        });
        run_polyline("trochoid", pitch, &trochoid, None, false);
        let simultaneous = polyline(200, |u| p(-10.0 + 20.0 * u, 0.0, 0.0));
        run_polyline("1 mrad axis wobble", pitch, &simultaneous, None, true);
        let raster = raster(p(-10.0, -5.0, 0.0), p(20.0, 0.0, 0.0), p(0.0, 5.0, 0.0), 5);
        let nodes = subdivide(&raster, 0.5);
        run_polyline("raster 1 mm stepover", pitch, &nodes, None, false);
    }
}

fn subdivide(points: &[Point3], max_len: f64) -> Vec<Point3> {
    let mut result = vec![points[0]];
    for pair in points.windows(2) {
        let count = (pair[0].distance(pair[1]) / max_len).ceil() as usize;
        result.extend((1..=count).map(|i| pair[0].lerp(pair[1], i as f64 / count as f64)));
    }
    result
}

#[test]
fn corner_reversal_rapid_and_commit_boundaries_keep_real_removals() {
    let tool = flat(RADIUS, 6.0);
    let tools = table(&[("t", tool)]);
    for pitch in [0.2, 0.1] {
        let nodes = subdivide(&[p(-6.0, 0.0, 0.0), Point3::ZERO, p(0.0, 6.0, 0.0)], 0.12);
        let corner = nodes.iter().position(|&p| p == Point3::ZERO).unwrap();
        let stock = blank(pitch);
        let job = path(
            "90 degree corner across spans",
            "t",
            vec![
                lines(Unit3::Z, &nodes[..=corner]),
                lines(Unit3::Z, &nodes[corner..]),
            ],
        );
        let (_, samples) = stock
            .commit_with_engagement(&job, &tools, CommitOptions::default(), DENSITY)
            .unwrap();
        compare_polyline("90 degree corner", pitch, &nodes, &samples, &[], 0, false);

        let arc = polyline(600, |u| circle(4.0 * u));
        let split = 180;
        let preceding = commit(
            &stock,
            &path("arc prefix", "t", vec![lines(Unit3::Z, &arc[..=split])]),
            &tools,
        );
        let (_, samples) = preceding
            .commit_with_engagement(
                &path("arc suffix", "t", vec![lines(Unit3::Z, &arc[split..])]),
                &tools,
                CommitOptions::default(),
                DENSITY,
            )
            .unwrap();
        compare_polyline(
            "arc continued across commit",
            pitch,
            &arc,
            &samples,
            &[],
            split,
            false,
        );

        let outbound = [p(-6.0, 0.0, 0.0), p(6.0, 0.0, 0.0)];
        let back = subdivide(&[outbound[1], outbound[0]], 0.12);
        // A rapid that hit stock still subtracts from the predecessor state.
        // Replay both ways to exercise the trim at the reversal and the
        // separate commit's timestamped history.
        let rapid_out = Span::ConstantAxis {
            axis: Unit3::Z,
            moves: vec![movement(outbound[0], outbound[1], MoveKind::Rapid, 600.0)],
        };
        let same_job = path(
            "rapid then reverse",
            "t",
            vec![rapid_out.clone(), lines(Unit3::Z, &back)],
        );
        let (_, together) = stock
            .commit_with_engagement(&same_job, &tools, CommitOptions::default(), DENSITY)
            .unwrap();
        let after_rapid = commit(&stock, &path("rapid", "t", vec![rapid_out]), &tools);
        assert!(!after_rapid.last_commit().unwrap().collisions.is_empty());
        let (_, separate) = after_rapid
            .commit_with_engagement(
                &path("reverse", "t", vec![lines(Unit3::Z, &back)]),
                &tools,
                CommitOptions::default(),
                DENSITY,
            )
            .unwrap();
        assert_eq!(together.len(), back.len() - 1);
        assert_eq!(separate.len(), back.len() - 1);
        for sample in together.iter().chain(&separate) {
            assert!(
                ring_angle(sample) < 2.0 * TAU / SECTORS as f64,
                "{sample:?}"
            );
        }
    }
}

#[test]
fn canonical_arc_matches_the_continuous_circle() {
    let tool = flat(RADIUS, 6.0);
    let tools = table(&[("t", tool)]);
    let mut arc = cut(circle(0.0), circle(4.0));
    arc.curve =
        Curve3::arc_from_center(circle(0.0), circle(4.0), Point3::ZERO, Unit3::Z, 1e-9).unwrap();
    let job = path(
        "canonical arc",
        "t",
        vec![Span::ConstantAxis {
            axis: Unit3::Z,
            moves: vec![arc],
        }],
    );
    for pitch in [0.2, 0.1] {
        let (candidate, samples) = blank(pitch)
            .commit_with_engagement(&job, &tools, CommitOptions::default(), DENSITY)
            .unwrap();
        let motion_error = candidate.last_commit().unwrap().chord_bound_mm;
        let oracle = Oracle::new(pitch);
        let mut stats = ErrorStats::default();
        for sample in &samples {
            let point = sample.pose.tip;
            let angle = point.y.atan2(point.x).rem_euclid(TAU);
            let exact_tip = circle(angle);
            assert!(point.distance(exact_tip) <= motion_error + 1e-10);
            let tangent = Unit3::Z.get().cross(exact_tip);
            let reference = oracle.evaluate(
                exact_tip,
                tangent,
                Unit3::Z,
                |probe, _| {
                    let t = probe.y.atan2(probe.x).rem_euclid(TAU);
                    if t <= angle {
                        (probe.length() - 6.0).powi(2)
                    } else {
                        probe
                            .distance_squared(circle(0.0).truncate())
                            .min(probe.distance_squared(exact_tip.truncate()))
                    }
                },
                motion_error,
            );
            let actual = ring_angle(sample);
            oracle.check_sample(
                "canonical arc",
                sample.lowered_move,
                actual,
                reference,
                motion_error,
            );
            stats.add(actual, reference[1]);
        }
        oracle.check_mean("canonical arc", stats, motion_error);
    }
}

#[test]
fn grazing_bands_cannot_mask_the_wall_or_erase_a_thin_cut() {
    let rougher = flat(3.0, 4.0);
    let cutter = flat(RADIUS, 5.0);
    let tools = table(&[("rougher", rougher), ("finisher", cutter.clone())]);
    let prior = path(
        "neighbor at same floor",
        "rougher",
        vec![lines(
            Unit3::Z,
            &[p(-12.0, -1.75, 0.0), p(16.0, -1.75, 0.0)],
        )],
    );
    let wall = path(
        "side cut",
        "finisher",
        vec![lines(Unit3::Z, &[p(-4.0, 0.0, 0.0), p(6.0, 0.0, 0.0)])],
    );
    let pose = Pose {
        tip: Point3::ZERO,
        axis: Unit3::Z,
    };
    let wall_angle = (1.25_f64 / RADIUS).acos();
    for pitch in [0.4, 0.2, 0.1] {
        let spacing = pitch / 2.0_f64.sqrt();
        let stock = DexelStock::new(
            StockBlank::Box(bounds(p(-8.0, -6.0, -2.0), p(12.0, 6.0, 1.03))),
            settings(pitch),
        )
        .unwrap();
        let prior_stock = commit(&stock, &prior, &tools);
        for density in [
            EngagementDensity::default(),
            EngagementDensity {
                angular_samples: 144,
                axial_step_mm: 0.05,
                path_step_mm: None,
            },
        ] {
            let static_wall = prior_stock
                .engagement(cutter.cutter().profile(), pose, Unit3::X, density)
                .unwrap();
            let (_, chronological) = prior_stock
                .commit_with_engagement(&wall, &tools, CommitOptions::default(), density)
                .unwrap();
            for (source, result) in [
                ("static", &static_wall),
                ("replay", &chronological[0].engagement),
            ] {
                assert!(
                    !result.summary_uses_unresolved,
                    "{source} h={pitch}, density={density:?}"
                );
                assert!(
                    (result.max_angle_rad - wall_angle).abs() <= (spacing / 1.4 + 0.07),
                    "h={pitch}, density={density:?}, angle={}",
                    result.max_angle_rad.to_degrees()
                );
                assert!((result.ae_mm.unwrap() - 0.75).abs() <= spacing + 0.12);
                // The prior floor is at the tip. The part of this ring
                // facing the wall is backed by solid stock. The remaining
                // sectors are clear and cannot invalidate that contact.
                if source == "replay" {
                    let tip = result.bands.iter().find(|b| b.sample_z_mm > 0.0).unwrap();
                    assert!(!tip.angles.is_empty());
                    assert_eq!(tip.resolution, BandResolution::Resolved);
                    assert!(
                        result
                            .bands
                            .iter()
                            .filter(|b| !b.angles.is_empty())
                            .all(|b| b.resolution == BandResolution::Resolved)
                    );
                }
                assert!(
                    result
                        .bands
                        .iter()
                        .any(|band| band.resolution == BandResolution::Resolved
                            && !band.angles.is_empty())
                );
            }
        }

        // A previous floor partway up the cutter changes the actual radial
        // immersion. Below it the whole slot is real stock, including bands
        // with adequate axial separation from both floors.
        let old_floor = 0.75;
        let elevated = path(
            "elevated prior floor",
            "rougher",
            vec![lines(
                Unit3::Z,
                &[p(-12.0, -1.75, old_floor), p(16.0, -1.75, old_floor)],
            )],
        );
        let elevated = commit(&stock, &elevated, &tools);
        let dense = EngagementDensity {
            angular_samples: 144,
            axial_step_mm: 0.05,
            path_step_mm: None,
        };
        let result = elevated
            .engagement(cutter.cutter().profile(), pose, Unit3::X, dense)
            .unwrap();
        assert!(!result.summary_uses_unresolved);
        assert!(result.max_angle_rad > PI - 0.05);
        assert!(result.bands.iter().any(|band| {
            band.sample_z_mm > spacing
                && band.sample_z_mm < old_floor - spacing
                && band.resolution == BandResolution::Resolved
                && band
                    .angles
                    .iter()
                    .map(|a| a.end_rad - a.start_rad)
                    .sum::<f64>()
                    > PI - 0.05
        }));
        // Only sectors still engaged at the probe height count. Static
        // dexel projection can shift the observed floor by up to spacing.
        // Chronological probes test the swept envelope directly.
        let (_, samples) = elevated
            .commit_with_engagement(&wall, &tools, CommitOptions::default(), dense)
            .unwrap();
        assert!(result.bands.iter().any(|band| {
            (band.sample_z_mm - old_floor).abs() < dense.axial_step_mm + spacing
                && band.resolution == BandResolution::Unresolved
                && !band.angles.is_empty()
        }));
        let bands = &samples[0].engagement.bands;
        let span = |z: f64| {
            let band = bands
                .iter()
                .find(|band| (band.sample_z_mm - z).abs() < 1e-6)
                .unwrap();
            assert_eq!(band.resolution, BandResolution::Resolved);
            band.angles
                .iter()
                .map(|a| a.end_rad - a.start_rad)
                .sum::<f64>()
        };
        let half_step = dense.axial_step_mm / 2.;
        assert!(span(old_floor - half_step) > PI - 0.05);
        assert!((0.0..PI - 0.05).contains(&span(old_floor + half_step)));
        // Force a real cut to fit under the uncertainty height, but leave at
        // least one axial sample inside it even at the finest tested dexel pitch.
        let thin = DexelStock::new(
            StockBlank::Box(bounds(p(-6.0, -6.0, -1.0), p(6.0, 6.0, 0.06))),
            settings(pitch),
        )
        .unwrap();
        let probe = thin
            .engagement(
                cutter.cutter().profile(),
                pose,
                Unit3::X,
                EngagementDensity {
                    angular_samples: 144,
                    axial_step_mm: 0.05,
                    path_step_mm: None,
                },
            )
            .unwrap();
        assert!(probe.summary_uses_unresolved);
        assert!(probe.max_angle_rad > PI - 0.05);
        assert!(probe.ap_mm > 0.0);
    }
}

#[test]
#[ignore = "release timing and angular error on fine chords"]
fn fine_chord_engagement_measurements() {
    let four = rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build()
        .unwrap();
    four.install(|| {
        let tool = flat(RADIUS, 6.0);
        let tools = table(&[("t", tool)]);
        let nodes = polyline(600, |u| circle(4.0 * u));
        let job = path("0.04 mm chords", "t", vec![lines(Unit3::Z, &nodes)]);
        for pitch in [0.4, 0.2, 0.1, 0.05] {
            let stock = blank(pitch);
            let mut replay_us = [0.0; 3];
            let mut total_us = [0.0; 3];
            let mut last_samples = Vec::new();
            for (replay, total) in replay_us.iter_mut().zip(&mut total_us) {
                let started = Instant::now();
                black_box(stock.commit(&job, &tools, CommitOptions::default()).unwrap());
                *replay = started.elapsed().as_secs_f64() * 1e6 / 600.0;
                let started = Instant::now();
                let (_, samples) = stock.commit_with_engagement(&job, &tools, CommitOptions::default(), DENSITY).unwrap();
                *total = started.elapsed().as_secs_f64() * 1e6 / samples.len() as f64;
                last_samples = samples;
            }
            let stats = compare_polyline("fine timed slot", pitch, &nodes, &last_samples, &[], 0, false);
            replay_us.sort_unstable_by(f64::total_cmp);
            total_us.sort_unstable_by(f64::total_cmp);
            println!(
                "fine chords h={pitch:.2}: signed mean {:.3}°, mean absolute {:.3}°, worst {:.3}°, worst under {:.3}°, replay {:.1} us/pose, total {:.1} us/pose",
                stats.mean().to_degrees(),
                stats.mean_abs().to_degrees(),
                stats.worst.to_degrees(),
                stats.worst_under.to_degrees(),
                replay_us[1],
                total_us[1],
            );
        }
    });
}

#[test]
fn widening_meridian_is_not_a_prior_floor() {
    use chipwise_cutter::CutterShape;
    let stock = blank(0.1);
    let slot = path(
        "slot",
        "t",
        vec![lines(Unit3::Z, &[p(-4., 0., 0.), p(4., 0., 0.)])],
    );
    let density = EngagementDensity {
        axial_step_mm: 0.1,
        ..DENSITY
    };
    for shape in [
        CutterShape::Ball { diameter: 4. },
        CutterShape::Bull {
            diameter: 4.,
            corner_radius: 1.,
        },
    ] {
        let tools = table(&[("t", assembly(shape, 4., 2.))]);
        let (_, samples) = stock
            .commit_with_engagement(&slot, &tools, CommitOptions::default(), density)
            .unwrap();
        let engaged = samples[0]
            .engagement
            .bands
            .iter()
            .filter(|b| !b.angles.is_empty())
            .collect::<Vec<_>>();
        assert_eq!(engaged.len(), 10);
        for band in engaged {
            assert_eq!(band.resolution, BandResolution::Resolved, "{band:?}");
            check(band.angles[0].end_rad - band.angles[0].start_rad, PI, 0.001);
        }
    }
}
