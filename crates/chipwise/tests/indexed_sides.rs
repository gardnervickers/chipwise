//! A host replays and posts a bar with one roughing toolpath per angle.
//! Each side cuts the material the previous sides left.

use chipwise::{Document, Engine, EngineOptions, Job, Part, PlanControl, PostRequest, SimControl};
use chipwise_toolpath::{RepositionReason, Span};
use serde_json::json;

/// A 12 mm bar with a flat along one side, roughed from 16 mm bar.
const BAR_FLAT: &[u8] = include_bytes!("../../../cam/fixtures/coupons/bar-flat.step");

#[test]
fn a_host_replays_and_posts_each_side_at_its_index() {
    replay_and_post("pm728vt", true);
}

#[test]
fn plain_fourth_axis_agrees_on_touch_off_entry_and_park() {
    replay_and_post("xyza-table", false);
}

fn bar_document(machine: &str, custom: bool) -> Document {
    let job: Job = serde_json::from_value(json!({
        "schema_version": 2,
        "material": "aluminum",
        "machine": machine,
        "stock": {"kind": "round", "axis": "x", "diameter": {"fixed": 16.0}, "length": {"grow": 0.0}},
        "setups": [{
            "id": "top",
            "axes": {"z": {"direction": [0.0, 0.0, 1.0]}, "x": {"direction": [1.0, 0.0, 0.0]}},
            "work_offset": "G54",
            "origin": (if custom { json!({"custom": [0.0, 0.0, 0.0]}) } else { json!({}) })
        }],
        "workholding": "none",
        "operations": [{
            "id": "3c1275d1-1008-407e-ba03-abb216640731",
            "setup": "top",
            "kind": "roughing",
            "name": "Rough A0",
            "enabled": true,
            "targets": {},
            "orientation": {"kind": "rotary", "a": 0.0},
            "overrides": {"tool": "em4"}
        }, {
            "id": "3c1275d1-1008-407e-ba03-abb216640732",
            "setup": "top",
            "kind": "roughing",
            "name": "Rough A180",
            "enabled": true,
            "targets": {},
            "orientation": {"kind": "rotary", "a": 180.0},
            "overrides": {"tool": "em4"}
        }]
    }))
    .unwrap();
    Document::new(Part::from_step(BAR_FLAT).unwrap(), job)
}

/// Reuse a real indexed job, keeping geometry, toolpaths and indexes fixed.
/// Replaying the old moves after raising a clearance must be refused even
/// if the same posting has just succeeded from the cache.
#[test]
fn indexed_clearance_policy_edit_invalidates_a_cached_post() {
    use chipwise::{post::post_setup_for_replay, replay::ReplayMemo};
    use chipwise_cam::{Planned, spec::settings::CLEARANCE};
    use std::{collections::BTreeMap, sync::atomic::AtomicBool};
    let doc = bar_document("xyza-table", false);
    let engine = Engine::new(EngineOptions::default());
    let plan = engine.plan(&doc, &PlanControl::default()).unwrap();
    let source = plan.planned();
    let mut planned = source.with_toolpaths(BTreeMap::from([(
        "top".into(),
        source.programs[0].toolpaths.clone(),
    )]));
    let memo = ReplayMemo::default();
    let post = |p: &Planned, cache| {
        post_setup_for_replay(
            doc.part().inner(),
            p,
            &p.programs[0],
            &BTreeMap::new(),
            &AtomicBool::new(false),
            cache,
        )
        .map(|result| result.0.text.clone())
        .map_err(|e| e.to_string())
    };
    let before = post(&planned, Some(&memo)).unwrap();
    assert!(before.contains("A180"));
    assert_eq!(before, post(&planned, Some(&memo)).unwrap());
    let op = &mut planned.job.operations[1];
    let prior = op.params.clone();
    op.params[CLEARANCE.native] = json!({"value":28.0});
    let warm = post(&planned, Some(&memo)).unwrap_err();
    let fresh = post(&planned, None).unwrap_err();
    assert_eq!(warm, fresh);
    assert!(warm.contains("clearance certificate"), "{warm}");
    planned.job.operations[1].params = prior;
    assert_eq!(before, post(&planned, Some(&memo)).unwrap());
}

