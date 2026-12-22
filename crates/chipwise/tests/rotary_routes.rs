//! Actual machine clearance can force a different canonical connection.
use chipwise::{Document, Engine, EngineOptions, PlanControl, machines, program::LoweredSetup};
use chipwise_cam::Planner;
use chipwise_kinematics::{MachineModel, profiles};
use serde_json::json;

const OP: &str = "40000000-0000-4000-8000-000000000001";

fn facing() -> Document {
    Document::new(
        chipwise::Part::from_step(include_bytes!("../../../cam/fixtures/coupons/small-pocket.step")).unwrap(),
        serde_json::from_value(json!({
            "schema_version":2, "machine":"travel-stop", "material":"aluminum","workholding":"none",
            "stock":{"kind":"relative","xMin":0.0,"xMax":0.0,"yMin":0.0,"yMax":0.0,"zMin":0.0,"zMax":0.5},
            "setups":[{"id":"top","work_offset":"G54",
                "axes":{"z":{"direction":[0.,0.,1.]},"x":{"direction":[1.,0.,0.]}},
                "origin":{"reference":"part","x":"center","y":"center","z":"partTop"}}],
            "operations":[{"id":OP,"setup":"top","kind":"facing","enabled":true,
                "orientation":{"kind":"rotary","a":0.0},"targets":{},"overrides":{"tool":"em4"}}]
        })).unwrap(),
    )
}

fn catalog(stop: Option<[f64; 3]>) -> machines::Catalog {
    let mut model = profiles::named("xyza-table").unwrap().machine().clone();
    model.rotaries[0].winding_limit_deg = Some(270.);
    model.name = "travel-stop".into();
    let mut profile = serde_json::to_value(model).unwrap();
    profile["body_collision_exclusions"] = json!([]);
    profile["bodies"] = match stop {
        None => json!([]),
        Some(point) => json!([
            {"name":"Moving ear","mount":"Z","shape":"box","center":[300.,0.,0.],"size":[0.2,0.2,0.2]},
            {"name":"Travel stop","mount":"fixed","shape":"box","center":point,"size":[0.2,0.2,0.2]}
        ]),
    };
    machines::catalog(vec![MachineModel::from_json(&profile.to_string()).unwrap()]).unwrap()
}

#[test]
fn checked_transfer_over_a_travel_stop() {
    let doc = facing();
    let part = doc.part().inner();
    let mut job = doc.job().clone();
    // At A0 the moving ear follows the cutter, offset by +300 X and
    // the tool gauge (53 mm) in Z. Work Z zero is the facing surface.
    // The first low diagonal runs (14.2,-9.6) to (14.6,-9.0). A stop
    // centred on its midpoint clears both rows and either vertical.
    let mut options = EngineOptions::default();
    options.machines = catalog(Some([314.4, -9.3, 53.]));
    job.machine_catalog = Some(options.machines.clone());
    let engine = Engine::new(options);
    // Use the unconstrained proposal as the negative control. The
    // machine-aware linker can already avoid this contact at planning.
    let mut open_job = job.clone();
    open_job.machine_catalog = Some(catalog(None));
    let ordinary = Planner::default()
        .plan_with_stock_checks(part, open_job, engine.strategies())
        .unwrap();
    let preferred = &ordinary.programs[0];
    let with_stop = Planner::default()
        .plan_with_stock_checks(part, job, engine.strategies())
        .unwrap()
        .with_toolpaths([("top".to_owned(), preferred.toolpaths.clone())].into());
    let error = LoweredSetup::build(part, &with_stop, &with_stop.programs[0], None)
        .err()
        .expect("direct link must hit the stop");
    assert!(
        matches!(
            &error,
            chipwise_cam::chain::ChainError::Lowering(
                chipwise_kinematics::LoweringError::MachineCollision { collision, .. }
            ) if !collision.unresolved && collision.first=="Moving ear" && collision.second=="Travel stop"
        ),
        "{error}"
    );
    let cuts = |path: &chipwise_toolpath::Toolpath| {
        path.spans
            .iter()
            .filter_map(|span| match span {
                chipwise_toolpath::Span::ConstantAxis { moves, .. } => Some(moves),
                _ => None,
            })
            .flatten()
            .filter(|m| m.kind == chipwise_toolpath::MoveKind::Cut)
            .cloned()
            .collect::<Vec<_>>()
    };
    for _ in 0..2 {
        let plan = engine.plan(&doc, &PlanControl::default()).unwrap();
        let selected = &plan.toolpaths("top")[0];
        assert_ne!(*selected, preferred.toolpaths[0]);
        assert!(!cuts(selected).is_empty());
        assert_eq!(cuts(selected), cuts(&preferred.toolpaths[0]));
        let verified = engine.verify(&doc, &plan, &Default::default()).unwrap();
        let setup = &verified.setups()[0];
        assert!(setup.posted() && setup.stock_chain_complete());
        assert!(
            setup
                .motion()
                .moves
                .iter()
                .any(|m| (m.from[0] - 14.2).abs() < 1e-5
                    && (m.to[0] - 14.6).abs() < 1e-5
                    && m.from[2] > 0.2
                    && m.to[2] > 0.2)
        );
        assert_eq!(
            engine
                .post(&doc, &plan, &verified, &Default::default())
                .unwrap()
                .files
                .len(),
            1
        );
    }
}

