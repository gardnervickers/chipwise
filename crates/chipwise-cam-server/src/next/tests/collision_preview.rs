use std::collections::BTreeMap;

use chipwise_cam::engine::spec::targets::{EDGE_CHAMFER, FACING};
use chipwise_camcore::{
    link::{PreparedIntent, PreparedLeg, PreparedSource, PreparedStream},
    pattern::{Pass, Pattern, PatternCtx},
    pipeline::{PlanError, Projection},
};
use chipwise_toolpath::{Feed, MoveKind, Span};

use super::*;

// The two fed links retrace the same line through the stock above the cube.
// Both should hit: a contact on a travel leg must not remove any stock.
const XS: [f64; 5] = [-16., -14., 40., -14., -16.];
fn station(x: f64) -> Point3 {
    Point3::new(x, 12.7, 25.6)
}

struct Crossing(ToolId, f64);

impl Pattern for Crossing {
    fn generate(&self, _: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        unreachable!("the planner supplies prepared motion")
    }

    fn prepared_posted_step(&self) -> Option<f64> {
        Some(0.001)
    }

    fn generate_prepared(&self, ctx: &PatternCtx<'_>) -> Result<PreparedStream, PlanError> {
        let legs = XS
            .windows(2)
            .enumerate()
            .map(|(index, x)| {
                let (kind, intent) = if index == 0 || index == 3 {
                    (MoveKind::Cut, PreparedIntent::Remove)
                } else {
                    (MoveKind::Link, PreparedIntent::Travel)
                };
                PreparedLeg {
                    from: station(x[0]),
                    to: station(x[1]),
                    turn: None,
                    kind,
                    intent,
                    feed: Feed::PerMinute(self.1),
                    source: PreparedSource {
                        level: 0,
                        pass: 0,
                        chord: index as u32,
                    },
                }
            })
            .collect();
        Ok(PreparedStream {
            op: ctx.op.clone(),
            tool: self.0.clone(),
            axis: Unit3::Z,
            legs,
        })
    }
}

struct CrossingPlanner(f64);

impl NextPlanner for CrossingPlanner {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        FacingPlanner.plan(input, &|op, links| {
            let crossing = Crossing(ToolId("em6".into()), self.0);
            chain(
                &OpInput {
                    tool: crossing.0.clone(),
                    pattern: &crossing,
                    projection: Projection::CheckOnly,
                    ..op.clone()
                },
                links,
            )
            .map(|planned| planned.with_spindle_rpm(3000.))
        })
    }
}

