//! An inner wire establishes a gap in a face. A continuous cut over it
//! additionally requires an inward rim and no higher material in the gap.
use chipwise_geom::{FaceId, Point3, Polyline3, TriMesh, Vec3, mesh::opening::OpeningRim};
use chipwise_ops_rotary::wrapped::{WrapFrame, WrappedFloor};

use super::{FLOOR_FACE_TOLERANCE_MM, NextPlanInput, selection::TRIM_MM};
use crate::projection::WALL_EPS;

/// Only whole STEP floors are eligible. Keep the original wires in intent
/// and change only the effective cutting footprint. An authored boundary,
/// even one following the same edge, remains an exclusion.
pub(super) fn span(
    input: &NextPlanInput<'_>,
    frame: &WrapFrame,
    face: FaceId,
    paths: &[Vec<Point3>],
    mut floor: WrappedFloor,
) -> Result<WrappedFloor, String> {
    let [component] = floor.region.components() else {
        return Ok(floor);
    };
    if component.holes.is_empty()
        || input
            .operation
            .targets()
            .is_some_and(|t| !t.chains.is_empty())
    {
        return Ok(floor);
    }
    // A loop on a cylinder does not prove its supporting face is that
    // cylinder. Use the imported surface for the radial material test,
    // keeping display rounding out of the clearance comparison.
    let id = face.0 as usize;
    let Some((origin, axis, radius)) = input
        .part
        .model
        .as_ref()
        .and_then(|m| m.source_cylinder(id, &input.part.analysis["faces"][id]))
    else {
        return Ok(floor);
    };
    if axis.get().cross(frame.axis().get()).length() > super::REACH_TOLERANCE_RAD
        || frame.cylindrical(origin).1 > TRIM_MM
        || (frame.radius() + floor.level - radius).abs() > TRIM_MM
    {
        return Ok(floor);
    }
    let Some(outer) = input.part.face_outer_wire_count(id) else {
        return Ok(floor);
    };
    let wires = input.part.face_chains(id)?;
    if outer + component.holes.len() != paths.len() || paths.len() != wires.len() {
        return Err("The wrapped floor's wires no longer match the selected face.".into());
    }
    let mesh = input.part_mesh()?;
    let complete = mesh.is_closed()
        && !input.part.mesh["missing"]
            .as_array()
            .is_some_and(|m| !m.is_empty());
    let rims = if complete {
        mesh.opening_rims(&[face])
    } else {
        Vec::new()
    };
    // Preserve both rims on a full turn. A local opening may cross the
    // seam, but it cannot replace either physical end of the band.
    let mut keep = paths[..outer].to_vec();
    let tolerance = input.part.mesh["deflection_mm"]
        .as_f64()
        .unwrap_or_default()
        + TRIM_MM;
    for (wire, display) in wires[outer..].iter().zip(&paths[outer..]) {
        let Some(path) = source_trim(input.part, id, wire) else {
            // Unresolved material always remains an exclusion.
            keep.push(display.clone());
            continue;
        };
        if path
            .iter()
            .any(|&p| (frame.cylindrical(p).1 - radius).abs() > FLOOR_FACE_TOLERANCE_MM)
        {
            return Err("Floor edges need one radius. Pick a rim or floor face.".into());
        }
        let mut candidates = rims.iter().filter(|r| same_wire(&path, r, tolerance));
        if let (Some(rim), None) = (candidates.next(), candidates.next())
            && clear_above(mesh, frame, radius, &path, rim)
        {
            continue;
        }
        keep.push(path);
    }
    let (region, around) = frame.project_loops(&keep).map_err(|e| e.to_string())?;
    if floor.around != around
        || region.components().len() != 1
        || region.components()[0].outer != component.outer
        || region.components()[0].holes.len() + outer != keep.len()
    {
        return Err("Could not preserve the boundaries of the interrupted wrapped floor.".into());
    }
    floor.level = radius - frame.radius();
    floor.region = region;
    Ok(floor)
}

// The display can thin curves to a few chords. Resolve the closed wire
// by its placed STEP edge identities. Use the importer's unthinned samples
// for both aperture evidence and protected material between display points.
pub(super) fn source_trim(
    part: &crate::Part,
    face: usize,
    wire: &crate::GeometryChain,
) -> Option<Vec<Point3>> {
    let source = part.model.as_ref()?.source.geometry().ok()?;
    let face_edges = &source.faces.get(face)?.loops;
    let mut points = Vec::new();
    for (slot, forward) in part.chain_steps(wire)? {
        let entity = part.edge_reference(slot)?.0.topology;
        let mut edges = face_edges
            .iter()
            .flat_map(|l| &l.edges)
            .map(|&(edge, _)| edge)
            .filter(|&edge| source.edge_source(edge).map(Into::into) == Some(entity));
        let edge = edges.next()?;
        if edges.next().is_some() || source.unresolved_edges().contains(&edge) {
            return None;
        }
        let samples = &source.edges.get(edge)?.samples;
        let mut piece: Vec<_> = samples.iter().copied().map(Point3::from_array).collect();
        if !forward {
            piece.reverse();
        }
        if !points.is_empty() {
            if points.last() != piece.first() {
                return None;
            }
            points.pop();
        }
        points.extend(piece);
    }
    if wire.reversed {
        points.reverse();
    }
    (points.len() >= 4 && points.first() == points.last()).then_some(points)
}

