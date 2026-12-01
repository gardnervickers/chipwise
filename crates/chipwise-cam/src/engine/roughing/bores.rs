//! Map recognized cylindrical hole stages to an aligned roughing chart.

use chipwise_geom::{Frame, Part as PartFrame, PointIn, Rigid, Unit3, Vec3, VecIn};
use chipwise_ops_prismatic::adaptive::PlanarBore;
use serde_json::Value;

use crate::{Part, plan::steps_of};

pub(super) fn model_bores<F: Frame>(
    part: &Part,
    work_from_part: Rigid<PartFrame, F>,
) -> Vec<PlanarBore> {
    let mut bores = Vec::new();
    for feature in part.analysis["features"].as_array().into_iter().flatten() {
        if feature["family"] != "holes" {
            continue;
        }
        let record = &feature["record"];
        let Some(axis) = vector(&record["axis"]).and_then(Unit3::new) else {
            continue;
        };
        let axis = work_from_part
            .apply_vec(VecIn::new(axis.get()))
            .into_inner();
        if axis.truncate().length() > 1e-5 {
            continue;
        }
        let (Some(location), Some(diameter), Some(depth), Ok(steps)) = (
            vector(&record["location"]),
            record["diameter"].as_f64(),
            record["depth"].as_f64(),
            steps_of(record),
        ) else {
            continue;
        };
        let mouth = work_from_part
            .apply_point(PointIn::new(location))
            .into_inner();
        let mut end = mouth.z;
        for (diameter, depth) in steps.into_iter().chain([(diameter, depth)]) {
            let next = end + axis.z * depth;
            if diameter.is_finite() && diameter > 0.0 && depth.is_finite() && depth > 0.0 {
                bores.push(PlanarBore {
                    centre: mouth.truncate(),
                    radius: diameter / 2.0,
                    top: end.max(next),
                    bottom: end.min(next),
                });
            }
            end = next;
        }
    }
    bores.sort_by(|a, b| {
        a.centre
            .x
            .total_cmp(&b.centre.x)
            .then(a.centre.y.total_cmp(&b.centre.y))
            .then(b.top.total_cmp(&a.top))
    });
    bores
}

fn vector(value: &Value) -> Option<Vec3> {
    serde_json::from_value::<[f64; 3]>(value.clone())
        .ok()
        .map(Vec3::from_array)
        .filter(|point| point.is_finite())
}
