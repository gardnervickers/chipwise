//! Stable user operation identity and resolution against setup-local STEP geometry.
//!
//! For area toolpaths, the geometry engine consumes a planar region. This
//! module turns a selection on a particular part into that geometry. Picking
//! a pocket floor supplies its outer and inner trimming chains. Picking the
//! same edges by hand can describe the same XY region. Keep the source face
//! available as well: its floor height is needed to decide how deep to cut.
//!
//! An ordered curve is the common intermediate. Trace follows the curve
//! directly, while area operations project it and build a filled region.
//! This is also the intended entry point for future sketch curves. For a cut
//! across part of a pocket, a sketch could bound the cut while the selected
//! floor continues to supply the depth and the loops around its islands.
use crate::{
    Job, Operation, OperationTargets, Part, TargetFilter,
    spec::{self, OpKind, Resolution, StrategySpec, TargetPreset, TargetSpec},
};
use std::cell::OnceCell;

mod area_chains;
mod chamfer;
mod chart_chains;
pub(crate) use chart_chains::{
    ResolvedChains, picked_rotary_faces, retained_geometry, wrapped_floor_geometry,
};
mod directed_curve;
use directed_curve::DirectedCurve;
mod face_contours;
mod feature_chains;
pub use face_contours::{FaceContourLoops, FaceContours};
pub(crate) use feature_chains::{level_circle_center, rim_chains as feature_rims};
mod guide_chains;
pub(crate) use guide_chains::bound_slot_rims;
mod roughing_limit;
pub use area_chains::{ChainReturn, OpenAreaBoundary, OpenClosure};
pub(crate) use roughing_limit::RoughingLimit;
mod edge_faces;
mod edge_loop;
pub use edge_loop::{ChainSide, GeometryChain};
mod groove;
pub(crate) mod roughing;
mod slot;
pub(crate) mod surface;
use surface::SurfaceExtent;
mod trace;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

impl Operation {
    /// Preserve the authored selection or bind a generated cut to its exact
    /// scope before the caller assigns a new identity and insertion position.
    pub fn copy_for_insert(&self) -> Self {
        let mut operation = self.clone();
        if operation.geometry.is_none() && operation.targets.is_none() {
            if operation
                .params
                .get("auto_chamfer")
                .is_some_and(|tag| tag["value"] == true)
            {
                operation.targets = Some(OperationTargets {
                    filter: Some(TargetFilter::Many(vec![
                        "allOuterTopEdges".into(),
                        "allHoleEdges".into(),
                    ])),
                    ..OperationTargets::default()
                });
            } else {
                operation.targets = Some(OperationTargets {
                    generated_scope: Some(self.id.clone()),
                    ..Default::default()
                });
            }
        }
        operation.calculated = None;
        operation.params = Value::Null;
        operation.readouts = Value::Null;
        operation.status = None;
        operation.reason = None;
        operation.regions.clear();
        operation
    }

    /// Retarget an operation without changing its identity or machining overrides.
    pub fn set_targets(&mut self, targets: OperationTargets) {
        self.geometry = self
            .geometry
            .as_ref()
            .and_then(|source| retained_geometry(self.kind, source));
        if self.geometry.is_none() {
            self.geometry_frame = None;
        }
        self.targets = Some(targets);
    }
}

pub(crate) fn canonical_kind(kind: &str) -> Option<OpKind> {
    target_strategy(kind).map(|strategy| strategy.native_kind)
}

/// Fixed hole processes and saved process pins must agree before tool selection.
pub(crate) fn requested_hole_process(
    kind: OpKind,
    method: Option<&str>,
    authored: Option<&Value>,
) -> Result<Option<&'static str>, String> {
    let fixed = match kind {
        OpKind::Drilling => Some("drill"),
        OpKind::Bore | OpKind::Counterbore => Some("bore"),
        OpKind::Holes => None,
        _ => return Ok(None),
    };
    let method = method.and_then(crate::spec::targets::hole_method);
    let pinned = match authored {
        None | Some(Value::Null) => None,
        Some(value) => match value.as_str() {
            Some("drill") => Some("drill"),
            Some("bore") => Some("bore"),
            _ => return Err("Choose drill or bore for hole_method.".into()),
        },
    };
    let process = fixed.or(method).or(pinned);
    if [fixed, method, pinned]
        .into_iter()
        .flatten()
        .any(|choice| Some(choice) != process)
    {
        return Err("The requested hole process conflicts with the operation's method.".into());
    }
    Ok(process)
}

fn target_strategy(kind: &str) -> Option<&'static StrategySpec> {
    // The workbench translates "peck" to a native drilling kind and sets
    // the cycle before calling native creation.
    let kind = match kind {
        "peck" => return None,
        "ream" => "reaming", // Legacy native create spelling.
        _ => kind,
    };
    // Client aliases come first. In particular, creating "bore" uses the
    // combined holes strategy even though the registry also has a bore planner.
    spec::spec_for_client(kind)
        .or_else(|| spec::spec(kind))
        .filter(|strategy| strategy.targets.supports_selection())
}

impl Job {
    /// Create an operation for a selected setup. Geometry and calculated values
    /// are resolved from the current part the next time the job is planned.
    pub fn add_operation(
        &mut self,
        kind: &str,
        setup: &str,
        targets: OperationTargets,
        after: Option<&str>,
        mut overrides: Map<String, Value>,
    ) -> Result<String, String> {
        let canonical = canonical_kind(kind).ok_or_else(|| {
            crate::unavailable_operation_reason(kind)
                .map(str::to_owned)
                .unwrap_or_else(|| format!("unknown operation kind {kind}"))
        })?;
        if !self.setups.iter().any(|candidate| candidate.id == setup) {
            return Err(format!("unknown setup {setup}"));
        }
        if let Some(key) = overrides
            .keys()
            .find(|key| crate::authoring::obsolete_planner_option(key))
        {
            return Err(format!("Unknown option {key}."));
        }
        // The create alias supplies a cutting method for the shared hole planner.
        requested_hole_process(canonical, Some(kind), overrides.get("hole_method"))?;
        if let Some(method) = crate::spec::targets::hole_method(kind) {
            overrides.insert("hole_method".into(), json!(method));
        }
        let operation = Operation {
            setup: setup.into(),
            targets: Some(targets),
            overrides,
            ..Operation::new(canonical)
        };
        self.insert_operation(operation, after)
    }

    pub fn duplicate_operation(&mut self, id: &str) -> Result<String, String> {
        let operation = self
            .operations
            .iter()
            .find(|op| op.id == id)
            .ok_or_else(|| format!("unknown operation {id}"))?;
        let operation = operation.copy_for_insert();
        self.insert_operation(operation, Some(id))
    }

    fn insert_operation(
        &mut self,
        mut operation: Operation,
        after: Option<&str>,
    ) -> Result<String, String> {
        let index = if let Some(id) = after {
            self.operations
                .iter()
                .position(|op| op.id == id && op.setup == operation.setup)
                .ok_or_else(|| format!("operation {id} is not in setup {}", operation.setup))?
                + 1
        } else {
            self.operations.len()
        };
        let id = Uuid::new_v4().to_string();
        operation.id.clone_from(&id);
        let setup = operation.setup.clone();
        self.operations.insert(index, operation);
        for (index, entry) in self
            .operations
            .iter_mut()
            .filter(|op| op.setup == setup)
            .enumerate()
        {
            entry.order = Some(index as u32);
        }
        Ok(id)
    }

    pub fn reorder_operations(&mut self, setup: &str, ids: &[String]) -> Result<(), String> {
        let local: HashSet<_> = self
            .operations
            .iter()
            .filter(|op| op.setup == setup)
            .map(|op| op.id.as_str())
            .collect();
        if local.len() != ids.len() || local != ids.iter().map(String::as_str).collect() {
            return Err("reorder must name every operation in the setup exactly once".into());
        }
        let ranks: HashMap<_, _> = ids
            .iter()
            .enumerate()
            .map(|(i, id)| (id.as_str(), i))
            .collect();
        let mut entries = Vec::new();
        let mut slots = Vec::new();
        for (index, entry) in self
            .operations
            .iter()
            .enumerate()
            .filter(|(_, op)| op.setup == setup)
        {
            let mut op = entry.clone();
            op.order = Some(ranks[op.id.as_str()] as u32);
            op.planned_order = None;
            entries.push(op);
            slots.push(index);
        }
        entries.sort_by_key(|op| op.order);
        for (index, entry) in slots.into_iter().zip(entries) {
            self.operations[index] = entry;
        }
        self.prefs.keep_operation_order = true;
        Ok(())
    }
}

