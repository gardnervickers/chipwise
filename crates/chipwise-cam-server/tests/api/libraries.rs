use axum::http::{Request, header};
use chipwise_cam::spec::settings::{HOLDING_TABS, TAB_PLACEMENT, TAB_PLANE, TABS};
use tower::ServiceExt;

use crate::common::*;

// The kind ids and setting keys /api/operation-kinds serves, one sorted
// line each, for the workbench literal tests and the config.rs ratchet. A
// label, default or schema change leaves it alone, and branches that add
// different settings merge into the regenerated file.
#[tokio::test]
async fn operation_kinds_match_the_workbench_fixture() {
    let response = get("/api/operation-kinds").await;
    let mut lines = std::collections::BTreeSet::new();
    for kind in response.as_array().unwrap() {
        lines.insert(format!("kind {}", kind["id"].as_str().unwrap()));
        if let Some(native) = kind["nativeKind"].as_str() {
            lines.insert(format!("native {native}"));
        }
        for field in kind["schema"]["fields"].as_array().unwrap() {
            let key = field["key"].as_str().unwrap();
            lines.insert(format!("setting {key}"));
            if let Some(native) = field["native"].as_str() {
                // Only top-level names belong to the setting literal guard.
                if HOLDING_TABS[1..].iter().any(|member| member.client == key) {
                    lines.insert(format!("member {}.{native}", TABS.native));
                } else {
                    lines.insert(format!("setting {native}"));
                }
            }
        }
    }
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/operation-kind-names.txt");
    let actual: String = lines.iter().map(|line| format!("{line}\n")).collect();
    if std::env::var("UPDATE_GOLDEN").as_deref() == Ok("1") {
        std::fs::write(&path, &actual).unwrap();
    }
    let expected = std::fs::read_to_string(&path).unwrap();
    assert!(
        actual == expected,
        "operation kind names changed; diff against {}",
        path.display()
    );

    let manifest = get("/api/manifest").await;
    let planes: Vec<_> = manifest["toolpathKinds"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|kind| {
            kind["schema"]["fields"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|field| field["key"] == TAB_PLANE.client)
                .map(move |field| (&kind["id"], field))
        })
        .collect();
    assert_eq!(planes.len(), 1);
    let (kind, plane) = planes[0];
    assert_eq!(kind, "contour");
    assert_eq!(plane["step"], "geometry");
    assert_eq!(plane["type"], "choice");
    assert_eq!(plane["default"], "bottom");
    assert_eq!(plane["native"], "plane");
    assert_eq!(
        plane["choices"],
        json!([{"value":"bottom","label":"Stock bottom"},{"value":"center","label":"Stock center"}])
    );
    assert_eq!(
        plane["visibleWhen"],
        json!({"key":"holdingTabs","truthy":true})
    );
    assert_eq!(plane["help"]["figure"], "bridgePlane");
    let contour = manifest["toolpathKinds"]
        .as_array()
        .unwrap()
        .iter()
        .find(|kind| kind["id"] == "contour")
        .unwrap();
    let placement = contour["schema"]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|field| field["key"] == TAB_PLACEMENT.client)
        .unwrap();
    assert_eq!(
        placement["choices"],
        json!([{"value":"auto","label":"Number of tabs"},{"value":"spacing","label":"By distance"},{"value":"positions","label":"At positions"}])
    );
}

#[tokio::test]
async fn flat_opening_controls_live_with_geometry() {
    let manifest = get("/api/manifest").await;
    let flat = manifest["toolpathKinds"]
        .as_array()
        .unwrap()
        .iter()
        .find(|kind| kind["id"] == "flatFinish")
        .unwrap();
    let fields = flat["schema"]["fields"].as_array().unwrap();
    let field = |key: &str| fields.iter().find(|field| field["key"] == key).unwrap();
    let mode = field("openingMode");
    assert_eq!(mode["family"], "geometry");
    assert_eq!(mode["step"], "geometry");
    assert_eq!(mode["editable"], true);
    assert_eq!(mode["default"], "overhang");
    let width = field("cutOverHoles");
    assert_eq!(width["family"], "geometry");
    assert_eq!(width["step"], "geometry");
    assert_eq!(width["editable"], true);
    assert_eq!(
        width["visibleWhen"],
        json!({"key":"openingMode","in":["over","overAndInto"]})
    );
}

