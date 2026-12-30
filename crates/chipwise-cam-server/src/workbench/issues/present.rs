//! Turns the raw issue rows (readiness blockers, planner refusals, plan notes
//! and verification findings) into what a machinist can act on: a short
//! plain-language title, what to do about it, the setup and toolpath it
//! belongs to, duplicates merged, numbers rounded, and one-click fixes where
//! the edit is known.
//!
//! Only `serde_json`, the planner's typed coolant cause, the calculator's
//! typed causes and the readiness coverage wording are used here, so the
//! rules stay easy to test. Coverage summaries, switched-off toolpaths, a
//! cutter that rubs and a slow spindle are read from their typed fields, and
//! rows merge by those, never by their words.

use std::collections::{BTreeMap, BTreeSet};

use chipwise_cam::{CoolantCause, CoolantMissing, coolant_name};
use chipwise_feeds::{Cause, CauseCode};
use chipwise_toolpath::CoolantMode;
use serde_json::{Map, Value, json};

use crate::presentation::ENTRY_ADVICE;

/// The machine profile a 3-axis job falls back to. Matches
/// `chipwise_cam::cutting::DEFAULT_MACHINE`; a test pins the two together.
pub(crate) const DEFAULT_MACHINE: &str = "generic-mill";

/// Names and order of the job's setups and toolpaths, from the snapshot.
pub(crate) struct Job<'a> {
    setups: Vec<(&'a str, &'a str)>,
    ops: BTreeMap<&'a str, Op<'a>>,
    machine: Option<&'a str>,
    /// The machine and material as the libraries name them.
    machine_name: Option<String>,
    material_name: Option<String>,
}

fn library_name(library: &str, id: Option<&str>) -> Option<String> {
    let id = id?;
    let name = rows(&crate::presentation::libraries()[library])
        .find(|row| row["id"] == id)
        .and_then(|row| row["name"].as_str())
        .unwrap_or(id);
    Some(name.to_owned())
}

#[derive(Clone, Copy)]
struct Op<'a> {
    view: &'a Value,
    setup: &'a str,
    n: u64,
}

impl<'a> Op<'a> {
    fn id(self) -> &'a str {
        self.view["id"].as_str().unwrap_or_default()
    }
    fn name(self) -> &'a str {
        self.view["name"].as_str().unwrap_or("Toolpath")
    }
}

impl<'a> Job<'a> {
    pub(crate) fn new(snapshot: &'a Value) -> Self {
        let mut setups = Vec::new();
        let mut ops = BTreeMap::new();
        for setup in rows(&snapshot["setups"]) {
            let id = setup["id"].as_str().unwrap_or_default();
            setups.push((id, setup["name"].as_str().unwrap_or(id)));
            for (k, op) in rows(&setup["ops"]).enumerate() {
                if let Some(op_id) = op["id"].as_str() {
                    ops.insert(
                        op_id,
                        Op {
                            view: op,
                            setup: id,
                            n: op["n"].as_u64().unwrap_or(k as u64 + 1),
                        },
                    );
                }
            }
        }
        Job {
            setups,
            ops,
            machine: snapshot["settings"]["machine"]["profileId"].as_str(),
            machine_name: library_name(
                "machines",
                snapshot["settings"]["machine"]["profileId"].as_str(),
            ),
            material_name: library_name("materials", snapshot["settings"]["material"].as_str()),
        }
    }

    fn op(&self, id: &Value) -> Option<Op<'a>> {
        id.as_str().and_then(|id| self.ops.get(id)).copied()
    }

    fn setup_index(&self, id: &str) -> Option<usize> {
        self.setups.iter().position(|(setup, _)| *setup == id)
    }

    fn setup_name(&self, id: &str) -> Option<&'a str> {
        self.setups
            .iter()
            .find(|(setup, _)| *setup == id)
            .map(|(_, name)| *name)
    }

    fn other_machine_fix(&self) -> Option<Value> {
        let machine = self.machine?;
        (machine != DEFAULT_MACHINE).then(|| {
            json!({"label":"Use the 3-axis mill",
                "commands":[{"action":"settings","body":{"machine":{"profileId":DEFAULT_MACHINE}}}]})
        })
    }
}

fn rows(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn rank(severity: &str) -> u8 {
    match severity {
        "blocks-post" => 0,
        "warn" => 1,
        _ => 2,
    }
}

/// Rewrites every raw row and merges the ones that say the same thing about
/// the same place, worst first, then in setup and toolpath order.
pub(crate) fn present(job: &Job, raw: Vec<Value>) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    for row in raw {
        let issue = rewrite(job, row);
        let key = merge_key(&issue);
        if let Some(existing) = out.iter_mut().find(|other| merge_key(other) == key) {
            absorb(existing, issue);
        } else {
            out.push(issue);
        }
    }
    // A summary that only repeats other rows goes when those rows are there.
    let kinds: BTreeSet<String> = out
        .iter()
        .filter_map(|issue| issue["kind"].as_str().map(str::to_owned))
        .collect();
    out.retain(|issue| {
        !issue["duplicate"]
            .as_str()
            .is_some_and(|kind| kinds.contains(kind))
    });
    // A finding that follows from another names the row that one ended up in.
    let causes: Vec<_> = out
        .iter()
        .map(|issue| {
            issue["causedByFinding"].as_str().and_then(|cause| {
                out.iter()
                    .find(|other| {
                        rows(&other["findings"]).any(|finding| finding.as_str() == Some(cause))
                    })
                    .map(|other| other["id"].clone())
                    .filter(|id| *id != issue["id"])
            })
        })
        .collect();
    for (issue, cause) in out.iter_mut().zip(causes) {
        if let Some(cause) = cause {
            issue["causedBy"] = cause;
        }
    }
    // One coolant the machine or post lacks is one row for every toolpath
    // posted without it.
    for issue in out
        .iter_mut()
        .filter(|issue| issue["coolantOff"].is_object())
    {
        let n = rows(&issue["items"]).count();
        issue["count"] = json!(n);
        issue["detail"] = json!(if n == 1 {
            "That toolpath is posted with the coolant off.".to_owned()
        } else {
            format!("These {n} toolpaths are posted with the coolant off.")
        });
    }
    for issue in &mut out {
        issue["text"] = json!(match issue["detail"].as_str() {
            Some(detail) if !detail.is_empty() => format!(
                "{} {}",
                sentence(issue["title"].as_str().unwrap_or_default()),
                detail
            ),
            _ => issue["title"].as_str().unwrap_or_default().to_owned(),
        });
    }
    let order = |issue: &Value| {
        let setup = issue["setup"]["id"]
            .as_str()
            .and_then(|id| job.setup_index(id))
            // Whole-job rows lead their section.
            .map_or(0, |index| index + 1);
        let op = job.op(&issue["op"]["id"]).map_or(u64::MAX, |op| op.n);
        (
            rank(issue["severity"].as_str().unwrap_or_default()),
            issue["accepted"] == true,
            setup,
            op,
        )
    };
    out.sort_by_key(order);
    for issue in &mut out {
        if let Some(fields) = issue.as_object_mut() {
            for key in [
                "mergeOp",
                "identity",
                "coolantOff",
                "generic",
                "duplicate",
                "findings",
                "causedByFinding",
            ] {
                fields.remove(key);
            }
        }
    }
    out
}

fn sentence(text: &str) -> String {
    let text = text.trim_end();
    if text.ends_with(['.', '!', '?']) {
        text.to_owned()
    } else {
        format!("{text}.")
    }
}

/// Rows merge by what they are, never by their words: a planner refusal and
/// the readiness blocker for the same toolpath are one problem, coolant
/// posted off merges by its typed cause, and otherwise only rows that are
/// the same in everything but their id are one. Two targets, findings or
/// places stay two rows however alike they read.
fn merge_key(issue: &Value) -> (String, String, String) {
    let op = issue["op"]["id"].as_str().unwrap_or_default().to_owned();
    let setup = issue["setup"]["id"].as_str().unwrap_or_default().to_owned();
    let topic = if !op.is_empty() && issue["mergeOp"] == true {
        "op-failure".to_owned()
    } else if issue["coolantCause"].is_object() {
        format!("coolantFallback:{}", issue["coolantCause"])
    } else if issue["coolantOff"].is_object() {
        format!("coolantOff:{}", issue["coolantOff"])
    } else {
        issue["identity"].to_string()
    };
    (op, setup, topic)
}

fn absorb(existing: &mut Value, issue: Value) {
    if rank(issue["severity"].as_str().unwrap_or_default())
        < rank(existing["severity"].as_str().unwrap_or_default())
    {
        existing["severity"] = issue["severity"].clone();
    }
    // A specific explanation beats a generic refusal title.
    if existing["generic"] == true && issue["generic"] != true {
        for key in ["title", "detail", "kind", "source"] {
            existing[key] = issue[key].clone();
        }
        existing["generic"] = json!(false);
    } else if existing["detail"].as_str().is_none_or(str::is_empty) {
        existing["detail"] = issue["detail"].clone();
    }
    if existing["targets"].is_null() && issue["targets"].is_array() {
        existing["targets"] = issue["targets"].clone();
    }
    if existing["at"].is_null() {
        existing["at"] = issue["at"].clone();
    }
    let mut fixes = existing["fixes"].as_array().cloned().unwrap_or_default();
    for fix in rows(&issue["fixes"]) {
        if !fixes.iter().any(|f| f["label"] == fix["label"]) {
            fixes.push(fix.clone());
        }
    }
    existing["fixes"] = json!(fixes);
    let mut items = existing["items"].as_array().cloned().unwrap_or_default();
    for item in rows(&issue["items"]) {
        if !items.iter().any(|i| {
            i["text"] == item["text"] && i["at"] == item["at"] && i["target"] == item["target"]
        }) {
            items.push(item.clone());
        }
    }
    existing["items"] = json!(items);
    let mut findings = existing["findings"].as_array().cloned().unwrap_or_default();
    findings.extend(rows(&issue["findings"]).cloned());
    existing["findings"] = json!(findings);
    existing["acceptable"] = json!(false);
    existing["count"] = json!(
        existing["count"]
            .as_u64()
            .unwrap_or(1)
            .max(issue["count"].as_u64().unwrap_or(1))
    );
}

