//! Turns the raw issue rows (readiness blockers, planner refusals, plan notes
//! and verification findings) into what a machinist can act on: a short
//! plain-language title, what to do about it, the setup and toolpath it
//! belongs to, duplicates merged, numbers rounded, and one-click fixes where
//! the edit is known.
//!
//! Only `serde_json` is used here, so the rules stay easy to test.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};

/// The machine profile a 3-axis job falls back to. Matches
/// `chipwise_cam::cutting::DEFAULT_MACHINE`; a test pins the two together.
pub(crate) const DEFAULT_MACHINE: &str = "generic-mill";

/// Names and order of the job's setups and toolpaths, from the snapshot.
pub(crate) struct Job<'a> {
    setups: Vec<(&'a str, &'a str)>,
    ops: BTreeMap<&'a str, Op<'a>>,
    machine: Option<&'a str>,
    material: Option<&'a str>,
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
            material: snapshot["settings"]["material"].as_str(),
        }
    }

    fn op(&self, id: &Value) -> Option<Op<'a>> {
        id.as_str().and_then(|id| self.ops.get(id)).copied()
    }

    fn op_named(&self, name: &str) -> Option<Op<'a>> {
        self.ops.values().find(|op| op.name() == name).copied()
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
    // A summary that only repeats another row goes when that row is there.
    let has_switched_off = out.iter().any(|issue| issue["kind"] == "switchedOff");
    out.retain(|issue| !(issue["duplicate"] == true && has_switched_off));
    link_causes(job, &mut out);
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
            // A consequence follows what causes it within its setup.
            !issue["causedBy"].is_null(),
            op,
        )
    };
    out.sort_by_key(order);
    for issue in &mut out {
        if let Some(fields) = issue.as_object_mut() {
            for key in [
                "mergeOp",
                "generic",
                "duplicate",
                "gripFace",
                "gripDepth",
                "deletedOp",
                "cleanupDeleted",
                "flipLeftover",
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

/// Rows about one toolpath merge when they say the same thing; a planner
/// refusal and the readiness blocker for the same toolpath are one problem.
fn merge_key(issue: &Value) -> (String, String, String) {
    let op = issue["op"]["id"].as_str().unwrap_or_default().to_owned();
    let setup = issue["setup"]["id"].as_str().unwrap_or_default().to_owned();
    let topic = if !op.is_empty() && issue["mergeOp"] == true {
        "op-failure".to_owned()
    } else {
        issue["title"].as_str().unwrap_or_default().to_owned()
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
        if !items.iter().any(|i| i["text"] == item["text"]) {
            items.push(item.clone());
        }
    }
    existing["items"] = json!(items);
    existing["acceptable"] = json!(false);
    existing["count"] = json!(
        existing["count"]
            .as_u64()
            .unwrap_or(1)
            .max(issue["count"].as_u64().unwrap_or(1))
    );
}

/// A blocker that only exists because another toolpath failed says so, and
/// points at it, so the list reads "fix this first".
fn link_causes(job: &Job, issues: &mut [Value]) {
    let cleanups: Vec<(String, String)> = issues
        .iter()
        .filter(|issue| issue["cleanupDeleted"] == true)
        .filter_map(|issue| {
            Some((
                issue["setup"]["id"].as_str()?.to_owned(),
                issue["id"].as_str()?.to_owned(),
            ))
        })
        .collect();
    for issue in issues
        .iter_mut()
        .filter(|issue| issue["flipLeftover"] == true)
    {
        if let Some((_, cause)) = cleanups
            .iter()
            .find(|(setup, _)| issue["setup"]["id"] == setup.as_str())
        {
            issue["causedBy"] = json!(cause);
        }
    }
    let failed: BTreeMap<String, String> = issues
        .iter()
        .filter(|issue| issue["mergeOp"] == true)
        .filter_map(|issue| {
            Some((
                issue["op"]["id"].as_str()?.to_owned(),
                issue["id"].as_str()?.to_owned(),
            ))
        })
        .collect();
    for issue in issues.iter_mut() {
        let Some(face) = issue["gripFace"].as_u64() else {
            continue;
        };
        let cause = job.ops.values().find(|op| {
            failed.contains_key(op.id())
                && op.setup != issue["setup"]["id"].as_str().unwrap_or_default()
                && rows(&op.view["targets"]["faces"]).any(|f| {
                    f.as_u64() == Some(face) || f.as_str() == Some(&format!("face-{face}"))
                })
        });
        if let Some(op) = cause {
            issue["causedBy"] = json!(failed[op.id()]);
            issue["detail"] = json!(format!(
                "After the flip the vise grips face {face}, but \u{201c}{}\u{201d} failed, so that wall isn't cut to the grip depth{}. \
                 Fix that toolpath and this clears, or hold the part in soft jaws or on a screwed plate.",
                op.name(),
                issue["gripDepth"].as_str().unwrap_or_default(),
            ));
        }
    }
}

/// One raw row as a machinist reads it.
fn rewrite(job: &Job, row: Value) -> Value {
    let target = &row["target"];
    let op = job.op(&target["op"]);
    let raw_text = row["text"].as_str().unwrap_or_default();
    let simulation_op = simulation_op(raw_text).and_then(|name| job.op_named(name));
    let op = op.or(simulation_op);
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
    ] {
        if let Some(value) = row.get(key) {
            issue.insert(key.into(), value.clone());
        }
    }
    let mut issue = Value::Object(issue);
    issue["setup"] = setup_id.map_or(
        Value::Null,
        |id| json!({"id":id, "name":job.setup_name(id).unwrap_or(id)}),
    );
    issue["op"] = op.map_or(Value::Null, |op| json!({"id":op.id(), "name":op.name()}));
    issue["deletedOp"] = json!(target["op"].is_string() && op.is_none());
    issue["at"] = round_at(&row["at"]);
    issue["count"] = json!(row["count"].as_u64().unwrap_or(1));
    issue["items"] = json!(items(&row));
    issue["fixes"] = json!(fixes_from_row(&row, op));
    let (title, detail) = explain(job, &row, &text, op, &mut issue);
    issue["title"] = json!(title);
    issue["detail"] = json!(detail);
    issue
}

/// The per-target lines of a grouped plan note, when they differ.
fn items(row: &Value) -> Vec<Value> {
    rows(&row["targets"])
        .filter_map(|target| {
            let text = target["text"].as_str()?;
            Some(json!({"text":plain(text, None, None), "target":target}))
        })
        .collect()
}

/// One-click fixes the raw row already carries: a planner patch for a
/// toolpath, or a fix a verification finding names.
fn fixes_from_row(row: &Value, op: Option<Op>) -> Vec<Value> {
    let mut fixes = Vec::new();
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

/// Name of the toolpath a "Simulation unavailable" message is about.
fn simulation_op(text: &str) -> Option<&str> {
    let (_, rest) = text.split_once(" at operation \"")?;
    rest.split_once('"').map(|(name, _)| name)
}

fn quoted(text: &str) -> Vec<&str> {
    text.split('"').skip(1).step_by(2).collect()
}

fn number_after<'t>(text: &'t str, marker: &str) -> Option<&'t str> {
    let rest = &text[text.find(marker)? + marker.len()..];
    let end = rest
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'))
        .unwrap_or(rest.len());
    Some(rest[..end].trim_end_matches('.')).filter(|n| !n.is_empty())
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
                if action["patch"].is_object() {
                    add_fix(
                        issue,
                        json!({"label":label,
                        "commands":[{"action":"edit","target":op.map(|op| op.id()),"body":action["patch"]}]}),
                    );
                } else if let Some(field) = action["field"].as_str() {
                    add_fix(issue, json!({"label":label, "field":field}));
                }
            }
            let detail = plain(
                refusal["detail"].as_str().unwrap_or_default(),
                op_name,
                None,
            );
            let title = refusal["title"].as_str().unwrap_or(text);
            return (title.to_owned(), explain_detail(&detail));
        }
        return (text.to_owned(), String::new());
    }
    if text.contains("No admissible entry, lead-in or link reaches this piece") {
        issue["mergeOp"] = json!(op.is_some());
        let stock = text
            .split_once("Incoming stock stands ")
            .map(|(_, rest)| format!(" Leftover stock stands {rest}"))
            .unwrap_or_default();
        return (
            "No safe way into the cut".into(),
            format!(
                "Every ramp, lead-in and link the tool tried hits the stock, the vise or the machine.{stock} \
                 Give it more room: raise the clearance height, try another entry style, or rough an opening first."
            ),
        );
    }
    if text.contains("needs a locating wall cut reaching the required grip depth")
        || text.contains("needs a seating cut at the modeled plane")
    {
        let face = number_after(text, "Face ").and_then(|n| n.parse::<u64>().ok());
        if let Some(face) = face {
            issue["gripFace"] = json!(face);
        }
        let depth = number_after(text, " Z").map(|z| format!(" (Z{})", trim_number(z)));
        if let Some(depth) = &depth {
            issue["gripDepth"] = json!(depth);
        }
        let face = face.map_or_else(|| "a face".to_owned(), |f| format!("face {f}"));
        let seating = text.contains("seating cut");
        return (
            "The flip has nothing to clamp on".into(),
            if seating {
                format!(
                    "After the flip the part sits on {face}, but no toolpath in the first setup cuts that face flat. \
                     Fix the toolpath that faces it, or hold the part in soft jaws or on a screwed plate."
                )
            } else {
                format!(
                    "After the flip the vise grips {face}, but no toolpath in the first setup cuts that wall down to the grip depth{}. \
                     Fix the toolpath that cuts it, or hold the part in soft jaws or on a screwed plate.",
                    depth.unwrap_or_default()
                )
            },
        );
    }
    if let Some(rest) = text.strip_prefix("Simulation unavailable: ") {
        if rest.starts_with("Machine collision") {
            let names = quoted(rest);
            let body = names.first().copied().unwrap_or("machine");
            let machine = job.machine.unwrap_or("selected");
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
                        .map(|n| format!(" before \u{201c}{n}\u{201d} starts"))
                        .unwrap_or_default(),
                ),
            );
        }
        return ("Can't simulate this setup".into(), sentence(rest));
    }
    if row["kind"] == "machine_fit" {
        // Every setup reports the same fit; one row says it for the job.
        issue["setup"] = Value::Null;
        if let Some(fix) = job
            .other_machine_fix()
            .filter(|_| issue["fixes"].as_array().is_none_or(Vec::is_empty))
        {
            add_fix(issue, fix);
        }
        let detail = text
            .split_once(": the machine leaves ")
            .map(|(held, room)| {
                let held = held.split_once(" don't fit").map_or(held, |(held, _)| held);
                format!(
                    "{held} need more room: the {} leaves {}",
                    job.machine.unwrap_or("selected"),
                    room.replace(" at the ", " at its ")
                )
            })
            .unwrap_or_else(|| text.to_owned());
        return ("The part doesn't fit on this machine".into(), detail);
    }
    if text.starts_with("A required cleanup cut has no toolpath") && issue["deletedOp"] == true {
        issue["cleanupDeleted"] = json!(true);
        return (
            "The flip's cleanup toolpath was deleted".into(),
            "After the flip, the automatic setup needs a toolpath here to cut away what the first setup left. \
             Undo the delete, or add an outside profile toolpath to this setup."
                .into(),
        );
    }
    // The cleanup cut is there but switched off (by hand, or deferred from
    // a verification fix): say so, and switch it back on in one click.
    if text.starts_with("A required cleanup cut has no toolpath")
        && let Some(op) = op.filter(|op| op.view["enabled"] == false)
    {
        issue["fixes"] = json!([{"label":"Switch on",
            "commands":[{"action":"edit","target":op.id(),"body":{"enabled":true}}]}]);
        return (
            format!("“{}” is switched off, but the flip needs it", op.name()),
            "After the flip, this setup needs it to cut away what the first setup left. \
             Switch it back on."
                .into(),
        );
    }
    if text.contains("in the automatic flip cleanup")
        || text.contains("outside the automatic flip cleanup")
    {
        issue["flipLeftover"] = json!(true);
        let title = if text.contains("outside the automatic flip cleanup") {
            "Stock from the first setup isn't cleaned up after the flip"
        } else {
            "The flip cleanup leaves too much stock"
        };
        let near = text
            .split_once("Near ")
            .and_then(|(_, rest)| rest.split_once(", centred"))
            .map(|(near, _)| near.to_lowercase());
        let amount = number_after(text, "up to ").map(trim_number);
        let detail = match (amount, near) {
            (Some(amount), Some(near)) => format!(
                "Up to {amount} mm is left near the {near}. Click to see where. Add a toolpath in this setup that reaches it, or accept it."
            ),
            _ => sentence(text.split_once(". ").map_or("", |(_, d)| d)),
        };
        return (title.into(), detail);
    }
    if text.starts_with("workholding") || text.contains("Holding factor") {
        let support = number_after(text, "Support ");
        let overhang = number_after(text, "Cut overhang ");
        let mut why = Vec::new();
        if let Some(support) = support {
            why.push(format!("only {support}% of the part rests on supports"));
        }
        if let Some(overhang) = overhang {
            why.push(format!(
                "cuts reach {} mm beyond the jaws",
                trim_number(overhang)
            ));
        }
        let heaviest = text
            .split_once("Heaviest op ")
            .and_then(|(_, rest)| rest.split_once(" at "))
            .map(|(name, _)| name);
        return (
            "The part is lightly held".into(),
            format!(
                "In this setup {}, so it could shift{}. Take lighter cuts, or support it better: soft jaws, parallels under the overhang, or a plate.",
                if why.is_empty() {
                    "the grip is weak".to_owned()
                } else {
                    why.join(" and ")
                },
                heaviest
                    .map(|n| format!(" during \u{201c}{n}\u{201d}"))
                    .unwrap_or_default(),
            ),
        );
    }
    if let Some((place, rest)) = text.split_once(" leaves a ")
        && let Some((radius, rest)) = rest.split_once(" mm radius and ")
        && let Some((left, _)) = rest.split_once(" mm of material")
    {
        let place = place
            .split_once(" at setup ")
            .map_or(place, |(name, _)| name);
        issue["items"] = json!([{"text":place, "target":issue["target"], "at":issue["at"],
            "accept": if issue["acceptable"] == true { issue["accept"].clone() } else { Value::Null }}]);
        return (
            format!("Inside corners stay round ({radius} mm radius)"),
            format!(
                "The cutter can't reach into these corners and leaves up to {left} mm of material. \
                 Add a smaller cutter for the corners, or accept them if a {radius} mm radius is fine."
            ),
        );
    }
    if row["source"] == "coverage" {
        let many = |one: &str, many: &str| {
            text.strip_suffix(many)
                .or_else(|| text.strip_suffix(one))
                .map(str::trim)
        };
        if many(" operation switched off", " operations switched off").is_some() {
            // The switched-off row lists each one with its reason and a
            // switch-on button; this summary only repeats it.
            issue["duplicate"] = json!(true);
            return (text.to_owned(), String::new());
        }
        if many(
            " feature without its own cut",
            " features without their own cut",
        )
        .is_some()
        {
            return (
                text.to_owned(),
                "Roughing reaches them, but no finishing toolpath is aimed at each one, so their size and finish aren't checked. \
                 Each is listed in this panel: select one to add a toolpath, or leave it if roughing is good enough."
                    .into(),
            );
        }
        if many(
            " operation stopped above the vise",
            " operations stopped above the vise",
        )
        .is_some()
        {
            return (
                text.to_owned(),
                "The vise jaws are in the way, so these toolpaths stop short of full depth. \
                 Raise the part on parallels, or let the flip cut the rest from the other side."
                    .into(),
            );
        }
    }
    if let Some(count) = text.strip_suffix(" places with material left") {
        return (
            format!("{count} places with material left"),
            "The simulation shows them on the part; the ones it can point to are listed here. Add a toolpath that reaches them, or accept them if they're fine.".into(),
        );
    }
    if text.contains("machine profile does not declare") {
        let coolant = text
            .split_once("recommends ")
            .and_then(|(_, rest)| rest.split_once('.'))
            .map_or("coolant", |(name, _)| name);
        let machine = job.machine.unwrap_or("selected");
        let material = job.material.unwrap_or("This material");
        let fallback = text
            .split_once("Automatic coolant uses ")
            .map(|(_, rest)| rest.trim_end_matches('.'))
            .map_or("other coolant", |used| {
                if used == "off" { "no coolant" } else { used }
            });
        return (
            format!("No {coolant} coolant on this machine"),
            format!(
                "{} usually runs with {coolant}, but the {machine} machine has none listed, so the program uses {fallback}. \
                 If your machine has {coolant}, add it to the machine in the Shop.",
                capitalise(material)
            ),
        );
    }
    if let Some(actual) = number_after(text, "Actual maximum chip thickness ") {
        let minimum = number_after(text, "chipload range minimum ").unwrap_or("?");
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
                "You set the feed to {} mm/min. Use the calculated feed, or increase the stepover.",
                trim_number(&feed.to_string())
            )
        } else {
            "Increase the feed or the stepover.".into()
        };
        issue["severity"] = json!("warn");
        return (
            "The feed is too light: the cutter will rub".into(),
            format!(
                "Each tooth takes only {} mm at this stepover, less than the {} mm this cutter needs to cut cleanly. {advice}",
                trim_number(actual),
                trim_number(minimum)
            ),
        );
    }
    if text.contains("No verified operation explicitly targets the feature") {
        let feature = text
            .split_once(": ")
            .map_or("This feature", |(name, _)| name);
        return (
            format!("{feature} is only roughed"),
            "Roughing reaches it, but no finishing toolpath is aimed at it, so its size and finish aren't checked. \
             Select it to add a finishing toolpath, or leave it if roughing is good enough."
                .into(),
        );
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
        if detail.contains("No verified operation explicitly targets") {
            return (
                format!("{count} {things} are only roughed"),
                "Roughing reaches them, but no finishing toolpath is aimed at them, so their size and finish aren't checked. \
                 Select one to add a finishing toolpath, or leave them if roughing is good enough."
                    .into(),
            );
        }
        if detail.is_empty() {
            return (
                format!("{count} {things} need a look"),
                "Each one says why below. Click one to see it on the part.".into(),
            );
        }
        return (format!("{count} {things}"), explain_detail(&detail));
    }
    match text.split_once(". ") {
        Some((title, detail)) if title.len() < 90 => (title.to_owned(), sentence(detail)),
        _ => (text.to_owned(), String::new()),
    }
}

