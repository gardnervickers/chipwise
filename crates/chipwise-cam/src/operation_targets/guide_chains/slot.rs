//! Explicit dimensions describe the stock to clear around a straight centerline.
use super::DirectedCurve;
use crate::{
    Operation,
    spec::{heights, params},
};
use chipwise_geom::Point2;
use serde_json::{Value, json};

pub(super) fn authored(
    op: &Operation,
    guide: &DirectedCurve,
    setup: &Value,
) -> Result<Option<Value>, String> {
    let width = op.overrides.get(params::SLOT_WIDTH.key());
    let start = op.overrides.get(params::SLOT_START_END.key());
    let finish = op.overrides.get(params::SLOT_FINISH_END.key());
    if [width, start, finish].iter().all(Option::is_none) {
        return Ok(None);
    }
    if guide.closed {
        return Err("Centerline width and end shapes apply to an open, straight slot guide. Clear these settings to use a closed floor outline.".into());
    }
    let width = params::SLOT_WIDTH
        .decode(width)
        .filter(|v| *v > 0.)
        .ok_or("Enter a positive width for the centerline slot.")?;
    let end = |v: Option<&Value>| {
        v.and_then(Value::as_str)
            .filter(|v| matches!(*v, "open" | "square" | "round"))
            .map(str::to_owned)
            .ok_or("Select round, square, or open at each end of the centerline slot.")
    };
    let ends = [end(start)?, end(finish)?];
    let points = &guide.points;
    let xy = |p: &[f64; 3]| Point2::new(p[0], p[1]);
    let (a, b) = (xy(&points[0]), xy(points.last().unwrap()));
    let length = a.distance(b);
    if length < 0.001 {
        return Err("A slot centerline must have two distinct endpoints.".into());
    }
    let axis = (b - a) / length;
    let parameters: Vec<_> = points.iter().map(|p| (xy(p) - a).dot(axis)).collect();
    if points
        .iter()
        .any(|p| (xy(p) - a).dot(axis.perp()).abs() > 0.001)
        || parameters.windows(2).any(|pair| pair[0] > pair[1] + 1e-6)
    {
        return Err("Pick a straight, continuous centerline for this slot.".into());
    }
    straight(op, setup, [a, b], width, ends, points[0][2]).map(Some)
}

pub(super) fn levels(op: &Operation, setup: &Value, z: Option<f64>) -> Result<(f64, f64), String> {
    let heights = heights::resolve_for(op.kind, &op.overrides, setup)?;
    let floor = heights
        .as_ref()
        .and_then(|h| h.at(heights::Slot::Bottom))
        .or_else(|| params::FLOOR_Z.decode(op.overrides.get(params::FLOOR_Z.key())))
        .or(z)
        .ok_or("Set the slot bottom Z in Heights for an XY guide.")?;
    let top = heights
        .as_ref()
        .and_then(|h| h.at(heights::Slot::Top))
        .or_else(|| setup["stock"]["max"][2].as_f64())
        .ok_or("Missing slot stock top.")?;
    if floor >= top {
        return Err("The slot bottom must be below its top. Pick a bottom height or a centerline at the slot floor.".into());
    }
    Ok((top, floor))
}

/// A straight slot along `a`–`b`, its floor from the heights, the floor
/// setting or `z`, and its top from the heights or the stock.
pub(super) fn straight(
    op: &Operation,
    setup: &Value,
    [a, b]: [Point2; 2],
    width: f64,
    ends: [String; 2],
    z: f64,
) -> Result<Value, String> {
    let (top, floor) = levels(op, setup, Some(z))?;
    // The tangential extension carries each open end on past the mouth.
    let extension = super::tangential_extension(op)?;
    let outward = (b - a) / a.distance(b).max(f64::MIN_POSITIVE);
    let a = if ends[0] == "open" {
        a - outward * extension
    } else {
        a
    };
    let b = if ends[1] == "open" {
        b + outward * extension
    } else {
        b
    };
    let overall = a.distance(b)
        + ends.iter().filter(|end| end.as_str() == "round").count() as f64 * width / 2.;
    Ok(
        json!({"kind":crate::spec::targets::SLOT,"a":a.to_array(),"b":b.to_array(),"width":width,"length":overall,"ends":ends,
        "rim_z":top,"top_z":top,"floor_z":floor}),
    )
}

