#[path = "smoothing/certificates.rs"]
mod certificates;
#[path = "smoothing/guards.rs"]
mod guards;

use std::{io::Read, process::Command, time::Instant};

use chipwise_camcore::{
    axis::{
        Admissible, AdmissibleAxes, AxisCtx, AxisFreedom, AxisPolicy, AxisRequest, Interpolated,
        LeadLean, MachineAdmissible, PassPoint,
    },
    chart::PlaneChart,
    pattern::{Pass, PassInfo, Pattern, PatternCtx},
    pipeline::{
        CollisionResponse, MoveFeeds, OpInput, PlanEnv, PlanError, PlanErrorKind, PlanOptions,
        ResolvedOperation, SmoothingOptions, SplitReason, Stage, resolve, resolve_with_options,
    },
};
use chipwise_contact::{
    ClearanceChecker, ClearanceScene, LinearMove, LocateQuery, Locator, ObstacleKind, PoseCurve,
    SweepOptions, SweepStatus, ToolPose, gouge, swept_clearance,
};
use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
use chipwise_geom::{
    Bvh, Chart, Part, Point3, Polyline3, Rigid, TriMesh, Unit3, Vec3,
    glam::DQuat,
    tolerance::{ToleranceBudget, ToleranceStage},
};
use chipwise_kinematics::{Joints, MachineModel, OrientationBranch, Pose, Setup, profiles};
use chipwise_toolpath::{Feed, OpId, PoseSample, ToolId};
use flate2::read::GzDecoder;
use rayon::ThreadPoolBuilder;

#[path = "../../chipwise-geom/tests/mesh_queries/coupons.rs"]
mod coupons;

const BUDGET: ToleranceBudget = ToleranceBudget::finishing();
const LOCATOR_NUMERIC_MM: f64 = 1.0e-6;
const CLEARANCE_WITNESS_RESOLUTION_MM: f64 = 0.001;
const CHORD_WITNESS_RESOLUTION_MM: f64 = 0.001;
const POSE_GOUGE_RESOLUTION_MM: f64 = 0.00001;

struct GuideRows(Vec<Pass>);

impl Pattern for GuideRows {
    fn generate(&self, _: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        Ok(self.0.clone())
    }
}

fn rows(x: f64, y: f64, z: f64, step: f64, count: usize, row_count: usize) -> GuideRows {
    GuideRows(
        (0..row_count)
            .map(|row| Pass::Guide {
                projection: None,
                info: PassInfo::cut(row as u32, z),
                path: Polyline3::new(
                    (0..count)
                        .map(|i| Point3::new(x + i as f64 * step, y + row as f64 * 0.35, z))
                        .collect(),
                )
                .unwrap(),
            })
            .collect(),
    )
}

struct Exact(Interpolated);

impl AxisPolicy for Exact {
    fn axis(&self, at: &PassPoint, ctx: &AxisCtx<'_>) -> AxisRequest {
        AxisRequest::new(self.0.axis(at, ctx).desired, AxisFreedom::Exact)
    }
}

fn spherical(tilt: f64, azimuth: f64) -> Unit3 {
    Unit3::new(Vec3::new(
        tilt.sin() * azimuth.cos(),
        tilt.sin() * azimuth.sin(),
        tilt.cos(),
    ))
    .unwrap()
}

fn field(axes: impl IntoIterator<Item = Unit3>, step: f64) -> Interpolated {
    Interpolated::new(
        axes.into_iter()
            .enumerate()
            .map(|(i, axis)| (i as f64 * step, axis))
            .collect(),
    )
    .unwrap()
}

fn tilt_field(angles: &[f64], step: f64) -> Interpolated {
    field(angles.iter().map(|&angle| spherical(angle, 0.0)), step)
}

fn setup_job<'a>(
    chart: &'a PlaneChart,
    pattern: &'a dyn Pattern,
    policy: &'a dyn AxisPolicy,
    feed: f64,
) -> OpInput<'a> {
    OpInput {
        op: OpId("smoothing".into()),
        tool: ToolId("ball".into()),
        chart,
        region: None,
        pattern,
        policy,
        projection: chipwise_camcore::pipeline::Projection::ToolAxis,
        fit_located_arcs: false,
        collision_response: CollisionResponse::Fail,
        allowance: 0.0,
        depth: 0.0,
        feeds: MoveFeeds {
            cut: feed,
            lead: feed,
            plunge: 60.0,
            ramp: feed,
            link: feed,
            retract: feed,
            rapid: None,
        },
        clearance_margin: 2.0,
        parameters: Default::default(),
    }
}

struct Fixture<'a> {
    bvh: Bvh<'a>,
    scene: ClearanceScene<'a>,
    chart: PlaneChart,
    assembly: Assembly,
}

