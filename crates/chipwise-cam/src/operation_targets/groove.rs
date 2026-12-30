//! Resolve one connected shoulder from the STEP floor, vertical wall and lip.
//! A seam can split a trim. Check the union of its supports, never edge count.
use super::{OperationTargets, SurfaceTargets, level_circle_center};
use crate::{authoring::planar::neighbours, intent::GrooveAccess, plan::setup_transform};
use chipwise_geom::{Point2, Point3};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeSet;

const EPS: f64 = 1e-5;
const PICK: &str = "Pick the floor or underside of the lip on one through T-slot or internal ring groove. Tapered, interrupted and sculpted grooves are unsupported.";

pub(super) fn geometry(
    targets: &OperationTargets,
    surface: &SurfaceTargets<'_>,
) -> Result<Value, String> {
    let mut rest = targets.clone();
    let picks = std::mem::take(&mut rest.faces);
    // The caller has validated the editor partition of these picks.
    rest.face_set_sizes.clear();
    if picks.is_empty() || !rest.is_empty() {
        return Err(PICK.into());
    }
    let part = surface.part;
    let local = setup_transform(surface.setup)?;
    let axis = Point3::from_array(
        <[f64; 3]>::deserialize(&surface.setup["rotation"][2]).map_err(|_| PICK)?,
    );
    let adjacency = &part.mesh["face_adjacency"];
    // A body selection can leave non-contiguous face IDs.
    let faces = part.analysis["faces"].as_array().ok_or(PICK)?;
    let face = |id: u64| {
        faces
            .get(id as usize)
            .filter(|f| f["id"] == id)
            .or_else(|| faces.iter().find(|f| f["id"] == id))
            .unwrap_or(&Value::Null)
    };
    let axial = |id| {
        <[f64; 3]>::deserialize(&face(id)["direction"])
            .ok()
            .map(|n| Point3::from_array(n).dot(axis))
    };
    let horizontal = |id, sign: f64| {
        face(id)["kind"] == "plane" && axial(id).is_some_and(|n| (n - sign).abs() < 1e-12)
    };
    let vertical = |id| match face(id)["kind"].as_str() {
        Some("plane") => axial(id).is_some_and(|n| n.abs() < 1e-7),
        Some("cylinder") => axial(id).is_some_and(|n| (n.abs() - 1.).abs() < 1e-12),
        _ => false,
    };
    let level = |id| {
        <[f64; 3]>::deserialize(&face(id)["centroid"])
            .map(|p| local(p)[2])
            .map_err(|_| PICK)
    };
    let adjacent = |id| neighbours(adjacency, id);
    // The end face of a through rail touches both the floor and the lip as
    // well. Only a wall confined to those levels can be its groove flank.
    let confined = |id, lo, hi| -> Result<bool, String> {
        let mesh = &part.mesh;
        let triangles =
            super::selected_triangles(&mesh["positions"], &mesh["indices"], &mesh["faces"], &[id])?;
        Ok(triangles
            .iter()
            .flatten()
            .all(|&p| (lo - EPS..=hi + EPS).contains(&local(p)[2])))
    };
    // A STEP seam may split a coplanar shelf. Walk through shared edges
    // only, and drop those internal trims when checking its perimeter.
    let shelf = |seed, sign| -> Result<BTreeSet<u64>, String> {
        let z = level(seed)?;
        let mut group = BTreeSet::from([seed]);
        let mut todo = vec![seed];
        while let Some(id) = todo.pop() {
            for next in adjacent(id) {
                if horizontal(next, sign) && (level(next)? - z).abs() <= EPS && group.insert(next) {
                    todo.push(next);
                }
            }
        }
        Ok(group)
    };
    // A picked roof and a picked floor both resolve through the same back wall.
    let seed = picks[0];
    let floors = if horizontal(seed, 1.) {
        shelf(seed, 1.)?
    } else if horizontal(seed, -1.) {
        let top = level(seed)?;
        let mut floors = BTreeSet::new();
        for roof in shelf(seed, -1.)? {
            for wall in adjacent(roof).filter(|&i| vertical(i)) {
                for id in adjacent(wall).filter(|&i| horizontal(i, 1.)) {
                    let z = level(id)?;
                    if z < top - EPS && confined(wall, z, top)? {
                        if floors.is_empty() {
                            floors = shelf(id, 1.)?;
                        } else if !floors.contains(&id) {
                            return Err(PICK.into());
                        }
                    }
                }
            }
        }
        floors
    } else {
        return Err(PICK.into());
    };
    let floor_z = level(*floors.first().ok_or(PICK)?)?;
    let mut walls = BTreeSet::new();
    let mut roofs = BTreeSet::new();
    for &floor in &floors {
        for wall in adjacent(floor).filter(|&id| vertical(id)) {
            for roof in adjacent(wall).filter(|&id| horizontal(id, -1.)) {
                if level(roof)? > floor_z + EPS && confined(wall, floor_z, level(roof)?)? {
                    walls.insert(wall);
                    if !roofs.contains(&roof) {
                        roofs.extend(shelf(roof, -1.)?);
                    }
                }
            }
        }
    }
    let roof_z = level(*roofs.first().ok_or(PICK)?)?;
    if roofs
        .iter()
        .any(|&r| !level(r).is_ok_and(|z| (z - roof_z).abs() <= EPS))
        || picks
            .iter()
            .any(|id| !floors.contains(id) && !roofs.contains(id))
    {
        return Err(PICK.into());
    }
    let owners = surface
        .edges
        .get_or_init(|| part.edge_faces())
        .as_ref()
        .map_err(Clone::clone)?;
    let edges = |shelf: &BTreeSet<u64>| -> Result<Vec<Trim>, String> {
        let mut perimeter = Vec::new();
        for &id in shelf {
            for edge in part
                .face_chains(id as usize)?
                .iter()
                .flat_map(|wire| &wire.edges)
            {
                let index = edge
                    .strip_prefix("edge-")
                    .and_then(|s| s.parse::<usize>().ok())
                    .ok_or(PICK)?;
                let trim = &part.mesh["chamfer_edges"][index];
                let xy = |key: &str| {
                    <[f64; 3]>::deserialize(&trim[key])
                        .map(|p| {
                            let [x, y, _] = local(p);
                            Point2::new(x, y)
                        })
                        .map_err(|_| PICK)
                };
                let other = owners
                    .get(index)
                    .filter(|ids| ids.len() == 2)
                    .and_then(|ids| ids.iter().find(|&&i| i != id as usize))
                    .ok_or(PICK)?;
                if shelf.contains(&(*other as u64)) {
                    continue;
                }
                let arc = if trim["circle"].is_object() {
                    if face(*other as u64)["kind"] != "cylinder" || !vertical(*other as u64) {
                        return Err(PICK.into());
                    }
                    let [x, y, _] = level_circle_center(part, index, &local).ok_or(PICK)?;
                    Some((
                        Point2::new(x, y),
                        trim["circle"]["sweep"].as_f64().ok_or(PICK)?.abs(),
                    ))
                } else {
                    // Intersection of perpendicular planes is a straight line.
                    if face(*other as u64)["kind"] != "plane" || !vertical(*other as u64) {
                        return Err(PICK.into());
                    }
                    None
                };
                perimeter.push(Trim {
                    a: xy("start")?,
                    b: xy("end")?,
                    arc,
                    back: walls.contains(&(*other as u64)),
                });
            }
        }
        Ok(perimeter)
    };
    let lower = edges(&floors)?;
    let upper = edges(&roofs)?;
    let access = if walls.iter().all(|&i| face(i)["kind"] == "cylinder") {
        ring(&lower, &upper)
    } else if walls.iter().all(|&i| face(i)["kind"] == "plane") {
        rail(&lower, &upper)
    } else {
        None
    }
    .ok_or(PICK)?;
    let support = floors
        .into_iter()
        .chain(roofs)
        .chain(walls)
        .collect::<Vec<_>>();
    Ok(
        json!({"kind":"groove","floor_z":floor_z,"top_z":roof_z,"roof_z":roof_z,
        "access":access, "target_faces":support,"faces":picks}),
    )
}