/// A start obstruction is visible only when lowering adds setup arrival.
/// Only the pass order is free. Preserve every directed cut with its feed.
#[test]
fn late_startup_stop_can_change_a_one_way_finish_but_not_its_pattern_control() {
    use chipwise_toolpath::{MoveKind, Span, Toolpath};
    let source = facing();
    let part = source.part().inner();
    let faces = part.analysis["faces"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["kind"] == "plane" && f["direction"][2].as_f64().is_some_and(|z| z > 0.99))
        .map(|f| f["id"].as_u64().unwrap())
        .filter(|&id| part.face_chains(id as usize).unwrap().len() > 1)
        .collect::<Vec<_>>();
    assert_eq!(faces.len(), 1);
    let cuts = |path: &Toolpath| {
        let mut cuts = path
            .spans
            .iter()
            .filter_map(|s| match s {
                Span::ConstantAxis { moves, .. } => Some(moves),
                _ => None,
            })
            .flatten()
            .filter(|m| m.kind == MoveKind::Cut)
            .cloned()
            .collect::<Vec<_>>();
        cuts.sort_by_key(|m| m.tag.pass);
        cuts
    };
    for (tool, angle, rank) in [("em4", 30., 1), ("bm3", 35., 2)] {
        let mut job = source.job().clone();
        let orientation = job.operations.remove(0).orientation;
        let parameters = json!({
            "tool": tool, "stepover_mm": 2.,
            "machine_over_openings": true,
            "pass_angle_deg": angle, "linking": "oneWay"
        });
        let id = job
            .add_operation(
                "parallel",
                "top",
                chipwise_cam::OperationTargets {
                    faces: faces.clone(),
                    ..Default::default()
                },
                None,
                serde_json::from_value(parameters).unwrap(),
            )
            .unwrap();
        job.operations[0].orientation = orientation;
        // Measure the approach on this coupon, then block its extra
        // axial motion at setup arrival above all canonical cutting.
        job.machine_catalog = Some(catalog(None));
        let open = Planner::default()
            .plan_with_final_stock(part, job.clone())
            .unwrap();
        let start = open.programs[0].toolpaths[0].start_pose().unwrap().tip;
        let mut options = EngineOptions::default();
        options.machines = catalog(Some([300. + start.x, start.y, 78.]));
        job.machine_catalog = Some(options.machines.clone());
        let engine = Engine::new(options);
        let ordinary = Planner::default()
            .plan_with_stock_checks(part, job.clone(), engine.strategies())
            .unwrap();
        let path = &ordinary.programs[0].toolpaths[0];
        assert!(ordinary.has_route_choices(&id));
        assert_eq!(path.start_pose().unwrap().tip, start);
        let err = LoweredSetup::build(part, &ordinary, &ordinary.programs[0], None)
            .err()
            .unwrap();
        assert!(
            matches!(
                &err,
                chipwise_cam::chain::ChainError::Lowering(
                    chipwise_kinematics::LoweringError::MachineCollision { collision, .. }
                ) if !collision.unresolved
                    && collision.first == "Moving ear"
                    && collision.second == "Travel stop"
            ),
            "{err}"
        );
        let at_rank = |rank| {
            Planner::default()
                .machine_alternative(&id, rank)
                .plan_with_stock_checks(part, job.clone(), engine.strategies())
                .unwrap()
        };
        // With the ball mill the first alternative changes an internal
        // transfer and is still blocked on arrival.
        for rejected in 1..rank {
            let trial = at_rank(rejected);
            assert_ne!(trial.programs[0].toolpaths[0], *path);
            assert!(matches!(
                LoweredSetup::build(part, &trial, &trial.programs[0], None),
                Err(chipwise_cam::chain::ChainError::Lowering(
                    chipwise_kinematics::LoweringError::MachineCollision { .. }
                ))
            ));
        }
        let expected = at_rank(rank);
        let mut doc = Document::new(source.part().clone(), job);
        let mut reference = None;
        for locked in [false, true, false] {
            doc.edit(|j| {
                let params = &mut j.operations[0].overrides;
                if locked {
                    params.insert("link_order".into(), json!("pattern"));
                } else {
                    params.remove("link_order");
                }
            });
            let plan = engine.plan(&doc, &Default::default()).unwrap();
            let chosen = &plan.toolpaths("top")[0];
            let checked = engine.verify(&doc, &plan, &Default::default()).unwrap();
            let result = engine
                .evaluate_post(&doc, &plan, &checked, &Default::default())
                .unwrap();
            if locked {
                // The pattern's own start can differ from the free
                // order's. Compare with the independent pattern, then
                // qualify the actual startup on each machine.
                let fixed = Planner::default()
                    .plan_with_stock_checks(part, doc.job().clone(), engine.strategies())
                    .unwrap();
                assert!(chosen == &fixed.programs[0].toolpaths[0]);
                let mut clean = doc.job().clone();
                clean.machine_catalog = Some(catalog(None));
                let pattern = Planner::default()
                    .plan_with_final_stock(part, clean)
                    .unwrap();
                let reference_path = &pattern.programs[0].toolpaths[0];
                assert!(chosen == reference_path);
                let blocked = |p: &chipwise_cam::Planned| match LoweredSetup::build(
                    part,
                    p,
                    &p.programs[0],
                    None,
                ) {
                    Ok(_) => false,
                    Err(chipwise_cam::chain::ChainError::Lowering(
                        chipwise_kinematics::LoweringError::MachineCollision { collision, .. },
                    )) if !collision.unresolved
                        && collision.first == "Moving ear"
                        && collision.second == "Travel stop" =>
                    {
                        true
                    }
                    Err(e) => panic!("unexpected machine refusal: {e}"),
                };
                let held = blocked(&fixed);
                assert_eq!(result.files.len(), usize::from(!held));

                // Put the stop directly over this recipe's own arrival.
                // This must refuse even when a different order could pass.
                let tip = reference_path.start_pose().unwrap().tip;
                let mut at_pattern = EngineOptions::default();
                at_pattern.machines = catalog(Some([300. + tip.x, tip.y, 78.]));
                let constrained = Engine::new(at_pattern);
                let locked = constrained.plan(&doc, &Default::default()).unwrap();
                assert!(&locked.toolpaths("top")[0] == reference_path);
                assert!(blocked(locked.planned()));
                let held = constrained
                    .verify(&doc, &locked, &Default::default())
                    .unwrap();
                assert!(!held.setups()[0].posted());
                assert!(
                    constrained
                        .evaluate_post(&doc, &locked, &held, &Default::default())
                        .unwrap()
                        .files
                        .is_empty()
                );
                continue;
            }
            assert!(chosen == &expected.programs[0].toolpaths[0]);
            assert_ne!(chosen.start_pose().unwrap().tip, start);
            assert!(!cuts(path).is_empty());
            assert!(cuts(path) == cuts(chosen), "{tool}: directed cuts changed");
            assert!(checked.setups()[0].posted() && checked.setups()[0].stock_chain_complete());
            assert_eq!(result.files.len(), 1);
            assert_eq!(reference.get_or_insert_with(|| result.clone()), &result);
        }
    }
}

