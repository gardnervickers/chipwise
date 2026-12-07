//! Explicit dimensions describe the stock to clear around a straight centerline.
use super::SurfaceTargets;
use crate::{
    Operation,
    spec::{heights, params},
};
use chipwise_geom::Point2;
use serde_json::{Value, json};

pub(super) fn authored(
    op: &Operation,
    points: &[[f64; 3]],
    closed: bool,
    surface: &SurfaceTargets<'_>,
) -> Result<Option<Value>, String> {
    let width = op.overrides.get(params::SLOT_WIDTH.key());
    let start = op.overrides.get(params::SLOT_START_END.key());
    let finish = op.overrides.get(params::SLOT_FINISH_END.key());
    if [width, start, finish].iter().all(Option::is_none) {
        return Ok(None);
    }
    if closed {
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
    let heights = heights::resolve_for(&op.kind, &op.overrides, surface.setup)?;
    let floor = heights
        .as_ref()
        .and_then(|h| h.at(heights::Slot::Bottom))
        .or_else(|| params::FLOOR_Z.decode(op.overrides.get(params::FLOOR_Z.key())))
        .unwrap_or(points[0][2]);
    let top = heights
        .as_ref()
        .and_then(|h| h.at(heights::Slot::Top))
        .or_else(|| surface.setup["stock"]["max"][2].as_f64())
        .ok_or("Missing slot stock top.")?;
    if floor >= top {
        return Err("The slot bottom must be below its top. Pick a bottom height or a centerline at the slot floor.".into());
    }
    let overall =
        length + ends.iter().filter(|end| end.as_str() == "round").count() as f64 * width / 2.;
    Ok(Some(
        json!({"kind":crate::spec::targets::SLOT,"a":a.to_array(),"b":b.to_array(),"width":width,"length":overall,"ends":ends,
        "rim_z":top,"top_z":top,"floor_z":floor}),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Bounds, Part};

    #[test]
    fn authored_centerline_requires_both_ends_and_preserves_directed_end_shapes() {
        let part = Part {
            chamfer_surface: None,
            sha256: String::new(),
            bbox: Bounds {
                min: [0.; 3],
                max: [60.; 3],
            },
            analysis: Value::Null,
            mesh: Value::Null,
        };
        let setup = json!({"stock":{"max":[60,60,0]}});
        let surface = SurfaceTargets::new(&part, &setup);
        let mut op = Operation {
            kind: crate::spec::targets::SLOT.into(),
            ..Default::default()
        };
        let points = [[40., 20., -4.], [30., 10., -4.], [25., 5., -4.]];
        assert!(authored(&op, &points, false, &surface).unwrap().is_none());
        op.overrides
            .insert(params::SLOT_WIDTH.key().into(), json!(8));
        op.overrides
            .insert(params::SLOT_START_END.key().into(), json!("open"));
        assert!(authored(&op, &points, false, &surface).is_err());
        op.overrides
            .insert(params::SLOT_FINISH_END.key().into(), json!("round"));
        let slot = authored(&op, &points, false, &surface).unwrap().unwrap();
        assert_eq!(slot["ends"], json!(["open", "round"]));
        assert_eq!(slot["a"], json!([40., 20.]));
        assert_eq!(slot["b"], json!([25., 5.]));
        assert_eq!(slot["floor_z"], -4.);
        assert_eq!(slot["top_z"], 0.);
        assert!(authored(&op, &points, true, &surface).is_err());
        assert!(
            authored(
                &op,
                &[points[0], [29., 13., -4.], points[2]],
                false,
                &surface
            )
            .is_err()
        );
    }
}
