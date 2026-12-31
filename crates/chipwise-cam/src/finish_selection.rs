//! Workbench finishing selection, expressed using stable STEP picks.

use crate::{
    Operation, Part,
    feature_groups::{self, GroupOverride, SurfaceRole},
    spec::{self, FinishClass},
};
use chipwise_camcore::select::{Avoid, AvoidGeometry, Target, ToolContainment};
use chipwise_geom::FaceId;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[cfg(test)]
#[path = "../tests/support/finish_class_capture.rs"]
mod finish_class_capture;

pub fn supports_kind(kind: &str) -> bool {
    kind.parse()
        .is_ok_and(|kind| FinishClass::for_native_kind(kind) == FinishClass::Surface)
}

fn regions(geometry: &Value) -> &[Value] {
    geometry["regions"]
        .as_array()
        .map_or_else(|| std::slice::from_ref(geometry), Vec::as_slice)
}

pub(crate) fn flat_target_faces(geometry: &Value) -> Result<BTreeSet<FaceId>, String> {
    let mut faces = BTreeSet::new();
    for region in regions(geometry) {
        if let Some(ids) = region.get("target_faces").or_else(|| region.get("faces")) {
            faces.extend(
                Vec::<FaceId>::deserialize(ids)
                    .map_err(|error| format!("Invalid floor face selection. {error}"))?,
            );
        }
    }
    Ok(faces)
}

/// Internal resolved contact use. Other faces on the geometry record can
/// describe a template or the setup model without narrowing contact.
pub(crate) const MACHINING_FACES: &str = "machining_faces";

pub(crate) fn bind_scoped_surface_contact(kind: spec::OpKind, geometry: &mut Value) {
    // Generated Rest and Steep and Shallow strategies have their own scoped
    // defaults. Ordinary whole-model suggestions only carry display faces.
    if geometry.get(MACHINING_FACES).is_none()
        && geometry["target_faces"].is_array()
        && (crate::operation_targets::rest_kind(kind.as_str())
            || kind == spec::OpKind::SteepShallowFinish)
    {
        geometry[MACHINING_FACES] = geometry["target_faces"].clone();
    }
}

pub(crate) fn contact_target(geometry: &Value) -> Result<Target, String> {
    geometry
        .get(MACHINING_FACES)
        .map_or(Ok(Target::WholePart), |faces| {
            Vec::<FaceId>::deserialize(faces)
                .map(Target::Faces)
                .map_err(|err| format!("Finishing target faces: {err}"))
        })
}

pub(crate) struct SurfaceContact {
    pub target: Target,
    pub refinish: BTreeSet<FaceId>,
    pub avoid: Vec<Avoid>,
    pub expanded: bool,
    /// Disjoint winners. A row only encloses an opening with its own
    /// faces. Unassigned explicit picks form the primary surface group.
    pub opening_groups: Vec<(Option<bool>, Vec<FaceId>)>,
}

pub(crate) fn surface_contact(
    kind: spec::OpKind,
    target: Target,
    available: &BTreeSet<FaceId>,
    overrides: &[GroupOverride],
    base: f64,
) -> Result<SurfaceContact, String> {
    let resolved = feature_groups::resolve_surface(kind, available, overrides, base)?;
    let mut refinish: BTreeSet<_> = match &target {
        Target::Faces(faces) => faces.iter().copied().collect(),
        Target::WholePart => BTreeSet::new(),
    };
    let mut avoid = Vec::new();
    let mut excluded = BTreeSet::new();
    let mut primary = refinish.clone();
    let mut opening_groups = Vec::new();
    let mut expanded = false;
    for row in resolved {
        for face in &row.faces {
            primary.remove(face);
        }
        match row.role {
            SurfaceRole::Machine => {
                for &face in &row.faces {
                    let added = refinish.insert(face);
                    expanded |= added && matches!(target, Target::Faces(_));
                }
                opening_groups.push((row.machine_over_openings, row.faces));
            }
            SurfaceRole::Avoid => {
                excluded.extend(row.faces.iter().copied());
                avoid.push(Avoid {
                    name: format!("Surface assignment {}", row.row + 1),
                    geometry: AvoidGeometry::Faces(row.faces),
                    clearance: row.clearance_mm,
                });
            }
        }
    }
    refinish.retain(|face| !excluded.contains(face));
    let target = match target {
        Target::WholePart if excluded.is_empty() => Target::WholePart,
        Target::WholePart => Target::Faces(available.difference(&excluded).copied().collect()),
        Target::Faces(_) => Target::Faces(refinish.iter().copied().collect()),
    };
    if matches!(&target, Target::Faces(faces) if faces.is_empty()) {
        return Err("No machining faces remain in the surface selection.".into());
    }
    if !primary.is_empty() {
        opening_groups.push((None, primary.into_iter().collect()));
    }
    Ok(SurfaceContact {
        opening_groups,
        target,
        refinish,
        avoid,
        expanded,
    })
}

