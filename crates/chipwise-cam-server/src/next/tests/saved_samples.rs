//! Saved default sample jobs reopen with the plan the workbench showed and
//! post from the CLI as the workbench would (#99), in the same order (#104).

use super::*;

fn plan_statuses(snapshot: &Value) -> Vec<(String, String, String)> {
    snapshot["setups"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|setup| setup["ops"].as_array().unwrap())
        .map(|op| {
            (
                op["id"].as_str().unwrap().to_owned(),
                op["name"].as_str().unwrap_or_default().to_owned(),
                op["status"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect()
}

/// Save the default job, reopen the saved file and post it from the CLI reader.
async fn reopen_and_post(filename: &str, step: &[u8], deadline: Duration) {
    let app = crate::api::router(None).unwrap();
    let job = submit_step(&app, filename, step, None).await;
    let opened = wait_for_plan_with_deadline(&app, &job, deadline).await;
    let saved = call(
        &app,
        "GET",
        &format!("{job}/file"),
        Value::Null,
        StatusCode::OK,
    )
    .await;

    let job = submit_step(&app, filename, step, Some(&saved)).await;
    let reopened = wait_for_plan_with_deadline(&app, &job, deadline).await;
    assert_eq!(
        plan_statuses(&reopened),
        plan_statuses(&opened),
        "{filename}: the reopened job plans or orders differently"
    );

    let part = chipwise_cam::analyse_step(step).unwrap();
    let bytes = serde_json::to_vec(&saved).unwrap();
    let posted = crate::post_job_file_for_part(&part, filename, &bytes, None)
        .unwrap_or_else(|error| panic!("{filename}: {error}"));
    assert!(!posted.files.is_empty(), "{filename}");
}

/// The round trip itself. What a switched-off finish and a floor rest need
/// from it is tested in the draft and in chipwise-cam's saved_job tests.
#[tokio::test(flavor = "multi_thread")]
async fn a_saved_default_cube_reopens_and_posts_unchanged() {
    reopen_and_post("cube.step", CUBE, Duration::from_secs(60)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn saved_default_samples_reopen_and_post_unchanged() {
    for (filename, step) in [
        (
            "mold.step",
            include_bytes!("../../../../../cam/samples/mold.step").as_slice(),
        ),
        (
            "manifold.step",
            include_bytes!("../../../../../cam/samples/manifold.step").as_slice(),
        ),
    ] {
        reopen_and_post(filename, step, Duration::from_secs(1800)).await;
    }
}
