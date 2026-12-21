//! Operation links share STEP curve identities. Selection roles, setup, projection,
//! stock, and cut depth are always resolved by the receiving strategy.
use super::{GeometryChain, Job, Operation, OperationTargets, Part, job, normalize_geometry};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

/// Machining choices on a referenced curve. The source continues to own
/// geometry, ordering and waypoint choices. Only this use owns placement.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChainUse {
    pub edges: Vec<String>,
    #[serde(default)]
    pub reversed: bool,
    #[serde(default)]
    pub side: Option<crate::ChainSide>,
    #[serde(default)]
    pub flip_side: bool,
    #[serde(default)]
    pub offset: f64,
    #[serde(default)]
    pub start_extension: f64,
    #[serde(default)]
    pub end_extension: f64,
}

fn edge_key(edges: &[String]) -> Vec<String> {
    let mut ids = edges.to_vec();
    ids.sort_unstable();
    ids
}

fn bind_curves(chains: &mut [GeometryChain], uses: &[ChainUse]) -> Result<(), String> {
    let mut by_edges = HashMap::new();
    for (i, chain) in chains.iter_mut().enumerate() {
        if !uses.is_empty() {
            by_edges
                .entry(edge_key(&chain.edges))
                .and_modify(|slot| *slot = None)
                .or_insert(Some(i));
        }
        chain.side = None;
        chain.offset = 0.0;
        chain.flip_side = false;
        chain.start_extension = 0.0;
        chain.end_extension = 0.0;
    }
    for local in uses {
        let i = by_edges.remove(&edge_key(&local.edges)).flatten()
            .ok_or("A reused chain changed or is ambiguous. Reset local chain settings or choose its source again.")?;
        let chain = &mut chains[i];
        chain.reversed ^= local.reversed;
        chain.side = local.side;
        chain.flip_side = local.flip_side;
        chain.offset = local.offset;
        chain.start_extension = local.start_extension;
        chain.end_extension = local.end_extension;
    }
    Ok(())
}

impl Operation {
    /// Authored source operation, including a generated operation’s workbench selection.
    pub fn chain_source(&self) -> Option<&str> {
        self.targets.as_ref()?.chain_source.as_deref()
    }
}

fn chain_links(job: &Job) -> HashMap<String, String> {
    job.operations
        .iter()
        .filter_map(|op| Some((op.id.clone(), op.chain_source()?.to_owned())))
        .collect()
}

impl Job {
    /// Re-express carried open-guide placement when viewing the same plane
    /// from the other side. This is an edit of authored geometry. A planner
    /// always reads a new selection in its requested frame, verbatim.
    pub fn reindexed_contour_targets(
        &self,
        part: &Part,
        original: &Operation,
        next: Option<crate::Orientation>,
    ) -> Option<OperationTargets> {
        use crate::{
            ChainSide,
            spec::{OpKind, params::SIDE},
        };
        let op = self.operations.iter().find(|op| op.id == original.id)?;
        if op.kind != OpKind::OutsideProfile || !crate::engine::indexed::opposed(self, op, next)? {
            return None;
        }
        let mut targets = original.targets.clone()?;
        let pinned = matches!(
            SIDE.decode(SIDE.get(&op.overrides)),
            Some("inside" | "outside")
        );
        let reflect = |side: &mut Option<ChainSide>, offset: &mut f64, flip: &mut bool| {
            match *side {
                Some(ChainSide::On) => *offset = -*offset,
                Some(value) => *side = Some(value.opposite()),
                // Preserve the operation-wide choice for closed loops. A
                // wall-derived side already follows the material on reindex.
                None if pinned => *flip = !*flip,
                None => {}
            }
        };
        for chain in targets.chains.iter_mut().filter(|c| !c.closed) {
            reflect(&mut chain.side, &mut chain.offset, &mut chain.flip_side);
        }
        // A linked receiver can pin a side once for every borrowed guide
        // without yet having a single local use. Bind flips to the open
        // guides only. A later change to the source is checked by bind_curves.
        if pinned && targets.chain_source.is_some() {
            let links = chain_links(self);
            let root = root_source(&op.id, &links).ok()?;
            let donor = self
                .operations
                .iter()
                .find(|op| op.id == root)?
                .targets
                .as_ref()?;
            let mut keys: HashSet<_> = targets
                .chain_uses
                .iter()
                .map(|u| edge_key(&u.edges))
                .collect();
            for chain in donor.chains.iter().filter(|c| !c.closed) {
                if keys.insert(edge_key(&chain.edges)) {
                    targets.chain_uses.push(ChainUse {
                        edges: chain.edges.clone(),
                        ..Default::default()
                    });
                }
            }
        }
        targets.chain_uses.retain_mut(|local| {
            if part
                .geometry_chain(&local.edges, false)
                .is_ok_and(|c| !c.closed)
            {
                reflect(&mut local.side, &mut local.offset, &mut local.flip_side);
                // Do not leave an empty binding behind after a round trip.
                return local.side.is_some()
                    || local.reversed
                    || local.flip_side
                    || local.offset != 0.
                    || local.start_extension != 0.
                    || local.end_extension != 0.;
            }
            true
        });
        Some(targets)
    }
}

