//! step2cam: a STEP part's recognised features -> camlib toolpaths and G-code, with no Python and
//! no server, so that it can run in a browser.
//!
//! specify-core's analysis and mesh -> [`plan::plan`] -> [`job::jobs`] -> [`post::post`].
pub mod job;
pub mod plan;
pub mod post;
pub mod modal;
pub mod runtime;
pub mod fixtures;
pub mod manual_geometry;
pub mod cache;
pub mod motion_feed;
#[cfg(feature="provisional-streaming")]
pub mod progress;
#[cfg(feature="provisional-streaming")]
pub mod simulation;

#[cfg(all(feature="wasm-threads",target_arch="wasm32"))]
pub use wasm_bindgen_rayon::init_thread_pool;

use serde_json::{Value, json};
use wasm_bindgen::prelude::*;

fn post_all(plan: &Value, library: &Value, machine: &post::Machine, programs: &mut Vec<Value>, log: &mut Vec<String>) -> Result<(), post::Failure> {
    let (jobs, notes) = job::jobs(plan, library)?;
    log.extend(notes);
    for job in jobs {
        log.extend(job.notes.iter().map(|n| format!("note: {n}")));
        let program = post::post(&job.manifest.to_string(), machine.clone()).map_err(|f| post::Failure {
            message: format!("setup {}: {}", job.setup, f.message),
            ..f
        })?;
        if program.uncertain > 0 {
            log.push(format!("note: setup {}: camlib's stock-contact check could not clear {} motions", job.setup, program.uncertain));
        }
        programs.push(json!({"setup": job.setup, "nc": program.nc, "operations": program.operations, "motions": program.motions}));
    }
    Ok(())
}

/// Takes an operation named as job::jobs names them (`top-2-roughing`) out of the plan.
fn remove_operation(plan: &mut Value, id: &str) -> Option<Value> {
    let mut parts = id.splitn(3, '-');
    let (setup_id, number) = (parts.next()?, parts.next()?.parse::<usize>().ok()?);
    let setup = plan["setups"].as_array_mut()?.iter_mut().find(|s| s["id"] == setup_id)?;
    let ops = setup["operations"].as_array_mut()?;
    (number >= 1 && number <= ops.len()).then(|| ops.remove(number - 1))
}

/// Everything the page draws, from specify-core's analysis and mesh and a tool library. An
/// operation camlib refuses is left out with a warning, so the rest of the part can still be
/// seen; a part that plans but cannot post at all still comes back, with `post_error`.
pub fn process(analysis: &Value, mesh: &Value, library: &Value) -> Result<Value, String> {
    let mut plan = plan::plan(analysis, Some(mesh), &plan::Options::default())?;
    let machine: post::Machine = serde_json::from_value(library.get("machine").cloned().unwrap_or(Value::Null)).map_err(|e| format!("tool library machine: {e}"))?;
    let (mut programs, mut log, mut post_error) = (vec![], vec![], None);
    loop {
        programs.clear();
        log.clear();
        let Err(failure) = post_all(&plan, library, &machine, &mut programs, &mut log) else {
            break;
        };
        let removed = failure.operation.as_deref().and_then(|id| remove_operation(&mut plan, id));
        let (Some(operation), Some(removed)) = (failure.operation, removed) else {
            post_error = Some(failure.message);
            break;
        };
        // Nothing is covered by roughing that does not run.
        if operation.ends_with("-roughing") {
            let covered = plan["covered_by_roughing"].as_array_mut().map(std::mem::take).unwrap_or_default();
            if let Some(skipped) = plan["skipped"].as_array_mut() {
                skipped.extend(covered.into_iter().map(|id| json!({"feature": id, "reason": "no operation of its own, and roughing was refused"})));
            }
        }
        let brief: String = failure.message.chars().take(160).collect();
        // Its features say why they were not cut.
        if let Some(skipped) = plan["skipped"].as_array_mut() {
            for feature in removed["features"].as_array().into_iter().flatten() {
                skipped.push(json!({"feature": feature, "reason": format!("left out: {brief}")}));
            }
        }
        if let Some(warnings) = plan["warnings"].as_array_mut() {
            warnings.push(json!(format!("{operation} left out: {brief}")));
        }
    }
    // The page has the mesh already; the plan's copy of it is not needed.
    for setup in plan["setups"].as_array_mut().into_iter().flatten() {
        for op in setup["operations"].as_array_mut().into_iter().flatten() {
            if let Some(o) = op.as_object_mut() {
                o.remove("positions");
                o.remove("indices");
            }
        }
    }
    Ok(json!({"plan": plan, "programs": programs, "log": log, "post_error": post_error}))
}

