//! A flat at Z6 and a closed pocket at Z4, both tipped 28° around X.
//! Rough the tilted plate twice at one locked angle (#202).

use chipwise::{
    Document, Engine, EngineOptions, Job, Part, PlanControl, SimControl,
    job::{Origin, OriginZ, Setup, Stock, Workholding},
};
use chipwise_cam::Orientation;
use chipwise_sim::motion::{Feed, JointMove, MoveKind as Posted, MoveSemantic};
use chipwise_toolpath::{MoveKind, Span};
use serde_json::json;

// A distinct feed identifies entry motion across both posts, even when
// the controller has no native command for this helix.
const RAMP: f64 = 337.;
const TILT: f64 = 28.;
const RAMP_ANGLE: f64 = 3.75;

#[test]
fn indexed_roughing_reaches_the_flat_and_pocket_once_on_posted_replay() {
    // The TCP post commands the tilted part frame. The entry is oblique
    // to its principal planes and needs linearization.
    let result = rough("xyzac-table-table");
    let (s, c) = TILT.to_radians().sin_cos();
    let mut reached_floor = None;
    let mut descending = false;
    let mut end = None;
    for m in result {
        assert_eq!(m.kind, Posted::Linear);
        // Compare along the tool, since even level chords move in Z.
        let from = c * m.from[2] - s * m.from[1];
        let to = c * m.to[2] - s * m.to[1];
        assert!(to <= from + 0.001 && to >= 4.2 - 0.001);
        descending |= to < from - 0.001;
        if (from - 4.2).abs() < 0.001 {
            reached_floor.get_or_insert(m.from);
            end = Some(m.to);
        }
    }
    assert!(descending);
    let first = reached_floor.expect("expected a floor lap at ramp feed");
    let last = end.unwrap();
    for i in 0..3 {
        assert!((first[i] - last[i]).abs() < 0.001, "open floor lap");
    }
}

#[test]
fn indexed_adaptive_keeps_the_descent_and_floor_lap_in_the_carriage_plane() {
    // The same 28° cut is horizontal in the locked table's carriage
    // frame. Read the interpreted program, including the full floor lap.
    let result = rough("xyza-table");
    let mut descending = false;
    let mut lap = 0.;
    for mov in result {
        let Posted::Arc { normal, sweep, .. } = mov.kind else {
            panic!("expected circular entry at line {}", mov.line)
        };
        assert_eq!(normal[2].abs(), 1.);
        assert!(normal[2] * sweep > 0., "expected a CCW entry");
        if mov.from[2] > mov.to[2] {
            assert_eq!(lap, 0.);
            descending = true;
        } else {
            assert_eq!(mov.from[2], mov.to[2]);
            assert!(descending);
            lap += sweep.abs();
        }
    }
    assert!(descending);
    assert!((lap - std::f64::consts::TAU).abs() < 1e-6, "lap {lap}");
}

