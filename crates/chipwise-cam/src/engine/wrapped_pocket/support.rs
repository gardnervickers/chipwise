//! A machining patch may cross model face splits, but only along mated
//! spans on the very same oriented cylinder. Build components before
//! choosing a chart cut. Every physical trim survives on its source face.
use std::collections::{BTreeMap, BTreeSet};

use chipwise_geom::{FaceId, Point3};
use chipwise_ops_rotary::wrapped::{WrapFrame, WrappedFloor};
use haecceity::geom::Surface;

use super::{FLOOR_FACE_TOLERANCE_MM, NextPlanInput, openings};
use crate::region::Source;

/// A nonempty edge shared by the selected sides certifies a common
/// interval. Merely sharing a vertex or having the same radius does not.
pub(super) fn patches(
    source: Option<&Source<'_>>,
    faces: &[FaceId],
    frame: &WrapFrame,
) -> Result<Vec<Vec<FaceId>>, String> {
    let Some(source) = source else {
        return Ok(faces.iter().map(|&f| vec![f]).collect());
    };
    // The reference axis is common to this operation. Use roundoff,
    // never the machining tolerance, to compare the actual cylinders.
    let mut cylinders = BTreeMap::new();
    for &face in faces {
        let side = source.face(face)?;
        if let Surface::Cylinder { frame: c, radius } = &side.surface {
            let p = Point3::from_array(c.origin);
            let eps = 128. * f64::EPSILON;
            if Point3::from_array(c.z).cross(frame.axis().get()).length() <= eps
                && frame.cylindrical(p).1
                    <= eps * (p.length() + frame.origin().length() + radius).max(1.)
            {
                cylinders.insert(face, (*radius, side.reversed));
            }
        }
    }
    let mut groups = Vec::new();
    let mut remaining: BTreeSet<_> = faces.iter().copied().collect();
    while let Some(root) = remaining.pop_first() {
        let mut component = vec![root];
        if let Some(datum) = cylinders.get(&root) {
            let mut i = 0;
            while i < component.len() {
                for &span in source.uses(component[i])? {
                    let Some(other) = source.mate(span)? else {
                        continue;
                    };
                    if cylinders.get(&other.face) != Some(datum) || !remaining.contains(&other.face)
                    {
                        continue;
                    }
                    let edge = source.edge(span);
                    if edge.samples.windows(2).any(|p| p[0] != p[1]) {
                        remaining.remove(&other.face);
                        component.push(other.face);
                    }
                }
                i += 1;
            }
            component.sort_unstable();
        }
        groups.push(component);
    }
    Ok(groups)
}

/// Only complete selected faces get here. Independent limits are
/// resolved in a separate branch and cannot disappear as a seam.
pub(super) fn joined(
    input: &NextPlanInput<'_>,
    source: &Source<'_>,
    faces: &[FaceId],
    frame: &WrapFrame,
) -> Result<WrappedFloor, String> {
    let selected = faces.iter().copied().collect();
    let wires = source.boundary(&selected)?;
    let mut paths = Vec::new();
    for wire in &wires {
        if input.cancellation().is_cancelled() {
            return Err(crate::PLAN_CANCELED.into());
        }
        paths.push(source.trace(
            wire,
            crate::region::Projection::new(Some(frame), input.job().finish_tolerance_mm())?,
        )?);
    }
    let mut floor = frame
        .floor_loops(&paths, FLOOR_FACE_TOLERANCE_MM)
        .map_err(|e| e.to_string())?;
    let Surface::Cylinder { radius, .. } = &source.face(faces[0])?.surface else {
        return Err("The joined floor is not cylindrical.".into());
    };
    if (frame.radius() + floor.level - radius).abs() > super::selection::TRIM_MM
        || (!floor.around && floor.region.components().len() != 1)
    {
        return Err("Cannot establish a continuous cylinder for these floor patches.".into());
    }
    floor.level = radius - frame.radius();
    // A port can itself be split by the join. Prove its entire external
    // wire and check the welded support as a group, after cancelling seams.
    let mut eligible = Vec::new();
    for wire in &wires {
        let mut complete = true;
        for &span in wire {
            complete &= source.mate(span)?.is_some();
        }
        eligible.push(complete);
    }
    openings::qualified(input, frame, faces, &paths, &eligible, *radius, floor)
}
