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
    floor: WrappedFloor,
) -> Result<WrappedFloor, String> {
    if floor.around && paths.len() == 2
        || !floor.around
            && !matches!(
                floor.region.components(), [component] if !component.holes.is_empty()
            )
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
    let wires = input.part.face_chains(id)?;
    if paths.len() != wires.len() {
        return Err("The wrapped floor's wires no longer match the selected face.".into());
    }
    let source = crate::region::Source::new(input.part)?;
    let projection =
        crate::region::Projection::new(Some(frame), input.job().finish_tolerance_mm())?;
    let mut eligible = Vec::with_capacity(paths.len());
    for (wire, path) in wires.iter().zip(paths) {
        eligible.push(
            source
                .route(wire, Some(face))
                .and_then(|route| route.bounded(projection))
                .is_ok_and(|points| points == *path),
        );
    }
    qualified(input, frame, &[face], paths, &eligible, radius, floor)
}

/// Remove only positively identified, inward, clear *interior* trims.
/// A group boundary may start on any wire and may cross the rotary cut.
pub(super) fn qualified(
    input: &NextPlanInput<'_>,
    frame: &WrapFrame,
    faces: &[FaceId],
    paths: &[Vec<Point3>],
    eligible: &[bool],
    radius: f64,
    mut floor: WrappedFloor,
) -> Result<WrappedFloor, String> {
    use chipwise_camcore::chart::ChartGeometry;
    // Projection already validated each complete interior on the lifted
    // band. A chart seam can divide one port into two notches, or a
    // concave port can even divide the strip into several components.
    let local = if floor.around {
        if paths.len() == 2 {
            return Ok(floor);
        }
        None
    } else {
        let [component] = floor.region.components() else {
            return Err("Expected one continuous cylindrical floor.".into());
        };
        if component.holes.is_empty() {
            return Ok(floor);
        }
        if paths.len() != 1 + component.holes.len() {
            return Err("The cylindrical support and its trims disagree.".into());
        }
        Some(component)
    };
    if eligible.len() != paths.len() {
        return Err("The cylindrical support and its trims disagree.".into());
    }
    let mesh = input.part_mesh()?;
    if !mesh.is_closed()
        || input.part.mesh["missing"]
            .as_array()
            .is_some_and(|m| !m.is_empty())
    {
        return Ok(floor);
    }
    let rims = mesh.opening_rims(faces);
    let mut keep = Vec::new();
    let tolerance = input.part.mesh["deflection_mm"]
        .as_f64()
        .unwrap_or_default()
        + TRIM_MM;
    for (path, &complete) in paths.iter().zip(eligible) {
        if input.cancellation().is_cancelled() {
            return Err(crate::PLAN_CANCELED.into());
        }
        let interior = if let Some(component) = local {
            let p = frame.chart().to_chart(path[0]).map_err(|e| e.to_string())?;
            component.holes.iter().any(|hole| {
                let bounds = hole.bounds();
                let q = frame
                    .chart()
                    .unwrap_near(p, bounds.min.midpoint(bounds.max));
                q.distance(hole.closest_point(q)) <= 1e-8
            })
        } else {
            !frame.winds(path).map_err(|e| e.to_string())?
        };
        if complete && interior {
            if path
                .iter()
                .any(|&p| (frame.cylindrical(p).1 - radius).abs() > FLOOR_FACE_TOLERANCE_MM)
            {
                return Err("Floor edges need one radius. Pick a rim or floor face.".into());
            }
            let mut candidates = rims.iter().filter(|r| same_wire(path, r, tolerance));
            if let (Some(rim), None) = (candidates.next(), candidates.next())
                && clear_above(mesh, frame, radius, path, rim)
            {
                continue;
            }
        }
        keep.push(path.clone());
    }
    let (region, around) = frame.project_loops(&keep).map_err(|e| e.to_string())?;
    if floor.around != around
        || local.is_some_and(|component| {
            !matches!(region.components(), [after]
            if after.outer == component.outer && after.holes.len() + 1 == keep.len())
        })
    {
        return Err("Could not preserve the boundaries of the interrupted wrapped floor.".into());
    }
    floor.level = radius - frame.radius();
    floor.region = region;
    Ok(floor)
}

// The display can thin curves to a few chords. Resolve the closed wire
// by its placed STEP edge identities, including between display points.
pub(super) fn source_trim(
    part: &crate::Part,
    face: usize,
    wire: &crate::GeometryChain,
    frame: &WrapFrame,
) -> Option<Vec<Point3>> {
    let source = crate::region::Source::new(part).ok()?;
    let path = source
        .route(wire, Some(FaceId(face.try_into().ok()?)))
        .ok()?
        .bounded(crate::region::Projection::new(Some(frame), 0.01).ok()?)
        .ok()?;
    (path.len() >= 4 && path.first() == path.last()).then_some(path)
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
