//! Machine-readable evidence for the residue map. Uses the replay's spans
//! and scored strokes directly, without resweeping either toolpath.
use serde_json::{Value, json, to_value};

use super::{Evaluation, Frame, grid::CELLS_PER_RADIUS};
use crate::section::{Level, MoveKind, Point, bounds};

pub(crate) fn receipt(
    level: &Level,
    kernel: &Evaluation,
    patched: &Evaluation,
) -> Result<Value, String> {
    let frame = Frame::new(level, &level.before_path)?;
    let in_radii = |p: Point| {
        frame
            .local(p)
            .map(|v| v * frame.mm_per_unit / level.tool_radius)
    };
    let section = &level.section;
    let rings = |loops: &[Vec<Point>]| {
        loops
            .iter()
            .map(|ring| {
                let mut local: Vec<_> = ring.iter().copied().map(in_radii).collect();
                if frame.reflected
                    && let Some(rest) = local.get_mut(1..)
                {
                    rest.reverse();
                }
                local
            })
            .collect::<Vec<_>>()
    };
    let stock = rings(&section.stock_polylines);
    let protected = rings(&section.protected_polylines);
    let origin = bounds(&stock)
        .or_else(|| bounds(&protected))
        .map_or([0.0; 2], |(low, _)| low);
    let to_cells = |p| {
        let q = in_radii(p);
        let cell = std::array::from_fn::<_, 2, _>(|i| (q[i] - origin[i]) * CELLS_PER_RADIUS);
        if cell.iter().any(|v| (v - v.round()).abs() > 1e-5) {
            return Err("replay spans do not share the section lattice".to_string());
        }
        Ok(cell.map(|v| v.round() as i32))
    };
    let path_data = |evaluation: &Evaluation| -> Result<Value, String> {
        let spans: Vec<_> = evaluation
            .reachable_residue_spans
            .iter()
            .map(|quad| {
                let [left, row] = to_cells(quad[3])?;
                let [right, top] = to_cells(quad[1])?;
                if top != row + 1 || right <= left {
                    return Err("replay span is not a horizontal row".to_string());
                }
                Ok([row, left, right])
            })
            .collect::<Result<_, _>>()?;
        let strokes: Vec<(usize, MoveKind, Point, Point, f64)> = evaluation
            .strokes
            .iter()
            .filter_map(|s| {
                s.engagement_deg.map(|load| {
                    (
                        s.chord_index,
                        s.kind,
                        in_radii(s.from),
                        in_radii(s.to),
                        load,
                    )
                })
            })
            .collect();
        Ok(json!({
            "area_mm2": evaluation.metrics.reachable_residue_mm2,
            "spans": spans,
            "strokes": to_value(strokes).map_err(|error| error.to_string())?,
            "passes": &evaluation.orderliness.passes,
        }))
    };
    let edges: Vec<_> = section
        .edges
        .iter()
        .map(|edge| {
            (
                &edge.kind,
                edge.points
                    .iter()
                    .copied()
                    .map(in_radii)
                    .collect::<Vec<_>>(),
            )
        })
        .collect();
    let world_chart = std::env::var_os("S5_TRACE_LEVEL_GEOMETRY")
        .is_some_and(|v| v == "1")
        .then(|| [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]].map(in_radii));
    let mut receipt = json!({
        "level": level.level,
        "radius_mm": level.tool_radius,
        "pitch_r": CELLS_PER_RADIUS.recip(),
        "origin_r": origin,
        "stock_r": stock,
        "protected_r": protected,
        "removable_r": rings(&section.removable_polylines),
        "centre_domain_r": rings(&section.centre_domain_polylines),
        "edges_r": edges,
        "kernel": path_data(kernel)?,
        "patched": path_data(patched)?,
    });
    if let Some(chart) = world_chart {
        receipt["world_chart"] = json!(chart);
    }
    Ok(receipt)
}