impl<'a> Fixture<'a> {
    fn new(part: &'a TriMesh, diameter: f64) -> Self {
        let mut scene = ClearanceScene::new();
        scene.add_part("part", part, 0.0, 0.0).unwrap();
        Self {
            bvh: Bvh::new(part),
            scene,
            chart: PlaneChart::new(
                Rigid::<Chart, Part>::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO)
                    .unwrap(),
            ),
            assembly: Assembly::new(
                Cutter::new(CutterShape::Ball { diameter }, 3.0 * diameter).unwrap(),
                AssemblyGeometry {
                    stickout: 5.0 * diameter,
                    shank_diameter: diameter,
                    neck: None,
                    gauge_length: None,
                    spindle_nose: None,
                },
                None,
            )
            .unwrap(),
        }
    }

    fn env<'env>(&'env self, admissible: &'env dyn AdmissibleAxes) -> PlanEnv<'env> {
        PlanEnv {
            pose_obstacles: None,
            part: self.bvh.mesh(),
            part_bvh: &self.bvh,
            scene: &self.scene,
            assembly: &self.assembly,
            admissible,
            tolerance: BUDGET,
            stock: None,
            cancellation: Default::default(),
            progress: None,
        }
    }
}

fn options(max_turn_per_mm: f64) -> PlanOptions {
    PlanOptions {
        smoothing: Some(SmoothingOptions { max_turn_per_mm }),
        ..PlanOptions::default()
    }
}

fn max_turn(result: &ResolvedOperation) -> f64 {
    result
        .passes
        .iter()
        .flat_map(|pass| pass.samples.windows(2))
        .map(|pair| pair[0].axis.angle_to(&pair[1].axis) / pair[0].tip.distance(pair[1].tip))
        .fold(0.0, f64::max)
}

fn max_second_difference(result: &ResolvedOperation) -> f64 {
    result
        .passes
        .iter()
        .flat_map(|pass| pass.samples.windows(3))
        .map(|triple| {
            let angle = |sample: &PoseSample| sample.axis.get().x.atan2(sample.axis.get().z);
            (angle(&triple[2]) - 2.0 * angle(&triple[1]) + angle(&triple[0])).abs()
        })
        .fold(0.0, f64::max)
}

#[test]
fn reduces_axis_second_difference_and_obeys_geometric_rate_in_every_piece() {
    let part = coupons::cube();
    let fixture = Fixture::new(&part, 0.2);
    let step = 0.24;
    let pattern = rows(-0.72, -0.35, 0.95, step, 7, 3);
    let policy = tilt_field(&[0.0, 0.009, 0.002, 0.009, 0.002, 0.009, 0.0], step);
    let job = setup_job(&fixture.chart, &pattern, &policy, 120.0);
    let env = fixture.env(&Admissible::All);
    let one = ThreadPoolBuilder::new().num_threads(1).build().unwrap();
    let four = ThreadPoolBuilder::new().num_threads(4).build().unwrap();
    let baseline = one.install(|| resolve(&job, &env)).unwrap();
    assert_eq!(baseline.passes.len(), 3);
    let limit = 0.028;
    assert!(max_turn(&baseline) > limit);
    let smoothed = one
        .install(|| resolve_with_options(&job, &env, &options(limit)))
        .unwrap();
    assert_eq!(smoothed.passes.len(), baseline.passes.len());
    assert!(max_turn(&smoothed) <= limit + 1e-9);
    assert!(max_second_difference(&smoothed) < 0.75 * max_second_difference(&baseline));
    let parallel = four
        .install(|| resolve_with_options(&job, &env, &options(limit)))
        .unwrap();
    assert_eq!(
        serde_json::to_vec(&smoothed).unwrap(),
        serde_json::to_vec(&parallel).unwrap()
    );
}

#[test]
fn exact_axes_are_unchanged_and_excess_rate_returns_a_location() {
    let part = coupons::cube();
    let fixture = Fixture::new(&part, 0.2);
    let step = 0.3;
    let pattern = rows(-0.6, 0.0, 0.95, step, 5, 1);
    let policy = Exact(tilt_field(&[0.0, 0.005, 0.0, 0.005, 0.0], step));
    let job = setup_job(&fixture.chart, &pattern, &policy, 120.0);
    let env = fixture.env(&Admissible::All);
    let baseline = resolve(&job, &env).unwrap();
    let unchanged = resolve_with_options(&job, &env, &options(1.0)).unwrap();
    assert_eq!(baseline, unchanged);
    let error = resolve_with_options(&job, &env, &options(0.0005)).unwrap_err();
    assert_eq!(error.stage, Stage::Smoothing);
    assert_eq!(error.kind, PlanErrorKind::ToleranceNotAchievable);
    assert!(error.location.is_some());
}

struct CornerPolicy {
    left: Interpolated,
    right: Unit3,
}

impl AxisPolicy for CornerPolicy {
    fn axis(&self, at: &PassPoint, ctx: &AxisCtx<'_>) -> AxisRequest {
        if at.feed_direction == Unit3::Y {
            AxisRequest::new(self.right, AxisFreedom::Flexible)
        } else {
            self.left.axis(at, ctx)
        }
    }
}

