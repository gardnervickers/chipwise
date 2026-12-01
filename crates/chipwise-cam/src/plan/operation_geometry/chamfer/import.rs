use serde_json::json;
use std::collections::BTreeMap;

use haecceity::{
    Part,
    geom::{Curve, Surface},
    sampling::edge_interval,
};
use serde::{Deserialize, Serialize};
use specify_core::part::LoadedPart;

use super::{V3, Value, add, cross, dot, scale, unit};

#[derive(Deserialize, Serialize)]
pub(crate) struct EdgeGeometry {
    pub(super) start: V3,
    pub(super) end: V3,
    pub(super) circle: Option<Circle>,
    pub(super) sides: Vec<SharpSide>,
}

#[derive(Deserialize, Serialize)]
pub(super) struct Circle {
    pub center: V3,
    pub axis: V3,
    pub sweep: f64,
}

#[derive(Deserialize, Serialize)]
pub(super) struct SharpSide {
    pub top_normal: V3,
    pub wall: u64,
    pub wall_draft: f64,
    pub forward: bool,
}

/// Preserve display edge IDs while capturing the actual B-rep curve and its
/// incident faces, before any setup transforms or mesh-based recognition.
pub(crate) fn edge_data(loaded: &LoadedPart, mesh: &mut Value) {
    let part = &loaded.part;
    let incidence = part.edge_faces();
    // Use the display writer's decimal rounding, including ties. Rounding
    // after scaling by 10^4 alone can resolve an exact half to the other ID.
    let key = |point: V3| {
        point.map(|v| {
            let decimal = specify_core::pyfmt::round_half_even(v, specify_core::mesh::DECIMALS);
            (10_000. * decimal).round() as i64
        })
    };
    let mut by_endpoints = BTreeMap::<_, Vec<usize>>::new();
    for (i, edge) in part.edges.iter().enumerate() {
        if loaded.unresolved_edges.contains(&i)
            || part.unresolved_edges().contains(&i)
            || incidence[i].iter().any(|&face| {
                part.faces[face]
                    .loops
                    .iter()
                    .flat_map(|trim| &trim.edges)
                    .filter(|&&(edge, _)| edge == i)
                    .count()
                    >= 2
            })
        {
            continue;
        }
        if let Some((first, last)) = edge.samples.first().zip(edge.samples.last()) {
            by_endpoints
                .entry((key(*first), key(*last)))
                .or_default()
                .push(i);
        }
    }
    let mut face_ids = Vec::new();
    let mut vertices = Vec::new();
    let mut chamfers = Vec::new();
    let mut adjacent = vec![BTreeMap::<usize, Option<f64>>::new(); part.faces.len()];
    for polyline in mesh["edges"].as_array().into_iter().flatten() {
        let lookup = || {
            let coords = polyline.as_array()?;
            let point = |p: &[Value]| -> Option<_> {
                let [a, b, c] = p else {
                    return None;
                };
                Some(key([a.as_f64()?, b.as_f64()?, c.as_f64()?]))
            };
            let ends = (
                point(coords.first_chunk::<3>()?)?,
                point(coords.last_chunk::<3>()?)?,
            );
            let candidates = by_endpoints.get(&ends)?;
            let mut matches = candidates.iter().copied().filter(|&i| {
                let mut samples = part.edges[i].samples.iter().copied().map(key);
                coords
                    .chunks_exact(3)
                    .all(|p| point(p).is_some_and(|p| samples.any(|q| q == p)))
            });
            let i = matches.next()?;
            // Coincident curves on different solids cannot be distinguished by their samples.
            matches.next().is_none().then_some(i)
        };
        let id = lookup();
        vertices.push(id.map(|i| part.edges[i].vertices));
        face_ids.push(id.map(|i| incidence[i].as_slice()).unwrap_or_default());
        chamfers.push(id.and_then(|i| geometry(part, i, &incidence[i])));
    }
    // Consult native shared edges directly: display geometry omits seam and unresolved curves.
    for (i, faces) in incidence.iter().enumerate() {
        if let &[a, b] = faces.as_slice()
            && a != b
        {
            let angle =
                if loaded.unresolved_edges.contains(&i) || part.unresolved_edges().contains(&i) {
                    None
                } else {
                    shared_angle(part, i, a, b)
                };
            for (from, to) in [(a, b), (b, a)] {
                adjacent[from]
                    .entry(to)
                    .and_modify(|previous| {
                        *previous = previous.zip(angle).map(|(x, y)| x.max(y));
                    })
                    .or_insert(angle);
            }
        }
    }
    mesh["edge_face_ids"] = json!(face_ids);
    mesh["edge_vertices"] = json!(vertices);
    mesh["chamfer_edges"] = json!(chamfers);
    mesh["face_adjacency"] = json!(
        adjacent
            .into_iter()
            .map(|neighbors| {
                neighbors
                    .into_iter()
                    .filter_map(|(face, angle)| {
                        Some(json!({
                            "face": format!("face-{face}"), "angleDeg": angle?
                        }))
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
    );
}

// A face's principal axis is not its normal on a curved edge. Evaluate both
// outward surface normals at the same locations, with no orientation folding.
fn shared_angle(part: &Part, id: usize, a: usize, b: usize) -> Option<f64> {
    let edge = &part.edges[id];
    let (first, last) = edge_interval(
        &edge.curve,
        edge.start,
        edge.end,
        edge.same_sense,
        edge.is_closed(),
    );
    (0..=8).try_fold(0.0_f64, |maximum, sample| {
        let point = edge
            .curve
            .value(first + (last - first) * (sample as f64 / 8.));
        let cosine = dot(
            part.normal_at_point(a, point)?,
            part.normal_at_point(b, point)?,
        );
        cosine
            .is_finite()
            .then(|| maximum.max(cosine.clamp(-1., 1.).acos().to_degrees()))
    })
}

fn geometry(part: &Part, id: usize, incident: &[usize]) -> Option<EdgeGeometry> {
    let &[a, b] = incident else {
        return None;
    };
    let edge = &part.edges[id];
    let (first, last) = edge_interval(
        &edge.curve,
        edge.start,
        edge.end,
        edge.same_sense,
        edge.is_closed(),
    );
    let sweep = last - first;
    let middle = first.midpoint(last);
    let point = edge.curve.value(middle);
    let tangent = unit(scale(edge.curve.derivative(middle), sweep.signum())).ok()?;
    let circle = match &edge.curve {
        Curve::Line { .. } => None,
        Curve::Circle { frame, .. } => Some(Circle {
            center: frame.origin,
            axis: cross(frame.x, frame.y),
            sweep,
        }),
        _ => return None,
    };
    let sides = [(a, b), (b, a)]
        .into_iter()
        .filter_map(|(top, wall)| sharp_side(part, top, wall, point, tangent))
        .collect::<Vec<_>>();
    Some(EdgeGeometry {
        start: edge.curve.value(first),
        end: edge.curve.value(last),
        circle,
        sides,
    })
}

fn sharp_side(part: &Part, top: usize, wall: usize, point: V3, tangent: V3) -> Option<SharpSide> {
    let top_surface = &part.faces[top].surface;
    if !matches!(top_surface, Surface::Plane { .. }) {
        return None;
    }
    let top_normal = part.normal_at_point(top, point)?;
    match &part.faces[wall].surface {
        Surface::Plane { .. } => {}
        Surface::Cylinder { frame, .. } | Surface::Cone { frame, .. }
            if dot(frame.z, top_normal).abs() >= 1.0 - 1e-6 => {}
        _ => return None,
    }
    let wall_normal = part.normal_at_point(wall, point)?;
    let left = unit(cross(top_normal, tangent)).ok()?;
    let domain = part.domain(top)?;
    let inside = |offset| {
        let (u, v) = top_surface.parameters(add(point, scale(left, offset)), None)?;
        Some(domain.contains(u, v))
    };
    let step = (part.face_bounds(top).diagonal() * 1e-4).clamp(0.0001, 0.05);
    let forward = [step, step * 0.25, step * 4.0]
        .into_iter()
        .find_map(|step| match (inside(step), inside(-step)) {
            (Some(left), Some(right)) if left != right => Some(left),
            _ => None,
        })?;
    let inward = if forward { left } else { scale(left, -1.0) };
    // The top trim's interior enters the wall's material half-space at a
    // convex break. A one-degree dihedral threshold excludes tangencies and
    // near-coincident, opposite-facing faces.
    let outward_normal_component = -dot(inward, wall_normal);
    if outward_normal_component < 1_f64.to_radians().sin() {
        return None;
    }
    Some(SharpSide {
        top_normal,
        wall: wall as u64,
        wall_draft: dot(top_normal, wall_normal) / outward_normal_component,
        forward,
    })
}

#[cfg(test)]
mod tests {
    use haecceity::{
        brep::{Edge, Face, Loop},
        geom::Frame,
    };

    use super::*;

    #[test]
    fn convex_drafted_wall_is_recognized_and_concave_wall_is_rejected() {
        let corners = [[0., 0., 2.], [4., 0., 2.], [4., 4., 2.], [0., 4., 2.]];
        let make_part = |wall_side| {
            let frame = |z| Frame {
                origin: corners[0],
                x: [1., 0., 0.],
                y: cross(z, [1., 0., 0.]),
                z,
            };
            let edges = (0..corners.len())
                .map(|i| {
                    let j = (i + 1) % corners.len();
                    let [start, end] = [corners[i], corners[j]];
                    Edge {
                        curve: Curve::Line {
                            origin: start,
                            dir: unit(add(end, scale(start, -1.))).unwrap(),
                        },
                        start,
                        end,
                        vertices: (i, j),
                        same_sense: true,
                        samples: vec![start, end],
                    }
                })
                .collect();
            let face = |z, edges| Face {
                surface: Surface::Plane { frame: frame(z) },
                reversed: false,
                loops: vec![Loop {
                    edges,
                    vertex: None,
                }],
                solid: None,
                pcurves: vec![],
            };
            Part::new(
                vec![
                    face([0., 0., 1.], (0..4).map(|i| (i, true)).collect()),
                    face(unit([0., wall_side, 0.25]).unwrap(), vec![(0, false)]),
                ],
                edges,
                vec![],
            )
        };
        let convex = geometry(&make_part(-1.), 0, &[0, 1]).unwrap();
        let side = convex
            .sides
            .iter()
            .find(|side| side.wall == 1)
            .expect("the drafted wall forms a convex edge at the top trim");
        assert!(side.forward);
        assert!((side.wall_draft - 0.25).abs() < 1e-12);
        let concave = geometry(&make_part(1.), 0, &[0, 1]).unwrap();
        assert!(concave.sides.iter().all(|side| side.wall != 1));
    }
}
