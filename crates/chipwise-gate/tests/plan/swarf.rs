use std::f64::consts::FRAC_PI_2;

use chipwise_camcheck::{
    Case,
    coupon::{
        self,
        blade::{AIRFOIL_FACES, BLADE_CASE_ID, SWARF_TOOL_ID},
        swarf as coupons,
    },
};
use chipwise_camcore::{
    axis::{MachineAdmissible, SolverAxes},
    chart::PlaneChart,
    link::{ClearanceChoice, EntryStyle, LeadStyle, LinkOptions, StandardLinker},
    pattern::{Pass, Pattern, PatternCtx},
    pipeline::{OpInput, PlanEnv, PlanError, PlanOptions, resolve_with_stats},
    select::{Avoid, AvoidGeometry, Selection, Target},
};
use chipwise_contact::{ClearanceScene, ObstacleKind};
use chipwise_dexel::stock::StockShape;
use chipwise_gate::{GateRun, Slice, Stage};
use chipwise_geom::{Aabb3, Curve3, FaceId, Point3, Rigid, Unit3, Vec3, glam::DQuat};
use chipwise_kinematics::{Setup, profiles};
use chipwise_ops_multiaxis::swarf::{Swarf, SwarfDirection, SwarfInput, SwarfOptions, SwarfReport};
use chipwise_stockview::{AnalyticStock, StockBlank};
use chipwise_toolpath::{Clearance, MoveKind, Span, ToolId};

use super::{cut_spans, operation, stock_entry};

#[path = "swarf_witness.rs"]
mod witness;

const MACHINES: [&str; 3] = ["xyzac-table-table", "xyzbc-head-table", "xyzbc-head-head"];
const DIALECTS: [&str; 2] = ["iso-tcp", "linuxcnc-tcp"];
const COUPON_PITCH_MM: f64 = 0.1;
const WALL_FACE: &str = "wall";
const WALL_ID: FaceId = FaceId(1);
const MACHINE: &str = "xyzbc-head-head";
const POST: &str = "linuxcnc-tcp";
const BASELINE: &str =
    include_str!("../../../../cam/acceptance/metrics/swarf/strategy.fast.baseline.json");

fn chart() -> PlaneChart {
    // Chart-space containment projects the front wall into XZ. The strategy
    // chooses cutting axes independently, from the part-frame rulings.
    PlaneChart::new(
        Rigid::from_rotation_translation(DQuat::from_rotation_x(FRAC_PI_2), Vec3::ZERO).unwrap(),
    )
}

fn selection(case: &Case, face: &str) -> Selection {
    Selection {
        target: Target::Faces(case.face_sets[face].iter().copied().collect()),
        ..Selection::default()
    }
}

fn op<'a>(case: &Case, chart: &'a PlaneChart, pattern: &'a dyn Pattern) -> OpInput<'a> {
    let mut op = operation(case, "swarf", chart, pattern, &SolverAxes);
    op.depth = 0.0;
    op.allowance = 0.0;
    op
}

fn options() -> SwarfOptions {
    SwarfOptions {
        max_segment_mm: 0.23,
        direction: SwarfDirection::Conventional,
        ..SwarfOptions::default()
    }
}

fn face_strategy(options: SwarfOptions) -> Swarf {
    Swarf::new(
        SwarfInput::Faces {
            toward_spindle: Unit3::Z,
        },
        options,
    )
}

fn links() -> LinkOptions {
    {
        let mut policy = stock_entry();
        policy.entry.styles = vec![
            EntryStyle::FromOutsideStock { max_distance: 24.0 },
            EntryStyle::RampAlongPass {
                ramp_angle: 45.0_f64.to_radians(),
            },
            EntryStyle::RampZigzag {
                ramp_angle: 45.0_f64.to_radians(),
            },
        ];
        policy
    }
}

fn lateral_links(length: f64) -> LinkOptions {
    let exit = LeadStyle::PerpendicularLine { length };
    {
        let mut policy = links();
        policy.leads.inbound = vec![exit, LeadStyle::None];
        policy.leads.outbound = vec![exit, LeadStyle::None];
        policy
    }
}

