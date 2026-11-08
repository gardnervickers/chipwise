//! Reuse a complete, checked setup only when all of its modeled inputs match.
//! Transport request/project revisions may change; geometry, stock, pose, tool
//! assemblies, cutting data, fixture scenes, checker budgets and engine identity
//! may not. Integrity hashes detect accidental/stale payload changes in trusted
//! browser workers; they are not authentication of an adversarial browser host.
use crate::{modal, post, runtime};
use serde_json::{Value, json};
use std::collections::BTreeSet;

fn hex_digest(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}
fn source_hash(value: &Value) -> Result<String, String> {
    let hash = value.as_str().ok_or("cache requires a source SHA-256")?;
    let hash = hash.strip_prefix("sha256:").unwrap_or(hash);
    if !hex_digest(hash) {
        return Err("cache requires a complete source SHA-256".into());
    }
    Ok(hash.to_ascii_lowercase())
}
fn object<'a>(value: &'a Value, label: &str) -> Result<&'a serde_json::Map<String, Value>, String> {
    value
        .as_object()
        .ok_or_else(|| format!("cache {label} must be an object"))
}
fn array<'a>(value: &'a Value, label: &str) -> Result<&'a Vec<Value>, String> {
    value
        .as_array()
        .ok_or_else(|| format!("cache {label} must be an array"))
}
fn id(value: &Value) -> Result<&str, String> {
    value["id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or_else(|| "cache operation requires a nonempty id".into())
}
fn zero(value: &Value) -> bool {
    value.as_u64() == Some(0)
}

pub fn engine_identity() -> Value {
    json!({"buildId":option_env!("CHIPWISE_ENGINE_BUILD_ID"),"variant":option_env!("CHIPWISE_ENGINE_VARIANT").unwrap_or(if cfg!(feature="wasm-threads"){"threaded"}else{"single"}),
        "apiVersion":runtime::API_VERSION,"engineVersion":env!("CARGO_PKG_VERSION")})
}

fn engine_build_id() -> Result<&'static str, String> {
    option_env!("CHIPWISE_ENGINE_BUILD_ID")
        .filter(|build| hex_digest(build))
        .ok_or_else(|| "cache disabled: compiled engine build identity is unavailable".into())
}

fn validate_inputs(task: &Value) -> Result<(), String> {
    runtime::validate_task(task)?;
    if task["stamp"]["engineBuildId"].as_str() != Some(engine_build_id()?)
        || task["stamp"]["apiVersion"] != runtime::API_VERSION
        || task["stamp"]["engineVersion"] != env!("CARGO_PKG_VERSION")
    {
        return Err("cache task does not belong to this compiled engine".into());
    }
    if source_hash(&task["stamp"]["sourceHash"])?
        != source_hash(&task["sourceBinding"]["source_sha256"])?
    {
        return Err("cache source stamp differs from the extracted source binding".into());
    }
    object(&task["sourceBinding"], "source binding")?;
    if task["sourceBinding"]["part"].is_null() {
        return Err("cache requires an explicit selected source part".into());
    }
    if !task["planningFingerprint"].as_str().is_some_and(hex_digest)
        || task["preparationComplete"] != true
    {
        return Err("cache requires the exact complete setup preparation fingerprint".into());
    }
    if task["independentStock"] != true || !array(&task["dependsOn"], "dependencies")?.is_empty() {
        return Err("cache supports self-contained setup stock snapshots only".into());
    }
    let manifest: camlib::stream::StreamManifest = serde_json::from_value(task["manifest"].clone())
        .map_err(|error| format!("cache manifest: {error}"))?;
    manifest.validate()?;
    let machine: post::Machine = serde_json::from_value(task["machine"].clone())
        .map_err(|error| format!("cache machine: {error}"))?;
    machine.validate()?;
    let requested = array(&task["requestedOperations"], "requested operations")?;
    if requested.is_empty() || requested.len() != manifest.operations.len() {
        return Err("cache requested operation set differs from its stock chain".into());
    }
    let mut unique = BTreeSet::new();
    for (requested, operation) in requested.iter().zip(&manifest.operations) {
        let id = id(requested)?;
        if !unique.insert(id)
            || id != operation.id()
            || requested["setup"] != task["setup"]
            || requested["status"] != "queued"
        {
            return Err("cache operation order/identity differs from its stock chain".into());
        }
    }
    Ok(())
}

