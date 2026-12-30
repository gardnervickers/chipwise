use super::*;
use chipwise_cutter::CutterShape;
use chipwise_dexel::{
    part::PartMesh,
    stock::{Settings, StockShape},
    tool::Tool,
};
use chipwise_kinematics::Xyz;
use chipwise_sim::{
    motion::{JointMove, MoveKind, MoveSemantic as Sem},
    verdict::{Simulation, simulate},
};

const FRAME: Frame = Frame {
    rows: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
    origin: [0.; 3],
};
fn rough() -> Operation {
    Operation {
        id: "a".into(),
        name: "Rough".into(),
        kind: OpKind::Roughing,
        engagement_pct: Some(40.),
        faces: vec![],
        floor_leave: None,
        wall_leave: None,
    }
}
fn path(points: &[[f64; 3]], kinds: &[Sem]) -> Vec<JointMove> {
    let joints = |[x, y, z]: [f64; 3]| [x, y, z, 0., 0., 0.];
    points
        .windows(2)
        .enumerate()
        .map(|(i, p)| {
            let mut m = JointMove::new(
                MoveKind::Linear,
                joints(p[0]),
                joints(p[1]),
                i as f64,
                i as f64 + 1.,
            );
            m.semantic = Some(kinds[i]);
            m.op = Some(0);
            m.tool = Some(0);
            m.line = 12 + i;
            m
        })
        .collect()
}
fn sweep(moves: &[JointMove], part: Option<&PartMesh>) -> (Simulation, Tool) {
    let tool = Tool::from_shape(17, CutterShape::Flat { diameter: 2. }, 3., 8., 2., &[]).unwrap();
    let stock = simulate(
        &Xyz::default(),
        moves,
        StockShape::Box {
            min: [0., -2., -2.],
            max: [10., 2., 0.],
        },
        std::slice::from_ref(&tool),
        part,
        Settings {
            spacing: Some(0.1),
            finish_tolerance: 0.1,
        },
    )
    .unwrap();
    assert!(stock.collisions.is_empty());
    (stock, tool)
}
fn measure(moves: &[JointMove], op: &Operation) -> Vec<Row> {
    let (stock, tool) = sweep(moves, None);
    evidence::measure(
        &Xyz::default(),
        &stock,
        moves,
        &[tool],
        std::slice::from_ref(op),
        FRAME,
    )
}

#[test]
fn removal_clock_separates_retracing_the_same_line_and_the_air_at_both_ends() {
    let mut moves = path(
        &[[-2., 0., -1.], [12., 0., -1.], [-2., 0., -1.]],
        &[Sem::Cut, Sem::Cut],
    );
    moves[1].line = moves[0].line;
    let (stock, tool) = sweep(&moves, None);
    let rows = timeline::capture(&Xyz::default(), &stock, &moves, &[tool], FRAME).unwrap();
    let volume = |span: &[f64; 7]| span[4..].iter().sum::<f64>();
    let first = &rows[0].spans;
    let hit: Vec<_> = first.iter().filter(|s| volume(s) > 1e-10).collect();
    assert!((first.iter().map(volume).sum::<f64>() - 20.).abs() < 0.2);
    // R1 first touches X0 with its centre at -1, last clears X10 at
    // X9 through X10 depending on position across the slot.
    assert!((hit[0][0] - 1. / 14.).abs() < 0.01);
    assert!((11. / 14. ..=12.1 / 14.).contains(&hit.last().unwrap()[0]));
    assert!(rows[1].spans.iter().all(|s| volume(s) < 1e-10));
}

#[test]
fn first_removal_tracks_axial_feed_and_arcs_in_model_coordinates() {
    let mut moves = path(
        &[[3., 0., 1.], [3., 0., -1.], [7., 0., -1.]],
        &[Sem::Plunge, Sem::Cut],
    );
    moves[1].kind = MoveKind::Arc {
        center: [5., 0., -1.],
        normal: [0., 0., 1.],
        sweep: std::f64::consts::PI,
    };
    let (stock, tool) = sweep(&moves, None);
    let frame = Frame {
        origin: [10., -7., 3.],
        ..FRAME
    };
    let trace = timeline::capture(&Xyz::default(), &stock, &moves, &[tool], frame).unwrap();
    let plunge = &trace[0].spans;
    let arc = &trace[1].spans;
    let first = plunge
        .iter()
        .find(|s| s[4..].iter().sum::<f64>() > 0.)
        .unwrap();
    assert!((first[0] - 0.5).abs() < 0.03);
    assert!(arc.iter().any(|s| s[2] < -8.99));
    assert!(arc.iter().all(|s| (s[3] - 2.).abs() < 1e-8));
    let total: f64 = trace
        .iter()
        .flat_map(|r| &r.spans)
        .flat_map(|s| &s[4..])
        .sum();
    assert!((total - stock.removed_volume_by_operation()[&0]).abs() < 1e-8);
}