/// Keep the axial leave distinct from an avoid zone's all-direction clearance.
#[derive(Deserialize, Serialize)]
pub(crate) struct FlatProtection {
    pub faces: Vec<FaceId>,
    pub allowance_mm: f64,
}

/// Pass floor ownership to surface strategies as a resolved planning input.
/// It is setup-local and recomputed whenever the enabled targets change.
pub(crate) fn assign_flat_faces(
    entries: &mut [(Operation, Value)],
    templates: &[Value],
    tolerance: f64,
) {
    fn levels(region: &Value) -> &[Value] {
        region["flat_levels"]
            .as_array()
            .map_or(&[][..], Vec::as_slice)
    }
    let floors: Vec<_> = entries
        .iter()
        .filter(|(operation, geometry)| {
            operation.enabled
                && spec::native_targets(operation.kind).owns_flat_faces
                && geometry.get("refusal").is_none()
        })
        .flat_map(|(operation, geometry)| {
            let resolve = || {
                let targets = flat_target_faces(geometry).ok()?;
                let mut selected: Vec<_> = regions(geometry).iter().flat_map(levels).collect();
                // A legacy floor can select the nearest level by setup Z instead
                // of storing face picks.
                if targets.is_empty()
                    && selected.is_empty()
                    && operation.orientation.is_none()
                    && let Some(z) = geometry["floor_z"].as_f64()
                {
                    let relative_z = |level: &Value| {
                        level["z"].as_f64().map_or(f64::INFINITY, |v| (v - z).abs())
                    };
                    let levels = || templates.iter().flat_map(levels);
                    let min = levels().map(relative_z).fold(f64::INFINITY, f64::min);
                    if min <= tolerance {
                        selected.extend(levels().filter(|level| relative_z(level) == min));
                    }
                }
                // The early handoff precedes chart resolution. Absolute
                // tip limits already carry chart coordinates, whether a
                // saved band or its equivalent Origin pins supplied them.
                use spec::heights::{HeightSupport, Reference, Slot};
                let pins = HeightSupport::for_spec(operation.kind.spec())
                    .pins(operation.kind, &operation.overrides)
                    .ok()?;
                let absolute = |slot| {
                    pins.as_ref()?
                        .get(slot)
                        .filter(|pin| pin.from == Some(Reference::Origin))
                        .map(|pin| pin.offset)
                };
                let range = HeightSpec {
                    bottom: absolute(Slot::Bottom),
                    top: absolute(Slot::Top),
                };
                let height = if range.bottom.is_some() || range.top.is_some() {
                    Some(range.range().ok()?)
                } else {
                    None
                };
                let allowance = operation
                    .overrides
                    .get("bottom_allowance_mm")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0);
                if allowance < 0.0 {
                    return None;
                }
                if !operation.group_overrides.is_empty() {
                    let overrides = crate::feature_groups::resolve(
                        operation.kind,
                        geometry,
                        &operation.group_overrides,
                    )
                    .ok()?;
                    let mut by_face = BTreeMap::new();
                    for (faces, values) in overrides {
                        let leave = values.floor_total(allowance).ok()?.unwrap_or(allowance);
                        by_face.extend(faces.into_iter().map(|face| (face, leave)));
                    }
                    let mut by_allowance = BTreeMap::<_, BTreeSet<_>>::new();
                    for level in selected {
                        let z = level["z"].as_f64()?;
                        for face in Vec::<FaceId>::deserialize(&level["faces"]).ok()? {
                            if !targets.is_empty() && !targets.contains(&face) {
                                continue;
                            }
                            let leave = by_face.get(&face).copied().unwrap_or(allowance);
                            if height.is_none_or(|(lo, hi)| (lo..=hi).contains(&(z + leave))) {
                                by_allowance
                                    .entry(leave.to_bits())
                                    .or_default()
                                    .insert(face);
                            }
                        }
                    }
                    return Some(
                        by_allowance
                            .into_iter()
                            .map(|(leave, faces)| {
                                (operation.orientation, f64::from_bits(leave), faces)
                            })
                            .collect::<Vec<_>>(),
                    );
                }
                if !targets.is_empty() && height.is_none() {
                    return Some(vec![(operation.orientation, allowance, targets)]);
                }
                if selected.is_empty() && !targets.is_empty() {
                    selected.extend(templates.iter().flat_map(levels));
                    if selected.is_empty() {
                        return Some(vec![(operation.orientation, allowance, targets)]);
                    }
                }
                let faces: BTreeSet<_> = selected
                    .iter()
                    .filter(|level| {
                        height.is_none_or(|(lo, hi)| {
                            level["z"]
                                .as_f64()
                                .is_some_and(|z| (lo..=hi).contains(&(z + allowance)))
                        })
                    })
                    .flat_map(|level| level["faces"].as_array().into_iter().flatten())
                    .filter_map(|value| value.as_u64()?.try_into().ok().map(FaceId))
                    .filter(|face| targets.is_empty() || targets.contains(face))
                    .collect();
                (!faces.is_empty()).then_some(vec![(operation.orientation, allowance, faces)])
            };
            resolve().into_iter().flatten()
        })
        .collect();
    for (operation, geometry) in entries {
        if !supports_kind(operation.kind.as_str()) {
            continue;
        }
        let mut by_allowance = BTreeMap::<_, BTreeSet<_>>::new();
        for (_, allowance, faces) in floors
            .iter()
            .filter(|(orientation, _, _)| *orientation == operation.orientation)
        {
            by_allowance
                .entry(allowance.to_bits())
                .or_default()
                .extend(faces.iter().copied());
        }
        let zones: Vec<_> = by_allowance
            .into_iter()
            .map(|(allowance, faces)| FlatProtection {
                faces: faces.into_iter().collect(),
                allowance_mm: f64::from_bits(allowance),
            })
            .collect();
        if !zones.is_empty() {
            geometry["flat_finish_protection"] = json!(zones);
        }
    }
}

