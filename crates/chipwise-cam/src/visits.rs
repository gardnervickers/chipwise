//! One roughing operation that cuts from several locked orientations: 3+2
//! roughing, or 3+1 on a machine with one rotary axis.
//!
//! The operation lists its orientations. Planning gives each orientation a
//! visit of its own, an ordinary indexed operation that cuts the stock the
//! visits before it left, and joins them in the program as indexed
//! operations are joined. The returned plan shows the one operation again:
//! its outcome sums its visits, and the program keeps each visit's
//! toolpath, which posts at that visit's rotary index.
//!
//! An operation that lists `"auto"` has its orientations chosen from the
//! stock they reach (see [`auto`]).

mod auto;

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::Arc,
};

use chipwise_geom::Point3;
use chipwise_stockview::StockSnapshot;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{Job, Operation, OperationOutcome, Orientation, Part, Planned, catalogs, engine, spec};

/// The most orientations one operation lists; each visit's id ends in
/// its place in the list.
const MAX_ORIENTATIONS: usize = 256;

/// The visits planned for each multi-orientation operation, by its id.
#[derive(Clone, Debug, Default)]
pub(crate) struct Visits {
    groups: Vec<(String, Vec<String>)>,
    /// Operations whose orientation list could not be read, with why.
    unreadable: Vec<(String, String)>,
    /// Operations whose orientations were chosen automatically, with the
    /// share of the stock the chosen ones reach.
    automatic: BTreeMap<String, f64>,
}

impl Visits {
    pub(crate) fn is_empty(&self) -> bool {
        self.groups.is_empty() && self.unreadable.is_empty()
    }

