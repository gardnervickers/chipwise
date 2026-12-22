//! Check the operation boundary on a 12 mm bar with a flat 1.5 mm deep.
use super::*;
use crate::{
    Job, Part, analyse_step,
    engine::{
        next_floor::tests::plan_with_stub,
        spec::{
            OpKind,
            params::{LEAVE, LEAVE_FLOORS, MULTIPLE_DEPTHS},
        },
    },
    intent::{MachiningIntent, Target, WrappedStrokeSource},
};
use chipwise_camcore::pattern::{Pass, PatternCtx};
use chipwise_cutter::{Cutter, CutterShape};
use chipwise_geom::{Point3, tolerance::ToleranceBudget};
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
    let mut part = bar();
    // These synthetic paths are independent of the bar's STEP trims.
    part.model = None;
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
    for (n, stock) in [(2, 0.), (3, 0.), (3, 0.35)] {
        let target = inspect_with(
            &part,
            OpKind::WrappedPocket,
            json!({"target_faces": &[4, 6, 8][..n], "floor_trims":&trims[..n]}),
            json!({(LEAVE_FLOORS.key()):stock}),
            &|op, _| {
                assert!((op.depth + 2. - stock).abs() < 1e-9);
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
                    assert!((actual - expected - stock).abs() < 1e-9);
                }
                Ok(PlannedOperation::default())
            },
        )
        .unwrap();
        let Target::WrappedPocket(pocket) = target else {
            panic!()
        };
        assert_eq!(pocket.floors.len(), n);
        assert_eq!(pocket.floor_allowance_mm, stock);
        for (i, floor) in pocket.floors.iter().enumerate() {
            assert!((floor.floor_level_mm - [-2., -1., -1.5][i]).abs() < 1e-9);
            assert_eq!(floor.faces, [FaceId(4 + i as u32 * 2)]);
            assert_eq!(floor.boundary.chains[0].edges, [format!("edge-{}", i + 1)]);
            let b = floor.boundary.region.bounds();
            assert!(b.max.y - b.min.y < 10.);
            assert!(floor.slot_ends.is_none());
        }
    }
    for stock in [json!(1.), json!(-0.1), json!("oops")] {
        let error = inspect_with(
            &part,
            OpKind::WrappedPocket,
            json!({"target_faces":[4,6], "floor_trims":&trims[..2]}),
            json!({(LEAVE_FLOORS.key()):stock}),
            &|_, _| panic!("an invalid floor allowance must not submit a partial operation"),
        )
        .unwrap_err();
        assert!(error.to_string().contains("Leave on floors"), "{error}");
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
    let finish = inspect(&part, OpKind::RotaryFinish, geometry.clone(), &|op, _| {
        assert_eq!(
            op.selection().target,
            chipwise_camcore::select::Target::WholePart
        );
        assert!(op.selection().containment.is_empty());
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
    // The synthetic limit below is independent of the bar's STEP trims.
    let mut part = part;
    part.model = None;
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
            let [boundary] = &op.selection().containment[..] else {
                panic!()
            };
            assert_eq!(boundary.offset, 0.0);
            assert_eq!(
                op.selection().target,
                chipwise_camcore::select::Target::Faces(vec![FaceId(face as u32)])
            );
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

// A 2 mm wide quarter-circle groove at radius 5 with two tangent half-discs.
// Non-contiguous STEP ids, shuffled records and reversed edge uses.
fn tangent_groove() -> Part {
    let half = std::f64::consts::FRAC_PI_2;
    Part {
        model: None,
        sha256: String::new(),
        bbox: crate::Bounds {
            min: [-6.; 3],
            max: [6.; 3],
        },
        analysis: json!({"faces":[
            {"id":3,"kind":"plane","direction":[0,0,1],"area":half},
            {"id":0,"kind":"plane","direction":[0,1,0],"area":half},
            {"id":2,"kind":"cylinder","origin":[0,0,0],"direction":[-1,0,0],"radius":5,"area":10.*half}
        ]}),
        mesh: json!({
            "faces":[[0,1],null,[1,1],[2,1]],
            "edges":[
                [0,5,0, 2,5,0], [2,5,0, 2,3,4, 2,0,5],
                [2,0,5, 0,0,5], [0,0,5, 0,3,4, 0,5,0],
                [0,5,0, 0.4,5,-0.8, 1,5,-1, 1.6,5,-0.8, 2,5,0],
                [2,0,5, 1.6,-0.8,5, 1,-1,5, 0.4,-0.8,5, 0,0,5]
            ],
            "edge_vertices":[[0,1],[1,2],[2,3],[3,0],[0,1],[2,3]],
            "edge_face_ids":[[2,0],[2],[3,2],[2],[0],[3]],
            "face_wires":[[[[0,false],[4,true]]], null,
                [[[0,true],[1,true],[2,true],[3,true]]], [[[2,false],[5,true]]]]
        }),
    }
}

#[test]
fn wrapped_floor_allowance_reaches_both_tangent_pads_and_the_arc() {
    use crate::{
        Operation, OperationTargets,
        operation_targets::{SurfaceTargets, geometry},
    };
    let part = tangent_groove();
    let kind = OpKind::WrappedPocket;
    let op = Operation {
        targets: Some(OperationTargets {
            faces: vec![3, 2, 0],
            ..Default::default()
        }),
        ..Operation::new(kind)
    };
    let resolved = geometry(&op, &[], &SurfaceTargets::new(&part, &json!({}))).unwrap();
    for stock in [0., 0.25] {
        let target = inspect_with(
            &part,
            kind,
            resolved.clone(),
            json!({(LEAVE_FLOORS.key()):stock}),
            &|op, _| {
                let ctx = PatternCtx {
                    op: &op.op,
                    chart: op.chart,
                    region: None,
                    stock: None,
                    cutter: &Cutter::new(CutterShape::Flat { diameter: 2. }, 8.).unwrap(),
                    tolerance: &ToleranceBudget::finishing(),
                    depth: op.depth,
                    cancellation: &Default::default(),
                };
                let passes = op.pattern.generate(&ctx)?;
                let [Pass::Poses { samples, .. }] = passes.as_slice() else {
                    panic!("one continuous groove")
                };
                let radius = 5. + stock;
                for end in [Unit3::Y, Unit3::Z] {
                    let pad = Point3::new(1., 0., 0.) + end.get() * radius;
                    assert!(samples.iter().any(|s| s.tip.distance(pad) < 0.002));
                }
                let radial = |p: Point3| (p - Point3::new(p.x, 0., 0.)).length();
                assert!(samples.iter().all(|s| radial(s.tip) >= radius - 1e-9));
                assert!(samples.iter().any(|s| s.tip.y > 2.
                    && s.tip.z > 2.
                    && (radial(s.tip) - radius).abs() < 0.002));
                Ok(PlannedOperation::default())
            },
        )
        .unwrap();
        let Target::WrappedPocket(pocket) = target else {
            panic!()
        };
        assert_eq!(pocket.floor_allowance_mm, stock);
        let floor = &pocket.floors[0];
        assert_eq!(floor.floor_level_mm, -2.);
        assert_eq!(floor.slot_ends.unwrap().level, -2.);
    }
}

#[test]
fn wrapped_ends_are_explicit_in_saved_targets_and_partial_picks_name_the_problem() {
    use crate::{
        Operation, OperationTargets,
        operation_targets::{SurfaceTargets, geometry},
    };
    let part = tangent_groove();
    let offers = crate::authoring::wrapped_ends(&part);
    assert_eq!(offers.len(), 1);
    assert_eq!(offers[&2].faces, [0, 3]);
    assert_eq!(offers[&2].diameter_mm, 2.);
    let check = |faces: Vec<u64>| {
        let targets = OperationTargets {
            faces: faces.clone(),
            ..Default::default()
        };
        let restored: OperationTargets = serde_json::from_value(json!(targets)).unwrap();
        assert_eq!(restored.faces, faces);
        let kind = OpKind::WrappedPocket;
        let op = Operation {
            targets: Some(restored),
            ..Operation::new(kind)
        };
        let resolved = geometry(&op, &[], &SurfaceTargets::new(&part, &json!({}))).unwrap();
        inspect(&part, kind, resolved, &|_, _| {
            Ok(PlannedOperation::default())
        })
    };
    for picks in [vec![2], vec![2, 0, 3], vec![3, 0, 2], vec![0, 2, 3]] {
        let count = picks.len();
        let Target::WrappedPocket(intent) = check(picks).unwrap() else {
            panic!()
        };
        assert_eq!(intent.floors.len(), 1);
        let floor = &intent.floors[0];
        assert_eq!(floor.faces.len(), count);
        assert_eq!(
            floor.slot_ends.map(|s| s.cutter),
            (count == 3).then_some(1.)
        );
    }
    for picks in [vec![2, 0], vec![3, 2]] {
        let why = check(picks).unwrap_err().to_string();
        assert!(
            why.contains("One rounded end is missing") && why.contains("Ø2.000 mm"),
            "{why}"
        );
    }
}

#[test]
fn wrapped_ends_require_complete_matching_trims_and_shared_topology() {
    let absent = |part: &Part| assert!(crate::authoring::wrapped_ends(part).is_empty());
    let mut part = tangent_groove();
    part.mesh["edge_face_ids"][2] = json!([3, 1]);
    absent(&part);
    let mut part = tangent_groove();
    part.mesh["edge_face_ids"][4] = json!([0, 2]);
    absent(&part);
    let mut part = tangent_groove();
    // A chord clips the arc even though every sample still lies on the circle.
    part.analysis["faces"][0]["area"] = json!(1.5);
    absent(&part);
    let mut part = tangent_groove();
    part.mesh["edges"][5][7] = json!(-1.2);
    absent(&part);
    let mut part = tangent_groove();
    // A 0.1 mm notch removes only 0.001 mm², below the area uncertainty.
    part.mesh["edges"][1] = json!([
        2, 5, 0, 2, 3.008, 3.994, 1.9, 3, 4, 2, 2.992, 4.006, 2, 0, 5
    ]);
    part.analysis["faces"][2]["area"] = json!(5. * std::f64::consts::PI - 0.001);
    absent(&part);
    let mut part = tangent_groove();
    part.mesh["edges"][1][3] = json!(1.9999);
    assert!(crate::authoring::wrapped_ends(&part).contains_key(&2));
    part.mesh["edges"][1][3] = json!(1.9997);
    absent(&part);
    let mut part = tangent_groove();
    part.analysis["faces"][1]["direction"] = json!([0, -1, 0]);
    absent(&part);
    let mut part = tangent_groove();
    part.mesh["face_wires"][3] = json!(null);
    absent(&part);
}

#[test]
fn wrapped_whole_face_spans_two_openings_but_explicit_trims_still_limit_the_cut() {
    use crate::{
        Operation, OperationTargets,
        operation_targets::{SurfaceTargets, geometry},
    };
    let part = analyse_step(include_bytes!(
        "../../../../../cam/fixtures/coupons/bar-cross-bore.step"
    ))
    .unwrap();
    let kind = OpKind::WrappedPocket;
    let wires = part.face_chains(0).unwrap();
    assert_eq!(wires.len(), 4);
    for explicit in [false, true] {
        let op = Operation {
            targets: Some(OperationTargets {
                faces: vec![0],
                chains: if explicit { wires.clone() } else { Vec::new() },
                ..Default::default()
            }),
            ..Operation::new(kind)
        };
        let resolved = geometry(&op, &[], &SurfaceTargets::new(&part, &json!({}))).unwrap();
        let Target::WrappedPocket(intent) = inspect(&part, kind, resolved, &|_, _| {
            Ok(PlannedOperation::default())
        })
        .unwrap() else {
            panic!()
        };
        let [floor] = intent.floors.as_slice() else {
            panic!()
        };
        assert_eq!(floor.faces, [FaceId(0)]);
        assert!(floor.boundary.around);
        assert_eq!(floor.boundary.chains, wires);
        assert_eq!(
            floor.boundary.region.components()[0].holes.len(),
            if explicit { 2 } else { 0 }
        );
    }
}

#[test]
fn interrupted_wrapped_slot_keeps_the_ends_and_protects_an_unresolved_inner_wire() {
    use crate::{
        Operation, OperationTargets,
        operation_targets::{SurfaceTargets, geometry},
    };
    let mut part = tangent_groove();
    part.mesh["edges"].as_array_mut().unwrap().push(json!([
        0.75, 3, 4, 1.25, 3, 4, 1.25, 4, 3, 0.75, 4, 3, 0.75, 3, 4
    ]));
    part.mesh["edge_vertices"]
        .as_array_mut()
        .unwrap()
        .push(json!([4, 4]));
    part.mesh["edge_face_ids"]
        .as_array_mut()
        .unwrap()
        .push(json!([2]));
    part.mesh["face_wires"][2]
        .as_array_mut()
        .unwrap()
        .push(json!([[6, true]]));
    part.analysis["faces"][2]["area"] =
        json!(5. * std::f64::consts::PI - 2.5 * chipwise_trig::asin(7. / 25.));
    assert_eq!(crate::authoring::wrapped_ends(&part)[&2].faces, [0, 3]);
    let kind = OpKind::WrappedPocket;
    let op = Operation {
        targets: Some(OperationTargets {
            faces: vec![2, 3, 0],
            ..Default::default()
        }),
        ..Operation::new(kind)
    };
    let mut resolved = geometry(&op, &[], &SurfaceTargets::new(&part, &json!({}))).unwrap();
    let check = |g| inspect(&part, kind, g, &|_, _| Ok(PlannedOperation::default()));
    let Target::WrappedPocket(intent) = check(resolved.clone()).unwrap() else {
        panic!()
    };
    let [floor] = intent.floors.as_slice() else {
        panic!()
    };
    assert_eq!(floor.faces, [FaceId(0), FaceId(2), FaceId(3)]);
    assert_eq!(floor.boundary.chains.len(), 4);
    assert_eq!(floor.boundary.region.components()[0].holes.len(), 1);
    assert_eq!(floor.slot_ends.unwrap().cutter, 1.);
    resolved["floor_trims"][1]["part_chains"][1][1][2] = json!(4.5);
    assert!(
        check(resolved)
            .unwrap_err()
            .to_string()
            .contains("one radius")
    );
}

#[test]
fn wrapped_protected_wires_follow_step_even_if_display_chords_change() {
    use crate::{
        Operation, OperationTargets,
        operation_targets::{SurfaceTargets, geometry},
    };
    use chipwise_camcore::chart::ChartGeometry;

    let mut part = analyse_step(include_bytes!(
        "../../../../../cam/fixtures/coupons/bar-cross-bore.step"
    ))
    .unwrap();
    // With incomplete surrounding material, neither opening may be
    // presumed clear. The source edges on the selected face still exist.
    part.mesh["missing"] = json!([1]);
    let target = |part: &Part| {
        let kind = OpKind::WrappedPocket;
        let op = Operation {
            targets: Some(OperationTargets {
                faces: vec![0],
                ..Default::default()
            }),
            ..Operation::new(kind)
        };
        let resolved = geometry(&op, &[], &SurfaceTargets::new(part, &json!({}))).unwrap();
        let Target::WrappedPocket(intent) =
            inspect(
                part,
                kind,
                resolved,
                &|_, _| Ok(PlannedOperation::default()),
            )
            .unwrap()
        else {
            panic!()
        };
        intent
    };
    let before = target(&part);
    let original = part.mesh["edges"].clone();
    for wire in &part.face_chains(0).unwrap()[2..] {
        for (slot, _) in part.chain_steps(wire).unwrap() {
            let samples = part.mesh["edges"][slot].as_array_mut().unwrap();
            let last = samples.len() / 3 - 1;
            let mut index = 0;
            samples.retain(|_| {
                let point = index / 3;
                index += 1;
                point == last || point % 2 == 0
            });
        }
    }
    assert_ne!(part.mesh["edges"], original);
    let after = target(&part);
    assert_eq!(before, after);
    let frame = after.frame.wrap().unwrap();
    let floor = &after.floors[0];
    let holes = &floor.boundary.region.components()[0].holes;
    assert_eq!(holes.len(), 2);
    // Independent analytic Ø4 bore along Y through x=12, z=0.
    for segment in holes.iter().flat_map(|hole| hole.segments()) {
        let q = segment.point_at(0.5);
        let p = frame.chart().lift(q, floor.floor_level_mm).unwrap().point;
        let radius = chipwise_trig::hypot(p.x - 12., p.z);
        assert!((radius - 2.).abs() < 0.001, "{radius}");
    }
}

#[test]
fn wrapped_limit_uses_one_of_two_port_exclusions_without_changing_support() {
    use crate::{
        Operation, OperationTargets,
        intent::WrappedScope,
        operation_targets::{SurfaceTargets, geometry},
    };
    let part = analyse_step(include_bytes!(
        "../../../../../cam/fixtures/coupons/bar-cross-bore.step"
    ))
    .unwrap();
    let mut wires = part.face_chains(0).unwrap();
    assert_eq!(wires.len(), 4);
    wires.remove(2);
    wires.rotate_left(1);
    for wire in &mut wires {
        wire.reversed = !wire.reversed;
    }
    let kind = OpKind::WrappedPocket;
    let operation = Operation {
        targets: Some(OperationTargets {
            faces: vec![0],
            chains: wires.clone(),
            ..Default::default()
        }),
        ..Operation::new(kind)
    };
    let mut request = geometry(&operation, &[], &SurfaceTargets::new(&part, &json!({}))).unwrap();
    let resolve = |request| {
        let Target::WrappedPocket(goal) =
            inspect(
                &part,
                kind,
                request,
                &|_, _| Ok(PlannedOperation::default()),
            )
            .unwrap()
        else {
            panic!()
        };
        goal.floors[0].clone()
    };
    let chain_only = Operation {
        targets: Some(OperationTargets {
            chains: part.face_chains(0).unwrap(),
            ..Default::default()
        }),
        ..Operation::new(kind)
    };
    let by_wire =
        resolve(geometry(&chain_only, &[], &SurfaceTargets::new(&part, &json!({}))).unwrap());
    assert!(matches!(by_wire.scope, WrappedScope::Trims));
    assert_eq!(by_wire.boundary.region.components()[0].holes.len(), 2);
    let limited = resolve(request.clone());
    let WrappedScope::Limited { support, limit } = &limited.scope else {
        panic!()
    };
    assert_eq!(support.region.components()[0].holes.len(), 2);
    assert_eq!(limit.chains, wires);
    assert_eq!(limit.region.components()[0].holes.len(), 1);
    assert_eq!(limited.boundary.region.components()[0].holes.len(), 1);
    // Without an independent binding, keep the physical trims too.
    request.as_object_mut().unwrap().remove("floor_support");
    let uncertain = resolve(request);
    assert!(matches!(uncertain.scope, WrappedScope::UnresolvedTrimRole));
    assert_eq!(uncertain.boundary.region.components()[0].holes.len(), 2);
}

#[test]
fn selected_cylindrical_patches_cancel_only_real_shared_spans() {
    use crate::{
        Operation, OperationTargets,
        operation_targets::{SurfaceTargets, geometry},
    };
    // Split a full-turn 5 mm groove at both generators. One half is
    // split again axially. Its two neighbours now meet disjoint portions
    // of each generator. The two large outside lands remain separate.
    let step = include_str!("../../../../../cam/fixtures/coupons/rot-groove.step");
    let split = step
        .replace("#144,#199", "#144,#940,#950,#199")
        .replace("#113,#113,#115", "#113,#902,#116")
        .replace("#150,#150,#173", "#150,#900,#174")
        .replace("#150,#113,#152", "#150,#907,#153")
        .replace("('',(#111))", "('',(#909,#111))")
        .replace("('',(#233))", "('',(#911,#233))")
        .replace(
            "#146 = EDGE_LOOP('',(#147,#148,#171,#198));",
            "#146 = EDGE_LOOP('',(#147,#915,#148,#171,#916,#917));
             #900 = VERTEX_POINT('',#901);
             #901 = CARTESIAN_POINT('',(9.5,0.,-4.));
             #902 = VERTEX_POINT('',#903);
             #903 = CARTESIAN_POINT('',(14.5,0.,-4.));
             #904 = EDGE_CURVE('',#902,#113,#116,.T.);
             #905 = EDGE_CURVE('',#900,#150,#174,.T.);
             #906 = CARTESIAN_POINT('',(12.,0.,4.));
             #907 = VERTEX_POINT('',#906);
             #908 = VERTEX_POINT('',#912);
             #909 = ORIENTED_EDGE('',*,*,#904,.F.);
             #910 = EDGE_CURVE('',#907,#113,#153,.T.);
             #911 = ORIENTED_EDGE('',*,*,#905,.F.);
             #912 = CARTESIAN_POINT('',(12.,0.,-4.));
             #913 = LINE('',#901,#155);
             #915 = ORIENTED_EDGE('',*,*,#910,.F.);
             #916 = ORIENTED_EDGE('',*,*,#920,.T.);
             #917 = ORIENTED_EDGE('',*,*,#921,.T.);
             #920 = EDGE_CURVE('',#900,#908,#913,.T.);
             #921 = EDGE_CURVE('',#908,#902,#913,.T.);
             #930 = EDGE_CURVE('',#908,#907,#931,.T.);
             #931 = CIRCLE('',#932,4.);
             #932 = AXIS2_PLACEMENT_3D('',#933,#119,#120);
             #933 = CARTESIAN_POINT('',(12.,0.,0.));
             #940 = ADVANCED_FACE('',(#941),#129,.T.);
             #941 = FACE_BOUND('',#942,.T.);
             #942 = EDGE_LOOP('',(#943,#198,#944,#945));
             #943 = ORIENTED_EDGE('',*,*,#905,.T.);
             #944 = ORIENTED_EDGE('',*,*,#930,.F.);
             #945 = ORIENTED_EDGE('',*,*,#920,.F.);
             #950 = ADVANCED_FACE('',(#951),#129,.T.);
             #951 = FACE_BOUND('',#952,.T.);
             #952 = EDGE_LOOP('',(#953,#954,#955,#956));
             #953 = ORIENTED_EDGE('',*,*,#910,.T.);
             #954 = ORIENTED_EDGE('',*,*,#904,.F.);
             #955 = ORIENTED_EDGE('',*,*,#921,.F.);
             #956 = ORIENTED_EDGE('',*,*,#930,.T.);",
        );
    let original = analyse_step(step.as_bytes()).unwrap();
    let split = analyse_step(split.as_bytes()).unwrap();
    let resolve = |part: &Part, faces| {
        let kind = OpKind::WrappedPocket;
        let operation = Operation {
            targets: Some(OperationTargets {
                faces,
                ..Default::default()
            }),
            ..Operation::new(kind)
        };
        let request = geometry(&operation, &[], &SurfaceTargets::new(part, &json!({}))).unwrap();
        let Target::WrappedPocket(goal) =
            inspect(part, kind, request, &|_, _| Ok(PlannedOperation::default())).unwrap()
        else {
            panic!()
        };
        goal.floors.clone()
    };
    let single = resolve(&original, vec![3]);
    let joined = resolve(&split, vec![3, 4, 5]);
    assert_eq!(joined, resolve(&split, vec![5, 4, 3]));
    let [floor] = joined.as_slice() else { panic!() };
    assert_eq!(floor.faces, [FaceId(3), FaceId(4), FaceId(5)]);
    assert!(floor.boundary.around);
    assert!((floor.floor_level_mm + 3.).abs() < 1e-8);
    let expected = 5. * 7. * std::f64::consts::TAU;
    for f in [floor, &single[0]] {
        assert!((f.boundary.region.area() - expected).abs() < 1e-7);
    }
    let partial = resolve(&split, vec![4, 3]);
    assert_eq!(partial.len(), 1);
    assert!((partial[0].boundary.region.area() - 0.75 * expected).abs() < 1e-7);
    let lands = resolve(&original, vec![0, 5]);
    assert_eq!(lands.len(), 2);
    assert!(lands.iter().all(|f| f.faces.len() == 1));
}
