//! A flat at Z6 and a closed pocket at Z4, both tipped 28° around X.
//! Rough the tilted plate twice at one locked angle (#202).

use chipwise::{
    Document, Engine, EngineOptions, Job, Part, PlanControl, SimControl,
    job::{Origin, OriginZ, Setup, Stock, Workholding},
};
use chipwise_cam::Orientation;
use chipwise_toolpath::{MoveKind, Span};
use serde_json::json;

#[test]
fn indexed_roughing_reaches_the_flat_and_pocket_once_on_posted_replay() {
    let part = Part::from_step(include_bytes!(
        "../../../cam/fixtures/coupons/tilted-pocket.step"
    ))
    .unwrap();
    let setup = Setup {
        suggest: false,
        origin: Origin {
            z: OriginZ::Custom,
            custom: Some([0.; 3]),
            ..Default::default()
        },
        ..Default::default()
    };
    let id = setup.id.clone();
    let mut job = Job {
        machine: "xyzac-table-table".into(),
        setups: vec![setup],
        stock: Stock::grown([0.; 3], [0., 0., 0.5]),
        workholding: Some(Workholding::None),
        ..Default::default()
    };
    let (s, c) = 28f64.to_radians().sin_cos();
    let axis = chipwise_geom::Vec3::new(0., -s, c);
    let first = job
        .add_operation(
            "roughing",
            &id,
            Default::default(),
            None,
            Default::default(),
        )
        .unwrap();
    let op = &mut job.operations[0];
    op.orientation = Some(Orientation::ToolAxis {
        axis: axis.to_array(),
        from: None,
    });
    // The step schedule alone lands on neither surface. Stop below the
    // pocket so its allowance has to come from the part geometry.
    op.overrides.insert("tool".into(), json!("em6"));
    op.overrides.insert("stepdown_mm".into(), json!(4.0));
    op.overrides
        .insert("bottom_allowance_mm".into(), json!(0.2));
    op.overrides.insert("floor_z_mm".into(), json!(3.5));
    op.overrides.insert("fine_stepdown_mm".into(), json!(4.0));
    op.overrides.insert("stepover_mm".into(), json!(1.5));
    op.overrides
        .insert("max_engagement_pct".into(), json!(35.0));
    let second = job.duplicate_operation(&first).unwrap();
    let document = Document::new(part, job);
    let engine = Engine::new(EngineOptions::default());
    let plan = engine.plan(&document, &PlanControl::default()).unwrap();
    let repeat = plan
        .planned()
        .operation_outcomes
        .iter()
        .find(|o| o["id"] == second)
        .unwrap();
    assert_eq!(repeat["status"], "skipped", "{repeat:?}");
    assert_eq!(repeat["diagnostic"]["code"], "no_material_remaining");
    let [path] = plan.toolpaths(&id) else {
        panic!("only the first roughing should cut")
    };
    assert_eq!(path.op.0, first);
    let (mut flat, mut pocket) = (false, false);
    for span in &path.spans {
        let (tool, moves) = match span {
            Span::ConstantAxis { axis, moves } => (axis, moves),
            Span::Reposition { .. } | Span::Event(_) => continue,
            _ => panic!("expected locked-axis Adaptive motion"),
        };
        assert!((axis - tool.get()).length() < 1e-6);
        for m in moves.iter().filter(|m| m.kind == MoveKind::Cut) {
            let z = m.curve.start().dot(axis);
            assert!((z - m.curve.end().dot(axis)).abs() < 1e-6);
            flat |= (z - 6.2).abs() < 0.001;
            pocket |= (z - 4.2).abs() < 0.001;
        }
    }
    assert!(flat && pocket, "expected both 0.2 mm allowances");
    let verification = engine
        .verify(&document, &plan, &SimControl::default())
        .unwrap();
    let [replay] = verification.setups() else {
        panic!("one setup")
    };
    assert!(replay.posted() && replay.stock_chain_complete());
    let stock = replay.stock();
    assert_eq!(stock.summary.gouge_max_mm, 0.);
    assert_eq!(stock.summary.collisions, 0);
    // The work origin is the model origin. Transform witness points from
    // the unrotated STEP dimensions, independently of the planner.
    let point = |x: f64, y: f64, z: f64| [x, y * c - z * s, y * s + z * c];
    for x in [-3., 0., 3.] {
        for (y, z) in [(-8., 6.), (-4., 4.), (0., 4.), (4., 4.), (8., 6.)] {
            let above = point(x, y, z + 0.5);
            assert!(stock.contains(above, -1.), "missing blank at {above:?}");
            assert!(!stock.contains(above, f64::INFINITY), "uncut at {above:?}");
            assert!(
                stock.contains(point(x, y, z), f64::INFINITY),
                "lost floor at {x}, {y}"
            );
        }
    }
}
