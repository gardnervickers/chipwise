use std::{
    f64::consts::{FRAC_PI_2, TAU},
    time::Instant,
};

use chipwise_camcheck::{
    Case, cases,
    coupon::blade::{AIRFOIL_FACES, BLADE_CASE_ID, BladeParams},
};
use chipwise_camcore::{
    axis::{AxisCtx, AxisPolicy, AxisRequest, LeadLean, MachineAdmissible, PassPoint},
    chart::{Chart, ChartGeometry, ChartPoint, LiftedPolyline, Metric2},
    link::{EntryStyle, LeadStyle, LinkOptions},
    pattern::{Pass, PassInfo, Pattern, PatternCtx},
    pipeline::{CollisionResponse, OpInput, PlanEnv, PlanError, resolve},
};
use chipwise_contact::{ClearanceScene, ObstacleKind};
use chipwise_dexel::stock::StockShape;
use chipwise_gate::{GateRun, Slice, Stage};
use chipwise_geom::{
    Aabb3, Bvh, GeomError, Point2, Point3, Polyline2, Polyline3, Unit3, Vec2,
    tolerance::ToleranceBudget,
};
use chipwise_kinematics::{Setup, profiles};
use chipwise_stockview::{AnalyticStock, StockBlank};

use super::operation;

const SPACING_MM: f64 = 0.22;
const MACHINES: [&str; 2] = ["xyzac-table-table", "xyzbc-head-table"];
const WRAP_POLICY: LeadLean = LeadLean {
    lead: 2.0_f64.to_radians(),
    lean: -5.0_f64.to_radians(),
};

struct Wrap(BladeParams);

impl Wrap {
    fn guide(&self) -> Polyline3 {
        let points = (0..=192)
            .map(|i| {
                let turn = f64::from(i) / 192.0;
                let station = (self.0.span_mm - 0.5 - 1.5 * turn) / self.0.span_mm;
                let angle = FRAC_PI_2 + TAU * turn;
                // Stay inside the skin without folding the offset curve at
                // the small curvature radius of the trailing edge.
                self.0.surface(station, angle) - 0.06 * self.0.normal(station, angle).get()
            })
            .collect();
        Polyline3::new(points).unwrap()
    }
}

impl Pattern for Wrap {
    fn generate(&self, _: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        Ok(vec![Pass::Guide {
            info: PassInfo::cut(0, 0.0),
            path: self.guide(),
            projection: None,
        }])
    }
}

struct Sides(BladeParams);

impl Pattern for Sides {
    fn generate(&self, _: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        let tip = self.0.span_mm - 0.2;
        let root = self.0.root_blend_mm + 0.2;
        Ok([FRAC_PI_2, -FRAC_PI_2]
            .into_iter()
            .enumerate()
            .map(|(id, angle)| {
                let points = (0..=32)
                    .map(|i| {
                        let station = (tip + (root - tip) * f64::from(i) / 32.0) / self.0.span_mm;
                        self.0.surface(station, angle) - 0.25 * self.0.normal(station, angle).get()
                    })
                    .collect();
                Pass::Guide {
                    info: PassInfo::cut(id as u32, 0.0),
                    path: Polyline3::new(points).unwrap(),
                    projection: None,
                }
            })
            .collect())
    }
}

// The pattern provides part-frame guides. The chart seeds the locator with a
// local surface normal, including spanwise taper and twist.
struct BladeChart(BladeParams);

impl ChartGeometry for BladeChart {
    fn to_chart(&self, point: Point3) -> Result<Point2, GeomError> {
        let station = (point.z / self.0.span_mm).clamp(0.0, 1.0);
        Ok(Point2::new(station, self.0.section_angle(station, point)))
    }

    fn lift(&self, q: Point2, depth: f64) -> Result<ChartPoint, GeomError> {
        let normal = self.0.normal(q.x, q.y);
        let at = |q: Point2| self.0.surface(q.x, q.y) + depth * self.0.normal(q.x, q.y).get();
        let step = 1e-5;
        let du = (at(q + Vec2::X * step) - at(q - Vec2::X * step)) / (2.0 * step);
        let dv = (at(q + Vec2::Y * step) - at(q - Vec2::Y * step)) / (2.0 * step);
        Ok(ChartPoint {
            point: at(q),
            normal,
            metric: Metric2 {
                uu: du.length_squared(),
                uv: du.dot(dv),
                vv: dv.length_squared(),
            },
        })
    }
}

impl Chart for BladeChart {
    fn nominal_axis(&self, q: Point2, _: f64) -> Result<Unit3, GeomError> {
        Ok(self.0.normal(q.x, q.y))
    }

    fn lift_polyline(&self, _: &Polyline2, _: f64, _: f64) -> Result<LiftedPolyline, GeomError> {
        Err(GeomError::Degenerate {
            what: "blade test uses part-frame guide polylines",
            value_mm: 0.0,
        })
    }
}

struct DesignNormal(LeadLean);

