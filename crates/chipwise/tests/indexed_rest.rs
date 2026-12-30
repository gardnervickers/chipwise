use chipwise::{
    Document, Engine, EngineOptions, Error, Job, Part, Plan, PlanControl, PostRequest, SimControl,
};
use chipwise_cam::Orientation;
use chipwise_geom::Point3;
use chipwise_sim::motion::MoveSemantic;
use chipwise_toolpath::{MoveKind, Span};
use serde_json::json;

const SLOT: &[u8] = include_bytes!("../../../cam/fixtures/coupons/filleted-slot.step");
const PREFIX: &str = "a37593e9-402e-4f27-a941-93c588066ce1";
const CLEANUP: &str = "a37593e9-402e-4f27-a941-93c588066ce2";

fn document(kind: &str, indexed: bool) -> Document {
    let part = Part::from_step(SLOT).unwrap();
    let index = indexed.then(|| json!({"kind":"rotary","a":90.0}));
    let job: Job = serde_json::from_value(json!({
        "schema_version": 2,
        "machine": (if indexed { "xyza-table" } else { "xyz" }),
        "material": "aluminum",
        "workholding": "none",
        "stock": {"kind":"relative", "xMin":0.0, "xMax":0.0, "yMin":0.0, "yMax":0.0, "zMin":0.0, "zMax":0.3},
        "setups":[{"id":"top", "fixture":"none", "origin":{"z":"custom", "custom":[0.0,0.0,10.0]},
            "axes":{"x":{"direction":[1.,0.,0.]}, "z":{"direction":(if indexed {[0.,-1.,0.]} else {[0.,0.,1.]})}}}],
        "operations":[
            {"id":PREFIX, "setup":"top", "kind":"roughing", "order":0, "targets":{},
              "orientation":index, "overrides":{"tool":"em6","floor_z_mm":-5.0,"stepdown_mm":2.0,"stepover_mm":1.4,"radial_allowance_mm":0.25,"bottom_allowance_mm":0.24}},
            {"id":CLEANUP, "setup":"top", "kind":kind, "order":1, "targets":{},
              "orientation":index, "overrides":{"tool":"bm3","floor_z_mm":-5.0,"stepover_mm":0.4,"rest_source":"in_process","rest_overlap_mm":0.2}}
        ]
    })).unwrap();
    Document::new(part, job)
}

fn control() -> PlanControl {
    let mut control = PlanControl::default();
    control.keep_final_stock = true;
    control.record_stock = true;
    control
}

fn cut_length(plan: &Plan) -> f64 {
    plan.outcome("top", CLEANUP)
        .unwrap()
        .path
        .map_or(0.0, |path| path.cutting_length())
}

fn checked_cleanup(
    engine: &Engine,
    doc: &Document,
    plan: &Plan,
    angle: f64,
    direction: Point3,
    stock_level: f64,
) -> f64 {
    let cleanup = plan
        .outcome("top", CLEANUP)
        .and_then(|outcome| outcome.path)
        .unwrap_or_else(|| panic!("{:?}", plan.planned().operation_outcomes));
    assert!(cleanup.cutting_length() > 1.0);
    let mut withdraw = None;
    for span in &cleanup.spans {
        match span {
            Span::ConstantAxis { axis, moves } => {
                assert!(axis.get().distance(direction) < 1e-8);
                withdraw = moves.last().or(withdraw);
            }
            Span::Event(_) | Span::Reposition { .. } => {}
            other => panic!("Unexpected motion within locked cleanup: {other:?}"),
        }
    }
    let terminal = withdraw.expect("terminal withdrawal");
    assert!(matches!(terminal.kind, MoveKind::Rapid | MoveKind::Retract));
    assert!(terminal.curve.end().dot(direction) > stock_level);

    let verification = engine.verify(doc, plan, &SimControl::default()).unwrap();
    let [sim] = verification.setups() else {
        panic!("expected one replay");
    };
    assert!(sim.posted() && sim.stock_chain_complete());
    let cleanup_index = sim
        .replay()
        .ops
        .iter()
        .position(|op| op == CLEANUP)
        .unwrap();
    let cuts: Vec<_> = sim
        .motion()
        .moves
        .iter()
        .filter(|mov| mov.op == Some(cleanup_index) && mov.semantic == Some(MoveSemantic::Cut))
        .collect();
    assert!(!cuts.is_empty());
    let on_index = |a: f64| (a - angle).abs() < 1e-6;
    assert!(
        cuts.iter()
            .all(|m| on_index(m.from[3]) && on_index(m.to[3]))
    );
    let removed = sim.stock().removed_volume_by_line();
    let lines: std::collections::BTreeSet<_> = cuts.iter().map(|motion| motion.line).collect();
    let volume: f64 = lines.iter().filter_map(|line| removed.get(line)).sum();
    assert!(volume > 0.0, "decoded cleanup must remove material");
    let posted = engine
        .post(doc, plan, &verification, &PostRequest::default())
        .unwrap();
    assert_eq!(posted.files.len(), 1, "{:?}", posted.held);
    let decision = posted.decisions[0]
        .operations
        .iter()
        .find(|op| op.id == CLEANUP)
        .unwrap();
    assert!(decision.planned && decision.emitted);
    volume
}

