use std::collections::{BTreeMap, BTreeSet};

use haecceity::brep::{Arc, Part};
use haecceity::geom::{Curve, Surface, add, dot, norm, scale, sub};

use super::feature;
use crate::diff::fingerprint;
use crate::model::{
    Confidence, Corner, Dimensions, Direction, Evidence, Feature, FeatureKind, rounded,
};

const EDGE_TOL_MM: f64 = 0.025;

pub(super) fn sharp_recess_corners(
    part: &Part,
    features: &mut [Feature],
    floors: &BTreeSet<usize>,
) -> (Vec<Corner>, BTreeSet<String>) {
    let mut corners = BTreeMap::new();
    let mut recesses = BTreeSet::new();
    for recess in features.iter_mut().filter(|f| {
        matches!(f.kind, FeatureKind::Pocket | FeatureKind::Slot) && f.subtype != "circular"
    }) {
        let (Some(&approach), Some(depth)) = (
            recess.approach_directions.first(),
            recess.dimensions.depth_mm,
        ) else {
            continue;
        };
        let axis = approach.vector();
        let mouth = dot(recess.evidence.location.xyz_mm, axis);
        let faces = &recess.evidence.location.face_ids;
        let floor = faces.iter().copied().find(|id| floors.contains(id));
        let wall = |id: usize| match part.faces[id].surface {
            Surface::Plane { frame } => dot(frame.z, axis).abs() < 1e-6,
            _ => false,
        };
        let mut found = false;
        for &a in faces.iter().filter(|&&id| wall(id)) {
            for edge_id in part.faces[a]
                .loops
                .iter()
                .flat_map(|l| l.edges.iter().map(|e| e.0))
            {
                let edge = &part.edges[edge_id];
                if !matches!(edge.curve, Curve::Line { dir, .. } if dot(dir, axis).abs() > 0.999999)
                {
                    continue;
                }
                let &[left, right] = part.edge_faces()[edge_id].as_slice() else {
                    continue;
                };
                let b = if a == left { right } else { left };
                let levels = [dot(edge.start, axis), dot(edge.end, axis)];
                if levels
                    .iter()
                    .any(|&z| z < mouth - depth - EDGE_TOL_MM || z > mouth + EDGE_TOL_MM)
                    || !wall(b)
                    || !(faces.contains(&b)
                        || floor.is_some_and(|floor| !part.shared_edges(floor, b).is_empty()))
                    || part.arc(a, b) != Some(Arc::Concave)
                {
                    continue;
                }
                found = true;
                corners.entry(edge_id).or_insert_with(|| Corner {
                    radius_mm: 0.0,
                    max_tool_diameter_mm: 0.0,
                    direction: Some(approach),
                    note: Some("Sharp inside corner. No rotating cutter can make it. It will be left at the cutter radius. Check the drawing for a corner relief, dogbone or EDM.".into()),
                    evidence: Evidence::new(
                        scale(add(edge.start, edge.end), 0.5),
                        vec![a, b],
                        Confidence::High,
                        "Concave straight edge between planar recess walls along the approach direction.",
                    ),
                });
            }
        }
        if found && recess.dimensions.radius_mm.is_none() {
            recess.dimensions.radius_mm = Some(0.0);
            recess.geometry_fingerprint =
                fingerprint(recess.kind, &recess.subtype, &recess.dimensions, None);
            recess.positioned_fingerprint = fingerprint(
                recess.kind,
                &recess.subtype,
                &recess.dimensions,
                Some(recess.evidence.location.xyz_mm),
            );
            recess.id.clone_from(&recess.positioned_fingerprint);
        }
        if found {
            recesses.insert(recess.positioned_fingerprint.clone());
        }
    }
    (corners.into_values().collect(), recesses)
}

