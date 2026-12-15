use chipwise_camcheck::gate::standard_gates;
use chipwise_toolpath::{MoveKind, Span, Toolpath};

use super::*;

#[tokio::test]
async fn manual_cube_facing_leaves_an_editable_top_skin() {
    let recognized = App::open_with_registry(None, Some(NextRegistry::default())).unwrap();
    let app = super::super::super::router_for(recognized);
    let (job, snapshot) = create_job(&app, "cube-mm.step", CUBE).await;
    let setup = &snapshot["setups"][0];
    let facing = setup["ops"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["kind"] == "facing")
        .unwrap();
    let face = &facing["resolvedTargets"]["faces"][0];
    assert!(face.is_string(), "{facing}");
    let mut draft = call(
        &app,
        "GET",
        &format!("{job}/file"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    for op in draft["engine"]["operations"].as_array_mut().unwrap() {
        disable_by_hand(op);
    }

    let server = App::open_with_registry(None, None).unwrap();
    let app = super::super::super::router_for(server.clone());
    let (job, snapshot) = upload(&app, "cube-mm.step", CUBE, Some(&draft)).await;
    let added = call(
        &app,
        "POST",
        &format!("{job}/ops"),
        json!({
            "kind":"facing","toolId":"fm25",
            "setup":setup["id"],
            "targets":{"faces":[face]},
            "params":{"totalDepth":0.5},
            "rev":snapshot["rev"]
        }),
        StatusCode::OK,
    )
    .await;
    let op = &added["op"];
    assert_eq!(op["status"], "generated", "{op}");
    assert_eq!(op["targets"]["faces"], json!([face]));
    assert_eq!(op["params"]["totalDepth"]["source"], "override");
    assert_eq!(op["params"]["totalDepth"]["value"], 0.5);

    let id = op["id"].as_str().unwrap();
    let session = server.find(job.rsplit('/').next().unwrap()).unwrap();
    let planned = session.lock().unwrap().require_plan().unwrap();
    let part = session.lock().unwrap().part.clone().unwrap();
    let stock = planned.job.stock.bounds(part.bbox).unwrap();
    let first_floor = facing_floor(&planned.programs[0].toolpaths[0]);
    assert!((first_floor - (stock.max[2] - 0.5)).abs() < 1e-8);

    let changed = call(
        &app,
        "PATCH",
        &format!("{job}/ops/{id}"),
        json!({"reset":["totalDepth"],"params":{"leaveFloors":0.2},"rev":added["rev"]}),
        StatusCode::OK,
    )
    .await;
    let op = &changed["op"];
    assert_eq!(op["status"], "generated", "{op}");
    assert_eq!(op["params"]["leaveFloors"]["source"], "override");
    assert_eq!(op["params"]["leaveFloors"]["value"], 0.2);
    assert_eq!(op["params"]["totalDepth"]["source"], "calc");

    let planned = session.lock().unwrap().require_plan().unwrap();
    let program = &planned.programs[0];
    assert_eq!(program.toolpaths.len(), 1);
    assert_eq!(program.toolpaths[0].op.0, id);
    let target = part.bbox.max[2] + 0.2;
    assert!((facing_floor(&program.toolpaths[0]) - target).abs() < 1e-8);

    let spacing = 0.25;
    let (case, replay) = super::bottom_roughing::posted_replay(&part, &planned, program, spacing);
    let metrics = replay.measure(&case, spacing).unwrap();
    for gate in standard_gates(&case, &metrics) {
        assert!(gate.pass, "{gate:?}");
    }
    assert_eq!(metrics.gouge_max_mm, 0.0);
    let center = std::array::from_fn(|axis| (part.bbox.min[axis] + part.bbox.max[axis]) / 2.0);
    let skin = replay.sweep.simulation.top_z(center).unwrap();
    assert!(
        (skin - target).abs() <= case.tolerance_mm,
        "{skin} vs {target}"
    );
}

fn facing_floor(path: &Toolpath) -> f64 {
    path.spans
        .iter()
        .filter_map(|span| match span {
            Span::ConstantAxis { moves, .. } => Some(moves),
            _ => None,
        })
        .flatten()
        .filter(|movement| movement.kind == MoveKind::Cut)
        .flat_map(|movement| [movement.curve.start().z, movement.curve.end().z])
        .fold(f64::INFINITY, f64::min)
}
