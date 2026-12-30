//! A prepared stock crossing through the public Engine. The preparatory
//! strategy supplies fixed line geometry. The drill is the built-in planner.
use std::sync::Arc;

use chipwise::{
    Document, Engine, EngineOptions, Job, Part, Plan, PlanControl, Posted, Verification,
    brep::{Curve, PartBuilder, Surface, Use},
    job::{OperationTargets, Stock, StockAccuracy},
    strategy::{
        self, OpKind, Pass, Pattern, PatternCtx, PlanChain, PlanError, PlannedOperation, Strategy,
        StrategyError, StrategyInput,
    },
};
use chipwise_camcore::{
    axis::SolverAxes,
    chart::PlaneChart,
    link::LinkOptions,
    pattern::PassInfo,
    pipeline::{CollisionResponse, MoveFeeds, OpInput},
};
use chipwise_geom::{Point3, Rigid, Unit3, Vec3, glam::DQuat};
use chipwise_toolpath::{Feed, MoveKind, OpId, PoseSample, ToolId};
use serde_json::json;

const LOW: f64 = 0.625;
const HIGH: f64 = 3.625;

// A target below the path, independent of the stock the prefix leaves.
fn target(z: f64) -> Part {
    let (a, b, c) = (4., 4., 0.02);
    let mut builder = PartBuilder::new();
    let vertices = std::array::from_fn::<_, 8, _>(|i| {
        builder.vertex([
            if i & 1 != 0 { a } else { 0. },
            if i & 2 != 0 { b } else { 0. },
            if i & 4 != 0 { c } else { 0. } + z,
        ])
    });
    let [x0, x1, x2, x3, y0, y1, y2, y3, z0, z1, z2, z3] = [
        (0, 1),
        (2, 3),
        (4, 5),
        (6, 7),
        (0, 2),
        (1, 3),
        (4, 6),
        (5, 7),
        (0, 4),
        (1, 5),
        (2, 6),
        (3, 7),
    ]
    .map(|(from, to)| {
        builder
            .edge(Curve::Line, vertices[from], vertices[to])
            .unwrap()
    });
    let (f, r) = (Use::forward, Use::reverse);
    let x = [1., 0., 0.];
    let y = [0., 1., 0.];
    for (id, origin, normal, x, perimeter) in [
        (
            "bottom",
            [0., 0., z],
            [0., 0., -1.],
            x,
            [f(y0), f(x1), r(y1), r(x0)],
        ),
        (
            "top",
            [0., 0., (c + z)],
            [0., 0., 1.],
            x,
            [f(x2), f(y3), r(x3), r(y2)],
        ),
        (
            "front",
            [0., 0., z],
            [0., -1., 0.],
            x,
            [f(x0), f(z1), r(x2), r(z0)],
        ),
        ("back", [0., b, z], y, x, [f(z2), f(x3), r(z3), r(x1)]),
        (
            "left",
            [0., 0., z],
            [-1., 0., 0.],
            y,
            [f(z0), f(y2), r(z2), r(y0)],
        ),
        ("right", [a, 0., z], x, y, [f(y1), f(z3), r(y3), r(z1)]),
    ] {
        builder
            .face(
                id,
                Surface::Plane { origin, normal, x },
                false,
                &[&perimeter],
            )
            .unwrap();
    }
    builder.build("clearance coupon").unwrap()
}

#[derive(Clone, Copy)]
struct Square {
    offset: f64,
    radial_extra: f64,
}

impl Square {
    fn centered(radial_extra: f64) -> Self {
        Self {
            offset: 0.,
            radial_extra,
        }
    }

    fn sides(self) -> (f64, f64) {
        (
            self.offset - self.radial_extra,
            4. + self.offset + self.radial_extra,
        )
    }
}

impl Pattern for Square {
    fn generate(&self, _: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        let (lo, hi) = self.sides();
        let z = 0.125;
        // Include a cut lead from the air. The first side remains one line,
        // so the extra stroke never removes anything above the central witness.
        let samples = [
            [-3.0, lo, z],
            [hi, lo, z],
            [hi, hi, z],
            [lo, hi, z],
            [lo, lo, z],
        ]
        .into_iter()
        .map(|point| PoseSample {
            tip: Point3::from_array(point),
            axis: Unit3::Z,
            kind: MoveKind::Cut,
            feed: Feed::PerMinute(600.),
            contact: None,
            tag: Default::default(),
        })
        .collect();
        Ok(vec![Pass::Poses {
            info: PassInfo::cut(0, z),
            samples,
        }])
    }
}

