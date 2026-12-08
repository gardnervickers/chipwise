//! Issues: readiness blockers, planner refusals and verification findings as
//! one list. Each issue has a severity (`blocks-post`, `warn` or `info`), a
//! plain title and what to do (`detail`), the setup and toolpath it belongs
//! to, a target the workbench can select, where it is on the part when known,
//! one-click `fixes` (command batches for `POST /commands`) and whether the
//! operator may accept it. See `present` for the wording rules.

#[path = "issues/present.rs"]
mod present;
pub(crate) use present::round_numbers;

use std::{collections::BTreeSet, sync::Arc};

use axum::{
    Json,
    extract::{Path, State},
};
use serde_json::{Value, json};

use crate::{ApiError, output, sessions::App};

pub(super) async fn issues(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let job = app.find(&id)?;
    let state = job.lock()?;
    let snapshot = state.snapshot(&id);
    let verification = state
        .verification
        .as_ref()
        .map(output::verification_response);
    Ok(Json(json!({
        "rev": state.rev,
        "verified": verification.as_ref().is_some_and(|v| v["current"] == true),
        "issues": collect(&snapshot, verification.as_ref()),
    })))
}

fn severity(problem: &Value) -> &'static str {
    match problem["severity"].as_str() {
        Some("error") => "blocks-post",
        Some("warning") => "warn",
        _ => "info",
    }
}

pub(crate) fn collect(snapshot: &Value, verification: Option<&Value>) -> Vec<Value> {
    present::present(&present::Job::new(snapshot), gather(snapshot, verification))
}

