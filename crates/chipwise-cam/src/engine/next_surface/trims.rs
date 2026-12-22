//! Bind the actual oriented drive boundary to the placed product. A mesh
//! chord never chooses its mate by proximity. It must be part of one full
//! ordered partition of the very edge shared by those two face occurrences.
use crate::{
    Part,
    region::{Source, Span},
};
use chipwise_camcore::select::{ContactDomain, TrimChord};
use chipwise_geom::{FaceId, Point3, TriMesh};
use haecceity::{brep::Edge, geom::Curve, sampling::edge_interval};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn build(
    part: &Part,
    mesh: &TriMesh,
    physical: usize,
    stopped: impl Fn() -> bool,
) -> Result<ContactDomain, String> {
    if part.model.is_none() {
        return Ok(ContactDomain::MESH);
    }
    let source = Source::new(part)?;
    let mut chords = Vec::new();
    let mut unknown = BTreeSet::new();
    let mut partitions: BTreeMap<(FaceId, usize), Vec<[f64; 2]>> = BTreeMap::new();
    let mut by_face = BTreeMap::new();
    for face in mesh.faces() {
        let id = face.id;
        if mesh.face_triangle_ranges(id).is_empty() {
            continue;
        }
        if stopped() {
            return Err(crate::PLAN_CANCELED.into());
        }
        let Ok(uses) = source.uses(id) else {
            unknown.insert(id);
            continue;
        };
        let mut edges = Vec::new();
        for &span in uses {
            let Ok(mate) = source.mate(span) else {
                unknown.insert(id);
                continue;
            };
            // Self-paired parametric seams lie inside one real face.
            if mate.is_some_and(|other| other.face == id) {
                continue;
            }
            let edge = source.edge(span);
            let (a, b) = edge_interval(
                &edge.curve,
                edge.start,
                edge.end,
                edge.same_sense,
                edge.is_closed(),
            );
            if !a.is_finite() || !b.is_finite() || a == b {
                unknown.insert(id);
                continue;
            }
            partitions.insert((id, span.edge), Vec::new());
            edges.push(Binding {
                span,
                mate: mate.map(|m| m.face),
                edge,
                range: if span.forward { [a, b] } else { [b, a] },
            });
        }
        by_face.insert(id, edges);
    }
    for (index, edge) in mesh.edge_adjacency().into_iter().enumerate() {
        if index % 1024 == 0 && stopped() {
            return Err(crate::PLAN_CANCELED.into());
        }
        let mut uses = edge
            .uses
            .iter()
            .filter(|u| (u.triangle as usize) < physical);
        let Some(a) = uses.next() else { continue };
        let b = uses.next();
        let id = |tri: u32| mesh.face_of()[tri as usize];
        let first = id(a.triangle);
        if uses.next().is_some() || b.is_some_and(|b| a.forward == b.forward) {
            unknown.extend(edge.uses.iter().map(|u| id(u.triangle)));
            continue;
        }
        if b.is_some_and(|b| id(b.triangle) == first) {
            continue;
        }
        let [u, v] = edge.vertices;
        for (side, other) in [(a, b)].into_iter().chain(b.map(|b| (b, Some(a)))) {
            let face = id(side.triangle);
            let other = other.map(|o| id(o.triangle));
            let Some(bindings) = by_face.get(&face) else {
                continue;
            };
            let vertices = if side.forward { [u, v] } else { [v, u] };
            let ends = vertices.map(|i| mesh.vertices()[i as usize]);
            let mut matches = bindings
                .iter()
                .filter(|e| e.mate == other)
                .filter_map(|binding| binding.subrange(ends).map(|(r, d)| (binding, r, d)));
            let Some((binding, range, deviation)) = matches.next() else {
                unknown.insert(face);
                continue;
            };
            if matches.next().is_some() {
                unknown.insert(face);
                continue;
            }
            let key = binding.span.edge;
            partitions.get_mut(&(face, key)).unwrap().push(range);
            let extended = edge
                .uses
                .iter()
                .any(|e| (e.triangle as usize) >= physical && e.forward != side.forward);
            let planar_circle = match (&source.face(face)?.surface, &binding.edge.curve) {
                (
                    haecceity::geom::Surface::Plane { frame: plane },
                    Curve::Circle { frame, radius },
                ) if Point3::from_array(plane.z)
                    .cross(Point3::from_array(frame.z))
                    .length()
                    < 1e-12
                    && (Point3::from_array(frame.origin) - Point3::from_array(plane.origin))
                        .dot(Point3::from_array(plane.z))
                        .abs()
                        < 1e-12 =>
                {
                    Some((Point3::from_array(frame.origin), *radius))
                }
                _ => None,
            };
            chords.push(TrimChord {
                face,
                vertices,
                planar_circle,
                edge: key,
                mate: other,
                normal: mesh
                    .triangle_normal(side.triangle)
                    .ok_or("Degenerate trim facet.")?,
                deviation: if extended { 0. } else { deviation },
            });
        }
    }
    for ((face, _), mut parts) in partitions {
        parts.sort_unstable_by(|a, b| a[0].total_cmp(&b[0]));
        let mut at = 0.;
        for [a, b] in parts {
            if a != at || b <= a {
                unknown.insert(face);
                break;
            }
            at = b;
        }
        if at != 1. {
            unknown.insert(face);
        }
    }
    Ok(ContactDomain::placed(physical, chords, unknown))
}