/// One raw row as a machinist reads it.
fn rewrite(job: &Job, row: Value) -> Value {
    let target = &row["target"];
    let op = job.op(&target["op"]);
    let raw_text = row["text"].as_str().unwrap_or_default();
    let setup_id = op
        .map(|op| op.setup)
        .or_else(|| target["setup"].as_str())
        .or_else(|| row["at"]["setup"].as_str());
    let raw_text = setup_id
        .and_then(|id| raw_text.strip_prefix(&format!("Setup {id}: ")))
        .unwrap_or(raw_text);
    let text = plain(
        raw_text,
        op.map(Op::name),
        setup_id.and_then(|id| job.setup_name(id)),
    );

    let mut issue = Map::new();
    for key in [
        "id",
        "severity",
        "source",
        "kind",
        "target",
        "accepted",
        "acceptable",
        "accept",
        "code",
        "causedByFinding",
        "cause",
    ] {
        if let Some(value) = row.get(key) {
            issue.insert(key.into(), value.clone());
        }
    }
    let mut issue = Value::Object(issue);
    if row["code"] == "replay.stock_uncertain" && row["status"] == "unresolved" {
        issue["status"] = json!("unresolved");
    }
    if row["targets"].is_array() && matches!(row["kind"].as_str(), Some("switchedOff" | "leftOut"))
    {
        issue["targets"] = row["targets"].clone();
    }
    // What the row is, apart from where it was listed.
    let mut identity = row.clone();
    if let Some(fields) = identity.as_object_mut() {
        fields.remove("id");
    }
    issue["identity"] = identity;
    if row["workholdingFindings"].is_array() {
        issue["workholdingFindings"] = row["workholdingFindings"].clone();
    }
    if let Some(evidence) = row.pointer("/diagnostic/findingEvidence") {
        issue["findingEvidence"] = evidence.clone();
    }
    // The typed findings behind this row, kept while rows merge.
    issue["findings"] = json!(row["finding"].as_str().into_iter().collect::<Vec<_>>());
    issue["setup"] = setup_id.map_or(
        Value::Null,
        |id| json!({"id":id, "name":job.setup_name(id).unwrap_or(id)}),
    );
    issue["op"] = op.map_or(Value::Null, |op| json!({"id":op.id(), "name":op.name()}));
    issue["at"] = round_at(&row["at"]);
    issue["count"] = json!(row["count"].as_u64().unwrap_or(1));
    issue["items"] = json!(items(&row));
    issue["fixes"] = json!(fixes_from_row(&row, op));
    let (title, detail) = explain(job, &row, &text, op, &mut issue);
    issue["title"] = json!(title);
    issue["detail"] = json!(detail);
    issue
}

/// One line per target of a grouped plan note. Targets alike in words are
/// still separate places, each with its own line.
fn items(row: &Value) -> Vec<Value> {
    let targets: Vec<_> = rows(&row["targets"]).collect();
    if targets.len() < 2 {
        return Vec::new();
    }
    targets
        .into_iter()
        .map(|target| {
            let text = target["text"]
                .as_str()
                .or_else(|| row["detail"].as_str())
                .or_else(|| row["text"].as_str())
                .unwrap_or_default();
            json!({"text":plain(text, None, None), "target":target})
        })
        .collect()
}

/// One-click fixes the raw row already carries: a planner patch for a
/// toolpath, or a fix a verification finding names.
fn fixes_from_row(row: &Value, op: Option<Op>) -> Vec<Value> {
    let mut fixes = Vec::new();
    if let Some(op) = op
        && row["source"] == "planner"
    {
        fixes.extend(
            rows(&op.view["refusal"]["actions"])
                .filter(|action| action["commands"].is_array())
                .cloned(),
        );
    }
    for fix in [&row["fix"], &row["target"]["fix"]] {
        if let Some(settings) = fix["settings"].as_object()
            && fix["patch"].is_null()
        {
            let mut body = json!({});
            for (path, value) in settings {
                let mut at = &mut body;
                for part in path.split('.') {
                    at = &mut at[part];
                }
                *at = value.clone();
            }
            let label = if body["machine"]["profileId"] == DEFAULT_MACHINE {
                "Use the 3-axis mill".to_owned()
            } else {
                fix["label"].as_str().unwrap_or("Apply").to_owned()
            };
            fixes.push(json!({"label":label, "commands":[{"action":"settings","body":body}]}));
            continue;
        }
        let (Some(label), Some(patch)) = (fix["label"].as_str(), fix["patch"].as_object()) else {
            continue;
        };
        let mut body = patch.clone();
        let target = body.remove("op").or_else(|| op.map(|op| json!(op.id())));
        if let Some(settings) = body.remove("settings") {
            fixes.push(json!({"label":label, "commands":[{"action":"settings","body":settings}]}));
        } else if let Some(target) = target.filter(|_| !body.contains_key("kind")) {
            fixes.push(json!({"label":label,
                "commands":[{"action":"edit","target":target,"body":Value::Object(body)}]}));
        }
    }
    fixes
}

/// Why a row's coolant is not the one asked for, as the planner typed it.
fn coolant_cause(row: &Value) -> Option<CoolantCause> {
    serde_json::from_value(row["coolantCause"].clone()).ok()
}

/// The calculator's typed causes a row carries, each with its own target:
/// a grouped note's targets keep theirs, whatever their words.
fn calculation_causes(row: &Value) -> Vec<(Cause, &Value)> {
    let typed = |value: &Value| serde_json::from_value::<Cause>(value["cause"].clone()).ok();
    let listed: Vec<_> = rows(&row["targets"])
        .filter_map(|target| Some((typed(target)?, target)))
        .collect();
    if !listed.is_empty() {
        return listed;
    }
    typed(row)
        .map(|cause| (cause, &row["target"]))
        .into_iter()
        .collect()
}

fn number(value: f64) -> String {
    trim_number(&value.to_string())
}

