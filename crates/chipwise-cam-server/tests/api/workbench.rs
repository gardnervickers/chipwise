use std::collections::BTreeMap;

use crate::common::*;

/// The manifest describes every toolpath kind and how features are addressed.
#[tokio::test]
async fn manifest_lists_kinds_features_and_entities() {
    let manifest = get("/api/manifest").await;
    assert!(!manifest["toolpathKinds"].as_array().unwrap().is_empty());
    for kind in manifest["featureKinds"].as_array().unwrap() {
        assert!(matches!(
            kind["address"].as_str(),
            Some("features" | "faces" | "edges")
        ));
    }
    for entity in ["stock", "machine", "fixture", "setup"] {
        assert!(
            manifest["entityKinds"][entity]["fields"].is_array(),
            "{entity}"
        );
    }
}

/// Proposals for a picked feature carry the exact add command, and applying
/// them through /commands is one revision and one undo step.
#[tokio::test]
async fn feature_proposals_apply_as_one_undo_step() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let setup = initial["setups"][0]["id"].as_str().unwrap().to_owned();
    let features = get(&job.path(&format!("/features?setup={setup}"))).await;
    let feature = features
        .as_array()
        .unwrap()
        .first()
        .expect("a cube feature")
        .clone();
    let report = json_request(
        "POST",
        &job.path("/proposals"),
        json!({"setup": setup, "feature": feature["id"]}),
        Some(1),
        StatusCode::OK,
    )
    .await;
    assert_eq!(report["rev"], 1);
    assert!(report["existing"].is_array());
    let proposals = report["proposals"].as_array().unwrap();
    assert!(!proposals.is_empty());
    for proposal in proposals {
        assert!(matches!(
            proposal["provider"].as_str(),
            Some("machine-feature" | "plan")
        ));
        for command in proposal["commands"].as_array().unwrap() {
            assert_eq!(command["action"], "add");
            assert_eq!(command["body"]["setup"], setup.as_str());
        }
    }
    json_request(
        "POST",
        &job.path("/proposals"),
        json!({"setup": setup, "feature": "no-such-feature"}),
        Some(1),
        StatusCode::NOT_FOUND,
    )
    .await;

    // Every proposal offered as available was tried on a copy of the job,
    // so the first one applies; the rest say why they do not fit.
    let before = ops(&initial).count();
    for proposal in proposals.iter().filter(|p| p["available"] == false) {
        assert!(proposal["why"].as_str().is_some_and(|why| !why.is_empty()));
    }
    let chosen = proposals
        .iter()
        .find(|p| p["available"] == true)
        .expect("a toolpath that fits the feature");
    let mut commands = chosen["commands"].as_array().unwrap().clone();
    let adds = commands.len();
    commands.push(json!({"action":"settings", "body":{"coolant":"flood"}}));
    let applied = job
        .edit("POST", "/commands", json!({"commands": commands}), 1)
        .await;
    let added = applied["op"]["id"].as_str().expect("the added toolpath");
    let planned = job.plan(2).await;
    assert_eq!(ops(&planned).count(), before + adds);
    assert!(ops(&planned).any(|op| op["id"] == added));
    assert_eq!(planned["settings"]["coolant"], "flood");
    assert_eq!(planned["history"]["undo"], "Apply changes");
    // Replaying the proposal against the old revision is refused, so it
    // cannot be added twice.
    json_request(
        "POST",
        &job.path("/commands"),
        json!({"commands": commands}),
        Some(1),
        StatusCode::CONFLICT,
    )
    .await;

    let undo = json_request(
        "POST",
        "/api/undo",
        json!({"jobId": job.id, "rev": 2}),
        None,
        StatusCode::OK,
    )
    .await;
    let restored = job.plan(rev(&undo)).await;
    assert_eq!(ops(&restored).count(), before);
    assert_eq!(
        restored["settings"]["coolant"],
        initial["settings"]["coolant"]
    );
}

/// A bad command rejects the whole batch and leaves the job untouched.
#[tokio::test]
async fn commands_are_all_or_nothing() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let route = job.path("/commands");
    for body in [
        json!({"commands": []}),
        json!({"commands": [{"action":"settings","body":{"coolant":"flood"}}, {"action":"post","body":{}}]}),
        json!({"commands": [{"action":"settings","body":{"coolant":"flood"}}, {"action":"delete","target":"missing"}]}),
    ] {
        json_request(
            "POST",
            &route,
            body,
            Some(1),
            StatusCode::UNPROCESSABLE_ENTITY,
        )
        .await;
    }
    let after = job.plan(1).await;
    assert_eq!(rev(&after), 1);
    assert_eq!(after["settings"]["coolant"], initial["settings"]["coolant"]);
    json_request(
        "POST",
        &route,
        json!({"commands": [{"action":"settings","body":{"coolant":"flood"}}]}),
        Some(0),
        StatusCode::CONFLICT,
    )
    .await;
}

