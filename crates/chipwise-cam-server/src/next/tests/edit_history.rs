use chipwise_cam::engine::spec::targets::FACING;

use super::coupon_jobs::{op, ops, verified};
use super::*;

/// A job on the cube with the stand-in facing planner, so each of the many
/// edits below replans in milliseconds. Nothing here depends on a real path.
struct Edited {
    app: Router,
    job: String,
    rev: u64,
}

impl Edited {
    /// Apply one mutation at the current revision, which it advances by one.
    async fn edit(&mut self, method: &str, tail: &str, mut body: Value) -> Value {
        if body.is_null() {
            body = json!({});
        }
        body["rev"] = json!(self.rev);
        let route = format!("{}{tail}", self.job);
        let result = call(&self.app, method, &route, body, StatusCode::OK).await;
        assert_eq!(result["rev"], self.rev + 1, "mutation {method} {tail}");
        assert!(result["changed"].is_object(), "mutation {method} {tail}");
        self.rev += 1;
        result
    }

    /// A mutation the server refuses with this status. The revision stays.
    async fn refused(
        &self,
        method: &str,
        tail: &str,
        mut body: Value,
        rev: u64,
        status: StatusCode,
    ) -> Value {
        body["rev"] = json!(rev);
        call(
            &self.app,
            method,
            &format!("{}{tail}", self.job),
            body,
            status,
        )
        .await
    }

