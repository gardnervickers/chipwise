use chipwise_cam::spec::{adaptive, targets};

use crate::common::*;

fn roughing(job: &Value) -> &Value {
    ops(job)
        .find(|op| op["name"] == "Rough stock")
        .expect("default roughing operation")
}

#[tokio::test]
async fn continuous_roughing_is_a_separate_experimental_method_with_shared_controls() {
    let manifest = get("/api/manifest").await;
    let kinds = manifest["toolpathKinds"].as_array().unwrap();
    let roughing: Vec<_> = kinds
        .iter()
        .filter(|kind| kind["nativeKind"] == targets::ROUGHING)
        .collect();
    assert_eq!(roughing.len(), 2, "{roughing:?}");
    let kind = roughing[0];
    let continuous = roughing[1];
    assert_eq!(continuous["id"], adaptive::CONTINUOUS_KIND);
    assert_eq!(continuous["method"], adaptive::CONTINUOUS_KIND);
    assert_eq!(continuous["command"], "clear_material");
    assert_eq!(continuous["name"], adaptive::CONTINUOUS_LABEL);
    assert_eq!(continuous["picker"]["maturity"], "experimental");
    assert_eq!(continuous["picker"]["stage"], kind["picker"]["stage"]);
    assert_eq!(
        continuous["picker"]["initialParams"],
        kind["picker"]["initialParams"]
    );
    assert_ne!(continuous["available"], false);
    assert!(continuous.get("create").is_none());
    let fields = kind["schema"]["fields"].as_array().unwrap();
    let experimental = continuous["schema"]["fields"].as_array().unwrap();
    assert_eq!(experimental.len(), fields.len());
    for (candidate, original) in experimental.iter().zip(fields) {
        if original["key"] == "radialEngagementPct" {
            // Same control, different physical limit on a one-sided cut.
            let mut shared = candidate.clone();
            let help = &mut shared["help"];
            assert_eq!(help["figure"], "radialBite");
            assert!(
                help["text"]
                    .as_str()
                    .unwrap()
                    .contains("half the tool diameter")
            );
            help["text"] = original["help"]["text"].clone();
            assert_eq!(shared, *original);
        } else {
            assert_eq!(candidate, original);
        }
    }
    assert_eq!(kind["id"], adaptive::KIND, "{kind}");
    assert_eq!(kind["name"], adaptive::LABEL, "{kind}");
    assert_eq!(kind["picker"]["name"], adaptive::LABEL, "{kind}");
    assert_eq!(kind["picker"]["maturity"], "stable", "{kind}");
    for key in ["strategy", "cutDirection"] {
        assert!(fields.iter().all(|field| field["key"] != key), "{kind}");
    }
    let angle = fields
        .iter()
        .find(|field| field["key"] == "rampAngle")
        .unwrap();
    assert_eq!(angle["default"], 3.0);
    assert_eq!(angle["step"], "linking");
    assert_eq!(angle["editable"], true);
    assert_ne!(angle["tier"], "hidden");
}

const POCKET: &[u8] = include_bytes!("../../../../cam/fixtures/coupons/pocket.step");

