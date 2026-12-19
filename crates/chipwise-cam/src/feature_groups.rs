//! Ordered machining assignments to faces and local floor and wall settings.

use std::collections::{BTreeMap, BTreeSet};

use chipwise_geom::FaceId;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{Part, spec::OpKind};

pub const ADDITIONAL_AXIAL_STOCK: &str = "additionalAxialStock";
pub const ADDITIONAL_CLEARANCE: &str = "additionalClearance";
pub const CUT_OVER_HOLES: &str = "cutOverHoles";
pub const MACHINE_OVER_OPENINGS: &str = crate::spec::settings::MACHINE_OVER_OPENINGS.client;
pub const WALL_FLOOR_CLEARANCE: &str = "leaveFloors";
const FLAT_KEYS: &[&str] = &[ADDITIONAL_AXIAL_STOCK, CUT_OVER_HOLES];
const WALL_KEYS: &[&str] = &[WALL_FLOOR_CLEARANCE];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SurfaceRole {
    #[default]
    Machine,
    Avoid,
}

impl SurfaceRole {
    fn is_machine(value: &Self) -> bool {
        *value == Self::Machine
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroupSelector {
    pub faces: Vec<FaceId>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroupOverride {
    pub selector: GroupSelector,
    #[serde(default, skip_serializing_if = "SurfaceRole::is_machine")]
    pub role: SurfaceRole,
    pub params: Map<String, Value>,
}

#[derive(Clone, Debug, Serialize)]
pub struct FeatureGroup {
    pub selector: GroupSelector,
    pub label: String,
    pub keys: Vec<&'static str>,
}

pub fn default_value(kind: OpKind, key: &str) -> Option<f64> {
    match (kind, key) {
        (OpKind::FlatFinish, ADDITIONAL_AXIAL_STOCK | CUT_OVER_HOLES) => Some(0.0),
        (OpKind::OutsideProfile, WALL_FLOOR_CLEARANCE) => {
            Some(crate::engine::wall_floor_clearance_mm())
        }
        _ => None,
    }
}

pub(crate) fn regions(geometry: &Value) -> &[Value] {
    geometry["regions"]
        .as_array()
        .map_or_else(|| std::slice::from_ref(geometry), Vec::as_slice)
}

fn face_set(value: &Value) -> Result<BTreeSet<FaceId>, String> {
    BTreeSet::deserialize(value).map_err(|e| format!("Invalid finish group faces. {e}"))
}

/// Cache group membership on resolved operation geometry. Input STEP edge
/// incidence defines connected floor patches without a geometric tolerance,
/// and the partition uses only the faces selected on each recognized plane.
pub(crate) fn bind_floor_patches(
    geometry: &mut Value,
    incidence: &[Vec<usize>],
) -> Result<(), String> {
    let mut faces_by_edge = BTreeMap::<FaceId, Vec<usize>>::new();
    for (edge, faces) in incidence
        .iter()
        .enumerate()
        .filter(|(_, faces)| faces.len() > 1)
    {
        for &face in faces {
            let id = u32::try_from(face).map_err(|e| e.to_string())?;
            faces_by_edge.entry(FaceId(id)).or_default().push(edge);
        }
    }
    fn bind_levels(
        region: &mut Value,
        incidence: &[Vec<usize>],
        faces_by_edge: &BTreeMap<FaceId, Vec<usize>>,
    ) -> Result<(), String> {
        for level in region
            .get_mut("flat_levels")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            let mut remaining = face_set(&level["faces"])?;
            let mut patches = Vec::new();
            while let Some(seed) = remaining.pop_first() {
                let mut frontier = vec![seed];
                let mut patch = BTreeSet::from([seed]);
                while let Some(face) = frontier.pop() {
                    for &edge in faces_by_edge.get(&face).into_iter().flatten() {
                        for &other in &incidence[edge] {
                            let other = FaceId(other as u32);
                            if remaining.remove(&other) {
                                patch.insert(other);
                                frontier.push(other);
                            }
                        }
                    }
                }
                patches.push(patch);
            }
            level["connected_patches"] = serde_json::json!(patches);
        }
        Ok(())
    }
    if let Some(regions) = geometry.get_mut("regions").and_then(Value::as_array_mut) {
        for region in regions {
            bind_levels(region, incidence, &faces_by_edge)?;
        }
    } else {
        bind_levels(geometry, incidence, &faces_by_edge)?;
    }
    Ok(())
}

/// Identify exact, nonoverlapping groups in the operation's resolved geometry.
/// A label is for display only. The selector uses the complete face set.
pub fn inspect(kind: OpKind, geometry: &Value) -> Result<Vec<FeatureGroup>, String> {
    let mut groups = Vec::new();
    let mut used = BTreeSet::new();
    if geometry.get("refusal").is_some()
        || kind == OpKind::OutsideProfile && !crate::engine::contour::has_walls(geometry)
    {
        return Ok(groups);
    }
    let mut push =
        |faces: BTreeSet<FaceId>, label: String, keys: &[&'static str]| -> Result<(), String> {
            if faces.is_empty() {
                return Ok(());
            }
            if !used.is_disjoint(&faces) {
                return Err("Some selected faces belong to more than one finish group.".into());
            }
            used.extend(&faces);
            groups.push(FeatureGroup {
                selector: GroupSelector {
                    faces: faces.into_iter().collect(),
                },
                keys: keys.to_vec(),
                label,
            });
            Ok(())
        };
    for region in regions(geometry) {
        match kind {
            OpKind::FlatFinish => {
                for level in region["flat_levels"].as_array().into_iter().flatten() {
                    let z = level["z"]
                        .as_f64()
                        .ok_or("A floor group has no modeled height.")?;
                    if let Some(patches) = level.get("connected_patches") {
                        for patch in Vec::<BTreeSet<FaceId>>::deserialize(patches)
                            .map_err(|e| format!("Invalid connected floor patches. {e}"))?
                        {
                            push(patch, height_label("Floor at", z), FLAT_KEYS)?;
                        }
                    } else {
                        for face in face_set(&level["faces"])? {
                            push(
                                BTreeSet::from([face]),
                                height_label("Floor at", z),
                                FLAT_KEYS,
                            )?;
                        }
                    }
                }
            }
            OpKind::OutsideProfile => {
                for band in region["wall_bands"].as_array().into_iter().flatten() {
                    let Some(ids) = band.get("faces") else {
                        continue;
                    };
                    let label = match band["side"].as_str() {
                        Some("inside") => "Pocket walls",
                        Some("outside") => "Outside walls",
                        _ => continue,
                    };
                    let Some(z) = band["floor_z"].as_f64() else {
                        continue;
                    };
                    push(
                        face_set(ids)?,
                        height_label(&format!("{label} to"), z),
                        WALL_KEYS,
                    )?;
                }
            }
            _ => {}
        }
    }
    Ok(groups)
}

fn height_label(label: &str, z: f64) -> String {
    let rounded = format!("{z:.3}");
    let value = rounded.trim_end_matches('0').trim_end_matches('.');
    let value = if value == "-0" { "0" } else { value };
    format!("{label} Z{value} mm")
}

/// Saved direct assignments can select a subset of a suggested patch, or
/// combine faces from several floors. Each face retains its modeled level.
pub fn inspect_assignments(
    kind: OpKind,
    geometry: &Value,
    overrides: &[GroupOverride],
) -> Result<Vec<FeatureGroup>, String> {
    let mut groups = inspect(kind, geometry)?;
    if kind != OpKind::FlatFinish || geometry.get("refusal").is_some() {
        return Ok(groups);
    }
    let floors = floor_faces(geometry)?;
    let mut used: BTreeSet<_> = groups
        .iter()
        .map(|group| group.selector.faces.clone())
        .collect();
    for entry in overrides {
        let mut faces = entry.selector.faces.clone();
        faces.sort_unstable();
        if faces.is_empty()
            || faces.windows(2).any(|pair| pair[0] == pair[1])
            || faces.iter().any(|face| !floors.contains_key(face))
            || !used.insert(faces.clone())
        {
            continue;
        }
        let z = floors[&faces[0]].1;
        let label = if faces.iter().all(|face| floors[face].1 == z) {
            height_label("Floor at", z)
        } else {
            "Selected floors".to_string()
        };
        groups.push(FeatureGroup {
            selector: GroupSelector { faces },
            label,
            keys: FLAT_KEYS.to_vec(),
        });
    }
    Ok(groups)
}

fn floor_faces(geometry: &Value) -> Result<BTreeMap<FaceId, (usize, f64)>, String> {
    let mut floors = BTreeMap::new();
    for (index, level) in regions(geometry)
        .iter()
        .flat_map(|region| region["flat_levels"].as_array().into_iter().flatten())
        .enumerate()
    {
        let z = level["z"]
            .as_f64()
            .ok_or("A floor assignment has no modeled height.")?;
        for face in face_set(&level["faces"])? {
            if floors.insert(face, (index, z)).is_some() {
                return Err("A selected floor face belongs to more than one level.".into());
            }
        }
    }
    Ok(floors)
}

pub(crate) type Allowances = BTreeMap<Vec<FaceId>, FeatureAllowances>;

#[derive(Clone, Copy, Default)]
pub(crate) struct FeatureAllowances {
    pub additional_axial_stock: Option<f64>,
    pub wall_floor_clearance: Option<f64>,
    pub opening_width_mm: Option<f64>,
}

impl FeatureAllowances {
    pub(crate) fn floor_total(self, base: f64) -> Result<Option<f64>, String> {
        self.additional_axial_stock
            .map(|additional| {
                let total = base + additional;
                if total.is_finite() && total >= 0.0 {
                    Ok(total)
                } else {
                    Err("Total axial stock must be finite and nonnegative.".into())
                }
            })
            .transpose()
    }
}

/// Check the sparse request against the same group resolver used in planning.
pub fn validate(kind: OpKind, geometry: &Value, overrides: &[GroupOverride]) -> Result<(), String> {
    resolve(kind, geometry, overrides).map(|_| ())
}

pub fn validate_at_axial_stock(
    kind: OpKind,
    geometry: &Value,
    overrides: &[GroupOverride],
    base: f64,
) -> Result<(), String> {
    for allowances in resolve(kind, geometry, overrides)?.into_values() {
        allowances.floor_total(base)?;
    }
    Ok(())
}

/// An edit can carry existing dormant contour rows forward unchanged. New or
/// changed rows still have to target a complete wall band in the current plan.
pub fn validate_contour_edit(
    geometry: &Value,
    overrides: &[GroupOverride],
    saved: &[GroupOverride],
) -> Result<(), String> {
    resolve_groups(
        OpKind::OutsideProfile,
        geometry,
        overrides,
        |entry, faces| {
            saved.iter().any(|original| {
                if original.role != entry.role || original.params.len() != entry.params.len() {
                    return false;
                }
                let mut original_faces = original.selector.faces.clone();
                original_faces.sort_unstable();
                original_faces == faces
                    && entry.params.iter().all(|(key, value)| {
                        original
                            .params
                            .get(key)
                            .is_some_and(|previous| previous.as_f64() == value.as_f64())
                    })
            })
        },
    )
    .map(|_| ())
}

/// Retargeting can leave a previously saved row without a complete band. A
/// well-formed row remains saved but only affects the exact band it names.
pub(crate) fn resolve_wall_overrides(
    geometry: &Value,
    overrides: &[GroupOverride],
) -> Result<Allowances, String> {
    resolve_groups(OpKind::OutsideProfile, geometry, overrides, |_, _| true)
}

pub(crate) fn resolve(
    kind: OpKind,
    geometry: &Value,
    overrides: &[GroupOverride],
) -> Result<Allowances, String> {
    resolve_groups(kind, geometry, overrides, |_, _| false)
}

fn resolve_groups(
    kind: OpKind,
    geometry: &Value,
    overrides: &[GroupOverride],
    allow_unmatched_wall: impl Fn(&GroupOverride, &[FaceId]) -> bool,
) -> Result<Allowances, String> {
    if overrides.is_empty() {
        return Ok(BTreeMap::new());
    }
    if !matches!(kind, OpKind::FlatFinish | OpKind::OutsideProfile) {
        return Err("This strategy does not support finish group settings.".into());
    }
    let floors = if kind == OpKind::FlatFinish {
        floor_faces(geometry)?
    } else {
        BTreeMap::new()
    };
    let wall_bands = if kind == OpKind::OutsideProfile {
        inspect(kind, geometry)?
            .into_iter()
            .map(|group| group.selector.faces)
            .collect()
    } else {
        Vec::new()
    };
    let mut values = BTreeMap::new();
    let mut winners = BTreeMap::new();
    let mut settings = Vec::with_capacity(overrides.len());
    let mut selectors = BTreeSet::new();
    for (row, entry) in overrides.iter().enumerate() {
        if entry.role != SurfaceRole::Machine {
            return Err("This strategy only supports Machine assignments.".into());
        }
        let mut faces = entry.selector.faces.clone();
        faces.sort_unstable();
        if faces.is_empty() || faces.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err("A surface assignment needs distinct face IDs.".into());
        }
        if !selectors.insert(faces.clone()) {
            return Err("Only one assignment is allowed for an identical selection.".into());
        }
        let keys = if kind == OpKind::FlatFinish {
            for face in &faces {
                let (level, _) = floors.get(face).ok_or_else(|| {
                    format!(
                        "Face {} in a saved assignment is not a selected floor.",
                        face.0
                    )
                })?;
                winners.insert(*face, (row, *level));
            }
            FLAT_KEYS
        } else {
            WALL_KEYS
        };
        if entry.params.is_empty() {
            return Err("A surface assignment needs at least one setting.".into());
        }
        let mut allowances = FeatureAllowances::default();
        for (key, value) in &entry.params {
            if !keys.contains(&key.as_str()) {
                return Err(format!("This surface assignment does not support {key}."));
            }
            let number = value
                .as_f64()
                .filter(|value| value.is_finite())
                .ok_or_else(|| format!("{key} must be a finite number."))?;
            if key != ADDITIONAL_AXIAL_STOCK && number < 0.0 {
                return Err(format!("{key} must be nonnegative."));
            }
            match key.as_str() {
                ADDITIONAL_AXIAL_STOCK => allowances.additional_axial_stock = Some(number),
                WALL_FLOOR_CLEARANCE => allowances.wall_floor_clearance = Some(number),
                CUT_OVER_HOLES => allowances.opening_width_mm = Some(number),
                _ => unreachable!("group key validated"),
            }
        }
        if kind == OpKind::FlatFinish {
            settings.push(allowances);
        } else if wall_bands.contains(&faces) {
            values.insert(faces, allowances);
        } else if !allow_unmatched_wall(entry, &faces) {
            return Err("A saved wall assignment does not match a complete wall band.".into());
        }
    }
    let mut partitions = BTreeMap::<_, Vec<_>>::new();
    for (face, winner) in winners {
        partitions.entry(winner).or_default().push(face);
    }
    for ((row, _), faces) in partitions {
        values.insert(faces, settings[row]);
    }
    Ok(values)
}

/// Roles supported by each native strategy.
pub fn surface_roles(kind: OpKind) -> &'static [SurfaceRole] {
    crate::spec::targets::surface_groups(kind).map_or(&[], |role| role.surface_actions)
}