    /// The job once the current revision has planned. Only the last step
    /// waits for verification.
    async fn planned(&self) -> Value {
        timeout(Duration::from_secs(60), async {
            loop {
                let snapshot = call(&self.app, "GET", &self.job, Value::Null, StatusCode::OK).await;
                if snapshot["rev"] == self.rev && snapshot["planning"] == false {
                    return snapshot;
                }
                sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("revision {} did not settle", self.rev))
    }
}

#[tokio::test]
async fn a_batch_can_edit_a_new_copy_atomically_without_guessing_its_id() {
    let mut registry = NextRegistry::default();
    registry.register(FACING, FacingPlanner);
    let server = App::open_with_registry(None, Some(registry)).unwrap();
    let app = crate::api::router_for(server);
    let (job, initial) = create_job(&app, "cube.step", CUBE).await;
    let mut job = Edited { app, job, rev: 1 };
    let source = ops(&initial).find(|op| op["kind"] == FACING).unwrap()["id"].clone();
    let copy = json!({"action":"duplicate","target":source});
    let rename = json!({"action":"edit","targetFrom":0,"body":{"name":"Second pass"}});
    // Invalid or ambiguous references, or a bad final edit, must leave no copy.
    for commands in [
        json!([rename, copy]),
        json!([copy,{"action":"edit","target":source,"targetFrom":0,"body":{"name":"Ambiguous"}}]),
        json!([copy,{"action":"delete","targetFrom":0}]),
        json!([{"action":"edit","target":source,"body":{"name":"Original"}},rename]),
        json!([copy,rename,{"action":"edit","target":source,"body":{"params":{"feed":-1}}}]),
    ] {
        job.refused(
            "POST",
            "/commands",
            json!({"commands":commands}),
            job.rev,
            StatusCode::UNPROCESSABLE_ENTITY,
        )
        .await;
    }
    let result = job
        .edit(
            "POST",
            "/commands",
            json!({"commands":[copy,rename,
        {"action":"edit","target":source,"body":{"name":"First pass"}}]}),
        )
        .await;
    let added = result["op"]["id"].as_str().unwrap();
    let planned = job.planned().await;
    assert_eq!(ops(&planned).count(), ops(&initial).count() + 1);
    assert_eq!(op(&planned, added)["name"], "Second pass");
    assert_eq!(op(&planned, source.as_str().unwrap())["name"], "First pass");
    let id = job.job.rsplit('/').next().unwrap();
    call(
        &job.app,
        "POST",
        "/api/undo",
        json!({"jobId":id, "rev":job.rev}),
        StatusCode::OK,
    )
    .await;
    job.rev += 1;
    let restored = job.planned().await;
    assert_eq!(ops(&restored).count(), ops(&initial).count());
    let id = source.as_str().unwrap();
    assert_eq!(op(&restored, id)["name"], op(&initial, id)["name"]);
}

#[tokio::test]
async fn operation_edits_history_and_file_restore_use_monotonic_revisions() {
    let mut registry = NextRegistry::default();
    registry.register(FACING, FacingPlanner);
    let server = App::open_with_registry(None, Some(registry)).unwrap();
    let app = crate::api::router_for(server.clone());
    let (job, initial) = create_job(&app, "test-cube.step", CUBE).await;
    assert_eq!(initial["rev"], 1);
    assert_eq!(initial["file"]["name"], "test-cube.step");
    assert_eq!(initial["setups"].as_array().unwrap().len(), 1);
    let setup = initial["setups"][0]["id"].as_str().unwrap();
    let original = ops(&initial)
        .find(|op| op["kind"] == FACING)
        .expect("automatic facing operation");
    assert_eq!(original["status"], "generated", "{original}");
    let original = original["id"].as_str().unwrap();
    let id = job.rsplit('/').next().unwrap().to_owned();
    let mut job = Edited { app, job, rev: 1 };

    let added = job
        .edit(
            "POST",
            "/ops",
            json!({"kind": FACING, "setup": setup, "after": original, "targets": {"filter": "allTopFaces"}}),
        )
        .await;
    let proof = added["op"]["id"].as_str().unwrap().to_owned();
    let op_path = format!("/ops/{proof}");
    // An invalid option is refused with its field and changes nothing.
    let refused = job
        .refused(
            "PATCH",
            &op_path,
            json!({"name": "Proof pass", "params": {"feed": -5}}),
            job.rev,
            StatusCode::UNPROCESSABLE_ENTITY,
        )
        .await;
    assert_eq!(refused["details"]["fields"][0]["field"], "feed");
    let before = job.rev;
    job.edit(
        "PATCH",
        &op_path,
        json!({"name": "Proof pass", "enabled": false, "params": {"feed": 500}}),
    )
    .await;
    let snapshot = job.planned().await;
    let pass = op(&snapshot, &proof);
    assert_eq!(pass["name"], "Proof pass");
    assert_eq!(pass["enabled"], false);
    let feed = &pass["params"]["feed"];
    assert_eq!(feed["value"], 500, "{feed}");
    assert_eq!(feed["source"], "override", "{feed}");
    assert!(feed["valid"].is_boolean(), "{feed}");

    // An edit made against an older revision is refused with the current one.
    let stale = job
        .refused(
            "PATCH",
            &op_path,
            json!({"name": "A stale edit"}),
            before,
            StatusCode::CONFLICT,
        )
        .await;
    assert_eq!(stale["details"]["rev"], job.rev);
    assert_eq!(op(&job.planned().await, &proof)["name"], "Proof pass");
    job.edit("PATCH", &op_path, json!({"reset": ["feed"]}))
        .await;
    let snapshot = job.planned().await;
    assert_ne!(
        op(&snapshot, &proof)["params"]["feed"]["source"],
        "override"
    );

    let duplicate = job
        .edit("POST", &format!("{op_path}/duplicate"), json!({}))
        .await;
    let copy = duplicate["op"]["id"].as_str().unwrap().to_owned();
    assert_ne!(copy, proof);
    let snapshot = job.planned().await;
    let mut order: Vec<_> = snapshot["setups"][0]["ops"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["id"].clone())
        .collect();
    assert!(order.len() >= 3, "{order:?}");
    order.reverse();
    job.edit(
        "POST",
        "/ops/reorder",
        json!({"setup": setup, "order": order}),
    )
    .await;
    let snapshot = job.planned().await;
    assert_eq!(snapshot["setups"][0]["ops"][0]["id"], order[0]);
    // A relative move uses the server's current order.
    job.edit(
        "POST",
        "/ops/reorder",
        json!({"setup": setup, "op": order[2], "by": -1}),
    )
    .await;
    let snapshot = job.planned().await;
    let ids: Vec<_> = snapshot["setups"][0]["ops"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["id"].clone())
        .collect();
    let mut expected = order.clone();
    expected.swap(1, 2);
    assert_eq!(ids, expected);
    let gone = job
        .refused(
            "POST",
            "/ops/reorder",
            json!({"setup": setup, "op": "missing", "by": 1}),
            job.rev,
            StatusCode::UNPROCESSABLE_ENTITY,
        )
        .await;
    assert!(gone.to_string().contains("no longer available"), "{gone}");

    let saved = call(
        &job.app,
        "GET",
        &format!("{}/file", job.job),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    job.edit("DELETE", &format!("/ops/{copy}"), Value::Null)
        .await;
    let has_copy = |snapshot: &Value| ops(snapshot).any(|entry| entry["id"] == copy.as_str());
    assert!(!has_copy(&job.planned().await));

    let undo = call(
        &job.app,
        "POST",
        "/api/undo",
        json!({"jobId": id, "rev": job.rev}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(undo["rev"], job.rev + 1);
    assert!(undo["label"].as_str().is_some());
    job.rev += 1;
    assert!(has_copy(&job.planned().await));
    let redo = call(
        &job.app,
        "POST",
        "/api/redo",
        json!({"jobId": id, "rev": job.rev}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(redo["rev"], job.rev + 1);
    job.rev += 1;
    assert!(!has_copy(&job.planned().await));

    job.edit("PUT", "/file", saved).await;
    let restored = job.planned().await;
    assert_eq!(op(&restored, &proof)["name"], "Proof pass");
    assert_eq!(op(&restored, &copy)["enabled"], false);

    let suggested = job
        .edit(
            "POST",
            "/suggest",
            json!({"setup": setup, "keepEdited": true}),
        )
        .await;
    for change in ["added", "removed", "changed"] {
        assert!(suggested["diff"][change].is_array(), "{change}");
    }
    assert_eq!(op(&job.planned().await, &proof)["name"], "Proof pass");

    let add_setup = job
        .edit("POST", "/setups", json!({"side":"bottom","fixture":"vise"}))
        .await;
    assert_eq!(add_setup["setup"]["side"], "bottom");
    let snapshot = job.planned().await;
    assert!(
        snapshot["setups"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["side"] == "bottom")
    );
    let report = verified(&job.app, &job.job, job.rev).await;
    assert!(report["problems"].is_array(), "{report}");
}