pub(crate) fn geometry(
    operation: &Operation,
    templates: &[Value],
    surface: &SurfaceTargets<'_>,
) -> Result<Value, String> {
    if operation.kind == OpKind::Thread {
        if operation
            .overrides
            .keys()
            .any(|key| spec::settings::unsupported_thread_setting(key))
        {
            return Err("Thread mill supports single-start cylindrical threads only. Remove taper and start-count settings.".into());
        }
        if operation
            .overrides
            .contains_key(spec::settings::THREAD_MINOR.native)
            && operation.targets.as_ref().is_none_or(|targets| {
                targets.faces.is_empty() && targets.face_references.is_empty()
            })
        {
            return Err(
                "External root diameter requires one explicit cylindrical boss face.".into(),
            );
        }
    }
    // Direct native callers and deserialized jobs use the same edge identity.
    let normalized;
    let operation = if operation
        .targets
        .as_ref()
        .is_some_and(|targets| targets.edges.iter().any(|id| id.starts_with("edge-")))
    {
        let mut op = operation.clone();
        for edge in &mut op.targets.as_mut().unwrap().edges {
            if let Some(id) = edge.strip_prefix("edge-") {
                *edge = id.to_owned();
            }
        }
        normalized = op;
        &normalized
    } else {
        operation
    };
    if let Some(targets) = &operation.targets {
        if !targets.slot_guides.is_empty() {
            let mut others = targets.clone();
            others.slot_guides.clear();
            if operation.kind != OpKind::Slot || !others.is_empty() {
                return Err(
                    "Draw XY guides on Slot alone. Remove other picks or clear the drawn guides."
                        .into(),
                );
            }
            return guide_chains::drawn_slot(operation, &targets.slot_guides, surface.setup);
        }
        if !targets.trace_guide.is_empty() && operation.kind != OpKind::Trace {
            return Err(
                "An XY trace guide requires Trace. Remove the guide or change the method.".into(),
            );
        }
        if targets.empty {
            return Err("Select geometry for this toolpath.".into());
        }
        if operation.kind == OpKind::RotaryRough && !targets.chains.is_empty() {
            return Err("Rotary Rough cuts full turns. Remove the machining boundary and set the start and end along the axis.".into());
        }
        if targets.whole || targets.generated_scope.is_some() {
            let mut other = targets.clone();
            other.whole = false;
            other.generated_scope = None;
            if targets.whole {
                if !spec::targets::accepts_whole(operation.kind)
                    || targets.generated_scope.is_some()
                {
                    return Err("This toolpath does not accept a whole-model selection.".into());
                }
                other.stock_chains.clear();
                if operation.kind == OpKind::RotaryFinish {
                    other.chains.clear();
                }
            }
            if !other.is_empty() {
                return Err("Choose a scope or individual picks, not both.".into());
            }
        }
        if let Some(id) = targets.generated_scope.as_deref() {
            if operation.kind == OpKind::Slot
                && matches!(
                    spec::params::SLOT_GUIDE_MODE
                        .get(&operation.overrides)
                        .and_then(Value::as_str),
                    Some("centerline" | "rims")
                )
            {
                return Err(
                    "Replace the recognized slot with a centerline or two matching rims.".into(),
                );
            }
            let mut result = templates
                .iter()
                .find(|candidate| {
                    candidate["kind"] == operation.kind
                        && crate::operation_id(&operation.setup, operation.kind.as_str(), candidate)
                            == id
                })
                .cloned()
                .ok_or("the duplicated operation's geometry is no longer available")?;
            if operation.kind == OpKind::Thread {
                thread_dimensions(operation, &mut result)?;
            }
            return Ok(result);
        }

        targets.validate_face_sets()?;
    }
    if let Some(targets) = operation.targets.as_ref()
        && let Some(recipe) = &targets.face_contours
    {
        if !spec::targets::face_contours(operation.kind) {
            return Err(format!("{} does not accept Face Contours.", operation.kind));
        }
        if operation.kind == OpKind::Trace
            && crate::spec::params::TRACE_DEPTH_FROM
                .get(&operation.overrides)
                .and_then(Value::as_str)
                == Some("surface")
        {
            return Err("Remove Face Contours. Pick the receiving faces and guide edges separately for Project onto faces.".into());
        }
        if !targets.chains.is_empty()
            || targets.chain_source.is_some()
            || !targets.chain_uses.is_empty()
            || targets.swarf.is_some()
            || targets.open_closure.is_some()
            || !targets.faces.is_empty()
            || !targets.edges.is_empty()
            || targets.has_geometry_references()
            || !targets.features.is_empty()
            || targets.filter.is_some()
            || targets.axial.is_some()
        {
            return Err("Choose Face Contours or other geometry for this toolpath.".into());
        }
        let chains = recipe.resolve(surface.part)?;
        // Keep the source of an actual pocket floor until its direction has
        // been checked. Once reduced to edges, the reverse side of the same
        // floor can look like a perfectly valid projected machining boundary.
        // Inner trims, stock boundaries, explicitly picked chains and wall
        // profiles have independent projection semantics.
        if matches!(
            operation.kind,
            OpKind::FlatFinish | OpKind::Roughing | OpKind::Slot
        ) && recipe.loops != FaceContourLoops::Inner
            && targets.stock_chains.is_empty()
        {
            let axis = serde_json::from_value(surface.setup["rotation"][2].clone())
                .map_err(|e| format!("Setup rotation: {e}"))?;
            for floor in surface.part.analysis["features"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|feature| crate::authoring::pocket_floor(surface.part, feature))
            {
                if !crate::authoring::planar::along(floor.outward, axis)
                    && recipe
                        .faces
                        .iter()
                        .any(|&face| floor.faces.contains(&(face as u64)))
                {
                    return Err(
                        "The tool must face the selected pocket floor. Check the tool direction."
                            .into(),
                    );
                }
            }
        }
        let mut scoped = operation.clone();
        let targets = scoped.targets.as_mut().expect("selected operation");
        targets.face_contours = None;
        targets.chains = chains;
        return geometry(&scoped, templates, surface);
    }
    if let Some(targets) = operation.targets.as_ref() {
        if spec::targets::axial_selection(operation.kind) {
            return crate::plan::axial::geometry(operation, targets, surface.part, surface.setup);
        }
        if targets.axial.is_some() {
            return Err("This toolpath does not accept holemaking geometry.".into());
        }
    }
    let resolved_operation;
    let operation = if let Some(targets) = operation.targets.as_ref()
        && targets.has_geometry_references()
    {
        let mut scoped = operation.clone();
        scoped.targets = Some(targets.resolve_geometry_references(surface.part)?);
        resolved_operation = scoped;
        &resolved_operation
    } else {
        operation
    };
    let augmented;
    let templates = if operation.kind == OpKind::OutsideProfile
        && let Some(targets) = operation.targets.as_ref()
        // A guide only needs a plane. Inferring an extra counterbore
        // band from the part also needs a setup with a stock frame.
        && (!targets.faces.is_empty()
            || !targets.chains.is_empty() && surface.setup.get("stock").is_some())
        && surface.part.mesh.get("face_wires").is_some()
        && let Some(walls) = feature_chains::seat_walls(targets, surface)?
    {
        // Pass only contact bands into guide expansion. This also keeps
        // recursive resolution of the resulting STEP chains on the same bands.
        let mut bands = templates
            .iter()
            .filter(|t| t["kind"] == OpKind::OutsideProfile && t["wall_bands"].is_array())
            // The setup may already expose the same shoulder as a pocket.
            .filter(|t| {
                !walls
                    .iter()
                    .any(|wall| wall["wall_bands"] == t["wall_bands"])
            })
            .cloned()
            .collect::<Vec<_>>();
        bands.extend(walls);
        let qualified: HashSet<_> = bands
            .iter()
            .flat_map(|wall| wall["target_faces"].as_array().into_iter().flatten())
            .filter_map(Value::as_u64)
            .collect();
        if !targets.faces.iter().all(|id| qualified.contains(id)) {
            return Err("Select the counterbore walls without the pilot or floor. Finish the pilot with Bore.".into());
        }
        augmented = bands;
        augmented.as_slice()
    } else {
        templates
    };
    let mut result = resolve_geometry(operation, templates, surface)?;
    if let Some(targets) = operation.targets.as_ref()
        && !targets.chains.is_empty()
        && result.get("resolved_chains").is_none()
    {
        result["resolved_chains"] = json!(targets.chains);
    }
    Ok(result)
}

pub(crate) fn axial_boundary(
    part: &crate::Part,
    setup: &Value,
    chains: &[GeometryChain],
) -> Result<chipwise_geom::Region2, String> {
    if chains
        .iter()
        .any(|chain| !chain.closed || chain.has_extensions() || chain.has_placement())
    {
        return Err("Hole containment requires closed loops without offsets or extensions.".into());
    }
    area_chains::region(
        &SurfaceTargets::new(part, setup),
        chains,
        OpenClosure::default(),
    )
}

/// Resolve the operator's dimensions before feeds, cutter fit and the
/// helical path are calculated. Never silently change the pilot in the part.
pub(crate) fn thread_dimensions(operation: &Operation, group: &mut Value) -> Result<(), String> {
    use crate::spec::settings::{PITCH, THREAD_MAJOR};
    let field = |key: &str, fallback: &str| {
        operation
            .overrides
            .get(key)
            .unwrap_or(&group[fallback])
            .as_f64()
            .filter(|v| *v > 0.0)
    };
    let major =
        field(THREAD_MAJOR.native, "major").ok_or("Set a positive thread major diameter.")?;
    let pitch = field(PITCH.native, "pitch").ok_or("Set a positive thread pitch.")?;
    let pilot = group["start_diameter"]
        .as_f64()
        .ok_or("Pick a threaded hole with a pilot diameter.")?;
    if major <= pilot || pitch >= major {
        return Err("The major diameter must exceed the pilot diameter and the pitch.".into());
    }
    if group["major"].as_f64() != Some(major) || group["pitch"].as_f64() != Some(pitch) {
        if group["optional_thread"] != true {
            return Err("The requested size or pitch conflicts with the specified thread.".into());
        }
        if group["finished_thread_diameter"] == true
            && group["model_diameter"].as_f64() != Some(major)
        {
            return Err("The major diameter must match the finished bore in the model.".into());
        }
        let expected =
            crate::thread_recognition::standard_tap_drill(major, pitch).unwrap_or(major - pitch);
        if (pilot - expected).abs() > 0.035 {
            return Err(format!(
                "M{major}×{pitch} needs a Ø{expected} mm pilot. This hole has a Ø{pilot} mm pilot."
            ));
        }
        if let (Some(top), Some(bottom)) =
            (group["top_z"].as_f64(), group["pilot_bottom_z"].as_f64())
        {
            let length = crate::thread_recognition::inferred_thread_depth(
                top - bottom,
                pitch,
                group["through"] == true,
            )
            .ok_or("The pilot is too shallow for this thread pitch.")?;
            group["thread_depth_mm"] = json!(length);
            group["bottom_z"] = json!(crate::plan::r(top - length));
        }
        group["major"] = json!(major);
        group["pitch"] = json!(pitch);
        group["designation"] = json!(format!("M{major}×{pitch}"));
        group["spec"] = group["designation"].clone();
    }
    Ok(())
}

