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
    // Its strategy is fixed, so it is not a setting anyone sees.
    for field in kind["schema"]["fields"].as_array().unwrap() {
        if field["key"] == "strategy" {
            assert_eq!(field["tier"], "hidden", "{field}");
        }
    }
}

const POCKET: &[u8] = include_bytes!("../../../../cam/fixtures/coupons/pocket.step");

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