/// Active part face IDs with actual mesh coverage. Addresses of hidden bodies
/// and degenerate faces remain unavailable even if they still have STEP IDs.
pub fn surface_faces(part: &Part) -> Result<BTreeSet<FaceId>, String> {
    let ranges = part.mesh["faces"]
        .as_array()
        .ok_or("The selected part has no surface face ranges.")?;
    ranges
        .iter()
        .enumerate()
        .filter(|(slot, range)| {
            range[1].as_u64().is_some_and(|count| count > 0)
                && part
                    .model
                    .as_ref()
                    .is_none_or(|model| model.machinable_face(*slot))
        })
        .map(|(index, _)| {
            u32::try_from(index)
                .map(FaceId)
                .map_err(|err| err.to_string())
        })
        .collect()
}

pub(crate) struct ResolvedSurfaceAssignment {
    pub row: usize,
    pub role: SurfaceRole,
    pub faces: Vec<FaceId>,
    pub clearance_mm: f64,
    pub machine_over_openings: Option<bool>,
}

/// Verify the edit against the same rules used when planning.
pub fn validate_surface(
    kind: OpKind,
    part: &Part,
    overrides: &[GroupOverride],
    base: f64,
) -> Result<(), String> {
    resolve_surface(kind, &surface_faces(part)?, overrides, base).map(|_| ())
}