fn rough(machine: &str) -> Vec<JointMove> {
    let part = Part::from_step(include_bytes!(
        "../../../cam/fixtures/coupons/tilted-pocket.step"
    ))
    .unwrap();
    let setup = Setup {
        origin: Origin {
            z: OriginZ::Custom,
            custom: Some([0.; 3]),
            ..Default::default()
        },
        ..Default::default()
    };
    let id = setup.id.clone();
    let mut job = Job {
        machine: machine.into(),
        setups: vec![setup],
        stock: Stock::grown([0.; 3], [0., 0., 0.5]),
        workholding: Some(Workholding::None),
        ..Default::default()
    };
    let (s, c) = TILT.to_radians().sin_cos();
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
    op.overrides.insert("ramp_mm_min".into(), json!(RAMP));
    op.overrides
        .insert("ramp_angle_deg".into(), json!(RAMP_ANGLE));
    let second = job.duplicate_operation(&first).unwrap();
    for op in &mut job.operations {
        op.name = "Clear stock".into();
    }
    let mut document = Document::new(part, job);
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
    let repeat = plan.outcome(&id, &second).unwrap();
    assert!(repeat.no_material_remaining);
    assert!(repeat.path.is_none() && repeat.omitted.is_none());
    assert!(repeat.planning_finding.is_none());
    let [path] = plan.toolpaths(&id) else {
        panic!("only the first roughing should cut")
    };
    assert_eq!(path.op.0, first);
    assert!(plan.outcome(&id, "Clear stock").is_none());
    assert_eq!(plan.outcome(&id, &first).unwrap().path, Some(path));
    let (mut flat, mut pocket, mut helix) = (false, false, false);
    for span in &path.spans {
        let (tool, moves) = match span {
            Span::ConstantAxis { axis, moves } => (axis, moves),
            Span::Reposition { .. } | Span::Event(_) => continue,
            _ => panic!("expected locked-axis Adaptive motion"),
        };
        assert!((axis - tool.get()).length() < 1e-6);
        helix |= moves.iter().any(|m| {
            m.kind == MoveKind::Ramp
                && m.curve.sweep().is_some()
                && m.curve.start().dot(axis) > m.curve.end().dot(axis) + 1e-6
        });
        for m in moves.iter().filter(|m| m.kind == MoveKind::Cut) {
            let z = m.curve.start().dot(axis);
            assert!((z - m.curve.end().dot(axis)).abs() < 1e-6);
            flat |= (z - 6.2).abs() < 0.001;
            pocket |= (z - 4.2).abs() < 0.001;
        }
    }
    assert!(helix, "retain the circular descent in part coordinates");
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
    // Ramp feed also applies to an independent straight approach to a
    // new pass. Identify those by their authored source. Every such lead
    // must descend into its original level cut at the requested feed and
    // angle. The circular entry, including the entire lap, stays separate.
    let mut entry = Vec::new();
    let mut sources = Vec::new();
    for m in &replay.motion().moves {
        if m.semantic != Some(MoveSemantic::Ramp) && m.feed != Some(Feed::PerMin(RAMP)) {
            continue;
        }
        assert_eq!(m.semantic, Some(MoveSemantic::Ramp));
        assert_eq!(m.feed, Some(Feed::PerMin(RAMP)));
        let src = m.source.expect("ramp source");
        let Span::ConstantAxis { moves, .. } = &path.spans[src.span as usize] else {
            panic!("constant axis ramp")
        };
        let motion = &moves[src.index as usize];
        assert_eq!(motion.kind, MoveKind::Ramp);
        assert_eq!(motion.feed, chipwise_toolpath::Feed::PerMinute(RAMP));
        if sources.last() != Some(&src) {
            sources.push(src);
        }
        if motion.curve.sweep().is_some() {
            entry.push(*m);
            continue;
        }
        let Span::ConstantAxis { moves: next, .. } = &path.spans[src.span as usize + 1] else {
            panic!("missing pass after lead")
        };
        assert_eq!(next[0].kind, MoveKind::Cut);
        assert_eq!(motion.curve.end(), next[0].curve.start());
        assert!(motion.curve.end().dot(axis) >= 3.5 + 0.2 - 1e-6);
        assert_eq!(m.kind, Posted::Linear);
        let chart = |p: chipwise_geom::Vec3| {
            chipwise_geom::Vec3::new(p.x, c * p.y + s * p.z, c * p.z - s * p.y)
        };
        let d = chipwise_geom::Vec3::from_array(std::array::from_fn(|i| m.to[i] - m.from[i]));
        let actual = if machine == "xyza-table" { d } else { chart(d) };
        let expected = chart(motion.curve.end() - motion.curve.start());
        assert!(
            actual.distance(expected) < 0.001,
            "line {}: {actual:?} vs {expected:?}",
            m.line
        );
        assert!(
            actual.z < 0.
                && -actual.z
                    <= actual.truncate().length() * chipwise_trig::tan(RAMP_ANGLE.to_radians()),
            "line {}: {actual:?}",
            m.line
        );
    }
    let authored = path.spans.iter().enumerate().flat_map(|(span, s)| {
        let moves = match s {
            Span::ConstantAxis { moves, .. } => moves.as_slice(),
            _ => &[],
        };
        moves
            .iter()
            .enumerate()
            .filter(|(_, m)| m.kind == MoveKind::Ramp)
            .map(move |(i, _)| (span, i))
    });
    assert!(
        sources
            .iter()
            .map(|s| (s.span as usize, s.index as usize))
            .eq(authored),
        "every ramp in order"
    );

    // Both operations have the same display name. Removing the first
    // changes the second from already clear to the only retained path.
    document.edit(|job| job.operations.retain(|op| op.id != first));
    let edited = engine.plan(&document, &PlanControl::default()).unwrap();
    assert!(edited.outcome(&id, &first).is_none());
    let surviving = edited.outcome(&id, &second).unwrap();
    assert!(!surviving.no_material_remaining);
    assert_eq!(surviving.path.unwrap().op.0, second);
    let fresh = Engine::new(EngineOptions::default())
        .plan(&document, &PlanControl::default())
        .unwrap();
    let expected = fresh.outcome(&id, &second).unwrap();
    assert_eq!(surviving.intent, expected.intent);
    assert_eq!(surviving.path, expected.path);
    assert_eq!(surviving.omitted, expected.omitted);
    assert!(plan.outcome(&id, &second).unwrap().no_material_remaining);
    entry
}