fn resolve_geometry(
    operation: &Operation,
    templates: &[Value],
    surface: &SurfaceTargets<'_>,
) -> Result<Value, String> {
    let Some(targets) = operation.targets.as_ref() else {
        return geometry_without_chains(operation, templates, surface);
    };
    let strategy = target_strategy(operation.kind.as_str()).ok_or("unknown operation kind")?;
    let kind = strategy.native_kind;
    let rules = &strategy.targets;
    if targets.swarf.is_some() && (kind != OpKind::SwarfFinish || targets.chains.is_empty()) {
        return Err("Guide synchronization belongs to a Swarf guide pair.".into());
    }
    if kind == OpKind::Slot
        && let Some(filter) = &targets.filter
        && (!targets.faces.is_empty()
            || !targets.edges.is_empty()
            || !targets.features.is_empty()
            || !targets.chains.is_empty()
            || targets.chain_source.is_some()
            || !matches!(filter, TargetFilter::One(id) if rules.feature_scope().is_some_and(|scope| scope.as_str() == id)))
    {
        return Err(
            "Choose the complete set for this toolpath or pick individual geometry.".into(),
        );
    }
    if !targets.chain_uses.is_empty() {
        return Err("Local chain settings require a resolved source.".into());
    }
    if targets.chain_source.is_some() {
        return Err("Operation chain reference has not been resolved.".into());
    }
    let supported = spec::targets::chain_kinds(kind);
    for chain in &targets.chains {
        if chain.has_extensions() && (chain.closed || !spec::targets::chain_extensions(kind)) {
            return Err(format!("{kind} cannot extend the ends of this chain."));
        }
        let form = if chain.closed { "closed" } else { "open" };
        if !supported.contains(&form) {
            return Err(format!("{kind} does not accept {form} chains."));
        }
        // The receiving operation resolves its STEP guides in its own chart.
        // Planarity and offset topology are checked there, including at an index.
        if chain.has_placement() && !spec::targets::chain_placement(kind) {
            return Err(format!("{kind} takes no cutter side or offset on a chain."));
        }
    }
    if targets
        .stock_chains
        .iter()
        .any(GeometryChain::has_placement)
    {
        return Err("A stock contour takes no cutter side or offset.".into());
    }
    if targets.open_closure.is_some()
        && (spec::targets::chain_closures(kind).is_empty()
            || targets.chains.iter().all(|chain| chain.closed))
    {
        return Err("Stock closure requires an open area chain.".into());
    }
    if let Some(result) = chart_chains::geometry(operation, templates, surface, rules)? {
        return Ok(result);
    }
    if !targets.stock_chains.is_empty() {
        if targets.stock_chains.iter().any(|chain| !chain.closed) {
            return Err("A stock contour must be a closed loop.".into());
        }
        if !spec::targets::stock_contours(kind) {
            return Err(format!("{kind} does not take stock contours."));
        }
        return area_chains::geometry(operation, templates, surface, rules.resolution);
    }
    match kind {
        OpKind::Trace => return trace::geometry(operation, templates, surface),
        OpKind::Groove => return groove::geometry(targets, surface),
        OpKind::Slot => return slot::geometry(operation, templates, surface),
        OpKind::EdgeChamfer => return chamfer::geometry(operation, templates, surface),
        _ => {}
    }
    if !targets.chains.is_empty() {
        if kind == OpKind::OutsideProfile {
            return guide_chains::geometry(kind, operation, templates, surface);
        }
        if matches!(
            rules.resolution,
            Resolution::Facing
                | Resolution::Roughing
                | Resolution::Rest
                | Resolution::Flat
                | Resolution::Surface
        ) {
            return area_chains::geometry(operation, templates, surface, rules.resolution);
        }
        return Err(format!("No chain consumer for {kind}."));
    }
    // Face/feature picks provide the same editable edge guides as a manual
    // selection. Keep the original targets for width, machining level and side.
    if (!targets.faces.is_empty() || !targets.features.is_empty())
        && targets.edges.is_empty()
        && targets.filter.is_none()
        && surface.part.mesh.get("face_wires").is_some()
    {
        let surface_pick = matches!(rules.resolution, Resolution::Rest | Resolution::Surface);
        match kind {
            OpKind::OutsideProfile => {
                // A recognized exterior profile carries its original section arcs,
                // flip preparation, and full-depth limit.
                if let Ok(qualified) = geometry_without_chains(operation, templates, surface) {
                    return Ok(qualified);
                }
                let chains = match feature_chains::guide_chains(targets, surface, templates) {
                    Ok(chains) => chains,
                    Err(reason) => {
                        if operation.orientation.is_none()
                            && targets.features.is_empty()
                            && let Some(model) = templates.iter().find(|t| {
                                t["kind"] == OpKind::Roughing && t.get("refusal").is_none()
                            })
                            && let Some(target) = crate::plan::picked_exterior(
                                surface.part,
                                surface.setup,
                                model,
                                &targets.faces,
                            )
                        {
                            return Ok(target);
                        }
                        return Err(reason);
                    }
                };
                let mut expanded = operation.clone();
                expanded
                    .targets
                    .as_mut()
                    .expect("selected operation")
                    .chains = chains;
                // The wall templates already include the picked stages in
                // this frame. Resolve their chains without re-slicing the part.
                let mut result = resolve_geometry(&expanded, templates, surface)?;
                result["resolved_chains"] = json!(expanded.targets.unwrap().chains);
                return Ok(result);
            }
            OpKind::Facing | OpKind::FlatFinish => {
                return feature_chains::face_contact_geometry(operation, templates, surface);
            }
            _ if surface_pick => {
                if let Some(floors) = feature_chains::area_faces(targets, surface, true)? {
                    return feature_chains::surface_geometry(
                        operation,
                        templates,
                        surface,
                        floors,
                        rules.resolution,
                    );
                }
            }
            _ => {}
        }
    }
    geometry_without_chains(operation, templates, surface)
}

pub(crate) fn indexed_hole_hint(kind: OpKind) -> Option<&'static str> {
    match kind {
        OpKind::Thread | OpKind::Tap => {
            Some("Pick threaded holes that open toward the selected tool axis.")
        }
        OpKind::Drilling
        | OpKind::Reaming
        | OpKind::Counterbore
        | OpKind::Bore
        | OpKind::Spot
        | OpKind::Holes => {
            Some("Pick holes that open toward the selected tool axis or flip the tool direction.")
        }
        _ => None,
    }
}