fn replay_and_post(machine: &str, custom: bool) {
    let engine = Engine::new(EngineOptions::default());
    let document = bar_document(machine, custom);
    let plan = engine.plan(&document, &PlanControl::default()).unwrap();
    let verification = engine
        .verify(&document, &plan, &SimControl::default())
        .unwrap();
    let [setup] = verification.setups() else {
        panic!("one setup");
    };
    let removed: f64 = setup.stock().removed_volume_by_line().values().sum();
    assert!(removed > 0.0, "the replay cuts stock");
    let posted = engine
        .post(&document, &plan, &verification, &PostRequest::default())
        .unwrap();
    assert!(!posted.files.is_empty(), "held: {:?}", posted.held);
    // The program names both toolpaths, and turns to the second side's index.
    for file in &posted.files {
        assert!(file.text.contains("Rough A0"), "{}", file.text);
        assert!(file.text.contains("Rough A180"), "{}", file.text);
        assert!(file.text.contains("A180"), "{}", file.text);
        if !custom {
            // The 16 mm bar sweeps 8 mm above the centreline. Keep
            // 10 mm of withdrawal plus any higher fixture/part margin,
            // without the extra 3.31 mm from the stock box's corners.
            assert!(setup.posted());
            let moves = &setup.motion().moves;
            let mut turns = moves
                .iter()
                .enumerate()
                .filter(|(_, m)| m.from[3] != m.to[3]);
            let (at, index) = turns.next().unwrap();
            assert_eq!([index.from[3], index.to[3]], [0., 180.]);
            assert_eq!(index.from[..3], index.to[..3]);
            assert!((18.0..20.0).contains(&index.from[2]), "{:?}", index.from);
            // The program ends at the checked retract: no turn back to A0,
            // and the tool stays above the swept bar.
            assert!(turns.next().is_none());
            assert!(moves[at..].iter().all(|m| m.to[3] == 180.));
            // Check actual decoded joint moves, not only the angle word.
            // A pure spindle-axis move after the index must stay in the
            // identical part-frame column for its whole length.
            let mut columns = 0;
            for leg in &moves[at + 1..] {
                let pose = |f| leg.pose(&*setup.replay().machine, f);
                assert_eq!(pose(0.5).axis, [0., 0., -1.]);
                if leg.is_constant_axis_linear()
                    && leg.from[..2] == leg.to[..2]
                    && leg.from[2] != leg.to[2]
                {
                    columns += 1;
                    for f in [0.5, 1.] {
                        assert_eq!(pose(f).tip[..2], pose(0.).tip[..2]);
                    }
                }
            }
            assert!(columns > 0);
            let last = moves.last().unwrap();
            assert!(last.to[2] >= 18.0, "{:?}", last.to);
            assert!(
                file.text
                    .contains("Y0 and Z0 on the A axis. X0 at the right stock end.")
            );
            assert!(file.text.contains("G91 G28 Z0\nG90\n"));
            let blocks: Vec<_> = file.text.lines().collect();
            let change = blocks
                .iter()
                .position(|line| line.ends_with(" M6"))
                .unwrap();
            assert_eq!(blocks[change + 1], "G0 A0");
            assert!(blocks[change + 2].starts_with("G43 H"));
            assert!(blocks[change + 3].starts_with("G0 Z"));
            assert!(blocks[change + 4].starts_with("G0 X"));
            assert!(blocks[change + 4].contains(" Y") && !blocks[change + 4].contains(" Z"));
            assert!(file.text.ends_with("\nM5 M9\nG49\nM2\n"), "{}", file.text);
        }
    }
}

