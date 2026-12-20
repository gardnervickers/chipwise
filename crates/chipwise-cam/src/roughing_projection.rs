//! One-sided CAD-to-triangle bound for a limited analytic source.
//!
//! A stitched face mesh triangulates its UV trim polygons. On a ruled
//! cylinder or cone we require exact isoparametric trims. On a plane its
//! exact trim can differ from its mesh polygon only in the covered strips
//! between each line/conic and its chords. The bounds below cover every
//! parameter in those strips and inside each retained triangle.
use std::{
    collections::BTreeSet,
    f64::consts::{PI, TAU},
};

use haecceity::{
    Part,
    brep::{Edge, Face},
    geom::{self, Curve, Frame, Surface},
    mesh::{BoundaryPoint, FaceMesh},
    sampling::edge_interval,
};

pub(super) fn precision(
    source: &Part,
    bounds: crate::Bounds,
    keep: impl Fn(usize) -> bool,
) -> Option<f64> {
    if !source.unresolved_faces().is_empty()
        || !source.unresolved_edges().is_empty()
        || !source.input_repairs().is_empty()
    {
        return None;
    }
    let required = (0..source.faces.len()).filter(|&face| keep(face)).count();
    let mut represented = 0;
    for (index, solid) in source.solids.iter().enumerate() {
        let retained = solid.faces.iter().filter(|&&face| keep(face)).count();
        if retained > 0 {
            if retained != solid.faces.len() || !source.solid_is_geometrically_valid(index) {
                return None;
            }
            represented += retained;
        }
    }
    if required == 0 || required != represented {
        return None;
    }
    let supported = |face: &Face| {
        matches!(
            face.surface,
            Surface::Plane { .. } | Surface::Cylinder { .. } | Surface::Cone { .. }
        ) && face
            .loops
            .iter()
            .flat_map(|wire| &wire.edges)
            .all(|&(edge, _)| {
                matches!(
                    source.edges[edge].curve,
                    Curve::Line { .. } | Curve::Circle { .. } | Curve::Ellipse { .. }
                )
            })
    };
    for (index, face) in source.faces.iter().enumerate() {
        if keep(index) && !supported(face) {
            return None;
        }
    }
    let scale = bounds
        .min
        .into_iter()
        .chain(bounds.max)
        .map(f64::abs)
        .fold(1.0, f64::max);
    let uncertainty = source.file_uncertainty().unwrap_or(0.0);
    let precision = 128.0 * f64::EPSILON * scale + uncertainty;
    (precision.is_finite() && precision >= 0.0).then_some(precision)
}