/// For the browser: JSON strings in, a JSON string out.
#[wasm_bindgen(js_name = process)]
pub fn process_json(analysis: &str, mesh: &str, library: &str) -> Result<String, JsError> {
    let parse = |text: &str| serde_json::from_str::<Value>(text).map_err(|e| JsError::new(&e.to_string()));
    let (analysis, mesh, library) = (parse(analysis)?, parse(mesh)?, parse(library)?);
    let out = process(&analysis, &mesh, &library).map_err(|e| JsError::new(&e))?;
    Ok(out.to_string())
}

/// Immutable incremental browser API. The legacy `process` export above is
/// retained only for imported parity fixtures and does not drive project edits.
#[wasm_bindgen(js_name = create_job)]
pub fn create_job_json(analysis: &str, mesh: &str, library: &str, context: Option<String>) -> Result<String, JsError> {
    let parse = |text: &str| serde_json::from_str::<Value>(text).map_err(|e|JsError::new(&e.to_string()));
    runtime::create_job(&parse(analysis)?,&parse(mesh)?,&parse(library)?,&parse(context.as_deref().unwrap_or("{}"))?)
        .map(|out|out.to_string()).map_err(|e|JsError::new(&e))
}

#[wasm_bindgen(js_name = run_task)]
pub fn run_task_json(task: &str) -> Result<String, JsError> {
    let value = serde_json::from_str(task).map_err(|e|JsError::new(&format!("task JSON: {e}")))?;
    runtime::run_task(&value).map(|out|out.to_string()).map_err(|e|JsError::new(&e))
}

#[wasm_bindgen(js_name = finish_job)]
pub fn finish_job_json(job: &str, results: &str) -> Result<String, JsError> {
    let job = serde_json::from_str(job).map_err(|e|JsError::new(&format!("job JSON: {e}")))?;
    let results: Vec<Value> = serde_json::from_str(results).map_err(|e|JsError::new(&format!("results JSON: {e}")))?;
    runtime::finish_job(&job,&results).map(|out|out.to_string()).map_err(|e|JsError::new(&e))
}

#[wasm_bindgen(js_name = verify_motion)]
pub fn verify_motion_json(task: &str, motion: &str) -> Result<String, JsError> {
    let task = serde_json::from_str(task).map_err(|e|JsError::new(&format!("task JSON: {e}")))?;
    let motion = serde_json::from_str(motion).map_err(|e|JsError::new(&format!("motion JSON: {e}")))?;
    runtime::verify_motion(&task,&motion).map(|out|out.to_string()).map_err(|e|JsError::new(&e))
}

/// Pure calculator dispatch, exposed in the same browser engine as planning so
/// frozen cross-language parity is checked on the actual WASM implementation.
#[wasm_bindgen(js_name = feeds_operation)]
pub fn feeds_operation_json(kind:&str,input:&str)->Result<String,JsError> {
    let input=serde_json::from_str(input).map_err(|error|JsError::new(&format!("feeds input JSON: {error}")))?;
    Ok(chipwise_feeds::dispatch(kind,&input).to_string())
}

/// Optional cache identity. A build without an injected immutable build ID
/// remains fully usable for generation, but cannot issue cache reuse keys.
#[wasm_bindgen(js_name = engine_identity)]
pub fn engine_identity_json()->String {cache::engine_identity().to_string()}

#[wasm_bindgen(js_name = task_cache_key)]
pub fn task_cache_key_json(task:&str)->Result<String,JsError> {
    let task=serde_json::from_str(task).map_err(|error|JsError::new(&format!("cache task JSON: {error}")))?;
    cache::task_cache_key(&task).map_err(|error|JsError::new(&error))
}

#[wasm_bindgen(js_name = reuse_task)]
pub fn reuse_task_json(old_task:&str,old_result:&str,new_task:&str)->Result<String,JsError> {
    let parse=|text:&str|serde_json::from_str::<Value>(text).map_err(|error|JsError::new(&format!("cache JSON: {error}")));
    cache::reuse_task(&parse(old_task)?,&parse(old_result)?,&parse(new_task)?).map(|result|result.to_string()).map_err(|error|JsError::new(&error))
}

#[cfg(feature="wasm-threads")]
#[wasm_bindgen(js_name=configure_preflight_workers)]
pub fn configure_preflight_workers_json(workers:u32)->Result<(),JsError> {
    camlib::roughing::configure_preflight_workers(workers as usize).map_err(|error|JsError::new(&error))
}

#[cfg(feature="wasm-threads")]
#[wasm_bindgen(js_name=reset_preflight_metrics)]
pub fn reset_preflight_metrics_json()->Result<(),JsError> {
    camlib::roughing::reset_preflight_metrics().map_err(|error|JsError::new(&error))
}

#[cfg(feature="wasm-threads")]
#[wasm_bindgen(js_name=preflight_metrics)]
pub fn preflight_metrics_json()->Result<String,JsError> {
    serde_json::to_string(&camlib::roughing::preflight_metrics()).map_err(|error|JsError::new(&error.to_string()))
}