/// The raw rows, before wording and merging.
fn gather(snapshot: &Value, verification: Option<&Value>) -> Vec<Value> {
    let mut out = Vec::new();
    let mut covered = BTreeSet::new();
    let problems: Vec<&Value> = verification
        .and_then(|v| v["problems"].as_array())
        .into_iter()
        .flatten()
        .collect();
    let at = |problem: &Value| {
        if problem["xyz"].is_array() {
            json!({"setup":problem["setup"], "xyz":problem["xyz"]})
        } else {
            Value::Null
        }
    };
    for blocker in snapshot["readiness"]["blockers"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let problem = blocker["target"]["problem"].as_u64().and_then(|pid| {
            covered.insert(pid);
            problems.iter().find(|p| p["id"].as_u64() == Some(pid))
        });
        out.push(json!({
            "id": format!("blocker:{}", out.len()),
            "severity": "blocks-post",
            "source": "readiness",
            "kind": blocker["kind"],
            "text": blocker["text"],
            "target": blocker["target"],
            "fix": blocker["fix"],
            "at": problem.map_or(Value::Null, |p| at(p)),
            "code": problem.map(|p| &p["code"]),
            "machinePart": problem.map(|p| &p["machinePart"]),
            "reason": problem.map(|p| &p["reason"]),
            "acceptable": false,
        }));
    }
    for setup in snapshot["setups"].as_array().into_iter().flatten() {
        for op in setup["ops"].as_array().into_iter().flatten() {
            if op["enabled"] == false || !op["refusal"].is_object() {
                continue;
            }
            out.push(json!({
                "id": format!("refusal:{}", op["id"].as_str().unwrap_or_default()),
                "severity": "warn",
                "source": "planner",
                "text": format!("{}: {}", op["name"].as_str().unwrap_or("Toolpath"),
                    op["refusal"]["title"].as_str().unwrap_or("No toolpath")),
                "target": {"op": op["id"], "setup": setup["id"]},
                "at": Value::Null,
                "acceptable": false,
            }));
        }
    }
    // What the program leaves undone (material left, switched-off or missing
    // toolpaths): the same lines the setup sheet reports as incomplete.
    for (index, text) in snapshot["readiness"]["unfinished"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .enumerate()
    {
        out.push(json!({
            "id": format!("unfinished:{index}"),
            "severity": "warn",
            "source": "coverage",
            "text": text,
            "target": Value::Null,
            "at": Value::Null,
            "acceptable": false,
        }));
    }
    for note in snapshot["readiness"]["notes"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let problem = note["target"]["problem"].as_u64();
        if problem.is_some_and(|pid| problems.iter().any(|p| p["id"].as_u64() == Some(pid))) {
            continue;
        }
        out.push(json!({
            "id": format!("note:{}", out.len()),
            "severity": if note["severity"] == "warning" { "warn" } else { "info" },
            "source": "plan",
            "kind": note["kind"],
            "text": note["text"],
            "detail": note["detail"],
            "count": note["count"],
            "targets": note["targets"],
            "target": note["target"],
            "at": Value::Null,
            "acceptable": false,
        }));
    }
    for problem in problems {
        let Some(pid) = problem["id"].as_u64() else {
            continue;
        };
        if covered.contains(&pid) {
            continue;
        }
        out.push(json!({
            "id": format!("problem:{pid}"),
            "severity": severity(problem),
            "source": "verification",
            "kind": problem["kind"],
            "code": problem["code"],
            "machinePart": problem["machinePart"],
            "reason": problem["reason"],
            "text": problem["text"],
            "target": {"problem": pid, "op": problem["op"], "setup": problem["setup"]},
            "at": at(problem),
            "accepted": problem["accepted"] == true,
            "acceptable": problem["accepted"] != true && output::can_accept(problem),
            "accept": problem["regionFingerprint"].as_str().map_or_else(|| json!(pid), |f| json!(f)),
        }));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_list_without_repeating_blocked_problems() {
        let snapshot = json!({
            "readiness": {"blockers": [{"text":"Resolve the flip","target":{"problem":3,"setup":"bottom"}}]},
            "setups": [{"id":"top","ops":[
                {"id":"a","name":"Pocket","refusal":{"title":"Tool too long"}},
                {"id":"b","name":"Off","enabled":false,"refusal":{"title":"Ignored"}},
            ]}],
        });
        let verification = json!({"problems": [
            {"id":1,"severity":"note","kind":"left","text":"Corner","setup":"top","op":"a","xyz":[1.0,2.0,3.0]},
            {"id":2,"severity":"warning","kind":"gouge","text":"Gouge","setup":"top","op":"a"},
            {"id":3,"severity":"error","kind":"stock","text":"Flip","setup":"bottom","xyz":[0.0,0.0,0.0]},
        ]});
        let issues = collect(&snapshot, Some(&verification));
        let ids: Vec<_> = issues.iter().map(|i| i["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["blocker:0", "refusal:a", "problem:2", "problem:1"]);
        assert_eq!(issues[0]["at"]["setup"], "bottom");
        assert_eq!(issues[2]["severity"], "warn");
        assert_eq!(issues[2]["acceptable"], false);
        assert_eq!(issues[3]["acceptable"], true);
        assert_eq!(issues[3]["at"]["xyz"], json!([1.0, 2.0, 3.0]));
    }

    #[test]
    fn the_fallback_machine_is_the_default_machine() {
        assert_eq!(
            present::DEFAULT_MACHINE,
            chipwise_cam::cutting::DEFAULT_MACHINE
        );
    }

    #[test]
    fn lists_what_the_program_leaves_undone() {
        let snapshot = json!({
            "readiness": {"state":"incomplete","blockers":[],
                "unfinished":["2 features have no toolpath"],
                "notes":[{"kind":"left","text":"Stock left on a wall","target":{"op":"a"}},
                         {"kind":"left","text":"Listed below","target":{"problem":4}}]},
            "setups": [],
        });
        let verification = json!({"problems":[{"id":4,"severity":"warning","kind":"left","text":"Left","setup":"top"}]});
        let issues = collect(&snapshot, Some(&verification));
        let ids: Vec<_> = issues.iter().map(|i| i["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["unfinished:0", "problem:4", "note:1"]);
        assert_eq!(issues[0]["severity"], "warn");
    }
}