/// Roughing plans around the chuck that holds the bar: the bar between the
/// jaws and the part is stock like any other, but the passes that would
/// clear it stay a holder's reach off the jaws instead of running into
/// them, so the side the chuck end is open on still roughs, with nothing
/// for the collision checks to refuse.
#[test]
fn roughing_plans_around_the_chuck_holding_the_bar() {
    let job: Job = serde_json::from_value(json!({
        "schema_version": 2,
        "material": "aluminum",
        "machine": "pm728vt",
        "stock": {"kind": "round", "axis": "x", "diameter": {"fixed": 16.0}, "length": {"grow": 0.0}},
        "setups": [{
            "id": "top",
            "axes": {"z": {"direction": [0.0, 0.0, 1.0]}, "x": {"direction": [1.0, 0.0, 0.0]}},
            "work_offset": "G54",
            "origin": {"custom": [0.0, 0.0, 0.0]},
            "chuck": {"stickOut": 10.0}
        }],
        "workholding": "none",
        "operations": [{
            "id": "3c1275d1-1008-407e-ba03-abb216640733",
            "setup": "top",
            "kind": "roughing",
            "name": "Rough A180",
            "enabled": true,
            "targets": {},
            "orientation": {"kind": "rotary", "a": 180.0},
            "overrides": {"tool": "em4"}
        }]
    }))
    .unwrap();
    let engine = Engine::new(EngineOptions::default());
    let document = Document::new(Part::from_step(BAR_FLAT).unwrap(), job);
    let plan = engine.plan(&document, &PlanControl::default()).unwrap();
    let [outcome] = plan.planned().operation_outcomes.as_slice() else {
        panic!("one outcome");
    };
    let collisions: Vec<_> = outcome.collision_errors().collect();
    assert!(collisions.is_empty(), "{collisions:?}");
    let contacts: Vec<_> = plan.retained_contacts().collect();
    assert!(contacts.is_empty(), "{contacts:?}");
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

    // Near the open end of the stick-out the outer skin must be cut,
    // while the same skin next to the jaws must still stand.
    for (x, remains) in [(-1., false), (-9., true)] {
        let point = [x, 0., -6.5];
        assert!(stock.contains(point, -1.), "no blank at {point:?}");
        assert_eq!(stock.contains(point, f64::INFINITY), remains, "{point:?}");
    }
    // No pass is left out for want of a way in past the jaws.
    let unarrived: Vec<_> = outcome
        .adaptive_gaps()
        .iter()
        .filter(|gap| gap.reason == chipwise_cam::engine::AdaptiveGapReason::NoCertifiedArrival)
        .map(|gap| gap.area_mm2)
        .collect();
    assert!(
        unarrived.is_empty(),
        "{unarrived:?} mm2 left with no arrival"
    );
    let outcome = serde_json::to_value(outcome).unwrap();
    assert_eq!(outcome["status"], "planned", "{outcome}");
    // The jaws hold the bar's 10 mm end, ending 10 mm short of the part
    // at x 0. The tool cuts up to the part's held end and keeps its tip a
    // radius clear of them.
    let [toolpath] = plan.toolpaths("top") else {
        panic!("one toolpath");
    };
    let nearest = toolpath.bounds().min.x;
    assert!(
        nearest < 0.0,
        "the cut stops at x {nearest}, short of the part"
    );
    assert!(
        nearest > -10.0 + 2.0,
        "a cut at x {nearest} runs into the jaws"
    );
}

/// The short flat has the same indexed setup as the bearing block. The
/// workbench starts with one operation at setup Z and duplicates the last
/// side each time, then writes the angle chosen on that copy's dial.
fn short_bar(angles: &[f64]) -> Document {
    let part = Part::from_step(include_bytes!(
        "../../../cam/fixtures/coupons/bar-flat-short.step"
    ))
    .unwrap();
    let mut draft = chipwise::config::Draft::new("bar.step", part.sha256());
    draft.settings["stock"] = json!({"mode":"cylinder","axis":"x","diameter":14.,"ends":0.});
    draft.settings["machine"]["profileId"] = json!("pm728vt");
    draft.settings["workholding"] = json!("none");
    let top = draft.add_setup("top", None).unwrap();
    draft
        .setup_settings
        .insert(top, json!({"origin":{"custom":[0., 0., 0.]}}));
    draft.engine.setups[0].fixture_program = false;
    draft.engine.operations.push(
        serde_json::from_value(json!({
            "id":"44403918-f89e-53fe-b80c-ed4b06589b85", "setup":"top",
            "kind":"roughing", "name":"Rough stock", "enabled":true, "targets":{},
            "overrides":{"tool":"em6", "floor_z_mm":0.0}
        }))
        .unwrap(),
    );
    let mut ids = vec![draft.engine.operations[0].id.clone()];
    for &angle in angles {
        let source = ids.last().unwrap();
        let result = draft
            .edit("duplicate", Some(source), &json!({}), None, part.inner())
            .unwrap();
        let copy = result["opId"].as_str().unwrap();
        assert_eq!(draft.ops[copy].duplicate_of.as_ref(), Some(source));
        assert!(!ids.iter().any(|id| id == copy));
        draft
            .edit(
                "edit",
                Some(copy),
                &json!({"orientation":{"kind":"rotary","a":angle}}),
                None,
                part.inner(),
            )
            .unwrap();
        ids.push(copy.to_owned());
    }
    let job = draft.prepare(part.inner()).unwrap();
    assert!(job.operations.iter().map(|op| &op.id).eq(&ids));
    Document::new(part, job)
}