#[test]
fn locked_cleanup_uses_the_same_workplane_as_setup_z() {
    for kind in ["rest", "pencil"] {
        let engine = Engine::new(EngineOptions::default());
        let upright = document(kind, false);
        let indexed = document(kind, true);
        let up = engine.plan(&upright, &control()).unwrap();
        let turned = engine.plan(&indexed, &control()).unwrap();
        let angle = turned.rotary_index("top", CLEANUP).expect("bound index")[3];
        assert!((angle - 90.0).abs() < 1e-6);
        let up_volume = checked_cleanup(&engine, &upright, &up, 0.0, Point3::Z, 10.3);
        let turned_volume = checked_cleanup(&engine, &indexed, &turned, angle, Point3::Z, 10.3);
        eprintln!(
            "{kind}: upright {} mm / {up_volume} mm³, indexed {} mm / {turned_volume} mm³",
            cut_length(&up),
            cut_length(&turned)
        );
        // Path discretization and replay voxel phase can differ across
        // the carriage and setup posts for the same workplane.
        assert!((cut_length(&up) - cut_length(&turned)).abs() <= 0.01 * cut_length(&up));
        assert!((up_volume - turned_volume).abs() <= 0.01 * up_volume);
    }
}

#[test]
fn unreachable_cleanup_index_cannot_fall_back_to_setup_z() {
    for kind in ["rest", "pencil"] {
        let engine = Engine::new(EngineOptions::default());
        let mut job = document(kind, true);
        job.edit(|job| {
            job.operations[1].orientation = Some(Orientation::ToolAxis {
                axis: [1., 0., 0.],
                from: None,
            });
        });
        let plan = engine.plan(&job, &control()).unwrap();
        let outcome = plan.outcome("top", CLEANUP).unwrap();
        assert!(outcome.path.is_none());
        assert!(outcome.planning_finding.is_some());
        assert!(plan.rotary_index("top", CLEANUP).is_none());
    }
}

#[test]
fn indexed_cleanup_uses_current_predecessor_material() {
    for kind in ["rest", "pencil"] {
        let engine = Engine::new(EngineOptions::default());
        let mut job = document(kind, true);
        let before = engine.plan(&job, &control()).unwrap();
        let old_replay = engine
            .verify(&job, &before, &SimControl::default())
            .unwrap();
        let old = cut_length(&before);
        job.edit(|job| {
            job.operations[0]
                .overrides
                .insert("tool".into(), json!("em8"));
        });
        assert!(matches!(
            engine.verify(&job, &before, &SimControl::default()),
            Err(Error::Stale)
        ));
        let in_process = engine.plan(&job, &control()).unwrap();
        assert!(matches!(
            engine.post(&job, &in_process, &old_replay, &PostRequest::default()),
            Err(Error::Stale)
        ));
        let fresh = Engine::new(EngineOptions::default())
            .plan(&job, &control())
            .unwrap();
        assert_eq!(in_process.toolpaths("top"), fresh.toolpaths("top"));
        job.edit(|job| {
            job.operations[1].overrides.extend([
                ("rest_source".into(), json!("reference_tool")),
                ("reference_diameter_mm".into(), json!(10.0)),
                ("reference_corner_radius_mm".into(), json!(5.0)),
            ]);
        });
        let reference = engine.plan(&job, &control()).unwrap();
        let actual = cut_length(&in_process);
        let nominal = cut_length(&reference);
        eprintln!("{kind}: 6 mm predecessor {old}, 8 mm {actual}, reference {nominal} mm");
        assert!(old > 0.0 && actual > 0.0);
        assert!((old - actual).abs() > 0.1);
        if kind == "rest" {
            assert!(nominal > 0.0 && nominal < actual);
        } else {
            // This slot has a sharp floor crease. Both the stock witness
            // and the larger ball select that same crease.
            assert!((actual - nominal).abs() <= 0.01 * actual);
        }
    }
}

#[test]
fn obstruction_at_the_index_cannot_emit_cleanup() {
    use chipwise_camcheck::Fixture;

    let block = Fixture::box_from_bounds(
        "Temporary caul",
        Point3::new(-26.0, -16.0, 4.0),
        Point3::new(26.0, 16.0, 12.0),
    )
    .unwrap()
    .mesh;
    for kind in ["rest", "pencil"] {
        let engine = Engine::new(EngineOptions::default());
        let mut job = document(kind, true);
        job.edit(|job| {
            job.operations[1].overrides.insert(
                "avoid".into(),
                json!([{"name":"Temporary caul","geometry":{"volume":block}}]),
            );
        });
        let plan = engine.plan(&job, &control()).unwrap();
        let outcome = plan.outcome("top", CLEANUP).unwrap();
        assert!(outcome.path.is_none() && !outcome.no_material_remaining);
        assert!(outcome.planning_finding.is_some());
    }
}