/// Title, what to do, and any extra fixes for the messages a machinist sees
/// most. Anything else keeps its own (cleaned) words.
fn explain(
    job: &Job,
    row: &Value,
    text: &str,
    op: Option<Op>,
    issue: &mut Value,
) -> (String, String) {
    let op_name = op.map(Op::name);
    let add_fix = |issue: &mut Value, fix: Value| {
        if let Some(list) = issue["fixes"].as_array_mut()
            && !list.iter().any(|f| f["label"] == fix["label"])
        {
            list.push(fix);
        }
    };

    if row["kind"] == "finish_coverage" {
        return ("Partial finish on the selected surface".into(), text.into());
    }

    if row["kind"] == "finish_engagement" {
        let diagnostic = &row["diagnostic"];
        issue["diagnostic"] = diagnostic.clone();
        let title = match (
            diagnostic["code"].as_str(),
            diagnostic["finishStockLimit"].as_str(),
        ) {
            (Some("finish_stock_unresolved"), Some("depth")) => "Check stock above the floor",
            (Some("finish_stock_unresolved"), _) => "Check stock beside the cutter",
            (_, Some("equivalentWidth")) => "High flank contact during finishing",
            (_, Some("width")) => "Cut wider than the finishing limit",
            (_, Some("depth")) => "Cut deeper than the finishing limit",
            _ => "More stock than expected for finishing",
        };
        return (title.into(), text.into());
    }

    // A toolpath that failed to plan: the refusal row and the readiness
    // blocker are one problem.
    if row["source"] == "planner" {
        issue["mergeOp"] = json!(true);
        issue["generic"] = json!(true);
        let refusal = op.map(|op| &op.view["refusal"]);
        if let Some(refusal) = refusal {
            if let Some(xyz) = refusal["at"]["xyz"]
                .as_array()
                .filter(|_| issue["at"].is_null())
            {
                issue["at"] = round_at(&json!({"setup":op.map(|op| op.setup), "xyz":xyz}));
            }
            for action in rows(&refusal["actions"]) {
                let label = action["label"]
                    .as_str()
                    .unwrap_or_default()
                    .trim_end_matches('…');
                if action["setup"]["patch"]["vise"].is_object() {
                    add_fix(
                        issue,
                        json!({"label":label, "commands":[{"action":"setupSettings",
                            "target":action["setup"]["id"], "body":action["setup"]["patch"]}]}),
                    );
                } else if action["patch"].is_object() {
                    add_fix(
                        issue,
                        json!({"label":label,
                        "commands":[{"action":"edit","target":op.map(|op| op.id()),"body":action["patch"]}]}),
                    );
                } else if let Some(field) = action["field"].as_str() {
                    add_fix(issue, json!({"label":label, "field":field}));
                }
            }
            let title = refusal["title"].as_str().unwrap_or(text);
            return (title.to_owned(), refusal_detail(refusal, op_name));
        }
        return (text.to_owned(), String::new());
    }
    // A switched-on toolpath the program is posted without (Gardner,
    // 2026-12-09): one warning with the planner's refusal, whose title says
    // why and that it is not in the program.
    if row["kind"] == "leftOut" {
        issue["mergeOp"] = json!(op.is_some());
        let reason = plain(row["reason"].as_str().unwrap_or(text), op_name, None);
        let refusal = op
            .map(|op| &op.view["refusal"])
            .filter(|refusal| refusal["title"].is_string());
        let (why, detail) = match refusal {
            Some(refusal) => (
                refusal["title"].as_str().unwrap_or_default().to_owned(),
                refusal_detail(refusal, op_name),
            ),
            None => match reason.split_once(". ") {
                Some((why, rest)) if why.len() < 90 => (why.to_owned(), sentence(rest)),
                _ => (reason.clone(), String::new()),
            },
        };
        return (
            format!("{}, so it is not in the program", why.trim_end_matches('.')),
            detail,
        );
    }
    if matches!(
        row["code"].as_str(),
        Some("plan.entry_blocked" | "plan.entry_holder" | "plan.entry_withdrawal")
    ) {
        issue["mergeOp"] = json!(op.is_some());
        let refusal = op.map_or(&Value::Null, |op| &op.view["refusal"]);
        if row["code"] == "plan.entry_blocked"
            && refusal["code"] == "entry_blocked"
            && (refusal["entryAttempt"].is_object()
                || crate::presentation::pattern_entry_advice(refusal))
            && let Some(title) = refusal["title"].as_str()
        {
            return (title.to_owned(), refusal_detail(refusal, op_name));
        }
        let block = match row["code"].as_str() {
            Some("plan.entry_holder") => Some("holder"),
            Some("plan.entry_withdrawal") => Some("withdrawal"),
            _ => refusal["entryBlock"].as_str(),
        };
        let height = row["stockAboveTipMm"]
            .as_f64()
            .or_else(|| refusal["stockAboveTipMm"].as_f64());
        let clearance = row["requiredClearanceMm"]
            .as_f64()
            .or_else(|| refusal["requiredClearanceMm"].as_f64());
        let detail = crate::presentation::entry_detail(block, height, clearance);
        let detail = if detail.is_empty() {
            ENTRY_ADVICE.to_owned()
        } else {
            plain(&detail, None, None)
        };
        return ("No safe way into the cut".into(), detail);
    }
    // Findings name their condition by code; the wording is free to change.
    if row["code"] == "lower.machine_collision" || row["code"] == "replay.machine_collision" {
        let body = row["machinePart"].as_str().unwrap_or("machine");
        let machine = job.machine_name.as_deref().unwrap_or("selected");
        if let Some(fix) = job.other_machine_fix() {
            add_fix(issue, fix);
        }
        return (
            "The part doesn't fit on this machine".into(),
            format!(
                "In the simulation the {} of the {machine} machine runs into the part{}. \
                 The part and vise are too big for this machine's table, or sit in the wrong place on it. \
                 Use a machine with room for this part.",
                body.to_lowercase(),
                op_name
                    .map(|n| format!(" during \u{201c}{n}\u{201d}"))
                    .unwrap_or_default(),
            ),
        );
    }
    if row["code"] == "replay.stock_uncertain" {
        return ("Stock clearance unresolved".into(), sentence(text));
    }
    if row["code"] == "replay.unavailable" {
        let reason = row["reason"]
            .as_str()
            .map(|reason| plain(reason, op_name, None));
        return (
            "Can't simulate this setup".into(),
            reason.as_deref().map(sentence).unwrap_or_default(),
        );
    }
    if row["code"] == "replay.sweep_budget" {
        return (
            "Can't simulate this setup to the end".into(),
            sentence(&plain(text, op_name, None)),
        );
    }
    if row["kind"] == "machine_fit" {
        // Repeated setups share a row only for the same seated envelope
        // and obstruction. A different fixture or body needs its own row.
        if row["diagnostic"].is_object() {
            issue["setup"] = Value::Null;
            issue["identity"] = json!(["machine_fit", row["diagnostic"]]);
            issue["diagnostic"] = row["diagnostic"].clone();
        }
        if let Some(fix) = job
            .other_machine_fix()
            .filter(|_| issue["fixes"].as_array().is_none_or(Vec::is_empty))
        {
            add_fix(issue, fix);
        }
        let detail = serde_json::from_value::<chipwise_cam::MachineFit>(row["diagnostic"].clone())
            .map(|fit| {
                let machine = job
                    .machine_name
                    .as_ref()
                    .map_or_else(|| "the machine".to_owned(), |name| format!("the {name}"));
                format!(
                    "{}: {}. Choose a larger machine or a smaller fixture.",
                    fit.work(),
                    fit.restriction(&machine)
                )
            })
            .unwrap_or_else(|_| text.to_owned());
        return ("The part doesn't fit on this machine".into(), detail);
    }
    if row["kind"] == "vise_grip" {
        return ("Check the vise grip".into(), text.to_owned());
    }
    if row["code"] == chipwise_finding::code::DETACHED_KEEP_OUT.as_str() {
        return ("Check keep-out placement".into(), text.to_owned());
    }
    if matches!(
        row["kind"].as_str(),
        Some("workholding_adequacy_warning" | "workholding_adequacy_refused")
    ) {
        use chipwise_finding::{Finding, code};
        let findings: Vec<Finding> =
            serde_json::from_value(row["workholdingFindings"].clone()).unwrap_or_default();
        if let Some(chuck) = findings
            .iter()
            .find(|finding| finding.code == code::CHUCK_OVERHANG)
        {
            return (
                "Long reach from the chuck".into(),
                round_numbers(&chuck.text()),
            );
        }
        if findings.is_empty() {
            return ("The part is lightly held".into(), text.to_owned());
        }
        let mut why = Vec::new();
        // What would hold it better: each reason has its own remedy.
        let mut remedies = Vec::new();
        if let Some(support) = findings.iter().find(|finding| {
            finding.code == code::SUPPORT_PERCENT || finding.code == code::SUPPORT_MISSING
        }) {
            why.push(match support.observed.filter(|percent| *percent >= 0.005) {
                Some(percent) => format!(
                    "only {}% of the part rests on supports",
                    trim_number(&format!("{percent:.2}"))
                ),
                None => "the setup has no confirmed support under the stock".into(),
            });
            remedies.push(
                "put parallels or supports under more of the part (a deeper vise grip does not change this)",
            );
        }
        if let Some(overhang) = row["overhangMm"].as_f64().filter(|mm| *mm > 0.005) {
            why.push(format!(
                "cuts reach {} mm past the supports",
                trim_number(&format!("{overhang:.2}"))
            ));
            remedies.push("support it nearer the cuts");
        }
        remedies.push("take a lighter cut");
        return (
            "The part is lightly held".into(),
            format!(
                "In this setup {}, so it could shift{}. To hold it better, {}.",
                if why.is_empty() {
                    "the grip is weak".to_owned()
                } else {
                    why.join(" and ")
                },
                op.map(|op| format!(" during “{}”", op.name()))
                    .unwrap_or_default(),
                match remedies.as_slice() {
                    [only] => (*only).to_owned(),
                    [rest @ .., last] => format!("{}, or {last}", rest.join(", ")),
                    [] => unreachable!("a lighter cut always helps"),
                },
            ),
        );
    }
    // A coverage summary reads from its cause and count. Each toolpath it
    // counts has its own row saying why, so it goes when those are listed.
    if row["source"] == "coverage"
        && let Some(cause) = row["cause"].as_str()
    {
        let count = row["count"].as_u64().unwrap_or(1);
        let (kind, detail) = match cause {
            "viseStopped" => (
                "vise",
                "The vise jaws are in the way, so these toolpaths stop short of full depth. \
                 Raise the part on parallels, or cut the rest from a second setup on the other side.",
            ),
            other => (other, ""),
        };
        issue["duplicate"] = json!(kind);
        return (
            crate::presentation::coverage_line(cause, count),
            detail.into(),
        );
    }
    if row["kind"] == "speed_limit" {
        return speed_limit(row, text, issue);
    }
    // A coolant the machine or post cannot give: the cause is the machine or
    // post, so the toolpaths it applies to are items of one row.
    if row["kind"] == "unsupported_coolant"
        && let Some(cause) = coolant_cause(row)
    {
        issue["items"] = json!([{"text":op_name.unwrap_or("Toolpath"), "target":issue["target"]}]);
        issue["op"] = Value::Null;
        issue["setup"] = Value::Null;
        // Toolpaths group by what the title names, whether their setting or
        // their path asked for the coolant.
        issue["coolantOff"] = json!({"selected":cause.selected, "actual":cause.actual,
            "missing":cause.missing, "machine":cause.machine, "post":cause.post});
        return (cause.reason(), String::new());
    }
    // Toolpaths the vise holds above the part's bottom: one row with each
    // toolpath as an item when there are several; one toolpath reads as its
    // own line.
    if row["kind"] == "vise"
        && let Some(count) = row["count"].as_u64().filter(|n| *n > 1)
    {
        issue["op"] = Value::Null;
        issue["items"] = json!(
            rows(&row["targets"])
                .map(|target| json!({"text":plain(
                    target["text"].as_str().or(row["detail"].as_str()).unwrap_or_default(), None, None),
                    "target":target}))
                .collect::<Vec<_>>()
        );
        return (
            format!("{count} toolpaths stop above the vise jaws"),
            "The part below them is left for another setup.".into(),
        );
    }
    if row["kind"] == "vise"
        && let Some((title, detail)) = text.split_once(". ")
    {
        return (capitalise(title), sentence(detail));
    }
    // The machine, post and combined cases all carry their own cause.
    if row["kind"] == "coolant_fallback"
        && let Some(cause) = coolant_cause(row)
    {
        let coolant = coolant_name(cause.selected);
        let material = job.material_name.as_deref().unwrap_or("This material");
        let fallback = match cause.actual {
            CoolantMode::Off => "no coolant",
            actual => coolant_name(actual),
        };
        let title = match cause.missing {
            CoolantMissing::Machine => format!("No {coolant} coolant on this machine"),
            CoolantMissing::Post | CoolantMissing::Both => cause.reason(),
        };
        issue["coolantCause"] = json!(cause);
        return (
            title,
            format!(
                "{} usually runs with {coolant}. The program uses {fallback}.",
                capitalise(material)
            ),
        );
    }
    let thin: Vec<_> = calculation_causes(row)
        .into_iter()
        .filter(|(cause, _)| cause.code == CauseCode::ThinChip)
        .collect();
    if !thin.is_empty() {
        let feed = op.and_then(|op| {
            let feed = &op.view["params"]["feed"];
            (feed["source"] == "override")
                .then(|| feed["value"].as_f64())
                .flatten()
        });
        let advice = if let Some(feed) = feed {
            if let Some(op) = op {
                add_fix(
                    issue,
                    json!({"label":"Use the calculated feed",
                    "commands":[{"action":"edit","target":op.id(),"body":{"params":{"feed":{"source":"calc"}}}}]}),
                );
            }
            format!(
                "You set the feed to {} mm/min.",
                trim_number(&feed.to_string())
            )
        } else {
            "Increase the feed or the stepover.".into()
        };
        issue["severity"] = json!("warn");
        let takes = |cause: &Cause| {
            format!(
                "Each tooth takes only {} mm at this stepover, less than the {} mm this cutter needs to cut cleanly.",
                number(cause.observed),
                number(cause.limit)
            )
        };
        let title = "The feed is too light: the cutter will rub".to_owned();
        if let [(cause, _)] = thin.as_slice() {
            return (title, format!("{} {advice}", takes(cause)));
        }
        // Each region's chip is its own item, with its own numbers.
        issue["items"] = json!(
            thin.iter()
                .map(|(cause, target)| json!({"text":takes(cause), "target":target}))
                .collect::<Vec<_>>()
        );
        issue["count"] = json!(thin.len());
        return (title, advice);
    }
    if row["kind"] == "switchedOff" {
        issue["severity"] = json!("warn");
        return switched_off(row, op, issue);
    }
    // A grouped plan note: say what the group is and list its members.
    if let Some(count) = row["count"].as_u64().filter(|n| *n > 1) {
        let detail = row["detail"]
            .as_str()
            .map(|d| plain(d, None, None))
            .unwrap_or_default();
        let things = row["kind"]
            .as_str()
            .map(|kind| format!("{}s", kind.replace('_', " ")))
            .unwrap_or_else(|| "features".into());
        if detail.is_empty() {
            return (
                format!("{count} {things} need a look"),
                "Each one says why below.".into(),
            );
        }
        return (format!("{count} {things}"), sentence(&detail));
    }
    match text.split_once(". ") {
        Some((title, detail)) if title.len() < 90 => (title.to_owned(), sentence(detail)),
        _ => (text.to_owned(), String::new()),
    }
}