struct Binding<'a> {
    span: Span,
    mate: Option<FaceId>,
    edge: &'a Edge,
    range: [f64; 2],
}

impl Binding<'_> {
    fn subrange(&self, ends: [Point3; 2]) -> Option<([f64; 2], f64)> {
        let [from, to] = self.range;
        let curve = &self.edge.curve;
        let period = curve.period();
        let mut range = [0.; 2];
        let mut mismatch = 0_f64;
        for (i, p) in ends.into_iter().enumerate() {
            let mut t = curve.parameter(p.to_array());
            if let Some(turn) = period {
                // A full circle has a double-valued endpoint. Choose 0 on
                // departure, 1 on arrival, in this occurrence's own sense.
                let middle = from.midpoint(to);
                t += ((middle - t) / turn).round() * turn;
                if self.edge.is_closed() && ((t - self.range[i]) / turn).abs() > 1. - 1e-10 {
                    t = self.range[i];
                }
            }
            let fraction = (t - from) / (to - from);
            range[i] = if fraction.abs() < 1e-10 {
                0.
            } else if (fraction - 1.).abs() < 1e-10 {
                1.
            } else {
                fraction
            };
            if !(0.0..=1.0).contains(&range[i]) {
                return None;
            }
            let q = Point3::from_array(curve.value(from + (to - from) * range[i]));
            let error = q.distance(p);
            if !error.is_finite() || error > 1e-6 {
                return None;
            }
            if error > 128. * f64::EPSILON * p.abs().max_element().max(1.) {
                mismatch = mismatch.max(error)
            }
        }
        if range[0] >= range[1] {
            return None;
        }
        let delta = (to - from) * (range[1] - range[0]);
        // Linear interpolation error is bounded by max |C''| dt²/8.
        // A B-spline uses the positive rational control hull bound below.
        let deviation = match curve {
            Curve::Line { .. } => 0.,
            Curve::Circle { radius, .. } => radius * delta.powi(2) / 8.,
            Curve::Ellipse { major, minor, .. } => major.max(*minor) * delta.powi(2) / 8.,
            Curve::Nurbs(n) => spline_bound(n, delta.abs(), ends[0])?,
        };
        Some((range, deviation + mismatch))
    }
}