const SETTINGS: &[&str] = &[
    "boundary",
    "containment",
    "avoid",
    "height",
    "slope_from_deg",
    "slope_to_deg",
];

// Swarf, floor and rest patterns take centre rectangles and selection limits.
fn supports_setting(kind: &str, key: &str) -> bool {
    let Ok(kind) = kind.parse() else {
        return false;
    };
    match FinishClass::for_native_kind(kind) {
        FinishClass::Surface => true,
        FinishClass::Rest | FinishClass::LimitedSelection => {
            key != "boundary" || kind == crate::engine::spec::targets::FLAT_FINISH
        }
        FinishClass::None => {
            kind == crate::engine::spec::targets::ROUGHING
                && matches!(key, "containment" | "boundary" | "avoid")
        }
    }
}

/// Check the saved restrictions before generating any cutting motion. Return
/// every offending setting so one reset can recover even a multiply-invalid file.
pub fn issues<'a>(
    kind: &str,
    part: Option<&Part>,
    get: impl Fn(&str) -> Option<&'a Value>,
) -> Vec<(&'static str, String)> {
    let value = |key: &str| {
        get(key)
            .filter(|v| !v.is_null())
            .or_else(|| get(slope_alias(key)).filter(|v| !v.is_null()))
    };
    let both_boundaries = value("boundary").is_some() && value("containment").is_some();
    let reversed_slope = value("slope_from_deg")
        .and_then(Value::as_f64)
        .zip(value("slope_to_deg").and_then(Value::as_f64))
        .is_some_and(|(min, max)| min > max);
    SETTINGS
        .iter()
        .filter_map(|&key| {
            let value = value(key)?;
            let alias = slope_alias(key);
            let message =
                if alias != key && get(alias).is_some_and(|a| get(key).is_some_and(|b| a != b)) {
                    format!("Conflicting saved values for {alias}.")
                } else if kind == "outside_profile" && key == "containment" {
                    "Contour containment is unsupported. Contour follows the selected walls.".into()
                } else if !supports_setting(kind, key) {
                    format!("{kind} does not support {key}.")
                } else if both_boundaries && matches!(key, "boundary" | "containment") {
                    "An operation can have only one boundary.".into()
                } else if reversed_slope && matches!(key, "slope_from_deg" | "slope_to_deg") {
                    "The minimum finishing slope exceeds the maximum.".into()
                } else {
                    validate_setting(kind, key, value, part).err()?
                };
            Some((key, message))
        })
        .collect()
}

