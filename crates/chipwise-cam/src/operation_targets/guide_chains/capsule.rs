//! Qualify a closed slot from exact STEP lines, optional circular caps, and vertical
//! wall faces. The slot can lie at any angle in the operation plane.
use super::SurfaceTargets;
use chipwise_geom::{Point2, Point3};
use serde_json::{Value, json};

const EPS: f64 = 0.002;

/// Centre points of the two short walls and their width, in any setup
/// orientation. Allow STEP seams that split an edge but reject a notch or
/// bevel. The caller supplies the complete, single boundary of a floor.
pub(super) fn rectangular_slot(lines: &[(Point2, Point2)]) -> Option<(Point2, Point2, f64)> {
    let &(origin, end) = lines
        .iter()
        .max_by(|(a, b), (c, d)| a.distance(*b).total_cmp(&c.distance(*d)))?;
    let length = origin.distance(end);
    if length <= EPS {
        return None;
    }
    let axis = (end - origin) / length;
    let bounds = |dir: Point2| {
        lines
            .iter()
            .flat_map(|&(a, b)| [a, b])
            .map(|p| (p - origin).dot(dir))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
                (lo.min(v), hi.max(v))
            })
    };
    let (mut along, mut across) = (axis, axis.perp());
    let (mut x, mut y) = (bounds(along), bounds(across));
    if y.1 - y.0 > x.1 - x.0 {
        std::mem::swap(&mut along, &mut across);
        std::mem::swap(&mut x, &mut y);
    }
    let width = y.1 - y.0;
    if width <= EPS || x.1 - x.0 <= width + EPS {
        return None;
    }
    for &(a, b) in lines {
        let on_side = |dir: Point2, (lo, hi): (f64, f64)| {
            [lo, hi].into_iter().any(|edge| {
                [a, b]
                    .into_iter()
                    .all(|p| ((p - origin).dot(dir) - edge).abs() < EPS)
            })
        };
        if !on_side(along, x) && !on_side(across, y) {
            return None;
        }
    }
    let mid = origin + across * ((y.0 + y.1) / 2.);
    Some((mid + along * x.0, mid + along * x.1, width))
}