// Native edges and the welded face tessellation can use different samples.
// Require a shared STEP vertex, then check the whole sampled trim.
fn same_wire(path: &[Point3], rim: &OpeningRim, tol: f64) -> bool {
    if !rim.vertices.iter().any(|p| p.distance(path[0]) <= TRIM_MM) {
        return false;
    }
    let mut points = rim.vertices.clone();
    points.push(points[0]);
    let Ok(curve) = Polyline3::new(points) else {
        return false;
    };
    path.iter().all(|&p| curve.closest_point(p).2 <= tol)
}

// A descending rim may surround a raised post. Check the full angular
// and axial shadow of the interruption, independently of rim adjacency.
fn clear_above(
    mesh: &TriMesh,
    frame: &WrapFrame,
    radius: f64,
    path: &[Point3],
    rim: &OpeningRim,
) -> bool {
    let x = frame.axis().get();
    let Some(y) = rim.normal.get().cross(x).try_normalize() else {
        return false;
    };
    let z = x.cross(y);
    let local = |p: Point3| {
        let p = p - frame.origin();
        Vec3::new(p.dot(x), p.dot(y), p.dot(z))
    };
    // Enclose both boundaries in an axial interval and an angular sector.
    // Their four bounding half-spaces are linear. A facet crossing the
    // opening without a vertex inside must also be tested.
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    let mut left = f64::INFINITY;
    let mut right = f64::NEG_INFINITY;
    for p in path.iter().chain(&rim.vertices).copied().map(local) {
        if p.z <= 0. || (chipwise_trig::hypot(p.y, p.z) - radius).abs() > FLOOR_FACE_TOLERANCE_MM {
            return false;
        }
        lo = lo.min(p.x);
        hi = hi.max(p.x);
        left = left.min(p.y / p.z);
        right = right.max(p.y / p.z);
    }
    for t in mesh.triangles() {
        let v = t.map(|i| local(mesh.vertices()[i as usize]));
        if v.iter().all(|p| p.x < lo)
            || v.iter().all(|p| p.x > hi)
            || v.iter().all(|p| p.y < left * p.z)
            || v.iter().all(|p| p.y > right * p.z)
        {
            continue;
        }
        // The opposite exit of a through wall can be at a larger radius.
        // Bound convex radius on the near half, including any crossings
        // of the plane through the rotary axis.
        for k in 0..3 {
            let (a, b) = (v[k], v[(k + 1) % 3]);
            if a.z >= 0. && chipwise_trig::hypot(a.y, a.z) > radius + WALL_EPS {
                return false;
            }
            if a.z * b.z < 0. && a.lerp(b, a.z / (a.z - b.z)).y.abs() > radius {
                return false;
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_geom::{FaceInfo, MeshBuildOptions, SurfaceHint, Unit3};

    #[test]
    fn an_inward_rim_can_still_surround_a_post_or_be_crossed_by_a_web() {
        let frame = WrapFrame::on_cylinder(Point3::ZERO, Unit3::X, 7., Unit3::Z).unwrap();
        let rim = OpeningRim {
            vertices: vec![
                Point3::new(-1., -3., 4.),
                Point3::new(1., -3., 4.),
                Point3::new(1., 3., 4.),
                Point3::new(-1., 3., 4.),
            ],
            normal: Unit3::Z,
            owners: vec![FaceId(0); 4],
            planar: false,
        };
        let clear = |z: f64, w: f64| {
            let mesh = TriMesh::new(
                vec![
                    Point3::new(-w, -0.1, z),
                    Point3::new(w, -0.1, z),
                    Point3::new(w, 0.5, z),
                ],
                vec![[0, 1, 2]],
                vec![FaceId(1)],
                vec![FaceInfo {
                    id: FaceId(1),
                    hint: SurfaceHint::Freeform,
                }],
                MeshBuildOptions::default(),
            )
            .unwrap();
            clear_above(&mesh, &frame, 5., &rim.vertices, &rim)
        };
        assert!(clear(4.5, 0.5));
        assert!(!clear(6., 0.5));
        // None of the web's vertices are within the opening.
        assert!(!clear(6., 3.));
        assert!(clear(-6., 3.));
    }
}
