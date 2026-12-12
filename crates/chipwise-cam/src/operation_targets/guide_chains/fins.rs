//! An explicitly selected floor can carry a row of raised fins. Only
//! accept the complete floor and matching parallel walls. The ordinary
//! slot planner still checks every pass, including travel past the ends.

use super::{SurfaceTargets, capsule, slot};
use crate::{GeometryChain, Operation};
use chipwise_geom::{Point2, Point3};
use serde_json::Value;

const EPS: f64 = 0.002;

pub(super) fn from_floor(
    operation: &Operation,
    surface: &SurfaceTargets<'_>,
    transform: &impl Fn([f64; 3]) -> [f64; 3],
) -> Option<Result<Vec<Value>, String>> {
    let picks = operation.targets.as_ref()?;
    if picks.chains.len() < 3 || picks.chains.iter().any(|c| !c.closed) {
        return None;
    }
    for param in [
        crate::spec::params::SLOT_WIDTH.key(),
        crate::spec::params::SLOT_START_END.key(),
        crate::spec::params::SLOT_FINISH_END.key(),
    ] {
        if operation.overrides.contains_key(param) {
            return None;
        }
    }
    let edges = |chains: &[GeometryChain]| {
        let mut ids: Vec<_> = chains
            .iter()
            .map(|c| {
                let mut ids = c.edges.clone();
                ids.sort();
                ids
            })
            .collect();
        ids.sort();
        ids
    };
    let mesh = &surface.part.mesh;
    let owners = |id: &str| {
        mesh["edge_face_ids"]
            .get(id.strip_prefix("edge-")?.parse::<usize>().ok()?)?
            .as_array()
    };
    let face = |id: usize| surface.part.analysis["faces"].get(id);
    let axis =
        Point3::from_array(serde_json::from_value(surface.setup["rotation"][2].clone()).ok()?);
    let axial = |f: &Value| {
        Some(Point3::from_array(serde_json::from_value(f["direction"].clone()).ok()?).dot(axis))
    };
    let height =
        |f: &Value| Some(transform(serde_json::from_value(f["centroid"].clone()).ok()?)[2]);
    let picked = edges(&picks.chains);
    let (floor, wires) = owners(picks.chains.first()?.edges.first()?)?
        .iter()
        .find_map(|id| {
            let index = id.as_u64()? as usize;
            let f = face(index)?;
            if f["kind"] != "plane" || axial(f)? < 0.999999 {
                return None;
            }
            let wires = surface.part.face_chains(index).ok()?;
            (edges(&wires) == picked).then_some((index, wires))
        })?;
    let z = height(face(floor)?)?;
    let mut fins = Vec::new();
    for (index, wire) in wires.iter().enumerate() {
        // Holes in the base descend from the picked floor. Every other
        // inner boundary must be the foot of a vertical rectangular fin.
        let walls = wire
            .edges
            .iter()
            .map(|edge| {
                let wall = owners(edge)?
                    .iter()
                    .find(|id| id.as_u64() != Some(floor as u64))?;
                let f = face(wall.as_u64()? as usize)?;
                Some((height(f)?, f))
            })
            .collect::<Option<Vec<_>>>()?;
        if walls.iter().all(|(h, _)| *h < z - EPS) {
            continue;
        }
        // A raised outside boundary closes the approach past the ends.
        if index == 0
            || !walls.iter().all(|(h, f)| {
                *h > z + EPS && f["kind"] == "plane" && axial(f).is_some_and(|v| v.abs() < 1e-6)
            })
        {
            return None;
        }
        let guide = surface.part.resolve_curve(wire).ok()?.in_frame(transform);
        let xy = |p: &[f64; 3]| Point2::new(p[0], p[1]);
        let lines = guide
            .points
            .windows(2)
            .map(|pair| (xy(&pair[0]), xy(&pair[1])))
            .collect::<Vec<_>>();
        fins.push(capsule::rectangular_slot(&lines)?);
    }
    let gaps = between_fins(&fins)?;
    Some(
        gaps.into_iter()
            .map(|(a, b, width)| {
                slot::straight(
                    operation,
                    surface.setup,
                    [a, b],
                    width,
                    ["open".into(), "open".into()],
                    z,
                )
            })
            .collect(),
    )
}

type Strip = (Point2, Point2, f64);

