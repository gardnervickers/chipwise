//! Qualify a closed slot from exact STEP lines, optional circular caps, and vertical
//! wall faces. The slot can lie at any angle in the operation plane.
use super::SurfaceTargets;
use chipwise_geom::{Point2, Point3};
use serde::Deserialize;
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

pub(super) struct FloorSlot {
    pub(super) geometry: Value,
    sampled_rim_z: f64,
}

pub(super) fn from_floor(ids: &[String], surface: &SurfaceTargets<'_>) -> Option<FloorSlot> {
    let transform = crate::plan::setup_transform(surface.setup).ok()?;
    let axis = Point3::from_array(<[f64; 3]>::deserialize(&surface.setup["rotation"][2]).ok()?);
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
        Some(Point3::from_array(dir).dot(axis))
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
    let floor_z = local(&mesh["chamfer_edges"][*first]["start"])?[2];
    let mut rim = f64::NEG_INFINITY;
    let mut lowest_rim = f64::INFINITY;
    let mut rim_can_peak_between_samples = false;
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
            add_arc(&mut caps, a, b, center, circle["sweep"].as_f64()?.abs())?;
        } else {
            if wall["kind"] != "plane" || axial(wall)?.abs() > 1e-6 {
                return None;
            }
            lines.push((a, b));
        }
        let wall_index = wall_id.as_u64()? as usize;
        let [start, count] = <[usize; 2]>::deserialize(&mesh["faces"][wall_index]).ok()?;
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
        rim_can_peak_between_samples |= !trim_extrema_are_sampled(mesh, wall_index, axis);
    }
    // The floor wire establishes the slot in XY. Tool reach uses the
    // highest point of the surrounding vertical walls in this same frame.
    let sampled_rim_z = rim;
    if rim_can_peak_between_samples || rim - lowest_rim > EPS {
        rim += mesh["deflection_mm"].as_f64().filter(|v| *v >= 0.)?;
    }
    let rounded = !caps.is_empty();
    let (a, b, width, ends) = if rounded {
        let (a, b, radius) = measure(&caps, lines, face(floor)?["area"].as_f64()?)?;
        (a, b, 2. * radius, ["round"; 2])
    } else {
        let (a, b, width) = rectangular_slot(&lines)?;
        (a, b, width, ["square"; 2])
    };
    let length = a.distance(b) + if rounded { width } else { 0. };
    let mut geometry = json!({
        "kind":crate::spec::targets::SLOT,"a":a.to_array(),"b":b.to_array(),
        "width":width,"length":length,"ends":ends,"top_z":rim,"rim_z":rim,
        "floor_z":floor_z,"bottom":"blind","faces":[floor],"target_faces":[floor]
    });
    if rounded {
        geometry["slot_mesh_reserve_mm"] = mesh["deflection_mm"].clone();
    }
    Some(FloorSlot {
        geometry,
        sampled_rim_z,
    })
}

