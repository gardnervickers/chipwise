//! Both editable XY guides and STEP chains become directed chart contours.
//! End settings follow the first pick, never the winding of the second rim.
use super::{SurfaceTargets, profile, slot, tangential_extension, wall_floor};
use crate::{GeometryChain, Operation, Part, spec::params};
use chipwise_geom::Point3;
use chipwise_geom::plane2d::{Contour2, Seg2};
use chipwise_ops_prismatic::slot::{between_rims, extend_mouths};
use serde_json::{Value, json};

fn mode(op: &Operation) -> Option<&str> {
    op.overrides
        .get(params::SLOT_GUIDE_MODE.key())
        .and_then(Value::as_str)
}

pub(in crate::operation_targets) fn drawn_slot(
    op: &Operation,
    paths: &[Vec<[f64; 3]>],
    setup: &Value,
) -> Result<Value, String> {
    // Edits arrive one vertex or arc at a time. Keep an incomplete XY
    // drawing editable and let the planner refuse it without any geometry.
    Ok(drawing(op, paths, setup).unwrap_or_else(draft))
}

fn draft(reason: String) -> Value {
    json!({"kind":crate::spec::targets::SLOT, "slot_draft":reason, "regions":[]})
}

fn drawing(op: &Operation, paths: &[Vec<[f64; 3]>], setup: &Value) -> Result<Value, String> {
    let guides = paths
        .iter()
        .map(|vertices| {
            if vertices.len() < 2 {
                return Err("Add at least two points to each slot guide.".to_owned());
            }
            let last = vertices.last().unwrap();
            let closed = vertices.len() > 2 && vertices[0][..2] == last[..2];
            if last[2] != 0. {
                return Err(
                    "The last slot point has no following span. Clear its outgoing arc.".into(),
                );
            }
            Contour2::from_bulges(
                &vertices[..vertices.len() - usize::from(closed)],
                closed,
                1e-6,
            )
            .map_err(|e| format!("Invalid slot guide. Check the points and outgoing arcs. {e}"))
        })
        .collect::<Result<Vec<_>, String>>()?;
    resolve(op, &guides, None, setup)
}

// Display points are rounded to 0.0001 mm. On a rotated slot, using those
// endpoints as arc vertices can break tangency or turn a fitting cutter
// into an apparent oversize one. Use the native line/circle trims. Keep
// display samples inside arcs only to orient the signed STEP sweep.
fn native_endpoints(
    part: &Part,
    chain: &GeometryChain,
    points: &mut [[f64; 3]],
    transform: &impl Fn([f64; 3]) -> [f64; 3],
) -> Result<(), String> {
    let mut edges = part.geometry_chain(&chain.edges, false)?.edges;
    if chain.reversed {
        edges.reverse();
    }
    const DISPLAY_ROUNDING: f64 = 1e-4;
    let mut at = 0;
    for edge in edges {
        let id: usize = edge["edge-".len()..]
            .parse()
            .map_err(|_| "Invalid slot edge.")?;
        let next = at
            + part.mesh["edges"][id]
                .as_array()
                .ok_or("Missing slot edge samples.")?
                .len()
                / 3
            - 1;
        let trim = &part.mesh["chamfer_edges"][id];
        let native = |key: &str| {
            let xyz = serde_json::from_value(trim[key].clone()).map_err(
                |_| "Select tangent STEP lines and circular arcs or draw the slot in operation XY.",
            )?;
            Ok::<_, &str>(Point3::from_array(transform(xyz)))
        };
        let (mut a, mut b) = (native("start")?, native("end")?);
        let from = Point3::from_array(points[at]);
        let to = Point3::from_array(points[next]);
        if from.distance(a) > from.distance(b) {
            std::mem::swap(&mut a, &mut b);
        }
        let tolerance = if at == 0 { DISPLAY_ROUNDING } else { 1e-6 };
        if from.distance(a) > tolerance || to.distance(b) > DISPLAY_ROUNDING {
            return Err(
                "The STEP trims do not meet. Repair the model or draw the slot in XY.".into(),
            );
        }
        if (a.z - b.z).abs() > 1e-6 || (at > 0 && (a.z - points[0][2]).abs() > 1e-6) {
            return Err("Select a level slot guide in operation XY.".into());
        }
        points[at] = a.to_array();
        points[next] = b.to_array();
        at = next;
    }
    if chain.closed && Point3::from_array(points[0]).distance(Point3::from_array(points[at])) > 1e-6
    {
        return Err(
            "The STEP slot has a gap at its seam. Repair it or draw a closed guide.".into(),
        );
    }
    Ok(())
}

