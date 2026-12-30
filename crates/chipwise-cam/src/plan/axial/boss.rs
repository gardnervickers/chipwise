//! Thread selection on an explicit outside face. A radius alone cannot tell
//! a pilot from a stud. Check the placed analytic surface, both trims and the
//! material side of its incident triangles before granting any removal.
use super::*;
use crate::spec::settings::{PITCH, THREAD_MAJOR, THREAD_MINOR};
use chipwise_geom::{FaceId, Point3};

const WALL: &str = "Pick one complete cylindrical boss wall parallel to the tool. Split, interrupted and tapered external threads are unsupported.";

pub(super) fn resolve(
    op: &Operation,
    part: &crate::Part,
    frame: &Frame,
    targets: &OperationTargets,
    selection: &AxialSelection,
    references: &[(String, Option<u64>)],
) -> Result<Option<Candidate>, String> {
    let mut picked = targets
        .faces
        .iter()
        .copied()
        .map(|id| (face_id(id), Some(id)))
        .chain(references.iter().cloned());
    let minor = op
        .overrides
        .get(THREAD_MINOR.native)
        .filter(|v| !v.is_null());
    let internal = || {
        if minor.is_none() {
            Ok(None)
        } else {
            Err("External root diameter requires one outward cylindrical boss face. Clear it to thread a bore.".into())
        }
    };
    let Some((seed, Some(id))) = picked.next() else {
        return internal();
    };
    if picked.next().is_some()
        || !targets.features.is_empty()
        || !targets.edges.is_empty()
        || !targets.edge_references.is_empty()
        || !targets.chains.is_empty()
    {
        return internal();
    }
    let face = part.analysis["faces"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|f| f["id"].as_u64() == Some(id))
        .ok_or(WALL)?;
    if face["kind"] == "cone" && minor.is_some() {
        return Err(WALL.into());
    }
    if face["kind"] != "cylinder" {
        return internal();
    }
    let Some(model) = part.model.as_ref() else {
        return internal();
    };
    let (origin, axis, radius) = model.source_cylinder(id as usize, face).ok_or(WALL)?;
    let mesh = model.prepared_mesh(false)?;
    let mut side = None;
    for i in mesh
        .face_triangle_ranges(FaceId(id as u32))
        .iter()
        .cloned()
        .flatten()
    {
        let [a, b, c] = mesh.triangle(i).ok_or(WALL)?;
        let delta = (a + b + c) / 3. - origin;
        let radial = delta - axis.get() * delta.dot(axis.get());
        let sense = mesh.triangle_normal(i).ok_or(WALL)?.get().dot(radial);
        if sense.abs() < radius * 0.5
            || side
                .replace(sense > 0.)
                .is_some_and(|last| last != (sense > 0.))
        {
            return Err(WALL.into());
        }
    }
    if side != Some(true) {
        return internal();
    }
    if selection.mode != AxialMode::Faces
        || !selection.containment.is_empty()
        || !selection.exclude.is_empty()
    {
        return Err(
            "Pick a single boss wall directly. Remove hole matching, containment and exclusions."
                .into(),
        );
    }
    if axis.get().cross(Point3::from_array(frame.rows[2])).length() > 1e-9 {
        return Err(WALL.into());
    }
    // Only two circular rims and an optional repeated periodic seam are
    // admissible. Check the actual circle data, never a fit to mesh samples.
    let mut rims: Vec<([f64; 3], f64)> = Vec::new();
    let mut seams = Vec::new();
    let mut adjacent = BTreeSet::new();
    for wire in part.mesh["face_wires"][id as usize]
        .as_array()
        .ok_or(WALL)?
    {
        for item in wire.as_array().ok_or(WALL)? {
            let index = item[0].as_u64().ok_or(WALL)? as usize;
            let edge = &part.mesh["chamfer_edges"][index];
            let circle = edge.get("circle").ok_or(WALL)?;
            if circle.is_null() {
                seams.push(index);
                continue;
            }
            let center = v3(&circle["center"])?;
            let start = Point3::from_array(v3(&edge["start"])?);
            let point = Point3::from_array(center);
            let normal = Point3::from_array(unit(v3(&circle["axis"])?)?);
            if (point - origin).cross(axis.get()).length() > 1e-7
                || normal.cross(axis.get()).length() > 1e-8
                || (start.distance(point) - radius).abs() > 1e-7
            {
                return Err(WALL.into());
            }
            let sweep = circle["sweep"].as_f64().ok_or(WALL)?.abs();
            let local = frame.point(center);
            let incident = model.edge_faces().get(index).ok_or(WALL)?;
            let mut other = incident.iter().copied().filter(|&face| face != id as usize);
            let neighbor = other.next().ok_or(WALL)?;
            if other.next().is_some() || !incident.contains(&(id as usize)) {
                return Err(WALL.into());
            }
            adjacent.insert(neighbor);
            if let Some((_, sum)) = rims
                .iter_mut()
                .find(|(p, _)| (p[2] - local[2]).abs() < 1e-7)
            {
                *sum += sweep;
            } else {
                rims.push((local, sweep))
            }
        }
    }
    rims.sort_by(|a, b| a.0[2].total_cmp(&b.0[2]));
    let [([_, _, bottom], _), ([x, y, top], _)] = rims.as_slice() else {
        return Err(WALL.into());
    };
    let major = radius * 2.;
    let length = top - bottom;
    let area = std::f64::consts::TAU * radius * length;
    if !(seams.is_empty() || seams.len() == 2 && seams[0] == seams[1])
        || rims
            .iter()
            .any(|(_, s)| (s - std::f64::consts::TAU).abs() > 1e-7)
        || (face["area"].as_f64().ok_or(WALL)? - area).abs() > area * 1e-6
    {
        return Err(WALL.into());
    }
    if op
        .overrides
        .get(THREAD_MAJOR.native)
        .is_some_and(|v| !v.is_null() && v.as_f64().is_none_or(|d| (d - major).abs() > 1e-6))
    {
        return Err(format!(
            "Major diameter is fixed by the Ø{major} mm boss. Clear the override or pick a matching boss."
        ));
    }
    // Picking a wall is independent of supplying the cutting dimensions.
    // Keep an incomplete pick editable. The tool resolver refuses to plan
    // until both dimensions are present and valid.
    let minor = minor.and_then(Value::as_f64);
    let pitch = op.overrides.get(PITCH.native).and_then(Value::as_f64);
    let designation = match pitch {
        Some(pitch) => format!("external Ø{} × {}", show(major), show(pitch)),
        None => format!("external Ø{}", show(major)),
    };
    // An adjacent face that widens at the lower rim is a shoulder.
    // Keep runout above it. Full cutter, shank and holder clearance still
    // goes through the unmodified part-contact checks.
    let mut shoulder = false;
    for neighbor in adjacent {
        for i in mesh
            .face_triangle_ranges(FaceId(neighbor as u32))
            .iter()
            .cloned()
            .flatten()
        {
            for p in mesh.triangle(i).ok_or(WALL)? {
                let [px, py, z] = frame.point(p.to_array());
                if z <= bottom + 1e-7 && chipwise_trig::hypot(px - x, py - y) > radius + 1e-7 {
                    shoulder = true;
                }
            }
        }
    }
    let center = [*x, *y];
    Ok(Some(Candidate {
        site: AxialSite {
            id: format!("boss:{id}"),
            feature: None,
            faces: vec![id],
            center,
            diameter: Some(major),
            segment_top_z: Some(*top),
            segment_bottom_z: Some(*bottom),
            hole_top_z: None,
            hole_bottom_z: None,
            top_z: *top,
            bottom_z: *bottom,
            seed_ids: vec![seed],
        },
        group: json!({"kind":"thread","external":true,"boss_shoulder":shoulder,"major":major,"minor":minor,"pitch":pitch,
            "diameter":major,"thread_depth_mm":length,"top_z":top,"bottom_z":bottom,
            "designation":designation}),
        seed_faces: vec![id],
        feature_seed: false,
        rims: vec![],
    }))
}