#[test]
fn smoothing_does_not_use_neighbors_across_an_axis_corner() {
    let part = coupons::cube();
    let fixture = Fixture::new(&part, 0.2);
    let step = 0.24;
    let pattern = GuideRows(vec![Pass::Guide {
        projection: None,
        info: PassInfo::cut(0, 0.95),
        path: Polyline3::new(vec![
            Point3::new(-0.72, 0.0, 0.95),
            Point3::new(-0.48, 0.0, 0.95),
            Point3::new(-0.24, 0.0, 0.95),
            Point3::new(0.0, 0.0, 0.95),
            Point3::new(0.0, 0.48, 0.95),
        ])
        .unwrap(),
    }]);
    let env = fixture.env(&Admissible::All);
    let make = |right| {
        let policy = CornerPolicy {
            left: tilt_field(&[0.0, 0.009, 0.002, 0.0], step),
            right: spherical(right, 0.0),
        };
        let job = setup_job(&fixture.chart, &pattern, &policy, 120.0);
        resolve_with_options(&job, &env, &options(1.0)).unwrap()
    };
    let a = make(0.03);
    let b = make(0.05);
    assert_eq!(a.passes.len(), 2);
    assert_eq!(a.passes[0].split_after, Some(SplitReason::AxisCorner));
    assert_eq!(a.passes[1].split_before, Some(SplitReason::AxisCorner));
    assert_eq!(a.passes[0], b.passes[0]);
    assert_ne!(a.passes[1], b.passes[1]);
}

// These profiles have two equivalent branches around this positive-inclination
// test patch. Follow the first inverse's branch throughout and unwrap against
// the previous physical joints, rather than measuring a part-frame axis angle.
fn joint_dynamics(result: &ResolvedOperation, model: &MachineModel, setup: &Setup) -> (f64, f64) {
    let mut ratios = (0.0_f64, 0.0_f64);
    let limits = model
        .linear()
        .iter()
        .map(|joint| {
            (
                joint.name.index(),
                joint.max_velocity,
                joint.max_acceleration,
            )
        })
        .chain(
            model
                .rotaries()
                .iter()
                .map(|joint| (joint.name.index(), joint.max_rate, joint.max_acceleration)),
        )
        .collect::<Vec<_>>();
    for pass in &result.passes {
        let mut near: Joints = [0.0; 6];
        let mut branch = None;
        let mut previous_tip: Option<Point3> = None;
        let mut previous_velocity: Option<(Joints, f64)> = None;
        for sample in &pass.samples {
            let solutions = model
                .inverse(
                    setup,
                    Pose {
                        tip: sample.tip.to_array(),
                        axis: sample.axis.get().to_array(),
                    },
                    near,
                    0.0,
                )
                .unwrap();
            let solution = solutions
                .iter()
                .find(|solution| {
                    branch.is_none_or(|previous| {
                        solution.branch == previous || solution.branch == OrientationBranch::Common
                    })
                })
                .unwrap();
            if solution.branch != OrientationBranch::Common {
                branch = Some(solution.branch);
            }
            if let Some(tip) = previous_tip {
                let Feed::PerMinute(feed) = sample.feed else {
                    panic!("expected programmed cut feed")
                };
                let seconds = tip.distance(sample.tip) * 60.0 / feed;
                let velocities = std::array::from_fn(|i| (solution.joints[i] - near[i]) / seconds);
                for &(i, rate, acceleration) in &limits {
                    if let Some(rate) = rate {
                        ratios.0 = ratios.0.max(velocities[i].abs() / rate);
                    }
                    if let (Some((previous, dt)), Some(acceleration)) =
                        (previous_velocity, acceleration)
                    {
                        ratios.1 = ratios.1.max(
                            (velocities[i] - previous[i]).abs()
                                / (seconds.midpoint(dt) * acceleration),
                        );
                    }
                }
                previous_velocity = Some((velocities, seconds));
            }
            previous_tip = Some(sample.tip);
            near = solution.joints;
        }
    }
    ratios
}

#[test]
fn near_pole_joint_speed_and_acceleration_use_continuous_inverse() {
    let part = coupons::cube();
    let fixture = Fixture::new(&part, 0.2);
    let step = 0.3;
    let pattern = rows(-0.6, 0.0, 0.97, step, 5, 1);
    let policy = field(
        [0.0, 0.45, 0.0, 0.45, 0.0].map(|azimuth| spherical(0.015, azimuth)),
        step,
    );
    let job = setup_job(&fixture.chart, &pattern, &policy, 200.0);
    let setup = Setup::default();
    let limit = 0.04;
    for name in ["xyzac-table-table", "xyzbc-head-head"] {
        let model = profiles::named(name).unwrap();
        let machine = MachineAdmissible {
            model: &model,
            setup: &setup,
        };
        let env = fixture.env(&machine);
        let baseline = resolve(&job, &env).unwrap();
        assert!(max_turn(&baseline) < limit, "{name}");
        let raw = joint_dynamics(&baseline, &model, &setup);
        assert!(raw.0 > 1.0 && raw.1 > 1.0, "{name} {raw:?}");
        let smoothed = resolve_with_options(&job, &env, &options(limit)).unwrap();
        let actual = joint_dynamics(&smoothed, &model, &setup);
        assert!(
            actual.0 <= 1.0 + 1e-9 && actual.1 <= 1.0 + 1e-9,
            "{name} {actual:?}"
        );
        assert!(max_turn(&smoothed) <= limit + 1e-9, "{name}");
        assert!(
            smoothed
                .passes
                .iter()
                .flat_map(|p| &p.samples)
                .all(|sample| {
                    machine.contains(sample.axis, 1e-10) && sample.feed == Feed::PerMinute(200.0)
                })
        );
    }
}