// The part hash is already validated on job load. Source chain IDs are in the
// part frame and survive a change to either setup frame.
pub(super) fn normalize_operations(
    plan: &mut Value,
    job: &mut Job,
    part: &Part,
    tools: Option<&job::Library<'_>>,
    boundary: Option<super::BoundaryQuery<'_>>,
) -> Result<(HashMap<String, Value>, HashSet<String>), String> {
    let links = chain_links(job);
    if links.is_empty() {
        return normalize_geometry(plan, job, part, tools, boundary);
    }

    // Explicit source chains need no setup traversal. For feature-derived
    // donors, expand the feature in its own setup before passing curve IDs to
    // the receiver. Only geometry is normalized twice in that case.
    let roots: HashSet<_> = links
        .keys()
        .filter_map(|id| root_source(id, &links).ok())
        .collect();
    let mut donors = HashMap::new();
    for op in job
        .operations
        .iter()
        .filter(|op| roots.contains(op.id.as_str()))
    {
        let chains = op
            .targets
            .as_ref()
            .filter(|t| !t.chains.is_empty())
            .map(|t| json!(t.chains));
        if let Some(chains) = chains {
            donors.insert(op.id.clone(), chains);
        }
    }
    if roots.iter().any(|id| !donors.contains_key(*id)) {
        let mut donor_plan = plan.clone();
        normalize_geometry(&mut donor_plan, &mut job.clone(), part, tools, None)?;
        for (id, geometry) in geometries(&donor_plan) {
            if roots.contains(id)
                && geometry.get("refusal").is_none()
                && let Some(chains) = geometry.get("resolved_chains")
            {
                donors.insert(id.to_owned(), chains.clone());
            }
        }
    }
    let mut saved = HashMap::new();
    let mut failures = HashMap::new();
    for op in &mut job.operations {
        if !links.contains_key(&op.id) {
            continue;
        }
        let saved_targets = op.targets.clone();
        let resolve = |uses: &[ChainUse]| -> Result<Vec<GeometryChain>, String> {
            let source = root_source(&op.id, &links)?;
            let chains = donors.get(source)
                .filter(|v| v.as_array().is_some_and(|a| !a.is_empty()))
                .ok_or_else(|| format!("Chain source {source} is missing or has no resolved chains. Select another operation."))?;
            let mut chains: Vec<GeometryChain> =
                serde_json::from_value(chains.clone()).map_err(|e| e.to_string())?;
            bind_curves(&mut chains, uses)?;
            Ok(chains)
        };
        let apply = |targets: &mut OperationTargets| -> Result<(), String> {
            if !targets.chains.is_empty() || targets.face_contours.is_some() {
                return Err("Choose linked chains or explicit chains for this operation.".into());
            }
            targets.chains = resolve(&targets.chain_uses)?;
            targets.chain_uses.clear();
            targets.chain_source = None;
            Ok(())
        };
        let targets = op
            .targets
            .as_mut()
            .expect("source is part of typed targets");
        if let Err(reason) = apply(targets) {
            failures.insert(op.id.clone(), reason);
        }
        saved.insert(op.id.clone(), saved_targets);
    }
    let result = normalize_geometry(plan, job, part, tools, boundary);
    for op in &mut job.operations {
        if let Some(targets) = saved.remove(&op.id) {
            op.targets = targets;
        }
    }
    let result = result?;
    // A chain can become unusable in an intermediate receiver's setup. Its
    // dependents must also require repair, even if their own projection fits.
    let resolved = geometries(plan);
    for id in links.keys() {
        let mut current = id;
        let mut seen = HashSet::new();
        while let Some(source) = links.get(current) {
            if !seen.insert(source) {
                break;
            }
            let refusal = failures.get(source).map(String::as_str).or_else(|| {
                match resolved.get(source.as_str()) {
                    Some(geometry) => geometry["refusal"].as_str(),
                    None => Some("this operation no longer exists in its setup"),
                }
            });
            if let Some(reason) = refusal {
                let reason = format!("Chain source {source} is unresolved: {reason}");
                failures.entry(id.clone()).or_insert(reason);
                break;
            }
            current = source;
        }
    }
    for setup in plan["setups"].as_array_mut().into_iter().flatten() {
        for geometry in setup["operations"].as_array_mut().into_iter().flatten() {
            if let Some(reason) = geometry["id"].as_str().and_then(|id| failures.remove(id)) {
                // A dependency overrides even a local closest-side tie.
                if let Some((_, capture)) = boundary.filter(|(id, _)| geometry["id"] == *id) {
                    capture.tie.set(None);
                }
                geometry["refusal"] = json!(reason);
                geometry.as_object_mut().unwrap().remove("resolved_chains");
            }
        }
    }
    Ok(result)
}