#[test]
fn three_indexed_copies_cut_the_previous_stock_and_post() {
    let mut document = short_bar(&[90., 180., 270.]);
    let engine = Engine::new(EngineOptions::default());
    let plan = engine.plan(&document, &PlanControl::default()).unwrap();
    let paths = plan.toolpaths("top");
    assert_eq!(paths.len(), 4, "{:?}", plan.planned().operation_outcomes);
    for ((path, op), angle) in paths
        .iter()
        .zip(&document.job().operations)
        .zip([0., 90., 180., 270.])
    {
        assert_eq!(path.op.0, op.id);
        assert!(path.cutting_length() > 0.);
        let index = plan
            .rotary_index("top", &op.id)
            .expect("fixed rotary index");
        assert_eq!(index[3].rem_euclid(360.), angle);
        assert_eq!(plan.rotary_index("other", &op.id), None);
    }
    assert_eq!(plan.rotary_index("top", "missing"), None);
    // Every side after the first turns to its index once its leading events
    // are done, and holds under the limits it was published with.
    let turns = |plan: &chipwise::Plan| -> Vec<bool> {
        let program = plan
            .planned()
            .programs
            .iter()
            .find(|program| program.setup == "top")
            .unwrap();
        program
            .toolpaths
            .iter()
            .zip(program.toolpaths.options())
            .map(|(path, limits)| {
                assert_eq!(path.validate(limits), Ok(()), "{}", path.op.0);
                let events = path
                    .spans
                    .iter()
                    .take_while(|span| matches!(span, Span::Event(_)))
                    .count();
                let turn = |span: &Span| {
                    matches!(
                        span,
                        Span::Reposition {
                            reason: RepositionReason::OrientationChange,
                            ..
                        }
                    )
                };
                assert!(path.spans[events + 1..].iter().all(|span| !turn(span)));
                turn(&path.spans[events])
            })
            .collect()
    };
    assert_eq!(turns(&plan), [false, true, true, true]);
    let verification = engine
        .verify(&document, &plan, &SimControl::default())
        .unwrap();
    let posted = engine
        .post(&document, &plan, &verification, &PostRequest::default())
        .unwrap();
    assert!(!posted.files.is_empty(), "held: {:?}", posted.held);
    // The side copied to A90 must see A0's removal. With A0 switched off,
    // that same A90 operation is now the first to cut the full round bar.
    document.edit(|job| {
        job.operations.truncate(2);
        job.operations[0].enabled = false;
    });
    let alone = engine.plan(&document, &PlanControl::default()).unwrap();
    let first = &alone.toolpaths("top")[0];
    assert_eq!(first.op, paths[1].op);
    assert!(paths[1].cutting_length() < first.cutting_length());
    // With nothing before it, A90 no longer turns into its index.
    assert_eq!(turns(&alone), [false]);
}