fn geometry_without_chains(
    operation: &Operation,
    templates: &[Value],
    surface: &SurfaceTargets<'_>,
) -> Result<Value, String> {
    let strategy = target_strategy(operation.kind.as_str()).ok_or("unknown operation kind")?;
    let kind = strategy.native_kind;
    let rules = &strategy.targets;
    let targets = operation
        .targets
        .as_ref()
        .ok_or("missing operation targets")?;
    if rules.resolution == Resolution::Roughing
        && (!targets.faces.is_empty() || !targets.features.is_empty() || !targets.edges.is_empty())
    {
        return roughing::geometry(targets, templates, surface);
    }
    if rules.resolution == Resolution::Rest {
        let mut faces = surface.faces(targets, rules)?;
        faces.sort_unstable();
        faces.dedup();
        let mut geometry = json!({});
        // Rest cuts reach as deep as the lowest face they may touch; the
        // automatic stickout is sized from the stock top down to it.
        if let Some(z) = templates
            .iter()
            .find(|template| template["face_ranges"].is_array())
            .and_then(|template| deepest_upward_z(template, &faces))
        {
            geometry["reach_floor_z"] = json!(z);
        }
        if !faces.is_empty() {
            feature_chains::record_face_wires(&mut geometry, surface, &faces);
            geometry["target_faces"] = json!(faces);
            geometry["faces"] = json!(faces);
        }
        return Ok(geometry);
    }
    if rules.resolution == Resolution::Swarf {
        let mut faces = surface.faces(targets, rules)?;
        if let Some(names) = operation.overrides.get("face_names") {
            for name in names
                .as_array()
                .ok_or("Swarf face_names must be an array")?
            {
                let name = name.as_str().ok_or("Swarf face names must be strings")?;
                let id = surface.part.analysis["faces"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|face| face["name"] == name)
                    .and_then(|face| face["id"].as_u64())
                    .ok_or_else(|| format!("Unknown swarf face {name:?}"))?;
                faces.push(id);
            }
        }
        faces.sort_unstable();
        faces.dedup();
        for &id in &faces {
            let range = usize::try_from(id)
                .ok()
                .and_then(|id| surface.part.mesh["faces"].get(id));
            if range.and_then(|range| range[1].as_u64()).unwrap_or(0) == 0 {
                return Err("A picked face has no machinable STEP surface".into());
            }
        }
        // What is missing, said as state: the Geometry tab shows how to pick it.
        if rules.faces.is_empty() {
            // A trace follows picked edges, or the edges of picked faces.
            if faces.is_empty() && targets.edges.is_empty() && targets.chains.is_empty() {
                return Err("No edges picked.".into());
            }
        } else if faces.len() < rules.min_count {
            return Err("No wall faces picked.".into());
        }
        let mut geometry = json!({"faces":faces,"target_faces":faces});
        if !targets.edges.is_empty() {
            geometry["edges"] = json!(targets.edges);
        }
        return Ok(geometry);
    }
    let source_kind = rules.template_kind.unwrap_or(kind);
    let source_rules = spec::native_targets(source_kind);
    let surface_finish = rules.resolution == Resolution::Surface;
    let surface_faces = if surface_finish {
        surface.faces(targets, rules)?
    } else {
        Vec::new()
    };
    if !surface_faces.is_empty() {
        let template = templates
            .iter()
            .find(|candidate| candidate["kind"] == source_kind)
            .or_else(|| {
                // Roughing templates also carry the protected mesh when the
                // setup has no automatic surface-finishing pass.
                templates
                    .iter()
                    .find(|candidate| candidate["kind"] == "roughing")
            })
            .filter(|candidate| candidate.get("refusal").is_none())
            .ok_or("no qualified setup surface is available for the selected faces")?;
        let mut geometry = selected_surface(template, &surface_faces)?;
        geometry["target_faces"] = geometry["faces"].clone();
        geometry[crate::finish_selection::MACHINING_FACES] = geometry["faces"].clone();
        geometry.as_object_mut().unwrap().remove("slope_from_deg");
        geometry.as_object_mut().unwrap().remove("slope_to_deg");
        return Ok(geometry);
    }
    let mut missing_faces: HashSet<_> = targets.faces.iter().copied().collect();
    let mut missing_edges: HashSet<_> = targets.edges.iter().map(String::as_str).collect();
    let mut missing_features: HashSet<_> = targets.features.iter().map(String::as_str).collect();
    let filter = targets.filter.as_ref();
    let unpicked =
        missing_faces.is_empty() && missing_edges.is_empty() && missing_features.is_empty();
    let no_targets = unpicked && filter.is_none();
    let mut matches = Vec::new();
    for candidate in templates {
        let candidate_kind = OpKind::of(&candidate["kind"]);
        if candidate_kind != Some(source_kind) || candidate.get("refusal").is_some() {
            continue;
        }
        // Auto and complete exterior selections use the setup outline. Wall
        // faces expand to actual STEP rims below, even when a whole band was
        // picked. Do not include a second pass for a matching wall template.
        if source_kind == OpKind::OutsideProfile
            && candidate["wall_bands"].is_array()
            && (no_targets || surface.part.mesh.get("face_wires").is_some())
        {
            continue;
        }
        let contour_edges = candidate["contour_edge_ids"]
            .as_array()
            .filter(|_| source_kind == OpKind::OutsideProfile);
        // A template planned at an index of its own is not this
        // operation's to cut when the operation holds its own index.
        if operation.orientation.is_some() && candidate.get("orientation").is_some() {
            continue;
        }
        let filter_matches = filter.is_some_and(|filter| {
            candidate["target_filter"]
                .as_str()
                .is_some_and(|name| filter.contains(name))
                || (source_rules.resolution == Resolution::Facing
                    || source_rules.resolution == Resolution::Flat && candidate["top_face"] == true)
                    && source_rules.accepts_preset(TargetPreset::AllTopFaces)
                    && filter.contains(TargetPreset::AllTopFaces.as_str())
        });
        let mut exact = OperationTargets::default();
        let face_ids = if source_rules.picks_target_faces {
            candidate.get("target_faces").unwrap_or(&candidate["faces"])
        } else {
            &candidate["faces"]
        };
        for face in face_ids
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_u64)
        {
            if targets.faces.contains(&face) {
                missing_faces.remove(&face);
                exact.faces.push(face);
            }
        }
        for (key, asked, missing, selected) in [
            (
                if contour_edges.is_some() {
                    "contour_edge_ids"
                } else {
                    "edge_ids"
                },
                &targets.edges,
                &mut missing_edges,
                &mut exact.edges,
            ),
            (
                "features",
                &targets.features,
                &mut missing_features,
                &mut exact.features,
            ),
        ] {
            for id in candidate[key]
                .as_array()
                .into_iter()
                .flatten()
                .chain(
                    candidate["upper_edge_ids"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|_| {
                            key == "edge_ids" && source_rules.resolution == Resolution::Chamfer
                        }),
                )
                .filter_map(Value::as_str)
            {
                if asked.iter().any(|target| target == id) {
                    missing.remove(id);
                    selected.push(id.to_owned());
                }
            }
        }
        if source_rules.resolution != Resolution::Chamfer
            && candidate["target_filter"] == "edgeSelection"
            && exact.edges.is_empty()
        {
            continue;
        }
        let mut contour_z = None;
        if let Some(edges) = contour_edges {
            if source_rules.accepts_preset(TargetPreset::AllOuterTopEdges)
                && filter
                    .is_some_and(|filter| filter.contains(TargetPreset::AllOuterTopEdges.as_str()))
            {
                exact.edges = edges
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect();
            }
            if !exact.edges.is_empty() {
                if exact.edges.len() != edges.len() {
                    return Err("Select the complete outer edge loop for this contour.".into());
                }
                let ids = exact
                    .edges
                    .iter()
                    .map(|id| format!("edge-{id}"))
                    .collect::<Vec<_>>();
                let points = surface.part.edge_loop(&ids)?;
                if !targets.edges.is_empty() {
                    let points = directed_curve::DirectedCurve {
                        points,
                        closed: true,
                    }
                    .in_frame(&crate::plan::setup_transform(surface.setup)?);
                    points.planar_profile()?;
                    contour_z = Some(points.points[0][2]);
                }
            }
        }
        // A modeled seat is a separate cut even when every ordinary sharp
        // edge is being deburred. Require a pick on the seat or its trims.
        let seat = candidate["target_filter"] == "edgeSelection" && candidate["modeled"] == true;
        if (filter_matches || no_targets) && !seat {
            matches.push(candidate.clone());
        } else if !exact.faces.is_empty() || !exact.edges.is_empty() || !exact.features.is_empty() {
            let mut geometry = select(candidate, &exact)?;
            if let Some(z) = contour_z {
                geometry["contour_z"] = json!(z);
                geometry["floor_z"] = json!(z);
            }
            matches.push(geometry);
        }
    }
    // Setup floors exclude bottoms assigned to dedicated operations. A face
    // or its complete trimming loops explicitly ask to finish that surface.
    if kind == OpKind::FlatFinish
        && !missing_faces.is_empty()
        && let Some(model) = templates
            .iter()
            .find(|target| target["kind"] == OpKind::Roughing && target.get("refusal").is_none())
    {
        for flat in crate::plan::picked_flats(surface.part, surface.setup, model, &missing_faces)? {
            for id in flat["target_faces"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_u64)
            {
                missing_faces.remove(&id);
            }
            matches.push(flat);
        }
    }
    if !missing_edges.is_empty() {
        // The workbench shows which edges were picked; their internal ids
        // mean nothing to a machinist.
        return Err(match missing_edges.len() {
            1 => "This toolpath can't reach the picked edge in this setup.".to_owned(),
            n => format!("This toolpath can't reach {n} picked edges in this setup."),
        });
    }
    if !missing_faces.is_empty() || !missing_features.is_empty() {
        return Err("one or more selected face, edge, or feature IDs have no reachable geometry for this operation".into());
    }
    if surface_finish {
        // The parallel template carries the full protected mesh even if the
        // automatic shallow pass cuts only a band of contact slopes.
        for candidate in &mut matches {
            if no_targets
                && candidate["indices"].is_array()
                && let Some(extent) = SurfaceExtent::of(&crate::plan::mesh_triangles(candidate)?)
            {
                extent.record(candidate);
            }
            let geometry = candidate.as_object_mut().expect("finish template");
            geometry.remove("slope_from_deg");
            geometry.remove("slope_to_deg");
        }
    }
    match matches.len() {
        // An authored outside contour can follow the model's projection
        // when no simple vertical exterior is recognized in this setup.
        0 if no_targets && kind == OpKind::OutsideProfile => silhouette_profile(surface, templates),
        // A model scope or a standalone machining boundary needs the
        // protected setup mesh even when this index has no generated
        // surface pass. Explicit faces and filters never widen to it.
        0 if no_targets && surface_finish => {
            let model = templates
                .iter()
                .find(|candidate| {
                    candidate["kind"] == OpKind::Roughing
                        && candidate.get("refusal").is_none()
                        && candidate["face_ranges"].is_array()
                })
                .ok_or("No qualified setup surface is available for surface finishing.")?;
            let extent = SurfaceExtent::of(&crate::plan::mesh_triangles(model)?)
                .ok_or("No upward-facing setup surface is available for surface finishing.")?;
            let mut finish = model.clone();
            let reserve = model["surface_error_mm"].as_f64().unwrap_or(0.0);
            finish["floor_z"] = json!(extent.low - reserve);
            extent.record(&mut finish);
            finish["stock_to_leave_mm"] = json!(reserve);
            finish["kind"] = json!(kind);
            Ok(finish)
        }
        0 if no_targets && rules.resolution == Resolution::Chamfer => Ok(json!({"regions":[]})),
        0 if no_targets => {
            Err("Pick what it should cut: this setup has nothing it can find by itself.".into())
        }
        0 => Err("no matching reachable geometry for these targets in this setup".into()),
        1 => Ok(matches.remove(0)),
        // Each indexed hole has its own template. Preserve the chart only
        // when the entire pick was resolved in that frame.
        _ if matches.iter().all(|target| target["index_chart"] == true) => {
            Ok(json!({"regions":matches, "index_chart":true}))
        }
        _ => Ok(json!({"regions":matches})),
    }
}