fn switched_off(row: &Value, op: Option<Op>, issue: &mut Value) -> (String, String) {
    let mut ids = BTreeSet::new();
    let mut items = Vec::new();
    for target in rows(&row["targets"]).chain(std::iter::once(&row["target"])) {
        let Some(id) = target["op"].as_str() else {
            continue;
        };
        if !ids.insert(id.to_owned()) {
            continue;
        }
        let name = target["name"].as_str().unwrap_or("Toolpath");
        let reason = target["text"]
            .as_str()
            .or_else(|| row["detail"].as_str())
            .map(|reason| plain(reason, Some(name), None))
            .filter(|reason| !reason.is_empty() && !reason.contains(" switched off"));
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
            "They couldn't be planned on this job, so the program leaves their cuts undone. \
             Each one says why below. Fix the cause and switch it back on, or delete it if you don't need it."
                .into(),
        )
    } else {
        let reason = items
            .first()
            .and_then(|item| item["text"].as_str())
            .and_then(|text| text.split_once(": "))
            .map(|(_, reason)| sentence(reason))
            .unwrap_or_default();
        if let Some(id) = op
            .map(|op| op.id())
            .or_else(|| ids.iter().next().map(String::as_str))
        {
            issue["fixes"] = json!([{"label":"Switch on",
                "commands":[{"action":"edit","target":id,"body":{"enabled":true}}]}]);
        }
        issue["items"] = json!([]);
        (
            "Switched off: it couldn't be planned".into(),
            format!(
                "{reason} Fix the cause and switch it back on, or delete it if you don't need it."
            )
            .trim_start()
            .to_owned(),
        )
    }
}