impl Strategy for Square {
    fn plan(
        &self,
        input: StrategyInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, StrategyError> {
        let tool = input.require_tool_id("Select the preparation mill.")?;
        let chart =
            PlaneChart::new(Rigid::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap());
        let op = OpInput {
            op: OpId(input.operation.id().into()),
            tool: ToolId(tool.into()),
            chart: &chart,
            region: None,
            policy: &SolverAxes,
            projection: Default::default(),
            fit_located_arcs: false,
            pattern: self,
            collision_response: CollisionResponse::Fail,
            allowance: 0.,
            depth: 0.125,
            feeds: MoveFeeds {
                cut: 600.,
                lead: 600.,
                plunge: 100.,
                ramp: 100.,
                link: 400.,
                retract: 300.,
                rapid: None,
            },
            clearance_margin: 2.,
            parameters: Default::default(),
        };
        chain(&op, LinkOptions::default()).map(|path| path.with_spindle_rpm(1200.))
    }
}

fn job(blank_bottom: f64, hole_bottom: f64, y: f64) -> Job {
    let mut job: Job = serde_json::from_value(json!({
        "schema_version": 2, "machine": "pm728vt", "material": "aluminum", "workholding": "none",
        "setups": [{"id": "top", "work_offset": "G54",
            "axes": {"z": {"direction": [0.,0.,1.]}, "x": {"direction": [1.,0.,0.]}},
            "origin": {"custom": [0.,0.,0.]}}]
    }))
    .unwrap();
    job.stock = Stock::Bounds {
        min: [0., 0., blank_bottom],
        max: [4., 4., 1.],
    };
    job.stock_accuracy = StockAccuracy::Custom(0.5);
    job.finish_tolerance_mm = 0.010;
    job.tool_library.tools.push(json!({
        "type": "drill", "name": "0.9 mm drill", "id": "pillar-drill", "number": 54,
        "diameter": 0.9, "point_angle": 118., "flute_length": 3., "flutes": 2,
        "shank_diameter": 0.9, "stickout": 5., "overall_length": 35., "holder_length": 20.,
        "holder_diameter": 10., "tool_material": "carbide"
    }));
    job.add_operation(
        "facing",
        "top",
        OperationTargets::default(),
        None,
        json!({"tool": "em4", "feed_mm_min": 600., "spindle_rpm": 1200.})
            .as_object()
            .unwrap()
            .clone(),
    )
    .unwrap();
    job.add_operation(
        "drilling",
        "top",
        serde_json::from_value(json!({
        "axial": {"mode": "points", "points": [
            {"id": "left", "position": [0.8,y,0.125], "bottomZ": hole_bottom},
            {"id": "right", "position": [3.2,y,0.125], "bottomZ": hole_bottom}
        ]}}))
        .unwrap(),
        None,
        json!({"tool": "pillar-drill", "feed_mm_min": 100., "spindle_rpm": 1200.,
            "clearance_mm": HIGH, "heights": {"retract": {"from": "origin", "offset": LOW}}})
        .as_object()
        .unwrap()
        .clone(),
    )
    .unwrap();
    job
}

struct Observed {
    plan: Plan,
    verification: Verification,
    post: Posted,
}

fn run(
    square: Square,
    blank_bottom: f64,
    hole_bottom: f64,
    target_bottom: f64,
    y: f64,
) -> Observed {
    let doc = Document::new(target(target_bottom), job(blank_bottom, hole_bottom, y));
    let mut strategies = strategy::defaults();
    strategies.register(OpKind::Facing, square);
    let mut options = EngineOptions::default();
    options.strategies = Some(Arc::new(strategies));
    let engine = Engine::new(options);
    let mut control = PlanControl::default();
    control.record_stock = true;
    let plan = engine.plan(&doc, &control).unwrap();
    let verification = engine.verify(&doc, &plan, &Default::default()).unwrap();
    let post = engine
        .evaluate_post(&doc, &plan, &verification, &Default::default())
        .unwrap();
    assert_eq!(plan.planned().operation_outcomes[0]["status"], "planned");
    assert!(plan.stock_before(&doc.job().operations[1].id).is_some());
    Observed {
        plan,
        verification,
        post,
    }
}

/// Returned intervals bound remaining material above the floor of the
/// nominal cutting sweeps. Inverted intervals mean the opposing strokes
/// overlap and cover that section of the blank.
fn decoded_preparation(observed: &Observed, square: Square) -> [[f64; 2]; 2] {
    let moves = &observed.verification.setups()[0].motion().moves;
    // The post must contain the actual prepared square at Z0.125, followed
    // by the drill. The first side includes its lead from outside the blank.
    let prep: Vec<_> = moves
        .iter()
        .filter(|m| {
            m.op == Some(0)
                && !m.is_non_cutting()
                && (m.from[2] - 0.125).abs() < 1e-6
                && (m.to[2] - 0.125).abs() < 1e-6
        })
        .collect();
    assert_eq!(prep.len(), 4);
    let (lo, hi) = square.sides();
    for (motion, (x, y)) in prep.iter().zip([(hi, lo), (hi, hi), (lo, hi), (lo, lo)]) {
        assert!((motion.to[0] - x).abs() < 0.00011 && (motion.to[1] - y).abs() < 0.00011);
    }

    for (motion, fixed) in prep.iter().zip([1, 0, 1, 0]) {
        assert_eq!(motion.from[fixed], motion.to[fixed]);
    }
    let x = [prep[3].to[0] + 2., prep[1].to[0] - 2.];
    let y = [prep[0].to[1] + 2., prep[2].to[1] - 2.];
    [x, y]
}

fn released_drill_crossing(observed: &Observed, square: Square) -> f64 {
    let setup = &observed.verification.setups()[0];
    let decision = &observed.post.decisions[0];
    assert!(decision.eligible, "{decision:?}");
    assert_eq!(observed.post.files.len(), 1);
    assert_eq!(observed.plan.toolpaths("top").len(), 2);
    assert_eq!(decision.operations.len(), 2);
    assert!(
        decision
            .operations
            .iter()
            .all(|op| op.planned && op.emitted)
    );
    assert!(setup.posted() && setup.stock_chain_complete());
    assert!(!setup.findings().any(|finding| finding.blocks_post()));
    assert!(decision.program_identity.is_some());
    assert_eq!(decision.program_identity, decision.replayed_identity);
    decoded_preparation(observed, square);
    let moves = &setup.motion().moves;

    let drilled: Vec<_> = moves
        .iter()
        .filter(|m| m.op == Some(1) && !m.is_non_cutting())
        .collect();
    assert_eq!(drilled.len(), 2);
    assert!((drilled[0].to[0] - 0.8).abs() < 1e-6 && (drilled[1].to[0] - 3.2).abs() < 1e-6);
    // Both actual bottom withdrawals must end above the base along their
    // original axis. Changing the lateral route must preserve the cuts.
    for plunge in drilled {
        let retract = moves
            .iter()
            .find(|m| m.op == Some(1) && m.is_non_cutting() && m.from[..3] == plunge.to[..3])
            .expect("posted axial withdrawal");
        assert_eq!(retract.from[..2], retract.to[..2]);
        assert!(retract.to[2] >= LOW - 1e-6);
    }
    let mut crossings = moves.iter().filter(|m| {
        m.op == Some(1)
            && m.is_non_cutting()
            && (m.from[0] - 0.8).abs() < 1e-6
            && (m.to[0] - 3.2).abs() < 1e-6
    });
    let crossing = crossings.next().expect("posted inter-hole rapid");
    assert!(crossings.next().is_none());
    crossing.from[2].min(crossing.to[2])
}

#[test]
fn engine_releases_clear_low_rapid_and_safe_raised_rapid() {
    let clear = Square::centered(-0.1);
    let hidden = Square::centered(0.1);
    let open = run(clear, -0.5, -0.2, -0.3, 2.25);
    let pillar = run(hidden, -0.5, -0.2, -0.3, 2.25);
    assert!((released_drill_crossing(&open, clear) - LOW).abs() < 1e-6);
    assert!(released_drill_crossing(&pillar, hidden) > 1.);
}

#[test]
fn engine_releases_both_holes_in_a_thin_wafer() {
    // The pointed drill enters stock above the target by 0.05 mm, greater
    // than the 0.01 mm job tolerance.
    let clear = Square::centered(-0.1);
    let observed = run(clear, 0., 0.075, 0., 2.25);
    assert!((released_drill_crossing(&observed, clear) - LOW).abs() < 1e-6);
}

#[test]
fn sub_pitch_pillar_cannot_release_the_low_rapid() {
    // On the native XY lattice, cell centers lie at 2 and 2 + pitch.
    // The narrower pillar is centered between them on both axes.
    let pitch = 4. / 283.;
    let center = 2. + pitch / 2.;
    let clear = Square {
        offset: pitch / 2.,
        radial_extra: -pitch / 4.,
    };
    let hidden = Square {
        radial_extra: pitch / 4.,
        ..clear
    };
    let open = run(clear, 0., 0.075, 0., 2.);
    let pillar = run(hidden, 0., 0.075, 0., 2.);
    let open_xy = decoded_preparation(&open, clear);
    assert!(open_xy.into_iter().all(|[lo, hi]| lo > hi + 0.006));
    let pillar_xy = decoded_preparation(&pillar, hidden);
    for [lo, hi] in pillar_xy {
        // Actual decoded walls leave a positive nominal interval, even
        // after post rounding. Each boundary is inside the two ray planes.
        assert!(2. < lo && lo + 0.003 < center && center + 0.003 < hi && hi < 2. + pitch);
    }
    // Witness at (center, center, 0.8). At LOW, the 118-degree point extends
    // more than 0.28 mm radially at that Z, while the witness is only half a
    // pitch from the crossing's Y. The first hole stays over a millimetre
    // away, so it cannot have removed the witness before that rapid.
    assert!((released_drill_crossing(&open, clear) - LOW).abs() < 1e-6);

    let outcome = &pillar.plan.planned().operation_outcomes[1];
    if outcome["status"] == "planned" {
        let crossing = released_drill_crossing(&pillar, hidden);
        assert!(
            crossing > 1.,
            "released blocked crossing at Z{crossing}; decoded stock {pillar_xy:?}"
        );
    } else {
        assert!(outcome.planning_finding.is_some(), "{outcome:?}");
        assert!(!pillar.post.decisions[0].operations[1].emitted);
    }
}

/// The same Engine sees both siblings. The square's half-width follows
/// the authored stepover, while the drill and every sampled ray agree.
/// Only one shape leaves a sub-pitch web across the requested low rapid.
#[test]
fn the_cached_drill_rechecks_a_sibling_prefix_before_low_travel() {
    struct AdjustableSquare;
    const PITCH: f64 = 4. / 283.;
    impl Strategy for AdjustableSquare {
        fn plan(
            &self,
            input: StrategyInput<'_>,
            chain: &PlanChain<'_>,
        ) -> Result<PlannedOperation, StrategyError> {
            let half_width = input
                .operation
                .overrides()
                .get("stepover_mm")
                .and_then(|v| v.as_f64())
                .unwrap();
            Square {
                offset: PITCH / 2.,
                radial_extra: half_width - 2.,
            }
            .plan(input, chain)
        }
    }
    let engine = || {
        let mut strategies = strategy::defaults();
        strategies.register(OpKind::Facing, AdjustableSquare);
        let mut options = EngineOptions::default();
        options.strategies = Some(Arc::new(strategies));
        options.stock_cache_bytes = Some(0);
        Engine::new(options)
    };
    let base = Document::new(target(0.), job(0., 0.075, 2.));
    let sibling = |web| {
        let mut doc = base.clone();
        doc.edit(|job| {
            let radius = 2. + if web { PITCH / 4. } else { -PITCH / 4. };
            job.operations[0]
                .overrides
                .insert("stepover_mm".into(), json!(radius));
        });
        doc
    };
    let (clear, web) = (sibling(false), sibling(true));
    assert_eq!(clear.rev(), web.rev());
    let session = engine();
    let mut prior = None;
    for (doc, blocked) in [(&clear, false), (&web, true), (&clear, false), (&web, true)] {
        if blocked {
            let mut control = PlanControl::default();
            let stop = control.cancel.clone();
            control.progress = Some(Arc::new(move |step| {
                if step.done == 1 {
                    stop.cancel();
                }
            }));
            assert!(matches!(
                session.plan(doc, &control),
                Err(chipwise::Error::Canceled)
            ));
        }
        let check = |engine: &Engine| {
            let mut control = PlanControl::default();
            control.record_stock = true;
            let plan = engine.plan(doc, &control).unwrap();
            let verification = engine.verify(doc, &plan, &Default::default()).unwrap();
            let post = engine
                .evaluate_post(doc, &plan, &verification, &Default::default())
                .unwrap();
            Observed {
                plan,
                verification,
                post,
            }
        };
        let (warm, fresh) = (check(&session), check(&engine()));
        assert_eq!(
            json!(warm.plan.planned().programs),
            json!(fresh.plan.planned().programs)
        );
        assert_eq!(json!(warm.post.decisions), json!(fresh.post.decisions));
        assert!(
            warm.post
                .files
                .iter()
                .map(|f| &f.text)
                .eq(fresh.post.files.iter().map(|f| &f.text))
        );
        let before = &warm.plan.planned().programs[0].stock_before[&doc.job().operations[1].id];
        let material = before.material_fingerprint().unwrap();
        let prefix = before.continuous_stock().unwrap().fingerprint().unwrap();
        if let Some((rays, history)) = prior {
            assert_eq!(material, rays);
            assert_ne!(prefix, history);
        }
        prior = Some((material, prefix));
        let square = Square {
            offset: PITCH / 2.,
            radial_extra: if blocked { PITCH / 4. } else { -PITCH / 4. },
        };
        if !blocked {
            assert!((released_drill_crossing(&warm, square) - LOW).abs() < 1e-6);
        } else if warm.plan.planned().operation_outcomes[1]["status"] == "planned" {
            assert!(released_drill_crossing(&warm, square) > 1.);
        } else {
            assert!(
                warm.plan.planned().operation_outcomes[1]
                    .planning_finding
                    .is_some()
            );
            assert!(!warm.post.decisions[0].operations[1].emitted);
        }
    }
}
