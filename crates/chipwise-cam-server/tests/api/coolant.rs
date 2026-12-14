use axum::http::{Request, header};
use tower::ServiceExt;

use crate::common::*;

#[tokio::test]
async fn automatic_coolant_replans_when_the_machine_or_override_changes() {
    let job = Job::cube().await;
    let plan = job.plan(1).await;
    // Pick a cutter that both spindles accept. A machine change no longer picks another.
    let route = format!("/ops/{}", facing(&plan)["id"].as_str().unwrap());
    let selected = job
        .edit("PATCH", &route, json!({"toolId":"em6"}), rev(&plan))
        .await;
    let mut snapshot = job.plan(rev(&selected)).await;
    for (patch, expected, source, rigid_tap) in [
        (None, "flood", "auto", false),
        (
            Some(json!({"machine":{"profileId":"compact-er11-router","rigidTap":true}})),
            "off",
            "auto",
            true,
        ),
        (Some(json!({"coolant":"off"})), "off", "job", true),
    ] {
        if let Some(patch) = patch {
            snapshot = job.settings(patch, rev(&snapshot)).await;
        }
        let setting = &snapshot["settings"]["coolantStatus"];
        assert_eq!(
            snapshot["settings"]["coolant"],
            if source == "auto" { "auto" } else { "off" }
        );
        assert_eq!(setting["value"], expected);
        assert_eq!(setting["source"], source);
        assert_eq!(setting["recommended"], "flood");
        let op = facing(&snapshot);
        assert_eq!(op["params"]["coolant"]["value"], expected);
        assert_eq!(op["params"]["coolant"]["source"], source);
        assert_eq!(op["params"]["rigidTap"]["value"], rigid_tap);
        assert_eq!(op["params"]["rigidTap"]["source"], "job");
        if source == "auto" {
            let reason = setting["reason"]
                .as_str()
                .expect("explanation of automatic coolant");
            assert!(reason.contains("material profile"));
            if rigid_tap {
                assert!(reason.contains("compact-er11-router"));
            }
            assert_eq!(op["params"]["coolant"]["reason"], reason);
        }
    }
}

#[tokio::test]
async fn delrin_coolant_falls_back_to_off_and_posts_with_a_setup_sheet_note() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let patch = Request::builder()
        .method("PATCH")
        .uri(job.path("/settings"))
        .header(header::HOST, "127.0.0.1:8737")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::IF_MATCH, rev(&initial).to_string())
        .header("Prefer", "respond-async")
        .body(Body::from(
            json!({"material":"acetal","post":"linuxcnc"}).to_string(),
        ))
        .unwrap();
    let response = app().clone().oneshot(patch).await.unwrap();
    let update: Value =
        serde_json::from_slice(&response_bytes(response, StatusCode::OK).await).unwrap();
    assert_eq!(update["job"]["planning"], true);
    assert_eq!(update["job"]["settings"]["coolant"], "auto");
    let snapshot = job.plan(rev(&update)).await;
    let status = &snapshot["settings"]["coolantStatus"];
    assert_eq!(update["job"]["settings"]["coolantStatus"], *status);
    assert_eq!(status["source"], "auto");
    assert_eq!(status["value"], "off");
    assert_eq!(status["recommended"], "air");
    assert!(
        status["unsupported"]["air"]
            .as_str()
            .is_some_and(|reason| reason.contains("post does not declare air blast"))
    );
    let reason = status["reason"].as_str().unwrap();
    assert!(reason.contains("LinuxCNC post does not declare air blast"));
    let note = snapshot["readiness"]["notes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|note| note["kind"] == "coolant_fallback" && note["text"] == reason)
        .expect("coolant fallback note");
    let cause = &note["coolantCause"];
    assert_eq!(
        [
            &cause["request"],
            &cause["selected"],
            &cause["actual"],
            &cause["missing"]
        ],
        ["automatic", "air", "off", "post"],
        "{note}"
    );
    let posted = json_request("POST", &job.path("/post"), json!({}), None, StatusCode::OK).await;
    assert_eq!(posted["export"]["eligible"], true, "{posted}");
    let bytes = response_bytes(
        request(
            "GET",
            &job.path("/setup-sheet.txt"),
            "",
            Body::empty(),
            None,
        )
        .await,
        StatusCode::OK,
    )
    .await;
    assert!(
        String::from_utf8(bytes)
            .unwrap()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .contains("Automatic coolant uses off.")
    );
}