const SECOND: &str = "40000000-0000-4000-8000-000000000002";

fn two_sides(next: f64) -> Document {
    let mut job = serde_json::to_value(facing().job()).unwrap();
    job["stock"] =
        json!({"kind":"relative","xMin":0., "xMax":0., "yMin":1., "yMax":1., "zMin":1., "zMax":1.});
    job["operations"][0]["orientation"]["a"] = json!(180.);
    let mut side = job["operations"][0].clone();
    side["orientation"]["a"] = json!(next);
    side["id"] = json!(SECOND);
    job["operations"].as_array_mut().unwrap().push(side);
    Document::new(
        chipwise::Part::from_step(include_bytes!(
            "../../../cam/fixtures/step-units/cube-mm.step"
        ))
        .unwrap(),
        serde_json::from_value(job).unwrap(),
    )
}

#[test]
fn an_index_lift_follows_the_next_cut_through_replay_and_post() {
    let mut options = EngineOptions::default();
    let mut model = profiles::named("xyza-table").unwrap().machine().clone();
    model.rotaries[0].winding_limit_deg = Some(210.);
    model.name = "travel-stop".into();
    options.machines =
        machines::catalog(vec![MachineModel::from_machine(&model).unwrap()]).unwrap();
    let engine = Engine::new(options.clone());
    for next in [90., -90., 90.] {
        let doc = two_sides(next);
        let plan = engine.plan(&doc, &PlanControl::default()).unwrap();
        let first = next.signum() * 180.;
        assert_eq!(plan.planned().programs[0].rotary_indexes[OP][3], 180.);
        assert_eq!(plan.rotary_index("top", OP).unwrap()[3], first);
        assert!((plan.rotary_index("top", SECOND).unwrap()[3] - next).abs() < 1e-8);
        let verified = engine.verify(&doc, &plan, &Default::default()).unwrap();
        let setup = &verified.setups()[0];
        assert!(setup.posted() && setup.stock_chain_complete());
        let turns: Vec<_> = setup
            .motion()
            .moves
            .iter()
            .filter(|m| m.from[3] != m.to[3])
            .map(|m| (m.from[3], m.to[3]))
            .collect();
        assert_eq!(turns, vec![(0., first), (first, next)]);
        let posted = engine
            .post(&doc, &plan, &verified, &Default::default())
            .unwrap();
        let text = &posted.files[0].text;
        assert!(text.contains(&format!("G0 A{first}")) && text.contains(&format!("G0 A{next}")));
        // Re-open the authored orientations in a new engine. No local
        // binding, prior job, or earlier winding may survive this route.
        let reopened = Document::load(doc.part().clone(), &doc.save()).unwrap();
        let fresh = Engine::new(options.clone());
        let replanned = fresh.plan(&reopened, &Default::default()).unwrap();
        let checked = fresh
            .verify(&reopened, &replanned, &Default::default())
            .unwrap();
        assert_eq!(
            fresh
                .post(&reopened, &replanned, &checked, &Default::default())
                .unwrap(),
            posted
        );
    }
}

