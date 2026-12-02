use crate::common::*;

fn keep_facing_only(saved: &mut Value) {
    for op in saved["engine"]["operations"].as_array_mut().unwrap() {
        op["enabled"] = json!(op["kind"] == "facing");
    }
}

#[tokio::test]
async fn automatic_coolant_replans_when_the_machine_or_override_changes() {
    let job = Job::cube().await;
    let mut snapshot = job.plan(1).await;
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
    let snapshot = job
        .settings(json!({"material":"acetal"}), rev(&initial))
        .await;
    let status = &snapshot["settings"]["coolantStatus"];
    assert_eq!(status["value"], "off");
    assert_eq!(status["recommended"], "air");
    assert!(
        status["unsupported"]["air"]
            .as_str()
            .is_some_and(|reason| reason.contains("post does not declare air blast"))
    );
    let reason = status["reason"].as_str().unwrap();
    assert!(reason.contains("LinuxCNC TCP (switchkins) post does not declare air blast"));
    assert!(
        snapshot["readiness"]["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|note| { note["kind"] == "coolant_fallback" && note["text"] == reason })
    );
    // The default roughing cut exceeds this small Delrin blank's modeled grip.
    // Keep the facing cut to exercise the coolant and setup-sheet behavior.
    assert_eq!(snapshot["readiness"]["state"], "blocked");
    assert!(
        snapshot["readiness"]["blockers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|finding| {
                finding["kind"] == "workholding_adequacy_refused"
                    && finding["target"]["setup"] == "top"
                    && finding["text"].as_str().unwrap().contains("Rough stock")
            })
    );
    let mut saved = get(&job.path("/file")).await;
    keep_facing_only(&mut saved);
    let restored = job.edit("PUT", "/file", saved, rev(&snapshot)).await;
    job.plan(rev(&restored)).await;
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
    keep_facing_only(&mut saved);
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

#[tokio::test]
async fn explicit_unsupported_coolant_blocks_verification_and_names_the_operation() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let snapshot = job.settings(json!({"coolant":"air"}), rev(&initial)).await;
    let status = &snapshot["settings"]["coolantStatus"];
    assert_eq!(status["value"], "air");
    assert!(status["unsupported"]["air"].is_string(), "{status}");
    let face = facing(&snapshot);
    assert_eq!(face["params"]["coolant"]["value"], "air");
    let finding = snapshot["readiness"]["blockers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|issue| issue["kind"] == "unsupported_coolant" && issue["target"]["op"] == face["id"])
        .expect("typed coolant readiness blocker");
    assert_eq!(finding["postDisposition"], "resolve");
    assert!(
        finding["text"]
            .as_str()
            .unwrap()
            .starts_with(face["name"].as_str().unwrap())
    );
    let report = job.verify(rev(&snapshot)).await;
    assert!(report["problems"].as_array().unwrap().iter().any(|issue| {
        issue["kind"] == "unsupported_coolant"
            && issue["op"] == face["id"]
            && issue["severity"] == "error"
    }));
}