/// A slot through the side of the part, from its picked floor outline: a
/// rectangle whose ends lie on the part's outline (open) and whose sides
/// are its walls. An end inside the part is square. `None` for any other
/// outline, or a rectangle with no end on the part's outline.
pub(super) fn open_floor(
    op: &Operation,
    guide: &DirectedCurve,
    setup: &Value,
) -> Result<Option<Value>, String> {
    const SAME: f64 = 1e-3;
    if !guide.closed {
        return Ok(None);
    }
    let xy = |p: &[f64; 3]| Point2::new(p[0], p[1]);
    // The outline's corners: the points where it turns.
    let mut ring: Vec<Point2> = guide.points.iter().map(xy).collect();
    if ring.len() > 1 && ring[0].distance(*ring.last().unwrap()) < SAME {
        ring.pop();
    }
    let n = ring.len();
    let corners: Vec<Point2> = (0..n)
        .filter(|&i| {
            let (before, here, after) = (ring[(i + n - 1) % n], ring[i], ring[(i + 1) % n]);
            let (u, v) = (here - before, after - here);
            u.length() > SAME
                && v.length() > SAME
                && u.perp().dot(v).abs() > SAME * u.length().max(v.length())
        })
        .map(|i| ring[i])
        .collect();
    let [p0, p1, p2, p3] = corners.as_slice() else {
        return Ok(None);
    };
    let sides = [[*p0, *p1], [*p1, *p2], [*p2, *p3], [*p3, *p0]];
    let square = (0..4).all(|i| {
        let (u, v) = (
            sides[i][1] - sides[i][0],
            sides[(i + 1) % 4][1] - sides[(i + 1) % 4][0],
        );
        u.dot(v).abs() < SAME * u.length() * v.length()
    });
    if !square {
        return Ok(None);
    }
    let bounds = if setup["part_bounds"].is_object() {
        &setup["part_bounds"]
    } else {
        &setup["stock"]
    };
    // A side along one of the part's outer faces.
    let open = |[a, b]: [Point2; 2]| {
        (0..2).any(|i| {
            ["min", "max"].iter().any(|key| {
                bounds[key][i].as_f64().is_some_and(|edge| {
                    (a.to_array()[i] - edge).abs() < SAME && (b.to_array()[i] - edge).abs() < SAME
                })
            })
        })
    };
    let Some(ends) = [[sides[0], sides[2]], [sides[1], sides[3]]]
        .into_iter()
        .find(|pair| pair.iter().any(|side| open(*side)))
    else {
        return Ok(None);
    };
    let middle = |[a, b]: [Point2; 2]| Point2::new((a.x + b.x) / 2., (a.y + b.y) / 2.);
    let shape = |side: [Point2; 2]| if open(side) { "open" } else { "square" }.to_owned();
    straight(
        op,
        setup,
        [middle(ends[0]), middle(ends[1])],
        ends[0][0].distance(ends[0][1]),
        [shape(ends[0]), shape(ends[1])],
        guide.points[0][2],
    )
    .map(Some)
}

/// A slot from the top edges of its two walls, each picked as an open
/// chain: two parallel straight lines at one height. Its width is their
/// spacing, its length where both run, each end open on the part's outline
/// and square inside it, and its floor at `floor` unless set. `None` when
/// the two are not such a pair.
pub(super) fn between_rims(
    op: &Operation,
    rims: [&DirectedCurve; 2],
    floor: f64,
    setup: &Value,
) -> Result<Option<Value>, String> {
    const SAME: f64 = 1e-3;
    let xy = |p: &[f64; 3]| Point2::new(p[0], p[1]);
    let line = |rim: &DirectedCurve| {
        let (a, b) = (xy(&rim.points[0]), xy(rim.points.last()?));
        let length = a.distance(b);
        let straight = !rim.closed
            && length > SAME
            && rim.points.iter().all(|p| {
                ((xy(p) - a).perp_dot(b - a) / length).abs() < SAME
                    && (p[2] - rim.points[0][2]).abs() < SAME
            });
        straight.then_some((a, (b - a) / length))
    };
    let (Some((a, axis)), Some((other, other_axis))) = (line(rims[0]), line(rims[1])) else {
        return Ok(None);
    };
    if axis.perp_dot(other_axis).abs() > SAME
        || (rims[0].points[0][2] - rims[1].points[0][2]).abs() > SAME
    {
        return Ok(None);
    }
    let width = (other - a).dot(axis.perp()).abs();
    if width < SAME {
        return Ok(None);
    }
    let span = |rim: &DirectedCurve| {
        let ends = [&rim.points[0], rim.points.last().unwrap()].map(|p| (xy(p) - a).dot(axis));
        [ends[0].min(ends[1]), ends[0].max(ends[1])]
    };
    let (first, second) = (span(rims[0]), span(rims[1]));
    let (start, end) = (first[0].max(second[0]), first[1].min(second[1]));
    if end - start < SAME {
        return Ok(None);
    }
    // The centreline runs midway between the two walls.
    let across = axis.perp() * ((other - a).dot(axis.perp()) / 2.);
    let at = |t: f64| a + axis * t + across;
    let bounds = if setup["part_bounds"].is_object() {
        &setup["part_bounds"]
    } else {
        &setup["stock"]
    };
    let shape = |point: Point2| {
        let on_outline = (0..2).any(|i| {
            ["min", "max"].iter().any(|key| {
                bounds[key][i]
                    .as_f64()
                    .is_some_and(|edge| (point.to_array()[i] - edge).abs() < SAME)
            })
        });
        if on_outline { "open" } else { "square" }.to_owned()
    };
    let (from, to) = (at(start), at(end));
    straight(
        op,
        setup,
        [from, to],
        width,
        [shape(from), shape(to)],
        floor,
    )
    .map(Some)
}

