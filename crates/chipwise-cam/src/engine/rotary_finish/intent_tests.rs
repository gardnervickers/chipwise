//! Check the operation boundary on a 12 mm bar with a flat 1.5 mm deep.
use super::*;
use crate::{
    Job, Part, analyse_step,
    engine::{
        next_floor::tests::plan_with_stub,
        spec::{
            OpKind,
            params::{LEAVE, MULTIPLE_DEPTHS},
        },
    },
    intent::{MachiningIntent, Target, WrappedStrokeSource},
};
use chipwise_camcore::pattern::{Pass, PatternCtx};
use chipwise_cutter::{Cutter, CutterShape};
use chipwise_geom::tolerance::ToleranceBudget;
use serde_json::json;

fn bar() -> Part {
    analyse_step(include_bytes!(
        "../../../../../cam/fixtures/coupons/bar-flat-short.step"
    ))
    .unwrap()
}

// Supply the operation test harness with a rotary and an actual part. The
// chain inspects the generated pattern without linking or posting.
struct BarPlanner<'a>(&'a Part);

impl NextPlanner for BarPlanner<'_> {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        let job = Job {
            machine: "pm728vt".into(),
            stock: serde_json::from_value(json!({
                "kind": "round", "axis": "x", "diameter": {"fixed": 14.}, "length": {"grow": 0.5},
            }))
            .unwrap(),
            ..Default::default()
        };
        let planner = (input.operation.kind().spec().planner)();
        planner.plan(
            NextPlanInput {
                job: &job,
                part: self.0,
                stock: &job.stock,
                stock_bounds: self.0.bbox,
                machine: &crate::cutting::machine_profile(&job.machine).unwrap(),
                machine_definition: job.machine_definition().unwrap(),
                ..input
            },
            chain,
        )
    }
}

fn inspect(
    part: &Part,
    kind: OpKind,
    geometry: Value,
    chain: &PlanChain<'_>,
) -> Result<Target, NextPlanError> {
    inspect_with(part, kind, geometry, json!({(LEAVE.key()):0.125}), chain)
}

fn inspect_with(
    part: &Part,
    kind: OpKind,
    geometry: Value,
    overrides: Value,
    chain: &PlanChain<'_>,
) -> Result<Target, NextPlanError> {
    let planned = plan_with_stub(
        &BarPlanner(part),
        &geometry,
        Some(&json!({"id":"em3", "diameter":3.})),
        &json!({
            "kind": kind,
            "overrides": overrides,
            "calculated":{"feed_mm_min":100., "plunge_mm_min":50., "spindle_rpm":1000., "stepdown_mm":0.5, "stepover_mm":1.}
        }),
        chain,
    )?;
    let intent = planned.intent().expect("retained objective");
    assert_eq!(intent.kind, kind);
    assert_eq!(planned.spindle_rpm, Some(1000.));
    let decoded: MachiningIntent =
        serde_json::from_value(serde_json::to_value(intent).unwrap()).unwrap();
    assert_eq!(&decoded, intent);
    Ok(decoded.target)
}

#[test]
fn trace_keeps_individual_radial_stops_and_continuous_winding() {
    let part = bar();
    let geometry = json!({
        "wrap_radius_mm": 6.,
        "depth_mm": 0.25,
        "part_chains": [
            [[0., 3.6, 4.8], [1., -3.6, 4.8]],
            [[3., 0., 5.], [1., 0., 5.]],
        ],
        "resolved_chains": [
            {"edges":["edge-1"],"closed":false},
            {"edges":["edge-9"],"closed":false,"reversed":true},
        ]
    });
    // Depth staging changes the number of visits, never either radial stop.
    for (settings, count) in [(json!({}), 2), (json!({(MULTIPLE_DEPTHS.key()):true}), 4)] {
        let target = inspect_with(
            &part,
            OpKind::WrappedTrace,
            geometry.clone(),
            settings,
            &|op, _| {
                assert_eq!(op.depth, -1.25);
                let ctx = PatternCtx {
                    op: &op.op,
                    chart: op.chart,
                    region: None,
                    stock: None,
                    cutter: &Cutter::new(CutterShape::Flat { diameter: 3. }, 8.).unwrap(),
                    tolerance: &ToleranceBudget::finishing(),
                    depth: op.depth,
                    cancellation: &Default::default(),
                };
                let passes = op.pattern.generate(&ctx)?;
                assert_eq!(passes.len(), count);
                for (i, expected) in [(0, 5.75), (count - 1, 4.75)] {
                    let Pass::Poses { samples, .. } = &passes[i] else {
                        panic!()
                    };
                    let end = samples.last().unwrap().tip;
                    assert!((chipwise_trig::hypot(end.y, end.z) - expected).abs() < 1e-9);
                    assert!((end.x - 1.).abs() < 1e-9);
                }
                Ok(PlannedOperation::default())
            },
        )
        .unwrap();
        let Target::WrappedTrace(trace) = target else {
            panic!()
        };
        assert_eq!(trace.frame.axis, Unit3::X);
        assert_eq!(trace.frame.seam, Unit3::Z);
        let [outside, recessed] = &trace.strokes[..] else {
            panic!()
        };
        assert!((outside.cut_level_mm + 0.25).abs() < 1e-9);
        assert_eq!(recessed.cut_level_mm, -1.25);
        assert_eq!(recessed.datum_radius_mm, 5.);
        let WrappedStrokeSource::Chain(source) = &recessed.source else {
            panic!()
        };
        assert!(source.reversed);
        assert_eq!(source.edges, ["edge-9"]);
        let points = outside.guide.points();
        assert!((points[1].y - points[0].y - 12. * chipwise_trig::asin(0.6)).abs() < 1e-9);
    }
}

