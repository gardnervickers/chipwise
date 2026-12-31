//! Finish faces: settings an operator changes reach the planned motion.

use base64::{Engine as _, engine::general_purpose::STANDARD};

use crate::common::*;

/// The cutting moves of one planned operation, as XY runs in its setup's
/// work frame.
async fn cutting_runs(job: &Job, snapshot: &Value, id: &str) -> Vec<(f64, f64)> {
    let op = op_by_id(snapshot, id);
    assert_eq!(op["status"], "generated", "{op}");
    let setup = snapshot["setups"][0]["id"].as_str().unwrap();
    let route = format!("/toolpaths?setup={setup}&ops={}", op["n"]);
    let paths = get(&job.path(&route)).await;
    let path = &paths["ops"][0];
    let bytes = STANDARD.decode(path["segments"].as_str().unwrap()).unwrap();
    let kinds = path["kinds"].as_array().unwrap();
    let runs: Vec<_> = bytes
        .chunks_exact(24)
        .zip(kinds)
        .filter(|(_, kind)| matches!(kind.as_str(), Some("cut" | "feed")))
        .map(|(segment, _)| {
            let at = |i: usize| {
                f64::from(f32::from_le_bytes(
                    segment[4 * i..4 * i + 4].try_into().unwrap(),
                ))
            };
            (at(3) - at(0), at(4) - at(1))
        })
        .filter(|(dx, dy)| dx.hypot(*dy) > 1e-3)
        .collect();
    assert!(!runs.is_empty(), "no cutting moves");
    runs
}

/// The direction most of the cutting runs along across the setup's XY
/// plane, in whole degrees from 0 to 179.
fn row_direction(runs: &[(f64, f64)]) -> usize {
    let mut length = [0.0; 180];
    for (dx, dy) in runs {
        let degrees = dy.atan2(*dx).to_degrees().rem_euclid(180.0).round() as usize % 180;
        length[degrees] += dx.hypot(*dy);
    }
    (0..180)
        .max_by(|a, b| length[*a].total_cmp(&length[*b]))
        .unwrap()
}

/// Of the cutting along X, the share that runs the less common way: near
/// zero when every row runs one way, near a half for zig-zag rows.
fn reversed_share(runs: &[(f64, f64)]) -> f64 {
    let (forward, back) =
        runs.iter()
            .filter(|(dx, dy)| dx.abs() > dy.abs())
            .fold((0.0, 0.0), |(f, b), (dx, _)| {
                if *dx > 0.0 { (f + dx, b) } else { (f, b - dx) }
            });
    f64::min(forward, back) / (forward + back)
}

/// A Parallel finish on the face the cube's own flat finish cuts.
async fn cube_parallel(params: Value) -> (Job, Value, String) {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let setup = initial["setups"][0]["id"].as_str().unwrap();
    let flat = ops(&initial).find(|op| op["kind"] == "flatFinish").unwrap();
    let face = flat["resolvedTargets"]["faces"][0].clone();
    let added = job
        .edit(
            "POST",
            "/ops",
            json!({"kind": "parallel", "setup": setup, "targets": {"faces": [face]},
                "toolId": "em6", "params": params}),
            rev(&initial),
        )
        .await;
    let id = added["op"]["id"].as_str().unwrap().to_owned();
    (job, added, id)
}

#[tokio::test]
async fn parallel_finish_lays_its_rows_at_the_pass_angle() {
    let (job, added, id) = cube_parallel(json!({"stepover": 2, "stickout": 25})).await;
    let mut revision = rev(&added);
    let mut directions = Vec::new();
    for angle in [0, 90, 30] {
        let edited = job
            .edit(
                "PATCH",
                &format!("/ops/{id}"),
                json!({"params": {"passAngle": angle}}),
                revision,
            )
            .await;
        revision = rev(&edited);
        let snapshot = job.plan(revision).await;
        let op = op_by_id(&snapshot, &id);
        assert_eq!(op["params"]["passAngle"]["value"], angle, "{op}");
        directions.push(row_direction(&cutting_runs(&job, &snapshot, &id).await));
    }
    assert_eq!(directions, [0, 90, 30]);
}

