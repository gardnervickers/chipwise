use super::*;

/// Render a hypothetical PATCH using the same draft reconciliation, native
/// planner and display chords as Apply. Only the planner's geometry cache is shared.
pub(super) async fn preview(
    State(app): State<Arc<App>>,
    Path((id, op_id)): Path<(String, String)>,
    headers: HeaderMap,
    JsonInput(mut patch): JsonInput<Value>,
) -> Result<Response, ApiError> {
    let rev = expected(&headers, &mut patch)?.ok_or_else(|| {
        ApiError::new(
            StatusCode::PRECONDITION_REQUIRED,
            "Supply the job revision for this preview",
        )
    })?;
    if !patch.is_object() {
        return Err(ApiError::invalid("Expected an operation edit"));
    }
    let job = app.find(&id)?;
    let (baseline, mut draft, part, planner) = {
        let state = job.lock()?;
        check_rev(&state, Some(rev))?;
        let baseline = state.require_plan()?;
        if !baseline.job.operations.iter().any(|op| op.id == op_id)
            || state.draft.is_deleted(&op_id)
        {
            return Err(ApiError::new(StatusCode::NOT_FOUND, "Unknown operation"));
        }
        let part = state
            .part
            .clone()
            .ok_or_else(|| ApiError::invalid("No analyzed STEP"))?;
        (baseline, state.draft.clone(), part, state.planner()?)
    };
    draft
        .edit("edit", Some(&op_id), &patch, Some(&baseline), &part)
        .map_err(|reason| {
            ApiError::invalid(
                presentation::DiagnosticLabels::new(Some(&draft), Some(&baseline)).text(&reason),
            )
        })?;
    let admission = app.comparison_permit().await;
    check_rev(&*job.lock()?, Some(rev))?;
    let permit = admission?;
    let request = Arc::new(());
    let active = Arc::downgrade(&request);
    let session = job.clone();
    let bytes = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let current = || {
            if active.strong_count() == 0 {
                return Err(ApiError::new(StatusCode::REQUEST_TIMEOUT, "Preview request ended"));
            }
            check_rev(&*session.lock()?, Some(rev))
        };
        current()?;
        let input = draft.prepare(&part).map_err(ApiError::invalid)?;
        let key = serde_json::to_value(&input).map_err(ApiError::internal)?;
        let plan = if session.lock()?.matches_input(&key) {
            baseline.clone()
        } else {
            let mut engine = planner.lock().map_err(ApiError::internal)?;
            Arc::new(engine.plan_preview(&part, input).map_err(ApiError::invalid)?)
        };
        current()?;
        draft.reconcile(&plan);
        let summary = presentation::plan_motion_summary(&plan);
        let baseline_seconds = if Arc::ptr_eq(&baseline, &plan) {
            summary.get(&op_id).map_or(0., |motion| motion.seconds())
        } else {
            presentation::plan_motion_summary(&baseline).get(&op_id).map_or(0., |motion| motion.seconds())
        };
        let proposed = presentation::snapshot(
            &id, rev, &draft, Some(&part), Some(&plan), &summary, None, false, None,
        );
        let op = proposed["setups"]
            .as_array().into_iter().flatten()
            .flat_map(|setup| setup["ops"].as_array().into_iter().flatten())
            .find(|op| op["id"] == op_id)
            .ok_or_else(|| ApiError::invalid("Edited operation is absent from the proposed plan"))?;
        let n = op["n"].as_u64().ok_or_else(|| ApiError::internal("Missing operation number"))?;
        let paths = geometry::preview_toolpaths(&plan, &proposed, n).map_err(ApiError::invalid)?;
        let library = chipwise_cam::effective_tool_library(&plan.job).map_err(ApiError::invalid)?;
        let tools: Vec<_> = library["tools"]
            .as_array().into_iter().flatten()
            .map(presentation::tool_view).collect();
        current()?;
        let response = json!({
            "rev": rev, "opId": op_id, "op": op,
            "baselineSeconds": baseline_seconds,
            "proposedSeconds": op["timeSeconds"],
            "job": proposed, "toolpaths": paths, "tools": tools
        });
        serde_json::to_vec(&response).map(Bytes::from).map_err(ApiError::internal)
    }).await.map_err(ApiError::internal)?;
    drop(request);
    check_rev(&*job.lock()?, Some(rev))?;
    Ok(([(header::CONTENT_TYPE, "application/json")], bytes?).into_response())
}