/// The spindle's top speed below the speed a tool would cut at: one cause,
/// the machine, for every tool it slows. Each tool and typed cause is an
/// item with its own numbers: a top speed against the material's lowest, a
/// slowed speed against the lowest the spindle-limited search tried.
fn speed_limit(row: &Value, text: &str, issue: &mut Value) -> (String, String) {
    let causes = calculation_causes(row);
    let mut tools = Vec::new();
    let items: Vec<Value> = causes
        .iter()
        .map(|(cause, target)| {
            let tool = &target["tool"];
            if !tools.contains(&tool) {
                tools.push(tool);
            }
            let tool = match (tool["number"].as_u64(), tool["description"].as_str()) {
                (Some(n), Some(description)) => format!("T{n} {description}"),
                (None, Some(description)) => description.to_owned(),
                _ => "This tool".to_owned(),
            };
            let (have, bound) = (number(cause.observed), number(cause.limit));
            let text = match cause.code {
                CauseCode::SpindleTopSpeed => {
                    format!("{tool}: {have} m/min, the material wants {bound} m/min")
                }
                CauseCode::SpindleSlowed => {
                    format!("{tool}: {have} m/min, no cut fits from {bound} m/min up")
                }
                CauseCode::ThinChip | CauseCode::Deflection => plain(&cause.text, None, None),
            };
            json!({"text":text, "target":target})
        })
        .collect();
    let n = tools.len();
    issue["items"] = json!(items);
    issue["count"] = json!(items.len());
    // The machine's, not one toolpath's or setup's.
    issue["op"] = Value::Null;
    issue["setup"] = Value::Null;
    if causes.is_empty() {
        return (plain(text, None, None), String::new());
    }
    let rpms: Vec<f64> = causes
        .iter()
        .filter_map(|(cause, _)| cause.spindle_max_rpm)
        .collect();
    let rpm = match rpms.as_slice() {
        [first, rest @ ..] if rest.iter().all(|rpm| rpm == first) => {
            format!("{} rpm ", number(*first))
        }
        _ => String::new(),
    };
    let tool_word = if n == 1 { "tool" } else { "tools" };
    if causes
        .iter()
        .any(|(cause, _)| cause.code == CauseCode::SpindleSlowed)
    {
        return (
            format!("Lower cutting speeds for {n} {tool_word}"),
            "The spindle can supply more torque at lower speeds.".into(),
        );
    }
    (
        format!("The spindle's {rpm}top speed slows {n} {tool_word}"),
        "The calculated feeds account for the lower cutting speed.".into(),
    )
}

/// The toolpaths the planner switched off, each by its id with the reason
/// it carries, whatever the note's words.
fn switched_off(row: &Value, op: Option<Op>, issue: &mut Value) -> (String, String) {
    let mut ids = BTreeSet::new();
    let mut items = Vec::new();
    let mut reasons = Vec::new();
    for target in rows(&row["targets"]).chain(std::iter::once(&row["target"])) {
        let Some(id) = target["op"].as_str() else {
            continue;
        };
        if !ids.insert(id.to_owned()) {
            continue;
        }
        let name = target["name"].as_str().unwrap_or("Toolpath");
        let reason = target["reason"]
            .as_str()
            .or_else(|| {
                (target["op"] == row["target"]["op"])
                    .then(|| row["reason"].as_str())
                    .flatten()
            })
            .map(|reason| plain(reason, Some(name), None))
            .filter(|reason| !reason.is_empty());
        reasons.push(reason.clone());
        items.push(json!({
            "text": match reason {
                Some(reason) => format!("{name}: {reason}"),
                None => name.to_owned(),
            },
            "target":{"op":id},
            "fixes":[{"label":"Switch on","commands":[{"action":"edit","target":id,"body":{"enabled":true}}]}],
        }));
    }
    let count = items.len().max(1);
    if count > 1 {
        let commands: Vec<_> = ids
            .iter()
            .map(|id| json!({"action":"edit","target":id,"body":{"enabled":true}}))
            .collect();
        issue["fixes"] = json!([{"label":"Switch them all back on","commands":commands}]);
        issue["op"] = Value::Null;
        issue["items"] = json!(items);
        issue["count"] = json!(count);
        (
            format!("{count} suggested toolpaths were switched off"),
            "They couldn't be planned on this job, so the program leaves their cuts undone.".into(),
        )
    } else {
        let reason = reasons
            .into_iter()
            .next()
            .flatten()
            .map(|reason| sentence(&reason))
            .unwrap_or_default();
        if let Some(id) = op
            .map(|op| op.id())
            .or_else(|| ids.iter().next().map(String::as_str))
        {
            issue["fixes"] = json!([{"label":"Switch on",
                "commands":[{"action":"edit","target":id,"body":{"enabled":true}}]}]);
        }
        issue["items"] = json!([]);
        ("Switched off: it couldn't be planned".into(), reason)
    }
}

fn refusal_detail(refusal: &Value, op_name: Option<&str>) -> String {
    let detail = plain(
        refusal["detail"].as_str().unwrap_or_default(),
        op_name,
        None,
    );
    if detail.is_empty() && refusal["code"] == "entry_blocked" {
        ENTRY_ADVICE.to_owned()
    } else if detail.is_empty() {
        String::new()
    } else {
        sentence(&detail)
    }
}

fn capitalise(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// Rounds a location for display: 0.01 mm is plenty to find a spot.
fn round_at(at: &Value) -> Value {
    let Some(xyz) = at["xyz"].as_array() else {
        return Value::Null;
    };
    let mut at = at.clone();
    at["xyz"] = json!(
        xyz.iter()
            .map(|v| v
                .as_f64()
                .map_or(Value::Null, |v| json!((v * 100.).round() / 100.)))
            .collect::<Vec<_>>()
    );
    at
}

/// Readable text: the toolpath and stage prefixes the planner stacks on its
/// messages are dropped (the list already shows which toolpath), raw model
/// coordinates are dropped (clicking the issue shows the spot), and long
/// decimals are rounded.
pub(crate) fn plain(text: &str, op: Option<&str>, setup: Option<&str>) -> String {
    let mut text = text.trim();
    loop {
        let before = text;
        if let Some(name) = op
            && let Some(rest) = text.strip_prefix(name)
            && let Some(rest) = rest.strip_prefix(": ")
        {
            text = rest;
        }
        if let Some(name) = setup
            && let Some(rest) = text
                .strip_prefix("Setup ")
                .and_then(|r| r.strip_prefix(name))
            && let Some(rest) = rest.strip_prefix(": ")
        {
            text = rest;
        }
        text = strip_stage(text);
        if text == before {
            break;
        }
    }
    round_numbers(text)
}

/// Drops one "Name (Stage): ", "Name (Stage) — " or
/// "Name (Stage) at [x, y, z] mm — " or
/// "Name (Stage) near setup Xx, Yy, Zz mm — " prefix.
fn strip_stage(text: &str) -> &str {
    let Some(open) = text.find(" (") else {
        return text;
    };
    if open > 80 || text[..open].contains(['.', ':', '"']) {
        return text;
    }
    let Some(close) = text[open..].find(')').map(|i| open + i) else {
        return text;
    };
    let stage = &text[open + 2..close];
    if stage.is_empty()
        || stage.len() > 24
        || !stage.chars().all(|c| c.is_alphanumeric() || c == ' ')
    {
        return text;
    }
    let rest = &text[close + 1..];
    if let Some(rest) = rest
        .strip_prefix(": ")
        .or_else(|| rest.strip_prefix(" \u{2014} "))
    {
        return rest;
    }
    if let Some((_, rest)) = rest
        .strip_prefix(" at [")
        .and_then(|rest| rest.split_once(']'))
        .or_else(|| {
            rest.strip_prefix(" near setup X")
                .and_then(|rest| rest.split_once(" mm"))
        })
    {
        let rest = rest.trim_start_matches(" mm");
        if let Some(rest) = rest
            .strip_prefix(" \u{2014} ")
            .or_else(|| rest.strip_prefix(": "))
        {
            return rest;
        }
    }
    text
}

fn trim_number(text: &str) -> String {
    round_numbers(text)
}

/// Rounds every decimal number in the text: values of 1 or more to 0.01,
/// smaller ones to three significant digits.
pub(crate) fn round_numbers(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let axis = |b: u8| matches!(b, b'X' | b'Y' | b'Z' | b'A' | b'B' | b'C');
        let starts_number = bytes[i].is_ascii_digit()
            && (i == 0
                || axis(bytes[i - 1]) && (i == 1 || !bytes[i - 2].is_ascii_alphanumeric())
                || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'.'));
        if !starts_number {
            let ch = text[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }
        let start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i + 1 < bytes.len() && bytes[i] == b'.' && bytes[i + 1].is_ascii_digit() {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            let token = &text[start..i];
            out.push_str(&round_token(token));
        } else {
            out.push_str(&text[start..i]);
        }
    }
    out
}