fn planar_clearance_links(length: f64, z: f64) -> LinkOptions {
    {
        let mut policy = lateral_links(length);
        policy.clearance.surface = ClearanceChoice::Explicit(Clearance::Plane {
            point: Point3::Z * z,
            normal: Unit3::Z,
        });
        policy.stock.margin = 0.1;
        policy
    }
}

fn replay(
    case: &Case,
    op: &OpInput<'_>,
    face: &str,
    machine: &str,
    dialect: &str,
    spacing_mm: f64,
    link_options: LinkOptions,
) -> GateRun {
    replay_dialects(
        case,
        op,
        face,
        machine,
        &[dialect],
        spacing_mm,
        link_options,
    )
    .pop()
    .unwrap()
}

/// One plan on a machine, posted and replayed for each dialect. The first
/// dialect's run is repeated when it passes and must post the same bytes.
fn replay_dialects(
    case: &Case,
    op: &OpInput<'_>,
    face: &str,
    machine: &str,
    dialects: &[&str],
    spacing_mm: f64,
    link_options: LinkOptions,
) -> Vec<GateRun> {
    let slice = Slice {
        preparation: &[],
        case,
        operation: op,
        machine,
        dialect: dialects[0],
        setup: Setup::default(),
        assembly: None,
        target_faces: &[face.into()],
        spacing_mm,
        link_options,
    };
    let mut runs = GateRun::run_dialects(&slice, dialects);
    if runs.len() > 1 {
        let first = runs.remove(0).repeat(&slice);
        runs.insert(0, first);
    }
    runs
}

fn deviation(report: &SwarfReport, refined: bool) -> [f64; 2] {
    assert!(!report.passes.is_empty());
    let mut maximum = [0.0_f64; 2];
    for pass in &report.passes {
        let values = if refined {
            pass.refined
        } else {
            pass.two_point
        };
        let over = values.max_overcut;
        let under = values.max_undercut;
        assert!(
            over.point.is_finite() && under.point.is_finite(),
            "{pass:?}"
        );
        maximum[0] = maximum[0].max(over.mm);
        maximum[1] = maximum[1].max(under.mm);
    }
    maximum
}

fn compare_deviation(case: &Case, face: &str, stage: &str, observed: [f64; 2], band_mm: f64) {
    let baseline: serde_json::Value = serde_json::from_str(BASELINE).unwrap();
    let expected = &baseline["cases"][&case.id][face][stage];
    for (metric, actual) in ["overcut_mm", "undercut_mm"].into_iter().zip(observed) {
        let expected = expected[metric]
            .as_f64()
            .unwrap_or_else(|| panic!("Missing {} {face} {stage} {metric} baseline", case.id));
        assert!(
            (actual - expected).abs() <= band_mm,
            "{} {face} {stage} {metric}: {actual:.6} mm, expected {expected:.6} ± {band_mm:.6} mm",
            case.id,
        );
    }
}

