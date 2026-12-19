use std::{collections::BTreeMap, fs, path::PathBuf, time::Instant};

use chipwise_cam::spec::targets;
use chipwise_cam::{
    OperationPlanningSource,
    engine::environment::{assembly_for_machine, part_mesh, setup_mount},
};
use chipwise_camcheck::{
    Case, Operation as OracleOperation, ToolDefinition, benchmark::enforce_plan_budget,
    gate::standard_gates, posted::PostedCase,
};
use chipwise_dexel::stock::StockShape;
use chipwise_geom::{TriMesh, Vec3};
use chipwise_sim::motion::interpret_with_kinematics;
use chipwise_toolpath::{MoveKind, Span};

use super::*;
use crate::{output, presentation::DiagnosticLabels, program::LoweredSetup};

const OPERATIONS: [(&str, &str, f64, f64, Vec3); 2] = [
    (
        "d45dfca9-82d8-4eb2-bae9-b243db89560a",
        "Face top",
        0.,
        0.,
        Vec3::Z,
    ),
    (
        "b7f5b086-518c-4b59-b878-f82a52f6c098",
        "Face back",
        90.,
        40.,
        Vec3::Y,
    ),
];
const SPACING_MM: f64 = 0.5;
const WARM_BUDGET_MS: f64 = 250.;

async fn indexed_bracket_draft(app: &Router, file: &str, part: &Part, machine: &str) -> Value {
    let mut draft = call(app, "GET", file, Value::Null, StatusCode::OK).await;
    draft["settings"]["machine"]["profileId"] = json!(machine);
    draft["setup_settings"] = json!({"top":{"origin":{"x":"center","y":"center","z":"partTop"}}});
    draft["settings"]["stock"] =
        json!({"mode":"offset","sides":0.,"top":0.8,"bottom":0.,"perSide":{"maxY":0.8}});
    draft["settings"]["workholding"] = json!("none");
    draft["settings"]["prefs"]["keepOperationOrder"] = json!(true);
    draft["engine"]["setups"] = json!([{"id":"top","fixture":"none"}]);
    let typed = crate::draft::read_draft(draft.clone()).unwrap();
    let recognized = chipwise_cam::Planner::default()
        .plan_preview_with_registry(part, typed.prepare(part).unwrap(), &NextRegistry::default())
        .unwrap();
    draft["engine"]["operations"] = json!(recognized.job.operations);
    let ops = draft["engine"]["operations"].as_array_mut().unwrap();
    for op in ops.iter_mut() {
        disable_by_hand(op);
    }
    let first_index = ops.len();
    for (order, (id, name, a, floor, _)) in OPERATIONS.into_iter().enumerate() {
        ops.push(json!({
            "id":id,"name":name,"setup":"top","kind":"facing","order":first_index + order,
            "orientation":{"kind":"rotary","a":a},
            "geometry":{"floor_z":floor},
            "overrides":{"tool":"fm25","stepover_mm":12.5,"spindle_rpm":5100.}
        }));
    }
    draft
}