pub(super) fn from_floor(
    ids: &[String],
    floor_z: f64,
    surface: &SurfaceTargets<'_>,
) -> Option<Value> {
    let transform = crate::plan::setup_transform(surface.setup).ok()?;
    let axis: [f64; 3] = serde_json::from_value(surface.setup["rotation"][2].clone()).ok()?;
    let mesh = &surface.part.mesh;
    let indices = ids
        .iter()
        .map(|id| id.parse::<usize>().ok())
        .collect::<Option<Vec<_>>>()?;
    let (first, _) = indices.split_first()?;
    let owners = |i: usize| mesh["edge_face_ids"][i].as_array();
    let faces = surface.part.analysis["faces"].as_array()?;
    let face = |id: &Value| faces.iter().find(|f| &f["id"] == id);
    let axial = |f: &Value| {
        let dir: [f64; 3] = serde_json::from_value(f["direction"].clone()).ok()?;
        Some(Point3::from_array(dir).dot(Point3::from_array(axis)))
    };
    let floor = owners(*first)?.iter().find(|id| {
        face(id).is_some_and(|f| f["kind"] == "plane" && axial(f).is_some_and(|a| a > 0.999999))
            && indices
                .iter()
                .all(|i| owners(*i).is_some_and(|pair| pair.contains(id)))
    })?;
    let wires = surface.part.face_chains(floor.as_u64()? as usize).ok()?;
    if wires.len() != 1 || wires[0].edges.len() != indices.len() {
        return None;
    }
    let vertices = mesh["positions"].as_array()?;
    let triangles = mesh["indices"].as_array()?;
    let local = |v: &Value| {
        serde_json::from_value::<[f64; 3]>(v.clone())
            .ok()
            .map(&transform)
    };
    let mut rim = f64::NEG_INFINITY;
    let mut lowest_rim = f64::INFINITY;
    let mut caps: Vec<(Point2, f64, f64)> = Vec::new();
    let mut lines = Vec::new();
    for i in indices {
        let ids = owners(i)?;
        let [_, _] = ids.as_slice() else { return None };
        let wall_id = ids.iter().find(|id| id != &floor)?;
        let wall = face(wall_id)?;
        let shape = &mesh["chamfer_edges"][i];
        let xy = |v: &Value| {
            let p = local(v)?;
            Some(Point2::new(p[0], p[1]))
        };
        let (a, b) = (xy(&shape["start"])?, xy(&shape["end"])?);
        if shape["circle"].is_object() {
            if wall["kind"] != "cylinder" || axial(wall)?.abs() < 0.999999 {
                return None;
            }
            let circle = &shape["circle"];
            let center = xy(&circle["center"])?;
            let radius = center.distance(a);
            let sweep = circle["sweep"].as_f64()?.abs();
            if radius < EPS || (radius - center.distance(b)).abs() > EPS {
                return None;
            }
            if let Some(cap) = caps
                .iter_mut()
                .find(|cap| cap.0.distance(center) < EPS && (cap.1 - radius).abs() < EPS)
            {
                cap.2 += sweep;
            } else {
                caps.push((center, radius, sweep));
            }
        } else {
            if wall["kind"] != "plane" || axial(wall)?.abs() > 1e-6 {
                return None;
            }
            lines.push((a, b));
        }
        let [start, count] =
            serde_json::from_value::<[usize; 2]>(mesh["faces"][wall_id.as_u64()? as usize].clone())
                .ok()?;
        let mut lo = f64::INFINITY;
        let mut hi = f64::NEG_INFINITY;
        for index in
            triangles.get(start.checked_mul(3)?..start.checked_add(count)?.checked_mul(3)?)?
        {
            let vertex = usize::try_from(index.as_u64()?).ok()?.checked_mul(3)?;
            let p = [
                vertices.get(vertex)?.as_f64()?,
                vertices.get(vertex + 1)?.as_f64()?,
                vertices.get(vertex + 2)?.as_f64()?,
            ];
            let z = transform(p)[2];
            lo = lo.min(z);
            hi = hi.max(z);
        }
        if (lo - floor_z).abs() > EPS || hi <= floor_z + EPS {
            return None;
        }
        rim = rim.max(hi);
        lowest_rim = lowest_rim.min(hi);
    }
    if caps.is_empty() {
        // A square-ended keyway in a round journal has lower side walls
        // than end walls. Use the highest rim for tool reach.
        let (a, b, width) = rectangular_slot(&lines)?;
        // A curved rim can peak between the mesh vertices.
        if rim - lowest_rim > EPS {
            rim += mesh["deflection_mm"].as_f64()?;
        }
        return Some(
            json!({"kind":crate::spec::targets::SLOT,"a":a.to_array(),"b":b.to_array(),
            "width":width,"length":a.distance(b),"ends":["square","square"],"top_z":rim,
            "rim_z":rim,"floor_z":floor_z,"bottom":"blind","faces":[floor],"target_faces":[floor]}),
        );
    }
    if rim - lowest_rim > EPS {
        return None;
    }
    let [(a, ra, sa), (b, rb, sb)] = caps.as_slice() else {
        return None;
    };
    let length = a.distance(*b);
    if length < EPS
        || (ra - rb).abs() > EPS
        || [sa, sb]
            .iter()
            .any(|s| (**s - std::f64::consts::PI).abs() > 1e-5)
    {
        return None;
    }
    // Inward-facing semicircles have the same two centers, rails and arc
    // lengths. Their enclosed area differs by two full cap areas.
    let area = face(floor)?["area"].as_f64()?;
    let expected = 2. * ra * length + std::f64::consts::PI * ra * ra;
    if (area - expected).abs() > EPS * (length + std::f64::consts::PI * ra) {
        return None;
    }
    let dir = (*b - *a) / length;
    let mut rails = [0.; 2];
    for (p, q) in lines {
        let delta = q - p;
        let y = (p - *a).dot(dir.perp());
        if delta.dot(dir.perp()).abs() > EPS || (y.abs() - ra).abs() > EPS {
            return None;
        }
        rails[usize::from(y > 0.)] += delta.length();
    }
    if rails.iter().any(|r| (r - length).abs() > EPS) {
        return None;
    }
    Some(
        json!({"kind":crate::spec::targets::SLOT,"a":a.to_array(),"b":b.to_array(),"width":2.*ra,"length":length+2.*ra,
        "ends":["round","round"],"top_z":rim,"rim_z":rim,"floor_z":floor_z,"bottom":"blind",
        "faces":[floor],"target_faces":[floor],"slot_mesh_reserve_mm":mesh["deflection_mm"]}),
    )
}