fn with_plan_stats(
    case: &Case,
    job: &OpInput<'_>,
    strategy: &Swarf,
    link_options: Option<LinkOptions>,
    budget_s: f64,
) -> Result<SwarfReport, PlanError> {
    let budget = chipwise_geom::tolerance::ToleranceBudget::finishing()
        .scaled_to(case.tolerance_mm)
        .unwrap();
    let blank = match case.stock {
        StockShape::Box { min, max } => StockBlank::Box(Aabb3 {
            min: min.into(),
            max: max.into(),
        }),
        StockShape::Cylinder { start, end, radius } => StockBlank::Cylinder {
            start: start.into(),
            end: end.into(),
            radius,
        },
    };
    let stock = AnalyticStock::new(blank, budget.total()).unwrap();
    let assembly = case.tool(&job.tool.0).unwrap().assembly().unwrap();
    let machine = profiles::named(MACHINE).unwrap();
    let mut scene = ClearanceScene::new();
    scene
        .add_part("target", &case.part, 0.0, job.allowance)
        .unwrap();
    for fixture in &case.fixtures {
        scene
            .add_mesh(&fixture.name, ObstacleKind::Fixture, &fixture.mesh, 0.0)
            .unwrap();
    }
    let mut env = PlanEnv {
        part: &case.part,
        part_bvh: scene.part_bvh(&case.part).unwrap(),
        scene: &scene,
        pose_obstacles: None,
        assembly: &assembly,
        admissible: &MachineAdmissible {
            model: &machine,
            setup: &Setup::default(),
        },
        tolerance: budget,
        stock: Some(&stock),
        cancellation: Default::default(),
        progress: None,
    };
    let options = PlanOptions::default();
    let (report, stats) = if let Some(links) = link_options {
        let linker = StandardLinker::new(links, Some(&stock));
        let plan = strategy.plan(job, &mut env, &linker, &options)?;
        (plan.report, plan.stats)
    } else {
        // S4 measures the flank solver and checked poses before stock entry.
        let (_, stats) = resolve_with_stats(job, &env, &options)?;
        (strategy.report().expect("swarf generated a report"), stats)
    };
    let times = stats.timings;
    let plan_time_s = (times.pattern_ms
        + times.axis_ms
        + times.contact_ms
        + times.clearance_ms
        + times.selection_ms
        + times.smoothing_ms
        + times.linking_ms
        + times.validation_ms)
        / 1000.0;
    eprintln!(
        "{}/{} plan {plan_time_s:.6} s, {times:?}",
        case.id, job.op.0
    );
    assert!(stats.work.passes > 0);
    assert!(stats.work.guide_samples > 0);
    assert!(report.pose_gouge_checks > 0);
    if std::env::var_os("CHIPWISE_ENFORCE_PLAN_BUDGET").is_some_and(|value| value == "1") {
        assert!(
            plan_time_s < budget_s,
            "{} exceeded {budget_s}s: {plan_time_s}s",
            case.id
        );
    }
    Ok(report)
}

fn assert_full_replay(run: &GateRun, case: &Case, machine: &str, dialect: &str) {
    assert!(
        run.failure.is_none(),
        "{} {machine}/{dialect}: {:?}",
        case.id,
        run.failure
    );
    assert!(run.stages.contains(&Stage::Verify));
    for name in ["validation", "l5/tip", "l5/axis", "stock_removed"] {
        assert!(
            run.gates.iter().any(|gate| gate.name == name && gate.pass),
            "{name}"
        );
    }
}

fn check_developable(case: Case, link_options: LinkOptions) {
    let strategy = face_strategy(options());
    let chart = chart();
    let job = op(&case, &chart, &strategy);
    let selected = selection(&case, WALL_FACE);
    let selection_scope = job.with_selection(&selected);
    let job = selection_scope.as_input();
    let expected =
        with_plan_stats(&case, &job, &strategy, Some(link_options.clone()), 1.0).unwrap();
    let prediction = deviation(&expected, true);
    compare_deviation(&case, WALL_FACE, "predicted", prediction, 0.001);
    assert!(
        prediction
            .into_iter()
            .all(|value| value <= case.tolerance_mm),
        "{}: {expected:?}",
        case.id
    );
    for machine in MACHINES {
        let runs = replay_dialects(
            &case,
            &job,
            WALL_FACE,
            machine,
            &DIALECTS,
            COUPON_PITCH_MM,
            link_options.clone(),
        );
        assert_eq!(runs.len(), DIALECTS.len());
        assert_eq!(runs[0].stages.last(), Some(&Stage::Determinism));
        for (dialect, run) in DIALECTS.into_iter().zip(runs) {
            assert_full_replay(&run, &case, machine, dialect);
            let metrics = run.metrics.as_ref().unwrap();
            let wall = &metrics.faces[WALL_FACE];
            let neighbours = &metrics.faces["neighbours"];
            let simulated = [wall.gouge_max_mm, wall.leftover_max_mm];
            compare_deviation(&case, WALL_FACE, "posted", simulated, 0.001);
            eprintln!(
                "{} {machine}/{dialect} prediction {prediction:.6?}, replay {simulated:.6?}",
                case.id
            );
            assert_eq!(neighbours.gouge_max_mm, 0.0);
            assert_eq!(neighbours.gouge_volume_mm3, 0.0);
            assert!(
                simulated
                    .into_iter()
                    .all(|value| value <= case.tolerance_mm),
                "{} {machine}/{dialect}",
                case.id
            );
        }
    }
}

