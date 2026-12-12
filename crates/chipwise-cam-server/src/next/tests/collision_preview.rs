use chipwise_cam::engine::spec::targets::FACING;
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

struct Crossing(ToolId);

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
                    feed: Feed::PerMinute(600.),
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

struct CrossingPlanner;

impl NextPlanner for CrossingPlanner {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        FacingPlanner.plan(input, &|op, links| {
            let crossing = Crossing(ToolId("em6".into()));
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
    registry.register(FACING, CrossingPlanner);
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

    let session = server.find(job.rsplit('/').next().unwrap()).unwrap();
    let planned = session.lock().unwrap().require_plan().unwrap();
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
    assert!(
        snapshot["readiness"]["blockers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b["kind"] == "collision" && b["target"]["op"] == id)
    );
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
    assert!(
        snapshot["readiness"]["blockers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b["kind"] == "collision" && b["target"]["op"] == *id)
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
    assert!(issues["issues"].as_array().unwrap().iter().any(|issue| {
        issue["target"]["problem"] == found["id"] && issue["target"]["op"] == *id
    }), "{issues}");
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
