use chipwise_cam::spec::{adaptive, targets};

use crate::common::*;

fn roughing(job: &Value) -> &Value {
    ops(job)
        .find(|op| op["name"] == "Rough stock")
        .expect("default roughing operation")
}

#[tokio::test]
async fn adaptive_wavefront_is_the_one_roughing_toolpath() {
    let manifest = get("/api/manifest").await;
    let kinds = manifest["toolpathKinds"].as_array().unwrap();
    let roughing: Vec<_> = kinds
        .iter()
        .filter(|kind| kind["nativeKind"] == targets::ROUGHING)
        .collect();
    assert_eq!(roughing.len(), 1, "{roughing:?}");
    let kind = roughing[0];
    assert_eq!(kind["id"], adaptive::KIND, "{kind}");
    assert_eq!(kind["name"], adaptive::LABEL, "{kind}");
    assert_eq!(kind["picker"]["name"], adaptive::LABEL, "{kind}");
    assert_eq!(kind["picker"]["maturity"], "stable", "{kind}");
    for former in adaptive::FORMER_KINDS {
        assert!(kinds.iter().all(|kind| kind["id"] != *former), "{former}");
    }
    // Its strategy is fixed, so it is not a setting anyone sees.
    for field in kind["schema"]["fields"].as_array().unwrap() {
        if field["key"] == "strategy" {
            assert_eq!(field["tier"], "hidden", "{field}");
        }
    }
}

#[tokio::test]
async fn default_roughing_is_adaptive_wavefront_and_posts() {
    let job = Job::sample("mold").await;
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
    if !cfg!(feature = "prepared-native") {
        assert_eq!(rough["status"], "refused", "{rough}");
        assert!(
            rough["reason"]
                .as_str()
                .is_some_and(|reason| reason.contains(adaptive::UNAVAILABLE)),
            "{rough}"
        );
        return;
    }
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

#[tokio::test]
async fn an_old_3d_roughing_pocket_job_loads_plans_and_posts_as_adaptive_wavefront() {
    let job = Job::sample("mold").await;
    let initial = job.plan(1).await;
    let id = roughing(&initial)["id"].as_str().unwrap().to_owned();
    // A job saved by an earlier build: 3D roughing with its pocket strategy.
    let mut saved = get(&job.path("/file")).await;
    saved["ops"][&id]["kind"] = json!("rough3d");
    saved["ops"][&id]["params"]["strategy"] = json!("pocket");
    let restored = job.edit("PUT", "/file", saved, rev(&initial)).await;
    let plan = job.plan(rev(&restored)).await;
    let rough = op_by_id(&plan, &id);
    assert_eq!(rough["kind"], adaptive::KIND, "{rough}");
    assert_eq!(rough["name"], "Rough stock", "{rough}");
    // The old strategy is ignored, not kept as an edit.
    assert_ne!(rough["params"]["strategy"]["value"], "pocket", "{rough}");
    assert_ne!(rough["params"]["strategy"]["source"], "user", "{rough}");
    // It saves again as Adaptive Wavefront, without the old strategy.
    let saved = get(&job.path("/file")).await;
    assert_eq!(saved["ops"][&id]["kind"], adaptive::KIND);
    assert!(saved["ops"][&id]["params"].get("strategy").is_none());
    if cfg!(feature = "prepared-native") {
        assert_eq!(rough["status"], "generated", "{rough}");
        let posted =
            json_request("POST", &job.path("/post"), json!({}), None, StatusCode::OK).await;
        assert!(
            posted["sections"]
                .as_array()
                .unwrap()
                .iter()
                .any(|section| section["op"] == id),
            "{posted}"
        );
    }
}

#[tokio::test]
async fn former_roughing_kinds_are_added_as_adaptive_wavefront() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let setup = initial["setups"][0]["id"].clone();
    let mut revision = rev(&initial);
    for kind in adaptive::FORMER_KINDS {
        let added = job
            .edit(
                "POST",
                "/ops",
                json!({"kind": kind, "setup": setup, "params": {"strategy": "pocket"}}),
                revision,
            )
            .await;
        revision = rev(&added);
        assert_eq!(
            added["op"]["kind"],
            adaptive::KIND,
            "{kind}: {}",
            added["op"]
        );
        assert!(
            added["op"]["name"]
                .as_str()
                .is_some_and(|name| name.starts_with(adaptive::LABEL)),
            "{kind}: {}",
            added["op"]
        );
        let strategy = &added["op"]["params"]["strategy"];
        assert_ne!(strategy["value"], "pocket", "{kind}: {strategy}");
        assert_ne!(strategy["source"], "user", "{kind}: {strategy}");
    }
}

#[tokio::test]
async fn indexed_roughing_reports_that_adaptive_wavefront_cannot_yet() {
    let job = Job::sample("bracket").await;
    let initial = job.plan(1).await;
    let id = roughing(&initial)["id"].as_str().unwrap().to_owned();
    let machine = job
        .edit(
            "PATCH",
            "/settings",
            json!({"machine":{"profileId":"xyza-table"}}),
            rev(&initial),
        )
        .await;
    let indexed = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({"orientation":{"kind":"tool_axis","axis":[0,-1,0]}}),
            rev(&machine),
        )
        .await;
    let plan = job.plan(rev(&indexed)).await;
    let rough = op_by_id(&plan, &id);
    assert_eq!(rough["status"], "refused", "{rough}");
    let expected = if cfg!(feature = "prepared-native") {
        "Adaptive Wavefront does not rough at an indexed tool orientation yet."
    } else {
        adaptive::UNAVAILABLE
    };
    assert!(
        rough["reason"]
            .as_str()
            .is_some_and(|reason| reason.contains(expected)),
        "{rough}"
    );
}