// For C=P/w, |C'| <= (max|P'|+max|C| max|w'|)/min w.
// Bound the homogeneous derivative by its B-spline control polygon.
// The distance to the chord at fraction t is <= 2t(1-t) |dt| max|C'|.
// A discontinuous knot vector or non-positive weight supplies no bound.
fn spline_bound(n: &haecceity::nurbs::NurbsCurve, dt: f64, origin: Point3) -> Option<f64> {
    let q = n.degree();
    let knots = n.knots();
    let weights = n.weights();
    let control = n.control_points();
    let mut min = f64::INFINITY;
    let (mut extent, mut dp, mut dw) = (0_f64, 0_f64, 0_f64);
    let mut second = (q > 1 && !n.is_closed()).then_some((0_f64, 0_f64));
    let mut previous = (Point3::ZERO, 0.);
    for (i, &p) in control.iter().enumerate() {
        let v = Point3::from_array(p) - origin;
        let w = weights[i];
        if w <= 0. || !w.is_finite() {
            return None;
        }
        min = min.min(w);
        extent = extent.max(v.length());
        if i > 0 {
            let width = knots[i + q] - knots[i];
            if width <= 0. {
                return None;
            }
            let scale = q as f64 / width;
            let u = Point3::from_array(control[i - 1]) - origin;
            let derivative = (
                (v * w - u * weights[i - 1]) * scale,
                (w - weights[i - 1]) * scale,
            );
            dp = dp.max(derivative.0.length());
            dw = dw.max(derivative.1.abs());
            if i > 1
                && let Some((x, y)) = second
            {
                let width = knots[i + q - 1] - knots[i];
                second = (width > 0.).then(|| {
                    let scale = (q - 1) as f64 / width;
                    (
                        x.max(derivative.0.distance(previous.0) * scale),
                        y.max((derivative.1 - previous.1).abs() * scale),
                    )
                });
            }
            previous = derivative;
        }
    }
    let speed = (dp + extent * dw) / min;
    let first = 0.5 * dt * speed;
    // If the derivative is continuous, w C'' = P'' - 2 w' C' - w'' C.
    // This also recognizes straight high-degree trim encodings without
    // inferring a line from a few probes.
    if let Some((ddp, ddw)) = second {
        let acceleration = (ddp + 2. * speed * dw + extent * ddw) / min;
        return Some(first.min(acceleration * dt * dt / 8.));
    }
    let (lo, hi) = n.domain();
    let seam = if n.is_closed() {
        Point3::from_array(n.value(lo)).distance(Point3::from_array(n.value(hi)))
    } else {
        0.
    };
    Some(first + seam)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{analyse_step, analyse_step_with_mesh_limit, engine::environment::part_mesh};

    #[test]
    fn imported_drive_edges_partition_placed_trims() {
        for bytes in [
            include_bytes!("../../../../../cam/fixtures/coupons/dome.step").as_slice(),
            include_bytes!("../../../../../cam/fixtures/coupons/blind-hole.step"),
            include_bytes!("../../../../../cam/fixtures/coupons/saddle.step"),
            include_bytes!("../../../../../cam/fixtures/coupons/incline.step"),
        ] {
            for part in [
                analyse_step(bytes).unwrap(),
                analyse_step_with_mesh_limit(bytes, 0.002).unwrap(),
            ] {
                let mesh = part_mesh(&part).unwrap();
                let domain = build(&part, &mesh, mesh.triangles().len(), || false).unwrap();
                for face in mesh.faces() {
                    assert!(
                        domain.is_bound(face.id),
                        "unbound face {:?} of {}",
                        face.id,
                        part.sha256
                    );
                }
                assert!(build(&part, &mesh, mesh.triangles().len(), || true).is_err());
            }
        }
    }
}

#[cfg(test)]
mod saddle;

#[cfg(test)]
#[test]
fn a_reversed_placed_edge_transports_both_sides_but_a_duplicate_does_not() {
    use crate::{analyse_step, engine::environment::part_mesh};
    let step = include_str!("../../../../../cam/fixtures/coupons/saddle.step");
    let reversed = step
        .replace(
            "#17=EDGE_CURVE('',#10,#16,#15,.T.);",
            "#17=EDGE_CURVE('',#16,#10,#15,.F.);",
        )
        .replace(
            "#18=ORIENTED_EDGE('',*,*,#17,.T.);",
            "#18=ORIENTED_EDGE('',*,*,#17,.F.);",
        )
        .replace(
            "#51=ORIENTED_EDGE('',*,*,#17,.F.);",
            "#51=ORIENTED_EDGE('',*,*,#17,.T.);",
        );
    let detached = step.replace(
        "#51=ORIENTED_EDGE('',*,*,#17,.F.);",
        "#1001=EDGE_CURVE('',#10,#16,#15,.T.);\n#51=ORIENTED_EDGE('',*,*,#1001,.F.);",
    );
    assert_ne!(step, reversed);
    assert_ne!(step, detached);
    for (input, paired) in [(reversed, true), (detached, false)] {
        let part = analyse_step(input.as_bytes()).unwrap();
        let mesh = part_mesh(&part).unwrap();
        let domain = build(&part, &mesh, mesh.triangles().len(), || false).unwrap();
        assert_eq!(domain.is_bound(FaceId(0)), paired);
        assert_eq!(domain.is_bound(FaceId(1)), paired);
    }
}
