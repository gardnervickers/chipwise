use chipwise_cam::{Part, Planned};
use chipwise_sim::stock::{PlaneGrid, Simulation};
use chipwise_toolpath::{MoveKind, Span};

use super::{BRACKET, bottom_roughing::posted_replay, call, create_job, upload};
use crate::{api::router_for, sessions::App};
use axum::{Router, http::StatusCode};
use chipwise_cam::engine::NextRegistry;
use serde_json::{Value, json};
use std::sync::Arc;

const MANIFOLD: &[u8] = include_bytes!("../../../../../cam/samples/manifold.step");

struct Pocket {
    filename: &'static str,
    step: &'static [u8],
    setup: &'static str,
    feature: &'static str,
    floor_face: &'static str,
    tool: &'static str,
    bounds: [[f64; 2]; 2],
    floor: f64,
    direction: f64,
}

const OPEN: Pocket = Pocket {
    filename: "bracket.step",
    step: BRACKET,
    setup: "top",
    feature: "pockets:4.8",
    floor_face: "face-6",
    tool: "em8",
    bounds: [[-62., -29.], [-6., 6.]],
    floor: 15.,
    direction: 1.,
};

const BOTTOM: Pocket = Pocket {
    filename: "manifold.step",
    step: MANIFOLD,
    setup: "bottom",
    feature: "pockets:33.36.37.40",
    floor_face: "face-51",
    tool: "em12",
    bounds: [[-25., 25.], [-15., 15.]],
    floor: 8.,
    direction: -1.,
};

const CLOSED: Pocket = Pocket {
    filename: "manifold.step",
    step: MANIFOLD,
    setup: "top",
    feature: "pockets:22.25.26.29",
    floor_face: "face-47",
    tool: "em8",
    bounds: [[25.5, 39.5], [-15., 15.]],
    floor: 25.,
    direction: 1.,
};

#[derive(Clone, Copy, Debug)]
enum Prior {
    None,
    Facing,
    WholePart,
}

#[tokio::test]
async fn bracket_open_pocket_post_ops() {
    check_pocket(&OPEN, false).await;
}

#[tokio::test]
async fn manifold_bottom_pocket_post_ops() {
    check_pocket(&BOTTOM, false).await;
}

#[tokio::test]
async fn manifold_closed_pocket_post_ops() {
    check_pocket(&CLOSED, false).await;
}

#[tokio::test]
#[ignore = "decoded posted stock sweep of all picked pockets"]
async fn picked_roughing_posted_replay() {
    for pocket in [OPEN, BOTTOM, CLOSED] {
        check_pocket(&pocket, true).await;
    }
}

#[tokio::test]
async fn bracket_refuses_12_mm_tool_in_12_mm_open_pocket() {
    let draft = draft_without_cutting(&OPEN).await;
    let state = App::open_with_registry(None, None).unwrap();
    let app = router_for(state.clone());
    let (job, plan) = upload(&app, OPEN.filename, OPEN.step, Some(&draft)).await;
    let (mut revision, facing) = prepare_stock(&app, &job, &plan, &OPEN, Prior::Facing).await;
    for kind in ["adaptive", "pocket"] {
        let result = call(
            &app,
            "POST",
            &format!("{job}/ops"),
            json!({
                "rev":revision, "kind":kind, "setup":OPEN.setup,
                "targets":{"features":[OPEN.feature]}, "toolId":"em12", "after":facing,
            }),
            StatusCode::OK,
        )
        .await;
        let op = &result["op"];
        assert_eq!(op["status"], "refused", "{op}");
        assert!(
            op["reason"]
                .as_str()
                .unwrap()
                .contains("The selected tool cannot reach the picked roughing floor"),
            "{op}",
        );
        let (_, planned) = committed(&state, &job);
        assert!(
            planned
                .programs
                .iter()
                .flat_map(|setup| &setup.toolpaths)
                .all(|path| op["id"] != path.op.0)
        );
        let deleted = call(
            &app,
            "DELETE",
            &format!("{job}/ops/{}", op["id"].as_str().unwrap()),
            json!({}),
            StatusCode::OK,
        )
        .await;
        revision = deleted["rev"].as_u64().unwrap();
    }
}