/// Height on a vertical plane or cylinder attains its maximum at the trim.
/// Mesh trim vertices contain the extrema of lines and level circular arcs.
/// A tilted arc, other curve, or unknown trim needs the mesh deflection reserve.
fn trim_extrema_are_sampled(mesh: &Value, wall: usize, axis: Point3) -> bool {
    let Ok(wires) = Vec::<Vec<(usize, bool)>>::deserialize(&mesh["face_wires"][wall]) else {
        return false;
    };
    !wires.is_empty()
        && wires.iter().flatten().all(|&(id, _)| {
            let edge = &mesh["chamfer_edges"][id];
            let Some(circle) = edge.get("circle") else {
                return false;
            };
            circle.is_null()
                || <[f64; 3]>::deserialize(&circle["axis"])
                    .is_ok_and(|normal| axis.cross(Point3::from_array(normal)).length() < 1e-12)
        })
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
            let Some(floor_slot) = from_floor(&ids, surface) else {
                continue;
            };
            if (floor_slot.sampled_rim_z - z).abs() > EPS {
                continue;
            }
            let slot = floor_slot.geometry;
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

fn add_arc(
    caps: &mut Vec<(Point2, f64, f64)>,
    a: Point2,
    b: Point2,
    center: Point2,
    sweep: f64,
) -> Option<()> {
    let radius = center.distance(a);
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
    Some(())
}

fn measure(
    caps: &[(Point2, f64, f64)],
    lines: Vec<(Point2, Point2)>,
    area: f64,
) -> Option<(Point2, Point2, f64)> {
    let [(a, ra, sa), (b, rb, sb)] = caps else {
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
    Some((*a, *b, *ra))
}

/// A recognized slot can have a rounded feature record. Use the record only
/// to identify the ends, then qualify and measure the wall-owned STEP wire.
pub(super) fn recognized_rim(
    slot: &Value,
    surface: &SurfaceTargets<'_>,
    z: f64,
) -> Result<(crate::GeometryChain, Value), String> {
    if slot["ends"]
        .as_array()
        .is_some_and(|ends| ends.iter().any(|v| v != "round"))
    {
        return Err("This slot has no full round-ended perimeter.".into());
    }
    let endpoint = |key: &str| {
        serde_json::from_value::<[f64; 2]>(slot[key].clone())
            .map(Point2::from_array)
            .map_err(|_| "Missing slot centerline endpoint.")
    };
    let (a, b) = (endpoint("a")?, endpoint("b")?);
    let radius = slot["width"]
        .as_f64()
        .filter(|v| *v > 0.0)
        .ok_or("Missing slot width.")?
        * 0.5;
    let transform = crate::plan::setup_transform(surface.setup)?;
    let incidence = surface
        .edges
        .get_or_init(|| surface.part.edge_faces())
        .as_ref()
        .map_err(Clone::clone)?;
    let features = slot["features"]
        .as_array()
        .ok_or("Slot has no recognized feature identity.")?;
    let wall_ids: std::collections::BTreeSet<_> = surface.part.analysis["features"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|feature| features.contains(&feature["id"]))
        .flat_map(|f| f["faces"].as_array().into_iter().flatten())
        .filter_map(Value::as_u64)
        .collect();
    let axis: [f64; 3] = serde_json::from_value(surface.setup["rotation"][2].clone())
        .map_err(|_| "Missing slot setup axis.")?;
    let mut caps = Vec::new();
    let mut ids = Vec::new();
    let mesh = &surface.part.mesh;
    let local = |v: &Value| {
        serde_json::from_value::<[f64; 3]>(v.clone())
            .map(&transform)
            .map_err(|e| e.to_string())
    };
    let xy = |p: [f64; 3]| Point2::new(p[0], p[1]);
    for (i, owners) in incidence.iter().enumerate() {
        if !owners
            .iter()
            .any(|&owner| wall_ids.contains(&(owner as u64)))
        {
            continue;
        }
        let edge = &mesh["chamfer_edges"][i];
        let (start, end) = (local(&edge["start"])?, local(&edge["end"])?);
        if (start[2] - z).abs() > EPS || (end[2] - z).abs() > EPS {
            continue;
        }
        let circle = &edge["circle"];
        if circle.is_object() {
            let center = local(&circle["center"])?;
            let normal: [f64; 3] = serde_json::from_value(circle["axis"].clone())
                .map_err(|_| "Invalid slot end arc axis.")?;
            if (center[2] - z).abs() > EPS
                || Point3::from_array(axis)
                    .dot(Point3::from_array(normal))
                    .abs()
                    < 0.999999
            {
                return Err("Slot end arc is outside the rim plane.".into());
            }
            let sweep = circle["sweep"]
                .as_f64()
                .ok_or("Invalid slot end arc sweep.")?;
            add_arc(&mut caps, xy(start), xy(end), xy(center), sweep.abs())
                .ok_or("Invalid slot end arc.")?;
        }
        ids.push(format!("edge-{i}"));
    }
    let chain = surface.part.geometry_chain(&ids, false)?;
    if !chain.closed {
        return Err("The slot mouth is not a complete closed STEP loop.".into());
    }
    let curve = surface.part.resolve_curve(&chain)?.in_frame(&transform);
    curve.planar_profile()?;
    let bulges = super::profile::bulges(surface.part, &chain, &curve.points, &transform)?;
    let ring = chipwise_geom::plane2d::Contour2::from_bulges(&bulges, true, 1e-6)
        .map_err(|e| e.to_string())?;
    // Check each sampled run, so a bowed edge cannot pass as a straight
    // rail merely because its two end vertices meet the caps.
    let lines = ring
        .segments()
        .iter()
        .filter_map(|&s| match s {
            chipwise_geom::Seg2::Line { from, to } => Some((from, to)),
            _ => None,
        })
        .collect();
    let (mut from, mut to, r) = measure(&caps, lines, ring.signed_area().abs())
        .ok_or("The STEP rim does not contain two complete round ends and tangent walls.")?;
    if from.distance(a) > to.distance(a) {
        std::mem::swap(&mut from, &mut to);
    }
    // The published slot rounds width, centre and axial extrema independently
    // on a 0.01 mm grid. The derived end centre combines all three roundings.
    const GRID: f64 = 0.01;
    if from.distance(a) > GRID || to.distance(b) > GRID || (r - radius).abs() > GRID / 4. + 1e-6 {
        return Err("The STEP rim does not match the recognized slot.".into());
    }
    let mut measured = slot.clone();
    measured["a"] = json!(from.to_array());
    measured["b"] = json!(to.to_array());
    measured["width"] = json!(2. * r);
    measured["length"] = json!(from.distance(to) + 2. * r);
    Ok((chain, measured))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_uses_the_exact_owned_rim_despite_rounded_feature_coordinates() {
        let part = crate::analyse_step(include_bytes!(
            "../../../../../cam/fixtures/coupons/slots.step"
        ))
        .unwrap();
        let feature = part.analysis["features"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| {
                f["record"]["width"].as_f64() == Some(6.)
                    && f["faces"].as_array().is_some_and(|ids| ids.len() >= 4)
            })
            .expect("walls of the 6 by 24 obround");
        // The coupon's top rim has 3 mm radii centred at (+/-9,10).
        // Turn the chart and offset the datum by fractions of a grid cell.
        let setup = json!({"origin_model":[0.003,-0.004,16.],"rotation":[[0.,1.,0.],[-1.,0.,0.],[0.,0.,1.]]});
        let surface = SurfaceTargets::new(&part, &setup);
        let mut slot = json!({"features":[feature["id"]],"a":[10.,9.],"b":[10.,-9.],"width":6.004,"rim_z":0.,"bottom":"through"});
        let (chain, measured) = recognized_rim(&slot, &surface, 0.).unwrap();
        assert!(chain.closed);
        let ids = chain
            .edges
            .iter()
            .map(|id| id.trim_start_matches("edge-").to_owned())
            .collect::<Vec<_>>();
        assert_eq!(
            super::super::match_slot(&slot, &[], true, 0., &ids, &surface),
            Some(measured.clone())
        );
        for (name, expected) in [("a", [10.004, 9.003]), ("b", [10.004, -8.997])] {
            let point: [f64; 2] = serde_json::from_value(measured[name].clone()).unwrap();
            assert!(Point2::from_array(point).distance(Point2::from_array(expected)) < 1e-9);
        }
        assert!((measured["width"].as_f64().unwrap() - 6.).abs() < 1e-9);
        assert!((measured["length"].as_f64().unwrap() - 24.).abs() < 1e-9);

        // Even an exact geometric match cannot supply a missing owned cap or rail.
        slot = measured;
        for id in ids {
            let broken = SurfaceTargets::new(&part, &setup);
            let mut incidence = part.edge_faces().unwrap();
            incidence[id.parse::<usize>().unwrap()] = vec![usize::MAX];
            broken.edges.set(Ok(incidence)).unwrap();
            assert!(recognized_rim(&slot, &broken, 0.).is_err());
        }
        slot["a"][0] = json!(10.02);
        assert!(recognized_rim(&slot, &surface, 0.).is_err());
    }
}