fn geometries(plan: &Value) -> HashMap<&str, &Value> {
    plan["setups"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|s| s["operations"].as_array().into_iter().flatten())
        .filter_map(|g| Some((g["id"].as_str()?, g)))
        .collect()
}

fn root_source<'a>(id: &'a str, links: &'a HashMap<String, String>) -> Result<&'a str, String> {
    let mut source = id;
    let mut seen = HashSet::new();
    while let Some(next) = links.get(source) {
        if !seen.insert(source) {
            return Err(format!(
                "Chain references form a cycle through operation {source}."
            ));
        }
        source = next;
    }
    Ok(source)
}

#[cfg(test)]
mod tests {
    use crate::{ChainSide, Job, OperationTargets, Planner, Setup, spec::OpKind};

    #[test]
    fn local_settings_follow_identity_and_never_leak_to_other_consumers() {
        let donor = crate::GeometryChain {
            edges: vec!["edge-2".into(), "edge-5".into()],
            waypoints: vec!["edge-5".into()],
            start_extension: 4.,
            end_extension: 5.,
            side: Some(ChainSide::Outside),
            flip_side: true,
            offset: 1.,
            reversed: true,
            ..Default::default()
        };
        let other = crate::GeometryChain {
            edges: vec!["edge-8".into()],
            ..Default::default()
        };
        let local = super::ChainUse {
            edges: vec!["edge-5".into(), "edge-2".into()],
            reversed: true,
            end_extension: 2.,
            ..Default::default()
        };
        let mut curves = [other.clone(), donor.clone()];
        super::bind_curves(&mut curves, std::slice::from_ref(&local)).unwrap();
        assert_eq!(curves[0], other);
        assert_eq!(
            curves[1],
            crate::GeometryChain {
                edges: donor.edges.clone(),
                waypoints: donor.waypoints.clone(),
                end_extension: 2.,
                ..Default::default()
            }
        );
        assert!(super::bind_curves(&mut [other], std::slice::from_ref(&local)).is_err());
        assert!(
            super::bind_curves(
                &mut [donor.clone(), donor.clone()],
                std::slice::from_ref(&local)
            )
            .is_err()
        );
        assert!(super::bind_curves(&mut [donor], &[local.clone(), local]).is_err());
    }

    fn add(job: &mut Job, kind: OpKind, targets: OperationTargets) -> String {
        let setup = job.setups[0].id.clone();
        job.add_operation(kind.as_str(), &setup, targets, None, Default::default())
            .unwrap()
    }

    /// A link shares the donor's curves. A contour's own cutter side and
    /// offset stay with it, so a trace can follow the same loop, while the
    /// trace refuses that side when it is authored on its own chain.
    #[test]
    fn a_link_shares_curves_without_the_donor_cutter_side() {
        let part = crate::analyse_step(include_bytes!(
            "../../../cam/fixtures/step-units/cube-mm.step"
        ))
        .unwrap();
        let top = part.bbox.max[2];
        let faces = part.mesh["faces"].as_array().unwrap().len();
        let mut rim = (0..faces)
            .filter_map(|face| part.face_chains(face).ok())
            .map(|mut wires| wires.remove(0))
            .find(|wire| {
                let points = part.resolve_chain(wire).unwrap();
                points.iter().all(|p| (p[2] - top).abs() < 1e-9)
            })
            .expect("the cube's top loop");
        rim.side = Some(ChainSide::Outside);
        rim.offset = 1.0;
        let mut job = Job {
            setups: vec![Setup { ..Setup::default() }],
            ..Job::default()
        };
        let planned = Planner::default().plan_preview(&part, job.clone()).unwrap();
        let own = |chains| OperationTargets {
            chains,
            ..Default::default()
        };
        let linked = |source: &str| OperationTargets {
            chain_source: Some(source.into()),
            ..Default::default()
        };
        let donor = add(&mut job, OpKind::OutsideProfile, own(vec![rim.clone()]));
        let trace = add(&mut job, OpKind::Trace, linked(&donor));
        let contour = add(&mut job, OpKind::OutsideProfile, linked(&donor));
        for id in [&donor, &trace, &contour] {
            planned
                .validate_target_edit(job.clone(), id, &part)
                .unwrap();
        }
        let placed = add(&mut job, OpKind::Trace, own(vec![rim]));
        let refused = planned
            .validate_target_edit(job.clone(), &placed, &part)
            .unwrap_err();
        assert!(refused.contains("no cutter side"), "{refused}");
    }
}