#[tokio::test]
async fn barrel_catalog_edits_derive_taper_diameter() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let added = job
        .edit(
            "PUT",
            "/tools/taper-barrel",
            json!({
                "name":"Taper barrel","type":"barrel_mill","tip_diameter":4.,"taper_angle":12.,
                "flutes":3,"flute_length":8.,"overall_length":55.,"shank_diameter":8.,
                "stickout":25.,"holder_diameter":20.,"holder_length":30.,
                "barrel":{"form":"taper","profile_radius":50.,"contact_zone_length":5.}
            }),
            rev(&initial),
        )
        .await;
    assert_eq!(added["toolId"], "taper-barrel");
    let tool = added["job"]["toolLibrary"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["id"] == "taper-barrel")
        .unwrap();
    assert_eq!(tool["kind"], "barrel");
    assert!(tool["diameter"].as_f64().is_some_and(|d| d > 4.));
    assert_eq!(tool["barrel"]["profile_radius"], 50.);
    assert_eq!(tool["barrel"]["contact_zone_length"], 5.);
}

#[tokio::test]
async fn job_tool_library_edits_are_persistent_and_reach_the_planner() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let tool_id = "long-5";
    let path = "/tools/long-5";
    let added = job
        .edit(
            "PUT",
            path,
            json!({
                "name":"Long 5 mm end mill","type":"end_mill","diameter":5,
                "flutes":3,"flute_length":25,"overall_length":75,
                "shank_diameter":6,"stickout":35,"holder_diameter":20,"holder_length":35
            }),
            rev(&initial),
        )
        .await;
    assert_eq!(added["toolId"], tool_id);
    let find_tool = |snapshot: &Value, id: &str| {
        snapshot["toolLibrary"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["id"] == id)
            .unwrap()
            .clone()
    };
    let tool = find_tool(&added["job"], tool_id);
    assert_eq!(tool["diameter"], 5.);
    assert_eq!(tool["fluteLength"], 25.);
    assert!(
        added["job"]["settings"]["tools"]["allowed"]
            .as_array()
            .unwrap()
            .contains(&json!(tool_id))
    );

    let finish = ops(&added["job"])
        .find(|op| op["kind"] == "flatFinish")
        .unwrap();
    let changed = job
        .edit(
            "PATCH",
            &format!("/ops/{}", finish["id"].as_str().unwrap()),
            json!({
                "enabled":true, "toolId":tool_id
            }),
            rev(&added),
        )
        .await;
    let planned = job.plan(rev(&changed)).await;
    let finish = op_by_id(&planned, finish["id"].as_str().unwrap());
    assert_floor_generated(finish);
    assert_eq!(finish["toolId"], tool_id);
    assert_eq!(finish["toolNumber"], tool["number"]);

    let edited = job
        .edit(
            "PUT",
            path,
            json!({"flute_length":26,"holder_length":40}),
            rev(&changed),
        )
        .await;
    assert_eq!(find_tool(&edited["job"], tool_id)["holder_length"], 40.);
    let duplicate = job
        .edit(
            "PUT",
            "/tools/long-5-copy",
            json!({"copyFrom":tool_id}),
            rev(&edited),
        )
        .await;
    let copy = find_tool(&duplicate["job"], "long-5-copy");
    assert_eq!(copy["name"], "Long 5 mm end mill copy");
    assert_eq!(copy["fluteLength"], 26.);
    assert_ne!(copy["number"], tool["number"]);
    let saved = get(&job.path("/file")).await;
    let rows = saved["engine"]["tool_library"]["tools"].as_array().unwrap();
    assert!(
        rows.iter()
            .any(|tool| tool["id"] == "long-5-copy" && tool["holder_length"] == 40.)
    );

    json_request(
        "PUT",
        &job.path(path),
        json!({"overall_length":10}),
        Some(rev(&duplicate)),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert_eq!(rev(&get(&job.route).await), rev(&duplicate));
}