#[test]
fn slot_repeat_and_positive_return_are_distinct() {
    // Cross a 10 mm blank, then reverse with or without a fresh edge.
    for (offset, category) in [(0., "empty"), (0.2, "light"), (0.8, "ordinary")] {
        let op = rough();
        let moves = path(
            &[
                [-2., 0., -1.],
                [12., 0., -1.],
                [12., offset, -1.],
                [-2., offset, -1.],
            ],
            &[Sem::Cut, Sem::Link, Sem::Cut],
        );
        let rows = measure(&moves, &op);
        assert!((rows[0].mm3.unwrap() - 20.).abs() < 0.2);
        assert!((rows[2].mm3.unwrap() - 10. * offset).abs() < 0.2);
        let events = review::events(&rows, &[op]);
        let cues = serde_json::to_value(&events).unwrap();
        let v = cues.as_array().unwrap();
        let wide = v.iter().find(|e| e["category"] == "wide").unwrap();
        assert_eq!(wide["witness"], 0);
        assert!(wide["evidence"]["peak_mm"].as_f64().unwrap() > 1.9);
        assert!(wide["time"].as_f64().unwrap() < 1.);
        let returns: Vec<_> = v.iter().filter(|e| e["first"] == 2).collect();
        if category == "ordinary" {
            assert!(returns.is_empty(), "{cues}");
        } else {
            assert_eq!(returns.len(), 1, "offset {offset}, {cues}");
            assert_eq!(returns[0]["category"], category);
        }
    }
}

#[test]
fn entry_retract_and_duplicate_line_boundaries() {
    let moves = path(
        &[
            [-2., 0., -1.],
            [12., 0., -1.],
            [12., 0., 5.],
            [-2., 0., 5.],
            [-2., 0., -1.],
            [12., 0., -1.],
        ],
        &[Sem::Cut, Sem::Retract, Sem::Rapid, Sem::Link, Sem::Cut],
    );
    let mut op = rough();
    op.engagement_pct = None;
    let rows = measure(&moves, &op);
    let events = serde_json::to_value(review::events(&rows, std::slice::from_ref(&op))).unwrap();
    assert_eq!(events[0]["category"], "travel");
    assert_eq!(events[0]["evidence"]["retracts"], 1);
    assert_eq!(events[0]["evidence"]["extra_distance_mm"], 12.);
    assert_eq!(events[0]["time"], 1.);
    assert_eq!(events[1]["category"], "empty");
    let mut mixed = moves;
    mixed[4].line = mixed[0].line;
    mixed[0].semantic = Some(Sem::Lead);
    let rows = measure(&mixed, &op);
    assert_eq!(rows[4].mm3, None);
    assert!(review::events(&rows, &[op]).is_empty());
}

#[test]
fn final_stock_needs_matching_face_and_excess_over_leave() {
    let mut points = vec![];
    for z in [-2., -1.] {
        points.extend([[0., -2., z], [10., -2., z], [10., 2., z], [0., 2., z]]);
    }
    let part = PartMesh::with_face_ids(
        points,
        vec![
            [0, 2, 1],
            [0, 3, 2],
            [4, 5, 6],
            [4, 6, 7],
            [0, 1, 5],
            [0, 5, 4],
            [1, 2, 6],
            [1, 6, 5],
            [2, 3, 7],
            [2, 7, 6],
            [3, 0, 4],
            [3, 4, 7],
        ],
        vec![0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5],
    )
    .unwrap();
    let moves = path(&[[-2., 0., -1.], [12., 0., -1.]], &[Sem::Cut]);
    let (stock, _) = sweep(&moves, Some(&part));
    let mut op = rough();
    op.kind = OpKind::FlatFinish;
    op.faces = vec![1];
    op.floor_leave = Some(0.);
    op.wall_leave = Some(0.);
    let inspect =
        |op: &Operation| review::finish(&stock, std::slice::from_ref(op), FRAME, 0.1).unwrap();
    let regions = inspect(&op);
    assert_eq!(regions.len(), 2);
    assert!(regions.iter().all(|r| r["peak_mm"].as_f64().unwrap() > 0.9));
    op.faces = vec![0];
    assert!(inspect(&op).is_empty());
    op.faces = vec![1];
    op.floor_leave = Some(1.);
    assert!(inspect(&op).is_empty());
}