#[tokio::test]
async fn delrin_coolant_posts_m7_when_the_dialect_declares_air() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let mut saved = get(&job.path("/file")).await;
    saved["settings"]["material"] = json!("acetal");
    saved["engine"]["post_options"]["air_via_m7"] = json!(true);
    let restored = job.edit("PUT", "/file", saved, rev(&initial)).await;
    let snapshot = job.plan(rev(&restored)).await;
    assert_eq!(snapshot["settings"]["coolantStatus"]["value"], "air");
    assert!(snapshot["settings"]["coolantStatus"]["unsupported"]["air"].is_null());
    let posted = json_request("POST", &job.path("/post"), json!({}), None, StatusCode::OK).await;
    assert_eq!(posted["export"]["eligible"], true, "{posted}");
    let url = posted["files"][0]["url"].as_str().unwrap();
    let bytes = response_bytes(
        request("GET", url, "", Body::empty(), None).await,
        StatusCode::OK,
    )
    .await;
    assert!(
        String::from_utf8(bytes)
            .unwrap()
            .lines()
            .any(|line| line == "M7")
    );
}

/// A coolant the machine or post cannot give is a warning, not a hold
/// (Gardner, 2026-12-09): the toolpath is posted with the coolant off, and
/// one line naming the toolpath says so.
#[tokio::test]
async fn explicit_unsupported_coolant_posts_with_the_coolant_off_and_says_so() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let snapshot = job.settings(json!({"coolant":"air"}), rev(&initial)).await;
    let status = &snapshot["settings"]["coolantStatus"];
    assert_eq!(status["value"], "air");
    assert!(status["unsupported"]["air"].is_string(), "{status}");
    let face = facing(&snapshot);
    assert_eq!(face["params"]["coolant"]["value"], "air");
    let report = job.verify(rev(&snapshot)).await;
    let warning = report["problems"]
        .as_array()
        .unwrap()
        .iter()
        .find(|issue| issue["kind"] == "unsupported_coolant" && issue["op"] == face["id"])
        .expect("typed coolant warning");
    assert_eq!(warning["severity"], "warning", "{warning}");
    // The setting asked for air the post does not declare; the cause says
    // so in its own fields.
    let cause = &warning["coolantCause"];
    assert_eq!(
        [
            &cause["request"],
            &cause["selected"],
            &cause["actual"],
            &cause["missing"]
        ],
        ["setting", "air", "off", "post"],
        "{warning}"
    );
    assert_eq!(cause["operation"], face["id"], "{warning}");
    let text = warning["text"].as_str().unwrap();
    assert!(
        text.starts_with(face["name"].as_str().unwrap())
            && text.ends_with("so it is posted with the coolant off."),
        "{text}"
    );
    let snapshot = job.plan(rev(&snapshot)).await;
    assert!(
        !snapshot["readiness"]["blockers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|issue| issue["kind"] == "unsupported_coolant"),
        "{}",
        snapshot["readiness"]
    );
    let posted = json_request("POST", &job.path("/post"), json!({}), None, StatusCode::OK).await;
    assert_eq!(posted["export"]["eligible"], true, "{posted}");
    let url = posted["files"][0]["url"].as_str().unwrap();
    let program = String::from_utf8(
        response_bytes(
            request("GET", url, "", Body::empty(), None).await,
            StatusCode::OK,
        )
        .await,
    )
    .unwrap();
    // No coolant is switched on: the facing runs with it off.
    assert!(
        !program
            .lines()
            .any(|line| ["M7", "M8"].contains(&line.trim())),
        "{program}"
    );
}
