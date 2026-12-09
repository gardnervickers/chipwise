//! The rotary methods of the nine commands (#94) on the shaft sample on the
//! PM728: a picked sector, an explicit full turn, band offsets, the saved
//! job reopened, and the posted state at each first cut.

use chipwise_geom::Vec3;
use chipwise_toolpath::{MoveKind, Span};

use super::*;
use chipwise_cam::spec::targets::{ROTARY_FINISH, ROTARY_ROUGH, WRAPPED_POCKET};

const SHAFT: &[u8] = include_bytes!("../../../../../cam/samples/shaft.step");
/// A cam: an eccentric lobe between two journals on the bar's axis.
const LOBE: &[u8] = include_bytes!("../../../../../cam/samples/lobe.step");

/// The shaft on round bar on the PM728, every suggested operation off.
async fn shaft_on_the_rotary(app: &Router, saved: Option<&Value>) -> String {
    on_the_rotary(app, "shaft.step", SHAFT, saved).await
}

async fn on_the_rotary(app: &Router, name: &str, step: &[u8], saved: Option<&Value>) -> String {
    let job = submit_step(app, name, step, saved).await;
    if saved.is_none() {
        wait_for_plan(app, &job).await;
        call(
            app,
            "PATCH",
            &format!("{job}/settings"),
            json!({"stock":{"mode":"cylinder","axis":"x","diameter":24.,"ends":1.},
                "machine":{"profileId":"pm728vt"},
                "workholding":"none"}),
            StatusCode::OK,
        )
        .await;
        // The zero on the bar's axis at the model's origin.
        wait_for_plan(app, &job).await;
        call(
            app,
            "PATCH",
            &format!("{job}/setups/top"),
            json!({"origin":{"custom":[0., 0., 0.]}}),
            StatusCode::OK,
        )
        .await;
        wait_for_plan(app, &job).await;
        let file = format!("{job}/file");
        let mut draft = call(app, "GET", &file, Value::Null, StatusCode::OK).await;
        for op in draft["engine"]["operations"].as_array_mut().unwrap() {
            op["enabled"] = json!(false);
        }
        call(app, "PUT", &file, draft, StatusCode::OK).await;
    }
    wait_for_plan(app, &job).await;
    job
}

/// The id of the cylinder face of a radius about the bar's axis.
fn cylinder_face(server: &std::sync::Arc<App>, job: &str, radius: f64) -> u64 {
    let part = server
        .find(job.rsplit('/').next().unwrap())
        .unwrap()
        .lock()
        .unwrap()
        .part
        .clone()
        .unwrap();
    part.analysis["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|face| {
            face["kind"] == "cylinder"
                && face["radius"]
                    .as_f64()
                    .is_some_and(|r| (r - radius).abs() < 1e-6)
        })
        .and_then(|face| face["id"].as_u64())
        .unwrap()
}

/// Tool axes and tips of an operation's cutting motion.
fn cuts(server: &std::sync::Arc<App>, job: &str, op: &str) -> Vec<(Vec3, Vec3)> {
    let session = server.find(job.rsplit('/').next().unwrap()).unwrap();
    let planned = session.lock().unwrap().require_plan().unwrap();
    let path = planned.programs[0]
        .toolpaths
        .iter()
        .find(|path| path.op.0 == op)
        .unwrap_or_else(|| panic!("no toolpath for {op}"));
    path.spans
        .iter()
        .flat_map(|span| match span {
            Span::Simultaneous { samples, .. } => samples
                .iter()
                .filter(|sample| sample.kind == MoveKind::Cut)
                .map(|sample| (sample.axis.get(), sample.tip))
                .collect(),
            Span::ConstantAxis { axis, moves } => moves
                .iter()
                .filter(|motion| motion.kind == MoveKind::Cut)
                .map(|motion| (axis.get(), motion.curve.end()))
                .collect(),
            _ => Vec::new(),
        })
        .collect()
}

/// The widest turn about the bar's axis that no cutting tool axis points
/// into, in radians.
fn widest_untouched(cuts: &[(Vec3, Vec3)]) -> f64 {
    let mut angles: Vec<f64> = cuts
        .iter()
        .map(|(axis, _)| chipwise_trig::atan2(axis.z, axis.y).rem_euclid(std::f64::consts::TAU))
        .collect();
    angles.sort_by(f64::total_cmp);
    let wrap = angles[0] + std::f64::consts::TAU - angles[angles.len() - 1];
    angles
        .windows(2)
        .map(|pair| pair[1] - pair[0])
        .fold(wrap, f64::max)
}