#[test]
fn pocket_crossing_the_seam_preserves_the_inner_island_and_levels() {
    let target = inspect(
        &bar(),
        OpKind::WrappedPocket,
        json!({
            "region":[[[0.,-6.],[8.,-6.],[8.,6.],[0.,6.]],[[3.,-1.],[3.,1.],[5.,1.],[5.,-1.]]],
            "floor_level_mm":-0.75, "top_level_mm":0.25,
        }),
        &|op, _| {
            assert_eq!(op.depth, -0.75);
            assert_eq!(op.chart.period().unwrap().y, std::f64::consts::TAU * 7.);
            Ok(PlannedOperation::default())
        },
    )
    .unwrap();
    let Target::WrappedPocket(pocket) = target else {
        panic!()
    };
    assert_eq!(pocket.frame.radius_mm, 7.);
    let [floor] = &pocket.floors[..] else {
        panic!()
    };
    assert!(!floor.boundary.around);
    let region = &floor.boundary.region;
    assert_eq!(region.bounds().min.to_array(), [0., -6.]);
    assert_eq!(region.bounds().max.to_array(), [8., 6.]);
    assert_eq!(region.components()[0].holes.len(), 1);
    assert_eq!([pocket.top_level_mm, floor.floor_level_mm], [0.25, -0.75]);
}

#[test]
fn whole_wrapped_floors_keep_independent_levels_seams_and_passes() {
    let part = bar();
    // Independent cylinders, including one crossing the seam. Three faces
    // must not turn this selection into a groove with rounded ends.
    let trim = |x: f64, y: f64, z: f64, edge: &str| {
        json!({
            "resolved_chains":[{"edges":[edge],"closed":true}],
            "part_chains":[[
                [x, -y, z], [x+8., -y, z], [x+8., y, z], [x, y, z], [x, -y, z]
            ]]
        })
    };
    let trims = [
        trim(0., 3., 4., "edge-1"),
        trim(12., 3.6, -4.8, "edge-2"),
        trim(24., 3.3, 4.4, "edge-3"),
    ];
    for n in [2, 3] {
        let target = inspect(
            &part,
            OpKind::WrappedPocket,
            json!({"target_faces": &[4, 6, 8][..n], "floor_trims":&trims[..n]}),
            &|op, _| {
                assert!((op.depth + 2.).abs() < 1e-9);
                let ctx = PatternCtx {
                    op: &op.op,
                    chart: op.chart,
                    region: None,
                    stock: None,
                    cutter: &Cutter::new(CutterShape::Flat { diameter: 3. }, 8.).unwrap(),
                    tolerance: &ToleranceBudget::finishing(),
                    depth: op.depth,
                    cancellation: &Default::default(),
                };
                let mut deepest = vec![f64::INFINITY; n];
                for (i, pass) in op.pattern.generate(&ctx)?.iter().enumerate() {
                    let Pass::Poses { info, samples } = pass else {
                        panic!()
                    };
                    assert_eq!(info.id, i as u32);
                    let j = (samples[0].tip.x / 12.).floor() as usize;
                    // A single prepared cut must never bridge the land.
                    assert!(
                        samples
                            .iter()
                            .all(|s| (0.0..=8.).contains(&(s.tip.x - j as f64 * 12.)))
                    );
                    deepest[j] = deepest[j].min(info.depth);
                }
                for (actual, expected) in deepest.into_iter().zip([-2., -1., -1.5]) {
                    assert!((actual - expected).abs() < 1e-9);
                }
                Ok(PlannedOperation::default())
            },
        )
        .unwrap();
        let Target::WrappedPocket(pocket) = target else {
            panic!()
        };
        assert_eq!(pocket.floors.len(), n);
        for (i, floor) in pocket.floors.iter().enumerate() {
            assert_eq!(floor.faces, [FaceId(4 + i as u32 * 2)]);
            assert_eq!(floor.boundary.chains[0].edges, [format!("edge-{}", i + 1)]);
            let b = floor.boundary.region.bounds();
            assert!(b.max.y - b.min.y < 10.);
            assert!(floor.slot_ends.is_none());
        }
    }
    let mut bad = trims[1].clone();
    bad["part_chains"][0][1][2] = json!(-2.);
    let result = inspect(
        &part,
        OpKind::WrappedPocket,
        json!({"target_faces":[4,6], "floor_trims":[trims[0],bad]}),
        &|_, _| panic!("must not cut only the good floor"),
    );
    assert!(result.is_err());
}