#[test]
fn pinned_joint_limits_fail_even_when_the_part_frame_turn_is_small() {
    let part = coupons::cube();
    let fixture = Fixture::new(&part, 0.2);
    let step = 0.3;
    let pattern = rows(-0.6, 0.0, 0.97, step, 5, 1);
    let model = profiles::named("xyzac-table-table").unwrap();
    let setup = Setup::default();
    let machine = MachineAdmissible {
        model: &model,
        setup: &setup,
    };
    let env = fixture.env(&machine);
    let limit = 0.04;
    for (azimuths, speed_only) in [
        ([0.0, 0.45, 0.90, 1.35, 1.80], true),
        ([0.0, 0.20, 0.0, 0.20, 0.0], false),
    ] {
        let policy = Exact(field(
            azimuths.map(|azimuth| spherical(0.015, azimuth)),
            step,
        ));
        let job = setup_job(&fixture.chart, &pattern, &policy, 200.0);
        let baseline = resolve(&job, &env).unwrap();
        assert!(max_turn(&baseline) < limit);
        let (speed, acceleration) = joint_dynamics(&baseline, &model, &setup);
        if speed_only {
            assert!(speed > 1.0 && acceleration < 1.0, "{speed}, {acceleration}");
        } else {
            assert!(speed < 1.0 && acceleration > 1.0, "{speed}, {acceleration}");
        }
        let error = resolve_with_options(&job, &env, &options(limit)).unwrap_err();
        assert_eq!(error.stage, Stage::Smoothing);
        assert_eq!(error.kind, PlanErrorKind::ToleranceNotAchievable);
        assert!(error.location.is_some());
    }
}

fn mold() -> TriMesh {
    let mut json = Vec::new();
    GzDecoder::new(
        include_bytes!("../../chipwise-geom/tests/fixtures/mesh/mold.json.gz").as_slice(),
    )
    .read_to_end(&mut json)
    .unwrap();
    serde_json::from_slice(&json).unwrap()
}

const SEEDS: [u64; 6] = [
    0x1c78_79dc_4cbd_4e0b,
    0x92e1_827f_54cf_6515,
    0xec51_9fe9_0ca3_00b7,
    0x6ce3_aa95_9695_b327,
    0xdd35_c307_940b_7c0b,
    0x970d_2e47_af49_32fb,
];
const PROBE_STEP: f64 = 0.4;
const PROBE_KEYS: usize = 9;
const NOISE_CASES: [(f64, f64); 3] = [(0.02, 0.03), (0.06, 0.08), (0.15, 0.05)];

fn random_unit(seed: &mut u64) -> f64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    (*seed >> 11) as f64 / (1_u64 << 53) as f64
}

fn noisy_field(mut seed: u64, amplitude: f64) -> Interpolated {
    field(
        (0..PROBE_KEYS).map(|_| {
            let u = 2.0 * random_unit(&mut seed) - 1.0;
            let v = random_unit(&mut seed) - 0.5;
            spherical(0.2 + amplitude * u, 0.6 + 6.0 * amplitude * v)
        }),
        PROBE_STEP,
    )
}

fn probe_row(fixture: &Fixture<'_>, x: f64, y: f64) -> GuideRows {
    let bounds = fixture.bvh.mesh().bounds();
    let top = bounds.max.z + 1.0;
    let height = (0..PROBE_KEYS)
        .map(|i| {
            let origin = Point3::new(x + i as f64 * PROBE_STEP, y, top);
            fixture
                .bvh
                .ray_cast(origin, Unit3::NEG_Z, top - bounds.min.z)
                .unwrap()
                .point
                .z
        })
        .fold(f64::INFINITY, f64::min);
    rows(x, y, height - 0.08, PROBE_STEP, PROBE_KEYS, 1)
}

fn pose(sample: &PoseSample) -> ToolPose {
    ToolPose {
        tip: sample.tip,
        axis: sample.axis,
    }
}