#[test]
fn swarf_tilted_plane_posts_and_replays() {
    check_developable(coupons::tilted_plane().unwrap(), links());
}

#[test]
fn swarf_drafted_wall_posts_and_replays() {
    check_developable(coupons::drafted_wall().unwrap(), links());
}

#[test]
fn swarf_cylinder_posts_and_replays() {
    check_developable(coupons::cylinder().unwrap(), links());
}

#[test]
fn swarf_cone_posts_and_replays() {
    let mut case = coupons::cone().unwrap();
    // The tilted withdrawal has to clear the incoming stock envelope.
    case.tools[0].definition.geometry.flute_length = Some(6.0);
    case.tools[0].definition.stickout = Some(8.0);
    check_developable(case, planar_clearance_links(3.0, 6.0));
}

fn sampled(curve: Curve3) -> Vec<Point3> {
    let length = curve.length();
    (0..=32)
        .map(|index| curve.point_at(length * f64::from(index) / 32.0))
        .collect()
}

#[test]
fn swarf_twisted_guides_refinement_improves_two_point() {
    let case = coupons::twisted().unwrap();
    let (upper, lower) = coupons::twisted_guides().unwrap();
    let mut values = Vec::new();
    for max_tilt_deg in [0.0, 4.0] {
        let strategy = Swarf::new(
            SwarfInput::Guides {
                lower: sampled(lower),
                upper: sampled(upper),
            },
            SwarfOptions {
                max_tilt_deg,
                ..options()
            },
        );
        let chart = chart();
        let job = op(&case, &chart, &strategy);
        let selected = selection(&case, WALL_FACE);
        let selection_scope = job.with_selection(&selected);
        let job = selection_scope.as_input();
        let plan = with_plan_stats(&case, &job, &strategy, None, 1.0).unwrap();
        let two_point = deviation(&plan, false);
        let refined = deviation(&plan, true);
        assert!(
            two_point
                .into_iter()
                .chain(refined)
                .all(|value| value <= coupons::TWIST_MAX_ERROR_MM),
            "{plan:?}"
        );
        eprintln!(
            "{} {max_tilt_deg}° max tilt, two point {two_point:.6?}, refined {refined:.6?}",
            case.id
        );
        values.push((two_point, refined));
    }
    let [disabled, enabled] = values.as_slice() else {
        unreachable!()
    };
    let worst = |error: [f64; 2]| error[0].max(error[1]);
    assert_eq!(disabled.0, disabled.1);
    assert_eq!(disabled.0, enabled.0);
    assert!(worst(enabled.1) + 1e-5 < worst(disabled.1));
    compare_deviation(&case, WALL_FACE, "two_point", enabled.0, 0.00005);
    compare_deviation(&case, WALL_FACE, "predicted", enabled.1, 0.00005);
}