#[tokio::test]
async fn parallel_finish_rows_run_one_way_or_zig_zag() {
    let (job, added, id) = cube_parallel(json!({"stepover": 2, "stickout": 25})).await;
    let mut revision = rev(&added);
    let mut shares = Vec::new();
    for rows in ["oneWay", "zigzag"] {
        let edited = job
            .edit(
                "PATCH",
                &format!("/ops/{id}"),
                json!({"params": {"linking": rows}}),
                revision,
            )
            .await;
        revision = rev(&edited);
        let snapshot = job.plan(revision).await;
        assert_eq!(op_by_id(&snapshot, &id)["params"]["linking"]["value"], rows);
        shares.push(reversed_share(&cutting_runs(&job, &snapshot, &id).await));
    }
    assert!(shares[0] < 0.1, "one-way rows {shares:?}");
    assert!(shares[1] > 0.3, "zig-zag rows {shares:?}");
}

#[tokio::test]
async fn surface_finishes_offer_cutting_ramps_only_when_authorized() {
    let manifest = get("/api/manifest").await;
    let kinds = manifest["toolpathKinds"].as_array().unwrap();
    for id in ["parallel", "waterline", "steepShallow", "scallop"] {
        let kind = kinds.iter().find(|kind| kind["id"] == id).unwrap();
        let fields = kind["schema"]["fields"].as_array().unwrap();
        let field = |key: &str| {
            fields
                .iter()
                .find(|field| field["key"] == key)
                .unwrap_or_else(|| panic!("{id} lacks {key}"))
        };
        assert_eq!(field("allowFinishRamps")["default"], false);
        assert_eq!(field("finishLeads")["default"], "auto");
        assert_eq!(field("stockToLeave")["step"], "passes");
        assert_eq!(field("stockToLeave")["editable"], true);
        assert_eq!(field("rampAngle")["default"], 3.0);
        for key in ["ramp", "rampAngle"] {
            assert_eq!(
                field(key)["visibleWhen"],
                json!({"key":"allowFinishRamps","truthy":true})
            );
            assert_eq!(field(key)["editable"], true);
            assert_ne!(field(key)["tier"], "hidden");
        }
        let custom = json!({"key":"finishLeads","equals":"custom"});
        for key in [
            "leadInRadius",
            "leadInLine",
            "leadInSweep",
            "leadInVertical",
            "leadInPerpendicular",
            "leadOutDifferent",
        ] {
            assert_eq!(field(key)["visibleWhen"], custom, "{id} {key}");
        }
        for key in [
            "leadOutRadius",
            "leadOutLine",
            "leadOutSweep",
            "leadOutVertical",
            "leadOutPerpendicular",
        ] {
            assert_eq!(
                field(key)["visibleWhen"],
                json!({"all":[custom,{"key":"leadOutDifferent","truthy":true}]}),
                "{id} {key}"
            );
        }
    }

    let (job, added, id) = cube_parallel(json!({"stepover": 2, "stickout": 25})).await;
    let edited = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({"params": {"allowFinishRamps":true, "rampAngle": 5, "stockToLeave":0.15}}),
            rev(&added),
        )
        .await;
    let snapshot = job.plan(rev(&edited)).await;
    let op = op_by_id(&snapshot, &id);
    assert_eq!(op["status"], "generated", "{op}");
    assert_eq!(op["params"]["rampAngle"]["value"], 5, "{op}");
    assert_eq!(op["params"]["rampAngle"]["source"], "override", "{op}");
    assert_eq!(op["params"]["stockToLeave"]["value"], 0.15, "{op}");
}

/// Distinct levels present in the actual level cutting commands.
async fn contour_cut_levels(job: &Job, snapshot: &Value, id: &str) -> Vec<f32> {
    let op = op_by_id(snapshot, id);
    assert_eq!(op["status"], "generated", "{op}");
    let setup = snapshot["setups"][0]["id"].as_str().unwrap();
    let route = format!("/toolpaths?setup={setup}&ops={}", op["n"]);
    let paths = get(&job.path(&route)).await;
    let path = &paths["ops"][0];
    let bytes = STANDARD.decode(path["segments"].as_str().unwrap()).unwrap();
    let kinds = path["kinds"].as_array().unwrap();
    let mut levels = bytes
        .chunks_exact(24)
        .zip(kinds)
        .filter(|(_, kind)| kind.as_str() == Some("cut"))
        .filter_map(|(segment, _)| {
            let z1 = f32::from_le_bytes(segment[8..12].try_into().unwrap());
            let z2 = f32::from_le_bytes(segment[20..24].try_into().unwrap());
            ((z2 - z1).abs() < 0.001).then_some(z2)
        })
        .collect::<Vec<_>>();
    levels.sort_by(f32::total_cmp);
    levels.dedup_by(|a, b| (*b - *a).abs() < 0.001);
    levels
}