#[tokio::test]
async fn adaptive_ramp_angle_changes_the_pocket_descent() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};

    async fn steepest_ramp(job: &Job, op: &Value) -> f64 {
        assert_eq!(op["status"], "generated", "{op}");
        let document = get(&job.path(&format!("/toolpaths?setup=top&ops={}", op["n"]))).await;
        let path = &document["ops"][0];
        let bytes = STANDARD.decode(path["segments"].as_str().unwrap()).unwrap();
        let motions = path["motions"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|motion| {
                std::iter::repeat_n(
                    &motion["move"],
                    motion["segments"].as_u64().unwrap() as usize,
                )
            });
        bytes
            .chunks_exact(24)
            .zip(motions)
            .filter(|(_, kind)| *kind == "ramp")
            .map(|(segment, _)| {
                let at =
                    |i: usize| f32::from_le_bytes(segment[i..i + 4].try_into().unwrap()) as f64;
                let run = (at(12) - at(0)).hypot(at(16) - at(4));
                (at(8) - at(20)).atan2(run).to_degrees()
            })
            .reduce(f64::max)
            .expect("a closed pocket needs an entry ramp")
    }

    // The larger pocket admits a helix with the default 12 mm rougher.
    let job = Job::upload_step(
        "deep-pocket.step",
        include_bytes!("../../../../cam/fixtures/coupons/deep-pocket.step"),
    )
    .await;
    let initial = job.planned(1).await;
    let op = roughing(&initial);
    let path = format!("/ops/{}", op["id"].as_str().unwrap());
    let default = steepest_ramp(&job, op).await;
    // Whole chords can make a helix shallower than its bound. The display
    // stream stores coordinates as f32.
    assert!((2.5..=3.001).contains(&default), "{default}");
    let edit = job
        .edit("PATCH", &path, json!({"params":{"rampAngle":1.5}}), 1)
        .await;
    let edited = job.planned(rev(&edit)).await;
    let op = roughing(&edited);
    assert_ne!(op["planning"]["source"], "reused");
    assert_eq!(op["params"]["rampAngle"]["value"], 1.5);
    assert_eq!(op["params"]["rampAngle"]["source"], "override");
    let shallow = steepest_ramp(&job, op).await;
    assert!((1.25..=1.501).contains(&shallow), "{shallow}");
    let reset = job
        .edit("PATCH", &path, json!({"reset":["rampAngle"]}), rev(&edit))
        .await;
    let restored = job.planned(rev(&reset)).await;
    assert_eq!(steepest_ramp(&job, roughing(&restored)).await, default);
}