/// All task fields other than the request stamp and its integrity hash remain
/// part of this key. Actual loaded WASM/bindings hashes additionally namespace
/// the browser cache; a declared filename or version string is insufficient.
pub fn task_cache_key(task: &Value) -> Result<String, String> {
    validate_inputs(task)?;
    let mut semantic = task.clone();
    let fields = semantic
        .as_object_mut()
        .ok_or("cache task is not an object")?;
    fields.remove("taskFingerprint");
    fields.remove("stamp");
    Ok(runtime::fingerprint(
        &json!({"cacheKeyVersion":1,"engine":engine_identity(),"sourceHash":source_hash(&task["stamp"]["sourceHash"])?,"descriptor":semantic}),
    ))
}

fn validate_complete_result(task: &Value, result: &Value) -> Result<(), String> {
    let mut original = result.clone();
    object(&original, "result")?;
    original
        .as_object_mut()
        .ok_or("cache result is not an object")?
        .remove("resultFingerprint");
    if result["resultFingerprint"].as_str() != Some(&runtime::fingerprint(&original)) {
        return Err("cache result fingerprint differs from its generated content".into());
    }
    if result["version"] != task["version"]
        || result["id"] != task["id"]
        || result["setup"] != task["setup"]
        || result["stamp"] != task["stamp"]
        || result["taskFingerprint"] != task["taskFingerprint"]
    {
        return Err("cache result is not bound to its original task".into());
    }
    if result["status"] != "complete"
        || !result["error"].is_null()
        || !result["obstruction"].is_null()
        || result["export"]["eligible"] != true
        || !array(&result["export"]["blockedReasons"], "export blockers")?.is_empty()
        || result["export"]["dialect"] != "linuxcnc"
        || result["export"]["units"] != "mm"
        || result["log"] != task["log"]
        || result["cuttingData"] != task["cuttingData"]
    {
        return Err("cache requires an unmodified complete successful setup result".into());
    }
    let program = &result["program"];
    object(program, "program")?;
    if program["setup"] != task["setup"]
        || program["stamp"] != task["stamp"]
        || program["taskFingerprint"] != task["taskFingerprint"]
        || !zero(&program["uncertain"])
        || !zero(&program["uncertainMaterialReports"])
    {
        return Err("cache program has stale binding or unresolved checks".into());
    }
    if program["checks"]["motion_readback"] != "passed"
        || program["checks"]["restricted_linuxcnc_modal_readback"] != "passed"
    {
        return Err("cache program lacks the required post readback checks".into());
    }
    let machine: post::Machine =
        serde_json::from_value(task["machine"].clone()).map_err(|error| error.to_string())?;
    let nc = program["nc"]
        .as_str()
        .filter(|nc| !nc.is_empty())
        .ok_or("cache program has no NC")?;
    let (readback, _) = modal::check(nc, &machine)?;
    if program["checks"]["lines_checked"].as_u64() != Some(readback.lines_checked as u64) {
        return Err("cache modal check count differs from its program".into());
    }
    let verification = &program["verification"];
    if !zero(&verification["uncertainMotions"])
        || !zero(&verification["uncertainMaterialReports"])
        || !array(&verification["uncertainReports"], "uncertain reports")?.is_empty()
        || verification["uncertainReportsTruncated"] != false
    {
        return Err("cache cannot reuse incomplete or uncertain verification".into());
    }
    let motions = program["motions"]
        .as_u64()
        .filter(|motions| *motions > 0)
        .ok_or("cache program requires a positive checked motion count")?;
    if verification["clearMotions"].as_u64() != Some(motions) {
        return Err("cache requires every program motion to have a clear check".into());
    }
    let configured_bodies = task["manifest"]["verification"]["scene"]["scene"]["bodies"]
        .as_array()
        .map_or(0, Vec::len);
    if verification["fixtureBodies"].as_u64() != Some(configured_bodies as u64) {
        return Err("cache fixture check scope differs from the immutable scene".into());
    }
    let material = array(&verification["materialReports"], "material reports")?;
    let expected_material = array(
        &task["manifest"]["verification"]["material"],
        "material configuration",
    )?;
    if material.len() != expected_material.len()
        || material.iter().any(|check| {
            check["kind"] != "material"
                || check["report"]["complete"] != true
                || check["report"]["gouge"]["assessment"] != "within_tolerance"
        })
    {
        return Err("cache material checks are incomplete or do not clear target gouging".into());
    }
    let requested = array(&task["requestedOperations"], "requested operations")?;
    let outcomes = array(&result["operationOutcomes"], "operation outcomes")?;
    let ranges = array(&program["operations"], "program operations")?;
    if outcomes.len() != requested.len() || ranges.len() != requested.len() {
        return Err("cache operation result set differs from the whole setup".into());
    }
    let mut completed = 0u64;
    for ((requested, outcome), range) in requested.iter().zip(outcomes).zip(ranges) {
        if id(requested)? != id(outcome)?
            || id(requested)? != id(range)?
            || outcome["setup"] != requested["setup"]
            || outcome["kind"] != requested["kind"]
            || outcome["featureIds"] != requested["featureIds"]
            || outcome["regionIds"] != requested["regionIds"]
            || outcome["status"] != "generated"
            || !outcome["reason"].is_null()
            || !outcome["obstruction"].is_null()
            || !zero(&outcome["uncertain"])
            || !zero(&outcome["uncertainMotions"])
            || !zero(&outcome["uncertainMaterialReports"])
            || !zero(&range["uncertain"])
            || !zero(&range["uncertain_material"])
        {
            return Err("cache operation is missing, partial, uncertain or not bound to its requested intent".into());
        }
        let start = range["start"]
            .as_u64()
            .ok_or("cache motion range has no start")?;
        let end = range["end"]
            .as_u64()
            .ok_or("cache motion range has no end")?;
        if start != completed
            || end < start
            || outcome["motionRange"]["start"] != range["start"]
            || outcome["motionRange"]["end"] != range["end"]
        {
            return Err(
                "cache operation motion ranges do not form the complete ordered stock chain".into(),
            );
        }
        completed = end;
    }
    if completed != motions {
        return Err("cache operation ranges do not cover the entire program".into());
    }
    Ok(())
}