#[tokio::test]
async fn contour_depth_and_radial_passes_are_separate_opt_ins() {
    let job = Job::upload_empty("contour-cube.step", CUBE).await;
    job.planned(1).await;
    let edited = job.edit("POST", "/commands", json!({"commands":[
        {"action":"settings","body":{"machine":{"profileId":"generic-mill"},
            "stock":{"mode":"offset","sides":1.5,"top":0.0,"bottom":0.0},
            "workholding":"none"}},
        {"action":"setup","body":{"side":"top"}},
        {"action":"setupSettings","target":"top","body":{"fixture":"none"}},
        {"action":"add","body":{"kind":"contour","setup":"top","toolId":"em6","name":"Contour passes"}}
    ]}), 1).await;
    let planned = job.planned(rev(&edited)).await;
    let op = ops(&planned)
        .find(|op| op["name"] == "Contour passes")
        .unwrap();
    let id = op["id"].as_str().unwrap();
    let route = format!("/ops/{id}");
    // At the model bottom this tool cannot clear the 25 mm fixture model.
    // A single depth must preserve that refusal rather than add levels.
    assert_eq!(op["status"], "refused", "{op}");
    let shallow = job
        .edit(
            "PATCH",
            &route,
            json!({"params":{
                "heights":{"bottom":{"from":"modelTop","offset":-4}}
            }}),
            rev(&planned),
        )
        .await;
    let planned = job.planned(rev(&shallow)).await;
    let op = op_by_id(&planned, id);
    let base = contour_cut_levels(&job, &planned, id).await;
    assert_eq!(base.len(), 1, "{op}");
    assert_ne!(op["params"]["roughingPasses"]["value"], true);
    assert!(
        op["readouts"]["contourPasses"]["roughing"].is_null(),
        "{op}"
    );
    // Keep explicit values in the draft while their switches are off.
    let edited = job
        .edit(
            "PATCH",
            &route,
            json!({"params":{
                "roughingPasses":false, "roughingStepover":0.25, "roughingStepdown":0.5,
            "roughingFeed":1000000000,
                "multipleDepths":false, "stepdown":1, "finishPassesEnabled":false,
                "finishPasses":2, "finishStepover":0.15
            }}),
            rev(&planned),
        )
        .await;
    let dormant = job.planned(rev(&edited)).await;
    assert_eq!(contour_cut_levels(&job, &dormant, id).await, base);
    let op = op_by_id(&dormant, id);
    assert!(
        op["readouts"]["contourPasses"]["roughing"].is_null(),
        "{op}"
    );

    let edited = job
        .edit(
            "PATCH",
            &route,
            json!({"params":{"multipleDepths":true}}),
            rev(&dormant),
        )
        .await;
    let stacked = job.planned(rev(&edited)).await;
    let levels = contour_cut_levels(&job, &stacked, id).await;
    assert!(levels.len() > 1, "{levels:?}");
    assert_eq!(levels.first(), base.first());
    let op = op_by_id(&stacked, id);
    assert!(
        op["readouts"]["contourPasses"]["roughing"].is_null(),
        "{op}"
    );

    let edited = job
        .edit(
            "PATCH",
            &route,
            json!({"params":{"roughingPasses":true,"roughingFeed":600}}),
            rev(&stacked),
        )
        .await;
    let roughed = job.planned(rev(&edited)).await;
    let op = op_by_id(&roughed, id);
    assert_eq!(op["status"], "generated", "{op}");
    assert!(
        op["readouts"]["contourPasses"]["roughing"]["stepdownMm"].is_number(),
        "{op}"
    );
}
