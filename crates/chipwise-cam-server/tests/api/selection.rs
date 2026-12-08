use crate::common::*;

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