#[test]
fn a_machine_stop_above_planning_clearance_requires_a_different_entry() {
    let original = facing();
    let mut j = serde_json::to_value(original.job()).unwrap();
    j["operations"][0]["kind"] = json!("outside_profile");
    j["operations"][0]["overrides"]["floor_z_mm"] = json!(-1.);
    j["operations"][0]["overrides"]["multiple_depths"] = json!(false);
    j["operations"][0]["params"] = json!({"floor_z_mm":{"value":-1.}});
    j["stock"] = json!({"kind":"relative","xMin":0.1,"xMax":0.1,"yMin":0.1,"yMax":0.1,"zMin":0.0,"zMax":0.1});
    let job: chipwise::Job = serde_json::from_value(j).unwrap();
    let doc = Document::new(original.part().clone(), job);
    let part = doc.part().inner();
    let mut options = EngineOptions::default();
    options.machines = catalog(None);
    let baseline = Engine::new(options.clone())
        .plan(&doc, &Default::default())
        .unwrap();
    let start = baseline.toolpaths("top")[0].start_pose().unwrap().tip;
    // The work coordinate origin is at the top of the part. A moving
    // ear is 300 mm to the right of the 53 mm gauge tool. The fixed
    // stop crosses the machine entry above all the linker's motion.
    options.machines = catalog(Some([300. + start.x, start.y, 78.]));
    let mut constrained = doc.job().clone();
    constrained.machine_catalog = Some(options.machines.clone());
    let engine = Engine::new(options);
    let planned = Planner::default()
        .plan_with_stock_checks(part, constrained, engine.strategies())
        .unwrap();
    let ordinary = &planned.programs[0];
    assert_eq!(&ordinary.toolpaths[..], baseline.toolpaths("top"));
    let error = LoweredSetup::build(part, &planned, ordinary, None)
        .err()
        .expect("the original entry crosses the stop");
    assert!(
        matches!(
            &error,
            chipwise_cam::chain::ChainError::Lowering(
                chipwise_kinematics::LoweringError::MachineCollision { collision, .. }
            ) if !collision.unresolved && collision.first == "Moving ear"
                && collision.second == "Travel stop"
        ),
        "{error:?}"
    );
    let selected = engine.plan(&doc, &Default::default()).unwrap();
    let path = &selected.toolpaths("top")[0];
    assert!(path.start_pose().unwrap().tip.distance(start) > 0.2);
    same_loop(path, &ordinary.toolpaths[0]);
    let verification = engine.verify(&doc, &selected, &Default::default()).unwrap();
    assert!(verification.setups()[0].stock_chain_complete());
    let posted = engine
        .post(&doc, &selected, &verification, &Default::default())
        .unwrap();
    assert_eq!(posted.files.len(), 1);
}