fn verify_smoothing_safety(
    fixture: &Fixture<'_>,
    pattern: &GuideRows,
    baseline: &ResolvedOperation,
    smoothed: &ResolvedOperation,
    clearance_margin: f64,
) -> usize {
    let sweep = SweepOptions {
        tolerance: BUDGET.share(ToleranceStage::Contact),
        ..SweepOptions::default()
    };
    let checker = ClearanceChecker::new(
        &fixture.scene,
        &fixture.assembly,
        SweepOptions {
            tolerance: CLEARANCE_WITNESS_RESOLUTION_MM,
            ..sweep
        },
    )
    .unwrap();
    let locator = Locator::new(&fixture.bvh, fixture.assembly.cutter(), 0.0, &BUDGET).unwrap();
    let cast_length = fixture.bvh.mesh().bounds().extent().length() + 3.0;
    let pose_gouge_numeric = POSE_GOUGE_RESOLUTION_MM.max(locator.numerical_tolerance());
    let contact_share = BUDGET.share(ToleranceStage::Contact);
    let contact_use = smoothed.tolerance.used(ToleranceStage::Contact);
    smoothed.tolerance.check(&BUDGET).unwrap();
    assert!(!baseline.passes.is_empty());
    assert_eq!(baseline.passes.len(), smoothed.passes.len());
    let mut changed = 0;
    for (before, after) in baseline.passes.iter().zip(&smoothed.passes) {
        let Pass::Guide { path, .. } = &pattern.0[after.info.id as usize] else {
            panic!("expected a cutting guide");
        };
        assert_eq!(before.guide_parameters, after.guide_parameters);
        assert_eq!(before.samples.len(), after.samples.len());
        assert_eq!(before.split_before, after.split_before);
        assert_eq!(before.split_after, after.split_after);
        for ((old, new), &s) in before
            .samples
            .iter()
            .zip(&after.samples)
            .zip(after.guide_parameters.as_ref().unwrap())
        {
            let report =
                |sample: &PoseSample| checker.pose_report(sample.tip, sample.axis).unwrap();
            let old_report = report(old);
            let new_report = report(new);
            assert!(new_report.clearance.ok);
            assert!(new_report.gouge.lower_bound >= -BUDGET.total());
            let pose_depth = |sample| {
                gouge(
                    &fixture.scene,
                    &fixture.assembly,
                    pose(sample),
                    pose_gouge_numeric,
                )
                .unwrap()
                .depth
            };
            let before_depth = pose_depth(old);
            let after_depth = pose_depth(new);
            assert!(
                after_depth <= before_depth + pose_gouge_numeric,
                "gouge at s={s}: before {before_depth:.8} mm, after {after_depth:.8} mm",
            );
            assert!(
                new_report.clearance.min_margin + CLEARANCE_WITNESS_RESOLUTION_MM
                    >= old_report.clearance.min_margin.min(clearance_margin),
                "clearance at s={s}: before {:.6} mm, after {:.6} mm",
                old_report.clearance.min_margin,
                new_report.clearance.min_margin,
            );
            if old.axis.angle_to(&new.axis) > 1e-8 {
                changed += 1;
                let witness = locator
                    .locate(&LocateQuery::axial(
                        path.point_at(s),
                        new.axis,
                        0.0,
                        cast_length,
                    ))
                    .unwrap();
                assert!(witness.touched);
                assert!(new.tip.distance(witness.tip) <= 1e-8);
                let contact = new.contact.as_ref().unwrap();
                assert!(contact.point.distance(witness.cc_point) <= LOCATOR_NUMERIC_MM);
            }
        }
        for (i, (old, new)) in before
            .samples
            .windows(2)
            .zip(after.samples.windows(2))
            .enumerate()
        {
            let mut before_depth = 0.0_f64;
            let mut after_depth = 0.0_f64;
            let motion = |pair: &[PoseSample]| {
                LinearMove::new(pose(&pair[0]), pose(&pair[1]), &fixture.assembly).unwrap()
            };
            let old_motion = motion(old);
            let new_motion = motion(new);
            assert!(matches!(
                swept_clearance(&fixture.scene, &fixture.assembly, &new_motion, sweep)
                    .unwrap()
                    .status,
                SweepStatus::Clear
            ));
            for i in 0..=8 {
                let s = f64::from(i) / 8.0;
                let depth = |motion: &LinearMove| {
                    gouge(
                        &fixture.scene,
                        &fixture.assembly,
                        motion.pose(s),
                        CHORD_WITNESS_RESOLUTION_MM,
                    )
                    .unwrap()
                    .depth
                };
                before_depth = before_depth.max(depth(&old_motion));
                after_depth = after_depth.max(depth(&new_motion));
            }
            assert!(
                after_depth <= before_depth.max(contact_share),
                "chord {i} before {before_depth} mm, after {after_depth} mm"
            );
            if old != new {
                assert!(
                    after_depth <= contact_use,
                    "changed chord {i} gouges {after_depth} mm, recorded Contact use {contact_use} mm"
                );
            }
        }
    }
    changed
}