pub fn native_key(key: &str) -> &str {
    match key {
        "slopeMin" => "slope_from_deg",
        "slopeMax" => "slope_to_deg",
        key => key,
    }
}

pub fn normalize_slopes(overrides: &mut serde_json::Map<String, Value>) {
    for native in ["slope_from_deg", "slope_to_deg"] {
        let alias = slope_alias(native);
        if !overrides.contains_key(native)
            && let Some(value) = overrides.remove(alias)
        {
            overrides.insert(native.into(), value);
        }
    }
}

pub fn slope_alias(key: &str) -> &str {
    match key {
        "slope_from_deg" => "slopeMin",
        "slope_to_deg" => "slopeMax",
        key => key,
    }
}

fn validate_setting(
    kind: &str,
    key: &str,
    value: &Value,
    part: Option<&Part>,
) -> Result<(), String> {
    let invalid = |err| format!("Invalid {key}: {err}");
    match key {
        "boundary" if !value.is_object() => Err(format!("Supply one {key} object.")),
        "boundary" => {
            let boundary = BoundarySpec::deserialize(value).map_err(invalid)?;
            boundary.validate()?;
            match &boundary.source {
                BoundarySource::EdgeLoop { edges } => {
                    if let Some(part) = part {
                        part.edge_loop(edges)?;
                    }
                }
                BoundarySource::ParallelLimits { picks } => {
                    if !kind
                        .parse()
                        .is_ok_and(|kind| spec::targets::geometry_declaration(kind).parallel_limits)
                    {
                        return Err("This toolpath does not support parallel limits.".into());
                    }
                    if let Some(part) = part {
                        for pick in picks {
                            part.roughing_limit(pick)?;
                        }
                    }
                }
                _ => {}
            }
            Ok(())
        }
        "height" => height_range(kind, value).map(|_| ()),
        "avoid"
            if !value
                .as_array()
                .is_some_and(|zones| zones.iter().all(Value::is_object)) =>
        {
            Err("Supply avoid zones as a list of objects.".into())
        }
        "avoid" => Vec::<AvoidSpec>::deserialize(value)
            .map_err(invalid)?
            .into_iter()
            .try_for_each(|zone| zone.checked(part).map(|_| ())),
        "containment" => ContainmentSpec::parse(value)?.validate(part),
        _ if value
            .as_f64()
            .is_some_and(|angle| (0.0..=90.0).contains(&angle)) =>
        {
            Ok(())
        }
        _ => Err("Finishing slope must be between 0 and 90 degrees.".into()),
    }
}

/// A manual rectangle uses the operation's chart. A picked rectangle
/// retains model edges so the envelope follows the current tool direction.
#[derive(Debug, Deserialize)]
#[serde(untagged, deny_unknown_fields, rename_all_fields = "camelCase")]
pub(crate) enum ContainmentSpec {
    Rectangle {
        min_x: f64,
        max_x: f64,
        min_y: f64,
        max_y: f64,
    },
    PickedEdges {
        edges: Vec<String>,
    },
}

impl ContainmentSpec {
    pub(crate) fn parse(value: &Value) -> Result<Self, String> {
        Self::deserialize(value).map_err(|_| {
            if value.get("edges").is_some() {
                "A picked box needs model edges without manual bounds.".to_owned()
            } else {
                "Containment needs finite X and Y bounds in operation coordinates.".to_owned()
            }
        })
    }

    pub(crate) fn validate(&self, part: Option<&Part>) -> Result<(), String> {
        match self {
            Self::Rectangle {
                min_x,
                max_x,
                min_y,
                max_y,
            } => {
                if [min_x, max_x, min_y, max_y].iter().all(|n| n.is_finite())
                    && min_x < max_x
                    && min_y < max_y
                {
                    Ok(())
                } else {
                    Err("Containment needs ordered X and Y bounds in operation coordinates.".into())
                }
            }
            Self::PickedEdges { edges } => {
                if edges.is_empty()
                    || edges.iter().any(|edge| pick_id(edge, "edge-").is_none())
                    || edges.iter().collect::<BTreeSet<_>>().len() != edges.len()
                {
                    return Err("Pick distinct model edges for containment.".into());
                }
                if let Some(part) = part {
                    for edge in edges {
                        part.native_edge_curve(edge)?;
                    }
                }
                Ok(())
            }
        }
    }
}

/// Check raw authored containment before a part or operation frame is available.
pub fn validate_containment(value: &Value) -> Result<(), String> {
    ContainmentSpec::parse(value)?.validate(None)
}