fn silhouette_profile(surface: &SurfaceTargets<'_>, templates: &[Value]) -> Result<Value, String> {
    use chipwise_geom::{OffsetOptions, Point2, Region2};
    let model = templates
        .iter()
        .find(|candidate| {
            candidate["kind"] == OpKind::Roughing && candidate.get("refusal").is_none()
        })
        .ok_or("No qualified setup model is available for the outside contour.")?;
    let error = model["surface_error_mm"]
        .as_f64()
        .filter(|error| *error >= 0.0 && error.is_finite())
        .ok_or("The model's mesh accuracy is unavailable for the outside contour.")?;
    let floor = model["floor_z"]
        .as_f64()
        .ok_or("No cutting floor is available for the outside contour.")?
        .max(crate::fixtures::lowest_side_depth(surface.setup).unwrap_or(f64::NEG_INFINITY));
    let project = crate::plan::setup_transform(surface.setup)?;
    let triangles = crate::plan::mesh_triangles(&surface.part.mesh)?
        .into_iter()
        .map(|triangle| {
            triangle.map(|point| {
                let [x, y, _] = project(point);
                Point2::new(x, y)
            })
        })
        .collect::<Vec<_>>();
    let options = OffsetOptions {
        tolerance_mm: 0.001,
    };
    let invalid = |why| format!("Building the outside silhouette: {why}");
    let shadow = Region2::union_triangles(&triangles, options).map_err(invalid)?;
    let [component] = shadow.components() else {
        return Err(
            "Pick an outside contour when the model has no single outer silhouette.".into(),
        );
    };
    // Holes are interior to this contour. Enclose the projected mesh and
    // its approximation error even if a chord falls inside the STEP model.
    let outer = Region2::from_contours(vec![component.outer.clone()], options.tolerance_mm)
        .map_err(invalid)?;
    let reserve = error + shadow.approximation().total_error_mm() + 2.0 * options.tolerance_mm;
    let grown = outer.offset(reserve, options).map_err(invalid)?.region;
    let [outline] = grown.components() else {
        return Err("Could not form one outside silhouette from this model.".into());
    };
    Ok(json!({
        "kind": OpKind::OutsideProfile,
        "target_key": "outside-silhouette",
        "outer": outline.outer.to_bulges(),
        "holes": [],
        "boundaries": "outer",
        "top_z": model["top_z"],
        "floor_z": floor,
    }))
}

pub(crate) fn apply_nominal_threads(
    operation: &Operation,
    matches: &mut [Value],
) -> Result<(), String> {
    if let Some(rule) = target_strategy(operation.kind.as_str())
        .and_then(|s| s.targets.nominal_holes)
        .filter(|r| operation.overrides.contains_key(r.pilot_setting))
    {
        let pilot = operation.overrides[rule.pilot_setting]
            .as_f64()
            .filter(|value| *value > 0.0)
            .ok_or("Supply a positive tap_drill_mm for the finished hole selection.")?;
        for candidate in matches {
            let recognized = candidate["thread"].clone();
            let model_diameter = recognized["model_diameter"]
                .as_f64()
                .or_else(|| candidate["diameter"].as_f64())
                .ok_or("Missing finished thread diameter.")?;
            // An explicit pilot smaller than a tentative tap-drill match
            // still supports saved operations on a modelled major diameter.
            let use_recognized_thread = recognized["major"].is_number()
                && (recognized["basis"] != "tap_drill_diameter"
                    || (pilot - model_diameter).abs() <= 1e-6);
            let diameter = if use_recognized_thread {
                recognized["major"].as_f64().unwrap_or(model_diameter)
            } else {
                model_diameter
            };
            if pilot >= diameter {
                return Err(
                    "The pilot diameter must be smaller than the finished thread diameter.".into(),
                );
            }
            if let Some(fields) = recognized.as_object().filter(|_| use_recognized_thread) {
                for (key, value) in fields {
                    candidate[key] = value.clone();
                }
            } else {
                candidate["top_z"] = candidate["bore_top_z"].clone();
                candidate["through"] = json!(candidate["bottom"] == "through");
                candidate["finished_thread_diameter"] = json!(true);
            }
            candidate["major"] = json!(diameter);
            candidate["start_diameter"] = json!(pilot);
            if candidate["pitch"].is_null() || recognized["basis"] == "nominal_major_diameter" {
                candidate["pitch"] = operation
                    .overrides
                    .get("pitch_mm")
                    .cloned()
                    .unwrap_or_else(|| candidate["pitch"].clone());
            }
        }
    }
    Ok(())
}

pub(crate) fn rest_kind(kind: &str) -> bool {
    kind.parse()
        .is_ok_and(|kind| spec::FinishClass::for_native_kind(kind) == spec::FinishClass::Rest)
}

#[derive(Default)]
pub(crate) struct BoundaryCapture {
    pub area: OnceCell<OpenAreaBoundary>,
    pub tie: std::cell::Cell<Option<usize>>,
}

pub(crate) struct SurfaceTargets<'a> {
    part: &'a Part,
    setup: &'a Value,
    edges: OnceCell<Result<Vec<Vec<usize>>, String>>,
    boundary: Option<&'a BoundaryCapture>,
    finish_mm: f64,
}

impl<'a> SurfaceTargets<'a> {
    pub(crate) fn new(part: &'a Part, setup: &'a Value) -> Self {
        Self {
            part,
            setup,
            edges: OnceCell::new(),
            boundary: None,
            finish_mm: 0.01,
        }
    }

    pub(crate) fn finishing(mut self, mm: f64) -> Self {
        self.finish_mm = mm;
        self
    }

    // Scope the capture to one receiving operation, after donor expansion
    // and index resolution. Nothing is attached to saved or cached geometry.
    pub(crate) fn query_area(
        &self,
        op: &Operation,
        templates: &[Value],
        out: &BoundaryCapture,
    ) -> Result<Value, String> {
        let query = SurfaceTargets {
            boundary: Some(out),
            finish_mm: self.finish_mm,
            ..SurfaceTargets::new(self.part, self.setup)
        };
        geometry(op, templates, &query)
    }