async fn draft_without_cutting(pocket: &Pocket) -> Value {
    let recognized =
        router_for(App::open_with_registry(None, Some(NextRegistry::default())).unwrap());
    let (job, _) = create_job(&recognized, pocket.filename, pocket.step).await;
    let mut draft = call(
        &recognized,
        "GET",
        &format!("{job}/file"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    draft["settings"]["prefs"]["keepOperationOrder"] = json!(true);
    for op in draft["engine"]["operations"].as_array_mut().unwrap() {
        op["enabled"] = json!(false);
    }

    draft
}

async fn check_pocket(pocket: &Pocket, replay: bool) {
    let draft = draft_without_cutting(pocket).await;
    let state = App::open_with_registry(None, None).unwrap();
    let app = router_for(state.clone());
    for (prior, kind) in [
        (Prior::None, "adaptive"),
        (Prior::None, "pocket"),
        (Prior::Facing, "adaptive"),
        (Prior::Facing, "pocket"),
        (Prior::WholePart, "adaptive"),
        (Prior::WholePart, "pocket"),
    ] {
        let (job, plan) = upload(&app, pocket.filename, pocket.step, Some(&draft)).await;
        let features = call(
            &app,
            "GET",
            &format!("{job}/features?setup={}", pocket.setup),
            Value::Null,
            StatusCode::OK,
        )
        .await;
        let features = features.as_array().unwrap();
        assert!(
            features
                .iter()
                .any(|feature| feature["id"] == pocket.feature)
        );
        let floor_z = features
            .iter()
            .find(|face| face["id"] == pocket.floor_face)
            .unwrap()["z"]
            .as_f64()
            .unwrap();
        // Exercise both kinds of picks with each clearing strategy.
        let pick_feature = if matches!(prior, Prior::WholePart) {
            kind == "pocket"
        } else {
            kind == "adaptive"
        };
        let targets = if pick_feature {
            json!({"features":[pocket.feature]})
        } else {
            json!({"faces":[pocket.floor_face]})
        };
        let (revision, prior_id) = prepare_stock(&app, &job, &plan, pocket, prior).await;
        let mut request = json!({
            "rev":revision, "kind":kind, "setup":pocket.setup, "targets":targets, "after":prior_id,
        });
        // Exercise the automatic fitting tool when a user selects the
        // open pocket after facing and leaves the tool choice unchanged.
        let automatic = pocket.filename == OPEN.filename
            && matches!(prior, Prior::Facing)
            && kind == "adaptive";
        if !automatic {
            request["toolId"] = json!(pocket.tool);
        }
        let result = call(&app, "POST", &format!("{job}/ops"), request, StatusCode::OK).await;
        let op = &result["op"];
        assert_eq!(
            op["status"], "generated",
            "{} {prior:?} {kind}: {op}",
            pocket.filename
        );
        assert!((op["params"]["floorZ"]["value"].as_f64().unwrap() - floor_z).abs() < 0.01);
        let (part, planned) = committed(&state, &job);
        let program = planned
            .programs
            .iter()
            .find(|p| p.setup == pocket.setup)
            .unwrap();
        let index = program
            .toolpaths
            .iter()
            .position(|path| op["id"] == path.op.0)
            .unwrap();
        assert_eq!(index, usize::from(prior_id.is_some()));
        if let Some(prior_id) = prior_id {
            assert_eq!(program.toolpaths[0].op.0, prior_id);
        }
        let deepest = program.toolpaths[index]
            .spans
            .iter()
            .filter_map(|span| match span {
                Span::ConstantAxis { moves, .. } => Some(moves),
                _ => None,
            })
            .flatten()
            .filter(|motion| motion.kind == MoveKind::Cut)
            .flat_map(|motion| [motion.curve.start(), motion.curve.end()])
            .map(|point| (point.z - pocket.floor) * pocket.direction)
            .fold(f64::INFINITY, f64::min);
        let allowance = op["params"]["leaveFloors"]["value"].as_f64().unwrap();
        assert!(
            (deepest - allowance).abs() < 0.01,
            "{} {prior:?} {kind}: {deepest}",
            pocket.filename
        );

        if replay {
            let (_, replay) = posted_replay(&part, &planned, program, 0.35);
            let sweep = &replay.sweep;
            let stock = &sweep.simulation;
            assert!(sweep.fixture_collisions.is_empty());
            assert!(sweep.part_collisions.is_empty());
            assert!(stock.collisions.is_empty(), "{:?}", stock.collisions);
            assert_eq!(stock.summary.gouge_max_mm, 0.);
            let start = sweep
                .motion
                .moves
                .iter()
                .find(|motion| motion.op == Some(index))
                .unwrap()
                .t0;
            let removed_samples = assert_confined_removal(pocket, stock, start);
            eprintln!(
                "{} {} {prior:?} {kind}: {} posted moves, {removed_samples} removal samples, no gouges or collisions",
                pocket.filename,
                pocket.setup,
                sweep.motion.moves.len(),
            );
        }
    }
}

async fn prepare_stock(
    app: &Router,
    job: &str,
    plan: &Value,
    pocket: &Pocket,
    prior: Prior,
) -> (u64, Option<String>) {
    let revision = plan["rev"].as_u64().unwrap();
    let result = match prior {
        Prior::None => return (revision, None),
        Prior::Facing => {
            let facing = plan["setups"]
                .as_array()
                .unwrap()
                .iter()
                .find(|setup| setup["id"] == pocket.setup)
                .unwrap()["ops"]
                .as_array()
                .unwrap()
                .iter()
                .find(|op| op["kind"] == "facing")
                .expect("setup facing operation");
            let id = facing["id"].as_str().unwrap();
            call(
                app,
                "PATCH",
                &format!("{job}/ops/{id}"),
                json!({"enabled":true, "rev":revision}),
                StatusCode::OK,
            )
            .await
        }
        Prior::WholePart => {
            // The full-width roughing pass ends above the picked floor,
            // leaving real work for the following operation.
            call(
                app,
                "POST",
                &format!("{job}/ops"),
                json!({
                    "rev":revision, "kind":"rough3d", "setup":pocket.setup, "toolId":"em12",
                    "params":{"floorZ":-3.}
                }),
                StatusCode::OK,
            )
            .await
        }
    };
    let op = &result["op"];
    assert_eq!(op["status"], "generated", "{prior:?}: {op}");
    (
        result["rev"].as_u64().unwrap(),
        Some(op["id"].as_str().unwrap().to_owned()),
    )
}

fn committed(app: &Arc<App>, job: &str) -> (Arc<Part>, Arc<Planned>) {
    let id = job.rsplit('/').next().unwrap();
    let job = app.find(id).unwrap();
    let state = job.lock().unwrap();
    (state.part.clone().unwrap(), state.require_plan().unwrap())
}

fn assert_confined_removal(pocket: &Pocket, stock: &Simulation, start: f64) -> usize {
    let grid = stock.sampling_grid();
    let [nx, ny, nz] = grid.dims;
    let [dx, dy, dz] = grid.pitch;
    let mut removed = 0;
    for layer in 0..nz {
        let z = grid.min[2] + (layer as f64 + 0.5) * dz;
        if (z - pocket.floor) * pocket.direction <= 0. {
            continue;
        }
        let plane = PlaneGrid {
            origin: [grid.min[0], grid.min[1], z],
            u: [grid.max[0] - grid.min[0], 0., 0.],
            v: [0., grid.max[1] - grid.min[1], 0.],
            dims: [nx, ny],
        };
        let before = stock.plane_section(plane, start).unwrap();
        let after = stock.plane_section(plane, f64::INFINITY).unwrap();
        for (index, (before, after)) in before.into_iter().zip(after).enumerate() {
            if before && !after {
                let x = grid.min[0] + (index % nx) as f64 * dx + dx * 0.5;
                let y = grid.min[1] + (index / nx) as f64 * dy + dy * 0.5;
                let [[xmin, xmax], [ymin, ymax]] = pocket.bounds;
                let margin = 0.5;
                assert!(
                    (xmin - margin..=xmax + margin).contains(&x)
                        && (ymin - margin..=ymax + margin).contains(&y),
                    "{} removes material at ({x}, {y}, {}) outside the picked pocket",
                    pocket.filename,
                    plane.origin[2],
                );
                removed += 1;
            }
        }
    }
    assert!(removed > 0, "{} had no material removal", pocket.filename);
    removed
}