#[derive(Clone, Debug, PartialEq, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct BoundarySpec {
    pub source: BoundarySource,
    pub mode: ToolContainment,
    #[serde(default)]
    pub offset: f64,
}

#[derive(Clone, Debug, PartialEq, Deserialize, serde::Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum BoundarySource {
    Rectangle {
        min_x: f64,
        max_x: f64,
        min_y: f64,
        max_y: f64,
    },
    EdgeLoop {
        edges: Vec<String>,
    },
    /// Two model references, projected in the consuming operation's chart.
    ParallelLimits {
        picks: [String; 2],
    },
    Silhouette {},
}

impl BoundarySpec {
    pub fn validate(&self) -> Result<(), String> {
        if !self.offset.is_finite() {
            return Err("Boundary offset must be finite.".into());
        }
        match &self.source {
            BoundarySource::Rectangle {
                min_x,
                max_x,
                min_y,
                max_y,
            } if !(min_x < max_x && min_y < max_y) => {
                Err("Boundary rectangle needs ordered X and Y bounds.".into())
            }
            BoundarySource::EdgeLoop { edges } => {
                if edges.is_empty()
                    || edges.iter().any(|edge| pick_id(edge, "edge-").is_none())
                    || edges.iter().collect::<BTreeSet<_>>().len() != edges.len()
                {
                    return Err("Pick distinct edge IDs forming one closed boundary loop.".into());
                }
                Ok(())
            }
            BoundarySource::ParallelLimits { picks }
                if picks[0] == picks[1]
                    || picks.iter().any(|id| {
                        pick_id(id, "face-").is_none() && pick_id(id, "edge-").is_none()
                    }) =>
            {
                Err("Pick two distinct model faces or edges for the limits.".into())
            }
            BoundarySource::ParallelLimits { .. }
                if matches!(self.mode, ToolContainment::Outside | ToolContainment::On) =>
            {
                Err("Choose inside, center or overhang for parallel limits.".into())
            }
            _ => Ok(()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct HeightSpec {
    pub bottom: Option<f64>,
    pub top: Option<f64>,
}

impl HeightSpec {
    /// Decode the same selection limits for planning and editing. Only native
    /// Flat operations accept the two-coordinate form.
    pub fn parse(kind: &str, value: &Value) -> Result<Self, String> {
        let invalid = |err| format!("Invalid height: {err}");
        let band = if kind == "flat_finish" && value.is_array() {
            let (bottom, top) = <(f64, f64)>::deserialize(value).map_err(invalid)?;
            Self {
                bottom: Some(bottom),
                top: Some(top),
            }
        } else if value.is_object() {
            Self::deserialize(value).map_err(invalid)?
        } else {
            return Err("Supply one height object.".into());
        };
        band.range()?;
        Ok(band)
    }

    pub fn range(&self) -> Result<(f64, f64), String> {
        if self.bottom.is_none() && self.top.is_none() {
            return Err("Height needs a bottom or a top.".into());
        }
        let range = (
            self.bottom.unwrap_or(-f64::MAX),
            self.top.unwrap_or(f64::MAX),
        );
        if range.0 > range.1 {
            return Err("Height bottom must be at or below the top.".into());
        }
        Ok(range)
    }
}

pub(crate) fn height_range(kind: &str, value: &Value) -> Result<(f64, f64), String> {
    HeightSpec::parse(kind, value)?.range()
}

#[derive(Clone, Debug, PartialEq, Deserialize, serde::Serialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum AvoidSpec {
    Faces {
        name: String,
        faces: Vec<String>,
        #[serde(default)]
        clearance: f64,
    },
    Geometry(Avoid),
}

fn pick_id(id: &str, prefix: &str) -> Option<u32> {
    let digits = id.strip_prefix(prefix)?;
    let index: u32 = digits.parse().ok()?;
    (index.to_string() == digits).then_some(index)
}

impl AvoidSpec {
    pub fn resolve(self, part: &Part) -> Result<Avoid, String> {
        self.checked(Some(part))
    }

    fn checked(self, part: Option<&Part>) -> Result<Avoid, String> {
        let zone = match self {
            Self::Faces {
                name,
                faces,
                clearance,
            } => {
                let faces = faces
                    .iter()
                    .map(|face| {
                        pick_id(face, "face-").map(FaceId).ok_or_else(|| {
                            format!("Avoid zone {name:?} has invalid face ID {face:?}.")
                        })
                    })
                    .collect::<Result<_, _>>()?;
                Avoid {
                    name,
                    clearance,
                    geometry: AvoidGeometry::Faces(faces),
                }
            }
            Self::Geometry(zone) => zone,
        };
        if zone.name.trim().is_empty() || !zone.clearance.is_finite() || zone.clearance < 0. {
            return Err("Each avoid zone needs a name and a nonnegative clearance.".into());
        }
        match &zone.geometry {
            AvoidGeometry::RetainedFlat { .. } => {
                return Err("Retained floor stock comes from the floor finish allowance.".into());
            }
            AvoidGeometry::Faces(faces)
            | AvoidGeometry::ProtectedFaces(faces)
            | AvoidGeometry::ProtectedFlat { faces, .. } => {
                if faces.is_empty()
                    || part.is_some_and(|part| {
                        faces.iter().any(|id| {
                            !part.analysis["faces"].as_array().is_some_and(|rows| {
                                rows.iter()
                                    .any(|face| face["id"].as_u64() == Some(u64::from(id.0)))
                            })
                        })
                    })
                {
                    return Err(format!(
                        "Select existing part faces for avoid zone {:?}.",
                        zone.name
                    ));
                }
            }
            AvoidGeometry::Boundary { contour, .. } if !contour.is_closed() => {
                return Err(format!(
                    "Avoid zone {:?} needs a closed contour.",
                    zone.name
                ));
            }
            AvoidGeometry::Volume(mesh) if !mesh.is_closed() => {
                return Err(format!("Avoid zone {:?} needs a closed volume.", zone.name));
            }
            _ => {}
        }
        Ok(zone)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn surface_assignments_keep_contact_eligibility_separate_from_protection() {
        use spec::OpKind::ParallelFinish;

        let available: BTreeSet<_> = [FaceId(1), FaceId(2), FaceId(3)].into();
        let assignments = serde_json::from_value::<Vec<GroupOverride>>(json!([
            {"selector":{"faces":[1,2]},"role":"avoid","params":{"additionalClearance":-0.125}},
            {"selector":{"faces":[2]},"role":"machine","params":{}},
        ]))
        .unwrap();
        let base = Target::Faces(vec![FaceId(1)]);
        let selected =
            surface_contact(ParallelFinish, base.clone(), &available, &assignments, 0.25).unwrap();
        assert_eq!(selected.target, Target::Faces(vec![FaceId(2)]));
        assert_eq!(selected.refinish, [FaceId(2)].into());
        assert!(selected.expanded);
        assert_eq!(
            selected.avoid[0].geometry,
            AvoidGeometry::Faces(vec![FaceId(1)])
        );
        assert_eq!(selected.avoid[0].clearance, 0.125);

        let whole = surface_contact(
            ParallelFinish,
            Target::WholePart,
            &available,
            &assignments,
            0.5,
        )
        .unwrap();
        assert_eq!(whole.target, Target::Faces(vec![FaceId(2), FaceId(3)]));
        assert_eq!(
            whole.refinish,
            [FaceId(2)].into(),
            "unassigned face 3 keeps inherited protections"
        );
        assert_eq!(whole.avoid[0].clearance, 0.375);

        let reverse: Vec<_> = assignments.iter().rev().cloned().collect();
        assert!(surface_contact(ParallelFinish, base, &available, &reverse, 0.25).is_err());
        assert!(
            surface_contact(
                ParallelFinish,
                Target::WholePart,
                &available,
                &assignments,
                0.0
            )
            .is_err()
        );
        assert!(
            surface_contact(
                ParallelFinish,
                Target::WholePart,
                &[FaceId(1)].into(),
                &assignments,
                0.25
            )
            .is_err()
        );
    }

    #[test]
    fn surface_assignment_target_distinguishes_direct_scope_from_display_faces() {
        use spec::OpKind::{ParallelFinish, SteepShallowFinish};
        let mut suggested = json!({"target_faces":[5], "selected_floor_z":-1.0});
        bind_scoped_surface_contact(ParallelFinish, &mut suggested);
        assert_eq!(contact_target(&suggested).unwrap(), Target::WholePart);
        bind_scoped_surface_contact(SteepShallowFinish, &mut suggested);
        assert_eq!(
            contact_target(&suggested).unwrap(),
            Target::Faces(vec![FaceId(5)])
        );
        let explicit_empty = json!({"target_faces":[5],"machining_faces":[]});
        let target = contact_target(&explicit_empty).unwrap();
        assert!(surface_contact(ParallelFinish, target, &BTreeSet::new(), &[], 0.0).is_err());
    }
    #[test]
    fn only_enabled_flat_faces_in_the_operation_frame_are_assigned() {
        let owner = spec::specs()
            .iter()
            .find(|strategy| strategy.targets.owns_flat_faces)
            .unwrap();
        let floor = |id, orientation, enabled| {
            (
                Operation {
                    orientation,
                    enabled,
                    ..Operation::new(owner.native_kind)
                },
                json!({"flat_levels":[{"z": -1.0, "faces":[id]}]}),
            )
        };
        let finish = |kind: &str| {
            (
                Operation::new(kind.parse().unwrap()),
                json!({"target_faces":[1, 2, 3, 4]}),
            )
        };
        // Every surface finishing kind receives the floor protection.
        let finishing: Vec<_> = crate::spec::specs()
            .iter()
            .map(|strategy| strategy.native_kind.as_str())
            .filter(|kind| supports_kind(kind))
            .collect();
        assert_eq!(finishing.len(), 4);
        let mut entries: Vec<_> = [
            floor(1, None, true),
            floor(2, None, false),
            floor(
                3,
                Some(crate::Orientation::ToolAxis {
                    axis: [1.0, 0.0, 0.0],
                    from: None,
                }),
                true,
            ),
            (floor(4, None, true).0, json!({"target_faces":[4]})),
            (floor(5, None, true).0, json!({"faces":[5]})),
        ]
        .into_iter()
        .chain(finishing.into_iter().map(finish))
        .collect();
        entries[4]
            .0
            .overrides
            .insert("bottom_allowance_mm".into(), json!(0.3));
        assign_flat_faces(&mut entries, &[], 0.025);
        for (_, geometry) in &entries[5..] {
            assert_eq!(
                geometry["flat_finish_protection"],
                json!([
                    {"faces":[1, 4], "allowance_mm":0.0},
                    {"faces":[5], "allowance_mm":0.3}
                ])
            );
            assert_eq!(geometry["target_faces"], json!([1, 2, 3, 4]));
        }
    }

    #[test]
    fn flat_protection_follows_the_same_absolute_band_after_a_heights_edit() {
        for (key, value) in [
            ("height", json!([-2., -2.])),
            (
                "heights",
                json!({
                    "top":{"from":"origin","offset":-2.},
                    "bottom":{"from":"origin","offset":-2.},
                    "clearance":{"from":"stockTop","offset":12.}
                }),
            ),
        ] {
            let mut floor = Operation::new(spec::OpKind::FlatFinish);
            floor.overrides.insert(key.into(), value);
            let geometry = json!({"flat_levels":[
                {"z":-2., "faces":[3]}, {"z":-1., "faces":[4]}, {"z":-3., "faces":[5]}
            ]});
            let mut entries = [
                (floor, geometry),
                (Operation::new(spec::OpKind::ParallelFinish), json!({})),
            ];
            assign_flat_faces(&mut entries, &[], 0.025);
            assert_eq!(
                entries[1].1["flat_finish_protection"][0]["faces"],
                json!([3])
            );
        }
    }

    #[test]
    fn flat_group_allowance_is_preserved_by_later_surface_finishing() {
        let mut floor = Operation::new(spec::targets::FLAT_FINISH);
        floor
            .overrides
            .insert("bottom_allowance_mm".into(), json!(0.1));
        floor.group_overrides = serde_json::from_value(json!([
            {"selector":{"faces":[9]}, "params":{"additionalAxialStock":0.2}}
        ]))
        .unwrap();
        let mut geometry = json!({"flat_levels":[{"z":-1., "faces":[3,9]}]});
        crate::feature_groups::bind_floor_patches(&mut geometry, &[]).unwrap();
        let mut entries = [
            (floor, geometry),
            (Operation::new(spec::targets::PARALLEL_FINISH), json!({})),
        ];
        assign_flat_faces(&mut entries, &[], 0.025);
        assert_eq!(
            entries[1].1["flat_finish_protection"][0],
            json!({"faces":[3], "allowance_mm":0.1})
        );
        assert_eq!(
            entries[1].1["flat_finish_protection"][1]["faces"],
            json!([9])
        );
        assert!(
            (entries[1].1["flat_finish_protection"][1]["allowance_mm"]
                .as_f64()
                .unwrap()
                - 0.3)
                .abs()
                < 1e-12
        );
    }

    #[test]
    fn floor_accepts_native_selection_limits() {
        let selection = json!({
            "containment": {"minX": 0, "maxX": 10, "minY": 0, "maxY": 10},
            "height": [-5, 0],
            "avoid": [{"name": "Island", "geometry": {"faces": [0]}}],
            "slope_from_deg": 0,
            "slope_to_deg": 5,
        });
        assert!(issues("flat_finish", None, |key| selection.get(key)).is_empty());
        assert_eq!(
            height_range("flat_finish", &selection["height"]),
            Ok((-5., 0.))
        );
        assert!(height_range("parallel_finish", &selection["height"]).is_err());
    }

    /// Each saved restriction that cannot be honored is named with its own
    /// reason, under the native key and under the workbench's slope names.
    #[test]
    fn invalid_saved_selections_name_every_offending_setting() {
        const FINISH: &str = spec::targets::PARALLEL_FINISH.as_str();
        const ONE_BOUNDARY: &str = "An operation can have only one boundary.";
        const SLOPE: &str = "Finishing slope must be between 0 and 90 degrees.";
        let part = Part {
            model: None,
            sha256: "test-part".into(),
            bbox: crate::Bounds {
                min: [0.; 3],
                max: [10.; 3],
            },
            analysis: json!({"faces":[{"id":0},{"id":1}]}),
            mesh: json!({}),
        };
        let silhouette = json!({"source":{"kind":"silhouette"},"mode":"inside"});
        let rectangle = json!({"minX":1,"maxX":6,"minY":2,"maxY":8});
        let cases = [
            (
                FINISH,
                json!({"boundary":[]}),
                vec![("boundary", "Supply one boundary object.")],
            ),
            (
                spec::targets::FACING.as_str(),
                json!({"boundary":silhouette}),
                vec![("boundary", "facing does not support boundary.")],
            ),
            (
                FINISH,
                json!({"boundary":silhouette,"containment":rectangle}),
                vec![("boundary", ONE_BOUNDARY), ("containment", ONE_BOUNDARY)],
            ),
            (
                FINISH,
                json!({"height":{"bottom":10,"top":1}}),
                vec![("height", "Height bottom must be at or below the top.")],
            ),
            (
                FINISH,
                json!({"avoid":{"name":"Side"}}),
                vec![("avoid", "Supply avoid zones as a list of objects.")],
            ),
            (
                FINISH,
                json!({"slopeMax":"steep"}),
                vec![("slope_to_deg", SLOPE)],
            ),
            (
                FINISH,
                json!({"slope_to_deg":"steep"}),
                vec![("slope_to_deg", SLOPE)],
            ),
            (
                FINISH,
                json!({"slope_from_deg":60,"slope_to_deg":30}),
                vec![
                    (
                        "slope_from_deg",
                        "The minimum finishing slope exceeds the maximum.",
                    ),
                    (
                        "slope_to_deg",
                        "The minimum finishing slope exceeds the maximum.",
                    ),
                ],
            ),
            (
                FINISH,
                json!({"slopeMax":30,"slope_to_deg":40}),
                vec![("slope_to_deg", "Conflicting saved values for slopeMax.")],
            ),
            // These deserialize but cannot resolve against this part.
            (
                FINISH,
                json!({"avoid":[{"name":"Lost face","faces":["face-9999"]}],"slopeMin":-1}),
                vec![
                    (
                        "avoid",
                        "Select existing part faces for avoid zone \"Lost face\".",
                    ),
                    ("slope_from_deg", SLOPE),
                ],
            ),
        ];
        for (kind, selection, expected) in cases {
            let expected: Vec<_> = expected
                .into_iter()
                .map(|(key, reason)| (key, reason.to_owned()))
                .collect();
            assert_eq!(
                issues(kind, Some(&part), |key| selection.get(key)),
                expected,
                "{kind} {selection}"
            );
        }
        // The same restrictions within their limits, on faces the part has.
        let valid = json!({
            "boundary": silhouette,
            "height": {"bottom":1,"top":10},
            "avoid": [{"name":"Side","faces":["face-1"]}],
            "slopeMin": 0,
            "slopeMax": 90,
        });
        assert_eq!(issues(FINISH, Some(&part), |key| valid.get(key)), []);
        // Without a part the face pick cannot be checked, so it is not refused.
        let lost = json!({"avoid":[{"name":"Lost face","faces":["face-9999"]}]});
        assert_eq!(issues(FINISH, None, |key| lost.get(key)), []);
    }
}
