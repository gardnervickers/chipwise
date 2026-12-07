use crate::common::*;

async fn patch_targets(job: &Job, op: &Value, targets: Value, prior: u64) -> Value {
    let path = format!("/ops/{}", op["id"].as_str().unwrap());
    job.edit("PATCH", &path, json!({ "targets": targets }), prior)
        .await
}

// Whole-part roughing covers fillets, steps and risers, but only pockets,
// bores and floors aim it, so it offers no picks of its own (#35).
#[tokio::test]
async fn bracket_roughing_picks_can_be_added_and_taken_away() {
    let (job, initial) = bracket().await;
    let rough = ops(&initial)
        .find(|op| {
            op["kind"] == "adaptive" && op["status"] == "generated" && op["name"] == "Rough stock"
        })
        .expect("bracket roughing")
        .clone();
    assert_eq!(rough["targets"], json!({}), "{}", rough["targets"]);
    let slot = ops(&initial)
        .find(|op| op["kind"] == "slot" && op["name"] == "Mill 12 mm slot")
        .expect("bracket slot");
    let pocket = slot["targets"]["features"][0].clone();
    let aimed = patch_targets(&job, &rough, json!({"features":[pocket]}), rev(&initial)).await;
    let aimed = job.plan(rev(&aimed)).await;
    assert_eq!(
        op_by_id(&aimed, rough["id"].as_str().unwrap())["targets"]["features"],
        json!([pocket])
    );
    let whole = patch_targets(&job, &rough, json!({}), rev(&aimed)).await;
    let whole = job.plan(rev(&whole)).await;
    let back = op_by_id(&whole, rough["id"].as_str().unwrap());
    assert_eq!(back["status"], "generated", "{back}");
    assert_eq!(back["targets"], json!({}));
}

// Every target set a sample's plan offers is one its operation accepts back.
async fn suggested_targets_are_accepted_back(sample: &str) {
    let job = Job::sample(sample).await;
    let mut current = job.plan(1).await;
    let offered: Vec<Value> = ops(&current)
        .filter(|op| op["status"] == "generated")
        .filter(|op| op["targets"].as_object().is_some_and(|t| !t.is_empty()))
        .cloned()
        .collect();
    assert!(!offered.is_empty(), "{sample}");
    for op in offered {
        // Taking one set back can replan the rest roughing a plan suggests
        // after it; a suggestion it no longer makes is not offered any more.
        if !ops(&get(&job.route).await).any(|now| now["id"] == op["id"]) {
            continue;
        }
        let path = format!("/ops/{}", op["id"].as_str().unwrap());
        current = json_request(
            "PATCH",
            &job.path(&path),
            json!({"targets":op["targets"]}),
            Some(rev(&current)),
            StatusCode::OK,
        )
        .await;
        assert!(
            rev(&current) > 0,
            "{sample} {}: {}",
            op["name"],
            op["targets"]
        );
    }
}

#[tokio::test]
async fn bracket_suggested_targets_are_accepted_back() {
    suggested_targets_are_accepted_back("bracket").await;
}

// Slow tier: plans two more samples.
#[tokio::test]
async fn manifold_and_mold_suggested_targets_are_accepted_back() {
    suggested_targets_are_accepted_back("manifold").await;
    suggested_targets_are_accepted_back("mold").await;
}

// A new surface finish with no picks, where the plan suggests no surface for
// it, asks for a pick and blocks readiness; it never plans to nothing
// without a reason (#36).
#[tokio::test]
async fn untargeted_parallel_finish_asks_for_a_pick() {
    let (job, initial) = bracket().await;
    let setup = initial["setups"][0]["id"].clone();
    let added = job
        .edit(
            "POST",
            "/ops",
            json!({"kind":"parallel","setup":setup}),
            rev(&initial),
        )
        .await;
    let id = added["op"]["id"].as_str().unwrap().to_owned();
    let planned = job.plan(rev(&added)).await;
    let op = op_by_id(&planned, &id);
    assert_eq!(op["status"], "refused", "{op}");
    assert!(
        op["reason"]
            .as_str()
            .unwrap()
            .starts_with("Pick what it should cut"),
        "{op}"
    );
    assert!(
        planned["readiness"]["blockers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|blocker| blocker["target"]["op"] == id.as_str()),
        "{}",
        planned["readiness"]
    );
}

#[tokio::test]
async fn linked_chains_follow_source_edits_and_survive_save_and_restore() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let setup = initial["setups"][0]["id"].clone();
    let features = get(&job.path("/features")).await;
    let edges: Vec<_> = features
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["kind"] == "edge" && f["tags"].as_array().unwrap().contains(&json!("top")))
        .map(|f| f["id"].clone())
        .take(2)
        .collect();
    assert_eq!(edges.len(), 2);
    let chain = |i: usize| json!([{"edges":[edges[i]],"closed":false,"reversed":false}]);
    let source = job
        .edit(
            "POST",
            "/ops",
            json!({"kind":"trace","setup":setup,"targets":{"chains":chain(0)}}),
            rev(&initial),
        )
        .await;
    let source_id = source["op"]["id"].as_str().unwrap();
    let current = job.plan(rev(&source)).await;
    let added = job
        .edit(
            "POST",
            "/ops",
            json!({"kind":"trace","setup":setup,"targets":{"chainSource":source_id}}),
            rev(&current),
        )
        .await;
    let receiver = added["op"]["id"].as_str().unwrap();
    let current = job.plan(rev(&added)).await;
    let selected = |state: &Value, i| {
        let op = op_by_id(state, receiver);
        assert_eq!(op["targets"]["chainSource"], source_id, "{op}");
        assert_eq!(
            op["resolvedTargets"]["chains"][0]["edges"],
            chain(i)[0]["edges"],
            "{op}"
        );
    };
    selected(&current, 0);
    let source_path = format!("/ops/{source_id}");
    let edited = job
        .edit(
            "PATCH",
            &source_path,
            json!({"targets":{"chains":chain(1)}}),
            rev(&current),
        )
        .await;
    let current = job.plan(rev(&edited)).await;
    selected(&current, 1);
    let saved = get(&job.path("/file")).await;
    let restored = job.edit("PUT", "/file", saved, rev(&current)).await;
    let current = job.plan(rev(&restored)).await;
    selected(&current, 1);
    let cycle = json_request(
        "PATCH",
        &job.path(&source_path),
        json!({"targets":{"chainSource":receiver}}),
        Some(rev(&current)),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert!(cycle.to_string().contains("cycle"), "{cycle}");
    let missing = json_request(
        "PATCH",
        &job.path(&format!("/ops/{receiver}")),
        json!({"targets":{"chainSource":"missing-op"}}),
        Some(rev(&current)),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert!(missing.to_string().contains("missing-op"), "{missing}");
    let linked = json_request(
        "DELETE",
        &job.path(&source_path),
        Value::Null,
        Some(rev(&current)),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    let receiver_name = op_by_id(&current, receiver)["name"].as_str().unwrap();
    let message = linked["error"].as_str().unwrap();
    assert!(
        message.contains(receiver_name) && message.contains("Detach"),
        "{linked}"
    );
    let detach = job
        .edit(
            "PATCH",
            &format!("/ops/{receiver}"),
            json!({"targets":{"chains":chain(1)}}),
            rev(&current),
        )
        .await;
    let detached = job.plan(rev(&detach)).await;
    let removed = job
        .edit("DELETE", &source_path, Value::Null, rev(&detached))
        .await;
    let remaining = job.plan(rev(&removed)).await;
    assert_eq!(
        op_by_id(&remaining, receiver)["targets"]["chains"],
        chain(1)
    );
}