fn axial_range(cuts: &[(Vec3, Vec3)]) -> [f64; 2] {
    cuts.iter().fold(
        [f64::INFINITY, f64::NEG_INFINITY],
        |[low, high], (_, tip)| [low.min(tip.x), high.max(tip.x)],
    )
}

fn status(snapshot: &Value, op: &str) -> Value {
    snapshot["setups"][0]["ops"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == op)
        .unwrap()["status"]
        .clone()
}

#[tokio::test]
#[ignore = "STEP sample on the rotary"]
async fn rotary_finish_keeps_to_its_sector_unless_a_full_turn_is_chosen() {
    let server = App::open_with_registry(None, None).unwrap();
    let app = super::super::super::router_for(server.clone());
    let job = shaft_on_the_rotary(&app, None).await;
    let floor = cylinder_face(&server, &job, 10.);
    let setup =
        call(&app, "GET", &job, Value::Null, StatusCode::OK).await["setups"][0]["id"].clone();
    let added = call(
        &app,
        "POST",
        &format!("{job}/ops"),
        json!({"kind":ROTARY_FINISH,"setup":setup,"targets":{"faces":[format!("face-{floor}")]}}),
        StatusCode::OK,
    )
    .await;
    let op = added["op"]["id"].as_str().unwrap().to_owned();
    let patch = |body: Value| {
        let (app, job, op) = (&app, &job, &op);
        async move {
            call(
                app,
                "PATCH",
                &format!("{job}/ops/{op}"),
                body,
                StatusCode::OK,
            )
            .await;
            let snapshot = wait_for_plan(app, job).await;
            assert_eq!(status(&snapshot, op), "generated", "{snapshot}");
        }
    };
    patch(json!({"toolId":"bm3"})).await;

    // The pocket floor spans part of a turn: the finish stays on it and
    // leaves the rest of the turn alone.
    let sector = cuts(&server, &job, &op);
    assert!(!sector.is_empty());
    assert!(sector.iter().all(|(axis, _)| axis.x.abs() < 1e-9));
    let untouched = widest_untouched(&sector);
    assert!(
        untouched > 1.0,
        "the sector finish left only {untouched} rad"
    );

    // A full turn is chosen explicitly and rings the bar.
    patch(json!({"params":{"rotaryExtent":"full_turn"}})).await;
    let turn = cuts(&server, &job, &op);
    assert!(widest_untouched(&turn) < 0.2, "{}", widest_untouched(&turn));
    assert_eq!(axial_range(&turn), axial_range(&sector));

    // Band offsets along the axis: +1 at the start narrows, -1 at the end narrows.
    patch(json!({"params":{"rotaryExtent":"picked","bandStart":1.0,"bandEnd":-1.0}})).await;
    let band = cuts(&server, &job, &op);
    let ([low, high], [was_low, was_high]) = (axial_range(&band), axial_range(&sector));
    assert!((low - (was_low + 1.)).abs() < 1e-6, "{low} from {was_low}");
    assert!(
        (high - (was_high - 1.)).abs() < 1e-6,
        "{high} from {was_high}"
    );
    assert!(widest_untouched(&band) > 1.0);

    // An offset that crosses the band is refused at that operation.
    call(
        &app,
        "PATCH",
        &format!("{job}/ops/{op}"),
        json!({"params":{"bandStart":100.0}}),
        StatusCode::OK,
    )
    .await;
    let snapshot = wait_for_plan(&app, &job).await;
    assert_ne!(status(&snapshot, &op), "generated", "{snapshot}");
}