#[tokio::test]
async fn default_roughing_is_adaptive_wavefront_and_posts() {
    // The pocket coupon: a closed pocket its default job roughs.
    let job = Job::upload_step("pocket.step", POCKET).await;
    let plan = job.plan(1).await;
    let rough = roughing(&plan);
    assert_eq!(rough["kind"], adaptive::KIND, "{rough}");
    assert!(
        !plan["readiness"]["blockers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|blocker| blocker["kind"] == "experimental_adaptive_preview"),
        "{}",
        plan["readiness"]
    );
    assert_eq!(rough["status"], "generated", "{rough}");
    // Posted like any other toolpath.
    let posted = json_request("POST", &job.path("/post"), json!({}), None, StatusCode::OK).await;
    assert!(!posted["files"].as_array().unwrap().is_empty(), "{posted}");
    assert!(
        posted["sections"]
            .as_array()
            .unwrap()
            .iter()
            .any(|section| section["op"] == rough["id"]),
        "{posted}"
    );
}

/// Reserve holes and outside entry only are edited and saved under their
/// workbench keys, and each edit plans the roughing again. Reset hands each
/// back, and the first plan with it.
#[tokio::test]
async fn adaptive_hole_and_entry_settings_edit_replan_and_reset() {
    use chipwise_cam::spec::settings::{OUTSIDE_ONLY, RESERVE_HOLES};

    let job = Job::upload_step("pocket.step", POCKET).await;
    let initial = job.planned(1).await;
    let rough = roughing(&initial);
    let path = format!("/ops/{}", rough["id"].as_str().unwrap());
    let mut revision = 1;
    for setting in [&RESERVE_HOLES, &OUTSIDE_ONLY] {
        assert_ne!(
            rough["params"][setting.client]["source"], "override",
            "{rough}"
        );
        let body = json!({"params":{(setting.client):true}});
        job.edit("PATCH", &path, body, revision).await;
        revision += 1;
        let edited = job.plan(revision).await;
        let op = roughing(&edited);
        assert_eq!(op["params"][setting.client]["value"], true, "{op}");
        assert_eq!(op["params"][setting.client]["source"], "override", "{op}");
        // Outside entry only can leave the closed pocket and refuse; either
        // way the edit is not answered from the first plan.
        assert_ne!(op["planning"]["source"], "reused", "{}", setting.client);
        // The saved draft keeps the edit, which planning applies under the
        // engine key.
        let file = get(&job.path("/file")).await;
        let saved = &file["ops"][rough["id"].as_str().unwrap()];
        assert_eq!(saved["params"][setting.client], true, "{saved}");
        let body = json!({"reset":[setting.client]});
        job.edit("PATCH", &path, body, revision).await;
        revision += 1;
        let reset = job.plan(revision).await;
        let op = roughing(&reset);
        assert_ne!(op["params"][setting.client]["source"], "override", "{op}");
        assert_eq!(op["planning"]["source"], "reused", "{}", setting.client);
    }
}

#[tokio::test]
async fn adaptive_pocket_traversal_is_editable_in_passes() {
    let manifest = get("/api/manifest").await;
    for kind in manifest["toolpathKinds"].as_array().unwrap() {
        let field = kind["schema"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .find(|field| field["key"] == adaptive::TRAVERSAL);
        if kind["nativeKind"] != targets::ROUGHING {
            assert!(field.is_none(), "{kind}");
            continue;
        }
        let field = field.expect("Adaptive Passes field");
        assert_eq!(field["step"], "passes");
        assert_eq!(field["tier"], "standard");
        assert_eq!(field["editable"], true);
        assert_eq!(field["type"], "choice");
        assert_eq!(field["default"], "levelFirst");
        assert_eq!(
            field["choices"],
            json!([
                {"value":"levelFirst","label":"Level first"},
                {"value":"depthFirst","label":"Depth first"},
                {"value":"compare","label":"Compare"}
            ]),
        );
    }
}

#[tokio::test]
async fn adaptive_pocket_traversal_edits_replan_round_trip_and_reset() {
    let job = Job::upload_step("pocket.step", POCKET).await;
    let initial = job.planned(1).await;
    let rough = roughing(&initial);
    let id = rough["id"].as_str().unwrap();
    let path = format!("/ops/{id}");
    let key = adaptive::TRAVERSAL;
    let toolpaths = job.path(&format!("/toolpaths?setup=top&ops={}", rough["n"]));
    let default_path = get(&toolpaths).await;
    assert!(default_path["ops"][0]["segments"].is_string());
    assert_eq!(rough["params"][key]["value"], "levelFirst");
    assert_ne!(rough["params"][key]["source"], "override");

    let face_path = format!("/ops/{}", facing(&initial)["id"].as_str().unwrap());
    for (tail, choice) in [
        (&path, json!(true)),
        (&path, json!("raster")),
        (&face_path, json!("compare")),
    ] {
        json_request(
            "PATCH",
            &job.path(tail),
            json!({"params":{(key):choice}}),
            Some(1),
            StatusCode::UNPROCESSABLE_ENTITY,
        )
        .await;
    }

    let mut revision = 1;
    for choice in ["levelFirst", "depthFirst", "compare"] {
        let edit = job
            .edit("PATCH", &path, json!({"params":{(key):choice}}), revision)
            .await;
        revision = rev(&edit);
        let plan = job.plan(revision).await;
        let rough = roughing(&plan);
        assert_eq!(rough["params"][key]["value"], choice);
        assert_eq!(rough["params"][key]["source"], "override");
        assert_ne!(rough["planning"]["source"], "reused", "{choice}: {rough}");
        if choice == "levelFirst" {
            let explicit_path = get(&toolpaths).await;
            for field in ["segments", "kinds"] {
                assert!(
                    explicit_path["ops"][0][field] == default_path["ops"][0][field],
                    "explicit level-first changed {field}"
                );
            }
        }
    }

    let saved = get(&job.path("/file")).await;
    assert_eq!(saved["ops"][id]["params"][key], "compare");
    let stale = json_request(
        "POST",
        &job.path("/verify"),
        json!({}),
        Some(1),
        StatusCode::CONFLICT,
    )
    .await;
    assert_eq!(stale["details"]["rev"], revision);
    let reset = job
        .edit("PATCH", &path, json!({"reset":[key]}), revision)
        .await;
    let reset = job.plan(rev(&reset)).await;
    assert_eq!(roughing(&reset)["params"][key]["value"], "levelFirst");
    assert_ne!(roughing(&reset)["params"][key]["source"], "override");

    let restored = job.edit("PUT", "/file", saved, rev(&reset)).await;
    let restored = job.plan(rev(&restored)).await;
    assert_eq!(roughing(&restored)["params"][key]["value"], "compare");
    assert_eq!(roughing(&restored)["params"][key]["source"], "override");
}

#[tokio::test]
async fn adaptive_stepdown_changes_the_cutting_levels() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};

    async fn cut_levels(job: &Job, op: &Value) -> std::collections::BTreeSet<i32> {
        assert_eq!(op["status"], "generated", "{op}");
        let document = get(&job.path(&format!("/toolpaths?setup=top&ops={}", op["n"]))).await;
        let path = &document["ops"][0];
        let bytes = STANDARD.decode(path["segments"].as_str().unwrap()).unwrap();
        bytes
            .chunks_exact(24)
            .zip(path["kinds"].as_array().unwrap())
            .filter(|(_, kind)| *kind == "cut")
            .filter_map(|(segment, _)| {
                let start = f32::from_le_bytes(segment[8..12].try_into().unwrap());
                let end = f32::from_le_bytes(segment[20..24].try_into().unwrap());
                ((start - end).abs() < 1e-4).then_some((end * 1000.0).round() as i32)
            })
            .collect()
    }

    let job = Job::upload_step("pocket.step", POCKET).await;
    let initial = job.planned(1).await;
    let path = format!("/ops/{}", roughing(&initial)["id"].as_str().unwrap());
    let coarse = job
        .edit("PATCH", &path, json!({"params":{"stepdown":3.0}}), 1)
        .await;
    let coarse = cut_levels(&job, &coarse["op"]).await;
    let fine = job
        .edit("PATCH", &path, json!({"params":{"stepdown":1.25}}), 2)
        .await;
    let fine = cut_levels(&job, &fine["op"]).await;
    assert!(!coarse.is_empty());
    assert_eq!(coarse.first(), fine.first(), "{coarse:?} {fine:?}");
    assert!(fine.len() > coarse.len(), "{coarse:?} {fine:?}");
}