/// Plan setup Z and A90 together. Keep the first operation intact, then
/// promote the indexed operation's fed links to uncertified rapids. The
/// whole-motion check rejects a rapid that relied on a zero-gap feed.
/// Check the decoder's independent rapid policy with an air crossing.
#[test]
fn indexed_roughing_holds_its_rapids_to_their_clearance_fresh_and_from_kept_stretches() {
    use chipwise::{post::post_setup_for_replay, replay::ReplayMemo};
    use chipwise_cam::{Planned, ValidatedToolpath};
    use std::{collections::BTreeMap, sync::atomic::AtomicBool};

    let document = short_bar(&[90.]);
    let engine = Engine::new(EngineOptions::default());
    let plan = engine.plan(&document, &PlanControl::default()).unwrap();
    let planned = plan.planned();
    let part = document.part().inner();
    let names = BTreeMap::new();
    let canceled = AtomicBool::new(false);
    let post = |planned: &Planned, memo: Option<&ReplayMemo>| {
        post_setup_for_replay(part, planned, &planned.programs[0], &names, &canceled, memo)
    };
    let (fresh, lowering) = post(planned, None).unwrap();
    let options = lowering.setup().lowering.options();
    assert!(options.setup_envelope.is_some());
    let program = &planned.programs[0];
    assert_eq!(program.toolpaths.len(), 2);
    for path in program.toolpaths.iter() {
        assert!(options.rapid_clearance_by_op.contains_key(&path.op.0));
    }
    assert!(
        program
            .rotary_indexes
            .values()
            .any(|index| index[3].rem_euclid(360.) == 90.)
    );
    let memo = ReplayMemo::default();
    for _ in 0..2 {
        assert_eq!(post(planned, Some(&memo)).unwrap().0.text, fresh.text);
    }

    use chipwise_toolpath::{Feed, MoveKind};
    let restore = |paths: Vec<chipwise_toolpath::Toolpath>| {
        let paths = paths
            .into_iter()
            .zip(program.toolpaths.options())
            .map(|(path, limits)| ValidatedToolpath::restore(path, limits).unwrap())
            .collect();
        planned.with_toolpaths(BTreeMap::from([(program.setup.clone(), paths)]))
    };
    for air in [false, true] {
        let mut paths = program.toolpaths.to_vec();
        let mut promoted = 0;
        for span in &mut paths[1].spans {
            let Span::ConstantAxis { axis, moves } = span else {
                continue;
            };
            if air {
                // The first descent starts above the 7 mm radius bar,
                // below the requested rapid floor. Cross and return here.
                let Some(first) = moves.first().filter(|m| m.kind == MoveKind::Link) else {
                    continue;
                };
                let a = first.curve.start();
                assert_eq!(*axis, chipwise_geom::Unit3::Y);
                assert!(a.y > 7.);
                let b = a + chipwise_geom::Vec3::X;
                let way = |p, q| chipwise_toolpath::Move {
                    kind: MoveKind::Rapid,
                    feed: Feed::Rapid,
                    curve: chipwise_geom::Curve3::line(p, q).unwrap(),
                    tag: Default::default(),
                };
                moves.splice(0..0, [way(a, b), way(b, a)]);
                promoted = 2;
                break;
            }
            for motion in moves {
                if motion.kind == MoveKind::Link {
                    assert!(!motion.tag.rapid_clearance_certified);
                    motion.kind = MoveKind::Rapid;
                    motion.feed = Feed::Rapid;
                    promoted += 1;
                }
            }
        }
        assert!(promoted > 0, "no fed transfers at the second index");
        let uncertified = restore(paths);
        let mut previous = None;
        for cache in [None, Some(&memo)] {
            let refusal = post(&uncertified, cache)
                .err()
                .expect("posted uncertified")
                .to_string();
            if air {
                assert!(
                    refusal.contains("has no clearance certificate"),
                    "{refusal}"
                );
            } else {
                assert!(refusal.contains(&program.toolpaths[1].op.0), "{refusal}");
                assert!(
                    refusal.contains("Cutter clearance from incoming stock is unresolved"),
                    "{refusal}"
                );
            }
            if let Some(expected) = previous {
                assert_eq!(expected, refusal);
            }
            previous = Some(refusal);
        }
        assert_eq!(post(planned, Some(&memo)).unwrap().0.text, fresh.text);
    }
}