pub(crate) fn resolve_surface(
    kind: OpKind,
    available: &BTreeSet<FaceId>,
    overrides: &[GroupOverride],
    base: f64,
) -> Result<Vec<ResolvedSurfaceAssignment>, String> {
    if !overrides.is_empty() && !surface_roles(kind).contains(&SurfaceRole::Avoid) {
        return Err("This strategy does not use surface roles.".into());
    }
    let mut selectors = BTreeSet::new();
    let mut winners = BTreeMap::new();
    let mut rows = Vec::with_capacity(overrides.len());
    for (row, entry) in overrides.iter().enumerate() {
        let name = || format!("Surface assignment {}", row + 1);
        let mut faces = entry.selector.faces.clone();
        faces.sort_unstable();
        if faces.is_empty() || faces.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(format!("{} needs distinct face IDs.", name()));
        }
        if let Some(face) = faces.iter().find(|face| !available.contains(face)) {
            return Err(format!("{} refers to unavailable face {}.", name(), face.0));
        }
        if !selectors.insert((entry.role, faces.clone())) {
            return Err(format!("{} duplicates the same faces and role.", name()));
        }
        let (additional, machine_over_openings) = match (entry.role, entry.params.len()) {
            (_, 0) => (0.0, None),
            (SurfaceRole::Avoid, 1) if entry.params.contains_key(ADDITIONAL_CLEARANCE) => (
                entry.params[ADDITIONAL_CLEARANCE]
                    .as_f64()
                    .filter(|n| n.is_finite())
                    .ok_or_else(|| format!("{} needs a finite additional clearance.", name()))?,
                None,
            ),
            (SurfaceRole::Machine, 1) if entry.params.contains_key(MACHINE_OVER_OPENINGS) => {
                let enabled = entry.params[MACHINE_OVER_OPENINGS]
                    .as_bool()
                    .ok_or_else(|| {
                        format!(
                            "{} needs Machine over holes and pockets to be true or false.",
                            name()
                        )
                    })?;
                (0.0, Some(enabled))
            }
            _ => return Err(format!("{} has settings unsupported by this role.", name())),
        };
        rows.push((entry.role, additional, machine_over_openings));
        for face in faces {
            winners.insert(face, row);
        }
    }
    let mut faces_by_row = BTreeMap::<usize, Vec<FaceId>>::new();
    for (face, row) in winners {
        faces_by_row.entry(row).or_default().push(face);
    }
    faces_by_row
        .into_iter()
        .map(|(row, faces)| {
            let (role, additional, machine_over_openings) = rows[row];
            let clearance_mm = if role == SurfaceRole::Avoid {
                base + additional
            } else {
                0.0
            };
            if !clearance_mm.is_finite() || clearance_mm < 0.0 {
                return Err(format!(
                    "Surface assignment {} needs a finite, nonnegative total clearance.",
                    row + 1
                ));
            }
            Ok(ResolvedSurfaceAssignment {
                row,
                role,
                faces,
                clearance_mm,
                machine_over_openings,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn surface_opening_overrides_follow_the_winning_machine_assignment() {
        let faces = BTreeSet::from([FaceId(1), FaceId(2), FaceId(3), FaceId(4), FaceId(5)]);
        let mut overrides: Vec<GroupOverride> = serde_json::from_value(json!([
            {"selector":{"faces":[1, 2, 3]},"params":{"machineOverOpenings":false}},
            {"selector":{"faces":[2, 4]},"params":{"machineOverOpenings":true}},
            {"selector":{"faces":[3]},"role":"avoid","params":{}},
            {"selector":{"faces":[5]},"params":{}}
        ]))
        .unwrap();
        let resolve =
            |rows: &[GroupOverride]| resolve_surface(OpKind::ParallelFinish, &faces, rows, 0.1);
        let rows = resolve(&overrides).unwrap();
        assert_eq!(rows[0].faces, [FaceId(1)]);
        assert_eq!(rows[0].machine_over_openings, Some(false));
        assert_eq!(rows[1].faces, [FaceId(2), FaceId(4)]);
        assert_eq!(rows[1].machine_over_openings, Some(true));
        assert_eq!(rows[2].role, SurfaceRole::Avoid);
        assert_eq!(rows[2].machine_over_openings, None);
        assert_eq!(rows[3].machine_over_openings, None);

        overrides[1]
            .params
            .insert(MACHINE_OVER_OPENINGS.into(), Value::Null);
        assert!(resolve(&overrides).is_err());
        overrides[1].params.clear();
        assert_eq!(resolve(&overrides).unwrap()[1].machine_over_openings, None);
        overrides[2]
            .params
            .insert(MACHINE_OVER_OPENINGS.into(), Value::Bool(true));
        assert!(resolve(&overrides).is_err());
    }

    fn wall_override(faces: &[u32], clearance: f64) -> GroupOverride {
        GroupOverride {
            role: SurfaceRole::Machine,
            selector: GroupSelector {
                faces: faces.iter().copied().map(FaceId).collect(),
            },
            params: Map::from_iter([(WALL_FLOOR_CLEARANCE.into(), json!(clearance))]),
        }
    }

    #[test]
    fn contour_retargeting_keeps_only_exact_active_wall_bands() {
        let kind = OpKind::OutsideProfile;
        let initial = json!({"regions":[
            {"wall_bands":[{"faces":[2, 4], "side":"inside", "floor_z":-3.}]},
            {"wall_bands":[{"faces":[8], "side":"outside", "floor_z":-5.}]}
        ]});
        let rows = [wall_override(&[4, 2], 0.3), wall_override(&[8], 0.5)];
        let initial_groups = inspect_assignments(kind, &initial, &rows).unwrap();
        assert_eq!(initial_groups[0].label, "Pocket walls to Z-3 mm");
        assert_eq!(initial_groups[0].keys, WALL_KEYS);
        assert_eq!(initial_groups[1].label, "Outside walls to Z-5 mm");
        let before = resolve_wall_overrides(&initial, &rows).unwrap();
        assert_eq!(
            before[&vec![FaceId(2), FaceId(4)]].wall_floor_clearance,
            Some(0.3)
        );
        assert_eq!(before[&vec![FaceId(8)]].wall_floor_clearance, Some(0.5));

        let partial = json!({"wall_bands":[
            {"faces":[4, 5], "side":"outside", "floor_z":-3.},
            {"faces":[8], "side":"outside", "floor_z":-5.}
        ]});
        let after = resolve_wall_overrides(&partial, &rows).unwrap();
        assert_eq!(after.len(), 1);
        assert_eq!(after[&vec![FaceId(8)]].wall_floor_clearance, Some(0.5));
        assert!(validate(kind, &partial, &rows).is_err());
        assert_eq!(resolve_wall_overrides(&initial, &rows).unwrap().len(), 2);

        let chain = json!({"regions":[{"guide_profile":[[0., 0., 0.]], "closed":true}]});
        assert!(inspect_assignments(kind, &chain, &rows).unwrap().is_empty());
        assert!(resolve_wall_overrides(&chain, &rows).unwrap().is_empty());

        let mixed = json!({"regions":[initial["regions"][0], chain["regions"][0]]});
        assert!(inspect_assignments(kind, &mixed, &rows).unwrap().is_empty());
        assert!(resolve_wall_overrides(&mixed, &rows).unwrap().is_empty());
    }

    #[test]
    fn contour_edit_accepts_unchanged_dormant_rows_and_rejects_invalid_assignments() {
        let geometry = json!({"wall_bands":[{"faces":[5], "side":"inside", "floor_z":-3.}]});
        let saved = [wall_override(&[4, 2], 0.3)];
        let carried = wall_override(&[2, 4], 0.3);
        let current = wall_override(&[5], 0.4);
        assert!(validate_contour_edit(&geometry, &[carried.clone(), current], &saved).is_ok());
        assert!(validate_contour_edit(&geometry, std::slice::from_ref(&carried), &[]).is_err());
        assert!(validate_contour_edit(&geometry, &[wall_override(&[2, 4], 0.2)], &saved).is_err());
        assert!(validate_contour_edit(&geometry, &[carried.clone(), carried], &saved).is_err());

        let mut wrong_key = saved[0].clone();
        wrong_key.params.insert("feed".into(), json!(1.));
        let mut wrong_role = saved[0].clone();
        wrong_role.role = SurfaceRole::Avoid;
        for malformed in [
            wrong_key,
            wrong_role,
            wall_override(&[99], -1.),
            wall_override(&[99, 99], 0.3),
        ] {
            assert!(resolve_wall_overrides(&geometry, &[malformed]).is_err());
        }
    }

    #[test]
    fn coplanar_groups_are_connected_picks_and_independent_of_the_datum() {
        let mut geometry = json!({"flat_levels":[{"z":-3., "faces":[5, 4, 2]}]});
        bind_floor_patches(&mut geometry, &[vec![4, 5], vec![2, 9]]).unwrap();
        let groups = inspect(OpKind::FlatFinish, &geometry).unwrap();
        assert_eq!(groups[0].label, "Floor at Z-3 mm");
        let memberships = |groups: &[FeatureGroup]| {
            groups
                .iter()
                .map(|group| group.selector.faces.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            memberships(&groups),
            [[FaceId(2)].to_vec(), vec![FaceId(4), FaceId(5)]]
        );
        geometry["flat_levels"][0]["z"] = json!(-20.);
        assert_eq!(
            memberships(&inspect(OpKind::FlatFinish, &geometry).unwrap()),
            memberships(&groups)
        );
        let entry = |faces: &[u32], value: Value| GroupOverride {
            role: SurfaceRole::Machine,
            selector: GroupSelector {
                faces: faces.iter().copied().map(FaceId).collect(),
            },
            params: Map::from_iter([(ADDITIONAL_AXIAL_STOCK.into(), value)]),
        };
        let grouped =
            resolve(OpKind::FlatFinish, &geometry, &[entry(&[5, 4], json!(0.3))]).unwrap();
        assert_eq!(
            grouped[&vec![FaceId(4), FaceId(5)]].floor_total(0.2),
            Ok(Some(0.5))
        );
        for faces in [&[5, 5][..], &[99]] {
            assert!(validate(OpKind::FlatFinish, &geometry, &[entry(faces, json!(0.3))]).is_err());
        }
        for value in [Value::Null, json!("0.2")] {
            assert!(validate(OpKind::FlatFinish, &geometry, &[entry(&[2], value)]).is_err());
        }
        let overlap = resolve(
            OpKind::FlatFinish,
            &geometry,
            &[entry(&[2, 4, 5], json!(0.3)), entry(&[4], json!(-0.1))],
        )
        .unwrap();
        assert_eq!(
            overlap[&vec![FaceId(2), FaceId(5)]].floor_total(0.2),
            Ok(Some(0.5))
        );
        assert_eq!(overlap[&vec![FaceId(4)]].floor_total(0.2), Ok(Some(0.1)));
        assert!(overlap[&vec![FaceId(4)]].floor_total(0.0).is_err());
        let unsupported = GroupOverride {
            role: SurfaceRole::Machine,
            selector: GroupSelector {
                faces: vec![FaceId(2)],
            },
            params: Map::from_iter([("leaveWalls".into(), json!(0.2))]),
        };
        assert!(validate(OpKind::FlatFinish, &geometry, &[unsupported]).is_err());
        assert!(validate(OpKind::FlatFinish, &geometry, &[]).is_ok());
    }
}
