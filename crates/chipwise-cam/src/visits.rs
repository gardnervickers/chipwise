//! One roughing operation that cuts from several locked orientations: 3+2
//! roughing, or 3+1 on a machine with one rotary axis.
//!
//! The operation lists its orientations. Planning gives each orientation a
//! visit of its own, an ordinary indexed operation that cuts the stock the
//! visits before it left, and joins them in the program as indexed
//! operations are joined. The returned plan shows the one operation again:
//! its outcome sums its visits, and the program keeps each visit's
//! toolpath, which posts at that visit's rotary index.

use std::collections::BTreeMap;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{Job, Operation, OperationOutcome, Orientation, Planned, spec};

/// The most orientations one operation lists; each visit's id ends in
/// its place in the list.
const MAX_ORIENTATIONS: usize = 256;

/// The visits planned for each multi-orientation operation, by its id.
#[derive(Clone, Debug, Default)]
pub(crate) struct Visits {
    groups: Vec<(String, Vec<String>)>,
    /// Operations whose orientation list could not be read, with why.
    unreadable: Vec<(String, String)>,
}

impl Visits {
    pub(crate) fn is_empty(&self) -> bool {
        self.groups.is_empty() && self.unreadable.is_empty()
    }

    /// Each visit's operation id and the operation it is a visit of.
    pub(crate) fn parents(&self) -> BTreeMap<String, String> {
        self.groups
            .iter()
            .flat_map(|(parent, children)| {
                children
                    .iter()
                    .map(move |child| (child.clone(), parent.clone()))
            })
            .collect()
    }
}

/// The orientations a roughing operation cuts from, when it lists more
/// than none, or why the list cannot be read.
fn orientations(operation: &Operation) -> Option<Result<Vec<Orientation>, String>> {
    if operation.kind != spec::targets::ROUGHING {
        return None;
    }
    let listed = read(operation.overrides.get(spec::adaptive::ORIENTATIONS)?);
    match listed {
        Ok(listed) => (!listed.is_empty()).then_some(Ok(listed)),
        Err(reason) => Some(Err(reason)),
    }
}

fn read(value: &Value) -> Result<Vec<Orientation>, String> {
    match serde_json::from_value::<Vec<Orientation>>(value.clone()) {
        Ok(listed) if listed.len() > MAX_ORIENTATIONS => Err(format!(
            "At most {MAX_ORIENTATIONS} orientations; {} are listed",
            listed.len()
        )),
        Ok(listed) => Ok(listed),
        Err(error) => Err(format!("Orientations cannot be read: {error}")),
    }
}

/// Why a saved orientation list cannot be planned, if it cannot.
pub fn orientations_problem(value: &Value) -> Option<String> {
    read(value).err()
}