#[test]
fn an_authored_retract_keeps_the_indexed_rapid_floor() {
    let mut document = short_bar(&[32.]);
    document.edit(|job| {
        job.setups[0].origin.offset = Some([2., 0., 0.]);
        job.operations[0].enabled = false;
        job.operations[1].overrides.insert(
            "heights".into(),
            json!({
                "clearance": {"from": "stockTop", "offset": 18.},
                "retract": {"from": "stockTop", "offset": 2.},
                "retraction": "full",
            }),
        );
    });
    let engine = Engine::new(EngineOptions::default());
    let plan = engine.plan(&document, &PlanControl::default()).unwrap();
    let [path] = plan.toolpaths("top") else {
        panic!("{:?}", plan.planned().operation_outcomes);
    };
    let heights = &plan.planned().job.operations[1].readouts["heights"];
    assert_eq!(heights["clearance"]["z"], 25.);
    assert_eq!(heights["retract"]["z"], 9.);
    let origin: [f64; 3] = serde_json::from_value(heights["chart"]["originModel"].clone()).unwrap();
    assert!((origin[0] - 2.).abs() < 1e-9, "{origin:?}");
    let origin = chipwise_geom::Point3::from_array(origin);
    let mut levels = path.spans.iter().filter_map(|span| {
        let Span::ConstantAxis { axis, moves } = span else {
            return None;
        };
        let level = |p: chipwise_geom::Point3| (p - origin).dot(axis.get());
        Some((
            level(moves.first()?.curve.start()),
            level(moves.last()?.curve.end()),
        ))
    });
    assert!(levels.next().unwrap().0 >= 25. - 1e-9);
    assert!(levels.last().unwrap().1 >= 25. - 1e-9);
    let verification = engine
        .verify(&document, &plan, &SimControl::default())
        .unwrap();
    let posted = engine
        .post(&document, &plan, &verification, &PostRequest::default())
        .unwrap();
    assert!(!posted.files.is_empty(), "held: {:?}", posted.held);

    // Planning used the two separately transformed part coordinates.
    // Verify the actual commanded motion independently after post rounding.
    use chipwise_sim::motion::{Interpolation, MoveKind, MoveSemantic};
    let [setup] = verification.setups() else {
        panic!("one setup")
    };
    assert!(setup.posted());
    let moves = &setup.motion().moves;
    let audit = setup.continuous_stock();
    assert_eq!(audit.checked, moves.len());
    assert_eq!(audit.stopped, None);
    assert_eq!(
        (audit.contacts, audit.unresolved),
        (0, 0),
        "{:?}",
        audit.issues
    );
    let mut withdrawals = 0;
    for m in moves
        .iter()
        .filter(|m| m.semantic == Some(MoveSemantic::Retract))
    {
        assert_eq!(m.interp, Interpolation::Joint);
        assert_eq!(m.kind, MoveKind::Linear);
        assert_eq!(m.from[..2], m.to[..2]);
        assert_eq!(m.from[3..], m.to[3..]);
        assert!(m.to[2] > m.from[2]);
        withdrawals += 1;
    }
    assert!(withdrawals > 0);
}

#[test]
fn editing_the_second_index_reuses_the_first_roughing_path() {
    use chipwise_cam::OperationPlanningSource;
    let mut document = short_bar(&[90., 180.]);
    let engine = Engine::new(EngineOptions::default());
    let plan = engine.plan(&document, &PlanControl::default()).unwrap();
    assert_eq!(plan.toolpaths("top").len(), 3);
    document.edit(|job| {
        job.operations[1]
            .overrides
            .insert("floor_z_mm".into(), json!(2.));
    });
    let changed = engine.plan(&document, &PlanControl::default()).unwrap();
    let paths = changed.toolpaths("top");
    assert_eq!(paths.len(), 3, "{:?}", changed.planned().operation_outcomes);
    let activity = |index: usize| {
        changed
            .planned()
            .operation_outcomes
            .iter()
            .find(|outcome| outcome["id"] == document.job().operations[index].id)
            .unwrap()
            .planning
            .unwrap()
            .source
    };
    assert_eq!(activity(0), OperationPlanningSource::Reused);
    assert_eq!(activity(1), OperationPlanningSource::Planned);
    assert!(paths[0] == plan.toolpaths("top")[0]);
    assert!(paths[1] != plan.toolpaths("top")[1]);
}