#[tokio::test]
async fn two_contacts_on_a_prepared_path_keep_all_motion_for_playback_and_block_posting() {
    let mut registry = NextRegistry::default();
    registry.register(FACING, CrossingPlanner(600.));
    let server = App::open_with_registry(None, Some(registry)).unwrap();
    let app = crate::api::router_for(server.clone());
    let (job, snapshot) = create_job(&app, "cube.step", CUBE).await;
    let setup = &snapshot["setups"][0];
    let setup_id = setup["id"].as_str().unwrap();
    let op = setup["ops"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["kind"] == FACING)
        .unwrap();
    let id = op["id"].as_str().unwrap();
    assert_eq!(op["status"], "generated", "{op}");
    let errors = op["errors"]
        .as_array()
        .expect("a collision error on each crossing");
    assert_eq!(errors.len(), 2, "{op}");
    for error in errors {
        assert_eq!(error["code"], "collision");
        assert_eq!(error["at"]["frame"], "setup");
        let _: [f64; 3] = serde_json::from_value(error["at"]["xyz"].clone()).unwrap();
        assert_eq!(error["text"].as_str().unwrap().lines().count(), 1);
    }
    let first = errors[0]["t"].as_f64().unwrap();
    let second = errors[1]["t"].as_f64().unwrap();
    assert!(
        0. < first && first < second && second < op["playbackTime"].as_f64().unwrap(),
        "{op}"
    );
    // Each contact is a finding of its own, at its part-frame witness on
    // its own move of this operation.
    let ids: Vec<&Value> = errors.iter().map(|error| &error["finding"]).collect();
    assert!(ids[0].is_string() && ids[0] != ids[1], "{op}");
    for error in errors {
        let evidence = &error["findingEvidence"];
        assert_eq!(evidence["id"], error["finding"], "{error}");
        assert_eq!(evidence["op"], id, "{error}");
        assert_eq!(evidence["setup"], setup_id, "{error}");
        assert_eq!(evidence["at"]["frame"], "part", "{error}");
        assert_eq!(evidence["severity"], "error", "{error}");
        assert_eq!(evidence["source"]["span"], error["span"], "{error}");
        assert_eq!(evidence["moveFraction"], error["moveFraction"], "{error}");
    }

    let session = server.find(job.rsplit('/').next().unwrap()).unwrap();
    let (planned, part) = {
        let state = session.lock().unwrap();
        (state.require_plan().unwrap(), state.part.clone().unwrap())
    };
    let program = planned
        .programs
        .iter()
        .find(|program| program.setup == setup_id)
        .unwrap();
    // Strict lowering refuses these same motions if they lack the retained
    // collision evidence used by the host to select preview lowering.
    let without_outcomes = planned.with_toolpaths(BTreeMap::from([(
        setup_id.to_owned(),
        program.toolpaths.clone(),
    )]));
    let strict = crate::program::PlaybackProgram::build(
        &part,
        &without_outcomes,
        program,
        None,
        None,
        false,
    )
    .err()
    .expect("strict lowering must refuse the crossing");
    assert!(
        strict
            .to_string()
            .contains("Cutter overlaps incoming stock"),
        "{strict}"
    );
    let retained =
        crate::program::PlaybackProgram::build(&part, &planned, program, None, None, false)
            .unwrap();
    assert_eq!(setup["timing"], "controller");
    assert_eq!(op["timing"], setup["timing"]);
    assert_eq!(setup["playbackTime"], json!(retained.total_s()));
    let path = planned
        .programs
        .iter()
        .flat_map(|setup| &setup.toolpaths)
        .find(|path| path.op.0 == id)
        .unwrap();
    let actual: Vec<_> = path
        .spans
        .iter()
        .filter_map(|span| match span {
            Span::ConstantAxis { moves, .. } => Some(moves),
            _ => None,
        })
        .flatten()
        .map(|m| (m.curve.start(), m.curve.end()))
        .collect();
    let expected: Vec<_> = XS
        .windows(2)
        .map(|x| (station(x[0]), station(x[1])))
        .collect();
    assert_eq!(actual, expected);

    let display = call(
        &app,
        "GET",
        &format!("{job}/toolpaths?setup={setup_id}"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert!(
        !display["ops"]
            .as_array()
            .unwrap()
            .iter()
            .find(|op| op["id"] == id)
            .unwrap()["segments"]
            .as_str()
            .unwrap()
            .is_empty()
    );
    let sim = call(
        &app,
        "GET",
        &format!("{job}/sim?setup={setup_id}&resolution=32"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(sim["source"], "planned");
    assert_eq!(sim["timing"], setup["timing"]);
    let playback = sim["ops"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["id"] == id)
        .unwrap();
    let segments = &sim["segments"];
    let joints = sim["joints"].as_array().unwrap().len();
    // A nearest-point lookup would stop twice on the outward pass. Check the
    // direction of the actual playback segment under each reported time.
    for (stop, direction) in [(first, 1.), (second, -1.)] {
        let time = playback["t0"].as_f64().unwrap() + stop;
        let segment = segments["t1"]
            .as_array()
            .unwrap()
            .iter()
            .position(|end| end.as_f64().unwrap() >= time)
            .unwrap();
        let x = segment * joints;
        let dx = segments["to"][x].as_f64().unwrap() - segments["from"][x].as_f64().unwrap();
        assert_eq!(dx.signum(), direction, "wrong playback segment at {time}");
    }
    // One blocker for the toolpath, naming both of its contacts. A replay
    // problem on the same toolpath is numbered; this one is the planner's.
    let blockers: Vec<_> = snapshot["readiness"]["blockers"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|b| {
            b["kind"] == "collision" && b["target"]["op"] == id && b["target"]["problem"].is_null()
        })
        .collect();
    assert_eq!(blockers.len(), 1, "{}", snapshot["readiness"]);
    assert_eq!(blockers[0]["target"]["findings"], json!(ids));
    wait_for_current_verification(&app, &job).await;
    let posted = call(
        &app,
        "POST",
        &format!("{job}/post"),
        json!({}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(posted["export"]["eligible"], false);
    assert!(posted["files"].as_array().unwrap().is_empty(), "{posted}");
    // The hold that keeps the program back is the same one blocker, with
    // the same two contacts behind it.
    let held: Vec<_> = posted["export"]["heldBy"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| {
            row["kind"] == "collision"
                && row["target"]["op"] == id
                && row["target"]["problem"].is_null()
        })
        .collect();
    assert_eq!(held.len(), 1, "{posted}");
    assert_eq!(held[0]["target"]["findings"], json!(ids), "{posted}");

    // An explicit blend needs per-operation caps. The real preview of the
    // same job therefore uses the feed clock while keeping both crossings.
    let mut saved = authored::program("cube.step", CUBE, false).unwrap();
    saved["engine"]["post_options"]["pathMode"] = json!("blend");
    let (blend_job, blend_snapshot) = upload(&app, "cube.step", CUBE, Some(&saved)).await;
    let blend_setup = &blend_snapshot["setups"][0];
    let blend_op = blend_setup["ops"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["kind"] == FACING)
        .unwrap();
    assert_eq!(blend_op["status"], "generated", "{blend_op}");
    let blend_errors = blend_op["errors"].as_array().unwrap();
    assert_eq!(blend_errors.len(), 2, "{blend_op}");
    assert!(
        blend_errors
            .iter()
            .all(|error| error["code"] == "collision")
    );
    let blend_sim = call(
        &app,
        "GET",
        &format!("{blend_job}/sim?setup={setup_id}&resolution=32"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(blend_setup["timing"], "feed", "{blend_setup}");
    assert_eq!(blend_op["timing"], "feed", "{blend_op}");
    assert_eq!(blend_sim["timing"], "feed", "{blend_sim}");
    assert_eq!(
        blend_setup["playbackTime"],
        json!(retained.lowered().total_time_s)
    );
    for key in ["count", "from", "to"] {
        assert_eq!(blend_sim["segments"][key], segments[key], "changed {key}");
    }
    wait_for_current_verification(&app, &blend_job).await;
    let blend_post = call(
        &app,
        "POST",
        &format!("{blend_job}/post"),
        json!({}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(blend_post["export"]["eligible"], false, "{blend_post}");
    assert!(
        blend_post["files"].as_array().unwrap().is_empty(),
        "{blend_post}"
    );
}

// A straight cut along X a little below the cube's top, from air beyond
// the blank on one side to air on the other: the cutter runs through the
// part. Each custom chain crosses on its own line and level.
struct Gouge;

const TRACE: &str = "trace";
const TRACE_CUT: (f64, f64) = (12.7, 22.);
const CHAMFER_CUT: (f64, f64) = (6., 24.);

impl NextPlanner for Gouge {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        let (y, depth) = if input.operation.kind() == EDGE_CHAMFER {
            CHAMFER_CUT
        } else {
            TRACE_CUT
        };
        let pattern = TraceCurve::new(
            Polyline2::new(vec![Point2::new(-40., y), Point2::new(65., y)]).unwrap(),
            depth,
        );
        chain(
            &OpInput {
                op: OpId(input.operation.id().to_owned()),
                tool: ToolId(input.tool.unwrap()["id"].as_str().unwrap().into()),
                chart: &PlaneChart::new(
                    Rigid::from_rotation_translation(DQuat::IDENTITY, Point3::ZERO).unwrap(),
                ),
                region: None,
                pattern: &pattern,
                policy: &Fixed(Unit3::Z),
                projection: Projection::CheckOnly,
                fit_located_arcs: false,
                collision_response: CollisionResponse::Fail,
                allowance: 0.,
                depth,
                feeds: MoveFeeds {
                    cut: 600.,
                    lead: 600.,
                    plunge: 300.,
                    ramp: 300.,
                    link: 600.,
                    retract: 600.,
                    rapid: None,
                },
                clearance_margin: 4.,
                parameters: Default::default(),
            },
            LinkOptions::default(),
        )
        .map(|planned| planned.with_spindle_rpm(3000.))
    }
}

/// #77 for the chains a strategy brings of its own: a trace's, which
/// authorizes its groove, and a chamfer's, which authorizes its bevel. A
/// cut through the part keeps its whole path with each collision located
/// and timed, plays back, and blocks only posting.
#[tokio::test]
async fn custom_chains_keep_a_colliding_cut_for_playback_and_block_posting() {
    let mut registry = NextRegistry::default();
    registry.register(TRACE, Gouge);
    registry.register(EDGE_CHAMFER, Gouge);
    let server = App::open_with_registry(None, Some(registry)).unwrap();
    let app = crate::api::router_for(server.clone());
    let (job, snapshot) = create_job(&app, "cube.step", CUBE).await;
    let setup_id = snapshot["setups"][0]["id"].clone();
    let session = server.find(job.rsplit('/').next().unwrap()).unwrap();
    // The strategies ignore their picks, which only have to be reachable.
    let top_edge = {
        let part = session.lock().unwrap().part.clone().unwrap();
        let top = part.bbox.max[2];
        let at_top = |edge: &Value| {
            let points: Vec<f64> = serde_json::from_value(edge.clone()).unwrap_or_default();
            !points.is_empty() && points.chunks(3).all(|p| (p[2] - top).abs() < 1e-6)
        };
        let id = part.mesh["edges"]
            .as_array()
            .unwrap()
            .iter()
            .position(at_top)
            .expect("an edge on the cube's top");
        format!("edge-{id}")
    };
    let mut rev = snapshot["rev"].clone();
    let mut ids = Vec::new();
    for (kind, tool) in [(TRACE, "em6"), (EDGE_CHAMFER.as_str(), "cm10")] {
        let added = call(
            &app,
            "POST",
            &format!("{job}/ops"),
            json!({"kind":kind,"setup":setup_id,"toolId":tool,"rev":rev,
                   "targets":{"edges":[top_edge]}}),
            StatusCode::OK,
        )
        .await;
        ids.push(added["op"]["id"].as_str().unwrap().to_owned());
        rev = added["rev"].clone();
    }
    // Posting needs the verification of the plan with both cuts.
    super::coupon_jobs::verified(&app, &job, rev.as_u64().unwrap()).await;
    let snapshot = call(&app, "GET", &job, Value::Null, StatusCode::OK).await;
    assert_eq!(snapshot["planRevision"], rev, "{snapshot}");

    let planned = session.lock().unwrap().require_plan().unwrap();
    let sim = call(
        &app,
        "GET",
        &format!(
            "{job}/sim?setup={}&resolution=32",
            setup_id.as_str().unwrap()
        ),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    for (id, (y, depth)) in ids.iter().zip([TRACE_CUT, CHAMFER_CUT]) {
        let op = super::coupon_jobs::op(&snapshot, id);
        assert_eq!(op["status"], "generated", "{op}");
        let errors = op["errors"].as_array().unwrap_or_else(|| panic!("{op}"));
        assert!(!errors.is_empty(), "{op}");
        let playback = op["playbackTime"].as_f64().unwrap();
        let mut found = std::collections::BTreeSet::new();
        for error in errors {
            assert_eq!(error["code"], "collision", "{error}");
            assert_eq!(error["text"].as_str().unwrap().lines().count(), 1);
            assert_eq!(error["at"]["frame"], "setup");
            let t = error["t"].as_f64().unwrap();
            assert!(0. < t && t < playback, "{error} {op}");
            // Each is a typed finding of its own on this operation's path.
            let evidence: chipwise_finding::FindingEvidence =
                serde_json::from_value(error["findingEvidence"].clone())
                    .unwrap_or_else(|e| panic!("Missing contact evidence ({e}): {error}"));
            let finding = &evidence.finding;
            assert_eq!(finding.id(), evidence.id);
            assert_eq!(finding.op.as_deref(), Some(id.as_str()));
            assert_eq!(finding.at.unwrap().frame, chipwise_finding::Frame::Part);
            assert!(finding.source.is_some() && finding.move_fraction.is_some());
            assert!(finding.code.as_str().starts_with("plan."), "{error}");
            assert!(finding.blocks_post());
            assert!(found.insert(evidence.id), "{error}");
        }
        // The whole cut is kept: it runs from air to air at its level.
        let path = planned
            .programs
            .iter()
            .flat_map(|setup| &setup.toolpaths)
            .find(|path| path.op.0 == *id)
            .unwrap();
        let cut: Vec<_> = path
            .spans
            .iter()
            .filter_map(|span| match span {
                Span::ConstantAxis { moves, .. } => Some(moves),
                _ => None,
            })
            .flatten()
            .filter(|m| m.kind == MoveKind::Cut)
            .map(|m| (m.curve.start(), m.curve.end()))
            .collect();
        assert!(
            cut.iter()
                .flat_map(|(a, b)| [a, b])
                .all(|p| (p.y - y).abs() < 1e-6 && (p.z - depth).abs() < 1e-6),
            "{cut:?}"
        );
        // Nothing is trimmed out where the cutter meets the part.
        let length: f64 = cut.iter().map(|(a, b)| a.distance(*b)).sum();
        assert!((length - 105.).abs() < 1e-6, "{length} {cut:?}");
        assert!(
            sim["ops"]
                .as_array()
                .unwrap()
                .iter()
                .any(|played| played["id"] == *id),
            "{sim}"
        );
        assert!(
            snapshot["readiness"]["blockers"]
                .as_array()
                .unwrap()
                .iter()
                .any(|b| b["kind"] == "collision" && b["target"]["op"] == *id),
            "{}",
            snapshot["readiness"]
        );
    }
    let posted = call(
        &app,
        "POST",
        &format!("{job}/post"),
        json!({}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(posted["export"]["eligible"], false);
    assert!(posted["files"].as_array().unwrap().is_empty(), "{posted}");
    // Each path has its own blocker. Retaining both paths for playback
    // must not add a third, unlocated collision to the setup.
    let collisions: Vec<_> = posted["export"]["heldBy"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["kind"] == "collision")
        .collect();
    assert_eq!(collisions.len(), ids.len(), "{collisions:?}");
    for id in &ids {
        assert!(
            collisions
                .iter()
                .any(|row| { row["setup"]["id"] == setup_id && row["target"]["op"] == *id }),
            "{collisions:?}"
        );
    }
}

// A strategy may return a canonical path without using the prepared audit.
// Its last rapid crosses the blank above the finished cube. Only the final
// chronological stock sweep can report this collision.
struct FinalRapid;

impl NextPlanner for FinalRapid {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        _: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        use chipwise_geom::Curve3;
        use chipwise_toolpath::{Move, Toolpath};
        let moves = [
            (XS[0], XS[1], MoveKind::Cut, Feed::PerMinute(600.)),
            (XS[1], XS[2], MoveKind::Rapid, Feed::Rapid),
        ]
        .map(|(from, to, kind, feed)| Move {
            curve: Curve3::Line {
                from: station(from),
                to: station(to),
            },
            kind,
            feed,
            tag: Default::default(),
        });
        let path = Toolpath {
            op: OpId(input.operation.id().to_owned()),
            tool: ToolId("em6".into()),
            spans: vec![Span::ConstantAxis {
                axis: Unit3::Z,
                moves: moves.into(),
            }],
            tolerance: Default::default(),
        };
        let planned: PlannedOperation =
            serde_json::from_value(json!({"path":path, "allowance":0.})).unwrap();
        Ok(planned.with_spindle_rpm(3000.))
    }
}

#[tokio::test]
async fn final_operation_stock_replay_blocks_posting_its_colliding_rapid() {
    let mut registry = NextRegistry::default();
    registry.register(FACING, FinalRapid);
    let server = App::open_with_registry(None, Some(registry)).unwrap();
    let app = crate::api::router_for(server.clone());
    let (job, snapshot) = create_job(&app, "cube.step", CUBE).await;
    let session = server.find(job.rsplit('/').next().unwrap()).unwrap();
    let planned = session.lock().unwrap().require_plan().unwrap();
    let paths: Vec<_> = planned.programs.iter().flat_map(|s| &s.toolpaths).collect();
    assert_eq!(
        paths.len(),
        1,
        "a lone path has no later consumer to force its stock sweep"
    );
    let id = &paths[0].op.0;
    let row = snapshot["setups"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|s| s["ops"].as_array().unwrap())
        .find(|op| op["id"] == *id)
        .unwrap();
    assert_eq!(row["status"], "generated", "{row}");
    let hit = row["errors"]
        .as_array()
        .unwrap_or_else(|| panic!("missing final stock contacts: {row}"))
        .iter()
        .find(|hit| hit["code"] == "collision" && hit["motionKind"] == "rapid")
        .expect("stock replay identified the rapid");
    assert_eq!(hit["at"]["frame"], "setup");
    assert!(hit["t"].as_f64().unwrap() > 0.);
    // What the stock replay found is typed like any other contact the
    // path keeps, and the toolpath's blocker names it.
    let contact = &hit["findingEvidence"];
    assert_eq!(contact["id"], hit["finding"], "{hit}");
    assert_eq!(contact["code"], "plan.stock_contact", "{hit}");
    assert_eq!(contact["class"], "collision", "{hit}");
    assert_eq!(contact["body"]["kind"], "stock", "{hit}");
    assert_eq!(contact["at"]["frame"], "part", "{hit}");
    assert_eq!(contact["op"], *id, "{hit}");
    assert!(
        snapshot["readiness"]["blockers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b["kind"] == "collision"
                && b["target"]["op"] == *id
                && b["target"]["findings"]
                    .as_array()
                    .is_some_and(|findings| findings.contains(&hit["finding"])))
    );
    wait_for_current_verification(&app, &job).await;
    // The playback now carries what the check found, on its own clock.
    let sim = call(
        &app,
        "GET",
        &format!("{job}/sim"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(sim["verified"], true);
    let played = &sim["ops"][0];
    assert_eq!(played["id"], *id);
    let found = sim["problems"]
        .as_array()
        .unwrap()
        .iter()
        .find(|problem| problem["kind"] == "rapid_into_stock" && problem["t"].is_number())
        .unwrap_or_else(|| panic!("the rapid the check found is on the playback: {sim}"));
    // Show and the replay marker must refer to the same timed problem.
    let issues = call(
        &app,
        "GET",
        &format!("{job}/issues"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert!(found["id"].is_number());
    assert!(
        issues["issues"].as_array().unwrap().iter().any(|issue| {
            issue["target"]["problem"] == found["id"] && issue["target"]["op"] == *id
        }),
        "{issues}"
    );
    let t = found["t"].as_f64().unwrap();
    assert!(
        played["t0"].as_f64().unwrap() < t && t <= played["t1"].as_f64().unwrap(),
        "{found} {played}"
    );
    let report = call(
        &app,
        "GET",
        &format!("{job}/verify"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let problem = report["problems"]
        .as_array()
        .unwrap()
        .iter()
        .find(|problem| problem["kind"] == "rapid_into_stock" && problem["severity"] == "error")
        .unwrap_or_else(|| panic!("missing rapid finding: {report}"));
    let key = problem["finding"].as_str().expect("rapid finding ID");
    call(
        &app,
        "POST",
        &format!("{job}/verify/problems/{key}/accept"),
        json!({"rev":report["rev"]}),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    let post = call(
        &app,
        "POST",
        &format!("{job}/post"),
        json!({}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(post["export"]["eligible"], false);
    assert!(post["files"].as_array().unwrap().is_empty(), "{post}");

    let evidence = &found["findingEvidence"];
    assert_eq!(evidence["code"], "replay.rapid_into_stock");
    assert_eq!(evidence["class"], "collision");
    assert_eq!(evidence["at"]["frame"], "setup");
    assert!(evidence["at"]["xyz"].is_array(), "{evidence}");
    assert!(
        evidence["volumeMm3"]
            .as_f64()
            .is_some_and(|volume| volume > 0.)
    );
    assert_eq!(evidence["op"], *id);
    assert_eq!(evidence["id"], found["finding"]);
    let report = call(
        &app,
        "GET",
        &format!("{job}/verify"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let problem = report["problems"]
        .as_array()
        .unwrap()
        .iter()
        .find(|problem| problem["finding"] == evidence["id"])
        .expect("verification problem with the same finding ID");
    assert_eq!(problem["findingEvidence"], *evidence);
    assert!(
        report["problemGroups"]
            .as_array()
            .unwrap()
            .iter()
            .any(|group| {
                group["locations"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|location| location["findingEvidence"] == *evidence)
            }),
        "{report}"
    );
    let sheet = call(
        &app,
        "GET",
        &format!("{job}/setup-sheet.json"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert!(
        sheet["findings"].as_array().unwrap().contains(evidence),
        "{sheet}"
    );
}

/// Recompute the witness from published motion, independently of playback's
/// nearest-point search. Each travel leg traverses the other in reverse.
#[tokio::test]
async fn a_feed_edit_retimes_both_contacts_without_changing_their_identity() {
    async fn inspect(feed: f64) -> Vec<(String, f64)> {
        let mut registry = NextRegistry::default();
        registry.register(FACING, CrossingPlanner(feed));
        let server = App::open_with_registry(None, Some(registry)).unwrap();
        let app = crate::api::router_for(server.clone());
        let (job, snapshot) = create_job(&app, "cube.step", CUBE).await;
        let setup = &snapshot["setups"][0];
        let row = setup["ops"]
            .as_array()
            .unwrap()
            .iter()
            .find(|op| op["kind"] == FACING)
            .unwrap();
        let session = server.find(job.rsplit('/').next().unwrap()).unwrap();
        let planned = session.lock().unwrap().require_plan().unwrap();
        let path = planned
            .programs
            .iter()
            .flat_map(|s| &s.toolpaths)
            .find(|path| row["id"] == path.op.0)
            .unwrap();
        let errors = row["errors"].as_array().unwrap();
        assert_eq!(errors.len(), 2);
        let mut contacts = Vec::new();
        for (error, direction) in errors.iter().zip([1., -1.]) {
            let evidence: chipwise_finding::FindingEvidence =
                serde_json::from_value(error["findingEvidence"].clone())
                    .unwrap_or_else(|e| panic!("Missing contact evidence ({e}): {error}"));
            let finding = &evidence.finding;
            assert_eq!(finding.id(), evidence.id);
            assert!(finding.blocks_post());
            assert_eq!(finding.setup.as_deref(), setup["id"].as_str());
            assert_eq!(finding.op.as_deref(), Some(path.op.0.as_str()));
            let source = finding.source.unwrap();
            let Span::ConstantAxis { moves, .. } = &path.spans[source.span as usize] else {
                panic!("contact refers to a non-motion span");
            };
            let curve = &moves[source.index as usize].curve;
            let start = curve.start();
            let delta = curve.end() - start;
            assert_eq!(delta.x.signum(), direction);
            let point = start + delta * finding.move_fraction.unwrap().get();
            let at = finding.at.unwrap();
            assert_eq!(at.frame, chipwise_finding::Frame::Part);
            assert!(point.distance(Point3::from_array(at.xyz)) < 1e-9);
            contacts.push((evidence.id, error["t"].as_f64().unwrap()));
        }
        assert_ne!(contacts[0].0, contacts[1].0);
        contacts
    }
    let slow = inspect(150.).await;
    let fast = inspect(600.).await;
    for ((slow_id, later), (fast_id, earlier)) in slow.into_iter().zip(fast) {
        assert_eq!(slow_id, fast_id);
        assert!(later > earlier, "{later} <= {earlier}");
    }
}
