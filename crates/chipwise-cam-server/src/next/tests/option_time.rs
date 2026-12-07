use chipwise_cam::engine::spec::targets::FACING;

use super::*;

/// Each option offered for a pick can be timed on its own: the machine time
/// its toolpaths add, planned on a copy of the job (#91).
#[tokio::test]
async fn an_option_carries_the_time_it_adds_and_timing_changes_nothing() {
    let mut registry = NextRegistry::default();
    registry.register(FACING, FacingPlanner);
    let server = App::open_with_registry(None, Some(registry)).unwrap();
    let app = crate::api::router_for(server.clone());
    let (job, snapshot) = create_job(&app, "cube.step", CUBE).await;
    let rev = snapshot["rev"].as_u64().unwrap();
    let setup = &snapshot["setups"][0];
    let before: Vec<Value> = setup["ops"]
        .as_array()
        .unwrap()
        .iter()
        .map(|op| op["id"].clone())
        .collect();
    let time = |commands: Value, status| {
        let route = format!("{job}/proposals/time");
        let app = &app;
        async move {
            call(
                app,
                "POST",
                &route,
                json!({"rev": rev, "commands": commands}),
                status,
            )
            .await
        }
    };
    let add = json!([{"action":"add", "body":{"kind":"facing", "setup":setup["id"]}}]);
    let timed = time(add.clone(), StatusCode::OK).await;
    assert_eq!(timed["busy"], false, "{timed}");
    // The stand-in facing cuts one 11 mm line at 120 mm/min: 5.5 s, and
    // some more to reach it and leave.
    let seconds = timed["seconds"].as_f64().expect("the option's time");
    assert!((5.5..60.0).contains(&seconds), "{timed}");
    // An option that does not apply has no time.
    let unknown = json!([{"action":"add", "body":{"kind":"facing", "setup":"no-such-setup"}}]);
    assert_eq!(
        time(unknown, StatusCode::OK).await,
        json!({"seconds": null, "busy": false})
    );
    // Timing changed nothing: the job is still at its revision, with the
    // toolpaths it had, and an option for an older revision is refused.
    let after = call(&app, "GET", &job, Value::Null, StatusCode::OK).await;
    assert_eq!(after["rev"], rev);
    let ids: Vec<Value> = after["setups"][0]["ops"]
        .as_array()
        .unwrap()
        .iter()
        .map(|op| op["id"].clone())
        .collect();
    assert_eq!(ids, before);
    call(
        &app,
        "POST",
        &format!("{job}/proposals/time"),
        json!({"rev": rev + 1, "commands": add}),
        StatusCode::CONFLICT,
    )
    .await;
}