pub(super) fn picked(
    op: &Operation,
    surface: &SurfaceTargets<'_>,
    transform: &impl Fn([f64; 3]) -> [f64; 3],
) -> Result<Option<Value>, String> {
    match mode(op) {
        None => {
            if op.overrides.contains_key(params::SLOT_WIDTH.key())
                && op
                    .targets
                    .as_ref()
                    .is_some_and(|picks| picks.chains.len() > 1)
            {
                return Err("Choose Paired rims and clear the centerline width, or select a single centerline.".into());
            }
            return Ok(None);
        }
        Some("outline") => {
            if [
                params::SLOT_WIDTH.key(),
                params::SLOT_START_END.key(),
                params::SLOT_FINISH_END.key(),
            ]
            .iter()
            .any(|key| op.overrides.contains_key(*key))
            {
                return Err(
                    "Clear the guide width and end shapes before selecting a slot outline.".into(),
                );
            }
            return Ok(None);
        }
        _ => {}
    }
    let chains = &op.targets.as_ref().unwrap().chains;
    let mut z = None;
    let mut guides = Vec::new();
    for chain in chains {
        let mut guide = surface.part.resolve_curve(chain)?.in_frame(transform);
        native_endpoints(surface.part, chain, &mut guide.points, transform)?;
        guide.planar_profile()?;
        let height = guide.points[0][2];
        if z.is_some_and(|prev: f64| (prev - height).abs() > 1e-5) {
            return Err("Pick both slot rims in the same plane.".into());
        }
        z = Some(height);
        let vertices = profile::bulges(surface.part, chain, &guide.points, transform)?;
        guides.push(
            Contour2::from_bulges(&vertices, guide.closed, 1e-6)
                .map_err(|e| format!("Invalid slot chain. {e}"))?,
        );
    }
    if let [a, b] = chains.as_slice() {
        z = wall_floor(surface, [a, b], transform).or(z);
    }
    // A second chain, width and end shapes can each arrive in another
    // edit. Still reject missing or invalid STEP references above.
    Ok(Some(
        resolve(op, &guides, z, surface.setup).unwrap_or_else(draft),
    ))
}

