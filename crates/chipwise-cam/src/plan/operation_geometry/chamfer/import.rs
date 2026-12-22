use serde_json::json;
use std::collections::BTreeMap;

use haecceity::{
    Part,
    geom::{Curve, Surface},
    sampling::edge_interval,
};
use serde::{Deserialize, Serialize};
use specify_core::part::LoadedPart;

use crate::geometry_identity::ImportedEntity;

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

// A cylinder's parametric rectangle may use the same longitudinal seam twice
// in opposite directions. Cancel those uses and recover all physical
// cycles including ports crossed by the seam. Other missing edges must
// refuse the whole face, including any holes.
fn display_wires(
    uses: &[(usize, bool)],
    ids: &[Vec<usize>],
    part: &Part,
    surface: &Surface,
) -> Option<(Vec<Vec<(usize, bool)>>, usize)> {
    let display = |&(native, forward): &(usize, bool)| {
        let [display] = ids.get(native)?.as_slice() else {
            return None;
        };
        Some((*display, forward))
    };
    if uses.is_empty() {
        return None;
    }
    if !matches!(surface, Surface::Cylinder { .. })
        || uses
            .iter()
            .all(|(id, _)| ids.get(*id).is_some_and(|v| v.len() == 1))
    {
        return Some((vec![uses.iter().map(display).collect::<Option<_>>()?], 1));
    }
    let mut counts = BTreeMap::<usize, [usize; 2]>::new();
    for &(native, forward) in uses {
        counts.entry(native).or_default()[usize::from(forward)] += 1;
    }
    let seam =
        |native: usize| counts[&native] == [1, 1] && ids.get(native).is_some_and(Vec::is_empty);
    let (native, outer) = crate::region::cylinder_wires(
        part,
        surface,
        uses.iter().copied().filter(|(id, _)| !seam(*id)),
    )?;
    let wires = native
        .iter()
        .map(|wire| wire.iter().map(display).collect::<Option<Vec<_>>>())
        .collect::<Option<_>>()?;
    Some((wires, outer))
}

