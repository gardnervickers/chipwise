//! Measurements for the saddle example's single ball-nose finishing tool.
//!
//! Engagement samples the leading half of rings on the lower hemisphere
//! against historical dexel occupancy from decoded NC. Stock pitch, ring
//! spacing and time sampling can miss contact or register grazing contact.
//! The probe omits the cylindrical flute above the ball. The zero-removal
//! measure counts NC lines with no attributed cutting volume. It cannot
//! distinguish air travel within a line that also removed material.

use std::f64::consts::PI;

use chipwise::verify::Simulation;
use chipwise_geom::Vec3;
use chipwise_sim::motion::JointMove;
use serde_json::{Value, json};

const AXIAL_RINGS: usize = 8;
const ANGULAR_SAMPLES: usize = 36;
const SAMPLE_PERIOD_S: f64 = 0.05;
const MAX_POSES: usize = 1_024;

pub fn measure(setup: &Simulation, radius: f64) -> Value {
    if !setup.posted() || !setup.stock_chain_complete() {
        return Value::Null;
    }
    let stock = setup.stock();
    let removed = stock.removed_volume_by_line();
    let mut moves = Vec::new();
    let mut cut_time_s = 0.0;
    let mut zero_removal_line_time_s = 0.0;
    for movement in &setup.motion().moves {
        // Posted NC can omit semantic tags. Include all feed motion except
        // explicit non-cutting moves, including untagged feeds and entries.
        if movement.is_non_cutting() || movement.tool.is_none() {
            continue;
        }
        let duration_s = movement.t1 - movement.t0;
        if duration_s <= 0.0 {
            continue;
        }
        moves.push((cut_time_s, movement));
        cut_time_s += duration_s;
        if removed.get(&movement.line).copied().unwrap_or(0.0) == 0.0 {
            zero_removal_line_time_s += duration_s;
        }
    }

    let mut readings = Vec::new();
    if radius.is_finite() && radius > 0.0 && cut_time_s > 0.0 {
        let poses = ((cut_time_s / SAMPLE_PERIOD_S).ceil() as usize).clamp(1, MAX_POSES);
        let weight_s = cut_time_s / poses as f64;
        let mut move_index = 0;
        for i in 0..poses {
            let midpoint_s = (i as f64 + 0.5) * weight_s;
            while move_index + 1 < moves.len() && moves[move_index + 1].0 <= midpoint_s {
                move_index += 1;
            }
            let (prior_time_s, movement) = moves[move_index];
            let time_s = (movement.t0 + midpoint_s - prior_time_s).clamp(movement.t0, movement.t1);
            if let Some(angle_deg) = leading_angle_deg(setup, movement, time_s, radius) {
                readings.push((angle_deg, weight_s));
            }
        }
    }
    let peak_deg = readings.iter().map(|reading| reading.0).reduce(f64::max);
    let p95_deg = weighted_p95(&mut readings);
    let engagement_sampled_time_s = readings.iter().map(|reading| reading.1).sum::<f64>();
    json!({
        "removed_stock_mm3": removed.values().sum::<f64>(),
        "remaining_stock_mm3": stock.summary.remaining_mm3,
        "eligible_feed_time_s": cut_time_s,
        "zero_removal_line_time_s": zero_removal_line_time_s,
        "zero_removal_line_time_fraction": (cut_time_s > 0.0)
            .then(|| zero_removal_line_time_s / cut_time_s),
        "sampled_ball_engagement_peak_deg": peak_deg,
        "sampled_ball_engagement_time_p95_deg": p95_deg,
        "engagement_pose_samples": readings.len(),
        "engagement_sampled_time_s": engagement_sampled_time_s,
    })
}

fn leading_angle_deg(
    setup: &Simulation,
    movement: &JointMove,
    time_s: f64,
    radius: f64,
) -> Option<f64> {
    let machine = &*setup.replay().machine;
    let mut low = 0.0;
    let mut high = 1.0;
    for _ in 0..24 {
        let mid = (low + high) * 0.5;
        if movement.time_at(mid) < time_s {
            low = mid;
        } else {
            high = mid;
        }
    }
    let fraction = (low + high) * 0.5;
    let before = movement.pose(machine, (fraction - 1e-4).max(0.0));
    let after = movement.pose(machine, (fraction + 1e-4).min(1.0));
    let pose = movement.pose(machine, fraction);
    let tip = Vec3::from_array(pose.tip);
    let axis = Vec3::from_array(pose.axis);
    let delta = Vec3::from_array(after.tip) - Vec3::from_array(before.tip);
    let forward = (delta - axis * delta.dot(axis)).try_normalize()?;
    let side = axis.cross(forward);
    let stock = setup.stock();
    let most_contacts = (0..AXIAL_RINGS)
        .map(|ring| {
            let height = radius * (ring as f64 + 0.5) / AXIAL_RINGS as f64;
            let ring_radius = (height * (2.0 * radius - height)).sqrt();
            let center = tip + axis * height;
            (0..ANGULAR_SAMPLES)
                .filter(|&sample| {
                    let angle = PI * ((sample as f64 + 0.5) / ANGULAR_SAMPLES as f64 - 0.5);
                    let (sin, cos) = angle.sin_cos();
                    let point = center + ring_radius * (cos * forward + sin * side);
                    stock.contains(point.to_array(), time_s)
                })
                .count()
        })
        .max()
        .unwrap_or_default();
    Some(180.0 * most_contacts as f64 / ANGULAR_SAMPLES as f64)
}

/// Inverse weighted empirical CDF at 0.95. Weights are positive seconds.
fn weighted_p95(readings: &mut [(f64, f64)]) -> Option<f64> {
    let threshold_s = readings.iter().map(|reading| reading.1).sum::<f64>() * 0.95;
    readings.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut cumulative_s = 0.0;
    for &(angle, seconds) in readings.iter() {
        cumulative_s += seconds;
        if cumulative_s >= threshold_s {
            return Some(angle);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::weighted_p95;

    #[test]
    fn p95_weights_by_duration() {
        assert_eq!(weighted_p95(&mut [(80.0, 1.0), (10.0, 19.0)]), Some(10.0));
        assert_eq!(weighted_p95(&mut [(80.0, 2.0), (10.0, 18.0)]), Some(80.0));
        assert_eq!(weighted_p95(&mut []), None);
    }
}