fn round_token(token: &str) -> String {
    let Ok(value) = token.parse::<f64>() else {
        return token.to_owned();
    };
    let decimals = if value >= 1. || value == 0. {
        2
    } else {
        // three significant digits
        (2 - value.log10().floor() as i32).clamp(2, 6) as usize
    };
    let rounded = format!("{value:.decimals$}");
    let rounded = rounded.trim_end_matches('0').trim_end_matches('.');
    if rounded.len() >= token.len() {
        token.to_owned()
    } else {
        rounded.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounds_long_decimals_only() {
        assert_eq!(
            round_numbers("at [33.10793869029726, -46.3, 16] mm"),
            "at [33.11, -46.3, 16] mm"
        );
        assert_eq!(round_numbers("Z 29.15000000000427"), "Z 29.15");
        assert_eq!(
            round_numbers("0.0084 mm below 0.0748 mm"),
            "0.0084 mm below 0.0748 mm"
        );
        assert_eq!(round_numbers("0.008412345"), "0.00841");
        assert_eq!(
            round_numbers("Z-20.00 mm within 0.10 mm"),
            "Z-20 mm within 0.1 mm"
        );
        assert_eq!(round_numbers("face-10 em12 v1.2.3"), "face-10 em12 v1.2.3");
    }

    #[test]
    fn drops_stacked_toolpath_and_stage_prefixes() {
        let raw = "Mill outside profile (Link): Mill outside profile (Linking) near setup X9.00, Y9.00, Z-1.60 mm \u{2014} No admissible entry, lead-in or link reaches this piece. Rough this area first.";
        assert_eq!(
            plain(raw, Some("Mill outside profile"), None),
            "No admissible entry, lead-in or link reaches this piece. Rough this area first."
        );
        assert_eq!(
            plain("Setup bottom: Face 10 needs a wall.", None, Some("bottom")),
            "Face 10 needs a wall."
        );
        assert_eq!(
            plain("Riser: General roughing.", None, None),
            "Riser: General roughing."
        );
    }

    #[test]
    fn entry_issue_classification_uses_the_code_independent_of_wording() {
        let snapshot = snapshot();
        let job = Job::new(&snapshot);
        let misleading = "No admissible entry, lead-in or link reaches this piece. Incoming stock stands 9 mm above the tool tip at this entry point.";
        for (code, stock, expected) in [
            ("plan.entry_blocked", None, ENTRY_ADVICE),
            ("plan.entry_holder", Some(4.25), "shank or holder"),
            (
                "plan.entry_withdrawal",
                None,
                "retracting from the previous pass",
            ),
        ] {
            let issues = present(
                &job,
                vec![
                    json!({"severity":"warn","source":"readiness","code":code,
                    "stockAboveTipMm":stock,"text":"Planner wording changed."}),
                    json!({"severity":"warn","source":"readiness","code":"plan.validation","text":misleading}),
                ],
            );
            assert_eq!(issues[0]["title"], "No safe way into the cut");
            let detail = issues[0]["detail"].as_str().unwrap();
            assert!(detail.contains(expected), "{issues:?}");
            assert_eq!(detail.contains("4.25 mm"), stock.is_some());
            assert_ne!(issues[1]["title"], "No safe way into the cut");
        }
    }

    #[test]
    fn a_pattern_entry_refusal_needs_no_linker_witness() {
        let mut snapshot = snapshot();
        let refusal = &mut snapshot["setups"][0]["ops"][2]["refusal"];
        refusal["stage"] = json!("Pattern");
        refusal["detail"] = json!("The selection requires an entry from outside the stock.");
        let job = Job::new(&snapshot);
        let issues = present(
            &job,
            vec![json!({
                "severity":"warn", "source":"readiness", "code":"plan.entry_blocked",
                "target":{"op":"op3"},"text":"No entry."
            })],
        );
        let refusal = &snapshot["setups"][0]["ops"][2]["refusal"];
        assert_eq!(issues[0]["title"], refusal["title"]);
        assert_eq!(issues[0]["detail"], refusal["detail"]);
    }

    #[test]
    fn the_issue_and_the_editor_describe_the_same_rejected_entry() {
        let mut snapshot = snapshot();
        let refusal = &mut snapshot["setups"][0]["ops"][2]["refusal"];
        refusal["entryAttempt"] = json!({"frame":"setup","tip":[2,0,4],"axis":[0,0,1]});
        refusal["title"] = json!("Entry clearance is unverified");
        refusal["detail"] = json!(
            "Could not verify clearance from the remaining stock at the marked tool position."
        );
        let job = Job::new(&snapshot);
        let issues = present(
            &job,
            vec![json!({
                "severity":"warn", "source":"readiness", "code":"plan.entry_blocked",
                "target":{"op":"op3"},"text":"No entry."
            })],
        );
        let refusal = &snapshot["setups"][0]["ops"][2]["refusal"];
        assert_eq!(issues[0]["title"], refusal["title"]);
        assert_eq!(issues[0]["detail"], refusal["detail"]);
    }

    #[test]
    fn an_omitted_piece_without_typed_evidence_keeps_its_explanation() {
        let snapshot = snapshot();
        let job = Job::new(&snapshot);
        let why = "No admissible entry, lead-in or link reaches this piece";
        let detail = "Try the south edge once the rear clamp is removed.";
        let issues = present(
            &job,
            vec![json!({
                "kind":"leftOut","severity":"warn","source":"plan",
                "target":{"op":"op1"},"reason":format!("{why}. {detail}"),
            })],
        );
        assert_eq!(
            issues[0]["title"],
            format!("{why}, so it is not in the program")
        );
        assert_eq!(issues[0]["detail"], detail);
    }

    fn snapshot() -> Value {
        json!({
            "settings":{"machine":{"profileId":"xyzac-table-table"},"material":"aluminum"},
            "setups":[
                {"id":"top","name":"Top","ops":[
                    {"id":"op1","n":1,"name":"Face stock"},
                    {"id":"op2","n":2,"name":"Rough","params":{"feed":{"value":500.0,"source":"override"}}},
                    {"id":"op3","n":3,"name":"Mill outside profile","targets":{"faces":[0,10,12]},
                     "refusal":{"code":"entry_blocked","title":"No clear approach to the cut","detail":"","at":{"frame":"setup","xyz":[95.123,-4.3,-10.0]},
                        "actions":[{"label":"Review cutter…","field":"toolId"}]}},
                    {"id":"ff1","n":4,"name":"Finish floor Z-11","enabled":false},
                    {"id":"ff2","n":5,"name":"Finish floor Z-18","enabled":false},
                ]},
                {"id":"bottom","name":"bottom","ops":[]},
            ],
        })
    }

    fn raw() -> Vec<Value> {
        let link = "Mill outside profile (Link): Mill outside profile (Linking) at [33.10793869029726, -46.3, 16] mm \u{2014} No admissible entry, lead-in or link reaches this piece. The cutter cannot come down to where the piece starts clear of the stock and the part, as where a piece starts in a corner or beside a wall that still carries stock. Rough this area first, use a smaller tool, or select fewer faces.";
        vec![
            json!({"id":"blocker:0","severity":"blocks-post","source":"readiness","code":"plan.entry_blocked","text":link,"target":{"op":"op3"}}),
            json!({"id":"blocker:2","severity":"blocks-post","source":"readiness","code":"lower.machine_collision","machinePart":"Right bearing stand","text":"Right bearing stand would hit target","target":{"op":"op1","problem":7}}),
            json!({"id":"blocker:3","severity":"blocks-post","source":"readiness","code":"plan.entry_blocked","text":link,"target":{"op":"op3"}}),
            json!({"id":"refusal:op3","severity":"warn","source":"planner","text":"Mill outside profile: No clear approach to the cut","target":{"op":"op3","setup":"top"}}),
            json!({"id":"note:5","severity":"info","source":"plan","kind":"coolant_fallback","text":"The aluminum material profile recommends flood. The xyzac-table-table machine profile does not declare flood. Automatic coolant uses off.","target":{"field":"coolant"},
                "coolantCause":{"request":"automatic","selected":"flood","actual":"off","missing":"machine","machine":"xyzac-table-table","post":"LinuxCNC"}}),
            json!({"id":"note:6","severity":"info","source":"plan","kind":"rubbing","text":"Actual maximum chip thickness 0.0084 mm is below the chipload range minimum 0.0748 mm at this stepover; the cutter may rub. Enable radial chip thinning, increase stepover, or confirm CAM corrects the feed.","target":{"op":"op2","setup":"top"},
                "cause":thin_chip(0.0084, 0.0748, "Reworded.")}),
            json!({"id":"note:7","severity":"info","source":"plan","kind":"switchedOff","count":2,"text":"2 operations switched off: Finish floor Z-11, Finish floor Z-18",
                "target":{"op":"ff1","name":"Finish floor Z-11"},
                "targets":[{"op":"ff1","name":"Finish floor Z-11","reason":"No pass reaches material."},
                           {"op":"ff2","name":"Finish floor Z-18","reason":"Prepare the wall first."}]}),
        ]
    }

    #[test]
    fn screenshot_issues_read_as_plain_actionable_rows() {
        let snapshot = snapshot();
        let job = Job::new(&snapshot);
        let issues = present(&job, raw());
        let titles: Vec<_> = issues
            .iter()
            .map(|i| i["title"].as_str().unwrap())
            .collect();
        assert_eq!(
            titles,
            [
                "The part doesn't fit on this machine",
                "No safe way into the cut",
                "The feed is too light: the cutter will rub",
                "2 suggested toolpaths were switched off",
                "No flood coolant on this machine",
            ],
            "{issues:#?}"
        );
        // The duplicated linker blocker and its refusal are one row with the
        // refusal's location and actions.
        let link = &issues[1];
        assert_eq!(link["op"]["name"], "Mill outside profile");
        assert_eq!(link["severity"], "blocks-post");
        assert_eq!(link["at"]["xyz"], json!([95.12, -4.3, -10.0]));
        assert_eq!(link["fixes"][0]["field"], "toolId");
        assert!(!link["text"].as_str().unwrap().contains("3310793869029726"));
        // Collision names the toolpath and offers the 3-axis mill.
        assert_eq!(issues[0]["op"]["id"], "op1");
        assert_eq!(
            issues[0]["fixes"][0]["commands"][0]["body"]["machine"]["profileId"],
            DEFAULT_MACHINE
        );
        // Switched off: both listed with reasons and a switch-on each.
        let off = &issues[3];
        assert_eq!(off["items"].as_array().unwrap().len(), 2);
        assert_eq!(
            off["items"][1]["text"],
            "Finish floor Z-18: Prepare the wall first."
        );
        assert_eq!(off["fixes"][0]["commands"].as_array().unwrap().len(), 2);
        // Light feed: the user's feed override has a one-click undo.
        let rub = &issues[2];
        assert!(
            issues[4]["detail"]
                .as_str()
                .unwrap()
                .contains("uses no coolant")
        );
        assert!(rub["detail"].as_str().unwrap().contains("500 mm/min"));
        assert_eq!(
            rub["fixes"][0]["commands"][0]["body"]["params"]["feed"]["source"],
            "calc"
        );
        for issue in &issues {
            assert!(
                !issue["text"].as_str().unwrap().contains("000000"),
                "{issue}"
            );
        }
    }

    #[test]
    fn grip_finding_preserves_the_setup_and_does_not_blame_adequate_support() {
        let snapshot = snapshot();
        let job = Job::new(&snapshot);
        let raw = vec![
            json!({"kind":"vise_grip","severity":"warn","source":"plan","target":{"setup":"bottom"},
                "text":"The stock stands 36.50 mm above the jaws for a 6.00 mm grip."}),
            json!({"kind":"workholding_adequacy_warning","severity":"warn","source":"plan","target":{"setup":"top"},
                "text":"The note's wording no longer mentions the factor or support.",
                "workholdingFindings":[{"code":"workholding.holding_factor","class":"inconclusive",
                    "severity":"warning","setup":"top","observed":1.98,"limit":2.0}]}),
            json!({"kind":"workholding_adequacy_warning","severity":"warn","source":"plan","target":{"setup":"bottom"},
                "text":"Review the long bar.",
                "workholdingFindings":[{"code":"workholding.chuck_overhang","class":"inconclusive",
                    "severity":"warning","setup":"bottom","observed":200.0,"limit":96.0,
                    "detail":"The bar sticks out 200 mm from the chuck. Support its end with the tailstock."}]}),
        ];
        let issues = present(&job, raw);
        assert_eq!(issues.len(), 3);
        let grip = issues
            .iter()
            .find(|issue| issue["kind"] == "vise_grip")
            .unwrap();
        assert_eq!(grip["title"], "Check the vise grip");
        assert_eq!(grip["setup"]["id"], "bottom");
        assert!(grip["detail"].as_str().unwrap().contains("36.5 mm"));
        assert!(
            issues
                .iter()
                .any(|issue| issue["detail"].as_str().unwrap().contains("tailstock"))
        );
        assert!(
            issues
                .iter()
                .all(|issue| !issue["detail"].as_str().unwrap().contains("parallels"))
        );
    }

    #[test]
    fn machine_fit_distinguishes_obstructions_with_identical_wording() {
        let snapshot = json!({"setups":[]});
        let fit = |id: &str, clear: Value| {
            json!({
                "id":id,"severity":"warn","source":"plan","kind":"machine_fit","target":{},
                "text":"The machine leaves 92 mm clear across X.",
                "diagnostic":{"support":"table","body":"Rear post","clearWidthMm":[null,clear],
                    "stock":{"min":[0,0,0],"max":[10,12,10]},"envelope":{"min":[0,0,0],"max":[14,60,20]},
                    "holding":"fixtures"}
            })
        };
        let issues = present(
            &Job::new(&snapshot),
            vec![fit("one", json!(45)), fit("two", Value::Null)],
        );
        assert_eq!(issues.len(), 2);
        assert!(issues.iter().any(|row| {
            row["detail"]
                .as_str()
                .unwrap()
                .contains("45 mm clear across Y")
        }));
        assert!(issues.iter().any(|row| {
            row["detail"]
                .as_str()
                .unwrap()
                .contains("it reaches the Rear post")
        }));
        assert!(
            issues
                .iter()
                .all(|row| row["diagnostic"]["body"] == "Rear post")
        );
    }

    #[test]
    fn fit_and_grip_read_plainly() {
        let snapshot = json!({
            "settings":{"machine":{"profileId":"xyzac-table-table"},"material":"aluminum"},
            "setups":[
                {"id":"top","name":"Top (vise)","ops":[
                    {"id":"op-s","n":1,"name":"Mill 12 mm slot"},
                ]},
                {"id":"bottom","name":"Bottom (vise)","ops":[
                    {"id":"bf","n":1,"name":"Face stock"},
                ]},
            ],
        });
        let fit = |setup: &str| {
            json!({"severity":"blocks-post","source":"readiness","kind":"machine_fit",
            "text":format!("Setup {setup}: Reworded, with an unrelated 12 mm clearance."),
            "diagnostic":{"support":"table","body":"Left cradle cheek","clearWidthMm":[92.0,null],
                "stock":{"min":[0,0,0],"max":[124,84,30]},"envelope":{"min":[0,0,0],"max":[150,84,30]},
                "holding":{"vise":{"jaw_width_mm":150.0}}},
            "target":{"setup":setup,"fix":{"settings":{"machine.profileId":DEFAULT_MACHINE}}}})
        };
        let mut a = fit("top");
        a["id"] = json!("blocker:0");
        let mut b = fit("bottom");
        b["id"] = json!("blocker:1");
        let raw = vec![
            a,
            b,
            json!({"id":"note:7","severity":"warn","source":"plan","kind":"workholding_adequacy_warning",
                "text":"Check holding on the second setup.",
                "overhangMm":50.16,
                "workholdingFindings":[{"code":"workholding.support_percent","class":"inconclusive",
                    "severity":"warning","setup":"bottom","observed":1.86,"limit":8.0}],
                "target":{"setup":"bottom","op":"bf"}}),
        ];
        let job = Job::new(&snapshot);
        let issues = present(&job, raw);
        let titles: Vec<_> = issues
            .iter()
            .map(|i| i["title"].as_str().unwrap())
            .collect();
        assert_eq!(
            titles,
            [
                "The part doesn't fit on this machine",
                "The part is lightly held",
            ],
            "{issues:#?}"
        );
        let fit = &issues[0];
        assert!(fit["setup"].is_null());
        assert!(
            fit["detail"]
                .as_str()
                .unwrap()
                .starts_with("The stock and vise")
        );
        assert_eq!(
            fit["detail"],
            "The stock and vise (124 \u{d7} 84 mm, 150 mm vise): the Generic 5-axis mill, AC table-table leaves 92 mm clear across X at the Left cradle cheek. Choose a larger machine or a smaller fixture."
        );
        assert_eq!(fit["fixes"][0]["label"], "Use the 3-axis mill");
        assert_eq!(
            fit["fixes"][0]["commands"][0]["body"],
            json!({"machine":{"profileId":DEFAULT_MACHINE}})
        );
        assert!(
            issues[1]["detail"]
                .as_str()
                .unwrap()
                .contains("only 1.86% of the part rests on supports")
        );
        assert!(
            issues[1]["detail"]
                .as_str()
                .unwrap()
                .contains("50.16 mm past the supports")
        );
        assert_eq!(
            issues[1]["workholdingFindings"][0]["code"],
            "workholding.support_percent"
        );
        assert!(
            issues[1]["detail"]
                .as_str()
                .unwrap()
                .contains("during “Face stock”")
        );
        // It names what would hold it better; more grip is not one of them.
        assert!(
            issues[1]["detail"].as_str().unwrap().ends_with(
                "To hold it better, put parallels or supports under more of the part (a deeper vise grip does not change this), support it nearer the cuts, or take a lighter cut."
            ),
            "{}",
            issues[1]["detail"]
        );
        for issue in &issues {
            for key in ["mergeOp", "identity"] {
                assert!(issue.get(key).is_none(), "{issue}");
            }
        }
        assert_eq!(
            round_numbers("X33.000, Y36.000, Z-10.95"),
            "X33, Y36, Z-10.95"
        );
    }

    /// Two findings on one toolpath in the same words are two rows, each
    /// with its own place, finding and accept key. Only a row repeated in
    /// everything but its id is one.
    #[test]
    fn findings_alike_in_words_keep_their_identity() {
        let snapshot = json!({"setups":[{"id":"top","name":"Top","ops":[
            {"id":"op-1","n":1,"name":"Rough stock"},
        ]}]});
        let gouge = |n: u64, x: f64| {
            json!({"id":format!("problem:{n}"),"severity":"warn","source":"verification","kind":"gouge",
                "code":"replay.gouge","finding":format!("gouge-{n}"),
                "text":"Cutter removes material inside the part",
                "target":{"problem":n,"op":"op-1","setup":"top"},"at":{"setup":"top","xyz":[x,0.0,0.0]},
                "acceptable":true,"accept":format!("gouge-{n}")})
        };
        let issues = present(&Job::new(&snapshot), vec![gouge(1, 1.0), gouge(2, 2.0)]);
        assert_eq!(issues.len(), 2, "{issues:#?}");
        for (issue, n) in issues.iter().zip(1..) {
            assert_eq!(issue["title"], "Cutter removes material inside the part");
            assert_eq!(issue["count"], 1);
            assert_eq!(issue["target"]["problem"], n);
            assert_eq!(issue["at"]["xyz"][0], n as f64);
            assert_eq!(issue["accept"], format!("gouge-{n}"));
            assert_eq!(issue["acceptable"], true);
        }
        // Readiness repeating one blocker is still one row.
        let blocker = |id: &str| {
            json!({"id":id,"severity":"blocks-post","source":"readiness","kind":"limit",
                "text":"Feed out of range","target":{"setup":"top"}})
        };
        let issues = present(
            &Job::new(&snapshot),
            vec![blocker("blocker:0"), blocker("blocker:1")],
        );
        assert_eq!(issues.len(), 1, "{issues:#?}");
        assert_eq!(issues[0]["count"], 1);
    }

    /// A grouped plan note lists every target, alike in words or not, and
    /// counts them all.
    #[test]
    fn a_grouped_note_lists_targets_alike_in_words() {
        let snapshot = json!({"setups":[]});
        let note = json!({"id":"note:0","severity":"warn","source":"plan","kind":"limitation","count":2,
            "text":"2 limitation notes","detail":"The post ignores this setting.",
            "target":{"field":"a"},"targets":[{"field":"a"},{"field":"b"}]});
        let issues = present(&Job::new(&snapshot), vec![note]);
        let [issue] = issues.as_slice() else {
            panic!("{issues:#?}");
        };
        assert_eq!(issue["count"], 2);
        let items: Vec<_> = rows(&issue["items"]).collect();
        assert_eq!(items.len(), 2, "{issue:#}");
        assert_eq!(items[0]["text"], items[1]["text"]);
        assert_eq!(items[0]["target"]["field"], "a");
        assert_eq!(items[1]["target"]["field"], "b");
    }

    /// A planner's typed coolant cause for a toolpath, or for the job's
    /// automatic coolant when `op` is `None`.
    fn coolant(
        request: chipwise_cam::CoolantRequest,
        selected: CoolantMode,
        actual: CoolantMode,
        missing: CoolantMissing,
        op: Option<&str>,
    ) -> CoolantCause {
        CoolantCause {
            request,
            selected,
            actual,
            missing,
            machine: "Cube mill".into(),
            post: "LinuxCNC".into(),
            operation: op.map(str::to_owned),
            setup: op.map(|_| "top".to_owned()),
        }
    }

    /// A coolant posted off is one warning for every toolpath with the same
    /// cause, whether its setting or its path asked for it, and whatever the
    /// row's words say. A machine, a post, or both missing it, or another
    /// coolant, is a row of its own even in identical words.
    #[test]
    fn coolant_posted_off_is_one_warning_per_typed_cause() {
        use CoolantMissing::{Both, Machine, Post};
        use CoolantMode::{Air, Off, ThroughTool};
        use chipwise_cam::CoolantRequest::{Path, Setting};
        let snapshot = json!({"setups":[{"id":"top","name":"Top","ops":[
            {"id":"op-1","n":1,"name":"Face stock"},
            {"id":"op-2","n":2,"name":"Rough stock"},
            {"id":"op-3","n":3,"name":"Finish walls"},
            {"id":"op-4","n":4,"name":"Drill"},
            {"id":"op-5","n":5,"name":"Chamfer"},
        ]}]});
        let same = "The Cube mill machine profile does not declare air blast, so it is posted with the coolant off.";
        let row = |n: u64, op: &str, text: &str, cause: CoolantCause| {
            json!({"id":format!("problem:{n}"),"severity":"warn","source":"verification","kind":"unsupported_coolant",
                "text":text, "target":{"problem":n,"op":op,"setup":"top"}, "coolantCause":cause})
        };
        let raw = vec![
            row(
                1,
                "op-1",
                &format!("Face stock: {same}"),
                coolant(Setting, Air, Off, Machine, Some("op-1")),
            ),
            // The same cause from the path, reworded: the same row.
            row(
                2,
                "op-2",
                "Rough stock: reworded",
                coolant(Path, Air, Off, Machine, Some("op-2")),
            ),
            // The post, not the machine, in the first row's words.
            row(
                3,
                "op-3",
                &format!("Finish walls: {same}"),
                coolant(Setting, Air, Off, Post, Some("op-3")),
            ),
            row(
                4,
                "op-4",
                &format!("Drill: {same}"),
                coolant(Path, Air, Off, Both, Some("op-4")),
            ),
            row(
                5,
                "op-5",
                &format!("Chamfer: {same}"),
                coolant(Setting, ThroughTool, Off, Machine, Some("op-5")),
            ),
        ];
        let issues = present(&Job::new(&snapshot), raw);
        let texts: Vec<_> = issues
            .iter()
            .map(|issue| issue["text"].as_str().unwrap())
            .collect();
        assert_eq!(
            texts,
            [
                "The Cube mill machine profile does not declare air blast. These 2 toolpaths are posted with the coolant off.",
                "The LinuxCNC post does not declare air blast. That toolpath is posted with the coolant off.",
                "Neither the Cube mill machine profile nor the LinuxCNC post declares air blast. That toolpath is posted with the coolant off.",
                "The Cube mill machine profile does not declare through-tool coolant. That toolpath is posted with the coolant off.",
            ],
            "{issues:#?}"
        );
        let items: Vec<_> = issues
            .iter()
            .map(|issue| {
                rows(&issue["items"])
                    .map(|item| item["target"]["op"].as_str().unwrap())
                    .collect::<Vec<_>>()
            })
            .collect();
        assert_eq!(
            items,
            [
                vec!["op-1", "op-2"],
                vec!["op-3"],
                vec!["op-4"],
                vec!["op-5"]
            ]
        );
        for issue in &issues {
            assert_eq!(issue["severity"], "warn");
            assert!(issue["op"].is_null() && issue["setup"].is_null(), "{issue}");
            assert!(issue.get("coolantOff").is_none(), "{issue}");
        }
        assert_eq!(issues[0]["count"], 2);
    }

    /// Changing the sentence cannot change which capability is missing
    /// or the coolant selected in its place.
    #[test]
    fn automatic_coolant_fallback_reads_its_typed_cause() {
        use CoolantMissing::{Both, Machine, Post};
        use CoolantMode::{Air, Flood, Mist, Off};
        use chipwise_cam::CoolantRequest::Automatic;
        let snapshot = json!({"setups":[]});
        let machine_line = "The acetal material profile recommends air blast. The Cube mill machine profile does not declare air blast. Automatic coolant uses off.";
        let present_note = |text: &str, cause: Option<CoolantCause>| {
            let note = json!({"id":"note:0","severity":"info","source":"plan","kind":"coolant_fallback",
                "text":text,"target":{"field":"coolant"},"coolantCause":cause});
            let issues = present(&Job::new(&snapshot), vec![note]);
            let [issue] = issues.as_slice() else {
                panic!("{issues:#?}");
            };
            (
                issue["title"].as_str().unwrap().to_owned(),
                issue["detail"].as_str().unwrap_or_default().to_owned(),
            )
        };
        let (title, detail) = present_note(
            "reworded",
            Some(coolant(Automatic, Air, Off, Machine, None)),
        );
        assert_eq!(title, "No air blast coolant on this machine");
        assert!(
            detail.contains("runs with air blast") && detail.contains("program uses no coolant."),
            "{detail}"
        );
        let (title, detail) = present_note(
            machine_line,
            Some(coolant(Automatic, Flood, Mist, Machine, None)),
        );
        assert_eq!(title, "No flood coolant on this machine");
        assert!(detail.contains("program uses mist."), "{detail}");
        for (missing, title) in [
            (Post, "The LinuxCNC post does not declare air blast"),
            (
                Both,
                "Neither the Cube mill machine profile nor the LinuxCNC post declares air blast",
            ),
        ] {
            let cause = coolant(Automatic, Air, Off, missing, None);
            let actual = present_note(machine_line, Some(cause.clone()));
            assert_eq!(actual, present_note("unrelated wording", Some(cause)));
            assert_eq!(actual.0, title);
            assert!(actual.1.contains("program uses no coolant."));
        }
        // A plain note is never classified by a familiar sentence.
        assert_eq!(
            present_note(machine_line, None).0,
            "The acetal material profile recommends air blast"
        );
    }

    /// A calculator cause as a plan note carries it.
    fn calculation_cause(code: &str, observed: f64, limit: f64, rpm: Option<f64>) -> Value {
        let unit = if rpm.is_some() { "m/min" } else { "mm" };
        let mut cause = json!({"code":code, "observed":observed, "limit":limit, "unit":unit,
            "text":"Same words."});
        if let Some(rpm) = rpm {
            cause["spindle_max_rpm"] = json!(rpm);
        }
        cause
    }

    fn thin_chip(observed: f64, limit: f64, text: &str) -> Value {
        let mut cause = calculation_cause("feeds.thin_chip", observed, limit, None);
        cause["text"] = json!(text);
        cause
    }

    fn slow_spindle_issue(targets: Value) -> Value {
        let snapshot = json!({"setups":[{"id":"top","name":"Top","ops":[
            {"id":"op-1","n":1,"name":"Thread mill"},
            {"id":"op-2","n":2,"name":"Chamfer"},
        ]}]});
        let first = targets[0].clone();
        let raw = vec![
            json!({"id":"note:1","severity":"info","source":"plan","kind":"speed_limit","count":2,
            "text":"2 speed limit notes","target":first, "targets":targets}),
        ];
        let issues = present(&Job::new(&snapshot), raw);
        let [issue] = issues.as_slice() else {
            panic!("{issues:#?}");
        };
        issue.clone()
    }

    /// The spindle's top speed is one cause for every tool it slows, read
    /// from each target's typed cause and tool, whatever its words.
    #[test]
    fn a_slow_spindle_is_one_note_for_the_machine() {
        let tool = |number: u64, description: &str| json!({"id":format!("t{number}"), "number":number, "description":description});
        let top =
            |speed: f64| calculation_cause("feeds.spindle_top_speed", speed, 400.1, Some(24000.));
        let note = slow_spindle_issue(json!([
            {"op":"op-1", "tool":tool(38, "3 mm thread mill"), "cause":top(226.2)},
            {"op":"op-2", "tool":tool(12, "10 mm 90° chamfer mill"), "cause":top(188.5)},
            // The same tool slowed in another toolpath: the same tool.
            {"op":"op-2", "tool":tool(12, "10 mm 90° chamfer mill"),
             "cause":calculation_cause("feeds.spindle_slowed", 120.0, 188.5, Some(24000.))},
        ]));
        assert_eq!(note["severity"], "info");
        assert_eq!(note["title"], "Lower cutting speeds for 2 tools");
        assert!(note["op"].is_null() && note["setup"].is_null(), "{note}");
        let items: Vec<_> = rows(&note["items"])
            .map(|item| item["text"].as_str().unwrap())
            .collect();
        assert_eq!(
            items,
            [
                "T38 3 mm thread mill: 226.2 m/min, the material wants 400.1 m/min",
                "T12 10 mm 90° chamfer mill: 188.5 m/min, the material wants 400.1 m/min",
                // Its bound is where the spindle-limited search began.
                "T12 10 mm 90° chamfer mill: 120 m/min, no cut fits from 188.5 m/min up",
            ]
        );
        assert_eq!(note["items"][1]["target"]["op"], "op-2");
        assert_eq!(note["items"][2]["target"]["cause"]["limit"], 188.5);
        assert_eq!(note["count"], 3);
    }

    /// Tools whose spindles stop at different speeds name no one speed, and
    /// a sentence that reads like a speed limit is not one without its cause.
    #[test]
    fn a_slow_spindle_reads_only_its_typed_causes() {
        let tool = json!({"id":"t1", "number":1, "description":"6 mm flat"});
        let note = slow_spindle_issue(json!([
            {"op":"op-1", "tool":tool,
             "cause":calculation_cause("feeds.spindle_top_speed", 80.0, 400.1, Some(10000.))},
            {"op":"op-2", "tool":{"id":"t2"},
             "cause":calculation_cause("feeds.spindle_top_speed", 80.0, 400.1, Some(12000.))},
        ]));
        assert_eq!(note["title"], "The spindle's top speed slows 2 tools");
        assert_eq!(
            note["items"][1]["text"],
            "This tool: 80 m/min, the material wants 400.1 m/min"
        );
        let words = slow_spindle_issue(json!([{"op":"op-1",
            "text":"T1 6 mm flat: Spindle maximum 24000 rpm limits cutting speed to 80.0 m/min, below the profile minimum of 400.1 m/min."}]));
        assert_eq!(words["title"], "2 speed limit notes");
        assert!(words["items"].as_array().unwrap().is_empty(), "{words}");
    }

    /// A cutter that rubs is read from its typed cause: reworded it still
    /// rubs with its own numbers, the cause's words alone do not, and causes
    /// in identical words stay separate items with their own measurements.
    #[test]
    fn a_rubbing_cutter_reads_its_typed_causes() {
        let snapshot = snapshot();
        let job = Job::new(&snapshot);
        let words = "Actual maximum chip thickness 0.0084 mm is below the chipload range minimum 0.0748 mm at this stepover; the cutter may rub.";
        let row = |extra: Value| {
            let mut row = json!({"id":"note:6","severity":"info","source":"plan","kind":"rubbing",
                "text":words,"target":{"op":"op1","setup":"top"}});
            for (key, value) in extra.as_object().unwrap() {
                row[key] = value.clone();
            }
            present(&job, vec![row])
        };
        let one = row(json!({"cause":thin_chip(0.002, 0.01, "Reworded.")}));
        assert_eq!(
            one[0]["title"],
            "The feed is too light: the cutter will rub"
        );
        assert_eq!(one[0]["severity"], "warn");
        assert_eq!(
            one[0]["detail"],
            "Each tooth takes only 0.002 mm at this stepover, less than the 0.01 mm this cutter needs to cut cleanly. Increase the feed or the stepover."
        );
        // Not overridden, so no feed to undo.
        assert!(one[0]["fixes"].as_array().unwrap().is_empty(), "{one:#?}");

        let untyped = row(json!({}));
        assert_ne!(untyped[0]["title"], one[0]["title"]);
        assert_eq!(untyped[0]["severity"], "info");

        let target = |observed: f64| json!({"op":"op1","setup":"top","cause":thin_chip(observed, 0.0748, words)});
        let two = row(json!({"count":2, "text":"2 rubbing notes",
            "targets":[target(0.0084), target(0.031)]}));
        let [issue] = two.as_slice() else {
            panic!("{two:#?}");
        };
        assert_eq!(issue["detail"], "Increase the feed or the stepover.");
        assert_eq!(issue["count"], 2);
        let items: Vec<_> = rows(&issue["items"])
            .map(|item| item["text"].as_str().unwrap())
            .collect();
        assert_eq!(
            items,
            [
                "Each tooth takes only 0.0084 mm at this stepover, less than the 0.0748 mm this cutter needs to cut cleanly.",
                "Each tooth takes only 0.031 mm at this stepover, less than the 0.0748 mm this cutter needs to cut cleanly.",
            ]
        );
    }

    /// A toolpath the vise holds above the part's bottom is one note at
    /// that toolpath; the coverage summary does not say it again.
    #[test]
    fn a_toolpath_stopped_above_the_vise_is_one_note() {
        let snapshot = json!({"setups":[{"id":"top","name":"Top","ops":[
            {"id":"op-4","n":4,"name":"Mill outside profile"},
        ]}]});
        let raw = vec![
            json!({"id":"coverage:viseStopped","severity":"info","source":"coverage","cause":"viseStopped","count":1}),
            json!({"id":"note:1","severity":"info","source":"plan","kind":"vise","count":1,
                "text":"Mill outside profile: stops at Z-7.0, above the vise jaws. The lowest 6.0 mm of the part is left for another setup.",
                "target":{"op":"op-4","name":"Mill outside profile"},
                "targets":[{"op":"op-4","name":"Mill outside profile"}]}),
        ];
        let issues = present(&Job::new(&snapshot), raw);
        assert_eq!(issues.len(), 1, "{issues:#?}");
        let vise = &issues[0];
        assert_eq!(vise["severity"], "info");
        assert_eq!(vise["op"]["id"], "op-4");
        assert_eq!(vise["title"], "Stops at Z-7, above the vise jaws");
    }

    fn summary(cause: &str, severity: &str, count: u64) -> Value {
        json!({"id":format!("coverage:{cause}"),"severity":severity,"source":"coverage",
            "cause":cause,"count":count,"target":null,"at":null,"acceptable":false})
    }

    /// A coverage summary reads from its typed cause and count and keeps
    /// both; it goes when the toolpaths it counts are listed.
    #[test]
    fn coverage_summaries_read_their_cause_and_do_not_repeat() {
        let snapshot = json!({"setups":[{"id":"top","name":"Top","ops":[]}]});
        let raw = vec![
            summary("leftOut", "warn", 1),
            summary("switchedOff", "warn", 3),
            summary("viseStopped", "info", 2),
        ];
        let issues = present(&Job::new(&snapshot), raw.clone());
        let read: Vec<_> = issues
            .iter()
            .map(|i| {
                (
                    i["cause"].as_str().unwrap(),
                    i["title"].as_str().unwrap(),
                    i["count"].clone(),
                )
            })
            .collect();
        assert_eq!(
            read,
            [
                ("leftOut", "1 toolpath not in the program", json!(1)),
                ("switchedOff", "3 operations switched off", json!(3)),
                (
                    "viseStopped",
                    "2 operations stopped above the vise",
                    json!(2)
                ),
            ],
            "{issues:#?}"
        );
        // Listed toolpaths of each cause stand in for its summary.
        let mut listed = raw;
        listed.extend([
            json!({"id":"note:1","severity":"warn","source":"plan","kind":"leftOut",
                "reason":"Reworded.","target":{"op":"x"}}),
            json!({"id":"note:2","severity":"warn","source":"plan","kind":"switchedOff",
                "reason":"Reworded.","target":{"op":"y","name":"Y"}}),
            json!({"id":"note:3","severity":"info","source":"plan","kind":"vise",
                "text":"Reworded. Again.","target":{"op":"z"}}),
        ]);
        let issues = present(&Job::new(&snapshot), listed);
        assert_eq!(issues.len(), 3, "{issues:#?}");
        assert!(
            issues.iter().all(|i| i.get("cause").is_none()),
            "{issues:#?}"
        );
    }

    /// Switched-off toolpaths are known by id with their own reasons: names
    /// and reasons alike in words, or using the summary's words, change
    /// neither the count nor any reason.
    #[test]
    fn switched_off_toolpaths_keep_their_identity_and_reasons() {
        let snapshot = json!({"setups":[{"id":"top","name":"Top","ops":[
            {"id":"a1","n":1,"name":"Finish floor","enabled":false},
            {"id":"a2","n":2,"name":"Finish floor","enabled":false},
            {"id":"a3","n":3,"name":"Operations switched off","enabled":false},
        ]}]});
        let target =
            |id: &str, name: &str, reason: &str| json!({"op":id,"name":name,"reason":reason});
        let note = |targets: Vec<Value>| {
            json!({"id":"note:0","severity":"warn","source":"plan","kind":"switchedOff",
                "count":targets.len(),"text":"Any words","target":targets[0],"targets":targets})
        };
        let same = "No pass reaches material.";
        let issues = present(
            &Job::new(&snapshot),
            vec![note(vec![
                target("a1", "Finish floor", same),
                target("a2", "Finish floor", same),
                target(
                    "a3",
                    "Operations switched off",
                    "It was switched off: no tool fits.",
                ),
            ])],
        );
        let [issue] = issues.as_slice() else {
            panic!("{issues:#?}");
        };
        assert_eq!(issue["count"], 3);
        assert_eq!(issue["title"], "3 suggested toolpaths were switched off");
        let items: Vec<_> = rows(&issue["items"])
            .map(|item| {
                (
                    item["target"]["op"].as_str().unwrap(),
                    item["text"].as_str().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            items,
            [
                ("a1", "Finish floor: No pass reaches material."),
                ("a2", "Finish floor: No pass reaches material."),
                (
                    "a3",
                    "Operations switched off: It was switched off: no tool fits."
                ),
            ]
        );
        assert_eq!(issue["fixes"][0]["commands"].as_array().unwrap().len(), 3);

        // One toolpath reads its reason as the detail, renamed or not.
        for name in ["Finish floor", "Renamed: floor pass"] {
            let issues = present(
                &Job::new(&snapshot),
                vec![note(vec![target("a1", name, "Prepare the wall first")])],
            );
            assert_eq!(issues[0]["title"], "Switched off: it couldn't be planned");
            assert_eq!(issues[0]["detail"], "Prepare the wall first.");
            assert_eq!(issues[0]["fixes"][0]["commands"][0]["target"], "a1");
        }
    }
}