/// A stable id for one visit of an operation, in the UUID form operation
/// ids take. An operation's visits share all but the last byte, which is
/// the visit's place in the list, so planning, which orders unordered
/// operations by id, keeps them together and in the listed order.
fn visit_id(parent: &str, index: usize) -> String {
    let digest = Sha256::digest(format!("{parent}/visits").as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    bytes[15] = u8::try_from(index).expect("orientations are capped");
    uuid::Builder::from_random_bytes(bytes)
        .into_uuid()
        .to_string()
}

fn label(orientation: &Orientation) -> String {
    match orientation {
        Orientation::Rotary { a, b, c } => [("A", a), ("B", b), ("C", c)]
            .into_iter()
            .filter_map(|(name, angle)| angle.map(|angle| format!("{name}{angle:.0}")))
            .collect::<Vec<_>>()
            .join(" "),
        Orientation::ToolAxis { axis, .. } => {
            format!("axis {:.2} {:.2} {:.2}", axis[0], axis[1], axis[2])
        }
    }
}

/// Replace each multi-orientation operation with one visit per
/// orientation, in its place and in its order.
pub(crate) fn expand(job: &mut Job) -> Visits {
    let mut visits = Visits::default();
    let mut operations = Vec::with_capacity(job.operations.len());
    for operation in job.operations.drain(..) {
        let listed = match orientations(&operation) {
            Some(Ok(listed)) => listed,
            Some(Err(reason)) => {
                visits.unreadable.push((operation.id.clone(), reason));
                operations.push(operation);
                continue;
            }
            None => {
                operations.push(operation);
                continue;
            }
        };
        let mut children = Vec::new();
        for (index, orientation) in listed.iter().enumerate() {
            let mut visit = operation.clone();
            visit.id = visit_id(&operation.id, index);
            visit.overrides.remove(spec::adaptive::ORIENTATIONS);
            visit.orientation = Some(*orientation);
            visit.name = format!("{} {}", operation.name, label(orientation));
            children.push(visit.id.clone());
            operations.push(visit);
        }
        visits.groups.push((operation.id.clone(), children));
    }
    job.operations = operations;
    visits
}

/// Show each multi-orientation operation as one again: its own entry in
/// the job, its outcome from its visits', and its resolved geometry. The
/// visits' toolpaths stay in the programs under their own ids, each at
/// its own rotary index.
pub(crate) fn fold(planned: &mut Planned, original: &Job, visits: &Visits) {
    for (parent, children) in &visits.groups {
        let Some(authored) = original.operations.iter().find(|op| &op.id == parent) else {
            continue;
        };
        fold_operation(planned, authored, children);
        fold_outcome(planned, parent, &authored.name, children);
        fold_geometry(planned, parent, children);
    }
    for (id, reason) in &visits.unreadable {
        refuse(planned, id, reason);
    }
    let parents = visits.parents();
    // Blockers and notes name the operation the user can see.
    rename_ops(&mut planned.readiness, &parents);
}

fn fold_operation(planned: &mut Planned, authored: &Operation, children: &[String]) {
    let operations = &mut planned.job.operations;
    let Some(first) = operations.iter().position(|op| children.contains(&op.id)) else {
        return;
    };
    let visits: Vec<Value> = operations
        .iter()
        .filter(|op| children.contains(&op.id))
        .map(|op| {
            json!({
                "id": op.id, "orientation": op.orientation,
                "rotaryIndex": op.readouts["rotaryIndex"],
            })
        })
        .collect();
    let mut folded = operations[first].clone();
    folded.id.clone_from(&authored.id);
    folded.name.clone_from(&authored.name);
    folded.orientation = authored.orientation;
    folded.overrides.clone_from(&authored.overrides);
    if !folded.readouts.is_object() {
        folded.readouts = json!({});
    }
    folded.readouts["visits"] = json!(visits);
    operations.retain(|op| !children.contains(&op.id));
    operations.insert(first.min(operations.len()), folded);
}

fn fold_outcome(planned: &mut Planned, parent: &str, name: &str, children: &[String]) {
    let outcomes = &mut planned.operation_outcomes;
    let visits: Vec<&OperationOutcome> = children
        .iter()
        .filter_map(|child| {
            outcomes
                .iter()
                .find(|outcome| outcome.value["id"] == *child)
        })
        .collect();
    let Some(first) = visits.first() else {
        return;
    };
    let mut folded = OperationOutcome {
        value: first.value.clone(),
        adaptive_gaps: Vec::new(),
        planning: None,
    };
    folded.value["id"] = json!(parent);
    folded.value["name"] = json!(name);
    let planned_any = visits
        .iter()
        .any(|visit| visit.value["status"] == "planned");
    if planned_any {
        folded.value["status"] = json!("planned");
        // A visit that cut nothing, or could not plan, is a warning on the
        // operation, not its outcome.
        let notes: Vec<Value> = visits
            .iter()
            .filter(|visit| visit.value["status"] != "planned")
            .map(|visit| {
                json!({
                    "visit": visit.value["id"],
                    "status": visit.value["status"],
                    "reason": visit.value["reason"],
                })
            })
            .collect();
        if let Some(object) = folded.value.as_object_mut() {
            object.remove("reason");
            object.remove("diagnostic");
        }
        if !notes.is_empty() {
            folded.value["visitNotes"] = json!(notes);
        }
    }
    let time: f64 = visits
        .iter()
        .filter_map(|visit| visit.value["time"].as_f64())
        .sum();
    if time > 0.0 {
        folded.value["time"] = json!(time);
    }
    folded.adaptive_gaps = visits
        .iter()
        .flat_map(|visit| visit.adaptive_gaps.iter().cloned())
        .collect();
    if let Some(warning) = visits
        .iter()
        .find_map(|visit| visit.value.get("stockLeft").filter(|w| !w.is_null()))
    {
        folded.value["stockLeft"] = warning.clone();
    }
    folded.value["visits"] = json!(children);
    for outcome in outcomes.iter_mut() {
        if children.iter().any(|child| outcome.value["id"] == *child) {
            outcome.value["visitOf"] = json!(parent);
        }
    }
    let at = outcomes
        .iter()
        .position(|outcome| children.iter().any(|child| outcome.value["id"] == *child))
        .unwrap_or(outcomes.len());
    outcomes.insert(at, folded);
}

/// Give an operation whose orientations could not be read that reason in
/// place of whatever planning it without them said.
fn refuse(planned: &mut Planned, id: &str, reason: &str) {
    for outcome in &mut planned.operation_outcomes {
        if outcome.value["id"] == id {
            outcome.value["status"] = json!("refused");
            outcome.value["reason"] = json!(reason);
        }
    }
    for blocker in planned.readiness["blockers"]
        .as_array_mut()
        .into_iter()
        .flatten()
    {
        if blocker["target"]["op"] == id {
            blocker["text"] = json!(format!("{id}: {reason}"));
        }
    }
}

fn fold_geometry(planned: &mut Planned, parent: &str, children: &[String]) {
    for setup in planned.plan["setups"].as_array_mut().into_iter().flatten() {
        let Some(operations) = setup["operations"].as_array_mut() else {
            continue;
        };
        let Some(at) = operations.iter().position(|op| op["id"] == children[0]) else {
            continue;
        };
        let mut folded = operations[at].clone();
        folded["id"] = json!(parent);
        folded["visits"] = json!(children);
        operations.insert(at, folded);
    }
}

fn rename_ops(value: &mut Value, parents: &BTreeMap<String, String>) {
    match value {
        Value::Object(map) => {
            for (key, entry) in map.iter_mut() {
                if key == "op"
                    && let Some(parent) = entry.as_str().and_then(|id| parents.get(id))
                {
                    *entry = json!(parent);
                } else {
                    rename_ops(entry, parents);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|item| rename_ops(item, parents)),
        _ => {}
    }
}