#[test]
fn swarf_draft_selection_only_cuts_the_named_wall() {
    let case = coupons::drafted_wall().unwrap();
    let strategy = face_strategy(SwarfOptions {
        floor_offset_mm: 0.02,
        ..options()
    });
    let chart = chart();
    let job = op(&case, &chart, &strategy);
    let mut selected = selection(&case, WALL_FACE);
    selected.avoid.push(Avoid {
        name: "protected opposite wall".into(),
        geometry: AvoidGeometry::Faces(vec![FaceId(4)]),
        clearance: 0.05,
    });
    let selection_scope = job.with_selection(&selected);
    let job = selection_scope.as_input();
    let run = replay(
        &case,
        &job,
        WALL_FACE,
        MACHINE,
        POST,
        COUPON_PITCH_MM,
        links(),
    );
    assert_full_replay(&run, &case, MACHINE, POST);
    let mut cuts = 0;
    for span in cut_spans(run.canonical.as_ref().unwrap()) {
        match span {
            Span::ConstantAxis { moves, .. } => {
                for motion in moves.iter().filter(|motion| motion.kind == MoveKind::Cut) {
                    cuts += 1;
                    assert_eq!(motion.tag.source, [WALL_ID.0]);
                }
            }
            Span::Simultaneous { samples, .. } => {
                for motion in samples.iter().filter(|motion| motion.kind == MoveKind::Cut) {
                    cuts += 1;
                    assert_eq!(motion.tag.source, [WALL_ID.0]);
                }
            }
            _ => {}
        }
    }
    assert!(cuts > 0);
    let deviation = &run.metrics.unwrap().faces["neighbours"];
    assert_eq!(deviation.gouge_volume_mm3, 0.0);
}

#[derive(Clone, Copy, Debug)]
enum Mutation {
    VerticalAxis,
    InwardNormal,
}

struct Mutated<'a> {
    strategy: &'a Swarf,
    change: Mutation,
}

impl Pattern for Mutated<'_> {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        self.strategy.generate(ctx)
    }

    fn generate_scene_poses(
        &self,
        ctx: &PatternCtx<'_>,
        job: &OpInput<'_>,
        env: &PlanEnv<'_>,
        scheduling: Option<chipwise_camcore::pattern::SchedulingConstraints>,
    ) -> Option<Result<Vec<Pass>, PlanError>> {
        self.strategy
            .generate_scene_poses(ctx, job, env, scheduling)
            .map(|result| {
                let mut passes = result?;
                for pass in &mut passes {
                    let Pass::Poses { samples, .. } = pass else {
                        panic!("Expected explicit swarf poses")
                    };
                    for sample in samples {
                        match self.change {
                            Mutation::VerticalAxis => sample.axis = Unit3::Z,
                            Mutation::InwardNormal => {
                                let normal = sample.contact.as_ref().unwrap().normal;
                                sample.tip -=
                                    normal.get() * 2.0 * ctx.cutter.profile().max_radius();
                            }
                        }
                    }
                }
                Ok(passes)
            })
    }
}

#[test]
fn swarf_draft_mutations_detect_vertical_axis_and_inward_offset() {
    let case = coupons::drafted_wall().unwrap();
    let chart = chart();
    let strategy = face_strategy(options());
    let selected = selection(&case, WALL_FACE);
    for change in [Mutation::VerticalAxis, Mutation::InwardNormal] {
        let pattern = Mutated {
            strategy: &strategy,
            change,
        };
        let job = op(&case, &chart, &pattern);
        let selection_scope = job.with_selection(&selected);
        let job = selection_scope.as_input();
        let run = replay(
            &case,
            &job,
            WALL_FACE,
            MACHINE,
            POST,
            COUPON_PITCH_MM,
            links(),
        );
        let failure = run.failure.as_ref().expect("draft mutation should fail");
        eprintln!("{change:?}: {failure}");
        match failure.stage {
            Stage::Plan => assert!(
                failure.detail.contains("(Clearance)") && failure.detail.contains("cutting edge"),
                "{failure}"
            ),
            Stage::Verify => assert!(
                run.gates.iter().any(|gate| {
                    !gate.pass
                        && (gate.name.contains("gouge") || gate.name.starts_with("leftover/"))
                }),
                "{failure}"
            ),
            _ => panic!("{change:?}: {failure}"),
        }
    }
}

/// Both flanks planned and their predicted deviation checked, with the
/// pressure side posted and replayed, for the suite.
#[test]
fn swarf_blade_flanks_predict_both_sides_and_replay_the_pressure_side() {
    check_blade_flanks(1);
}