fn verify_probe_solution(
    fixture: &Fixture<'_>,
    pattern: &GuideRows,
    baseline: &ResolvedOperation,
    smoothed: &ResolvedOperation,
    job: &OpInput<'_>,
    amplitude: f64,
    limit: f64,
) {
    let smoothed_turn = max_turn(smoothed);
    assert!(
        smoothed_turn <= limit + 1e-9,
        "resolved turn {smoothed_turn} exceeds {limit}"
    );
    assert!(
        smoothed_turn > 0.001,
        "the smoothed field collapsed to one direction ({smoothed_turn} rad/mm)"
    );
    assert!(
        verify_smoothing_safety(fixture, pattern, baseline, smoothed, job.clearance_margin) > 0
    );
    for pass in &smoothed.passes {
        assert_eq!(pass.samples.len(), pass.axis_decisions.len());
        for (sample, decision) in pass.samples.iter().zip(&pass.axis_decisions) {
            let error = sample.axis.angle_to(&decision.requested);
            assert!((error - decision.error_rad).abs() <= 1e-12);
            assert!(error <= 2.0 * amplitude, "axis moved by {error} rad");
            assert_eq!(decision.final_axis, sample.axis);
        }
    }
}

#[test]
fn smooths_noisy_sphere_fields_with_binding_turn_limits() {
    let sphere = coupons::icosphere(12.0, 3);
    let fixture = Fixture::new(&sphere, 1.0);
    let pattern = probe_row(&fixture, -1.6, 0.3);
    let pool = ThreadPoolBuilder::new().num_threads(1).build().unwrap();
    let setup = Setup::default();
    let machines =
        ["xyzac-table-table", "xyzbc-head-head"].map(|name| profiles::named(name).unwrap());
    let adapters = machines.each_ref().map(|model| MachineAdmissible {
        model,
        setup: &setup,
    });
    let backends: [(&dyn AdmissibleAxes, Option<&MachineModel>); 3] = [
        (&Admissible::All, None),
        (&adapters[0], Some(&machines[0])),
        (&adapters[1], Some(&machines[1])),
    ];
    for (backend, model) in backends {
        for (amplitude, limit) in NOISE_CASES {
            for seed in SEEDS {
                let policy = noisy_field(seed, amplitude);
                let job = setup_job(&fixture.chart, &pattern, &policy, 120.0);
                let env = fixture.env(backend);
                let baseline = pool.install(|| resolve(&job, &env)).unwrap();
                let count = baseline
                    .passes
                    .iter()
                    .map(|p| p.samples.len())
                    .sum::<usize>();
                assert!(count >= PROBE_KEYS, "unexpected truncated pass");
                assert!(max_turn(&baseline) > limit);
                let smoothed = pool
                    .install(|| resolve_with_options(&job, &env, &options(limit)))
                    .unwrap_or_else(|error| {
                        panic!(
                            "sphere seed {seed:#x}, amplitude {amplitude}, {count} samples: {error}"
                        )
                    });
                verify_probe_solution(
                    &fixture, &pattern, &baseline, &smoothed, &job, amplitude, limit,
                );
                if let Some(model) = model {
                    let (velocity, acceleration) = joint_dynamics(&smoothed, model, &setup);
                    assert!(
                        velocity <= 1.0 + 1e-9 && acceleration <= 1.0 + 1e-9,
                        "joint velocity ratio {velocity}, acceleration ratio {acceleration}"
                    );
                }
            }
        }
    }
}

/// The sphere check above on a row across the whole mold's cavity floor. The
/// suite runs the sphere; this runs after each landing.
#[test]
#[ignore = "release oracle: the noisy sphere check on one row of the whole mold mesh"]
fn smooths_noisy_mold_floor_with_a_binding_turn_limit() {
    let mold = mold();
    let fixture = Fixture::new(&mold, 1.0);
    // The cavity centre retains the full-size cutter and binding limit
    // without sweeping the higher shoulder of the mold.
    let pattern = probe_row(&fixture, 22.0, 10.0);
    let pool = ThreadPoolBuilder::new().num_threads(1).build().unwrap();
    let (amplitude, limit) = NOISE_CASES[0];
    let seed = SEEDS[0];
    let policy = noisy_field(seed, amplitude);
    let job = setup_job(&fixture.chart, &pattern, &policy, 120.0);
    let env = fixture.env(&Admissible::All);
    let baseline = pool.install(|| resolve(&job, &env)).unwrap();
    let count = baseline
        .passes
        .iter()
        .map(|p| p.samples.len())
        .sum::<usize>();
    assert!(max_turn(&baseline) > limit);
    let smoothed = pool
        .install(|| resolve_with_options(&job, &env, &options(limit)))
        .unwrap_or_else(|error| panic!("mold seed {seed:#x}, {count} samples: {error}"));
    verify_probe_solution(
        &fixture, &pattern, &baseline, &smoothed, &job, amplitude, limit,
    );
}

