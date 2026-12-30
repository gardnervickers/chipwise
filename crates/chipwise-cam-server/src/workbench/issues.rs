//! Issues: readiness blockers, planner refusals and verification findings as
//! one list. Each issue has a severity (`blocks-post`, `warn` or `info`), a
//! plain title and what to do (`detail`), the setup and toolpath it belongs
//! to, a target the workbench can select, where it is on the part when known,
//! one-click `fixes` (command batches for `POST /commands`) and whether the
//! operator may accept it. An issue that only follows from another names it
//! in `causedBy`, so the list says which to fix first. See `present` for the
//! wording rules.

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
    let job = app.find_job(&id).await?;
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
            "diagnostic": blocker["diagnostic"],
            "text": blocker["text"],
            "target": blocker["target"],
            "fix": blocker["fix"],
            "at": problem.map_or(Value::Null, |p| at(p)),
            "code": problem.map(|p| &p["code"]),
            "machinePart": problem.map(|p| &p["machinePart"]),
            "reason": problem.map(|p| &p["reason"]),
            "finding": problem.map(|p| &p["finding"]),
            "causedByFinding": problem.map(|p| &p["causedByFinding"]),
            "workholdingFindings": blocker["workholdingFindings"],
            "overhangMm": blocker["overhangMm"],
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
                "finding": op["refusal"]["finding"],
                "code": op["refusal"]["findingCode"],
                "text": format!("{}: {}", op["name"].as_str().unwrap_or("Toolpath"),
                    op["refusal"]["title"].as_str().unwrap_or("No toolpath")),
                "target": {"op": op["id"], "setup": setup["id"]},
                "at": Value::Null,
                "acceptable": false,
            }));
        }
    }
    // What the program leaves undone (switched-off or missing toolpaths) is
    // a warning, and coverage worth knowing that leaves nothing undone
    // (toolpaths the vise holds above the part's bottom) a note: one summary
    // per counted cause, read from the counts, not the readiness lines.
    let unfinished = crate::presentation::UNFINISHED.map(|cause| (cause, "warn"));
    let noted = crate::presentation::COVERAGE_NOTES.map(|cause| (cause, "info"));
    for (cause, severity) in unfinished.into_iter().chain(noted) {
        let Some(count) = snapshot["readiness"]["coverage"][cause]
            .as_u64()
            .filter(|count| *count > 0)
        else {
            continue;
        };
        out.push(json!({
            "id": format!("coverage:{cause}"),
            "severity": severity,
            "source": "coverage",
            "cause": cause,
            "count": count,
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
        // That no toolpath names a feature is not an issue, and neither is
        // stock left on the part: the stock view shows it. A leftover the
        // planner raises as a warning names a defect and stays.
        if crate::presentation::unlisted_feature_note(note)
            || note["kind"] == "left" && note["severity"] != "warning"
        {
            continue;
        }
        let diagnostic = &note["diagnostic"];
        let evidence = &diagnostic["findingEvidence"];
        let location = &diagnostic["at"];
        let point = if location["frame"] == "setup" && location["xyz"].is_array() {
            json!({"setup":note["target"]["setup"], "xyz":location["xyz"]})
        } else {
            Value::Null
        };
        out.push(json!({
            "id": format!("note:{}", out.len()),
            "severity": if note["severity"] == "warning" { "warn" } else { "info" },
            "source": "plan",
            "kind": note["kind"],
            "text": note["text"],
            "reason": note["reason"],
            "fix": note["fix"],
            "detail": note["detail"],
            "count": note["count"],
            "targets": note["targets"],
            "target": note["target"],
            "workholdingFindings": note["workholdingFindings"],
            "overhangMm": note["overhangMm"],
            "coolantCause": note["coolantCause"],
            "diagnostic": note["diagnostic"],
            "cause": note["cause"],
            "at": point,
            "finding": evidence["id"],
            "code": evidence["code"],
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
            "status": problem["contactStatus"],
            "machinePart": problem["machinePart"],
            "reason": problem["reason"],
            "finding": problem["finding"],
            "causedByFinding": problem["causedByFinding"],
            "coolantCause": problem["coolantCause"],
            "text": problem["text"],
            // The faces a stock-left row is about are outlined on the part.
            "target": {"problem": pid, "op": problem["op"], "setup": problem["setup"],
                "faces": problem["faces"]},
            "at": at(problem),
            "accepted": problem["accepted"] == true,
            "acceptable": problem["accepted"] != true && output::can_accept(problem),
            "accept": problem["regionFingerprint"].as_str()
                .or_else(|| problem["finding"].as_str())
                .map_or_else(|| json!(pid), |key| json!(key)),
        }));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_workholding_evidence_reaches_issues() {
        let finding = chipwise_finding::Finding {
            setup: Some("top".into()),
            observed: Some(2.),
            limit: Some(8.),
            ..chipwise_finding::Finding::new(
                chipwise_finding::code::SUPPORT_PERCENT,
                chipwise_finding::Class::Inconclusive,
                chipwise_finding::Severity::Warning,
            )
        };
        let snapshot = json!({
            "setups":[{"id":"top","name":"Top"}],
            "readiness":{"notes":[{
                "kind":"workholding_adequacy_warning","severity":"warning",
                "text":"Review the setup","target":{"setup":"top"},
                "workholdingFindings":[finding],
            }]},
        });
        let issues = collect(&snapshot, None);
        let [issue] = issues.as_slice() else {
            panic!("{issues:?}");
        };
        assert_eq!(issue["setup"]["id"], "top");
        assert_eq!(issue["severity"], "warn");
        assert_eq!(issue["acceptable"], false);
        assert_eq!(issue["workholdingFindings"], json!([finding]));
        assert!(issue["detail"].as_str().unwrap().contains("only 2%"));
    }

    #[test]
    fn unresolved_stock_clearance_is_a_distinct_verification_note() {
        let snapshot = json!({
            "setups":[{"id":"top","name":"Top","ops":[{"id":"face","name":"Face"}]}],
            "readiness":{"state":"ready","blockers":[]},
        });
        let verification = json!({"problems":[{
            "id":1, "code":"replay.stock_uncertain", "kind":"limit", "contactStatus":"unresolved",
            "severity":"note", "op":"face", "setup":"top",
            "text":"Continuous stock clearance unresolved on move 23 (work limit)"
        }]});
        let issues = collect(&snapshot, Some(&verification));
        let [row] = issues.as_slice() else {
            panic!("{issues:?}")
        };
        assert_eq!(row["title"], "Stock clearance unresolved");
        assert_eq!(row["severity"], "info");
        assert_eq!(row["status"], "unresolved");
        assert_eq!(row["acceptable"], true);
        assert!(row["detail"].as_str().unwrap().contains("work limit"));
    }

    #[test]
    fn grouped_stock_clearance_keeps_the_move_scope_in_the_issue_list() {
        let snapshot = json!({
            "setups":[{"id":"top","name":"Top","ops":[{"id":"face","name":"Face"}]}],
            "readiness":{"state":"ready","blockers":[]},
        });
        let detail = "36 moves with recorded unresolved shank clearance across 3 separate runs. First is move 23 (possible boundary contact)";
        let verification = json!({"problems":[
            {"id":1, "code":"replay.stock_uncertain", "kind":"limit", "contactStatus":"unresolved",
             "severity":"note", "op":"face", "setup":"top", "text":detail},
            {"id":2, "code":"post.blend_unchecked", "kind":"limit", "severity":"warning",
             "op":"face", "setup":"top", "text":"Controller corner blending is unchecked"}
        ]});
        let issues = collect(&snapshot, Some(&verification));
        assert_eq!(issues.len(), 2);
        let row = issues
            .iter()
            .find(|row| row["code"] == "replay.stock_uncertain")
            .unwrap();
        assert_eq!(row["title"], "Stock clearance unresolved");
        assert_eq!(row["detail"], format!("{detail}."));
        assert_eq!(row["status"], "unresolved");
        assert_eq!(row["op"]["id"], "face");
        assert_eq!(row["target"]["problem"], 1);
    }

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

    /// From #152: a finding that only follows from another names the row
    /// that one is listed in, wherever that row came from.
    #[test]
    fn a_consequence_names_the_issue_to_fix_first() {
        let snapshot = json!({
            // The toolpath that could not be lowered is a readiness blocker.
            "readiness": {"blockers": [
                {"kind":"limit","text":"Face cannot run","target":{"problem":1,"setup":"top","op":"a"}},
            ]},
            "setups": [{"id":"top","ops":[{"id":"a","name":"Face"},{"id":"b","name":"Slot"}]}],
        });
        let verification = json!({"problems": [
            {"id":1,"severity":"error","kind":"limit","code":"lower.invalid_toolpath",
             "text":"Face cannot run","setup":"top","op":"a","finding":"why-a"},
            {"id":2,"severity":"error","kind":"rapid_into_stock","code":"replay.rapid_into_stock",
             "text":"Cutter contacts stock during a rapid","setup":"top","op":"b",
             "xyz":[1.0,2.0,3.0],"finding":"rapid-b","causedByFinding":"why-a"},
            {"id":3,"severity":"error","kind":"gouge","code":"replay.gouge",
             "text":"Cutter removes material inside the part","setup":"top","op":"b",
             "finding":"gouge-b"},
        ]});
        let issues = collect(&snapshot, Some(&verification));
        let by_id = |id: &str| {
            issues
                .iter()
                .find(|issue| issue["id"] == id)
                .unwrap_or_else(|| panic!("no {id} in {issues:#?}"))
        };
        assert_eq!(by_id("problem:2")["causedBy"], "blocker:0");
        assert!(by_id("blocker:0").get("causedBy").is_none());
        assert!(by_id("problem:3").get("causedBy").is_none());
        // Only the link is shown; the ids behind it stay inside.
        for issue in &issues {
            assert!(issue.get("findings").is_none(), "{issue}");
            assert!(issue.get("causedByFinding").is_none(), "{issue}");
        }

        // A cause that is not in the list is not named.
        let mut alone = verification.clone();
        alone["problems"].as_array_mut().unwrap().remove(0);
        let issues = collect(
            &json!({"readiness":{"blockers":[]},"setups":[]}),
            Some(&alone),
        );
        assert!(issues.iter().all(|issue| issue.get("causedBy").is_none()));
    }

    /// A thread the replay finds not cut is a note that carries the hole's
    /// faces. It is not a warning: the hole may be meant plain.
    #[test]
    fn a_thread_that_was_not_cut_is_a_note_with_the_holes_faces() {
        let snapshot = json!({
            "readiness": {"state":"ready","blockers":[],"unfinished":[]},
            "setups": [{"id":"top","name":"Top","ops":[]}],
        });
        let verification = json!({"problems":[
            {"id":1,"severity":"note","kind":"left","code":"replay.thread_not_cut","source":"threads",
             "text":"M5×0.8 hole is not threaded","setup":"top","op":null,"xyz":[10.0, 10.0, -1.0],
             "faces":["face-7"],"count":1},
        ]});
        let issues = collect(&snapshot, Some(&verification));
        let [issue] = issues.as_slice() else {
            panic!("{issues:#?}");
        };
        assert_eq!(issue["severity"], "info");
        assert_eq!(issue["title"], "M5×0.8 hole is not threaded");
        assert_eq!(issue["target"]["faces"], json!(["face-7"]));
        assert_eq!(issue["at"]["xyz"], json!([10.0, 10.0, -1.0]));
    }

    #[test]
    fn the_fallback_machine_is_the_default_machine() {
        assert_eq!(
            present::DEFAULT_MACHINE,
            chipwise_cam::cutting::DEFAULT_MACHINE
        );
    }

    /// What the program leaves undone is read from the typed coverage
    /// counts, whatever the readiness lines say. Stock left, counted or as
    /// a plan note, and features no toolpath names are not listed; a
    /// leftover the planner raises as a warning names a defect and is.
    #[test]
    fn lists_what_the_program_leaves_undone_by_its_counts() {
        let snapshot = json!({
            "readiness": {"state":"incomplete","blockers":[],
                "unfinished":["7 places with material left", "Reworded"],
                "coverage":{"leftOut":2,"switchedOff":0,"materialLeft":7,
                    "viseStopped":0,"featuresWithoutCut":3},
                "notes":[{"kind":"left","severity":"note","text":"Stock left on a wall","target":{"op":"a"}},
                         {"kind":"left","severity":"note","text":"Corner round","radiusMm":2.0,"target":{"op":"a"}},
                         {"kind":"left","severity":"warning","text":"Clamp keeps the tool off","target":{"op":"a","fixture":"f"}},
                         {"kind":"left","text":"Listed below","target":{"problem":4}},
                         {"kind":"fillet","count":3,"text":"3 fillet notes","targets":[{"feature":"fillets:1"}]}]},
            "setups": [],
        });
        let verification = json!({"problems":[
            {"id":4,"severity":"warning","kind":"left","text":"Drilled hole 1 is not drilled through","setup":"top"},
        ]});
        let issues = collect(&snapshot, Some(&verification));
        let ids: Vec<_> = issues.iter().map(|i| i["id"].as_str().unwrap()).collect();
        assert_eq!(
            ids,
            ["coverage:leftOut", "note:1", "problem:4"],
            "{issues:#?}"
        );
        assert_eq!(issues[0]["severity"], "warn");
        assert_eq!(issues[0]["cause"], "leftOut");
        assert_eq!(issues[0]["count"], 2);
        assert_eq!(issues[0]["title"], "2 toolpaths not in the program");
        assert!(
            issues
                .iter()
                .all(|issue| !issue["text"].as_str().unwrap().contains("material")),
            "{issues:#?}"
        );

        // Nothing switched off or left out: no summary, however many
        // places keep stock.
        let mut done = snapshot.clone();
        done["readiness"]["coverage"]["leftOut"] = json!(0);
        let issues = collect(&done, Some(&verification));
        assert!(
            issues.iter().all(|issue| issue["source"] != "coverage"),
            "{issues:#?}"
        );
    }

    /// A toolpath the vise holds above the part's bottom is a note, not a
    /// warning. That no toolpath names a feature is not listed at all: the
    /// replay lists the features that keep stock.
    #[test]
    fn a_vise_hold_up_is_a_note_and_an_unnamed_feature_is_not_listed() {
        let snapshot = json!({
            "readiness": {"state":"ready","blockers":[],"unfinished":[],
                "coverage":{"viseStopped":1,"featuresWithoutCut":4},
                "notes":[{"kind":"vise","count":1,
                    "text":"Mill outside profile: stops at Z-7.0, above the vise jaws. The lowest 6.0 mm of the part is left for another setup.",
                    "target":{"op":"op-4","name":"Mill outside profile"},
                    "targets":[{"op":"op-4","name":"Mill outside profile"}]},
                    {"kind":"fillet","count":4,"text":"4 fillet notes",
                    "detail":"General roughing targets this area. No verified operation explicitly targets the feature.",
                    "targets":[{"feature":"fillets:1"}]}]},
            "setups": [{"id":"top","name":"Top","ops":[{"id":"op-4","n":4,"name":"Mill outside profile"}]}],
        });
        let issues = collect(&snapshot, Some(&json!({"problems":[]})));
        let titles: Vec<_> = issues
            .iter()
            .map(|i| i["title"].as_str().unwrap())
            .collect();
        assert_eq!(titles, ["Stops at Z-7, above the vise jaws"], "{issues:#?}");
        assert!(
            issues.iter().all(|issue| issue["severity"] == "info"),
            "{issues:#?}"
        );
        assert_eq!(issues[0]["op"]["id"], "op-4");
        let warnings = issues
            .iter()
            .filter(|issue| issue["severity"] == "warn")
            .count();
        assert_eq!(warnings, 0);
    }
}