pub(super) fn face_bound(model: &Part, face: &Face, mesh: &FaceMesh, roundoff: f64) -> Option<f64> {
    let surface = &face.surface;
    let (rho0, slope) = match surface {
        Surface::Plane { .. } => (0.0, 0.0),
        Surface::Cylinder { radius, .. } => (*radius, 0.0),
        Surface::Cone {
            radius, semi_angle, ..
        } => (*radius, chipwise_trig::sin(*semi_angle)),
        _ => return None,
    };

    let planar = matches!(surface, Surface::Plane { .. });
    let mesh_edges: BTreeSet<_> = if planar {
        mesh.triangles
            .iter()
            .flat_map(|&[a, b, c]| [ordered(a, b), ordered(b, c), ordered(c, a)])
            .collect()
    } else {
        BTreeSet::new()
    };
    let mut trim: f64 = 0.0;
    let mut edges = BTreeSet::new();
    let mut seams = BTreeSet::new();
    for &(edge_id, _) in face.loops.iter().flat_map(|wire| &wire.edges) {
        let edge = model.edges.get(edge_id)?;
        if planar {
            trim = trim.max(plane_trim_bound(
                edge,
                edge_id,
                mesh,
                &mesh_edges,
                roundoff,
            )?);
        } else {
            if !isoparametric(surface, edge, roundoff) {
                return None;
            }
            if !edges.insert(edge_id) {
                seams.insert(edge_id);
            }
        }
    }

    let lift = mesh
        .points
        .iter()
        .zip(&mesh.uv)
        .map(|(&point, &(u, v))| geom::dist(point, surface.value(u, v)))
        .try_fold(0.0_f64, |old, error| {
            error.is_finite().then_some(old.max(error))
        })?;
    if planar {
        return Some(trim + lift + roundoff);
    }

    // Taylor's theorem around the barycentric mean. For U span d and
    // rho span s, Var(U) <= d²/4 and E|dU*dRho| <= d*s/4. The derivative
    // in the straight direction is constant in V, so only these two
    // terms remain. This bounds every point, including the chord seams.
    let mut curve: f64 = 0.0;
    for triangle in &mesh.triangles {
        let [a, b, c] = *triangle;
        let du = angular_span(mesh, [a, b, c], model, &seams, roundoff)?;
        let radii = [a, b, c].map(|index| rho0 + slope * mesh.uv[index].1);
        if radii
            .iter()
            .any(|&value| !value.is_finite() || value < -roundoff)
        {
            return None;
        }
        let low = radii.into_iter().fold(f64::INFINITY, f64::min);
        let high = radii.into_iter().fold(f64::NEG_INFINITY, f64::max);
        curve = curve.max(high.abs().max(low.abs()) * du * du / 8.0 + (high - low) * du / 4.0);
    }
    Some(trim + lift + curve + 4.0 * roundoff)
}

fn ordered(a: usize, b: usize) -> [usize; 2] {
    [a.min(b), a.max(b)]
}

fn angular_span(
    mesh: &FaceMesh,
    triangle: [usize; 3],
    model: &Part,
    seams: &BTreeSet<usize>,
    roundoff: f64,
) -> Option<f64> {
    let mut angles = triangle.map(|index| mesh.uv[index].0);
    let span = |a: [f64; 3]| {
        a.into_iter().fold(f64::NEG_INFINITY, f64::max)
            - a.into_iter().fold(f64::INFINITY, f64::min)
    };
    if span(angles) < PI {
        return Some(span(angles));
    }

    // Shared vertices keep the UV of their first use. A stored angular
    // jump may be a welded seam. Only rebucket the documented seam uses.
    let is_seam = triangle.map(|index| match mesh.boundary[index] {
        Some(BoundaryPoint::Edge { edge, .. }) => seams.contains(&edge),
        Some(BoundaryPoint::Vertex(_)) => {
            let point = mesh.points[index];
            seams.iter().any(|&i| {
                let edge = &model.edges[i];
                geom::dist(edge.start, point).min(geom::dist(edge.end, point)) <= roundoff
            })
        }
        None => false,
    });
    let reference = angles
        .into_iter()
        .zip(is_seam)
        .find_map(|(a, seam)| (!seam).then_some(a))?;
    for (angle, seam) in angles.iter_mut().zip(is_seam) {
        if seam {
            *angle = reference + (*angle - reference + PI).rem_euclid(TAU) - PI;
        }
    }
    let width = span(angles);
    (width < PI).then_some(width)
}