#[test]
fn report_literally_preserves_untrusted_labels() {
    let label = "</script><script>throw 42</script>";
    let source = html(&json!({"label":label}).to_string());
    assert!(!source.contains(label));
    assert!(source.contains("\\u003c/script>"));
}

#[test]
fn small_positive_return_with_no_probe_agreement_is_not_empty() {
    let op = rough();
    let moves = path(
        &[
            [-2., 0., -1.],
            [12., 0., -1.],
            [12., 0.02, -1.],
            [-2., 0.02, -1.],
        ],
        &[Sem::Cut, Sem::Link, Sem::Cut],
    );
    let mut rows = measure(&moves, &op);
    assert!(rows[2].mm3.unwrap() > 0.);
    // Inject the disputed probe evidence independent of probe spacing.
    rows[2].contacts = 0;
    rows[2].peak = None;
    rows[2].unresolved = 1;
    let cues = serde_json::to_value(review::events(&rows, &[op])).unwrap();
    assert!(
        cues.as_array()
            .unwrap()
            .iter()
            .any(|c| c["category"] == "trace")
    );
    assert!(
        !cues
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["category"] == "empty")
    );
}

#[test]
fn attribution_requires_both_stock_checks() {
    use chipwise::replay::{StockAudit, verify_stock_motion};
    use chipwise_dexel::stock::{proof::Reason, seed};
    let check = |height| {
        let moves = path(&[[-2., 0., height], [12., 0., height]], &[Sem::Link]);
        let stock = seed::shape(StockShape::Box {
            min: [0., -2., -2.],
            max: [10., 2., 0.],
        })
        .unwrap();
        let tool =
            Tool::from_shape(17, CutterShape::Flat { diameter: 2. }, 3., 8., 2., &[]).unwrap();
        verify_stock_motion(
            stock,
            &Xyz::default(),
            &moves,
            &[tool],
            &std::sync::atomic::AtomicBool::new(false),
        )
        .unwrap()
    };
    let clear = check(0.1);
    assert_eq!(stock_exclusion(0, &clear), None);
    let hit = check(-1.);
    assert_eq!(hit.contacts, 1);
    assert!(stock_exclusion(0, &hit).unwrap().contains("contacts"));
    assert!(stock_exclusion(1, &clear).unwrap().contains("contacts"));
    let gap = StockAudit::unavailable(1, Reason::History);
    assert!(stock_exclusion(0, &gap).unwrap().contains("unresolved"));
}

#[test]
fn posted_cuts_use_nc_lines_and_the_profile_clock() -> Result<()> {
    use chipwise::job::{Job, Setup, Stock};
    let part = Part::from_step(include_bytes!(
        "../../../../cam/fixtures/coupons/pocket.step"
    ))?;
    let setup = Setup::default();
    let id = setup.id.clone();
    let mut job = Job {
        stock: Stock::grown([0.; 3], [0., 0., 2.]),
        setups: vec![setup],
        ..Default::default()
    };
    let op = job.add_operation(
        "facing",
        &id,
        Default::default(),
        None,
        [("tool".into(), json!("em8"))].into_iter().collect(),
    )?;
    let doc = Document::new(part, job);
    let engine = Engine::new(EngineOptions::default());
    let plan = engine.plan(&doc, &Default::default())?;
    let verified = engine.verify(&doc, &plan, &Default::default())?;
    let posted = engine.evaluate_post(&doc, &plan, &verified, &Default::default())?;
    let sim = &verified.setups()[0];
    assert!(sim.posted() && sim.stock_chain_complete());
    assert_eq!(
        stock_exclusion(sim.stock().collisions.len(), sim.continuous_stock()),
        None
    );
    let replay = sim.replay();
    let frame = setup_frame(plan.planned(), Some(sim.setup()))?;
    let ops = operations(&plan, &doc.resolve(&plan)?, replay)?;
    let rows = evidence::measure(
        replay.machine.as_ref(),
        sim.stock(),
        &sim.motion().moves,
        &replay.tools,
        &ops,
        frame,
    );
    let peak = rows.iter().find_map(|r| r.peak).expect("effective cut");
    let row = &rows[peak.index];
    assert_eq!(ops[row.op.unwrap()].id, op);
    let m = &sim.motion().moves[peak.index];
    assert!(
        posted.files[0]
            .text
            .lines()
            .nth(row.line - 1)
            .unwrap()
            .contains("G1")
    );
    let f = chipwise_kinematics::norm(chipwise_kinematics::sub(peak.tip, row.from)) / row.length();
    assert!((peak.time - m.time_at(f)).abs() < 1e-8);
    assert!(peak.start <= peak.time && peak.time <= peak.end);
    Ok(())
}