    fn faces(&self, targets: &OperationTargets, rules: &TargetSpec) -> Result<Vec<u64>, String> {
        let mut faces = targets.faces.clone();
        let mut edges = targets.edges.clone();
        for id in &targets.features {
            if let Some(model) = &self.part.model {
                let members = model
                    .feature_faces(id)
                    .filter(|members| !members.is_empty())
                    .ok_or_else(|| format!("Feature {id} has no resolved finishing faces"))?;
                faces.extend(members.iter().copied().map(u64::from));
                continue;
            }
            let feature = self.part.analysis["features"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|feature| feature["id"] == *id);
            let ids = feature
                .and_then(|feature| feature["faces"].as_array())
                .filter(|ids| !ids.is_empty())
                .ok_or_else(|| format!("Feature {id} has no resolved finishing faces"))?;
            for member in ids {
                faces.push(
                    member
                        .as_u64()
                        .ok_or_else(|| format!("Feature {id} has an invalid machining face."))?,
                );
            }
        }
        let filters = match &targets.filter {
            Some(TargetFilter::One(filter)) => std::slice::from_ref(filter),
            Some(TargetFilter::Many(filters)) => filters,
            None => &[],
        };
        for filter in filters {
            match rules
                .filters
                .iter()
                .find(|preset| preset.as_str() == filter)
            {
                Some(TargetPreset::AllTopFaces) => {
                    let transform = crate::plan::setup_transform(self.setup)?;
                    let top = crate::plan::stock_bounds(self.part.bbox, self.setup, false)
                        .ok_or("Missing setup part bounds")?
                        .max[2];
                    let rotation: [[f64; 3]; 3] =
                        serde_json::from_value(self.setup["rotation"].clone())
                            .map_err(|error| format!("Setup rotation: {error}"))?;
                    faces.extend(
                        self.part.analysis["faces"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|face| {
                                if face["kind"] != "plane" {
                                    return None;
                                }
                                let centroid: [f64; 3] =
                                    serde_json::from_value(face["centroid"].clone()).ok()?;
                                let normal: [f64; 3] =
                                    serde_json::from_value(face["direction"].clone()).ok()?;
                                let normal_z: f64 =
                                    normal.iter().zip(rotation[2]).map(|(n, z)| n * z).sum();
                                (normal_z > 0.999 && (transform(centroid)[2] - top).abs() <= 0.05)
                                    .then(|| face["id"].as_u64())
                                    .flatten()
                            }),
                    );
                }
                Some(TargetPreset::AllOuterTopEdges) => {
                    edges.extend(
                        self.setup["outer_top_edge_ids"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(Value::as_str)
                            .map(str::to_owned),
                    );
                }
                Some(TargetPreset::AllHoleEdges) => {
                    edges.extend(
                        self.setup["hole_edge_labels"]
                            .as_object()
                            .into_iter()
                            .flat_map(|labels| labels.keys().cloned()),
                    );
                }
                _ => return Err(format!("Unknown finishing target filter {filter}")),
            }
        }
        if !edges.is_empty() {
            let incidence = self
                .edges
                .get_or_init(|| self.part.edge_faces())
                .as_ref()
                .map_err(Clone::clone)?;
            for id in edges {
                let owners = id
                    .strip_prefix("edge-")
                    .unwrap_or(&id)
                    .parse::<usize>()
                    .ok()
                    .and_then(|index| incidence.get(index))
                    .filter(|owners| !owners.is_empty())
                    .ok_or("A picked edge has no resolved finishing faces")?;
                faces.extend(owners.iter().map(|&index| index as u64));
            }
        }
        if faces.is_empty() && !filters.is_empty() {
            return Err("No finishing faces match the selected geometry filter".into());
        }
        if let Some(ranges) = self.part.mesh["faces"].as_array()
            && faces.iter().any(|&id| {
                usize::try_from(id)
                    .ok()
                    .and_then(|i| ranges.get(i))
                    .is_none()
            })
        {
            return Err("A picked face is no longer in the model. Re-pick or remove it.".into());
        }
        Ok(faces)
    }
}

/// Resolve a set of face IDs without constructing a cutter containment region.
fn selected_surface(template: &Value, faces: &[u64]) -> Result<Value, String> {
    let mut unique = faces.to_vec();
    unique.sort_unstable();
    unique.dedup();
    let triangles = selected_triangles(
        &template["positions"],
        &template["indices"],
        &template["face_ranges"],
        &unique,
    )?;
    let extent = SurfaceExtent::of(&triangles)
        .ok_or("These faces point away from the tool. Change the tool direction or select faces on the tool side.")?;
    let error = template["surface_error_mm"].as_f64().unwrap_or(0.);
    let mut geometry = template.clone();
    geometry["faces"] = json!(unique);
    geometry["selected_floor_z"] = json!(extent.low - error);
    geometry["selected_finish_flat"] = json!(extent.high - extent.low <= 1e-6);
    extent.record(&mut geometry);
    Ok(geometry)
}

/// Lowest point of the faces' upward-facing triangles, or of the whole
/// template mesh when no faces are given.
fn deepest_upward_z(template: &Value, faces: &[u64]) -> Option<f64> {
    let all: Vec<u64>;
    let faces = if faces.is_empty() {
        let ranges = template["face_ranges"].as_array()?;
        all = (0..ranges.len() as u64)
            .filter(|&face| ranges[face as usize][1].as_u64().unwrap_or(0) > 0)
            .collect();
        &all
    } else {
        faces
    };
    let triangles = selected_triangles(
        &template["positions"],
        &template["indices"],
        &template["face_ranges"],
        faces,
    )
    .ok()?;
    triangles
        .iter()
        .filter(|[a, b, c]| {
            let (u, v) = ([b[0] - a[0], b[1] - a[1]], [c[0] - a[0], c[1] - a[1]]);
            u[0] * v[1] - u[1] * v[0] >= 0.0
        })
        .flatten()
        .map(|point| point[2])
        .reduce(f64::min)
}

fn selected_triangles(
    positions: &Value,
    indices: &Value,
    ranges: &Value,
    faces: &[u64],
) -> Result<Vec<[[f64; 3]; 3]>, String> {
    let ranges = ranges.as_array().ok_or("mesh is missing its face ranges")?;
    let indices = indices
        .as_array()
        .ok_or("mesh is missing its surface indices")?;
    let mut selected = Vec::new();
    let index = |triangle: u64| {
        triangle
            .checked_mul(3)
            .and_then(|index| usize::try_from(index).ok())
            .ok_or("surface face range exceeds index limits")
    };
    for &face in faces {
        let range = ranges
            .get(usize::try_from(face).map_err(|_| "face ID is outside this part")?)
            .ok_or("a picked face is outside this part")?;
        let first = range[0].as_u64().ok_or("invalid surface face range")?;
        let count = range[1].as_u64().ok_or("invalid surface face range")?;
        if count == 0 {
            return Err("a picked face has no machinable surface".into());
        }
        let end = index(
            first
                .checked_add(count)
                .ok_or("invalid surface face range")?,
        )?;
        selected.extend_from_slice(
            indices
                .get(index(first)?..end)
                .ok_or("surface face range exceeds index limits")?,
        );
    }
    crate::plan::indexed_triangles(positions, &selected)
}

fn select(candidate: &Value, targets: &OperationTargets) -> Result<Value, String> {
    let rules = OpKind::of(&candidate["kind"]).map(spec::native_targets);
    if rules.is_some_and(|rules| rules.resolution == Resolution::Chamfer) {
        return Ok(select_chamfer(candidate, targets));
    }
    let mut result = candidate.clone();
    if !targets.faces.is_empty() {
        if let Some(levels) = result["flat_levels"].as_array_mut() {
            for level in levels {
                if let Some(triangles) = level["triangles_by_face"].as_array_mut() {
                    triangles.retain(|face| {
                        face["face"]
                            .as_u64()
                            .is_some_and(|id| targets.faces.contains(&id))
                    });
                    let present: Vec<u64> = triangles
                        .iter()
                        .filter_map(|face| face["face"].as_u64())
                        .collect();
                    let selected: Vec<_> = triangles
                        .iter()
                        .flat_map(|face| {
                            face["triangles"].as_array().into_iter().flatten().cloned()
                        })
                        .collect();
                    level["triangles"] = json!(selected);
                    level["faces"] = json!(targets.faces);
                    // A walled-in patch kept whole stays walled in. Part of
                    // a patch can border the dropped floor, so it is open.
                    let patches: Vec<Vec<u64>> =
                        serde_json::from_value(level["enclosed_patches"].clone())
                            .unwrap_or_default();
                    let kept: Vec<_> = patches
                        .into_iter()
                        .filter(|patch| patch.iter().all(|face| targets.faces.contains(face)))
                        .collect();
                    let enclosed = !present.is_empty()
                        && present
                            .iter()
                            .all(|face| kept.iter().any(|patch| patch.contains(face)));
                    level["enclosed"] = json!(enclosed);
                    level["enclosed_patches"] = json!(kept);
                } else if level["faces"].as_array().is_some_and(|faces| {
                    faces
                        .iter()
                        .any(|id| id.as_u64().is_some_and(|id| !targets.faces.contains(&id)))
                }) {
                    return Err("a subset of this flat level cannot be resolved safely".into());
                }
            }
            result["faces"] = json!(targets.faces);
            result["target_faces"] = json!(targets.faces);
            result["selected_flat_faces"] = json!(true);
        } else if rules.is_some_and(|rules| rules.resolution == Resolution::Facing) {
            result["target_faces"] = json!(targets.faces);
        } else if candidate
            .get("faces")
            .or_else(|| {
                rules
                    .is_some_and(|rules| rules.picks_target_faces)
                    .then(|| &candidate["target_faces"])
            })
            .unwrap_or(&Value::Null)
            .as_array()
            .is_some_and(|faces| faces.len() != targets.faces.len())
        {
            return Err("this operation requires its complete connected face boundary".into());
        }
    }
    if !targets.edges.is_empty() {
        result["selected_edge_ids"] = json!(targets.edges);
        result["edge_ids"] = json!(targets.edges);
    }
    Ok(result)
}

fn select_chamfer(candidate: &Value, targets: &OperationTargets) -> Value {
    let mut result = candidate.clone();
    let path_selected = |path: &Value| {
        path["edge_id"]
            .as_str()
            .is_some_and(|id| targets.edges.iter().any(|edge| edge == id))
            || path["upper_edges"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .any(|edge| targets.edges.iter().any(|target| target == edge))
            || path["faces"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_u64)
                .any(|face| targets.faces.contains(&face))
            || path["features"]
                .as_array()
                .or_else(|| candidate["features"].as_array())
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .any(|feature| targets.features.iter().any(|target| target == feature))
    };
    for key in ["chamfer_paths", "machining_paths"] {
        if let Some(paths) = result.get_mut(key).and_then(Value::as_array_mut) {
            paths.retain(path_selected);
        }
    }
    let ids: Vec<_> = result["chamfer_paths"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|path| path["edge_id"].as_str())
        .collect();
    let ids = json!(ids);
    result["selected_edge_ids"] = ids.clone();
    result["edge_ids"] = ids;
    if !targets.faces.is_empty() && targets.edges.is_empty() && targets.features.is_empty() {
        result["target_faces"] = json!(targets.faces);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn axial_feature_scopes_require_an_exact_choice_and_never_expand_a_pick() {
        let part = crate::analyse_step(include_bytes!("../../../cam/fixtures/coupons/holes.step"))
            .unwrap();
        let setup = json!({"id":"top","rotation":[[1,0,0],[0,1,0],[0,0,1]],
            "origin_model":[0,0,10],"stock":{"min":[-20,-15,-10],"max":[20,15,0]}});
        let surface = SurfaceTargets::new(&part, &setup);
        let hole = part.analysis["features"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["family"] == "holes" && f["record"]["cbore"].is_object())
            .unwrap()["id"]
            .as_str()
            .unwrap();
        for (kind, scope, count) in [
            (OpKind::Counterbore, "allCounterbores", 1),
            (OpKind::Holes, "allHoles", 4),
            (OpKind::Drilling, "allHoles", 4),
            (OpKind::Reaming, "allHoles", 4),
        ] {
            let resolve = |scope: Option<&str>, feature: Option<&str>| {
                geometry(
                    &Operation {
                        targets: Some(OperationTargets {
                            filter: scope.map(|s| TargetFilter::One(s.into())),
                            features: feature.into_iter().map(str::to_owned).collect(),
                            ..Default::default()
                        }),
                        ..Operation::new(kind)
                    },
                    &[],
                    &surface,
                )
            };
            assert!(
                resolve(None, None).unwrap()["refusal"].is_string(),
                "{kind}"
            );
            let all = resolve(Some(scope), None).unwrap();
            assert_eq!(
                all["axialSites"].as_array().unwrap().len(),
                count,
                "{kind}: {all}"
            );
            assert!(resolve(Some("allThreads"), None).is_err());
            assert!(resolve(Some(scope), Some(hole)).is_err());
            assert_eq!(
                resolve(None, Some(hole)).unwrap()["features"],
                json!([hole])
            );
            let mut suggested = Operation::new(kind);
            suggested.set_targets(OperationTargets::default());
            assert!(suggested.targets.as_ref().unwrap().is_empty());
        }
    }

    #[test]
    fn copied_scope_survives_round_trip_and_never_falls_back_to_another_template() {
        let part = crate::analyse_step(include_bytes!(
            "../../../cam/fixtures/step-units/cube-mm.step"
        ))
        .unwrap();
        let setup = json!({});
        let surface = SurfaceTargets::new(&part, &setup);
        for kind in [OpKind::FlatFinish, OpKind::Roughing] {
            let original = json!({"kind":kind,"faces":[4]});
            let different = json!({"kind":kind,"faces":[5]});
            let mut source = Operation::new(kind);
            source.id = crate::operation_id(&source.setup, kind.as_str(), &original);
            let mut copy: Operation =
                serde_json::from_value(json!(source.copy_for_insert())).unwrap();
            assert!(copy.geometry.is_none());
            let templates = [different.clone(), original.clone()];
            assert_eq!(geometry(&copy, &templates, &surface).unwrap(), original);
            assert!(geometry(&copy, &templates[..1], &surface).is_err());
            copy.set_targets(OperationTargets {
                empty: true,
                ..Default::default()
            });
            assert!(geometry(&copy, &templates, &surface).is_err());
            copy.set_targets(OperationTargets {
                whole: true,
                faces: vec![5],
                ..Default::default()
            });
            assert!(geometry(&copy, &templates, &surface).is_err());
        }
    }

    #[test]
    fn a_generated_wall_and_profile_on_the_same_faces_keep_distinct_scopes() {
        let kind = OpKind::OutsideProfile;
        let profile = json!({"kind":kind, "faces":[1,2], "boundaries":"outer", "floor_z":-5.});
        let mut wall = profile.clone();
        wall["wall_bands"] = json!([{"faces":[1,2]}]);
        let identity = |template| crate::operation_id("top", kind.as_str(), template);
        let mut second = wall.clone();
        second["floor_z"] = json!(-2.);
        assert_ne!(identity(&profile), identity(&wall));
        assert_ne!(identity(&second), identity(&wall));
        let mut unresolved = wall.clone();
        unresolved.as_object_mut().unwrap().remove("wall_bands");
        unresolved["refusal"] = json!("unresolved wall");
        assert_eq!(identity(&unresolved), identity(&wall));
    }

    #[test]
    fn flipped_outer_rim_belongs_to_the_outline_and_not_the_following_wall() {
        let part = crate::analyse_step(include_bytes!(
            "../../../cam/fixtures/step-units/cube-mm.step"
        ))
        .unwrap();
        let bottom = crate::Setup {
            id: "bottom".into(),
            axes: crate::SetupAxes::facing("bottom").unwrap(),
            secondary_roughing: true,
            ..Default::default()
        };
        let plan = crate::plan::plan(
            &part.analysis,
            Some(&part.mesh),
            &crate::plan::Options {
                setups: vec![crate::Setup::default(), bottom],
                second_side: true,
                second_side_grip: Some(3.),
                ..Default::default()
            },
        )
        .unwrap();
        let setup = &plan["setups"][1];
        let templates = setup["operations"].as_array().unwrap();
        let contours = templates
            .iter()
            .filter(|t| t["kind"] == OpKind::OutsideProfile)
            .collect::<Vec<_>>();
        assert_eq!(contours.len(), 2);
        assert_eq!(contours[0]["wall_stock_preparation"], true);
        assert!(contours[0].get("wall_bands").is_none());
        assert!(contours[1]["wall_bands"].is_array());
        let surface = SurfaceTargets::new(&part, setup);
        let selected = geometry(
            &Operation {
                targets: Some(OperationTargets {
                    filter: Some(TargetFilter::One("allOuterTopEdges".into())),
                    ..Default::default()
                }),
                ..Operation::new(OpKind::OutsideProfile)
            },
            templates,
            &surface,
        )
        .unwrap();
        assert_eq!(selected["selected_edge_ids"].as_array().unwrap().len(), 4);
        assert_eq!(selected["outer"], contours[0]["outer"]);
        assert!(selected.get("regions").is_none());
        let indexed =
            crate::plan::indexed_profile(&part, setup, selected["floor_z"].as_f64().unwrap())
                .unwrap()
                .unwrap();
        assert_eq!(indexed["outer"], selected["outer"]);
        assert!(indexed.get("wall_bands").is_none());
    }

    #[test]
    fn user_added_finish_and_outside_contour_can_target_the_existing_setup_model() {
        let part =
            crate::analyse_step(include_bytes!("../../../cam/fixtures/coupons/dome.step")).unwrap();
        let plan = crate::plan::plan(
            &part.analysis,
            Some(&part.mesh),
            &crate::plan::Options {
                setups: vec![crate::Setup::default()],
                ..Default::default()
            },
        )
        .unwrap();
        let setup = &plan["setups"][0];
        let model = setup["operations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|template| template["kind"] == OpKind::Roughing)
            .unwrap();
        for kind in [
            OpKind::ParallelFinish,
            OpKind::SteepShallowFinish,
            OpKind::ScallopFinish,
            OpKind::WaterlineFinish,
        ] {
            let op = Operation {
                targets: Some(OperationTargets {
                    whole: true,
                    ..Default::default()
                }),
                ..Operation::new(kind)
            };
            let targets = geometry(
                &op,
                std::slice::from_ref(model),
                &SurfaceTargets::new(&part, setup),
            )
            .unwrap();
            assert_eq!(targets["kind"], kind);
            assert_eq!(targets["face_ranges"], model["face_ranges"]);
            assert!(targets["floor_z"].is_number());
        }

        let contour = Operation {
            targets: Some(OperationTargets::default()),
            ..Operation::new(OpKind::OutsideProfile)
        };
        let profile = geometry(
            &contour,
            std::slice::from_ref(model),
            &SurfaceTargets::new(&part, setup),
        )
        .unwrap();
        assert_eq!(profile["target_key"], "outside-silhouette");
        assert_eq!(profile["boundaries"], "outer");
        let vertices: Vec<[f64; 3]> = serde_json::from_value(profile["outer"].clone()).unwrap();
        let loop2 = chipwise_geom::Contour2::from_bulges(&vertices, true, 0.001).unwrap();
        let bounds = crate::plan::stock_bounds(part.bbox, setup, false).unwrap();
        assert!(loop2.bounds().min.x < bounds.min[0] && loop2.bounds().max.x > bounds.max[0]);
        assert!(loop2.bounds().min.y < bounds.min[1] && loop2.bounds().max.y > bounds.max[1]);
    }

    #[test]
    fn picked_wall_can_follow_a_bottom_corner_but_not_an_internal_bore() {
        for (step, outer) in [
            (
                include_bytes!("../../../cam/fixtures/coupons/profile.step").as_slice(),
                true,
            ),
            (
                include_bytes!("../../../cam/fixtures/coupons/drilled-plate.step").as_slice(),
                false,
            ),
        ] {
            let part = crate::analyse_step(step).unwrap();
            let plan = crate::plan::plan(
                &part.analysis,
                Some(&part.mesh),
                &crate::plan::Options {
                    setups: vec![crate::Setup::default()],
                    ..Default::default()
                },
            )
            .unwrap();
            let setup = &plan["setups"][0];
            let model = setup["operations"]
                .as_array()
                .unwrap()
                .iter()
                .find(|t| t["kind"] == OpKind::Roughing)
                .unwrap();
            let face = part.analysis["faces"]
                .as_array()
                .unwrap()
                .iter()
                .find(|face| face["kind"] == "cylinder")
                .unwrap()["id"]
                .as_u64()
                .unwrap();
            let op = Operation {
                targets: Some(OperationTargets {
                    faces: vec![face],
                    ..Default::default()
                }),
                ..Operation::new(OpKind::OutsideProfile)
            };
            let result = geometry(
                &op,
                std::slice::from_ref(model),
                &SurfaceTargets::new(&part, setup),
            );
            if outer {
                let target = result.unwrap();
                assert_eq!(target["target_faces"], json!([face]));
                let band = &target["wall_bands"][0];
                assert_eq!(band["floor_z"], model["floor_z"]);
                assert_eq!(band["side"], "outside");
                assert_eq!(band["closed"], false);
                assert!(
                    band["profile"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|v| v[2] != 0.0)
                );
            } else {
                assert!(result.is_err(), "{result:?}");
            }
        }
    }

    #[test]
    fn a_modeled_chamfer_feature_resolves_all_of_its_faces() {
        let mut part = crate::analyse_step(include_bytes!(
            "../../../cam/fixtures/coupons/chamfered-plate.step"
        ))
        .unwrap();
        let features = part.analysis["features"].as_array_mut().unwrap();
        let mut faces = Vec::new();
        features.retain(|feature| {
            if matches!(
                feature["family"].as_str(),
                Some("chamfers" | "oriented_chamfers")
            ) {
                faces.extend(
                    feature["faces"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_u64),
                );
                return false;
            }
            true
        });
        assert!(faces.len() > 1);
        features.push(json!({"id":"bevel","family":"chamfers","faces":faces}));
        let plan = crate::plan::plan(
            &part.analysis,
            Some(&part.mesh),
            &crate::plan::Options {
                setups: vec![crate::Setup::default()],
                ..Default::default()
            },
        )
        .unwrap();
        let setup = &plan["setups"][0];
        let templates = setup["operations"].as_array().unwrap();
        let selected = Operation {
            targets: Some(OperationTargets {
                faces: faces.clone(),
                ..Default::default()
            }),
            ..Operation::new(OpKind::EdgeChamfer)
        };
        let resolved = geometry(&selected, templates, &SurfaceTargets::new(&part, setup)).unwrap();
        let regions = resolved["regions"]
            .as_array()
            .map_or(std::slice::from_ref(&resolved), Vec::as_slice);
        for face in faces {
            assert!(
                regions.iter().any(|region| region["chamfer_paths"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|path| path["faces"]
                        .as_array()
                        .is_some_and(|ids| ids.contains(&json!(face))))),
                "missing bevel face {face}"
            );
        }
    }

    /// Picking floors of a level keeps it walled in only when each kept
    /// face belongs to a walled-in patch picked whole: face 0 is a closed
    /// pocket, faces 1 and 2 one closed pocket, face 3 an open step.
    #[test]
    fn a_picked_floor_stays_walled_in_only_with_whole_walled_in_patches() {
        let face = |id: u64| json!({"face": id, "triangles": []});
        let level = json!({
            "kind": OpKind::FlatFinish,
            "flat_levels": [{"z": 0., "faces": [0, 1, 2, 3],
                "triangles_by_face": [face(0), face(1), face(2), face(3)],
                "enclosed": false, "enclosed_patches": [[0], [1, 2]]}],
        });
        let enclosed = |faces: &[u64]| {
            let targets = OperationTargets {
                faces: faces.to_vec(),
                ..Default::default()
            };
            select(&level, &targets).unwrap()["flat_levels"][0]["enclosed"] == true
        };
        assert!(enclosed(&[0]));
        assert!(enclosed(&[0, 1, 2]));
        assert!(!enclosed(&[1]));
        assert!(!enclosed(&[0, 3]));
        assert!(!enclosed(&[3]));
    }

    #[test]
    fn axial_spot_waits_for_a_hole_pick_without_selecting_the_setup() {
        let part = crate::analyse_step(include_bytes!("../../../cam/fixtures/coupons/holes.step"))
            .unwrap();
        let setup = json!({"id":"top","rotation":[[1,0,0],[0,1,0],[0,0,1]],
            "origin_model":[0,0,10],"stock":{"min":[-20,-15,-10],"max":[20,15,0]}});
        let surface = SurfaceTargets::new(&part, &setup);
        let mut spot = Operation {
            targets: Some(OperationTargets::default()),
            ..Operation::new(OpKind::Spot)
        };
        assert_eq!(
            geometry(&spot, &[], &surface).unwrap()["centers"],
            json!([])
        );
        assert!(spec::targets::chain_kinds(OpKind::Spot).is_empty());
        let feature = part.analysis["features"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["family"] == "holes")
            .unwrap()["id"]
            .as_str()
            .unwrap();
        spot.targets
            .as_mut()
            .unwrap()
            .features
            .push(feature.to_owned());
        let result = geometry(&spot, &[], &surface).unwrap();
        assert_eq!(result["features"], json!([feature]));
        assert!(result["bottom_z"].as_f64().unwrap() < result["top_z"].as_f64().unwrap());
        assert_eq!(result["axialSites"][0]["bottomZ"], result["bottom_z"]);
        assert!(result.get("depth_z").is_none());
    }

    #[test]
    fn rotary_whole_scope_resolves_turned_faces_and_empty_never_widens() {
        let part = crate::analyse_step(include_bytes!(
            "../../../cam/fixtures/step-units/cube-mm.step"
        ))
        .unwrap();
        let setup = json!({});
        let surface = SurfaceTargets::new(&part, &setup);
        for kind in [OpKind::RotaryRough, OpKind::RotaryFinish] {
            let mut operation = Operation {
                targets: Some(OperationTargets {
                    whole: true,
                    ..OperationTargets::default()
                }),
                ..Operation::new(kind)
            };
            let template = json!({
                "kind": kind,
                "target_faces": [3],
                "target_key": "rotary-surface",
                "rotary_extent": "full_turn",
            });
            let templates = [template.clone()];
            assert_eq!(
                geometry(&operation, &templates, &surface).unwrap(),
                template
            );
            assert!(geometry(&operation, &[], &surface).is_err());
            operation.targets = Some(OperationTargets {
                empty: true,
                ..OperationTargets::default()
            });
            assert!(geometry(&operation, &templates, &surface).is_err());
        }
    }

    #[test]
    fn trace_refuses_an_unavailable_trim_without_removing_the_authored_face() {
        let mut part = crate::analyse_step(include_bytes!(
            "../../../cam/fixtures/step-units/cube-mm.step"
        ))
        .unwrap();
        let setup = json!({"origin_model":[0,0,0], "rotation":[[1,0,0],[0,1,0],[0,0,1]]});
        let face = part.analysis["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|face| {
                face["direction"][2]
                    .as_f64()
                    .is_some_and(|z| z.abs() < 0.001)
            })
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        let operation = Operation {
            targets: Some(OperationTargets {
                faces: vec![face],
                ..Default::default()
            }),
            ..Operation::new(OpKind::Trace)
        };
        let exact = geometry(&operation, &[], &SurfaceTargets::new(&part, &setup)).unwrap();
        assert_eq!(exact["target_faces"], json!([face]));
        assert_eq!(
            exact["resolved_chains"],
            json!(part.face_chains(face as usize).unwrap())
        );
        part.mesh["face_wires"][face as usize] = Value::Null;
        let reason = geometry(&operation, &[], &SurfaceTargets::new(&part, &setup)).unwrap_err();
        assert!(reason.contains("trimming loop"), "{reason}");
        assert_eq!(operation.targets.as_ref().unwrap().faces, [face]);
    }

    #[test]
    fn chamfer_resolves_face_edges_and_whole_part_selection() {
        let part = crate::analyse_step(include_bytes!(
            "../../../cam/fixtures/step-units/cube-mm.step"
        ))
        .unwrap();
        let setup = json!({});
        let surface = SurfaceTargets::new(&part, &setup);
        let template = json!({
            "kind": spec::targets::EDGE_CHAMFER,
            "target_filter": "edgeSelection",
            "faces": [1, 2, 3],
            "edge_ids": ["10", "11", "12"],
            "upper_edge_ids": ["20"],
            "chamfer_paths": [
                {"edge_id":"10", "faces":[1, 2], "upper_edges":["20"]},
                {"edge_id":"11", "faces":[1, 3]},
                {"edge_id":"12", "faces":[2, 3]}
            ]
        });
        let mut operation = Operation {
            targets: Some(OperationTargets {
                faces: vec![1],
                ..OperationTargets::default()
            }),
            ..Operation::new(OpKind::EdgeChamfer)
        };
        let selected = geometry(&operation, std::slice::from_ref(&template), &surface).unwrap();
        assert_eq!(selected["target_faces"], json!([1]));
        assert_eq!(selected["edge_ids"], json!(["10", "11"]));
        assert_eq!(
            selected["chamfer_paths"],
            json!([template["chamfer_paths"][0], template["chamfer_paths"][1]])
        );

        operation.targets = Some(OperationTargets {
            edges: vec!["20".into()],
            ..Default::default()
        });
        let selected = geometry(&operation, std::slice::from_ref(&template), &surface).unwrap();
        assert_eq!(selected["edge_ids"], json!(["10"]));
        assert_eq!(
            selected["chamfer_paths"],
            json!([template["chamfer_paths"][0]])
        );

        operation.targets = Some(OperationTargets::default());
        let mut seat = template.clone();
        seat["modeled"] = json!(true);
        for templates in [vec![template.clone()], vec![template.clone(), seat.clone()]] {
            let mut selected = geometry(&operation, &templates, &surface).unwrap();
            let reason = selected
                .as_object_mut()
                .unwrap()
                .remove("chain_resolution_error");
            assert!(
                reason.is_some(),
                "This synthetic template has no qualified trim."
            );
            assert_eq!(selected, template);
        }
        operation.targets.as_mut().unwrap().edges = vec!["20".into()];
        let selected = geometry(&operation, &[seat], &surface).unwrap();
        assert_eq!(selected["edge_ids"], json!(["10"]));
        operation.targets = Some(OperationTargets::default());
        assert_eq!(
            geometry(&operation, &[], &surface).unwrap(),
            json!({"regions":[]})
        );
    }
}

#[test]
fn thread_size_edits_respect_the_existing_pilot_and_authored_threads() {
    let mut op = Operation::new(OpKind::Thread);
    op.overrides.insert("pitch_mm".into(), json!(0.7));
    let mut hole =
        json!({"start_diameter":4.2,"major":5.0,"pitch":0.8,"top_z":-1.,"pilot_bottom_z":-9.});
    assert!(
        thread_dimensions(&op, &mut hole)
            .unwrap_err()
            .contains("specified thread")
    );
    hole["optional_thread"] = json!(true);
    assert!(
        thread_dimensions(&op, &mut hole)
            .unwrap_err()
            .contains("pilot")
    );
    op.overrides.insert("thread_major_mm".into(), json!(4.9));
    thread_dimensions(&op, &mut hole).unwrap();
    assert_eq!(hole["pitch"], 0.7);
    assert_eq!(hole["major"], 4.9);
    assert_eq!(hole["designation"], "M4.9×0.7");
    assert!(hole["bottom_z"].as_f64().unwrap() > -9.);
}