/// Rotary rough turns whole turns over the picked lobe's band; the band
/// offsets move its ends along the axis and the saved job keeps them.
#[tokio::test]
#[ignore = "STEP fixture on the rotary"]
async fn rotary_rough_band_offsets_move_its_ends() {
    let server = App::open_with_registry(None, None).unwrap();
    let app = super::super::super::router_for(server.clone());
    let job = on_the_rotary(&app, "lobe.step", LOBE, None).await;
    let lobe = cylinder_face(&server, &job, 9.);
    let setup =
        call(&app, "GET", &job, Value::Null, StatusCode::OK).await["setups"][0]["id"].clone();
    let added = call(
        &app,
        "POST",
        &format!("{job}/ops"),
        json!({"kind":ROTARY_ROUGH,"setup":setup,"targets":{"faces":[format!("face-{lobe}")]}}),
        StatusCode::OK,
    )
    .await;
    let op = added["op"]["id"].as_str().unwrap().to_owned();
    for body in [
        json!({"toolId":"em6"}),
        json!({"params":{"bandStart":0.5,"bandEnd":-0.5}}),
    ] {
        call(
            &app,
            "PATCH",
            &format!("{job}/ops/{op}"),
            body,
            StatusCode::OK,
        )
        .await;
        let snapshot = wait_for_plan(&app, &job).await;
        assert_eq!(status(&snapshot, &op), "generated", "{snapshot}");
    }
    let narrowed = cuts(&server, &job, &op);
    call(
        &app,
        "PATCH",
        &format!("{job}/ops/{op}"),
        json!({"reset":["bandStart","bandEnd"]}),
        StatusCode::OK,
    )
    .await;
    let snapshot = wait_for_plan(&app, &job).await;
    assert_eq!(status(&snapshot, &op), "generated", "{snapshot}");
    let whole = cuts(&server, &job, &op);
    let ([low, high], [was_low, was_high]) = (axial_range(&narrowed), axial_range(&whole));
    assert!((low - (was_low + 0.5)).abs() < 1e-6, "{low} from {was_low}");
    assert!(
        (high - (was_high - 0.5)).abs() < 1e-6,
        "{high} from {was_high}"
    );
    // Whole turns either way.
    assert!(widest_untouched(&narrowed) < 0.2);
    let file = call(
        &app,
        "GET",
        &format!("{job}/file"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let saved = file["engine"]["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == op.as_str())
        .unwrap();
    assert_eq!(saved["command"], "clear_material", "{saved}");
    assert_eq!(saved["method"], ROTARY_ROUGH, "{saved}");
}

/// Wrapped pocket and rotary finish save as commands with
/// their methods, reopen with their pins, plan the same cuts, and post
/// with the tool's H, spindle and coolant in force at each first cut.
#[tokio::test]
#[ignore = "STEP sample on the rotary, posted"]
async fn rotary_methods_reopen_and_post_their_state() {
    let server = App::open_with_registry(None, None).unwrap();
    let app = super::super::super::router_for(server.clone());
    let job = shaft_on_the_rotary(&app, None).await;
    // Flood is posted as M8 at each tool's first cut.
    call(
        &app,
        "PATCH",
        &format!("{job}/settings"),
        json!({"coolant":"flood"}),
        StatusCode::OK,
    )
    .await;
    wait_for_plan(&app, &job).await;
    let floor = cylinder_face(&server, &job, 10.);
    let setup =
        call(&app, "GET", &job, Value::Null, StatusCode::OK).await["setups"][0]["id"].clone();
    let mut ops = Vec::new();
    for (kind, tool, params) in [
        (WRAPPED_POCKET, "em3", json!({})),
        (ROTARY_FINISH, "bm3", json!({"rotaryExtent":"picked"})),
    ] {
        let added = call(
            &app,
            "POST",
            &format!("{job}/ops"),
            json!({"kind":kind,"setup":setup,"targets":{"faces":[format!("face-{floor}")]},
                "params":params}),
            StatusCode::OK,
        )
        .await;
        let op = added["op"]["id"].as_str().unwrap().to_owned();
        call(
            &app,
            "PATCH",
            &format!("{job}/ops/{op}"),
            json!({"toolId":tool}),
            StatusCode::OK,
        )
        .await;
        ops.push((kind, op, params));
    }
    let snapshot = wait_for_plan(&app, &job).await;
    for (_, op, _) in &ops {
        assert_eq!(status(&snapshot, op), "generated", "{snapshot}");
    }
    let file = call(
        &app,
        "GET",
        &format!("{job}/file"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    // Each method is named for its workbench kind.
    let methods = [
        ("clear_material", WRAPPED_POCKET),
        ("finish_faces", ROTARY_FINISH),
    ];
    for ((_, op, params), (command, method)) in ops.iter().zip(methods) {
        let saved = file["engine"]["operations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["id"] == op.as_str())
            .unwrap();
        assert_eq!(saved["command"], command, "{saved}");
        assert_eq!(saved["method"], method, "{saved}");
        for (key, value) in params.as_object().unwrap() {
            assert_eq!(&file["ops"][op]["params"][key], value, "{op} {key}");
        }
    }

    // Reopened from the saved file, every operation plans the same cuts.
    let reopened = shaft_on_the_rotary(&app, Some(&file)).await;
    let snapshot = wait_for_plan(&app, &reopened).await;
    for (_, op, _) in &ops {
        assert_eq!(status(&snapshot, op), "generated", "{snapshot}");
        assert_eq!(
            cuts(&server, &reopened, op),
            cuts(&server, &job, op),
            "{op} changed on reopen"
        );
    }

    let posted = call(
        &app,
        "POST",
        &format!("{reopened}/post"),
        json!({"programNumber":4041,"split":"single"}),
        StatusCode::OK,
    )
    .await;
    let text = request(
        &app,
        "GET",
        posted["files"][0]["url"].as_str().unwrap(),
        "",
        Body::empty(),
        StatusCode::OK,
    )
    .await;
    let text = String::from_utf8(text.to_vec()).unwrap();
    first_cut_states(&text, ops.len());
}

/// Each tool change is followed, before its first feed move, by its own H
/// offset, a spindle speed with the spindle running forward, and flood.
fn first_cut_states(program: &str, operations: usize) {
    let words = |line: &str| -> Vec<String> {
        let code = line.split(['(', ';']).next().unwrap_or("");
        code.split_ascii_whitespace().map(str::to_owned).collect()
    };
    let lines: Vec<Vec<String>> = program.lines().map(words).collect();
    let mut changes = 0;
    for (index, line) in lines.iter().enumerate() {
        if !line.iter().any(|word| word == "M6" || word == "M06") {
            continue;
        }
        changes += 1;
        let tool = line
            .iter()
            .find_map(|word| word.strip_prefix('T'))
            .unwrap_or_else(|| panic!("tool change without T: {line:?}"))
            .parse::<u32>()
            .unwrap();
        let before_cut: Vec<&String> = lines[index + 1..]
            .iter()
            .take_while(|line| {
                !line
                    .iter()
                    .any(|word| matches!(word.as_str(), "G1" | "G01" | "G2" | "G02" | "G3" | "G03"))
            })
            .flatten()
            .collect();
        let has = |word: &str| before_cut.iter().any(|seen| *seen == word);
        let h = before_cut
            .iter()
            .find_map(|word| word.strip_prefix('H'))
            .unwrap_or_else(|| panic!("T{tool} cuts without an H word"));
        assert_eq!(h.parse::<u32>().unwrap(), tool, "T{tool} cuts on H{h}");
        assert!(
            before_cut.iter().any(|word| word
                .strip_prefix('S')
                .and_then(|s| s.parse::<f64>().ok())
                .is_some_and(|s| s > 0.)),
            "T{tool} cuts without a spindle speed"
        );
        assert!(
            has("M3") || has("M03"),
            "T{tool} cuts without the spindle on"
        );
        assert!(
            has("M8") || has("M08"),
            "T{tool} cuts without flood coolant"
        );
    }
    assert!(changes >= operations, "{changes} tool changes:\n{program}");
}

/// UX round two: a Rotary rough on the bearing block with a planar and a
/// cylindrical face picked and an 8 mm end mill answered nothing for over
/// 13 minutes. It must answer within a minute, planned or refused.
#[tokio::test]
#[ignore = "STEP sample on the rotary"]
async fn bearing_block_rotary_rough_on_two_picks_answers() {
    const BEARING: &[u8] = include_bytes!("../../../../../cam/samples/bearing-block.step");
    let saved: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/bearing_rotary_rough_job.json"
    ))
    .unwrap();
    let server = App::open_with_registry(None, None).unwrap();
    let app = super::super::super::router_for(server.clone());
    let job = submit_step(&app, "bearing-block.step", BEARING, Some(&saved)).await;
    let started = std::time::Instant::now();
    let snapshot = wait_for_plan_with_deadline(&app, &job, Duration::from_secs(60)).await;
    let op = &snapshot["setups"][0]["ops"][0];
    eprintln!(
        "{:.1} s: {} {}",
        started.elapsed().as_secs_f64(),
        op["status"],
        op["reason"]
    );
    assert!(
        op["status"] == "generated" || op["status"] == "refused",
        "{op}"
    );
}
