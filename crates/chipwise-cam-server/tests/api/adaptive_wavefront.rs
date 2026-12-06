use chipwise_cam::spec::{adaptive, targets};

use crate::common::*;

#[tokio::test]
async fn experimental_adaptive_is_preview_only() {
    let manifest = get("/api/manifest").await;
    let kinds = manifest["toolpathKinds"].as_array().unwrap();
    // Wavefront Adaptive and Classic Adaptive are toolpaths of their own, not
    // choices inside 3D roughing's strategy.
    for id in [adaptive::EXPERIMENTAL, adaptive::CLASSIC] {
        let kind = kinds
            .iter()
            .find(|kind| kind["id"] == id)
            .unwrap_or_else(|| panic!("{id} is not a toolpath kind"));
        // Their strategy is fixed, so it is not a setting they show.
        for field in kind["schema"]["fields"].as_array().unwrap() {
            if field["key"] == "strategy" {
                assert_eq!(field["tier"], "hidden", "{field}");
            }
        }
    }
    let strategy = kinds.iter().find(|kind| kind["id"] == "rough3d").unwrap()["schema"]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|field| field["key"] == "strategy")
        .expect("roughing strategy field");
    assert_eq!(strategy["editable"], true);
    assert!(
        !strategy["choices"]
            .as_array()
            .unwrap()
            .iter()
            .any(|choice| {
                choice["value"] == adaptive::EXPERIMENTAL || choice["value"] == adaptive::CLASSIC
            }),
        "{strategy}"
    );

    let job = Job::sample("bracket").await;
    let initial = job.plan(1).await;
    let roughing = ops(&initial)
        .find(|op| op["kind"] == "rough3d" || op["kind"] == targets::ROUGHING)
        .expect("default roughing operation");
    let id = roughing["id"].as_str().unwrap();
    let setup = initial["setups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|setup| {
            setup["ops"]
                .as_array()
                .unwrap()
                .iter()
                .any(|op| op["id"] == id)
        })
        .unwrap()["id"]
        .as_str()
        .unwrap();

    // Start from the blank so this exercises the pinned adapter's established
    // whole-blank contract, with native audit separate from sibling paths.
    let mut commands: Vec<_> = ops(&initial)
        .filter(|op| op["enabled"] == true && op["id"] != id)
        .map(|op| json!({"action":"edit", "target":op["id"], "body":{"enabled":false}}))
        .collect();
    commands.push(json!({
        "action":"edit", "target":id,
        "body":{"enabled":true, "params":{"strategy":adaptive::EXPERIMENTAL}}
    }));
    let update = job
        .edit(
            "POST",
            "/commands",
            json!({"commands":commands}),
            rev(&initial),
        )
        .await;
    let revision = rev(&update);
    let preview = job.plan(revision).await;
    let operation = ops(&preview).find(|op| op["id"] == id).unwrap();
    // It is shown as its own toolpath, not as 3D roughing with a strategy.
    assert_eq!(operation["kind"], adaptive::EXPERIMENTAL, "{operation}");
    assert!(
        preview["readiness"]["blockers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|blocker| {
                blocker["kind"] == "experimental_adaptive_preview"
                    && blocker["text"] == adaptive::EXPERIMENTAL_EXPORT_BLOCKER
            }),
        "{}",
        preview["readiness"]
    );

    if cfg!(feature = "prepared-native") {
        assert_eq!(operation["status"], "generated", "{operation}");
        let paths = get(&job.path(&format!("/toolpaths?setup={setup}&rev={revision}"))).await;
        let path = paths["ops"]
            .as_array()
            .unwrap()
            .iter()
            .find(|path| path["id"] == id)
            .expect("prepared roughing in the native preview");
        assert!(
            path["segments"]
                .as_str()
                .is_some_and(|segments| !segments.is_empty())
        );
        let notes = operation["readouts"]["operationNotes"].as_array().unwrap();
        assert!(
            notes.iter().any(|note| note.as_str().is_some_and(|text| {
                text.starts_with("stock left: ") && text.contains("mm²") && text.contains("part X")
            })),
            "{notes:?}"
        );
        let verification = job.verify(revision).await;
        assert_simulation_available(&verification);
        assert!(
            verification["problems"]
                .as_array()
                .unwrap()
                .iter()
                .any(|problem| {
                    problem["op"] == id
                        && problem["source"] == "adaptiveStockLeft"
                        && problem["areaMm2"].as_f64().is_some_and(|area| area > 0.0)
                        && problem["regionRings"][0]
                            .as_array()
                            .is_some_and(|ring| ring.len() >= 3)
                }),
            "{verification}"
        );
    } else {
        assert_eq!(operation["status"], "refused", "{operation}");
        assert!(
            operation["reason"]
                .as_str()
                .is_some_and(|reason| { reason.contains("planner not available") }),
            "{operation}"
        );
    }

    let response = json_request(
        "POST",
        &job.path("/post"),
        json!({}),
        Some(revision),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert_eq!(response["error"], adaptive::EXPERIMENTAL_EXPORT_BLOCKER);
    assert!(response.get("files").is_none(), "{response}");
}

#[tokio::test]
async fn front_and_classic_adaptive_are_added_as_their_own_toolpaths() {
    let job = Job::sample("bracket").await;
    let initial = job.plan(1).await;
    let setup = initial["setups"][0]["id"].clone();
    let mut revision = rev(&initial);
    for (kind, label) in [
        (adaptive::EXPERIMENTAL, adaptive::EXPERIMENTAL_LABEL),
        (adaptive::CLASSIC, adaptive::CLASSIC_LABEL),
    ] {
        let added = job
            .edit(
                "POST",
                "/ops",
                json!({"kind": kind, "setup": setup}),
                revision,
            )
            .await;
        revision = rev(&added);
        // Shown as that toolpath from the moment it is added, and named
        // for it, not as 3D roughing with a strategy.
        assert_eq!(added["op"]["kind"], kind, "{}", added["op"]);
        assert_eq!(added["op"]["name"], label, "{}", added["op"]);
        // It goes ahead of the roughing the job already had, where there
        // is stock to cut, so it plans a path.
        if cfg!(feature = "prepared-native") {
            assert_eq!(added["op"]["status"], "generated", "{}", added["op"]);
        }
    }
    // Changing one to 3D roughing re-adds it carrying the old strategy as
    // an override. That strategy belongs to no other toolpath and is dropped.
    let changed = job
        .edit(
            "POST",
            "/ops",
            json!({"kind": "rough3d", "setup": setup, "params": {"strategy": adaptive::CLASSIC}}),
            revision,
        )
        .await;
    assert_eq!(changed["op"]["kind"], "rough3d", "{}", changed["op"]);
    let strategy = &changed["op"]["params"]["strategy"];
    assert_ne!(strategy["value"], adaptive::CLASSIC, "{strategy}");
    assert_ne!(*strategy, json!(adaptive::CLASSIC), "{strategy}");
}