fn plane_trim_bound(
    edge: &Edge,
    edge_id: usize,
    mesh: &FaceMesh,
    mesh_edges: &BTreeSet<[usize; 2]>,
    roundoff: f64,
) -> Option<f64> {
    let curve = &edge.curve;
    let curvature = match curve {
        Curve::Line { .. } => 0.0,
        Curve::Circle { radius, .. } => *radius,
        Curve::Ellipse { major, minor, .. } => major.max(*minor),
        _ => return None,
    };
    let (lo, hi) = edge_interval(
        curve,
        edge.start,
        edge.end,
        edge.same_sense,
        edge.vertices.0 == edge.vertices.1,
    );
    let endpoint = |point| {
        mesh.points
            .iter()
            .position(|&p| geom::dist(p, point) <= roundoff)
    };
    let first = endpoint(edge.start)?;
    let last = endpoint(edge.end)?;
    let mut samples: Vec<_> = mesh
        .boundary
        .iter()
        .enumerate()
        .filter_map(|(vertex, &id)| match id {
            Some(BoundaryPoint::Edge { edge, index }) if edge == edge_id => Some((index, vertex)),
            _ => None,
        })
        .collect();
    samples.sort_unstable_by_key(|(index, _)| *index);
    let direction = (hi - lo).signum();
    let span = (hi - lo).abs();
    let mut previous = 0.0;
    let mut previous_vertex = first;
    let mut max_gap = 0.0_f64;
    let mut deviation =
        geom::dist(curve.value(lo), edge.start).max(geom::dist(curve.value(hi), edge.end));
    for (_, vertex) in samples {
        let point = mesh.points[vertex];
        let parameter = curve.parameter(point);
        let progress = direction * (parameter - lo);
        let progress = if curvature == 0.0 {
            progress
        } else {
            progress.rem_euclid(TAU)
        };
        if !mesh_edges.contains(&ordered(previous_vertex, vertex))
            || progress < previous
            || progress > span + roundoff
            || !progress.is_finite()
        {
            return None;
        }
        deviation = deviation.max(geom::dist(curve.value(parameter), point));
        max_gap = max_gap.max(progress - previous);
        previous = progress;
        previous_vertex = vertex;
    }
    if !mesh_edges.contains(&ordered(previous_vertex, last)) {
        return None;
    }
    max_gap = max_gap.max(span - previous);
    // Max ||X''|| = radius or major semiaxis. Maximum linear
    // interpolation error on an interval of width h is M*h²/8.
    Some(deviation + curvature * max_gap * max_gap / 8.0)
}

