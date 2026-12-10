//! Stock a finishing toolpath leaves on its own faces beyond its allowance:
//! a skipped strip or pass. It is a quiet note on the Issues list, never a
//! danger, and material thinner than the replay resolves is not reported.

use std::{collections::BTreeMap, sync::atomic::AtomicBool};

use chipwise_cam::{
    Planned,
    spec::{
        finished_slope_reach_deg,
        settings::{LEAVE_FLOORS, LEAVE_WALLS, SLOPE_MAX, SLOPE_MIN, STOCK_TO_LEAVE},
    },
};
use chipwise_sim::verdict::{Region, Simulation};
use serde_json::{Value, json};

/// The face a finishing toolpath owns at the end of the setup, with the
/// stock it leaves there. A later toolpath on the same face takes it over.
struct Finish<'a> {
    op: &'a str,
    allowance: f64,
    /// The slopes it finishes, in degrees from flat.
    slopes: (f64, f64),
}

fn finished_faces<'a>(planned: &'a Planned, setup_id: &str) -> BTreeMap<usize, Finish<'a>> {
    let mut faces = BTreeMap::new();
    let Some(setup) = planned.plan["setups"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|setup| setup["id"] == setup_id)
    else {
        return faces;
    };
    // Faces a finish that is switched off or refused would cut: the plan
    // already says the program leaves those cuts undone.
    let mut undone = Vec::new();
    for op in setup["operations"].as_array().into_iter().flatten() {
        let (Some(kind), Some(id)) = (chipwise_cam::spec::OpKind::of(&op["kind"]), op["id"].as_str()) else {
            continue;
        };
        let Some(reach) = finished_slope_reach_deg(kind) else {
            continue;
        };
        if op["status"] != "planned" {
            undone.extend(target_faces(op));
            continue;
        }
        // What the plan already says it leaves is not said again.
        if planned
            .operation_outcomes
            .iter()
            .any(|outcome| outcome["id"] == id && outcome.declares_cuts_left_out())
        {
            continue;
        }
        let param = |key: &str| {
            let value = &op["params"][key];
            value["value"].as_f64().or(value.as_f64())
        };
        let slopes = (
            param(SLOPE_MIN.native).unwrap_or(0.0),
            param(SLOPE_MAX.native).unwrap_or(90.0).min(reach),
        );
        let allowance = [&LEAVE_WALLS, &LEAVE_FLOORS, &STOCK_TO_LEAVE]
            .into_iter()
            .filter_map(|setting| param(setting.native))
            .fold(0.0, f64::max);
        for face in target_faces(op) {
            faces.insert(
                face,
                Finish {
                    op: id,
                    allowance,
                    slopes,
                },
            );
        }
    }
    for face in undone {
        faces.remove(&face);
    }
    faces
}

fn target_faces(op: &Value) -> impl Iterator<Item = usize> + '_ {
    op["target_faces"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|id| usize::try_from(id.as_u64()?).ok())
}

pub(super) fn review(
    stock: &Simulation,
    setup_id: &str,
    planned: &Planned,
    canceled: &AtomicBool,
    issues: &mut Vec<Value>,
) -> Result<(), String> {
    let faces = finished_faces(planned, setup_id);
    if faces.is_empty() {
        return Ok(());
    }
    // Leftover thinner than the allowance, the job's tolerance and one cell
    // of the replay grid is what the finish meant to leave, or unresolved.
    let slack = planned.job.finish_tolerance_mm + stock.resolution_mm();
    let review = stock.leftover_review_where(
        |_, hit| faces.contains_key(&hit.face),
        |point, hit| {
            let Some(finish) = faces.get(&hit.face) else {
                return true;
            };
            // Material whose nearest point on the face is an edge sits in a
            // corner the cutter's own shape leaves; it is not a skipped pass.
            let offset: [f64; 3] = std::array::from_fn(|i| point[i] - hit.point[i]);
            let along = (0..3).map(|i| offset[i] * hit.normal[i]).sum::<f64>().abs();
            // Nor is stock on a slope the finish does not reach.
            let slope = chipwise_trig::acos(hit.normal[2].abs().min(1.0)).to_degrees();
            along < 0.95 * hit.distance
                || slope < finish.slopes.0
                || slope > finish.slopes.1
                || hit.distance <= finish.allowance + slack
        },
        canceled,
    )?;
    // One note per toolpath, at its deepest region. A skipped pass spans
    // the face; a speck a few cells across is the cutter's shape against a
    // blend, or the grid.
    let span = 3.0 * stock.resolution_mm();
    let mut by_op = BTreeMap::<&str, (Region, usize)>::new();
    for region in review.regions {
        let mut size: [f64; 3] = std::array::from_fn(|i| region.max[i] - region.min[i]);
        size.sort_by(f64::total_cmp);
        if size[1] < span {
            continue;
        }
        let Some(finish) = stock
            .nearest_part_surface(region.location)
            .and_then(|hit| faces.get(&hit.face))
        else {
            continue;
        };
        by_op
            .entry(finish.op)
            .and_modify(|(deepest, count)| {
                *count += 1;
                if region.max_mm > deepest.max_mm {
                    *deepest = region.clone();
                }
            })
            .or_insert((region, 1));
    }
    issues.extend(by_op.into_iter().map(|(op, (region, count))| {
        let size: [f64; 3] = std::array::from_fn(|i| region.max[i] - region.min[i]);
        json!({
            "kind":"left", "severity":"note", "code":"finish_skipped", "source":"finishedFaces",
            "message":"Part of the faces this finish targets keeps stock beyond its allowance",
            "op":op, "contact_body":"stock", "what":"", "t":region.t,
            "xyz":region.location, "depth":region.max_mm, "volumeMm3":region.volume_mm3,
            "bounds":{"min":region.min,"max":region.max}, "regionSize":size, "regionCount":count,
        })
    }));
    Ok(())
}