#[test]
fn noisy_sphere_pass_retains_the_noise_free_lead_lean_field() {
    const RADIUS: f64 = 12.0;
    const AMPLITUDE: f64 = 0.05;
    let sphere = coupons::icosphere(RADIUS, 3);
    let fixture = Fixture::new(&sphere, 1.0);
    let pattern = probe_row(&fixture, -1.6, 0.3);
    let Pass::Guide { path, .. } = &pattern.0[0] else {
        panic!("expected a sphere guide");
    };
    let ctx = AxisCtx {
        cutter: fixture.assembly.cutter(),
        tolerance: &BUDGET,
        env: None,
    };
    // Evaluate the LeadLean reference on the analytic sphere so abrupt
    // changes between facets of the contact mesh do not count as noise.
    let reference = |s: f64| {
        let guide = path.point_at(s);
        let normal_z = (RADIUS * RADIUS - guide.x * guide.x - guide.y * guide.y).sqrt();
        let at = PassPoint {
            guide,
            guide_parameter: s,
            pass: PassInfo::cut(0, 0.0),
            previous_axis: None,
            tip: None,
            chart_point: None,
            chart_normal: Unit3::Z,
            feed_direction: Unit3::X,
            contact_normal: Unit3::new(Vec3::new(guide.x, guide.y, normal_z)),
        };
        LeadLean {
            lead: 0.23,
            lean: 0.0,
        }
        .axis(&at, &ctx)
        .desired
    };
    let policy = field(
        (0..PROBE_KEYS).map(|i| {
            let axis = reference(i as f64 * PROBE_STEP);
            let noise = if i % 2 == 0 { AMPLITUDE } else { -AMPLITUDE };
            Unit3::new(DQuat::from_rotation_x(noise) * axis.get()).unwrap()
        }),
        PROBE_STEP,
    );
    let job = setup_job(&fixture.chart, &pattern, &policy, 120.0);
    let env = fixture.env(&Admissible::All);
    let baseline = resolve(&job, &env).unwrap();
    let limit = 0.12;
    assert!(max_turn(&baseline) > limit);
    let smoothed = resolve_with_options(&job, &env, &options(limit)).unwrap();
    verify_probe_solution(
        &fixture, &pattern, &baseline, &smoothed, &job, AMPLITUDE, limit,
    );
    for pass in smoothed.passes {
        for (sample, &s) in pass
            .samples
            .iter()
            .zip(pass.guide_parameters.as_ref().unwrap())
        {
            assert!(
                sample.axis.angle_to(&reference(s)) <= AMPLITUDE,
                "smoothed axis at {s:.3} mm is outside the LeadLean noise amplitude"
            );
        }
        assert!(
            pass.samples
                .first()
                .unwrap()
                .axis
                .angle_to(&pass.samples.last().unwrap().axis)
                > 0.15
        );
    }
}

#[test]
fn preserves_close_clearance_and_allows_reductions_above_the_operation_margin() {
    let part = coupons::cube();
    let wall = coupons::cube()
        .transformed(
            &Rigid::<Part, Part>::from_rotation_translation(
                DQuat::IDENTITY,
                Vec3::new(0.0, -1.22, 1.25),
            )
            .unwrap(),
        )
        .unwrap();
    let mut fixture = Fixture::new(&part, 0.2);
    fixture
        .scene
        .add_mesh("fixture", ObstacleKind::Fixture, &wall, 0.0)
        .unwrap();
    let step = 0.24;
    let pattern = rows(-0.72, 0.0, 0.95, step, 7, 1);
    let policy = field(
        [0.0, 0.03, 0.0, 0.03, 0.0, 0.03, 0.0]
            .map(|angle| spherical(angle, std::f64::consts::FRAC_PI_2)),
        step,
    );
    let env = fixture.env(&Admissible::All);
    let checker = ClearanceChecker::new(
        &fixture.scene,
        &fixture.assembly,
        SweepOptions {
            tolerance: CLEARANCE_WITNESS_RESOLUTION_MM,
            ..SweepOptions::default()
        },
    )
    .unwrap();
    let margin_at = |sample: &PoseSample| {
        checker
            .pose_report(sample.tip, sample.axis)
            .unwrap()
            .clearance
            .min_margin
    };
    for (margin, limit) in [(2.0, 0.04), (0.02, 1.0)] {
        let mut job = setup_job(&fixture.chart, &pattern, &policy, 120.0);
        job.clearance_margin = margin;
        let baseline = resolve(&job, &env).unwrap();
        let smoothed = resolve_with_options(&job, &env, &options(limit)).unwrap();
        assert!(max_turn(&smoothed) <= limit + 1e-9);
        if margin > 1.0 {
            assert!(max_turn(&baseline) > limit);
        }
        assert!(verify_smoothing_safety(&fixture, &pattern, &baseline, &smoothed, margin) > 0);
        let reduction = baseline
            .passes
            .iter()
            .zip(&smoothed.passes)
            .flat_map(|(old, new)| old.samples.iter().zip(&new.samples))
            .filter_map(|(old, new)| {
                let (before, after) = (margin_at(old), margin_at(new));
                (before.is_finite() && after.is_finite()).then_some(before - after)
            })
            .fold(0.0, f64::max);
        if margin < 1.0 {
            assert!(
                reduction > 2.0 * CLEARANCE_WITNESS_RESOLUTION_MM,
                "the threshold must allow a real reduction, measured {reduction} mm"
            );
        } else {
            assert!(reduction <= CLEARANCE_WITNESS_RESOLUTION_MM);
        }
    }
}