fn isoparametric(surface: &Surface, edge: &Edge, roundoff: f64) -> bool {
    let frame: &Frame = match surface {
        Surface::Cylinder { frame, .. } | Surface::Cone { frame, .. } => frame,
        _ => return false,
    };
    let radial = |p| {
        let p = frame.to_local(p);
        (
            chipwise_trig::hypot(p[0], p[1]),
            chipwise_trig::atan2(p[1], p[0]),
        )
    };
    let on_surface = |p| {
        surface
            .parameters(p, None)
            .is_some_and(|(u, v)| geom::dist(surface.value(u, v), p) <= roundoff)
    };
    let on_edge = |p| geom::dist(edge.curve.value(edge.curve.parameter(p)), p) <= roundoff;
    if ![edge.start, edge.end]
        .into_iter()
        .all(|p| on_surface(p) && on_edge(p))
    {
        return false;
    }
    match &edge.curve {
        Curve::Circle { frame: rim, radius } => {
            let [x, y, z] = frame.to_local(rim.origin);
            let perpendicular = geom::norm(geom::cross(rim.z, frame.z)) * radius;
            let perimeter = frame.to_world([*radius, 0.0, z]);
            chipwise_trig::hypot(x, y) + perpendicular <= roundoff && on_surface(perimeter)
        }
        Curve::Line { .. } => {
            // A line through two nonsingular stations on the same generator
            // has a constant azimuth. An endpoint may collapse to the apex.
            let (r0, a0) = radial(edge.start);
            let (r1, a1) = radial(edge.end);
            let delta = (a1 - a0 + PI).rem_euclid(TAU) - PI;
            r0.min(r1) <= roundoff || r0.max(r1) * delta.abs() <= roundoff
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use crate::analyse_step;

    #[test]
    fn roughing_projects_analytic_walls_but_keeps_uncertain_faces_on_the_ordinary_mesh() {
        let island = analyse_step(include_bytes!(
            "../../../cam/fixtures/coupons/boss-wall-pocket.step"
        ))
        .unwrap();
        let (mesh, bound) = island
            .roughing_projection_mesh()
            .expect("supported trimmed shell");
        let ordinary = island.model.as_ref().unwrap().prepared_mesh(false).unwrap();
        assert_eq!(mesh.faces(), ordinary.faces());
        assert!(mesh.is_closed());
        assert!(mesh.triangles().len() > ordinary.triangles().len());
        assert!(bound.is_finite() && bound > 0.0 && bound < 0.01);
        let (again, same_bound) = island.roughing_projection_mesh().unwrap();
        assert!(std::ptr::eq(mesh, again));
        assert_eq!(bound, same_bound);

        let freeform =
            analyse_step(include_bytes!("../../../cam/fixtures/coupons/trough.step")).unwrap();
        assert!(freeform.roughing_projection_mesh().is_none());
    }

    #[test]
    fn a_finer_import_limits_derived_projection_deflection() {
        let bytes = include_bytes!("../../../cam/fixtures/coupons/boss-wall-pocket.step");
        let default = analyse_step(bytes).unwrap();
        let fine = crate::analyse_step_with_mesh_limit(bytes, 0.0005).unwrap();
        let (ordinary, ordinary_error) = default.roughing_projection_mesh().unwrap();
        let (refined, refined_error) = fine.roughing_projection_mesh().unwrap();
        assert!(refined.triangles().len() > ordinary.triangles().len());
        assert!(refined_error < ordinary_error);
        // The chamfer mesh is built directly at the admitted import deflection.
        assert_eq!(
            refined.vertices(),
            fine.chamfer_mesh_at(f64::INFINITY).unwrap().vertices()
        );
        assert_eq!(
            refined.triangles(),
            fine.chamfer_mesh_at(f64::INFINITY).unwrap().triangles()
        );
    }

    #[test]
    fn projection_preserves_body_selection_and_document_placement() {
        const BODIES: &[u8] = include_bytes!("../../../cam/fixtures/coupons/bodies.step");
        let part = analyse_step(BODIES).unwrap();
        let selection = crate::bodies::BodySelection {
            part: Some("0.0".into()),
            ..Default::default()
        };
        let selected = crate::bodies::machined(&part, &selection).unwrap().unwrap();
        // Restricting a product shares the source but never a mesh that
        // includes other bodies. Exercise both independent consumers.
        let source = part.step_source().unwrap().geometry().unwrap();
        assert!(std::ptr::eq(
            source,
            selected.step_source().unwrap().geometry().unwrap()
        ));
        let chamfer = selected.chamfer_mesh_at(f64::INFINITY).unwrap();
        let (mesh, _) = selected.roughing_projection_mesh().expect("selected plate");
        let ordinary = selected
            .model
            .as_ref()
            .unwrap()
            .prepared_mesh(false)
            .unwrap();
        assert!(!std::ptr::eq(&*chamfer, mesh));
        for face in ordinary.faces() {
            for derived in [mesh, &chamfer] {
                assert_eq!(
                    ordinary.face_triangle_ranges(face.id).is_empty(),
                    derived.face_triangle_ranges(face.id).is_empty(),
                );
            }
        }

        const ASSEMBLY: &str = include_str!("../../../cam/fixtures/coupons/one-part-assembly.step");
        let placed = analyse_step(
            ASSEMBLY
                .replace(
                    "#16 = CARTESIAN_POINT('',(0.,0.,0.))",
                    "#16 = CARTESIAN_POINT('',(1.,2.,3.))",
                )
                .as_bytes(),
        )
        .unwrap();
        let (mesh, _) = placed.roughing_projection_mesh().expect("placed plate");
        let bounds = mesh.bounds();
        assert_eq!(bounds.min.to_array(), placed.bbox.min);
        assert_eq!(bounds.max.to_array(), placed.bbox.max);
        assert_ne!(placed.bbox, analyse_step(ASSEMBLY.as_bytes()).unwrap().bbox);
    }
}