#[test]
#[ignore = "release oracle: both blade flanks posted and replayed"]
fn swarf_blade_flanks_report_predicted_and_posted_deviation() {
    check_blade_flanks(2);
}

/// Plan a swarf cut on the pressure and the suction flank of the blade and
/// compare each predicted deviation with its pinned value. Post and replay
/// the first `replayed` of them. Check the physical reach of each reported
/// gouge witness before comparing the two pinned, sampled deviations.
fn check_blade_flanks(replayed: usize) {
    let mut case = coupon::cases()
        .into_iter()
        .find(|case| case.id == BLADE_CASE_ID)
        .unwrap();
    // Existing ball-finishing reference checks are scoped to that operation.
    case.cusp.clear();
    let chart = chart();
    for (index, face) in AIRFOIL_FACES[..2].iter().enumerate() {
        let pressure = *face == AIRFOIL_FACES[0];
        let strategy = face_strategy(SwarfOptions {
            near_ruled_tolerance_mm: 1.0,
            max_segment_mm: if pressure { 0.8 } else { 0.28 },
            // Suction-side chords below this trim could not be certified
            // within the existing finishing tolerance on the long flute.
            floor_offset_mm: if pressure { 0.6 } else { 8.0 },
            max_tilt_deg: if pressure { 3.0 } else { 1.0 },
            direction: if pressure {
                SwarfDirection::Conventional
            } else {
                SwarfDirection::Climb
            },
            ..SwarfOptions::default()
        });
        let mut job = op(&case, &chart, &strategy);
        job.op.0 = format!("swarf-{face}");
        job.tool = ToolId(SWARF_TOOL_ID.into());
        job.feeds.cut = 600.0;
        let selected = selection(&case, face);
        let selection_scope = job.with_selection(&selected);
        let job = selection_scope.as_input();
        let mut link_options = planar_clearance_links(if pressure { 10.0 } else { 28.0 }, 80.0);
        if !pressure {
            link_options.leads.inbound.insert(
                1,
                LeadStyle::Ramp {
                    length: 16.0,
                    angle: 28.0_f64.to_radians(),
                },
            );
        }
        let plan =
            with_plan_stats(&case, &job, &strategy, Some(link_options.clone()), 5.0).unwrap();
        let prediction = deviation(&plan, true);
        compare_deviation(&case, face, "predicted", prediction, 0.001);
        if index >= replayed {
            continue;
        }
        let run = replay(&case, &job, face, MACHINE, POST, 0.22, link_options);
        assert!(
            run.stages.contains(&Stage::Simulate),
            "{face}: {:?}",
            run.failure
        );
        let metrics = run.metrics.as_ref().unwrap();
        let observed = &metrics.faces[*face];
        let simulated = [observed.gouge_max_mm, observed.leftover_max_mm];
        eprintln!(
            "{} {face}, predicted {prediction:.6?}, simulated {simulated:.6?}, gates {:?}",
            case.id, run.gates
        );
        assert_eq!(
            run.failure.as_ref().map(|failure| failure.stage),
            Some(Stage::Verify)
        );
        let failed: Vec<_> = run
            .gates
            .iter()
            .filter(|gate| !gate.pass)
            .map(|gate| gate.name.as_str())
            .collect();
        let maximum = format!("leftover/{}/{face}", job.op.0);
        let mean = format!("leftover-mean/{}/{face}", job.op.0);
        assert_eq!(failed, [maximum.as_str(), mean.as_str()]);
        witness::check_posted_gouge(&case, face, &run);
        compare_deviation(&case, face, "posted", simulated, 0.001);
        for name in [
            "validation",
            "gouge/tolerance",
            "l5/tip",
            "l5/axis",
            "stock_removed",
        ] {
            assert!(
                run.gates.iter().any(|gate| gate.name == name && gate.pass),
                "{face}: {name}"
            );
        }
        assert!(
            metrics.collisions.is_empty(),
            "{face}: {:?}",
            metrics.collisions
        );
        assert!(simulated.into_iter().any(|value| value > case.tolerance_mm));
    }
}
