use super::*;

#[tokio::test]
async fn flat_finish_edits_share_depth_and_engagement_limits_with_planning() {
    let recognized = App::open_with_registry(None, Some(NextRegistry::default())).unwrap();
    let recognized = super::super::super::router_for(recognized);
    let (job, _) = create_job(&recognized, "bracket.step", BRACKET).await;
    let mut draft = call(
        &recognized,
        "GET",
        &format!("{job}/file"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let mut id = None;
    // Use the top flat on the raw blank to reproduce the persona's pre-skim.
    for op in draft["engine"]["operations"].as_array_mut().unwrap() {
        if id.is_none() && op["setup"] == "top" && op["kind"] == "flat_finish" {
            id = op["id"].as_str().map(str::to_owned);
        }
        disable_by_hand(op);
    }
    let id = id.unwrap();
    let app = super::super::super::router(None).unwrap();
    let (job, initial) = upload(&app, "bracket.step", BRACKET, Some(&draft)).await;
    let edit = format!("{job}/ops/{id}");
    for (params, cap) in [
        (json!({"stepdown":0.9}), "0.60"),
        (json!({"stepover":12.0}), "11.88"),
    ] {
        let result = call(
            &app,
            "PATCH",
            &edit,
            json!({"rev":initial["rev"],"toolId":"em12","params":params}),
            StatusCode::UNPROCESSABLE_ENTITY,
        )
        .await;
        assert!(result["error"].as_str().unwrap().contains(cap), "{result}");
    }
    let depth = call(
        &app,
        "PATCH",
        &edit,
        json!({"rev":initial["rev"],"enabled":true,"toolId":"em12",
            "params":{"stepdown":0.6,"stepover":5.0,"leaveFloors":0.2,
                "pattern":"parallel"}}),
        StatusCode::OK,
    )
    .await;
    let op = &depth["op"];
    assert_eq!(op["params"]["openingMode"]["value"], "overhang");
    assert_eq!(op["params"]["cutOverHoles"]["value"], 12.0);
    assert_eq!(op["params"]["stepdown"]["max"], 0.6, "{op}");
    // The raw top skin is more than the floor finish takes but within what
    // the cutter can: it plans, and the stepdown carries the warning.
    assert_eq!(op["status"], "generated", "{op}");
    assert_ne!(op["params"]["stepdown"]["valid"], false, "{op}");
    let message = op["params"]["stepdown"]["warning"].as_str().unwrap();
    assert!(
        message.contains("0.80 mm") && message.contains("0.70 mm"),
        "{message}"
    );

    let width = call(
        &app,
        "PATCH",
        &edit,
        json!({"rev":depth["rev"],"params":{"leaveFloors":0.5}}),
        StatusCode::OK,
    )
    .await;
    let op = &width["op"];
    assert_ne!(op["params"]["stepover"]["valid"], false, "{op}");
    let message = op["params"]["stepover"]["warning"].as_str().unwrap();
    assert!(
        message.contains("flank contact")
            && message.contains('°')
            && !message.contains("cutter width"),
        "{message}"
    );

    // Profiles supplied through the API may set just a bridge width.
    // Switching back to rim overhang keeps that number dormant.
    let mut rev = width["rev"].clone();
    for (params, mode, limit) in [
        (json!({"cutOverHoles":17.}), "over", 17.),
        (json!({"openingMode":"overhang"}), "overhang", 17.),
        (json!({"openingMode":"over"}), "over", 17.),
        (json!({"cutOverHoles":0.}), "over", 0.),
    ] {
        let edited = call(
            &app,
            "PATCH",
            &edit,
            json!({"rev":rev,"params":params}),
            StatusCode::OK,
        )
        .await;
        rev = edited["rev"].clone();
        let op = &edited["op"];
        assert_eq!(op["params"]["openingMode"]["value"], mode);
        assert_eq!(op["params"]["cutOverHoles"]["value"], limit);
        for group in op["geometryGroups"].as_array().unwrap() {
            assert_eq!(
                group["editableKeys"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|key| key == "cutOverHoles"),
                mode == "over"
            );
        }
    }
}
