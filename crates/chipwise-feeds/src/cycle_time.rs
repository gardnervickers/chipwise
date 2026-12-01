//! Estimate elapsed time from absolute toolpath endpoints and explicit machine rates.

pub mod jerk;

use crate::explain::{Explanation, LimitKind};
use crate::FeedsError;
use serde::{Deserialize, Serialize};
use std::f64::consts::TAU;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Position {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl Position {
    fn coordinates(self) -> [f64; 3] {
        [self.x, self.y, self.z]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ArcPlane {
    Xy,
    Xz,
    Yz,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Motion {
    Rapid {
        x: f64,
        y: f64,
        z: f64,
    },
    Linear {
        x: f64,
        y: f64,
        z: f64,
        feed_mm_min: f64,
    },
    Arc {
        x: f64,
        y: f64,
        z: f64,
        #[serde(default)]
        i: f64,
        #[serde(default)]
        j: f64,
        #[serde(default)]
        k: f64,
        clockwise: bool,
        plane: ArcPlane,
        feed_mm_min: f64,
    },
    Dwell {
        seconds: f64,
    },
    ToolChange {
        tool: u32,
    },
    Spindle {
        rpm: f64,
    },
    Op {
        id: String,
        name: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RapidRates {
    Uniform(f64),
    PerAxis { x: f64, y: f64, z: f64 },
}

impl RapidRates {
    fn rates(self) -> [f64; 3] {
        match self {
            Self::Uniform(rate) => [rate; 3],
            Self::PerAxis { x, y, z } => [x, y, z],
        }
    }
}

/// Rates and fixed delays for the estimate. All defaults are generic.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MachineKinematics {
    /// Any axis can rapid at 6000 mm/min by default.
    pub rapid_mm_min: RapidRates,
    /// Cutting feed cap, default 4000 mm/min.
    pub max_feed_mm_min: f64,
    /// Cutting path and individual rapid axis acceleration, default 500 mm/s².
    pub accel_mm_s2: f64,
    /// Fixed overhead for each tool change, default 8 s.
    pub tool_change_s: f64,
    /// Time per 1000 rpm of spindle speed change, default 0.25 s.
    pub spindle_accel_s_per_krpm: f64,
    /// Cutting feed multiplier applied before the machine's feed cap, default 1.0.
    pub feed_override: f64,
}

impl Default for MachineKinematics {
    fn default() -> Self {
        Self {
            rapid_mm_min: RapidRates::Uniform(6000.0),
            max_feed_mm_min: 4000.0,
            accel_mm_s2: 500.0,
            tool_change_s: 8.0,
            spindle_accel_s_per_krpm: 0.25,
            feed_override: 1.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CycleTimeRequest {
    pub motions: Vec<Motion>,
    #[serde(default)]
    pub kinematics: MachineKinematics,
    /// Absolute starting point in mm, default (0, 0, 0).
    #[serde(default)]
    pub start: Position,
    /// Estimate a nonzero speed at adjacent linear motion boundaries, default false.
    #[serde(default)]
    pub blend: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CycleTimeTotals {
    pub total_s: f64,
    pub cutting_s: f64,
    pub rapid_s: f64,
    pub dwell_s: f64,
    pub tool_change_s: f64,
    pub spindle_s: f64,
    pub cutting_distance_mm: f64,
    pub rapid_distance_mm: f64,
    pub total_distance_mm: f64,
    pub formatted: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OperationCycleTime {
    /// Null for any motions before the first operation marker.
    pub id: Option<String>,
    pub name: String,
    #[serde(flatten)]
    pub totals: CycleTimeTotals,
    pub explanations: Vec<Explanation>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CycleTime {
    #[serde(flatten)]
    pub totals: CycleTimeTotals,
    pub per_op: Vec<OperationCycleTime>,
    /// Applies to this estimator's machine model.
    pub conservative_estimate: bool,
    pub explanations: Vec<Explanation>,
}

struct CutSegment {
    distance: f64,
    speed: f64,
    /// Unit direction for a nonzero linear move.
    direction: Option<[f64; 3]>,
}

enum Event<'a> {
    Rapid([f64; 3]),
    Cut(CutSegment),
    Dwell(f64),
    ToolChange,
    Spindle(f64),
    Op { id: &'a str, name: &'a str },
}

fn magnitude(delta: [f64; 3]) -> f64 {
    delta[0].hypot(delta[1]).hypot(delta[2])
}

fn delta_from(start: &mut [f64; 3], end: [f64; 3]) -> [f64; 3] {
    let delta = std::array::from_fn(|axis| end[axis] - start[axis]);
    *start = end;
    delta
}

fn arc_length(
    delta: [f64; 3],
    offset: [f64; 3],
    plane: ArcPlane,
    clockwise: bool,
) -> Result<f64, FeedsError> {
    // Ordered plane axes are right-handed when viewed from the positive
    // normal: +Z for XY, +Y for XZ, and +X for YZ.
    let [u, v, normal] = match plane {
        ArcPlane::Xy => [0, 1, 2],
        ArcPlane::Xz => [2, 0, 1],
        ArcPlane::Yz => [1, 2, 0],
    };
    let start = [-offset[u], -offset[v]];
    let end = [delta[u] - offset[u], delta[v] - offset[v]];
    let radius = start[0].hypot(start[1]);
    let end_radius = end[0].hypot(end[1]);
    if !radius.is_finite() || radius <= 0.0 || !end_radius.is_finite() || end_radius <= 0.0 {
        return Err(FeedsError::new(
            "arc endpoints need a finite, positive radius",
        ));
    }
    if (radius - end_radius).abs() > 0.002_f64.max(radius * 0.000_01) {
        return Err(FeedsError::new(format!(
            "arc endpoint radii differ ({radius:.6} mm and {end_radius:.6} mm)"
        )));
    }

    let start_angle = start[1].atan2(start[0]);
    let end_angle = end[1].atan2(end[0]);
    let turn = if clockwise {
        start_angle - end_angle
    } else {
        end_angle - start_angle
    };
    let sweep = if delta[u] == 0.0 && delta[v] == 0.0 {
        TAU
    } else {
        turn.rem_euclid(TAU)
    };
    if sweep == 0.0 {
        return Err(FeedsError::new("arc endpoint has zero angular travel"));
    }
    Ok((radius * sweep).hypot(delta[normal]))
}

fn validate(value: f64, name: &str, allow_zero: bool) -> Result<(), FeedsError> {
    if !value.is_finite() || value < 0.0 || (!allow_zero && value == 0.0) {
        let range = if allow_zero {
            "nonnegative"
        } else {
            "positive"
        };
        return Err(FeedsError::new(format!(
            "{name} must be finite and {range}"
        )));
    }
    Ok(())
}

fn feed_speed(feed: f64, kinematics: MachineKinematics) -> Result<f64, FeedsError> {
    validate(feed, "feed_mm_min", false)?;
    let speed = (feed * kinematics.feed_override).min(kinematics.max_feed_mm_min) / 60.0;
    validate(speed, "effective feed", false)?;
    Ok(speed)
}

fn prepare_motion<'a>(
    motion: &'a Motion,
    position: &mut [f64; 3],
    kinematics: MachineKinematics,
) -> Result<Event<'a>, FeedsError> {
    let event = match *motion {
        Motion::Rapid { x, y, z } => Event::Rapid(delta_from(position, [x, y, z])),
        Motion::Linear {
            x,
            y,
            z,
            feed_mm_min,
        } => {
            let delta = delta_from(position, [x, y, z]);
            let distance = magnitude(delta);
            Event::Cut(CutSegment {
                distance,
                speed: feed_speed(feed_mm_min, kinematics)?,
                direction: (distance > 0.0).then(|| delta.map(|axis| axis / distance)),
            })
        }
        Motion::Arc {
            x,
            y,
            z,
            i,
            j,
            k,
            clockwise,
            plane,
            feed_mm_min,
        } => {
            if ![i, j, k].into_iter().all(f64::is_finite) {
                return Err(FeedsError::new("arc center offsets must be finite"));
            }
            Event::Cut(CutSegment {
                distance: arc_length(delta_from(position, [x, y, z]), [i, j, k], plane, clockwise)?,
                speed: feed_speed(feed_mm_min, kinematics)?,
                direction: None,
            })
        }
        Motion::Dwell { seconds } => {
            validate(seconds, "dwell seconds", true)?;
            Event::Dwell(seconds)
        }
        Motion::ToolChange { .. } => Event::ToolChange,
        Motion::Spindle { rpm } => {
            validate(rpm, "spindle rpm", true)?;
            Event::Spindle(rpm)
        }
        Motion::Op { ref id, ref name } => Event::Op { id, name },
    };
    if !position.iter().all(|coordinate| coordinate.is_finite()) {
        return Err(FeedsError::new("motion coordinates must be finite"));
    }
    Ok(event)
}

fn move_time(distance: f64, speed: f64, accel: f64, entry: f64, exit: f64) -> f64 {
    if distance == 0.0 {
        return 0.0;
    }
    // A triangular move reaches a lower peak when there is too little distance
    // left to accelerate to the programmed speed and then decelerate.
    let acceleration_peak =
        (accel.sqrt() * distance.sqrt()).hypot(entry.hypot(exit) * std::f64::consts::FRAC_1_SQRT_2);
    let peak = acceleration_peak.min(speed).max(entry).max(exit);
    let up = (peak - entry) / accel;
    let down = (peak - exit) / accel;
    let ramp_distance = up * (entry + (peak - entry) / 2.0) + down * (exit + (peak - exit) / 2.0);
    up + down + (distance - ramp_distance).max(0.0) / peak
}

fn blend_speeds(events: &[Event<'_>], accel: f64) -> Vec<f64> {
    let mut speeds = vec![0.0; events.len() + 1];
    for (index, pair) in events.windows(2).enumerate() {
        if let [Event::Cut(first), Event::Cut(second)] = pair {
            if let (Some(a), Some(b)) = (first.direction, second.direction) {
                let cosine: f64 = a.into_iter().zip(b).map(|(u, v)| u * v).sum();
                // cos(turn / 2) gives a continuous heuristic from straight
                // through to a full stop on a reversal.
                let corner_scale = ((1.0 + cosine.clamp(-1.0, 1.0)) / 2.0).sqrt();
                speeds[index + 1] = first.speed.min(second.speed) * corner_scale;
            }
        }
    }
    for (index, event) in events.iter().enumerate() {
        if let Event::Cut(segment) = event {
            let reachable = (speeds[index].powi(2) + 2.0 * accel * segment.distance).sqrt();
            speeds[index + 1] = speeds[index + 1].min(reachable);
        }
    }
    for (index, event) in events.iter().enumerate().rev() {
        if let Event::Cut(segment) = event {
            let reachable = (speeds[index + 1].powi(2) + 2.0 * accel * segment.distance).sqrt();
            speeds[index] = speeds[index].min(reachable);
        }
    }
    speeds
}

struct Timing<'a> {
    kinematics: MachineKinematics,
    rapid_mm_s: [f64; 3],
    blend: bool,
    rpm: f64,
    speeds: Option<Vec<f64>>,
    events: Vec<Event<'a>>,
}

impl Timing<'_> {
    fn increment(&mut self, index: usize) -> CycleTimeTotals {
        let mut change = CycleTimeTotals::default();
        let accel = self.kinematics.accel_mm_s2;
        match self.events[index] {
            Event::Rapid(delta) => {
                change.rapid_distance_mm = magnitude(delta);
                change.rapid_s = delta
                    .into_iter()
                    .zip(self.rapid_mm_s)
                    .map(|(distance, speed)| move_time(distance.abs(), speed, accel, 0.0, 0.0))
                    .fold(0.0, f64::max);
            }
            Event::Cut(ref segment) => {
                let (entry, exit) = self
                    .speeds
                    .as_ref()
                    .map_or((0.0, 0.0), |speeds| (speeds[index], speeds[index + 1]));
                change.cutting_distance_mm = segment.distance;
                change.cutting_s = move_time(segment.distance, segment.speed, accel, entry, exit);
            }
            Event::Dwell(seconds) => change.dwell_s = seconds,
            Event::ToolChange => {
                change.tool_change_s = self.kinematics.tool_change_s;
                self.rpm = 0.0;
            }
            Event::Spindle(rpm) => {
                change.spindle_s =
                    (rpm - self.rpm).abs() / 1000.0 * self.kinematics.spindle_accel_s_per_krpm;
                self.rpm = rpm;
            }
            Event::Op { .. } => {}
        }
        change
    }

    fn explanations(&self, v: &CycleTimeTotals) -> Vec<Explanation> {
        let k = self.kinematics;
        let [rx, ry, rz] = k.rapid_mm_min.rates();
        let motion_model = if self.blend {
            "uses estimated corner speeds between adjacent straight cuts"
        } else {
            "assumes a full stop at each move boundary, giving an upper estimate relative to blending the same moves"
        };
        let rows = [
            ("total_s", v.total_s, "s", LimitKind::CycleTime, format!(
                "{:.3} s ({}) adds {:.3} s cutting, {:.3} s rapid, {:.3} s dwell, {:.3} s tool changes, and {:.3} s spindle changes. The estimator {motion_model}.",
                v.total_s, v.formatted, v.cutting_s, v.rapid_s, v.dwell_s, v.tool_change_s, v.spindle_s
            ), "motion_list"),
            ("cutting_s", v.cutting_s, "s", LimitKind::MachineAcceleration, format!(
                "{:.3} s covers {:.3} mm of cutting. The estimator uses {:.3} mm/s² acceleration and caps the programmed feed times {:.3} at {:.3} mm/min.",
                v.cutting_s, v.cutting_distance_mm, k.accel_mm_s2, k.feed_override, k.max_feed_mm_min
            ), "kinematics"),
            ("rapid_s", v.rapid_s, "s", LimitKind::MachineAcceleration, format!(
                "{:.3} s sums the slowest axis time on each rapid. X, Y, and Z rates are {:.3}, {:.3}, and {:.3} mm/min with {:.3} mm/s² acceleration.",
                v.rapid_s, rx, ry, rz, k.accel_mm_s2
            ), "kinematics"),
            ("dwell_s", v.dwell_s, "s", LimitKind::StockOrGeometry, format!(
                "{:.3} s comes from the programmed dwell commands.", v.dwell_s
            ), "motion_list"),
            ("tool_change_s", v.tool_change_s, "s", LimitKind::CycleTime, format!(
                "{:.3} s allows {:.3} s for each tool change.", v.tool_change_s, k.tool_change_s
            ), "kinematics.tool_change_s"),
            ("spindle_s", v.spindle_s, "s", LimitKind::CycleTime, format!(
                "{:.3} s allows {:.3} s per 1,000 rpm of spindle speed change, starting from zero after each tool change.",
                v.spindle_s, k.spindle_accel_s_per_krpm
            ), "kinematics.spindle_accel_s_per_krpm"),
            ("cutting_distance_mm", v.cutting_distance_mm, "mm", LimitKind::StockOrGeometry, format!(
                "{:.3} mm sums the straight, curved, and helical cutting path lengths.", v.cutting_distance_mm
            ), "motion_list"),
            ("rapid_distance_mm", v.rapid_distance_mm, "mm", LimitKind::StockOrGeometry, format!(
                "{:.3} mm sums the straight-line distances between rapid endpoints.", v.rapid_distance_mm
            ), "motion_list"),
            ("total_distance_mm", v.total_distance_mm, "mm", LimitKind::StockOrGeometry, format!(
                "{:.3} mm adds {:.3} mm of cutting path and {:.3} mm between rapid endpoints.",
                v.total_distance_mm, v.cutting_distance_mm, v.rapid_distance_mm
            ), "motion_list"),
        ];
        rows.into_iter()
            .map(
                |(field, value, unit, limited_by, text, source)| Explanation {
                    field: field.into(),
                    value,
                    unit: unit.into(),
                    limited_by,
                    text,
                    source: source.into(),
                },
            )
            .collect()
    }

    fn operation(
        &self,
        id: Option<String>,
        name: String,
        mut totals: CycleTimeTotals,
    ) -> Result<OperationCycleTime, FeedsError> {
        totals.finish()?;
        Ok(OperationCycleTime {
            id,
            name,
            explanations: self.explanations(&totals),
            totals,
        })
    }
}

impl CycleTimeTotals {
    fn add(&mut self, other: &Self) {
        self.cutting_s += other.cutting_s;
        self.rapid_s += other.rapid_s;
        self.dwell_s += other.dwell_s;
        self.tool_change_s += other.tool_change_s;
        self.spindle_s += other.spindle_s;
        self.cutting_distance_mm += other.cutting_distance_mm;
        self.rapid_distance_mm += other.rapid_distance_mm;
    }

    fn finish(&mut self) -> Result<(), FeedsError> {
        self.total_s =
            self.cutting_s + self.rapid_s + self.dwell_s + self.tool_change_s + self.spindle_s;
        self.total_distance_mm = self.cutting_distance_mm + self.rapid_distance_mm;
        let rounded = self.total_s.round();
        if !rounded.is_finite() || rounded >= u64::MAX as f64 || !self.total_distance_mm.is_finite()
        {
            return Err(FeedsError::new(
                "motion list exceeds the supported time or distance range",
            ));
        }
        let seconds = rounded as u64;
        self.formatted = if seconds < 3600 {
            format!("{:02}:{:02}", seconds / 60, seconds % 60)
        } else {
            format!(
                "{}:{:02}:{:02}",
                seconds / 3600,
                (seconds / 60) % 60,
                seconds % 60
            )
        };
        Ok(())
    }
}

/// Estimates cycle time with independently timed rapid axes and trapezoidal
/// feed moves. The default exact-stop model is a conservative upper estimate
/// for the specified rates and delays relative to blending those same moves.
pub fn estimate_cycle_time(request: &CycleTimeRequest) -> Result<CycleTime, FeedsError> {
    let kinematics = request.kinematics;
    let rapid = kinematics.rapid_mm_min.rates();
    for rate in rapid {
        validate(rate / 60.0, "rapid_mm_min", false)?;
    }
    validate(kinematics.accel_mm_s2, "accel_mm_s2", false)?;
    validate(kinematics.max_feed_mm_min, "max_feed_mm_min", false)?;
    validate(kinematics.feed_override, "feed_override", false)?;
    validate(kinematics.tool_change_s, "tool_change_s", true)?;
    validate(
        kinematics.spindle_accel_s_per_krpm,
        "spindle_accel_s_per_krpm",
        true,
    )?;

    let mut position = request.start.coordinates();
    if !position.into_iter().all(f64::is_finite) {
        return Err(FeedsError::new("start coordinates must be finite"));
    }
    let events = request
        .motions
        .iter()
        .enumerate()
        .map(|(index, motion)| {
            prepare_motion(motion, &mut position, kinematics)
                .map_err(|error| FeedsError::new(format!("motion {}: {error}", index + 1)))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut timing = Timing {
        kinematics,
        rapid_mm_s: rapid.map(|rate| rate / 60.0),
        blend: request.blend,
        rpm: 0.0,
        speeds: request
            .blend
            .then(|| blend_speeds(&events, kinematics.accel_mm_s2)),
        events,
    };

    let mut per_op = Vec::new();
    let mut totals = CycleTimeTotals::default();
    let mut op_totals = CycleTimeTotals::default();
    let mut id = None;
    let mut name = "Setup".to_string();
    for index in 0..timing.events.len() {
        if let Event::Op {
            id: next_id,
            name: next_name,
        } = timing.events[index]
        {
            if index > 0 {
                per_op.push(timing.operation(id, name, std::mem::take(&mut op_totals))?);
            }
            id = Some(next_id.to_string());
            name = next_name.to_string();
        } else {
            let increment = timing.increment(index);
            totals.add(&increment);
            op_totals.add(&increment);
        }
    }
    if !timing.events.is_empty() {
        per_op.push(timing.operation(id, name, op_totals)?);
    }
    totals.finish()?;
    Ok(CycleTime {
        explanations: timing.explanations(&totals),
        totals,
        per_op,
        conservative_estimate: !request.blend,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{from_value, json};
    use std::f64::consts::FRAC_PI_2;

    fn estimate(input: serde_json::Value) -> CycleTime {
        estimate_cycle_time(&from_value(input).unwrap()).unwrap()
    }

    fn assert_near(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() < 1e-10,
            "{actual} differs from {expected}"
        );
    }

    #[test]
    fn dogleg_rapid_takes_the_slowest_axis_time() {
        let result = estimate(json!({
            "motions": [{"type":"rapid","x":30,"y":90,"z":0}],
            "kinematics": {"rapid_mm_min":{"x":7200,"y":3600,"z":3600},"accel_mm_s2":120}
        }));
        // X is triangular and takes 1 s. Y takes 0.5 s to ramp up,
        // 1 s at 60 mm/s, then 0.5 s to ramp down.
        assert_near(result.totals.rapid_s, 2.0);
        assert_near(result.totals.rapid_distance_mm, 30.0_f64.hypot(90.0));
        assert_eq!(result.totals.formatted, "00:02");
        assert_eq!(result.per_op[0].id, None);
        assert_eq!(result.per_op[0].name, "Setup");
    }

    #[test]
    fn short_cut_uses_a_triangular_profile() {
        let result = estimate(json!({
            "motions": [{"type":"linear","x":0.25,"y":0,"z":0,"feed_mm_min":3600}],
            "kinematics": {"accel_mm_s2":100}
        }));
        // The 5 mm/s peak needs 0.05 s to ramp up and 0.05 s to ramp down.
        assert_near(result.totals.cutting_s, 0.1);
        assert_near(result.totals.cutting_distance_mm, 0.25);
        assert!(result.conservative_estimate);
    }

    #[test]
    fn feed_override_is_applied_before_machine_cap() {
        let result = estimate(json!({
            "motions": [{"type":"linear","x":50,"y":0,"z":0,"feed_mm_min":900}],
            "kinematics": {"max_feed_mm_min":1200,"feed_override":2,"accel_mm_s2":100}
        }));
        // 50 mm at 20 mm/s, plus a net 0.2 s for the two ramps.
        assert_near(result.totals.cutting_s, 2.7);
    }

    #[test]
    fn operation_groups_include_dwell_tool_change_and_spindle_time() {
        let result = estimate(json!({"motions": [
            {"type":"dwell","seconds":1.25},
            {"type":"op","id":"op-1","name":"Face"},
            {"type":"spindle","rpm":6000},
            {"type":"tool_change","tool":2},
            {"type":"op","id":"op-2","name":"Profile"},
            {"type":"spindle","rpm":6000},
            {"type":"spindle","rpm":5000}
        ]}));
        assert_near(result.totals.total_s, 12.5);
        assert_near(result.totals.spindle_s, 3.25);
        assert_near(result.totals.tool_change_s, 8.0);
        assert_eq!(result.totals.formatted, "00:13");
        assert_near(result.per_op[0].totals.dwell_s, 1.25);
        assert_eq!(result.per_op[1].id.as_deref(), Some("op-1"));
        assert_near(result.per_op[1].totals.total_s, 9.5);
        assert_near(result.per_op[2].totals.spindle_s, 1.75);
        assert_eq!(result.explanations.len(), 9);
        assert_eq!(result.per_op[1].explanations.len(), 9);
    }

    #[test]
    fn arc_lengths_include_helices_and_all_planes() {
        for (plane, start, [x, y, z], [i, j, k]) in [
            ("xy", json!({"x":10,"y":0,"z":0}), [0, 10, 3], [-10, 0, 0]),
            ("xz", json!({"x":0,"y":0,"z":10}), [10, 3, 0], [0, 0, -10]),
            ("yz", json!({"x":0,"y":10,"z":0}), [3, 0, 10], [0, -10, 0]),
        ] {
            let result = estimate(json!({
                "start": start,
                "motions": [{"type":"arc","x":x,"y":y,"z":z,"i":i,"j":j,"k":k,
                             "clockwise":false,"plane":plane,"feed_mm_min":600}],
                "kinematics": {"accel_mm_s2":100}
            }));
            let length = (10.0 * FRAC_PI_2).hypot(3.0);
            assert_near(result.totals.cutting_distance_mm, length);
            assert_near(result.totals.cutting_s, length / 10.0 + 0.1);
        }
    }

    #[test]
    fn clockwise_long_way_and_full_circles() {
        let result = estimate(json!({
            "start":{"x":1,"y":0,"z":0},
            "motions":[
                {"type":"arc","x":0,"y":1,"z":0,"i":-1,"clockwise":true,"plane":"xy",
                 "feed_mm_min":100},
                {"type":"arc","x":0,"y":1,"z":0,"j":-1,"clockwise":false,"plane":"xy",
                 "feed_mm_min":100}
            ]
        }));
        assert_near(result.totals.cutting_distance_mm, 3.0 * FRAC_PI_2 + TAU);
    }

    #[test]
    fn adjacent_collinear_cuts_can_blend_across_a_short_move() {
        let mut request: CycleTimeRequest = from_value(json!({
            "motions":[
                {"type":"linear","x":1,"y":0,"z":0,"feed_mm_min":3600},
                {"type":"linear","x":2,"y":0,"z":0,"feed_mm_min":3600}
            ],
            "kinematics":{"accel_mm_s2":100}
        }))
        .unwrap();
        assert_near(estimate_cycle_time(&request).unwrap().totals.cutting_s, 0.4);
        request.blend = true;
        let result = estimate_cycle_time(&request).unwrap();
        assert_near(result.totals.cutting_s, 2.0 * 0.02_f64.sqrt());
        assert!(!result.conservative_estimate);

        request.motions[1] = Motion::Linear {
            x: 0.0,
            y: 0.0,
            z: 0.0,
            feed_mm_min: 3600.0,
        };
        assert_near(estimate_cycle_time(&request).unwrap().totals.cutting_s, 0.4);
    }

    #[test]
    fn empty_and_hour_long_jobs_format_consistently() {
        let empty = estimate(json!({"motions":[]}));
        assert_eq!(empty.totals.formatted, "00:00");
        assert!(empty.per_op.is_empty());
        let long = estimate(json!({"motions":[{"type":"dwell","seconds":3661.2}]}));
        assert_eq!(long.totals.formatted, "1:01:01");
    }

    #[test]
    fn dispatch_round_trips_cycle_requests_and_results() {
        let input = json!({"motions":[
            {"type":"op","id":"face","name":"Face"},
            {"type":"linear","x":10,"y":0,"z":0,"feed_mm_min":300},
            {"type":"dwell","seconds":2}
        ], "kinematics":{"rapid_mm_min":1200}});
        let expected = estimate(input.clone());
        let wire_result = crate::dispatch_result("estimate_cycle_time", &input).unwrap();
        assert_near(wire_result["total_s"].as_f64().unwrap(), 4.01);
        let result: CycleTime = from_value(wire_result).unwrap();
        assert_eq!(result, expected);
    }

    #[test]
    fn invalid_motion_or_rate_is_a_value_error() {
        for input in [
            json!({"motions":[],"kinematics":{"accel_mm_s2":0}}),
            json!({"motions":[{"type":"linear","x":1,"y":0,"z":0,"feed_mm_min":-1}]}),
            json!({"motions":[{"type":"arc","x":3,"y":0,"z":0,"i":1,
                               "clockwise":true,"plane":"xy","feed_mm_min":100}]}),
        ] {
            let error = estimate_cycle_time(&from_value(input).unwrap()).unwrap_err();
            assert_eq!(error.kind, "ValueError");
        }
    }
}