#[tokio::test]
async fn axis_preview_uses_the_planned_mount_and_winding_without_editing() {
    // Recognize the default operations without planning their paths.
    let recognized = App::open_with_registry(None, Some(NextRegistry::default())).unwrap();
    let app = super::super::super::router_for(recognized.clone());
    let (job, _) = create_job(&app, "bracket.step", BRACKET).await;
    let session = recognized.find(job.rsplit('/').next().unwrap()).unwrap();
    let part = session.lock().unwrap().part.clone().unwrap();
    let mut draft = indexed_bracket_draft(&app, &format!("{job}/file"), &part, "xyza-table").await;
    // This third operation follows an actual A90 path. Its winding therefore
    // differs from what a resolver starting at zero would report.
    let ops = draft["engine"]["operations"].as_array_mut().unwrap();
    let third = "243f2170-92a8-406d-851a-9f8eca0bfdf8";
    ops.push(
        json!({"id":third,"setup":"top","kind":"facing","order":ops.len(),
        "geometry":{"floor_z":40.},"enabled":false}),
    );
    let app = super::super::super::router(None).unwrap();
    let (job, opened) = upload(&app, "bracket.step", BRACKET, Some(&draft)).await;
    let file = format!("{job}/file");
    let rev = &opened["rev"];
    let saved = call(&app, "GET", &file, Value::Null, StatusCode::OK).await;
    let face = |direction: Vec3| {
        let f = part.analysis["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| {
                f["kind"] == "plane"
                    && serde_json::from_value::<[f64; 3]>(f["direction"].clone())
                        .is_ok_and(|axis| Vec3::from_array(axis).distance(direction) < 1e-9)
            })
            .unwrap();
        format!("face-{}", f["id"])
    };
    let side = format!("{job}/ops/{}", OPERATIONS[1].0);
    let url = format!("{side}/axis-preview");
    // A face pick request, with extra fields such as a flip or a revision.
    let pick = |id: &str, extra: Value| {
        let mut body = json!({"face":id});
        body.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        body
    };
    let back = face(Vec3::Y);
    let body = pick(&back, json!({"rev":rev}));
    let reachable = call(&app, "POST", &url, body.clone(), StatusCode::OK).await;
    assert_eq!(reachable["rev"], *rev);
    assert_eq!(reachable["inTravel"], true);
    assert_eq!(reachable["codes"], json!([]));
    assert!(reachable["errorDeg"].as_f64().unwrap() < 1e-6);
    assert!((reachable["angles"]["A"].as_f64().unwrap() - 90.).abs() < 1e-6);
    // The pick is kept with the direction, so a replan follows the face.
    let picked = chipwise_cam::tool_axis::parse_pick(&back).unwrap();
    assert_eq!(
        reachable["orientation"]["from"],
        serde_json::to_value(picked).unwrap()
    );
    assert_eq!(reachable["dial"]["table"], true);
    assert_eq!(reachable["dial"]["direction"], json!([1., 0., 0.]));
    assert_eq!(reachable["dial"]["sign"], 1.);
    let pick_point = chipwise_cam::tool_axis::pick_point(&part, picked).unwrap();
    assert_eq!(reachable["pickPoint"], json!(pick_point));
    let typed = call(
        &app,
        "POST",
        &url,
        json!({"orientation":{"kind":"rotary","a":37.5},"rev":rev}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(typed["inTravel"], true);
    assert!((typed["angles"]["A"].as_f64().unwrap() - 37.5).abs() < 1e-6);
    assert_eq!(typed["dial"], reachable["dial"]);
    assert!(typed.get("pickPoint").is_none());
    let flipped = call(
        &app,
        "POST",
        &url,
        pick(&back, json!({"flip":true})),
        StatusCode::OK,
    )
    .await;
    assert_eq!(flipped["inTravel"], true);
    assert!((flipped["angles"]["A"].as_f64().unwrap() + 90.).abs() < 1e-6);
    let axis: [f64; 3] = serde_json::from_value(flipped["axis"].clone()).unwrap();
    assert!(Vec3::from_array(axis).distance(-Vec3::Y) < 1e-9);
    assert_eq!(flipped["pickPoint"], reachable["pickPoint"]);
    let reopened = call(
        &app,
        "POST",
        &url,
        json!({"orientation":flipped["orientation"],"rev":rev}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(reopened["pickPoint"], flipped["pickPoint"]);
    assert_eq!(reopened["axis"], flipped["axis"]);
    let refused = call(
        &app,
        "POST",
        &url,
        pick(&face(Vec3::X), json!({})),
        StatusCode::OK,
    )
    .await;
    assert_eq!(refused["inTravel"], false);
    assert_eq!(refused["codes"], json!(["unreachable"]));
    assert!((refused["errorDeg"].as_f64().unwrap() - 90.).abs() < 1e-6);
    assert!(refused["angles"]["A"].is_number());
    assert!(refused["nearestAxis"][0].as_f64().unwrap().abs() < 1e-6);
    // A line pick points the way nearest setup Z, whichever way the edge runs.
    let vertical = part.mesh["edges"]
        .as_array()
        .unwrap()
        .iter()
        .position(|edge| {
            let p: Vec<f64> = edge
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_f64().unwrap())
                .collect();
            let n = p.len();
            n >= 6
                && p[..n - 3]
                    .chunks_exact(3)
                    .zip(p[3..].chunks_exact(3))
                    .all(|(a, b)| (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9)
                && (p[2] - p[n - 1]).abs() > 1.
        })
        .unwrap();
    for (flip, z) in [(false, 1.), (true, -1.)] {
        let picked = call(
            &app,
            "POST",
            &url,
            json!({"edge":format!("edge-{vertical}"),"flip":flip}),
            StatusCode::OK,
        )
        .await;
        let axis: [f64; 3] = serde_json::from_value(picked["axis"].clone()).unwrap();
        assert!(
            Vec3::from_array(axis).distance(Vec3::Z * z) < 1e-6,
            "{picked}"
        );
    }
    let round = part.analysis["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["kind"] == "cylinder")
        .unwrap();
    let picked = call(
        &app,
        "POST",
        &url,
        pick(&format!("face-{}", round["id"]), json!({})),
        StatusCode::OK,
    )
    .await;
    let line: [f64; 3] = serde_json::from_value(round["direction"].clone()).unwrap();
    let axis: [f64; 3] = serde_json::from_value(picked["axis"].clone()).unwrap();
    let along = Vec3::from_array(axis).dot(Vec3::from_array(line));
    assert!(
        (along.abs() - 1.).abs() < 1e-6 && axis[2] >= -1e-9,
        "{picked}"
    );
    let wrapped = call(
        &app,
        "POST",
        &format!("{job}/ops/{third}/axis-preview"),
        json!({"orientation":{"kind":"rotary","a":-179.}}),
        StatusCode::OK,
    )
    .await;
    assert!(
        (wrapped["angles"]["A"].as_f64().unwrap() - 181.).abs() < 1e-6,
        "{wrapped}"
    );
    call(
        &app,
        "POST",
        &url,
        pick(&back, json!({"rev":0})),
        StatusCode::CONFLICT,
    )
    .await;
    assert_eq!(
        saved,
        call(&app, "GET", &file, Value::Null, StatusCode::OK).await
    );
    assert_eq!(
        call(&app, "GET", &job, Value::Null, StatusCode::OK).await["rev"],
        *rev
    );
    let applied = call(
        &app,
        "PATCH",
        &side,
        json!({"orientation":reachable["orientation"],"rev":rev}),
        StatusCode::OK,
    )
    .await;
    let planned = applied["job"]["setups"][0]["ops"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["id"] == OPERATIONS[1].0)
        .unwrap();
    assert_eq!(planned["status"], "generated");
    assert_eq!(reachable["angles"], planned["readouts"]["rotaryIndex"]);
}

#[tokio::test]
#[ignore = "STEP sample and whole-stock posted replay"]
async fn indexed_bracket_workbench_job() {
    let server = App::open_with_registry(None, None).unwrap();
    let app = super::super::super::router_for(server.clone());
    let (job, _) = create_job(&app, "bracket.step", BRACKET).await;
    let session = server.find(job.rsplit('/').next().unwrap()).unwrap();
    let part = session.lock().unwrap().part.clone().unwrap();
    let file = format!("{job}/file");
    let machine = std::env::var("CHIPWISE_SAMPLE_MACHINE").unwrap_or_else(|_| "xyza-table".into());
    let mut draft = indexed_bracket_draft(&app, &file, &part, &machine).await;
    let first_index = draft["engine"]["operations"].as_array().unwrap().len() - OPERATIONS.len();

    // Change only spindle speed to exercise actual generation with warm
    // target recognition. Keep the resulting path and stock in the same job.
    let mut plan_trials = [[0.; 2]; 4];
    let mut job_trials = [0.; 4];
    for (trial, rpm) in [5100., 5110., 5120., 5130.].into_iter().enumerate() {
        for op in &mut draft["engine"]["operations"].as_array_mut().unwrap()[first_index..] {
            op["overrides"]["spindle_rpm"] = json!(rpm);
        }
        let start = Instant::now();
        let edit = call(&app, "PUT", &file, draft.clone(), StatusCode::OK).await;
        job_trials[trial] = elapsed_ms(start);
        let planned = session.lock().unwrap().require_plan().unwrap();
        assert_eq!(edit["job"]["planRevision"], edit["rev"], "{edit}");
        assert_eq!(planned.programs.len(), 1);
        let paths = &planned.programs[0].toolpaths;
        assert_eq!(paths.len(), 2, "{:?}", planned.operation_outcomes);
        for (i, (id, _, a, _, axis)) in OPERATIONS.into_iter().enumerate() {
            assert_eq!(paths[i].op.0, id);
            let op = edit["job"]["setups"][0]["ops"]
                .as_array()
                .unwrap()
                .iter()
                .find(|op| op["id"] == id)
                .unwrap();
            assert_eq!(op["status"], "generated", "{op}");
            assert!(
                op["readouts"]["rotaryIndex"]["A"]
                    .as_f64()
                    .is_some_and(|actual| (actual - a).abs() < 1e-8),
                "{op}"
            );
            assert!(paths[i].cutting_length() > 0.);
            assert!(
                paths[i]
                    .spans
                    .iter()
                    .filter_map(|span| match span {
                        Span::ConstantAxis { axis, moves }
                            if moves.iter().any(|movement| movement.kind == MoveKind::Cut) =>
                        {
                            Some(axis.get())
                        }
                        _ => None,
                    })
                    .all(|actual| actual.distance(axis) < 1e-9)
            );
            let activity = planned
                .operation_outcomes
                .iter()
                .find(|outcome| outcome["id"] == id)
                .unwrap()
                .planning
                .unwrap();
            assert_eq!(activity.source, OperationPlanningSource::Planned);
            plan_trials[trial][i] = activity.time_ms;
        }
        assert!(paths[1].spans.iter().any(|span| matches!(
            span,
            Span::Reposition { from, to, .. } if from.axis.angle_to(&to.axis) > 1.
        )));
    }
    let warm_medians = std::array::from_fn::<_, 2, _>(|i| {
        let mut times = [plan_trials[1][i], plan_trials[2][i], plan_trials[3][i]];
        times.sort_by(f64::total_cmp);
        times[1]
    });
    eprintln!(
        "Indexed bracket strategy trials {plan_trials:?} ms, restore-to-plan {job_trials:?} ms"
    );

    let simulation = call(
        &app,
        "GET",
        &format!("{job}/sim?setup=top&resolution=32"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(simulation["source"], "planned", "{simulation}");
    assert_eq!(simulation["joints"], json!(["x", "y", "z", "a"]));
    assert_eq!(simulation["ops"].as_array().unwrap().len(), 2);
    call(
        &app,
        "POST",
        &format!("{job}/verify"),
        json!({}),
        StatusCode::ACCEPTED,
    )
    .await;
    let verification = timeout(Duration::from_secs(30), async {
        loop {
            let value = call(
                &app,
                "GET",
                &format!("{job}/verify"),
                Value::Null,
                StatusCode::OK,
            )
            .await;
            if value["current"] == true {
                break value;
            }
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert!(
        verification["problems"]
            .as_array()
            .unwrap()
            .iter()
            .all(|issue| issue["severity"] != "error"),
        "{verification}"
    );

    let posted = call(
        &app,
        "POST",
        &format!("{job}/post"),
        json!({"programNumber":3030,"split":"single"}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(posted["checks"][0]["status"], "pass", "{posted}");
    assert_eq!(posted["export"]["eligible"], true, "{posted}");
    assert_eq!(posted["files"].as_array().unwrap().len(), 1);
    assert_eq!(posted["sections"].as_array().unwrap().len(), 2);
    let text = request(
        &app,
        "GET",
        posted["files"][0]["url"].as_str().unwrap(),
        "",
        Body::empty(),
        StatusCode::OK,
    )
    .await;
    let sheet = call(
        &app,
        "GET",
        &format!("{job}/setup-sheet.json"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    for (id, name, a, _, _) in OPERATIONS {
        let row = sheet["setups"][0]["ops"]
            .as_array()
            .unwrap()
            .iter()
            .find(|op| op["name"] == name)
            .unwrap_or_else(|| panic!("Missing {id} from the setup sheet: {sheet}"));
        assert!(
            row["rotary_index"]["A"]
                .as_f64()
                .is_some_and(|actual| (actual - a).abs() < 1e-8),
            "{row}"
        );
    }
    let planned = session.lock().unwrap().require_plan().unwrap();
    let replay = verify_posted(&part, &planned, &text);
    let report = json!({
        "case":"indexed/bracket","machine":machine,"index_degrees":[0,90],
        "cold_plan_ms":plan_trials[0],"warm_plan_ms":warm_medians,
        "warm_plan_trials_ms":&plan_trials[1..],"warm_per_operation_budget_ms":WARM_BUDGET_MS,
        "restore_to_plan_ms":job_trials,"posted_bytes":text.len(),"posted_replay":replay,
    });
    eprintln!("{report}");
    if let Some(output) = std::env::var_os("CHIPWISE_WP30_JOBS") {
        let output = PathBuf::from(output);
        let saved = call(&app, "GET", &file, Value::Null, StatusCode::OK).await;
        let envelope = json!({
            "format":"chipwise-workbench","version":1,
            "file":{"name":"bracket.step","sha256":part.sha256},
            "sample":"bracket","job":saved
        });
        fs::create_dir_all(&output).unwrap();
        fs::write(
            output.join("bracket-indexed.chipwise.json"),
            serde_json::to_vec_pretty(&envelope).unwrap(),
        )
        .unwrap();
        fs::write(output.join("bracket-indexed.ngc"), &text).unwrap();
        fs::write(
            output.join("bracket-indexed-setup-sheet.json"),
            serde_json::to_vec_pretty(&sheet).unwrap(),
        )
        .unwrap();
        fs::write(
            output.join("bracket-indexed-metrics.json"),
            serde_json::to_vec_pretty(&report).unwrap(),
        )
        .unwrap();
    }
    if warm_medians.into_iter().any(|ms| ms > WARM_BUDGET_MS) {
        eprintln!("Indexed bracket warm planning exceeded {WARM_BUDGET_MS} ms per operation");
        assert!(!enforce_plan_budget(), "{report}");
    }
}

fn elapsed_ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.
}

fn verify_posted(part: &chipwise_cam::Part, planned: &Planned, text: &[u8]) -> Value {
    let program = &planned.programs[0];
    let lowered = LoweredSetup::build(part, planned, program, None).unwrap();
    let dialect = output::lookup("linuxcnc").unwrap();
    let checked = output::post_setup(
        part,
        planned,
        program,
        dialect.as_ref(),
        &Default::default(),
        3030,
        &DiagnosticLabels::new(None, Some(planned)),
    )
    .unwrap();
    assert_eq!(checked.text.as_bytes(), text);
    let machine = lowered
        .lowering
        .machine
        .kinematics(&chipwise_kinematics::Setup::default())
        .unwrap();
    let decoded = interpret_with_kinematics(
        &checked.text,
        &checked.machine_config,
        machine.as_ref(),
        &checked.gauge_lengths,
    );
    assert!(
        decoded.program_ended
            && decoded
                .diagnostics
                .iter()
                .all(|finding| finding.severity != Severity::Error),
        "{:?}",
        decoded.diagnostics
    );
    for (_, _, angle, _, _) in OPERATIONS {
        assert!(
            decoded
                .segments
                .iter()
                .any(|s| { !s.is_rapid() && s.start_a == angle && s.end_a == angle }),
            "Missing A{angle} cut"
        );
    }
    let stock = planned.job.stock.bounds(part.bbox).unwrap();
    let mut case = Case::from_mesh(
        "indexed/bracket",
        "Indexed bracket",
        part_mesh(part).unwrap(),
        StockShape::Box {
            min: stock.min,
            max: stock.max,
        },
    );
    case.tolerance_mm = planned.job.finish_tolerance_mm;
    let faces = ["top", "back"];
    let support = Vec3::from_array(part.bbox.max);
    for (name, (_, _, _, _, axis)) in faces.into_iter().zip(OPERATIONS) {
        let ids = faces_at(&case.part, axis, support.dot(axis));
        assert!(!ids.is_empty(), "Missing bracket {name} faces");
        case.face_sets.insert(name.into(), ids);
    }
    for (path, face) in program.toolpaths.iter().zip(faces) {
        case.operations.push(OracleOperation {
            path: path.clone(),
            allowance_mm: 0.,
            target_faces: vec![face.into()],
        });
    }
    let mut levers = BTreeMap::new();
    for (id, definition) in &lowered.definitions {
        levers.insert(
            id.clone(),
            assembly_for_machine(&lowered.library, definition, &lowered.lowering.machine)
                .unwrap()
                .reach(),
        );
        case.tools.push(ToolDefinition {
            definition: definition.clone(),
            holder: lowered.library.holder_for(definition).cloned(),
            tool_number: lowered.assignments[id].number,
        });
    }
    let setup = setup_mount(&planned.plan["setups"][0]).unwrap();
    let evidence = PostedCase::from_program(
        lowered.lowering.machine,
        setup,
        lowered.lowering.lowered,
        checked,
        levers,
    )
    .unwrap();
    let replay = evidence.replay(&case, SPACING_MM).unwrap();
    let metrics = replay.measure(&case, SPACING_MM).unwrap();
    let gates = standard_gates(&case, &metrics);
    assert!(
        replay
            .fidelity_gates
            .iter()
            .chain(&gates)
            .all(|gate| gate.pass),
        "{:?} {gates:?}",
        replay.fidelity_gates
    );
    assert!(metrics.gouge_max_mm <= case.tolerance_mm);
    let removed = metrics.removed_volume_mm3;
    assert!(removed > 0.);
    let center = Vec3::from_array(part.bbox.min).midpoint(support);
    let stock_probes = [
        [center.x, center.y, support.z + 0.5],
        [center.x, support.y + 0.5, center.z],
    ];
    for point in stock_probes {
        let sim = &replay.sweep.simulation;
        assert!(
            sim.contains(point, 0.),
            "Missing initial material at {point:?}"
        );
        assert!(
            !sim.contains(point, replay.sweep.motion.cycle_time_s),
            "Indexed face left material at {point:?}"
        );
    }
    json!({"spacing_mm":SPACING_MM,"removed_mm3":removed,"gates":gates})
}

fn faces_at(
    mesh: &TriMesh,
    axis: Vec3,
    depth: f64,
) -> std::collections::BTreeSet<chipwise_geom::FaceId> {
    mesh.faces()
        .iter()
        .map(|face| face.id)
        .filter(|face| {
            mesh.face_triangle_ranges(*face)
                .iter()
                .cloned()
                .flatten()
                .all(|index| {
                    mesh.triangle(index)
                        .unwrap()
                        .into_iter()
                        .all(|point| (point.dot(axis) - depth).abs() < 1e-6)
                })
        })
        .collect()
}

/// Floors picked for an oriented roughing and floor finish are recognized
/// in the index frame: the bracket's back face, turned up at A90, resolves
/// for both and the floor finish cuts it there.
#[tokio::test]
async fn turned_floor_picks_resolve_at_their_index() {
    let recognized = App::open_with_registry(None, Some(NextRegistry::default())).unwrap();
    let app = super::super::super::router_for(recognized.clone());
    let (job, _) = create_job(&app, "bracket.step", BRACKET).await;
    let session = recognized.find(job.rsplit('/').next().unwrap()).unwrap();
    let part = session.lock().unwrap().part.clone().unwrap();
    let mut draft = indexed_bracket_draft(&app, &format!("{job}/file"), &part, "pm728vt").await;
    draft["engine"]["operations"]
        .as_array_mut()
        .unwrap()
        .retain(|op| OPERATIONS.iter().all(|(id, ..)| op["id"] != *id));
    // A skin within what a floor finish may take on its own.
    draft["settings"]["stock"] =
        json!({"mode":"offset","sides":0.,"top":0.,"bottom":0.,"perSide":{"maxY":0.2}});
    let server = App::open_with_registry(None, None).unwrap();
    let app = super::super::super::router_for(server.clone());
    let (job, _) = upload(&app, "bracket.step", BRACKET, Some(&draft)).await;
    let back = part.analysis["faces"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| {
            f["kind"] == "plane"
                && serde_json::from_value::<[f64; 3]>(f["direction"].clone())
                    .is_ok_and(|axis| Vec3::from_array(axis).distance(Vec3::Y) < 1e-9)
        })
        .max_by(|a, b| {
            let y = |f: &Value| f["centroid"][1].as_f64().unwrap_or(f64::NEG_INFINITY);
            y(a).total_cmp(&y(b))
        })
        .and_then(|f| f["id"].as_u64())
        .unwrap();
    let mut ids = Vec::new();
    for kind in [targets::ROUGHING, targets::FLAT_FINISH] {
        let added = call(
            &app,
            "POST",
            &format!("{job}/ops"),
            json!({"kind":kind,"setup":"top","toolId":"em6"}),
            StatusCode::OK,
        )
        .await;
        let op = added["op"]["id"].as_str().unwrap().to_owned();
        // Turned to face the tool, the back face is an upward floor.
        let mut edit = json!({"orientation":{"kind":"tool_axis","axis":[0.,1.,0.]},
            "targets":{"faces":[format!("face-{back}")]}});
        if kind == targets::FLAT_FINISH {
            let edges: std::collections::BTreeSet<_> = part
                .face_chains(back as usize)
                .unwrap()
                .into_iter()
                .flat_map(|wire| wire.edges)
                .collect();
            edit["params"]["containment"] = json!({"edges":edges});
        }
        call(
            &app,
            "PATCH",
            &format!("{job}/ops/{op}"),
            edit,
            StatusCode::OK,
        )
        .await;
        ids.push(op);
    }
    let planned = wait_for_plan(&app, &job).await;
    let ops = planned["setups"][0]["ops"].as_array().unwrap();
    let session = server.find(job.rsplit('/').next().unwrap()).unwrap();
    let paths = session.lock().unwrap().require_plan().unwrap().programs[0]
        .toolpaths
        .clone();
    // The pocket resolves its floor at the index; the skin is within its
    // floor allowance, so the finish does the cutting.
    let pocket = ops.iter().find(|op| op["id"] == ids[0].as_str()).unwrap();
    assert_ne!(pocket["status"], "refused", "{pocket}");
    for id in &ids[1..] {
        let op = ops.iter().find(|op| op["id"] == id.as_str()).unwrap();
        assert_eq!(op["status"], "generated", "{op}");
        assert!(
            (op["readouts"]["rotaryIndex"]["A"].as_f64().unwrap().abs() - 90.).abs() < 1e-6,
            "{op}"
        );
        let bounds = &op["readouts"]["selectionFrame"]["partBounds"];
        let width = bounds["max"][1].as_f64().unwrap() - bounds["min"][1].as_f64().unwrap();
        assert!(
            (width - (part.bbox.max[2] - part.bbox.min[2])).abs() < 1e-6,
            "{bounds}"
        );
        let path = paths.iter().find(|path| path.op.0 == id.as_str()).unwrap();
        let lowest = path
            .spans
            .iter()
            .flat_map(|span| match span {
                Span::ConstantAxis { moves, .. } => moves
                    .iter()
                    .filter(|m| m.kind == MoveKind::Cut)
                    .map(|m| m.curve.end().to_array()[1])
                    .collect::<Vec<_>>(),
                _ => Vec::new(),
            })
            .fold(f64::INFINITY, f64::min);
        // It cuts down to the back face and no further.
        assert!(
            lowest >= part.bbox.max[1] - 1e-3 && lowest <= part.bbox.max[1] + 0.8,
            "{id}: lowest cut at Y{lowest}, face at Y{}",
            part.bbox.max[1]
        );
    }
}

fn round_stock_job(step: &[u8], diameter: f64) -> (chipwise_cam::Part, chipwise_cam::Job) {
    let part = chipwise_cam::analyse_step(step).unwrap();
    let mut draft = crate::draft::Draft::new("bar.step", &part.sha256);
    draft.settings["stock"] = json!({"mode":"cylinder","axis":"x","diameter":diameter,"ends":0.});
    draft.settings["machine"]["profileId"] = json!("pm728vt");
    draft.settings["workholding"] = json!("none");
    let top = draft.add_setup("top", None).unwrap();
    draft
        .setup_settings
        .insert(top, json!({"origin":{"custom":[0., 0., 0.]}}));
    let mut job = draft.prepare(&part).unwrap();
    job.setups[0].fixture_program = false;
    (part, job)
}

fn indexed_operation(kind: chipwise_cam::spec::OpKind, a: f64) -> chipwise_cam::Operation {
    chipwise_cam::Operation {
        id: "0f3b1c52-8f43-4a77-9d0a-2d1f0b7a5e01".into(),
        setup: "top".into(),
        orientation: Some(chipwise_cam::Orientation::Rotary {
            a: Some(a),
            b: None,
            c: None,
        }),
        ..chipwise_cam::Operation::new(kind)
    }
}

#[test]
fn round_stock_picks_identify_a_usable_alternative_at_either_index() {
    use chipwise_cam::spec::OpKind;
    let (part, job) = round_stock_job(
        include_bytes!("../../../../../cam/fixtures/coupons/split-bore.step"),
        23.,
    );
    let preview = chipwise_cam::Planner::default()
        .plan_preview(&part, job.clone())
        .unwrap();
    let face = |axis: usize| {
        part.analysis["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|face| {
                face["kind"] == "plane"
                    && face["direction"][axis].as_f64() == Some(1.0)
                    && face["centroid"][axis]
                        .as_f64()
                        .is_some_and(|z| (z - 9.).abs() < 0.001)
            })
            .unwrap()["id"]
            .as_u64()
            .unwrap()
    };
    for (a, top, wall) in [(0., face(2), face(1)), (90., face(1), face(2))] {
        for (kind, target) in [(OpKind::Facing, top), (OpKind::OutsideProfile, wall)] {
            let mut job = job.clone();
            let mut op = indexed_operation(kind, a);
            op.targets = Some(chipwise_cam::OperationTargets {
                faces: vec![target],
                ..Default::default()
            });
            let id = op.id.clone();
            job.operations.push(op);
            let reason = preview.validate_target_edit(job, &id, &part).unwrap_err();
            let change = if kind == OpKind::Facing {
                "Use Flat finish"
            } else {
                "Pick its rim with 2D Contour"
            };
            assert!(reason.contains(change), "A{a} {kind:?}: {reason}");
            let lower = reason.to_lowercase();
            for native in [format!("face-{target}"), format!("face {target}")] {
                assert!(!lower.contains(&native), "A{a} {kind:?}: {reason}");
            }
        }
    }
}

#[test]
fn indexed_roughing_stops_at_the_side_bottom() {
    let (part, mut job) = round_stock_job(
        include_bytes!("../../../../../cam/fixtures/coupons/bar-flat-short.step"),
        14.,
    );
    let mut side = indexed_operation(targets::ROUGHING, 90.);
    side.targets = Some(Default::default());
    side.overrides.insert("tool".into(), json!("em6"));
    side.overrides
        .insert("bottom_allowance_mm".into(), json!(0.2));
    side.overrides.insert(
        "heights".into(),
        json!({"bottom":{"from":"stockTop","offset":-8.5}}),
    );
    job.operations.push(side);
    let planned = chipwise_cam::Planner::default()
        .plan_with_final_stock_with_registry(&part, job, crate::sessions::application_registry())
        .unwrap();
    let op = &planned.job.operations[0];
    assert_eq!(
        op.status.as_deref(),
        Some("planned"),
        "{:?} {}",
        op.reason,
        planned.readiness
    );
    let heights = &op.readouts["heights"];
    // Stock top at +7, bottom set 8.5 down. The deepest cut leaves 0.2 mm.
    assert_eq!(heights["bottom"]["z"], -1.5, "{heights}");
    assert_eq!(heights["used"]["bottom"]["z"], -1.3, "{heights}");
    assert_eq!(op.readouts["rotaryIndex"]["A"], 90.);
    assert_eq!(
        planned.readiness["blockers"],
        json!([]),
        "{}",
        planned.readiness
    );
}

#[test]
fn inclined_heights_reference_the_cylinder_surface() {
    let (part, job) = round_stock_job(
        include_bytes!("../../../../../cam/fixtures/coupons/bar-flat-short.step"),
        52.,
    );
    for angle in [-58., 32.] {
        let mut job = job.clone();
        job.setups[0].origin.custom = Some(std::array::from_fn(|i| {
            part.bbox.min[i].midpoint(part.bbox.max[i])
        }));
        let mut side = indexed_operation(targets::ROUGHING, angle);
        side.targets = Some(Default::default());
        side.overrides.insert("tool".into(), json!("em6"));
        side.overrides.insert(
            "heights".into(),
            json!({
                "clearance": {"from":"stockTop", "offset":20.},
                "retract": {"from":"stockTop", "offset":4.},
                "bottom": {"from":"stockTop", "offset":-3.},
            }),
        );
        job.operations.push(side);
        let planned = chipwise_cam::Planner::default()
            .plan_with_final_stock_with_registry(
                &part,
                job,
                crate::sessions::application_registry(),
            )
            .unwrap();
        let op = &planned.job.operations[0];
        assert_eq!(op.status.as_deref(), Some("planned"), "{:?}", op.reason);
        let heights = &op.readouts["heights"];
        assert_eq!(heights["levels"]["stockTop"], 26., "{heights}");
        assert_eq!(heights["levels"]["stockBottom"], -26., "{heights}");
        assert_eq!(heights["clearance"]["z"], 46., "{heights}");
        assert_eq!(heights["retract"]["z"], 30., "{heights}");
    }
}