struct Trim {
    a: Point2,
    b: Point2,
    arc: Option<(Point2, f64)>,
    back: bool,
}

fn ring(lower: &[Trim], upper: &[Trim]) -> Option<GrooveAccess> {
    let circle = |trims: &[Trim], back| {
        let mut arcs = trims.iter().filter(|s| s.back == back);
        let first = arcs.next()?;
        let (center, mut sweep) = first.arc?;
        let radius = first.a.distance(center);
        for edge in arcs {
            let (c, a) = edge.arc?;
            if c.distance(center) > EPS || (edge.a.distance(c) - radius).abs() > EPS {
                return None;
            }
            sweep += a;
        }
        ((sweep - std::f64::consts::TAU).abs() < EPS).then_some((center, radius))
    };
    let (center, radius) = circle(lower, true)?;
    let (other, r) = circle(upper, true)?;
    let (mouth, aperture) = circle(upper, false)?;
    if lower.iter().any(|s| !s.back) {
        let (c, inner) = circle(lower, false)?;
        if c.distance(center) > EPS || inner > aperture + EPS {
            return None;
        }
    }
    (other.distance(center) < EPS
        && mouth.distance(center) < EPS
        && (r - radius).abs() < EPS
        && aperture < radius - EPS)
        .then_some(GrooveAccess::Bore {
            center,
            radius,
            aperture,
        })
}