/// A floor blend wrapping an island or boss can be exported as a spline even when
/// its meridional section is circular. Use the boss's axis and the inner floor trim
/// to locate the section, then verify its radius at several heights and meridians.
pub(super) fn boss_floor_blend(part: &Part, blend: usize) -> Option<(Corner, Feature)> {
    let surface = &part.faces[blend].surface;
    if !matches!(surface, Surface::Torus { .. } | Surface::Freeform { .. }) {
        return None;
    }
    let neighbors = part.neighbours(blend);
    let (floor, dir, level) = neighbors.iter().find_map(|&id| {
        let Surface::Plane { frame } = part.faces[id].surface else {
            return None;
        };
        let dir = Direction::aligned(part.face_normal(id, 0.0, 0.0)?)?;
        let outer = part.outer_loop(id)?;
        let shared = part.shared_edges(id, blend);
        let wraps_boss = part.faces[id].loops.iter().enumerate().any(|(i, trim)| {
            i != outer
                && !trim.edges.is_empty()
                && trim.edges.iter().all(|(e, _)| shared.contains(e))
        });
        wraps_boss.then_some((id, dir, dot(frame.origin, dir.vector())))
    })?;
    let axis = dir.vector();
    let boss_origin = neighbors.iter().find_map(|&id| {
        let frame = match part.faces[id].surface {
            Surface::Cylinder { frame, .. }
            | Surface::Cone { frame, .. }
            | Surface::Torus { frame, .. } => frame,
            _ => return None,
        };
        (dot(frame.z, axis).abs() > 0.999999).then_some(frame.origin)
    })?;
    let (u0, u1, v0, v1) = part.uv_bounds(blend)?;
    let sections = [
        ([u0, u1], [v0, v1], false),
        ([u1, u0], [v0, v1], false),
        ([v0, v1], [u0, u1], true),
        ([v1, v0], [u0, u1], true),
    ];
    let (radius, witness, depth) = sections.into_iter().find_map(|(across, along, swap)| {
        let mut radii: Vec<f64> = Vec::new();
        let mut witness = None;
        let mut depth: f64 = 0.0;
        for t in [0.15, 0.50, 0.85] {
            let longitudinal = along[0] + t * (along[1] - along[0]);
            let uv = |s: f64| {
                let transverse = across[0] + s * (across[1] - across[0]);
                if swap {
                    (longitudinal, transverse)
                } else {
                    (transverse, longitudinal)
                }
            };
            let (u, v) = uv(0.0);
            let start = surface.value(u, v);
            if (dot(start, axis) - level).abs() > 0.001
                || dot(part.face_normal(blend, u, v)?, axis) < 0.999
            {
                return None;
            }
            let radial = |p| {
                let off = sub(p, boss_origin);
                sub(off, scale(axis, dot(off, axis)))
            };
            let radial_start = radial(start);
            let span = norm(radial_start);
            for s in [0.25, 0.5, 0.75, 1.0] {
                let (u, v) = uv(s);
                let p = surface.value(u, v);
                let r = radial(p);
                let height = dot(sub(p, start), axis);
                let inward = span - norm(r);
                if height <= 1e-5
                    || inward <= 1e-5
                    || dot(r, radial_start) < 0.999999 * norm(r) * span
                {
                    return None;
                }
                // For a circle tangent to the floor, its center lies R above the
                // floor contact. (rho-rho0)^2 + (z-R)^2 = R^2.
                radii.push((inward * inward + height * height) / (2.0 * height));
                depth = depth.max(height);
                if t == 0.50 && s == 0.5 {
                    witness = Some(p);
                }
            }
        }
        let radius = radii.iter().sum::<f64>() / radii.len() as f64;
        (radii.iter().all(|r| (r - radius).abs() < 0.005)).then_some((
            rounded(radius),
            witness?,
            rounded(depth),
        ))
    })?;
    let evidence = Evidence::new(
        witness,
        vec![blend, floor],
        if matches!(surface, Surface::Torus { .. }) {
            Confidence::High
        } else {
            Confidence::Medium
        },
        "Concave boss-base blend. Constant circular section sampled around the boss axis from the tangent floor.",
    );
    Some((
        Corner {
            radius_mm: radius,
            max_tool_diameter_mm: rounded(2.0 * radius),
            direction: Some(dir),
            note: None,
            evidence: evidence.clone(),
        },
        feature(
            FeatureKind::FloorFillet,
            "boss_base",
            Dimensions {
                radius_mm: Some(radius),
                depth_mm: Some(depth),
                axis: Some(axis),
                ..Dimensions::default()
            },
            vec![dir],
            evidence,
        ),
    ))
}