/// Preserve display edge IDs while capturing the actual B-rep curve and its
/// incident faces, before any setup transforms or mesh-based recognition.
pub(crate) fn edge_data(loaded: &LoadedPart, mesh: &mut Value) -> Vec<Option<ImportedEntity>> {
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
    // A native edge must map to exactly one display ID before it can be picked.
    let mut display_ids = vec![Vec::new(); part.edges.len()];
    let mut face_ids = Vec::new();
    let mut entities = Vec::new();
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
            let shown: Vec<_> = coords.chunks_exact(3).map(point).collect::<Option<_>>()?;
            let samples =
                |i: usize| -> Vec<_> { part.edges[i].samples.iter().copied().map(key).collect() };
            let along: Vec<_> = candidates
                .iter()
                .copied()
                .filter(|&i| {
                    let samples = samples(i);
                    let mut ordered = samples.iter();
                    shown.iter().all(|p| ordered.any(|q| q == p))
                })
                .collect();
            // A straight edge and an arc can share their ends, as a wall's
            // chord and arc on a round bar do, and the line's two points lie
            // on the arc's samples too: then the edge whose samples all lie
            // on the display polyline is the one shown.
            let exact = || -> Vec<_> {
                along
                    .iter()
                    .copied()
                    .filter(|&i| samples(i).iter().all(|q| shown.contains(q)))
                    .collect()
            };
            // Coincident curves on different solids cannot be distinguished by their samples.
            match along.as_slice() {
                [i] => Some(*i),
                [] => None,
                _ => match exact().as_slice() {
                    [i] => Some(*i),
                    _ => None,
                },
            }
        };
        let id = lookup();
        if let Some(native) = id {
            display_ids[native].push(vertices.len());
        }
        entities.push(
            id.and_then(|index| part.edge_source(index))
                .map(ImportedEntity::from),
        );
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
    // Retain the native trim grouping, including inner wires. Reconstructing a
    // face from selectable edges alone could silently drop an unresolved island.
    let (face_wires, outer_wire_counts): (Vec<_>, Vec<_>) = part
        .faces
        .iter()
        .enumerate()
        .map(|(id, face)| -> Option<_> {
            let outer = match face.loops.len() {
                0 => return None,
                1 => 0,
                _ => part.outer_loop(id)?,
            };
            let resolve =
                |i: usize| display_wires(&face.loops[i].edges, &display_ids, part, &face.surface);
            let (mut wires, outer_count) = resolve(outer)?;
            for i in (0..face.loops.len()).filter(|&i| i != outer) {
                wires.extend(resolve(i)?.0);
            }
            Some((wires, outer_count))
        })
        .map(|entry| match entry {
            Some((wires, count)) => (Some(wires), Some(count)),
            None => (None, None),
        })
        .unzip();
    mesh["face_wires"] = json!(face_wires);
    mesh["face_outer_wire_counts"] = json!(outer_wire_counts);
    // A split toroidal fillet can have disjoint trims on the same surface.
    // Retain the torus geometry for grouping such trims in the picker.
    mesh["face_tori"] = json!(
        part.faces
            .iter()
            .map(|face| match &face.surface {
                Surface::Torus {
                    frame,
                    major,
                    minor,
                } => {
                    let mut axis = frame.z;
                    if axis
                        .iter()
                        .find(|v| v.abs() > 1e-8)
                        .is_some_and(|v| *v < 0.0)
                    {
                        axis = scale(axis, -1.0);
                    }
                    Some(
                        frame
                            .origin
                            .into_iter()
                            .chain(axis)
                            .chain([*major, *minor])
                            .map(|v| (v * 1e6).round() as i64)
                            .collect::<Vec<_>>(),
                    )
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    );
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
    entities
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
    fn a_port_through_the_parameter_seam_is_a_single_physical_inner_wire() {
        // The parametric boundary visits each seam piece twice. Removing
        // them leaves two whole rims and two half ports. The directed
        // vertices close the latter into one hole, never two open chains.
        let surface = Surface::Cylinder {
            frame: Frame {
                origin: [0.; 3],
                x: [1., 0., 0.],
                y: [0., 1., 0.],
                z: [0., 0., 1.],
            },
            radius: 1.,
        };
        let vertices = [
            [1., 0., 0.],
            [0., 1., 0.],
            [-1., 0., 0.],
            [0., -1., 0.],
            [1., 0., 9.],
            [0., 1., 9.],
            [-1., 0., 9.],
            [0., -1., 9.],
            [1., 0., 3.],
            [0.8, 0.6, 4.],
            [1., 0., 5.],
            [0.8, -0.6, 4.],
        ];
        let pairs = [
            (0, 1),
            (1, 2),
            (2, 3),
            (3, 0),
            (4, 7),
            (7, 6),
            (6, 5),
            (5, 4),
            (8, 9),
            (9, 10),
            (10, 11),
            (11, 8),
            (0, 8),
            (10, 4),
        ];
        let edges = pairs
            .into_iter()
            .map(|(a, b)| {
                let (start, end) = (vertices[a], vertices[b]);
                Edge {
                    curve: Curve::Line {
                        origin: start,
                        dir: unit(add(end, scale(start, -1.))).unwrap(),
                    },
                    start,
                    end,
                    vertices: (a, b),
                    same_sense: true,
                    samples: vec![start, end],
                }
            })
            .collect();
        let part = Part::new(Vec::new(), edges, Vec::new());
        let mut ids: Vec<_> = (0..14)
            .map(|i| if i < 12 { vec![i] } else { Vec::new() })
            .collect();
        let mut uses = [0, 1, 2, 3, 12, 8, 9, 13, 4, 5, 6, 7]
            .map(|i| (i, true))
            .to_vec();
        uses.extend([(13, false), (10, true), (11, true), (12, false)]);
        for _ in 0..2 {
            let (wires, outer) = display_wires(&uses, &ids, &part, &surface).unwrap();
            assert_eq!((outer, wires.len()), (2, 3));
            assert_eq!(
                wires[2]
                    .iter()
                    .map(|w| w.0)
                    .collect::<std::collections::BTreeSet<_>>(),
                [8, 9, 10, 11].into_iter().collect()
            );
            uses.reverse();
            for edge in &mut uses {
                edge.1 = !edge.1;
            }
        }
        ids[8].clear();
        assert!(display_wires(&uses, &ids, &part, &surface).is_none());
    }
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

    /// A flat between two end walls on a round bar: each wall's chord along
    /// the flat and its arc on the bar share their ends. Every face keeps its
    /// trimming loop: the flat four edges, each wall a line and an arc (#222).
    #[test]
    fn a_walled_flat_on_a_round_bar_keeps_its_trimming_loops() {
        let part = crate::analyse_step(include_bytes!(
            "../../../../../../cam/fixtures/coupons/bar-flat-walled.step"
        ))
        .unwrap();
        let wires = part.mesh["face_wires"].as_array().unwrap();
        assert_eq!(wires.len(), 6);
        for (face, wire) in wires.iter().enumerate() {
            assert!(wire.is_array(), "face {face}: {wire}");
        }
        let edges = |face: usize| wires[face][0].as_array().unwrap().len();
        assert_eq!([edges(3), edges(4), edges(5)], [2, 4, 2]);
    }
}