fn resolve(
    op: &Operation,
    guides: &[Contour2],
    z: Option<f64>,
    setup: &Value,
) -> Result<Value, String> {
    let width = op.overrides.get(params::SLOT_WIDTH.key());
    let (guide, width) = match (mode(op), guides) {
        (Some("centerline"), [one]) => (
            one.clone(),
            params::SLOT_WIDTH
                .decode(width)
                .filter(|w| *w > 0.)
                .ok_or("Enter a positive centerline slot width.")?,
        ),
        (Some("rims"), [a, b]) => {
            if width.is_some() {
                return Err(
                    "Clear the centerline width. Paired rims measure their own spacing.".into(),
                );
            }
            between_rims(a, b)?
        }
        (Some("centerline"), _) => {
            return Err("Select exactly one centerline. For two walls, choose Paired rims.".into());
        }
        (Some("rims"), _) => {
            return Err(
                "Pick or draw two separate rims. The first defines the start and finish.".into(),
            );
        }
        _ => return Err("Choose Centerline or Paired rims to use XY guides.".into()),
    };
    let end = |key: &str| -> Result<&str, String> {
        match (
            guide.is_closed(),
            op.overrides.get(key).and_then(Value::as_str),
        ) {
            (false, Some(v @ ("open" | "round" | "square"))) => Ok(v),
            (false, _) => Err("Choose round, square or open at each end of the slot.".into()),
            (true, None) => Ok("round"),
            (true, Some(_)) => {
                Err("Clear the start and finish shapes. A closed channel has no ends.".into())
            }
        }
    };
    let ends = [
        end(params::SLOT_START_END.key())?,
        end(params::SLOT_FINISH_END.key())?,
    ];
    let extension = tangential_extension(op)?;
    if extension > 0. && !ends.contains(&"open") {
        return Err(
            "Only open mouths take a tangential extension. Clear the extension or open an end."
                .into(),
        );
    }
    let (top, floor) = slot::levels(op, setup, z)?;
    let [a, b] = [guide.point_at(0.), guide.point_at(guide.length())];
    if !guide.is_closed()
        && guide
            .segments()
            .iter()
            .all(|s| matches!(s, Seg2::Line { .. }))
        && (a.distance(b) - guide.length()).abs() < 1e-8
    {
        return slot::straight(op, setup, [a, b], width, ends.map(str::to_owned), floor);
    }
    let guide = extend_mouths(
        &guide,
        ends.map(|end| if end == "open" { extension } else { 0. }),
    )?;
    let caps = if guide.is_closed() {
        0
    } else {
        ends.iter().filter(|&&e| e == "round").count()
    };
    Ok(
        json!({"kind":crate::spec::targets::SLOT,"a":guide.point_at(0.),"b":guide.point_at(guide.length()),
        "width":width,"length":guide.length()+caps as f64*width/2.,"slot_guide":guide,
        "ends":if guide.is_closed(){None}else{Some(ends)},"top_z":top,"rim_z":top,"floor_z":floor}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{OperationTargets, spec::OpKind};

    #[test]
    fn a_tilted_step_slot_preserves_the_radius_and_tangent_joins() {
        // Rounded rectangular floor on a block tilted 28 degrees about X.
        // The display endpoints round independently in part Y and Z.
        let part = crate::analyse_step(include_bytes!(
            "../../../../../cam/fixtures/coupons/tilted-pocket.step"
        ))
        .unwrap();
        let (s, c) = chipwise_trig::sin_cos(28_f64.to_radians());
        let setup = json!({"origin_model":[0.,0.,0.],"rotation":[[1.,0.,0.],[0.,c,s],[0.,-s,c]],
          "stock":{"min":[-12.,-10.,0.],"max":[12.,10.,6.]}});
        let transform = crate::plan::setup_transform(&setup).unwrap();
        let edges: Vec<_> = part.mesh["edges"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .filter_map(|(id, data)| {
                let xyz: Vec<f64> = serde_json::from_value(data.clone()).unwrap();
                xyz.chunks_exact(3)
                    .all(|p| (transform([p[0], p[1], p[2]])[2] - 4.).abs() < 0.0001)
                    .then(|| format!("edge-{id}"))
            })
            .collect();
        let chain = part.geometry_chain(&edges, true).unwrap();
        let mut op = Operation {
            targets: Some(OperationTargets {
                chains: vec![chain],
                ..Default::default()
            }),
            ..Operation::new(OpKind::Slot)
        };
        op.overrides
            .insert(params::SLOT_GUIDE_MODE.key().into(), json!("centerline"));
        op.overrides
            .insert(params::SLOT_WIDTH.key().into(), json!(2.));
        let value = picked(&op, &SurfaceTargets::new(&part, &setup), &transform)
            .unwrap()
            .unwrap();
        let guide: Contour2 = serde_json::from_value(value["slot_guide"].clone()).unwrap();
        assert!(guide.is_closed());
        assert!((guide.length() - 28. - 8. * std::f64::consts::PI).abs() < 1e-6);
        for (a, b) in guide
            .segments()
            .iter()
            .zip(guide.segments().iter().cycle().skip(1))
        {
            assert!(
                a.tangent_at(1.)
                    .unwrap()
                    .get()
                    .distance(b.tangent_at(0.).unwrap().get())
                    < 1e-6
            );
        }
    }
}
