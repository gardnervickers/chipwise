use chipwise_cam::engine::spec::targets::FACING;

use super::*;

/// Heights a toolpath cannot work with refuse that toolpath with the
/// reason, and resetting them plans it again. Heights it can use are read
/// back resolved, beside what the planned path used.
#[tokio::test]
async fn heights_are_refused_with_a_reason_or_read_back_resolved() {
    let mut registry = NextRegistry::default();
    registry.register(FACING, FacingPlanner);
    let server = App::open_with_registry(None, Some(registry)).unwrap();
    let app = crate::api::router_for(server.clone());
    let (job, snapshot) = create_job(&app, "cube.step", CUBE).await;
    let facing = snapshot["setups"][0]["ops"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["kind"] == FACING)
        .unwrap();
    assert_eq!(facing["status"], "generated", "{facing}");
    let route = format!("{job}/ops/{}", facing["id"].as_str().unwrap());
    let mut rev = snapshot["rev"].as_u64().unwrap();
    let mut edit = async |mut body: Value| {
        body["rev"] = json!(rev);
        let changed = call(&app, "PATCH", &route, body, StatusCode::OK).await;
        rev = changed["rev"].as_u64().unwrap();
        changed["op"].clone()
    };

    let out_of_order = json!({
        "clearance": {"from": "stockTop", "offset": 1},
        "retract": {"from": "stockTop", "offset": 4},
    });
    let refused = edit(json!({"params": {"heights": out_of_order}})).await;
    assert_eq!(refused["status"], "refused", "{refused}");
    assert!(
        refused["reason"]
            .as_str()
            .unwrap()
            .contains("must be at or above retract height"),
        "{refused}"
    );
    let restored = edit(json!({"reset": ["heights"]})).await;
    assert_eq!(restored["status"], "generated", "{restored}");

    let usable = json!({
        "clearance": {"from": "stockTop", "offset": 20},
        "retract": {"from": "stockTop", "offset": 4},
    });
    let planned = edit(json!({"params": {"heights": usable}})).await;
    assert_eq!(planned["status"], "generated", "{planned}");
    let heights = &planned["readouts"]["heights"];
    let level = |height: &str| heights[height]["z"].as_f64().unwrap();
    let stock_top = heights["levels"]["stockTop"].as_f64().unwrap();
    assert!(
        (level("clearance") - stock_top - 20.0).abs() < 1e-3,
        "{heights}"
    );
    assert!(
        (level("retract") - stock_top - 4.0).abs() < 1e-3,
        "{heights}"
    );
    // The stand-in facing links through the standard linker, which keeps
    // its transfers at or above the retract height.
    let lowest_transfer = heights["used"]["retract"]["z"].as_f64();
    assert!(
        lowest_transfer.is_none_or(|z| z >= level("retract") - 1e-3),
        "{heights}"
    );
    assert!(heights["chart"]["rotation"].is_array(), "{heights}");
}