#[test]
fn wrapped_chart_does_not_substitute_stock_for_an_invalid_reference() {
    let part = bar();
    let pocket = json!({
        "region":[[[0.,-6.],[8.,-6.],[8.,6.],[0.,6.]]],
        "floor_level_mm":-0.75, "wrap_radius_mm":"bad",
    });
    let error = inspect(&part, OpKind::WrappedPocket, pocket.clone(), &|_, _| {
        panic!("the explicit reference was silently replaced by bar stock")
    })
    .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("Invalid wrapped pocket geometry")
    );
    let mut conflicting = pocket;
    conflicting["wrap_radius_mm"] = json!(7.);
    conflicting["wrap_face"] = json!(0);
    let error = inspect(&part, OpKind::WrappedPocket, conflicting, &|_, _| {
        panic!("both wrap references were accepted")
    })
    .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("Choose one wrap cylinder reference")
    );
}

#[test]
fn flat_picks_limit_finish_but_rough_turns_an_entire_band() {
    let part = bar();
    let face = part.analysis["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|face| face["kind"] == "plane" && face["direction"][2].as_f64() == Some(-1.))
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let mut geometry = json!({"target_faces":[face]});
    let rough = inspect(&part, OpKind::RotaryRough, geometry.clone(), &|op, _| {
        assert_eq!(op.allowance, 0.125);
        assert!((op.depth + 2.5).abs() < 1e-5);
        assert_eq!(op.chart.period().unwrap().y, std::f64::consts::TAU * 7.);
        Ok(PlannedOperation::default())
    })
    .unwrap();
    let Target::RotaryRough(rough) = rough else {
        panic!()
    };
    assert_eq!(rough.allowance_mm, 0.125);
    assert!(rough.band.boundary.is_none());
    assert!(rough.band.face_sector_rad.is_some());
    let finish = inspect(&part, OpKind::RotaryFinish, geometry.clone(), &|_, _| {
        Ok(PlannedOperation::default())
    })
    .unwrap();
    let Target::RotaryFinish(finish) = finish else {
        panic!()
    };
    assert_eq!(rough.band.faces, finish.band.faces);
    assert!((finish.band.radial_mm[0] - 4.5).abs() < 1e-5);
    assert!((finish.frame.radius_mm - 6.).abs() < 1e-5);
    let [start, sweep] = finish.sector_mm.unwrap();
    let half = chipwise_trig::acos(0.75);
    assert!((sweep - 12. * half).abs() < 1e-5);
    assert!((start - 6. * (std::f64::consts::PI - half)).abs() < 1e-5);
    // Explicitly bounding a full-turn-only strategy must not be ignored.
    geometry["part_chains"] = json!([[
        [1., -1., -4.5],
        [1., 1., -4.5],
        [6., 1., -4.5],
        [6., -1., -4.5],
        [1., -1., -4.5]
    ]]);
    geometry["resolved_chains"] = json!([{"edges":["edge-1"],"closed":true}]);
    let error = inspect(&part, OpKind::RotaryRough, geometry.clone(), &|_, _| {
        panic!("unbounded cut")
    })
    .unwrap_err();
    assert!(error.to_string().contains("full turns only"), "{error}");
    for layout in ["around", "along"] {
        let error = inspect_with(
            &part,
            OpKind::RotaryFinish,
            geometry.clone(),
            json!({"rotary_layout": layout}),
            &|_, _| panic!("extra boundary dropped"),
        )
        .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("cannot follow a machining boundary"),
            "{error}"
        );
    }
    let bounded = inspect_with(
        &part,
        OpKind::RotaryFinish,
        geometry,
        json!({"rotary_layout":"along", "linking":"zigzag"}),
        &|op, _| {
            assert_eq!(op.selection().containment.len(), 1);
            Ok(PlannedOperation::default())
        },
    )
    .unwrap();
    let Target::RotaryFinish(bounded) = bounded else {
        panic!()
    };
    let bounds = bounded.band.boundary.as_ref().unwrap().region.bounds();
    assert_eq!([bounds.min.x, bounds.max.x], [1., 6.]);
    assert!(bounded.sector_mm.unwrap()[1] < sweep);
}

#[test]
fn projected_triangle_nearest_radius_includes_axis_and_oblique_edges() {
    // A 3-4-5 triangle translated off axis. Its sloping edge lies on
    // 3x + 4y = 12, with the nearest point 12/5 away.
    let triangle = [
        Point2::new(4., 0.),
        Point2::new(0., 3.),
        Point2::new(4., 3.),
    ];
    assert!((inner_radius(triangle) - 2.4).abs() < 1e-10);
    let crossing = [
        Point2::new(4., 0.),
        Point2::new(0., 3.),
        Point2::new(-1., -2.),
    ];
    assert_eq!(inner_radius(crossing), 0.);
    assert_eq!(inner_radius([Point2::X, Point2::X, 2. * Point2::X]), 1.);
}