/// Compare the directed contour on its own arc-length clock from a
/// common vertex. A legal seam may split a line or circular primitive.
fn same_loop(a: &chipwise_toolpath::Toolpath, b: &chipwise_toolpath::Toolpath) {
    use chipwise_toolpath::{MoveKind, Span};
    let curves = |path: &chipwise_toolpath::Toolpath| {
        path.spans
            .iter()
            .filter_map(|span| match span {
                Span::ConstantAxis { moves, .. } => Some(moves),
                _ => None,
            })
            .flatten()
            .filter(|m| m.kind == MoveKind::Cut)
            .map(|m| m.curve)
            .collect::<Vec<_>>()
    };
    let (mut left, mut right) = (curves(a), curves(b));
    let (i, j) = left
        .iter()
        .enumerate()
        .find_map(|(i, curve)| {
            right
                .iter()
                .position(|other| other.start().distance(curve.start()) < 1e-7)
                .map(|j| (i, j))
        })
        .expect("common contour vertex");
    left.rotate_left(i);
    right.rotate_left(j);
    let at = |curves: &[chipwise_geom::Curve3], mut s: f64| {
        for c in curves {
            if s <= c.length() {
                return c.point_at(s);
            }
            s -= c.length();
        }
        panic!("cut ended early")
    };
    assert!((a.cutting_length() - b.cutting_length()).abs() < 1e-6);
    let length: f64 = left.iter().map(|c| c.length()).sum();
    let other: f64 = right.iter().map(|c| c.length()).sum();
    assert!((length - other).abs() < 1e-6 && length > 0.);
    for i in 0..512 {
        let s = length * f64::from(i) / 512.;
        assert!(at(&left, s).distance(at(&right, s)) < 1e-6);
    }
}