#[test]
#[ignore = "reports smoothing time per sample and host load"]
fn smoothing_timing() {
    let part = coupons::icosphere(12.0, 3);
    let fixture = Fixture::new(&part, 1.0);
    let pattern = probe_row(&fixture, -1.6, 0.3);
    let pool = ThreadPoolBuilder::new().num_threads(4).build().unwrap();
    let load = Command::new("uptime").output().unwrap();
    print!("{}", String::from_utf8_lossy(&load.stdout));
    let setup = Setup::default();
    let model = profiles::named("xyzac-table-table").unwrap();
    let machine = MachineAdmissible {
        model: &model,
        setup: &setup,
    };
    let backends: [(&str, &dyn AdmissibleAxes); 2] =
        [("all", &Admissible::All), ("table/table", &machine)];
    for (name, backend) in backends {
        let env = fixture.env(backend);
        for (amplitude, limit) in NOISE_CASES {
            let policy = noisy_field(SEEDS[0], amplitude);
            let job = setup_job(&fixture.chart, &pattern, &policy, 120.0);
            let plan_once = |enabled| {
                let passes = pool
                    .install(|| {
                        if enabled {
                            resolve_with_options(&job, &env, &options(limit))
                        } else {
                            resolve(&job, &env)
                        }
                    })
                    .unwrap()
                    .passes;
                passes.iter().map(|pass| pass.samples.len()).sum::<usize>()
            };
            let count = plan_once(false);
            assert_eq!(count, plan_once(true));
            const RUNS: u32 = 5;
            let measure = |enabled| {
                let start = Instant::now();
                for _ in 0..RUNS {
                    assert_eq!(count, plan_once(enabled));
                }
                start.elapsed() / RUNS
            };
            let baseline = measure(false);
            let smoothed = measure(true);
            println!(
                "{name} amp {amplitude}: {count} samples, 4 Rayon threads, mean of {RUNS} runs, baseline {baseline:?}, smoothing enabled {smoothed:?}, incremental {:.1} us/sample",
                (smoothed.as_secs_f64() - baseline.as_secs_f64()) * 1e6 / count as f64,
            );
        }
    }
}

#[test]
fn smoothing_rejects_new_pose_gouge_inside_the_chord_allowance() {
    const POSE_TOLERANCE: f64 = 1.0e-5;
    let part = coupons::cube();
    let wall = part
        .transformed(
            &Rigid::<Part, Part>::from_rotation_translation(
                DQuat::IDENTITY,
                Vec3::new(0.0, 1.1002, 0.32),
            )
            .unwrap(),
        )
        .unwrap();

    // Let axial locate follow the floor. The second design face enters the
    // exposed flute as it tilts, below the axial reach of the shank.
    let floor_only = Fixture::new(&part, 0.2);
    let mut fixture = Fixture::new(&part, 0.2);
    fixture.scene.add_part("wall", &wall, 0.0, 0.0).unwrap();
    let step = 0.24;
    let pattern = rows(-step, 0.0, 0.95, step, 3, 1);
    let policy = field(
        [0.007, -0.005, 0.007].map(|angle| spherical(angle, std::f64::consts::FRAC_PI_2)),
        step,
    );
    let job = setup_job(&fixture.chart, &pattern, &policy, 120.0);

    let baseline = resolve(&job, &fixture.env(&Admissible::All)).unwrap();
    let unguarded =
        resolve_with_options(&job, &floor_only.env(&Admissible::All), &options(1.0)).unwrap();
    let checked =
        resolve_with_options(&job, &fixture.env(&Admissible::All), &options(1.0)).unwrap();
    let [baseline, unguarded, checked] = [&baseline, &unguarded, &checked].map(|op| {
        assert_eq!(op.passes.len(), 1);
        &op.passes[0]
    });
    assert_eq!(baseline.guide_parameters, unguarded.guide_parameters);
    assert_eq!(baseline.guide_parameters, checked.guide_parameters);
    let depth = |sample| {
        gouge(
            &fixture.scene,
            &fixture.assembly,
            pose(sample),
            POSE_TOLERANCE,
        )
        .unwrap()
        .depth
    };
    let mut tested_deeper_pose = false;
    for ((before, candidate), after) in baseline
        .samples
        .iter()
        .zip(&unguarded.samples)
        .zip(&checked.samples)
    {
        let (before, attempted, after) = (depth(before), depth(candidate), depth(after));
        if attempted > before + POSE_TOLERANCE {
            assert!(
                attempted < BUDGET.share(ToleranceStage::Contact),
                "candidate depth {attempted:.8} mm must fit the chord allowance",
            );
            tested_deeper_pose = true;
        }
        assert!(
            after <= before + POSE_TOLERANCE,
            "smoothing deepened the pose from {before:.8} to {after:.8} mm",
        );
    }
    assert!(
        tested_deeper_pose,
        "the wall must intercept a proposed pose"
    );
}