impl AxisPolicy for DesignNormal {
    fn axis(&self, at: &PassPoint, ctx: &AxisCtx<'_>) -> AxisRequest {
        // Use the analytic chart normal. The locator still resolves the
        // tip against the tessellated part with the requested tilted axis.
        self.0.axis(at, ctx)
    }
}

fn blade_case() -> Case {
    cases()
        .into_iter()
        .find(|case| case.id == BLADE_CASE_ID)
        .unwrap()
}

fn finishing_op<'a>(
    case: &Case,
    chart: &'a BladeChart,
    pattern: &'a dyn Pattern,
    policy: &'a dyn AxisPolicy,
) -> OpInput<'a> {
    let mut op = operation(case, &case.operations[0].path.op.0, chart, pattern, policy);
    op.allowance = 0.015;
    op.feeds.cut = 600.0;
    op.collision_response = CollisionResponse::TiltAway {
        max_tilt: 20.0_f64.to_radians(),
        directions: 8,
    };
    op
}

fn blade_slice<'a>(
    case: &'a Case,
    operation: &'a OpInput<'a>,
    target_faces: &'a [String],
    machine: &'a str,
    dialect: &'a str,
) -> Slice<'a> {
    Slice {
        preparation: &[],
        case,
        operation,
        machine,
        dialect,
        // Upright trunnion fixture. The first safe pose is a setup precondition.
        setup: Default::default(),
        assembly: None,
        target_faces,
        spacing_mm: SPACING_MM,
        link_options: LinkOptions {
            leads: chipwise_camcore::link::LeadOptions {
                inbound: vec![
                    LeadStyle::Ramp {
                        length: 20.0,
                        angle: 50.0_f64.to_radians(),
                    },
                    LeadStyle::None,
                ],
                ..Default::default()
            },
            entry: chipwise_camcore::link::EntryOptions {
                styles: vec![EntryStyle::FromOutsideStock { max_distance: 36.0 }],
                ..Default::default()
            },
            ..Default::default()
        },
    }
}

/// The wrap on the table-table machine, for the suite. The wrap is resolved
/// on both machines in `blade_lead_lean_wrap_resolves_at_the_tip`, and the
/// head-table machine posts and replays the swarf coupons.
#[test]
fn blade_lead_lean_wrap_passes_posted_stock_replay_on_the_table_table_machine() {
    check_wrap_replay(&MACHINES[..1]);
}

#[test]
#[ignore = "release oracle: the blade wrap posted and replayed on both machines"]
fn blade_lead_lean_wrap_passes_posted_stock_replay() {
    check_wrap_replay(&MACHINES);
}

/// Plan one wrap near the blade tip and post and replay it on each machine.
fn check_wrap_replay(machines: &[&str]) {
    let blade = BladeParams::default();
    let chart = BladeChart(blade);
    let pattern = Wrap(blade);
    let case = blade_case();
    let op = finishing_op(&case, &chart, &pattern, &WRAP_POLICY);
    let targets = AIRFOIL_FACES.map(String::from);
    for &machine in machines {
        let report = GateRun::run(&blade_slice(&case, &op, &targets, machine, "iso-tcp"));
        let metrics = report
            .metrics
            .as_ref()
            .unwrap_or_else(|| panic!("{machine}: {:?}", report.failure));
        assert!(report.stages.contains(&Stage::Simulate));
        assert!(
            metrics.collisions.is_empty(),
            "{machine}: {:?}",
            metrics.collisions
        );
        // This one near-tip wrap exercises entry and posted motion. The
        // full airfoil coverage and cycle targets belong to the authored
        // blade program in camcheck.
        for gate in &report.gates {
            let full_blade = gate.name.starts_with("leftover/")
                || gate.name.starts_with("leftover-mean/")
                || (gate.name.starts_with("cusp/")
                    && (gate.name.ends_with("/height") || gate.name.ends_with("/coverage")))
                || gate.name == "cycle-time/achievable";
            assert!(gate.pass || full_blade, "{machine}: {gate:?}");
        }
    }
}