fn between_fins(fins: &[Strip]) -> Option<Vec<Strip>> {
    let &(a, b, thickness) = fins.first()?;
    let normal = ((b - a) / a.distance(b)).perp();
    let mut offsets = Vec::new();
    for &(p, q, w) in fins {
        let offset = (p - a).dot(normal);
        let on_line = |p: Point2, q: Point2| {
            p.distance(a + normal * offset) < EPS && q.distance(b + normal * offset) < EPS
        };
        if (w - thickness).abs() > EPS || !(on_line(p, q) || on_line(q, p)) {
            return None;
        }
        offsets.push(offset);
    }
    offsets.sort_by(f64::total_cmp);
    let pitch = offsets.get(1)? - offsets[0];
    let gap = pitch - thickness;
    if gap <= EPS || gap >= a.distance(b) {
        return None;
    }
    offsets
        .windows(2)
        .map(|pair| {
            let shift = normal * ((pair[0] + pair[1]) / 2.);
            ((pair[1] - pair[0] - pitch).abs() < EPS).then_some((
                a + shift,
                b + shift,
                pair[1] - pair[0] - thickness,
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matching_parallel_fins_supply_only_the_internal_gaps() {
        let fin = |y| (Point2::new(-22., y), Point2::new(22., y), 2.);
        let mut fins: Vec<_> = (0..10).map(|i| fin(i as f64 * 5.)).collect();
        let (a, b, w) = fins[4];
        fins[4] = (b, a, w);
        fins.swap(3, 5);
        let gaps = between_fins(&fins).unwrap();
        assert_eq!(gaps.len(), 9);
        for (i, (a, b, w)) in gaps.into_iter().enumerate() {
            let (p, q, _) = fin(i as f64 * 5. + 2.5);
            assert_eq!((a, b, w), (p, q, 3.));
        }
        fins[4] = fin(21.);
        assert!(between_fins(&fins).is_none());
        fins[4] = (a, Point2::new(22., 22.), w);
        assert!(between_fins(&fins).is_none());
    }

    /// Two 2 mm ribs, each 6 mm long, 3 mm apart on one open base.
    #[test]
    fn a_common_floor_needs_both_fins_and_an_open_base() {
        use crate::{OperationTargets, Part, spec::OpKind};
        use serde_json::json;
        let mut faces = vec![json!({"id":0,"kind":"plane","direction":[0,0,1],"centroid":[0,0,3]})];
        let mut edges = Vec::new();
        let mut vertices = Vec::new();
        let mut owners = Vec::new();
        let mut wires = Vec::new();
        for (half, lower, upper, height) in
            [(5., -5., 5., 1.), (3., -3.5, -1.5, 4.), (3., 1.5, 3.5, 4.)]
        {
            let corners = [[-half, lower], [half, lower], [half, upper], [-half, upper]];
            let base = edges.len();
            for (i, [x, y]) in corners.into_iter().enumerate() {
                let j = (i + 1) % 4;
                let [u, v] = corners[j];
                edges.push([x, y, 3., u, v, 3.]);
                vertices.push([base + i, base + j]);
                owners.push([0, faces.len()]);
                let normal = if i % 2 == 0 { [0, 1, 0] } else { [1, 0, 0] };
                faces.push(json!({"id":faces.len(),"kind":"plane","direction":normal,"centroid":[(x+u)/2.,(y+v)/2.,height]}));
            }
            wires.push(
                (base..base + 4)
                    .map(|edge| (edge, true))
                    .collect::<Vec<_>>(),
            );
        }
        let mut part = Part {
            chamfer_surface: None,
            sha256: String::new(),
            bbox: crate::Bounds {
                min: [-5., -5., 0.],
                max: [5., 5., 5.],
            },
            analysis: json!({"faces":faces}),
            mesh: json!({"edges":edges,"edge_vertices":vertices,"edge_face_ids":owners,"face_wires":[wires]}),
        };
        let setup = json!({"origin_model":[0,0,0],"rotation":[[1,0,0],[0,1,0],[0,0,1]],"stock":{"max":[5,5,5]}});
        let mut op = Operation {
            targets: Some(OperationTargets {
                faces: vec![0],
                ..Default::default()
            }),
            ..Operation::new(OpKind::Slot)
        };
        let resolve = |part: &Part, op: &Operation| {
            crate::operation_targets::geometry(op, &[], &SurfaceTargets::new(part, &setup))
        };
        let slot = resolve(&part, &op).unwrap();
        assert_eq!(slot["width"], 3.);
        assert_eq!(slot["length"], 6.);
        assert_eq!(slot["floor_z"], 3.);
        assert_eq!(slot["ends"], json!(["open", "open"]));
        part.analysis["faces"][1]["centroid"][2] = json!(4.);
        assert!(resolve(&part, &op).is_err());
        part.analysis["faces"][1]["centroid"][2] = json!(1.);
        op.targets.as_mut().unwrap().chains = part.face_chains(0).unwrap()[..2].to_vec();
        assert!(resolve(&part, &op).is_err());
    }
}