/// A closed rim has the same vertical walls as its floor. Follow these faces to
/// the lower trimming wire and verify the selected rim against the measured slot.
pub(super) fn from_rim(
    ids: &[String],
    profile: &[[f64; 3]],
    z: f64,
    surface: &SurfaceTargets<'_>,
) -> Option<Value> {
    let mesh = &surface.part.mesh;
    let owners = mesh["edge_face_ids"].as_array()?;
    let indices = ids
        .iter()
        .map(|s| s.parse::<usize>().ok())
        .collect::<Option<Vec<_>>>()?;
    let first = owners.get(*indices.first()?)?.as_array()?;
    let transform = crate::plan::setup_transform(surface.setup).ok()?;
    for candidate in first.iter().filter_map(|id| id.as_u64()) {
        for neighbor in mesh["face_adjacency"][candidate as usize]
            .as_array()
            .into_iter()
            .flatten()
        {
            let Some(floor) = neighbor[crate::spec::targets::ADJACENT_FACE_FIELD]
                .as_str()
                .and_then(|s| s.strip_prefix("face-"))
                .and_then(|v| v.parse::<usize>().ok())
            else {
                continue;
            };
            let Some(f) = surface.part.analysis["faces"]
                .as_array()?
                .iter()
                .find(|f| f["id"].as_u64() == Some(floor as u64) && f["kind"] == "plane")
            else {
                continue;
            };
            let Some(center) = serde_json::from_value::<[f64; 3]>(f["centroid"].clone()).ok()
            else {
                continue;
            };
            let h = transform(center)[2];
            if h >= z - EPS {
                continue;
            }
            let Ok(wires) = surface.part.face_chains(floor) else {
                continue;
            };
            let [wire] = wires.as_slice() else { continue };
            let ids = wire
                .edges
                .iter()
                .map(|s| s.trim_start_matches("edge-").to_owned())
                .collect::<Vec<_>>();
            let Some(slot) = from_floor(&ids, h, surface) else {
                continue;
            };
            if (slot["rim_z"].as_f64()? - z).abs() > EPS {
                continue;
            }
            let a = Point2::from_array(serde_json::from_value(slot["a"].clone()).ok()?);
            let b = Point2::from_array(serde_json::from_value(slot["b"].clone()).ok()?);
            if slot["ends"][0] == "square" {
                let xy = |p: &[f64; 3]| Point2::new(p[0], p[1]);
                let lines = profile
                    .iter()
                    .zip(profile.iter().cycle().skip(1))
                    .map(|(p, q)| (xy(p), xy(q)))
                    .collect::<Vec<_>>();
                if let Some((p, q, w)) = rectangular_slot(&lines)
                    && (w - slot["width"].as_f64()?).abs() < EPS
                    && ((p.distance(a) < EPS && q.distance(b) < EPS)
                        || (p.distance(b) < EPS && q.distance(a) < EPS))
                {
                    return Some(slot);
                }
                continue;
            }
            let line = chipwise_geom::plane2d::Seg2::Line { from: a, to: b };
            let radius = slot["width"].as_f64()? / 2.;
            if profile.iter().all(|&[x, y, _]| {
                let p = Point2::new(x, y);
                (line.closest_point(p).distance(p) - radius).abs() < EPS
            }) {
                return Some(slot);
            }
        }
    }
    None
}