#[tokio::test]
async fn libraries_assets_and_local_host_are_available() {
    for library in ["materials", "machines", "tools", "posts"] {
        let records = get(&format!("/api/{library}")).await;
        let records = records.as_array().unwrap();
        assert!(!records.is_empty(), "{library}");
        assert!(
            records
                .iter()
                .all(|record| record["id"].is_string() && record["name"].is_string())
        );
    }
    let machines = get("/api/machines").await;
    let machines = machines.as_array().unwrap();
    let mill = machines
        .iter()
        .find(|machine| machine["id"] == "generic-mill")
        .unwrap();
    assert_eq!(mill["rpmMin"], 300.);
    assert_eq!(mill["travelX"], 600.);
    assert_eq!(mill["travelY"], 400.);
    assert_eq!(mill["travelZ"], 400.);
    for id in ["compact-er11-router", "bt30-carousel-vmc"] {
        assert!(machines.iter().any(|machine| machine["id"] == id));
    }
    assert!(
        !machines
            .iter()
            .any(|machine| machine["id"] == "generic-vmc-linuxcnc")
    );
    let tools = get("/api/tools").await;
    assert!(tools.as_array().unwrap().iter().any(|tool| {
        tool["id"] == "em6-2fl" && tool["flutes"] == 2 && tool["holder_length"] == 35.
    }));
    let posts = get("/api/posts").await;
    let linuxcnc = posts
        .as_array()
        .unwrap()
        .iter()
        .find(|post| post["id"] == "linuxcnc")
        .unwrap();
    assert_eq!(linuxcnc["ext"], ".ngc");
    assert!(linuxcnc["optionsSchema"].is_object());
    // The root opens the workbench, and the Lab serves its own modules.
    let root = request("GET", "/", "text/html", Body::empty(), None).await;
    assert_eq!(root.status(), StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(root.headers()["location"], "/wb/");
    for path in [
        "/lab/",
        "/lab/main.js",
        "/lab/lib/api.js",
        "/lab/lib/viewport.js",
        "/workbench/vendor/three.module.min.js",
        "/workbench/vendor/LICENSE",
    ] {
        let response = request("GET", path, "text/html", Body::empty(), None).await;
        response_bytes(response, StatusCode::OK).await;
    }
    for path in ["/index.html", "/app.js", "/views.js"] {
        let response = request("GET", path, "text/html", Body::empty(), None).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
    }
    let response = app()
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/posts")
                .header(header::HOST, "other.test")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn shop_assignment_restores_geometry_after_catalog_deletion_and_undo() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let op = facing(&initial)["id"].as_str().unwrap();
    let original = facing(&initial)["toolId"].clone();
    let id = format!("test-{}", uuid::Uuid::new_v4());
    let store = format!("/api/shop/tools/{id}");
    let body = json!({
        "name":"Snapshot cutter","type":"end_mill","diameter":8,"flutes":3,
        "flute_length":12,"overall_length":45,"shank_diameter":8,"stickout":17,
        "holder_diameter":16,"holder_length":30,
    });
    let created = json_request("POST", &store, body, None, StatusCode::OK).await;
    let row = created["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == id)
        .unwrap();
    let selection = json!({"shopTool":id,"shopSnapshot":row["projection"]});
    let route = format!("/ops/{op}");
    let result = job
        .edit("PATCH", &route, selection.clone(), rev(&initial))
        .await;
    let local = result["op"]["toolId"].as_str().unwrap();
    assert_ne!(local, id);
    let file = get(&job.path("/file")).await;

    json_request(
        "DELETE",
        &format!("{store}?version={}", row["version"].as_str().unwrap()),
        Value::Null,
        None,
        StatusCode::OK,
    )
    .await;
    json_request(
        "PATCH",
        &job.path(&route),
        selection,
        Some(rev(&result)),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;

    let undone = json_request(
        "POST",
        "/api/undo",
        json!({"jobId":job.id}),
        Some(rev(&result)),
        StatusCode::OK,
    )
    .await;
    assert_eq!(op_by_id(&undone["job"], op)["toolId"], original);
    let redone = json_request(
        "POST",
        "/api/redo",
        json!({"jobId":job.id}),
        Some(rev(&undone)),
        StatusCode::OK,
    )
    .await;
    assert_eq!(op_by_id(&redone["job"], op)["toolId"], local);

    let restored = job.edit("PUT", "/file", file, rev(&redone)).await;
    let snapshot = job.plan(rev(&restored)).await;
    assert_eq!(op_by_id(&snapshot, op)["toolId"], local);
    let copy = snapshot["toolLibrary"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["id"] == local)
        .unwrap();
    assert_eq!(copy["shopToolId"], id);
    assert_eq!(copy["diameter"].as_f64(), Some(8.));
    assert_eq!(copy["recipe"], row["projection"]["recipe"]);
}