    /// Each visit's operation id and the operation it is a visit of.
    /// The last visit of each multi-orientation operation, after which
    /// planning keeps the stock.
    pub(crate) fn last_visits(&self) -> HashSet<String> {
        self.groups
            .iter()
            .filter_map(|(_, children)| children.last().cloned())
            .collect()
    }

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

/// The orientations an operation asks for.
enum Listing {
    Listed(Vec<Orientation>),
    /// Chosen by planning from the stock each one reaches.
    Automatic,
}

/// The orientations a roughing operation cuts from, when it lists more
/// than none, or why the list cannot be read.
fn orientations(operation: &Operation) -> Option<Result<Listing, String>> {
    if operation.kind != spec::targets::ROUGHING {
        return None;
    }
    match read(operation.overrides.get(spec::adaptive::ORIENTATIONS)?) {
        Ok(Listing::Listed(listed)) if listed.is_empty() => None,
        listing => Some(listing),
    }
}

fn read(value: &Value) -> Result<Listing, String> {
    if value == spec::adaptive::AUTOMATIC_ORIENTATIONS {
        return Ok(Listing::Automatic);
    }
    match serde_json::from_value::<Vec<Orientation>>(value.clone()) {
        Ok(listed) if listed.len() > MAX_ORIENTATIONS => Err(format!(
            "At most {MAX_ORIENTATIONS} orientations; {} are listed",
            listed.len()
        )),
        Ok(listed) => Ok(Listing::Listed(listed)),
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

/// Whether any operation asks for its orientations to be chosen.
pub(crate) fn wants_automatic(job: &Job) -> bool {
    job.operations
        .iter()
        .any(|op| matches!(orientations(op), Some(Ok(Listing::Automatic))))
}

/// The job with automatic orientation lists left out, to outline it.
pub(crate) fn without_automatic(job: &Job) -> Job {
    let mut job = job.clone();
    for op in &mut job.operations {
        if matches!(orientations(op), Some(Ok(Listing::Automatic))) {
            op.overrides.remove(spec::adaptive::ORIENTATIONS);
        }
    }
    job
}

/// Replace each multi-orientation operation with one visit per
/// orientation, in its place and in its order. `outline` is the job
/// outlined without its automatic lists, when one asks for them.
pub(crate) fn expand(job: &mut Job, part: &Part, outline: Option<&Planned>) -> Visits {
    let mut visits = Visits::default();
    let mut operations = Vec::with_capacity(job.operations.len());
    for operation in job.operations.drain(..) {
        let listing = orientations(&operation).map(|listing| match listing {
            Ok(Listing::Listed(listed)) => Ok(listed),
            Ok(Listing::Automatic) => {
                let chosen = outline
                    .ok_or_else(|| "The job was not outlined".to_owned())
                    .and_then(|outline| automatic(part, outline, &operation));
                chosen.map(|(listed, reach)| {
                    visits.automatic.insert(operation.id.clone(), reach);
                    listed
                })
            }
            Err(reason) => Err(reason),
        });
        let listed = match listing {
            Some(Ok(listed)) if !listed.is_empty() => listed,
            Some(Ok(_)) => {
                visits.unreadable.push((
                    operation.id.clone(),
                    "No angle reaches stock this operation can remove".into(),
                ));
                operations.push(operation);
                continue;
            }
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
        // The operation stays in the job, switched off, so that a suggested
        // one keeps its place and is not suggested again; the fold puts the
        // planned operation back in its place.
        let mut held = operation.clone();
        held.enabled = false;
        held.overrides.remove(spec::adaptive::ORIENTATIONS);
        operations.push(held);
        let mut children = Vec::new();
        for (index, orientation) in listed.iter().enumerate() {
            let mut visit = operation.clone();
            visit.id = visit_id(&operation.id, index);
            visit.overrides.remove(spec::adaptive::ORIENTATIONS);
            visit.orientation = Some(*orientation);
            // A suggestion is matched to its template by its id; a visit,
            // with an id of its own, roughs the stock it sees instead.
            if visit.targets.is_none() && visit.geometry.is_none() {
                visit.targets = Some(Default::default());
            }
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
/// `after` holds the stock after each operation's last visit, when
/// planning kept it.
pub(crate) fn fold(
    planned: &mut Planned,
    original: &Job,
    visits: &Visits,
    after: &HashMap<String, Arc<dyn StockSnapshot>>,
) {
    for (parent, children) in &visits.groups {
        let Some(authored) = original.operations.iter().find(|op| &op.id == parent) else {
            continue;
        };
        fold_operation(planned, authored, children);
        let remaining = children.last().and_then(|last| after.get(last));
        fold_outcome(planned, parent, &authored.name, children, remaining);
        fold_geometry(planned, parent, children);
    }
    for (id, reason) in &visits.unreadable {
        refuse(planned, id, reason);
    }
    for (id, reach) in &visits.automatic {
        for outcome in &mut planned.operation_outcomes {
            if outcome.value["id"] == id.as_str() {
                outcome.value["automaticAngles"] = json!({"stockReached": reach});
            }
        }
    }
    let parents = visits.parents();
    // Blockers and notes name the operation the user can see.
    rename_ops(&mut planned.readiness, &parents);
}

fn fold_operation(planned: &mut Planned, authored: &Operation, children: &[String]) {
    let operations = &mut planned.job.operations;
    operations.retain(|op| op.id != authored.id);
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

fn fold_outcome(
    planned: &mut Planned,
    parent: &str,
    name: &str,
    children: &[String],
    remaining: Option<&Arc<dyn StockSnapshot>>,
) {
    let outcomes = &mut planned.operation_outcomes;
    outcomes.retain(|outcome| outcome.value["id"] != parent);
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
    // What one visit could not reach a later one may have cut: a gap is
    // left only where the stock after the last visit still stands.
    folded.adaptive_gaps = visits
        .iter()
        .flat_map(|visit| visit.adaptive_gaps.iter().cloned())
        .filter(|gap| remaining.is_none_or(|stock| still_stands(stock.as_ref(), gap)))
        .collect();
    let diameter = planned
        .job
        .operations
        .iter()
        .find(|op| op.id == parent)
        .and_then(|op| op.calculated.as_ref())
        .and_then(|cut| cut["readouts"]["cuttingLoad"]["effectiveDiameterMm"].as_f64());
    match engine::stock_left_warning(&folded.adaptive_gaps, diameter) {
        Some(warning) => folded.value["stockLeft"] = warning,
        None => {
            if let Some(fields) = folded.value.as_object_mut() {
                fields.remove("stockLeft");
            }
        }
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

/// Whether stock still stands in a gap: at its middle, or at the middle of
/// any of its outlines.
fn still_stands(stock: &dyn StockSnapshot, gap: &engine::AdaptiveGap) -> bool {
    let middle = |ring: &Vec<[f64; 3]>| -> Option<[f64; 3]> {
        let count = ring.len() as f64;
        (count > 0.0)
            .then(|| std::array::from_fn(|i| ring.iter().map(|p| p[i]).sum::<f64>() / count))
    };
    gap.location()
        .into_iter()
        .chain(gap.rings.iter().filter_map(middle))
        .any(|point| {
            stock
                .occupied(Point3::from_array(point))
                .is_ok_and(|occupancy| occupancy.inside)
        })
}

fn fold_geometry(planned: &mut Planned, parent: &str, children: &[String]) {
    for setup in planned.plan["setups"].as_array_mut().into_iter().flatten() {
        let Some(operations) = setup["operations"].as_array_mut() else {
            continue;
        };
        operations.retain(|op| op["id"] != parent);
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

/// The orientations chosen for an operation that asks for them, in cutting
/// order, with the share of its stock they reach.
fn automatic(
    part: &Part,
    outline: &Planned,
    operation: &Operation,
) -> Result<(Vec<Orientation>, f64), String> {
    let job = &outline.job;
    let no_rotary = "Automatic angles need a machine with a rotary axis";
    let machine = catalogs::job_rotary_model(job)
        .ok()
        .filter(|machine| !machine.rotaries().is_empty())
        .ok_or(no_rotary)?;
    let setup = outline.plan["setups"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|setup| setup["id"] == operation.setup.as_str())
        .ok_or("The operation's setup was not outlined")?;
    let mount = engine::environment::setup_mount(setup)?;
    let tool = job
        .operations
        .iter()
        .find(|op| op.id == operation.id)
        .and_then(|op| op.calculated.as_ref())
        .and_then(|cut| cut["tool"].as_str())
        .ok_or("Pick a tool to choose angles for")?;
    let library = catalogs::job_library(job)?;
    let diameter = library["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|row| row["id"] == tool)
        .and_then(|row| row["diameter"].as_f64())
        .ok_or_else(|| format!("Tool {tool} has no diameter"))?;
    // Wavefront plans tilted axes (#202), but their arrivals still leave
    // stock behind, so automatic angles keep to the part's X, Y and Z.
    let plannable = |axis: [f64; 3]| axis.iter().any(|c| (c.abs() - 1.0).abs() < 1e-9);
    let candidates = auto::candidates(&machine, &mount, plannable);
    if candidates.is_empty() {
        return Err(
            "No angle the machine reaches points the tool along the part's X, Y or Z".into(),
        );
    }
    let stock = crate::rotary_plan::held_stock(job, part)?;
    let bounds = stock.bounds(part.bbox)?;
    let bar = stock.bar(part.bbox)?;
    let inside = move |p: [f64; 3]| match &bar {
        Some(bar) => {
            let d: [f64; 3] = std::array::from_fn(|i| bar.end[i] - bar.start[i]);
            let w: [f64; 3] = std::array::from_fn(|i| p[i] - bar.start[i]);
            let length2 = d.iter().map(|v| v * v).sum::<f64>();
            let t = (0..3).map(|i| d[i] * w[i]).sum::<f64>() / length2;
            let off = (0..3).map(|i| (w[i] - t * d[i]).powi(2)).sum::<f64>();
            (0.0..=1.0).contains(&t) && off <= bar.radius * bar.radius
        }
        None => (0..3).all(|i| (bounds.min[i]..=bounds.max[i]).contains(&p[i])),
    };
    let positions: Vec<f64> = serde_json::from_value(part.mesh["positions"].clone())
        .map_err(|_| "The part has no mesh")?;
    let indices: Vec<u32> =
        serde_json::from_value(part.mesh["indices"].clone()).map_err(|_| "The part has no mesh")?;
    let (positions, _) = positions.as_chunks::<3>();
    let (triangles, _) = indices.as_chunks::<3>();
    let scene = auto::Scene {
        positions,
        triangles,
        stock: &inside,
        stock_min: bounds.min,
        stock_max: bounds.max,
        tool_radius: diameter / 2.0,
    };
    let _timing = crate::timing::stage("3+2 angles");
    let (chosen, reach) = auto::choose(&scene, candidates);
    Ok((chosen.into_iter().map(|c| c.orientation).collect(), reach))
}