/// Rebind only transport identity after proving exact whole-setup equivalence.
/// No operation, stock stage, geometry check or uncertainty is skipped inside
/// a setup, and no JavaScript caller may supply replacement integrity hashes.
pub fn reuse_task(old_task: &Value, old_result: &Value, new_task: &Value) -> Result<Value, String> {
    let old_key = task_cache_key(old_task)?;
    let new_key = task_cache_key(new_task)?;
    if old_key != new_key {
        return Err("cache candidate has different semantic setup inputs".into());
    }
    validate_complete_result(old_task, old_result)?;
    let mut rebound = old_result.clone();
    for field in ["id", "setup", "stamp", "taskFingerprint"] {
        rebound[field] = new_task[field].clone();
    }
    for field in ["setup", "stamp", "taskFingerprint"] {
        rebound["program"][field] = new_task[field].clone();
    }
    rebound["reuse"] = json!({"kind":"complete_setup","semanticKey":new_key,"sourceTaskFingerprint":old_task["taskFingerprint"],"engine":engine_identity()});
    rebound
        .as_object_mut()
        .ok_or("cache result is not an object")?
        .remove("resultFingerprint");
    rebound["resultFingerprint"] = json!(runtime::fingerprint(&rebound));
    validate_complete_result(new_task, &rebound)?;
    Ok(rebound)
}
