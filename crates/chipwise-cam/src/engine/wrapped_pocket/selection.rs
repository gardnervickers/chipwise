//! Whole tangent end faces that an operator can add to a cylindrical floor.
//! This is a selection offer only. The planner still checks the authored
//! trims in the actual rotary frame and checks the selected cutter.
use super::{FLOOR_FACE_TOLERANCE_MM, cylinder};
use crate::Part;
use chipwise_geom::{Point3, Unit3, Vec3};
use chipwise_ops_rotary::wrapped::WrapFrame;
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;

// STEP edge samples are rounded to four decimal places in each coordinate.
// Two endpoints contribute up to sqrt(3) * 0.0001 mm of separation error.
pub(super) const TRIM_MM: f64 = 0.0002;

/// The two tangent end floors and the diameter of their flat end mill.
pub struct WrappedEnds {
    pub faces: [usize; 2],
    pub diameter_mm: f64,
}

struct Neighbour<'a> {
    id: usize,
    edge: usize,
    plane: &'a Value,
    normal: Unit3,
}

/// Match directly adjoining tangent ends, indexed by cylindrical floor.
/// Visit edge incidence once. Ambiguous sets never trigger a search over
/// combinations of faces.
pub fn wrapped_ends(part: &Part) -> BTreeMap<usize, WrappedEnds> {
    let records: BTreeMap<_, _> = part.analysis["faces"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|face| Some((face["id"].as_u64()? as usize, face)))
        .collect();
    let mut candidates = BTreeMap::<usize, Vec<Neighbour>>::new();
    let direction = |face: &Value| {
        Unit3::new(Vec3::from_array(
            <[f64; 3]>::deserialize(&face["direction"]).ok()?,
        ))
    };
    for (edge, owners) in part.mesh["edge_face_ids"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        let Ok([a, b]) = <[usize; 2]>::deserialize(owners) else {
            continue;
        };
        for (floor, id) in [(a, b), (b, a)] {
            if let (Some(face), Some(plane)) = (records.get(&floor), records.get(&id))
                && face["kind"] == "cylinder" && plane["kind"] == "plane"
                && let (Some(axis), Some(normal)) = (direction(face), direction(plane))
                // A tangent end faces radially. Ignore the axial side walls.
                && axis.get().dot(normal.get()).abs() <= 1e-6
            {
                candidates.entry(floor).or_default().push(Neighbour {
                    id,
                    edge,
                    plane,
                    normal,
                });
            }
        }
    }
    candidates
        .into_iter()
        .filter_map(|(id, neighbours)| {
            // Only the exterior wire can carry end pads. A wall of
            // an interior pocket may itself be a radial plane.
            let wires = part.face_chains(id).ok()?;
            let outer = wires.first()?;
            let neighbours: Vec<_> = neighbours
                .into_iter()
                .filter(|n| {
                    !wires[1..]
                        .iter()
                        .any(|w| w.edges.contains(&format!("edge-{}", n.edge)))
                })
                .collect();
            let [a, b] = neighbours.as_slice() else {
                return None;
            };
            if [a, b]
                .iter()
                .any(|n| !outer.edges.contains(&format!("edge-{}", n.edge)))
            {
                return None;
            }
            Some((id, match_ends(part, &wires, records[&id], a, b)?))
        })
        .collect()
}

fn path(part: &Part, face: usize, shared: &[usize]) -> Option<Vec<Point3>> {
    let [chain] = <[_; 1]>::try_from(part.face_chains(face).ok()?).ok()?;
    if shared
        .iter()
        .any(|e| !chain.edges.contains(&format!("edge-{e}")))
    {
        return None;
    }
    Some(
        part.resolve_chain(&chain)
            .ok()?
            .into_iter()
            .map(Point3::from_array)
            .collect(),
    )
}

fn match_ends(
    part: &Part,
    wires: &[crate::GeometryChain],
    floor: &Value,
    a: &Neighbour<'_>,
    b: &Neighbour<'_>,
) -> Option<WrappedEnds> {
    if a.id == b.id {
        return None;
    }
    let (origin, axis, radius) = cylinder(floor).ok()?;
    for end in [a, b] {
        // A clipped arc can still have samples on the circle. Check the
        // analytic half-disc area against the shared straight diameter.
        let [x, y, z, u, v, w] = <[f64; 6]>::deserialize(&part.mesh["edges"][end.edge]).ok()?;
        let (p, q) = (Point3::new(x, y, z), Point3::new(u, v, w));
        let radial = p.midpoint(q) - origin;
        let outward = Unit3::new(radial - axis.get() * radial.dot(axis.get()))?;
        let diameter = (8. * end.plane["area"].as_f64()? / std::f64::consts::PI).sqrt();
        if !diameter.is_finite()
            || end.normal.get().distance(outward.get()) * radius > TRIM_MM
            || (p.distance(q) - diameter).abs() > TRIM_MM
        {
            return None;
        }
    }
    let frame = WrapFrame::on_cylinder(origin, axis, radius, a.normal).ok()?;
    let face = floor["id"].as_u64()? as usize;
    let trims = wires
        .iter()
        .enumerate()
        .map(|(index, chain)| {
            if index != 0
                && let Some(path) = super::openings::source_trim(part, face, chain)
            {
                return Some(path);
            }
            Some(
                part.resolve_chain(chain)
                    .ok()?
                    .into_iter()
                    .map(Point3::from_array)
                    .collect::<Vec<_>>(),
            )
        })
        .collect::<Option<Vec<_>>>()?;
    let loops = [
        trims[0].clone(),
        path(part, a.id, &[a.edge])?,
        path(part, b.id, &[b.edge])?,
    ];
    let (groove, ends) = frame.rounded_slot(&loops, FLOOR_FACE_TOLERANCE_MM).ok()?;
    // The outside must still be a full rectangle. Validate every interior
    // wire on that same cylinder. Whether a cutter can cross it is a
    // separate material and fit decision made on the picked floor.
    let width = 2. * ends.cutter;
    let bounds = groove.region.bounds();
    // Area alone can miss a narrow, deep notch. Every segment must lie
    // on one of the rectangle's four sides, within edge sampling error.
    let [component] = groove.region.components() else {
        return None;
    };
    for edge in component.outer.segments() {
        let (p, q) = (edge.from(), edge.to());
        if ![bounds.min, bounds.max].iter().any(|side| {
            (p.x - side.x).abs().max((q.x - side.x).abs()) <= TRIM_MM
                || (p.y - side.y).abs().max((q.y - side.y).abs()) <= TRIM_MM
        }) {
            return None;
        }
    }
    let span = bounds.max - bounds.min;
    let rectangle = width * span.y;
    let area_error = TRIM_MM * (width + span.y);
    let area = floor["area"].as_f64()?;
    if trims.len() > 1 {
        let actual = frame.floor_loops(&trims, FLOOR_FACE_TOLERANCE_MM).ok()?;
        let [component] = actual.region.components() else {
            return None;
        };
        if component.holes.len() + 1 != trims.len() || !(0. < area && area < rectangle + area_error)
        {
            return None;
        }
    } else if (area - rectangle).abs() > area_error {
        return None;
    }
    if ends.overhang > TRIM_MM
        || (span.x - width).abs() > TRIM_MM
        || (groove.region.area() - rectangle).abs() > area_error
    {
        return None;
    }
    Some(WrappedEnds {
        faces: [a.id, b.id],
        diameter_mm: width,
    })
}