#[test]
fn blade_lead_lean_wrap_resolves_at_the_tip() {
    let blade = BladeParams::default();
    let chart = BladeChart(blade);
    let pattern = Wrap(blade);
    let case = blade_case();
    let op = finishing_op(&case, &chart, &pattern, &WRAP_POLICY);
    let guide_length = pattern.guide().length();
    // The single wrap exercises contact near the tip. The authored full
    // blade program in camcheck supplies complete coverage of the blank.
    let tolerance = ToleranceBudget::finishing()
        .scaled_to(case.tolerance_mm)
        .unwrap();
    let StockShape::Box { min, max } = case.stock else {
        panic!("Expected a rectangular blade blank");
    };
    let stock = AnalyticStock::new(
        StockBlank::Box(Aabb3 {
            min: min.into(),
            max: max.into(),
        }),
        tolerance.total(),
    )
    .unwrap();
    let assembly = case.tools[0].assembly().unwrap();
    let part_bvh = Bvh::new(&case.part);
    let mut scene = ClearanceScene::new();
    scene
        .add_part("target", &case.part, 0.0, op.allowance)
        .unwrap();
    for fixture in &case.fixtures {
        scene
            .add_mesh(&fixture.name, ObstacleKind::Fixture, &fixture.mesh, 0.0)
            .unwrap();
    }
    for machine in MACHINES {
        let env = PlanEnv {
            part: &case.part,
            part_bvh: &part_bvh,
            scene: &scene,
            pose_obstacles: None,
            assembly: &assembly,
            admissible: &MachineAdmissible {
                model: &profiles::named(machine).unwrap(),
                setup: &Setup::default(),
            },
            tolerance,
            stock: Some(&stock),
            cancellation: Default::default(),
            progress: None,
        };
        let start = Instant::now();
        let resolved = resolve(&op, &env);
        eprintln!(
            "{}/{machine} resolve time {:.6} s",
            case.id,
            start.elapsed().as_secs_f64()
        );
        let resolved = resolved.unwrap_or_else(|error| panic!("{machine}: {error}"));
        let mut low = f64::INFINITY;
        let mut high = f64::NEG_INFINITY;
        for sample in resolved.passes.iter().flat_map(|pass| &pass.samples) {
            if let Some(contact) = &sample.contact {
                low = low.min(contact.point.z);
                high = high.max(contact.point.z);
            }
        }
        let covered_mm: f64 = resolved
            .passes
            .iter()
            .filter_map(|pass| {
                let params = pass.guide_parameters.as_ref()?;
                Some(params.last()? - params.first()?)
            })
            .sum();
        eprintln!(
            "{machine}: {} pieces, {covered_mm:.6} of {guide_length:.6} mm of guide, contact Z in [{low:.6}, {high:.6}] mm",
            resolved.passes.len()
        );
        assert!(
            low < blade.span_mm - 1.75 && high > blade.span_mm - 0.75,
            "{machine}: resolved contact Z range [{low:.6}, {high:.6}] mm"
        );
    }
}

fn check_split(machine: &str, dialect: &str) {
    let blade = BladeParams::default();
    let chart = BladeChart(blade);
    let pattern = Sides(blade);
    let policy = DesignNormal(LeadLean {
        lead: -5.0_f64.to_radians(),
        lean: 2.0_f64.to_radians(),
    });
    let mut case = blade_case();
    for cusp in &mut case.cusp {
        cusp.along_hint = Unit3::Z;
        cusp.stations_mm = vec![15.0, 35.0, 55.0];
    }
    let op = finishing_op(&case, &chart, &pattern, &policy);
    let targets = AIRFOIL_FACES.map(String::from);
    let report = GateRun::run(&blade_slice(&case, &op, &targets, machine, dialect));
    let failure = report.failure.as_ref().unwrap();
    assert_eq!(
        failure.stage,
        Stage::Verify,
        "{machine}/{dialect} {failure}"
    );
    let metrics = report.metrics.as_ref().unwrap();
    let mut evidence = format!("{machine}/{dialect} {:?}\n", report.stages);
    for gate in &report.gates {
        evidence.push_str(&format!("{gate:?}\n"));
    }
    for collision in &metrics.collisions {
        evidence.push_str(&format!("{collision:?}\n"));
    }
    eprintln!("{evidence}");
    assert!(report.stages.contains(&Stage::Simulate));
    assert!(metrics.collisions.is_empty(), "{evidence}");
    for name in [
        "validation",
        "gouge/tolerance",
        "cycle-time/achievable",
        "l5/tip",
        "l5/axis",
        "stock_removed",
    ] {
        assert!(
            report
                .gates
                .iter()
                .any(|gate| gate.name == name && gate.pass),
            "{name}: {failure}"
        );
    }
    let cycle = report
        .gates
        .iter()
        .find(|gate| gate.name == "cycle-time/achievable")
        .unwrap();
    assert_eq!(cycle.value, Some(metrics.cycle_time_s));
    assert_eq!(cycle.limit, Some(1800.0));
    let lowered_time = report.lowered.as_ref().unwrap().total_time_s;
    assert!(
        (lowered_time - metrics.cycle_time_s).abs() <= 0.01 * metrics.cycle_time_s,
        "{machine}/{dialect}: lowered {lowered_time:.6} s, decoded {:.6} s",
        metrics.cycle_time_s
    );
    assert_eq!(metrics.joint_velocity_warnings, Some(0));
    assert!(metrics.cycle_time_ratio.unwrap() > 0.0);
    // Two diagnostic tracks leave most of the blank. Keep the production
    // face limits in the test so a completed simulation cannot hide this.
    assert!(
        report
            .gates
            .iter()
            .any(|gate| gate.name.starts_with("leftover/") && !gate.pass)
    );
}

#[test]
#[ignore = "stock replay on the full blade blank"]
fn blade_split_runs_through_posted_simulation() {
    std::thread::scope(|scope| {
        for machine in MACHINES {
            for dialect in ["iso-tcp", "linuxcnc-tcp"] {
                scope.spawn(move || check_split(machine, dialect));
            }
        }
    });
}