/// The first and last straight runs of an open chain round a slot's rim,
/// when they run parallel: the slot's two walls. `None` for a chain with
/// fewer than two runs or whose end runs are not parallel.
pub(super) fn opposing_runs(rim: &DirectedCurve) -> Option<[DirectedCurve; 2]> {
    const SAME: f64 = 1e-3;
    let points = &rim.points;
    let xy = |p: &[f64; 3]| Point2::new(p[0], p[1]);
    // Split where the chain turns.
    let mut runs: Vec<Vec<[f64; 3]>> = vec![vec![*points.first()?]];
    for window in points.windows(3) {
        let (u, v) = (
            xy(&window[1]) - xy(&window[0]),
            xy(&window[2]) - xy(&window[1]),
        );
        runs.last_mut()?.push(window[1]);
        if u.length() > SAME
            && v.length() > SAME
            && u.perp_dot(v).abs() > SAME * u.length() * v.length()
        {
            runs.push(vec![window[1]]);
        }
    }
    runs.last_mut()?.push(*points.last()?);
    if runs.len() < 2 {
        return None;
    }
    let direction = |run: &[[f64; 3]]| {
        let (a, b) = (xy(run.first()?), xy(run.last()?));
        (a.distance(b) > SAME).then(|| (b - a) / a.distance(b))
    };
    let (first, last) = (runs.first()?, runs.last()?);
    if direction(first)?.perp_dot(direction(last)?).abs() > SAME {
        return None;
    }
    Some([first.clone(), last.clone()].map(|points| DirectedCurve {
        points,
        closed: false,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spec::OpKind;

    #[test]
    fn authored_centerline_requires_both_ends_and_preserves_directed_end_shapes() {
        let setup = json!({"stock":{"max":[60,60,0]}});
        let mut op = Operation::new(OpKind::Slot);
        let points = [[40., 20., -4.], [30., 10., -4.], [25., 5., -4.]];
        let guide = DirectedCurve {
            points: points.to_vec(),
            closed: false,
        };
        assert!(authored(&op, &guide, &setup).unwrap().is_none());
        op.overrides
            .insert(params::SLOT_WIDTH.key().into(), json!(8));
        op.overrides
            .insert(params::SLOT_START_END.key().into(), json!("open"));
        assert!(authored(&op, &guide, &setup).is_err());
        op.overrides
            .insert(params::SLOT_FINISH_END.key().into(), json!("round"));
        let slot = authored(&op, &guide, &setup).unwrap().unwrap();
        assert_eq!(slot["ends"], json!(["open", "round"]));
        assert_eq!(slot["a"], json!([40., 20.]));
        assert_eq!(slot["b"], json!([25., 5.]));
        assert_eq!(slot["floor_z"], -4.);
        assert_eq!(slot["top_z"], 0.);
        let closed = DirectedCurve {
            points: vec![points[0], points[1], points[2], points[0]],
            closed: true,
        };
        assert!(authored(&op, &closed, &setup).is_err());
        let kink = DirectedCurve {
            points: vec![points[0], [29., 13., -4.], points[2]],
            closed: false,
        };
        assert!(authored(&op, &kink, &setup).is_err());
    }
}

#[cfg(test)]
mod open_floor_tests {
    use super::*;
    use crate::spec::OpKind;
    use crate::{OperationTargets, operation_targets::SurfaceTargets};

    /// The split-slot coupon's floor outline, picked whole, is a slot open
    /// at both ends: 10 wide, along X across the 40 mm block, its floor 12
    /// below the top.
    #[test]
    fn a_slot_through_the_part_is_read_from_its_floor_outline() {
        let part = crate::analyse_step(include_bytes!(
            "../../../../../cam/fixtures/coupons/split-slot.step"
        ))
        .unwrap();
        let floor = part.analysis["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|face| {
                face["kind"] == "plane"
                    && face["centroid"][2]
                        .as_f64()
                        .is_some_and(|z| (z - 8.).abs() < 1e-6)
            })
            .unwrap()["id"]
            .as_u64()
            .unwrap() as usize;
        let setup = json!({
            "origin_model": [0, 0, 0],
            "rotation": [[1, 0, 0], [0, 1, 0], [0, 0, 1]],
            "stock": {"min": [-21, -13, 0], "max": [21, 13, 20]},
            "part_bounds": {"min": [-20, -12, 0], "max": [20, 12, 20]},
        });
        let operation = Operation {
            targets: Some(OperationTargets {
                chains: part.face_chains(floor).unwrap()[..1].to_vec(),
                ..Default::default()
            }),
            ..Operation::new(OpKind::Slot)
        };
        let slot = crate::operation_targets::geometry(
            &operation,
            &[],
            &SurfaceTargets::new(&part, &setup),
        )
        .unwrap();
        assert_eq!(slot["ends"], json!(["open", "open"]), "{slot}");
        assert!(
            (slot["width"].as_f64().unwrap() - 10.).abs() < 1e-6,
            "{slot}"
        );
        assert!(
            (slot["length"].as_f64().unwrap() - 40.).abs() < 1e-6,
            "{slot}"
        );
        assert_eq!(slot["floor_z"], 8.);
        assert_eq!(slot["top_z"], 20.);
        let ends: Vec<[f64; 2]> = ["a", "b"]
            .iter()
            .map(|key| serde_json::from_value(slot[key].clone()).unwrap())
            .collect();
        assert!(
            ends.iter()
                .all(|end| end[1].abs() < 1e-6 && (end[0].abs() - 20.).abs() < 1e-6)
        );
        // Picked instead by the top edges of its two walls: the same slot,
        // its floor where the walls end.
        let rims: Vec<crate::GeometryChain> = part.mesh["edges"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .filter(|(_, edge)| {
                let points: Vec<f64> = serde_json::from_value((*edge).clone()).unwrap();
                points
                    .chunks_exact(3)
                    .all(|p| (p[2] - 20.).abs() < 1e-6 && (p[1].abs() - 5.).abs() < 1e-6)
            })
            .map(|(id, _)| crate::GeometryChain {
                edges: vec![format!("edge-{id}")],
                closed: false,
                ..Default::default()
            })
            .collect();
        assert_eq!(rims.len(), 2);
        let operation = Operation {
            targets: Some(OperationTargets {
                chains: rims,
                ..Default::default()
            }),
            ..operation
        };
        let picked = crate::operation_targets::geometry(
            &operation,
            &[],
            &SurfaceTargets::new(&part, &setup),
        )
        .unwrap();
        assert_eq!(picked["ends"], json!(["open", "open"]), "{picked}");
        assert!(
            (picked["width"].as_f64().unwrap() - 10.).abs() < 1e-6,
            "{picked}"
        );
        assert!(
            (picked["floor_z"].as_f64().unwrap() - 8.).abs() < 1e-6,
            "{picked}"
        );
    }

    /// A rectangle with neither end on the part's outline is a pocket, not
    /// a slot through the side.
    #[test]
    fn an_enclosed_rectangle_is_not_an_open_slot() {
        let guide = DirectedCurve {
            points: vec![
                [-5., -2., 3.],
                [5., -2., 3.],
                [5., 2., 3.],
                [-5., 2., 3.],
                [-5., -2., 3.],
            ],
            closed: true,
        };
        let setup =
            json!({"stock":{"max":[20,20,10]},"part_bounds":{"min":[-20,-20,0],"max":[20,20,10]}});
        let op = Operation::new(OpKind::Slot);
        assert!(open_floor(&op, &guide, &setup).unwrap().is_none());
        // Run out to one side, it is open there and square at its other end.
        let guide = DirectedCurve {
            points: vec![
                [-20., -2., 3.],
                [5., -2., 3.],
                [5., 2., 3.],
                [-20., 2., 3.],
                [-20., -2., 3.],
            ],
            closed: true,
        };
        let slot = open_floor(&op, &guide, &setup).unwrap().unwrap();
        assert_eq!(slot["ends"], json!(["square", "open"]), "{slot}");
        assert_eq!(slot["width"], 4.);
    }
}

#[cfg(test)]
mod rim_tests {
    use super::*;
    use crate::spec::OpKind;

    /// The top edges of the split slot's two walls make a slot 10 wide and
    /// 40 long, open at both ends, down to the floor the walls reach.
    #[test]
    fn two_rim_edges_make_a_slot_between_them() {
        let setup =
            json!({"stock":{"max":[20,12,20]},"part_bounds":{"min":[-20,-12,0],"max":[20,12,20]}});
        let op = Operation::new(OpKind::Slot);
        let rim = |y: f64, reversed: bool| {
            let mut points = vec![[-20., y, 20.], [0., y, 20.], [20., y, 20.]];
            if reversed {
                points.reverse();
            }
            DirectedCurve {
                points,
                closed: false,
            }
        };
        let (near, far) = (rim(-5., false), rim(5., true));
        let slot = between_rims(&op, [&near, &far], 8., &setup)
            .unwrap()
            .unwrap();
        assert_eq!(slot["ends"], json!(["open", "open"]), "{slot}");
        assert_eq!(slot["width"], 10.);
        assert_eq!(slot["length"], 40.);
        assert_eq!(slot["a"], json!([-20., 0.]));
        assert_eq!(slot["b"], json!([20., 0.]));
        assert_eq!(slot["floor_z"], 8.);
        assert_eq!(slot["top_z"], 20.);
        // Not parallel: no slot.
        let skew = DirectedCurve {
            points: vec![[-20., -5., 20.], [20., 0., 20.]],
            closed: false,
        };
        assert!(
            between_rims(&op, [&skew, &far], 8., &setup)
                .unwrap()
                .is_none()
        );
    }

    /// The slots coupon's 12 mm open slot picked as one chain round its rim:
    /// a side, the square end inside the part and the other side. Its end
    /// runs are the walls, and the slot is open where it leaves the part.
    #[test]
    fn one_rim_chain_round_an_open_slot_makes_the_slot() {
        let setup =
            json!({"stock":{"max":[21,21,16]},"part_bounds":{"min":[-20,-20,0],"max":[20,20,16]}});
        let op = Operation::new(OpKind::Slot);
        let rim = DirectedCurve {
            points: vec![
                [-20., -14., 16.],
                [-6., -14., 16.],
                [8., -14., 16.],
                [8., -8., 16.],
                [8., -2., 16.],
                [-20., -2., 16.],
            ],
            closed: false,
        };
        let [near, far] = opposing_runs(&rim).unwrap();
        let slot = between_rims(&op, [&near, &far], 5., &setup)
            .unwrap()
            .unwrap();
        assert_eq!(slot["width"], 12.);
        assert_eq!(slot["a"], json!([-20., -8.]));
        assert_eq!(slot["b"], json!([8., -8.]));
        assert_eq!(slot["ends"], json!(["open", "square"]), "{slot}");
        assert_eq!(slot["floor_z"], 5.);
        // A tangential extension carries the open mouth on past the part.
        let mut extended = op.clone();
        extended
            .overrides
            .insert(params::TANGENTIAL_EXTENSION.key().into(), json!(2.0));
        let slot = between_rims(&extended, [&near, &far], 5., &setup)
            .unwrap()
            .unwrap();
        assert_eq!(slot["a"], json!([-22., -8.]));
        assert_eq!(slot["b"], json!([8., -8.]));
        // An L round a corner has no opposing walls.
        let corner = DirectedCurve {
            points: vec![[-20., -14., 16.], [8., -14., 16.], [8., -2., 16.]],
            closed: false,
        };
        assert!(opposing_runs(&corner).is_none());
    }
}