/// Readiness, refusals and verification findings arrive as one list.
#[tokio::test]
async fn issues_list_the_job_in_one_place() {
    let job = Job::cube().await;
    job.verify(1).await;
    let snapshot = job.plan(1).await;
    let report = get(&job.path("/issues")).await;
    assert_eq!(report["rev"], 1);
    assert_eq!(report["verified"], true);
    let issues = report["issues"].as_array().unwrap();
    let blockers = snapshot["readiness"]["blockers"].as_array().unwrap().len();
    assert_eq!(
        issues.iter().filter(|i| i["source"] == "readiness").count(),
        blockers
    );
    for issue in issues {
        assert!(matches!(
            issue["severity"].as_str(),
            Some("blocks-post" | "warn" | "info")
        ));
        assert!(issue["text"].as_str().is_some_and(|t| !t.is_empty()));
    }
}

/// A machine saved in the shop is a library machine plus job overrides. Using
/// it writes both into the job's machine settings; a library machine clears them.
#[tokio::test]
async fn saved_machines_carry_their_overrides_into_a_job() {
    let library = get("/api/machines").await;
    let base = library.as_array().unwrap()[0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let route = "/api/shop/machines/test-saved-mill";
    let saved = json_request(
        "PUT",
        route,
        json!({"name":"Slow spindle","base":base,"rpmMax":6000.0,"maxFeed":3000.0}),
        None,
        StatusCode::OK,
    )
    .await;
    let mine = saved["machines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == "test-saved-mill")
        .expect("saved machine listed")
        .clone();
    assert_eq!(mine["mine"], true);
    assert_eq!(mine["rpmMax"], 6000.0);
    assert!(mine["travelX"].is_number(), "base fields fill in the rest");
    json_request(
        "PUT",
        route,
        json!({"name":"Slow spindle","base":base,"travelX":9000.0}),
        None,
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;

    let job = Job::cube().await;
    job.plan(1).await;
    let used = job
        .settings(
            json!({"machine":{"profileId":base,"rpmMax":6000.0,"maxFeed":3000.0,"powerKw":null,"rpmMin":null,"rigidTap":null}}),
            1,
        )
        .await;
    assert_eq!(used["settings"]["machine"]["rpmMax"], 6000.0);
    let cleared = job
        .settings(
            json!({"machine":{"profileId":base,"rpmMax":null,"maxFeed":null,"powerKw":null,"rpmMin":null,"rigidTap":null}}),
            rev(&used),
        )
        .await;
    assert!(cleared["settings"]["machine"]["rpmMax"].is_null());

    let after = json_request("DELETE", route, Value::Null, None, StatusCode::OK).await;
    assert!(
        after["machines"]
            .as_array()
            .unwrap()
            .iter()
            .all(|m| m["id"] != "test-saved-mill")
    );
}

/// Toolpaths made so far are served only for the revision being planned:
/// once the plan is published they come from /toolpaths, and another
/// revision is a conflict.
#[tokio::test]
async fn built_toolpaths_follow_the_revision_being_planned() {
    let job = Job::cube().await;
    job.plan(1).await;
    let built = get(&job.path("/built?rev=1")).await;
    assert_eq!(built["ops"], json!([]));
    json_request(
        "GET",
        &job.path("/built?rev=7"),
        Value::Null,
        None,
        StatusCode::CONFLICT,
    )
    .await;
}

/// A multi-tool hole process applies as ordinary toolpaths in order, in one
/// revision and one undo step. Replaying it against the old revision is
/// refused, so it cannot add the process twice.
#[tokio::test]
async fn hole_recipe_adds_each_step_and_undoes_as_one() {
    let manifest = get("/api/manifest").await;
    let recipes = manifest["recipes"].as_array().unwrap();
    let ream = recipes
        .iter()
        .find(|recipe| recipe["id"] == "spot_drill_ream")
        .unwrap();
    let kinds: Vec<_> = ream["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|step| step["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["spot", "drill", "reaming"]);
    let methods = manifest["commands"]
        .as_array()
        .unwrap()
        .iter()
        .find(|command| command["id"] == "machine_holes")
        .unwrap()["methods"]
        .as_array()
        .unwrap();
    let reamer = methods
        .iter()
        .find(|method| method["id"] == "ream")
        .unwrap();
    assert_eq!(reamer["cycles"][0]["value"], "G85");

    let (job, initial) = bracket().await;
    let setup = initial["setups"][0]["id"].as_str().unwrap().to_owned();
    let features = get(&job.path(&format!("/features?setup={setup}"))).await;
    let holes: Vec<&Value> = features
        .as_array()
        .unwrap()
        .iter()
        .filter(|feature| feature["kind"] == ream["featureKind"])
        .collect();
    let mut offered = BTreeMap::new();
    for hole in &holes {
        let report = json_request(
            "POST",
            &job.path("/proposals"),
            json!({"setup": setup, "feature": hole["id"]}),
            Some(1),
            StatusCode::OK,
        )
        .await;
        for proposal in report["proposals"].as_array().unwrap() {
            if proposal["provider"] == "recipe" {
                offered
                    .entry(proposal["label"].as_str().unwrap().to_owned())
                    .or_insert_with(|| proposal.clone());
            }
        }
    }
    // The bracket has tapped and plain holes; the default library has no reamer.
    assert!(offered.contains_key("Spot, drill, tap"), "{offered:?}");
    let reamed = &offered["Spot, drill, ream"];
    assert_eq!(reamed["available"], false);
    assert!(reamed["why"].as_str().unwrap().contains("reamer"));
    let chosen = &offered["Spot, drill"];
    assert_eq!(chosen["available"], true, "{chosen}");
    let commands = chosen["commands"].clone();

    let before: Vec<Value> = ops(&initial).map(|op| op["id"].clone()).collect();
    let applied = job
        .edit("POST", "/commands", json!({"commands": commands}), 1)
        .await;
    let planned = job.plan(rev(&applied)).await;
    let added: Vec<&Value> = ops(&planned)
        .filter(|op| !before.contains(&op["id"]))
        .collect();
    let added_kinds: Vec<_> = added
        .iter()
        .map(|op| op["kind"].as_str().unwrap())
        .collect();
    assert_eq!(added_kinds, ["spot", "drill"]);
    json_request(
        "POST",
        &job.path("/commands"),
        json!({"commands": commands}),
        Some(1),
        StatusCode::CONFLICT,
    )
    .await;
    let undo = json_request(
        "POST",
        "/api/undo",
        json!({"jobId": job.id, "rev": rev(&applied)}),
        None,
        StatusCode::OK,
    )
    .await;
    let restored = job.plan(rev(&undo)).await;
    let after: Vec<Value> = ops(&restored).map(|op| op["id"].clone()).collect();
    assert_eq!(after, before);
}

/// Each option offered for a picked Bracket hole can be timed on its own:
/// the machine time its toolpaths add, planned on a copy of the job (#91).
#[tokio::test]
async fn hole_options_carry_the_time_they_add() {
    let job = Job::cube_step(include_bytes!("../../../../cam/samples/bracket.step")).await;
    let initial = job.plan(1).await;
    let setup = initial["setups"][0]["id"].as_str().unwrap().to_owned();
    let features = get(&job.path(&format!("/features?setup={setup}"))).await;
    let hole = features
        .as_array()
        .unwrap()
        .iter()
        .find(|feature| {
            feature["dia"]
                .as_f64()
                .is_some_and(|dia| (dia - 6.0).abs() < 1e-6)
        })
        .expect("a Bracket Ø6 hole")
        .clone();
    let route = job.path("/proposals");
    let ask = |rev: u64| {
        json_request(
            "POST",
            &route,
            json!({"setup": setup, "feature": hole["id"]}),
            Some(rev),
            StatusCode::OK,
        )
    };
    // Switch off the default toolpaths that already cut the hole, so the
    // options have material to cut.
    let mut rev = 1;
    for existing in ask(rev).await["existing"].as_array().unwrap().clone() {
        let op = existing["op"].as_str().unwrap();
        job.edit(
            "PATCH",
            &format!("/ops/{op}"),
            json!({"enabled": false}),
            rev,
        )
        .await;
        rev += 1;
    }
    job.plan(rev).await;
    let offered = ask(rev).await;
    let spot_drill = offered["proposals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|proposal| proposal["label"] == "Spot, drill")
        .expect("the spot, drill process");
    assert!(spot_drill["seconds"].is_null());
    let timed = json_request(
        "POST",
        &job.path("/proposals/time"),
        json!({"commands": spot_drill["commands"]}),
        Some(rev),
        StatusCode::OK,
    )
    .await;
    assert_eq!(timed["busy"], false, "{timed}");
    assert!(
        timed["seconds"].as_f64().is_some_and(|s| s > 0.0),
        "{timed}"
    );
    // Timing changed nothing: the job is still at its revision.
    assert_eq!(job.plan(rev).await["rev"], rev);
}