#[tokio::test]
async fn switching_roughing_method_changes_dispatch_without_reusing_the_other_path() {
    let job = Job::upload_step("pocket.step", POCKET).await;
    let initial = job.planned(1).await;
    let op = roughing(&initial);
    let id = op["id"].as_str().unwrap();
    let path = format!("/ops/{id}");
    assert_eq!(op["kind"], adaptive::KIND);
    assert_eq!(op["status"], "generated");
    let paths = job.path(&format!("/toolpaths?setup=top&ops={}", op["n"]));
    let original = get(&paths).await;
    assert!(original["ops"][0]["segments"].is_string());
    json_request(
        "PATCH",
        &job.path(&path),
        json!({"params":{"roughing_planner":adaptive::CONTINUOUS_KIND}}),
        Some(1),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    let mut revision = 1;
    for method in [adaptive::CONTINUOUS_KIND, adaptive::KIND] {
        let edit = job
            .edit(
                "POST",
                &format!("{path}/method"),
                json!({"command":"clear_material","method":method}),
                revision,
            )
            .await;
        revision = rev(&edit);
        let planned = job.planned(revision).await;
        let op = op_by_id(&planned, id);
        assert_eq!(op["kind"], method);
        assert_eq!(op["status"], "generated", "{op}");
        assert!(op["params"].get("roughing_planner").is_none());
        if method == adaptive::CONTINUOUS_KIND {
            assert_eq!(op["planning"]["source"], "planned");
        } else {
            let restored = get(&paths).await;
            for field in ["segments", "kinds"] {
                assert!(
                    restored["ops"][0][field] == original["ops"][0][field],
                    "switching back changed {field}"
                );
            }
        }
        let file = get(&job.path("/file")).await;
        let native = file["engine"]["operations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|record| record["id"] == id)
            .unwrap();
        assert_eq!(native["method"], method);
        assert_eq!(native["kind"], targets::ROUGHING);
        assert!(native["overrides"].get("roughing_planner").is_none());
    }
}