fn rail(lower: &[Trim], upper: &[Trim]) -> Option<GrooveAccess> {
    if lower.iter().chain(upper).any(|t| t.arc.is_some()) {
        return None;
    }
    let first = lower.iter().find(|t| t.back)?;
    let origin = first.a;
    let d = first.b - origin;
    let dir = d / d.length();
    let normal = dir.perp();
    let x = |p: Point2| (p - origin).dot(dir);
    let y = |p: Point2| (p - origin).dot(normal);
    let bounds = |project: &dyn Fn(Point2) -> f64| {
        lower
            .iter()
            .flat_map(|s| [s.a, s.b])
            .map(project)
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
                (lo.min(p), hi.max(p))
            })
    };
    let (start, end) = bounds(&x);
    let (left, right) = bounds(&y);
    let half_width = (right - left) / 2.;
    let mid = (left + right) / 2.;
    let throat = upper
        .iter()
        .flat_map(|s| [s.a, s.b])
        .map(|p| (y(p) - mid).abs())
        .fold(f64::INFINITY, f64::min);
    if half_width - throat <= EPS || throat <= EPS || end - start <= EPS {
        return None;
    }
    // Both back walls and both lips must span exactly the same interval.
    for (trims, roof) in [(lower, false), (upper, true)] {
        let mut spans = [const { Vec::new() }; 4];
        for edge in trims {
            let (a, b) = (x(edge.a), x(edge.b));
            let (u, v) = (y(edge.a) - mid, y(edge.b) - mid);
            if (a - b).abs() < EPS
                && !edge.back
                && ((a - start).abs() < EPS || (a - end).abs() < EPS)
            {
                if roof && u * v < 0. {
                    return None;
                }
                continue;
            }
            let side = if edge.back {
                half_width
            } else if roof {
                throat
            } else {
                return None;
            };
            if (u - v).abs() > EPS
                || (u.abs() - side).abs() > EPS
                || a.min(b) < start - EPS
                || a.max(b) > end + EPS
            {
                return None;
            }
            spans[usize::from(!edge.back) * 2 + usize::from(u > 0.)].push((a.min(b), a.max(b)));
        }
        for run in &mut spans[..if roof { 4 } else { 2 }] {
            run.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut tip = start;
            for &(a, b) in run.iter() {
                if (a - tip).abs() > EPS {
                    return None;
                }
                tip = b;
            }
            if (tip - end).abs() > EPS {
                return None;
            }
        }
    }
    let station = |s| origin + dir * s + normal * mid;
    Some(GrooveAccess::Rail {
        start: station(start),
        end: station(end),
        half_width,
        throat,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seams_may_split_the_annulus_but_an_interruption_is_not_a_ring() {
        let center = Point2::new(-3., 7.);
        let arcs = |radius, back, pieces| {
            let angle = std::f64::consts::TAU / f64::from(pieces);
            let at = |i| {
                let (s, c) = chipwise_trig::sin_cos(angle * f64::from(i));
                center + Point2::new(c, s) * radius
            };
            (0..pieces)
                .map(|i| Trim {
                    a: at(i),
                    b: at(i + 1),
                    arc: Some((center, angle)),
                    back,
                })
                .collect::<Vec<_>>()
        };
        let mut lower = arcs(22., true, 2);
        lower.extend(arcs(17., false, 3));
        let mut upper = arcs(22., true, 5);
        upper.extend(arcs(17., false, 4));
        assert!(matches!(
            ring(&lower, &upper),
            Some(GrooveAccess::Bore {
                aperture: 17.,
                radius: 22.,
                ..
            })
        ));
        upper.pop();
        assert!(ring(&lower, &upper).is_none());
    }
}