/// Refusal details read as advice; keep them but drop generic noise.
fn explain_detail(detail: &str) -> String {
    if detail.contains("No admissible entry, lead-in or link reaches this piece") {
        let stock = detail
            .split_once("Incoming stock stands ")
            .map(|(_, rest)| format!(" Leftover stock stands {rest}"))
            .unwrap_or_default();
        return format!(
            "Every ramp, lead-in and link the tool tried hits the stock, the vise or the machine.{stock} \
             Give it more room: raise the clearance height, try another entry style, or rough an opening first."
        );
    }
    if detail.is_empty() {
        String::new()
    } else {
        sentence(detail)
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
/// "Name (Stage) at [x, y, z] mm — " prefix.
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
    if let Some(rest) = rest.strip_prefix(" at [")
        && let Some((_, rest)) = rest.split_once(']')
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
        let raw = "Mill outside profile (Link): Mill outside profile (Linking) at [33.10793869029726, -46.3, 16] mm \u{2014} No admissible entry, lead-in or link reaches this piece. Check the stock opening.";
        assert_eq!(
            plain(raw, Some("Mill outside profile"), None),
            "No admissible entry, lead-in or link reaches this piece. Check the stock opening."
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

    fn snapshot() -> Value {
        json!({
            "settings":{"machine":{"profileId":"xyzac-table-table"},"material":"aluminum"},
            "setups":[
                {"id":"top","name":"Top","ops":[
                    {"id":"op1","n":1,"name":"Face stock"},
                    {"id":"op2","n":2,"name":"Rough","params":{"feed":{"value":500.0,"source":"override"}}},
                    {"id":"op3","n":3,"name":"Mill outside profile","targets":{"faces":[0,10,12]},
                     "refusal":{"title":"No clear approach to the cut","detail":"","at":{"frame":"setup","xyz":[95.123,-4.3,-10.0]},
                        "actions":[{"label":"Review cutter…","field":"toolId"}]}},
                    {"id":"ff1","n":4,"name":"Finish floor Z-11","enabled":false},
                    {"id":"ff2","n":5,"name":"Finish floor Z-18","enabled":false},
                ]},
                {"id":"bottom","name":"bottom","ops":[]},
            ],
        })
    }

    fn raw() -> Vec<Value> {
        let link = "Mill outside profile (Link): Mill outside profile (Linking) at [33.10793869029726, -46.3, 16] mm \u{2014} No admissible entry, lead-in or link reaches this piece. Check the stock opening, change the entry styles or increase clearance.";
        vec![
            json!({"id":"blocker:0","severity":"blocks-post","source":"readiness","text":link,"target":{"op":"op3"}}),
            json!({"id":"blocker:1","severity":"blocks-post","source":"readiness","text":"Setup bottom: Face 10 needs a locating wall cut reaching the required grip depth at setup top Z-20.00 mm within 0.10 mm. Restore the primary locating cuts or use a soft-jaw nest or a screwed plate.","target":{"setup":"bottom"}}),
            json!({"id":"blocker:2","severity":"blocks-post","source":"readiness","text":"Simulation unavailable: Machine collision or clearance violation between \"Right bearing stand\" and \"target\" at operation \"Face stock\", span 2, sample 0 at [-75.1, -50, 29.15000000000427] mm","target":{}}),
            json!({"id":"blocker:3","severity":"blocks-post","source":"readiness","text":link,"target":{"op":"op3"}}),
            json!({"id":"refusal:op3","severity":"warn","source":"planner","text":"Mill outside profile: No clear approach to the cut","target":{"op":"op3","setup":"top"}}),
            json!({"id":"note:5","severity":"info","source":"plan","kind":"coolant_fallback","text":"The aluminum material profile recommends flood. The xyzac-table-table machine profile does not declare flood. Automatic coolant uses off.","target":{"field":"coolant"}}),
            json!({"id":"note:6","severity":"info","source":"plan","kind":"rubbing","text":"Actual maximum chip thickness 0.0084 mm is below the chipload range minimum 0.0748 mm at this stepover; the cutter may rub. Enable radial chip thinning, increase stepover, or confirm CAM corrects the feed.","target":{"op":"op2","setup":"top"}}),
            json!({"id":"note:7","severity":"info","source":"plan","kind":"switchedOff","count":2,"text":"2 operations switched off: Finish floor Z-11, Finish floor Z-18",
                "target":{"op":"ff1","name":"Finish floor Z-11"},
                "targets":[{"op":"ff1","name":"Finish floor Z-11","text":"Finish floor Z-11: No pass reaches material."},
                           {"op":"ff2","name":"Finish floor Z-18","text":"Finish floor Z-18: Prepare the wall first."}]}),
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
                "The flip has nothing to clamp on",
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
        // The flip blocker points at the failed profile.
        assert_eq!(issues[2]["causedBy"], link["id"]);
        assert!(issues[2]["detail"].as_str().unwrap().contains("face 10"));
        assert!(
            issues[2]["detail"]
                .as_str()
                .unwrap()
                .contains("Mill outside profile")
        );
        assert!(issues[2]["detail"].as_str().unwrap().contains("(Z-20)"));
        // Collision names the toolpath and offers the 3-axis mill.
        assert_eq!(issues[0]["op"]["id"], "op1");
        assert_eq!(
            issues[0]["fixes"][0]["commands"][0]["body"]["machine"]["profileId"],
            DEFAULT_MACHINE
        );
        // Switched off: both listed with reasons and a switch-on each.
        let off = &issues[4];
        assert_eq!(off["items"].as_array().unwrap().len(), 2);
        assert_eq!(
            off["items"][1]["text"],
            "Finish floor Z-18: Prepare the wall first."
        );
        assert_eq!(off["fixes"][0]["commands"].as_array().unwrap().len(), 2);
        // Light feed: the user's feed override has a one-click undo.
        let rub = &issues[3];
        assert!(
            issues[5]["detail"]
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
    fn deleted_cleanup_fit_corners_and_grip_read_plainly() {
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
            "text":format!("Setup {setup}: The stock and vise (124 \u{d7} 84 mm, 150 mm vise) don't fit on the xyzac-table-table table: the machine leaves 92 mm clear across X at the Left cradle cheek. Choose a larger machine or a smaller fixture."),
            "target":{"setup":setup,"fix":{"settings":{"machine.profileId":DEFAULT_MACHINE}}}})
        };
        let corner = |n: u64, y: f64| {
            json!({"id":format!("problem:{n}"),"severity":"info","source":"verification","kind":"left",
            "text":format!("Slot corner {n} at setup X33.000, Y{y:.3}, Z-11 mm leaves a 5 mm radius and 2.07 mm of material at the corner."),
            "target":{"problem":n,"op":"op-s","setup":"top"},"at":{"setup":"top","xyz":[33.0,y,-11.0]},
            "acceptable":true,"accept":n})
        };
        let mut a = fit("top");
        a["id"] = json!("blocker:0");
        let mut b = fit("bottom");
        b["id"] = json!("blocker:1");
        let raw = vec![
            a,
            b,
            json!({"id":"blocker:2","severity":"blocks-post","source":"readiness",
                "text":"Setup bottom: A required cleanup cut has no toolpath. Review the tool reach and jaw clearance, or use soft jaws or a plate.",
                "target":{"setup":"bottom","op":"gone"}}),
            json!({"id":"blocker:3","severity":"blocks-post","source":"readiness",
                "text":"Excess stock remains in the automatic flip cleanup. Near fillet, centred at X 0.242, Y 83.76, Z -20.01 mm. Footprint spans 124 \u{d7} 84 mm, with up to 5.8 mm of excess stock.",
                "target":{"problem":5,"setup":"bottom"},"at":{"setup":"bottom","xyz":[0.242,83.76,-20.01]}}),
            json!({"id":"note:7","severity":"warn","source":"plan","kind":"workholding_adequacy_warning",
                "text":"Setup bottom workholding. Support 1.86% (178.7/9600 mm^2, flip supports). Cut overhang 50.16 mm. Heaviest op Face stock at 127 N tangential. Holding factor 1.98.",
                "target":{"setup":"bottom","op":"bf"}}),
            corner(1, 36.0),
            corner(2, 48.0),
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
                "The flip's cleanup toolpath was deleted",
                "The flip cleanup leaves too much stock",
                "The part is lightly held",
                "Inside corners stay round (5 mm radius)",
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
            "The stock and vise (124 \u{d7} 84 mm, 150 mm vise) need more room: the xyzac-table-table leaves 92 mm clear across X at its Left cradle cheek. Choose a larger machine or a smaller fixture."
        );
        assert_eq!(fit["fixes"][0]["label"], "Use the 3-axis mill");
        assert_eq!(
            fit["fixes"][0]["commands"][0]["body"],
            json!({"machine":{"profileId":DEFAULT_MACHINE}})
        );
        assert_eq!(issues[2]["causedBy"], issues[1]["id"]);
        assert!(
            issues[2]["detail"]
                .as_str()
                .unwrap()
                .starts_with("Up to 5.8 mm is left near the fillet.")
        );
        assert!(
            issues[3]["detail"]
                .as_str()
                .unwrap()
                .contains("only 1.86% of the part rests on supports")
        );
        assert!(
            issues[3]["detail"]
                .as_str()
                .unwrap()
                .contains("50.16 mm beyond the jaws")
        );
        let corners = &issues[4];
        assert_eq!(corners["items"].as_array().unwrap().len(), 2);
        assert_eq!(corners["items"][1]["accept"], 2);
        assert_eq!(corners["acceptable"], false);
        assert_eq!(corners["items"][0]["text"], "Slot corner 1");
        for issue in &issues {
            for key in ["deletedOp", "cleanupDeleted", "flipLeftover", "mergeOp"] {
                assert!(issue.get(key).is_none(), "{issue}");
            }
        }
        assert_eq!(
            round_numbers("X33.000, Y36.000, Z-10.95"),
            "X33, Y36, Z-10.95"
        );
    }

    #[test]
    fn a_switched_off_cleanup_cut_says_so_and_switches_back_on() {
        let snapshot = json!({"setups":[
            {"id":"top","name":"Top","ops":[]},
            {"id":"bottom","name":"Bottom (vise)","ops":[
                {"id":"bf","n":1,"name":"Face stock","enabled":false},
            ]},
        ]});
        let raw = vec![
            json!({"id":"blocker:0","severity":"blocks-post","source":"readiness",
            "kind":"flip_workholding_refused",
            "text":"Setup bottom: A required cleanup cut has no toolpath. Review the tool reach and jaw clearance, or use soft jaws or a plate.",
            "target":{"setup":"bottom","op":"bf","faces":[3]}}),
        ];
        let job = Job::new(&snapshot);
        let issues = present(&job, raw);
        assert_eq!(issues.len(), 1, "{issues:#?}");
        let issue = &issues[0];
        assert_eq!(
            issue["title"],
            "“Face stock” is switched off, but the flip needs it"
        );
        assert!(!issue["detail"].as_str().unwrap().contains("jaw clearance"));
        assert_eq!(
            issue["fixes"],
            json!([{"label":"Switch on",
                "commands":[{"action":"edit","target":"bf","body":{"enabled":true}}]}])
        );
    }

    #[test]
    fn coverage_summaries_say_what_to_do_and_do_not_repeat() {
        let snapshot = json!({"setups":[{"id":"top","name":"Top","ops":[
            {"id":"a1","n":1,"name":"Finish floor Z-11","enabled":false},
            {"id":"a2","n":2,"name":"Finish floor Z-18","enabled":false},
        ]}]});
        let raw = vec![
            json!({"id":"unfinished:0","severity":"warn","source":"coverage","text":"2 operations switched off"}),
            json!({"id":"unfinished:1","severity":"warn","source":"coverage","text":"10 features without their own cut"}),
            json!({"id":"note:2","severity":"warn","source":"plan","kind":"switchedOff","count":2,
                "text":"2 operations switched off: Finish floor Z-11, Finish floor Z-18","target":{"op":"a1","name":"Finish floor Z-11"},
                "targets":[{"op":"a1","name":"Finish floor Z-11","text":"No pass reaches material."},{"op":"a2","name":"Finish floor Z-18","text":"Prepare the wall."}]}),
            json!({"id":"note:3","severity":"info","source":"plan","kind":"fillet","count":4,"text":"4 fillet notes",
                "detail":"General roughing targets this area. No verified operation explicitly targets the feature.",
                "targets":[{"feature":"fillets:1"}]}),
            json!({"id":"note:4","severity":"info","source":"plan","kind":"step_level","count":3,"text":"3 step level notes",
                "targets":[{"feature":"s:1","text":"Step 1: below the vise"},{"feature":"s:2","text":"Step 2: below the vise"}]}),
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
                "10 features without their own cut",
                "2 suggested toolpaths were switched off",
                "4 fillets are only roughed",
                "3 step levels need a look",
            ],
            "{issues:#?}"
        );
        for issue in &issues {
            assert!(!issue["detail"].as_str().unwrap().is_empty(), "{issue}");
        }
        assert_eq!(issues[3]["items"].as_array().unwrap().len(), 2);
    }
}
