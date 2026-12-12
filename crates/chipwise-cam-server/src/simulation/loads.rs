//! Commanded lateral milling loads against the playback's immutable swept stock.
//! CAM starts its milling operations clockwise (engine/spindle.rs). Posted
//! programs can reverse the spindle and must not use this playback adapter.

use std::{
    collections::HashMap,
    sync::atomic::{AtomicBool, Ordering},
};

use chipwise_cam::{Planned, cutting::load_profile};
use chipwise_dexel::{stock::PoseMove, tool::Tool};
use chipwise_feeds::physics::Motion;
use chipwise_kinematics::{dot, norm, sub};
use chipwise_loads::{Calculator, Policy, Reading};
use chipwise_sim::motion::{Feed, JointMove, MoveKind};
use chipwise_stockview::{EngagementDensity, ReplayEngagement};
use serde_json::{Value, json};

use super::{SetupPlayback, SimulationError};

// Bound the reply and the aggregate work separately. A long tool can require
// many thousands of stock queries per sample. Limit single calls too, since
// cancellation is observed between moves and not inside StockView.
const MAX_INTERVALS: usize = 32_768;
const MAX_PROBES: usize = 64_000_000;
const MAX_MOVE_PROBES: usize = 4_000_000;
const BUDGET: &str = "Playback load sampling limit reached";

struct Model {
    calculator: Calculator,
    probe: ReplayEngagement,
    step_mm: f64,
}

impl Model {
    fn new(planned: &Planned, tool: &Tool, resolution: f64) -> Result<Self, String> {
        let mut profile = load_profile(&planned.job, tool.number)?;
        // Lowering can override the catalog stickout for this assembly.
        profile.tool.stickout_mm = tool.stickout;
        if (profile.tool.diameter_mm - tool.diameter).abs() > 1e-6 {
            return Err("Playback and job cutter diameters disagree".into());
        }
        // The playback has no spindle range command. Calculator rejects
        // ambiguous profiles instead of silently selecting a belt setting.
        let calculator =
            Calculator::new(&profile, None, Policy::default()).map_err(|error| error.message)?;
        let step_mm = (tool.diameter / 4.0).min(1.0).max(resolution);
        let density = EngagementDensity {
            axial_step_mm: resolution.max(0.1),
            path_step_mm: Some(step_mm),
            ..Default::default()
        };
        let probe = ReplayEngagement::new(tool.revolved.profile(), density)
            .map_err(|error| error.to_string())?;
        Ok(Self {
            calculator,
            probe,
            step_mm,
        })
    }
}

fn command(movement: &JointMove) -> Result<Motion, &'static str> {
    if movement.is_non_cutting() {
        return Err("Non-cutting move");
    }
    if movement.kind != MoveKind::Linear || movement.has_rotary_motion() {
        return Err("Requires a straight move with fixed tool orientation");
    }
    let rpm = movement
        .spindle_rpm
        .filter(|x| x.is_finite() && *x > 0.0)
        .ok_or("Missing or invalid spindle speed")?;
    let center_mm_min = match movement.feed {
        Some(Feed::PerMin(feed)) => feed,
        Some(Feed::PerRev(feed)) => feed * rpm,
        Some(Feed::InverseTime(_)) => return Err("Inverse-time feed is unsupported"),
        None => return Err("Missing commanded feed"),
    };
    if !center_mm_min.is_finite() || center_mm_min <= 0.0 {
        return Err("Invalid commanded feed");
    }
    Ok(Motion { rpm, center_mm_min })
}

fn gap(start_s: f64, end_s: f64, reason: &str) -> Value {
    json!({ "start_s":start_s, "end_s":end_s, "force_n":null, "spindle_pct":null, "reason":reason })
}

fn interval(start_s: f64, end_s: f64, result: Result<Reading, String>) -> Value {
    let reading = match result {
        Ok(reading) => reading,
        Err(error) => return gap(start_s, end_s, &error),
    };
    let Some(loads) = &reading.loads else {
        return gap(
            start_s,
            end_s,
            reading.reason.as_deref().unwrap_or(reading.coverage),
        );
    };
    let spindle_pct = reading.spindle_utilization().map(|ratio| 100.0 * ratio);
    json!({
        "start_s":start_s, "end_s":end_s, "force_n":loads.peak_resultant_force_n,
        "spindle_pct":spindle_pct, "reason":reading.reason,
    })
}

// Stock is swept on [ordinal, ordinal + 1] to allow reuse across feed edits.
// Only the response uses the elapsed playback clock.
fn elapsed(movement: &JointMove, ordinal: usize, stock_time: f64) -> f64 {
    movement.time_at(stock_time - ordinal as f64)
}

// Playback clocks can round the boundary between two moves differently.
// Clip only the shared boundary and omit intervals shorter than one clock tick.
fn span(previous_end: f64, start: f64, end: f64) -> Option<[f64; 2]> {
    let start = start.max(previous_end);
    (end > start).then_some([start, end])
}

struct Trace {
    models: HashMap<usize, Result<Model, String>>,
    probes_left: usize,
    samples: Vec<Value>,
}

impl Trace {
    fn sample_move(
        &mut self,
        playback: &SetupPlayback,
        planned: &Planned,
        index: usize,
        movement: &JointMove,
        mut cursor: f64,
    ) -> Result<(), String> {
        let stock = playback.as_ref();
        let motion = command(movement)?;
        // Bind the model to the actual mounted assembly. The same tool
        // number can occur with different stickouts in one playback.
        let index_in_table = movement.tool.ok_or("Missing playback tool")?;
        let tool = playback
            .tools
            .get(index_in_table)
            .ok_or("Missing playback tool")?;
        let from = movement.pose(playback.machine.as_ref(), 0.0);
        let to = movement.pose(playback.machine.as_ref(), 1.0);
        let delta = sub(to.tip, from.tip);
        let length = norm(delta);
        if length == 0.0 || dot(delta, from.axis).abs() > 1e-12 * length {
            return Err("Requires lateral tool motion".into());
        }
        let model = self
            .models
            .entry(index_in_table)
            .or_insert_with(|| Model::new(planned, tool, stock.resolution_mm()))
            .as_ref()
            .map_err(Clone::clone)?;
        let count = (length / model.step_mm).ceil() as usize;
        let probes = count.saturating_mul(model.probe.probes_per_pose());
        if probes > self.probes_left.min(MAX_MOVE_PROBES)
            || count >= MAX_INTERVALS - self.samples.len()
        {
            return Err(BUDGET.into());
        }
        self.probes_left -= probes;
        let path = PoseMove {
            from,
            to,
            rapid: false,
            tool: Some(tool.number),
            op: movement.op,
            line: chipwise::replay::Playback::contact_line(index),
            t0: index as f64,
            t1: (index + 1) as f64,
        };
        let bands = model
            .probe
            .sample_move_full(stock, &path, None)
            .map_err(|error| error.to_string())?;
        if bands.is_empty() {
            return Err("No engagement evidence".into());
        }
        for band in bands {
            let Some([start, end]) = span(
                cursor,
                elapsed(movement, index, band.start_s),
                elapsed(movement, index, band.end_s),
            ) else {
                continue;
            };
            cursor = end;
            self.samples.push(interval(
                start,
                end,
                model
                    .calculator
                    .evaluate_engagement(&band.engagement, motion),
            ));
        }
        Ok(())
    }
}

pub(crate) fn loads(
    playback: &SetupPlayback,
    planned: &Planned,
    canceled: &AtomicBool,
) -> Result<Value, SimulationError> {
    let mut trace = Trace {
        models: HashMap::new(),
        probes_left: MAX_PROBES,
        samples: Vec::new(),
    };
    let mut cursor = 0.0;
    for (index, movement) in playback.motion.moves.iter().enumerate() {
        if canceled.load(Ordering::Relaxed) {
            return Err("Playback load analysis canceled".into());
        }
        let Some([start, end]) = span(cursor, movement.t0, movement.t1) else {
            continue;
        };
        if trace.samples.len() + 2 >= MAX_INTERVALS || trace.probes_left == 0 {
            if playback.motion.total > cursor {
                trace
                    .samples
                    .push(gap(cursor, playback.motion.total, BUDGET));
                cursor = playback.motion.total;
            }
            break;
        }
        if start > cursor {
            trace.samples.push(gap(cursor, start, "Pause"));
        }
        if let Err(reason) = trace.sample_move(playback, planned, index, movement, start) {
            trace.samples.push(gap(start, end, &reason));
        }
        cursor = end;
    }
    if canceled.load(Ordering::Relaxed) {
        return Err("Playback load analysis canceled".into());
    }
    if playback.motion.total > cursor {
        trace
            .samples
            .push(gap(cursor, playback.motion.total, "Pause"));
    }
    let mut result = json!({});
    result["samples"] = Value::Array(trace.samples);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_feeds::physics::{LimitId, Loads, Margin};

    #[test]
    fn stock_progress_uses_playback_seconds_and_commanded_feed() {
        let mut movement = JointMove::new(MoveKind::Linear, [0.0; 6], [0.0; 6], 19.0, 21.0);
        movement.to[0] = 10.0;
        movement.feed = Some(Feed::PerRev(0.125));
        movement.spindle_rpm = Some(4000.0);
        assert_eq!(command(&movement).unwrap().center_mm_min, 500.0);
        assert_eq!(elapsed(&movement, 5, 5.25), 19.5);
        assert_eq!(elapsed(&movement, 5, 6.0), 21.0);
        movement.feed = Some(Feed::PerMin(150.0));
        assert_eq!(command(&movement).unwrap().center_mm_min, 150.0);
        movement.spindle_rpm = None;
        assert!(command(&movement).is_err());
        movement.spindle_rpm = Some(4000.0);
        movement.to[3] = 360.0;
        assert!(command(&movement).is_err());
    }

    #[test]
    fn rounded_boundaries_remain_disjoint_and_nonempty() {
        let previous = 0.1 + 0.2;
        assert_eq!(span(previous, 0.3, 0.5), Some([previous, 0.5]));
        assert_eq!(span(previous, 0.3, previous), None);
        assert_eq!(span(previous, 0.4, 0.5), Some([0.4, 0.5]));
    }

    #[test]
    fn unknown_is_a_gap_and_torque_overload_is_not_clipped() {
        let missing = interval(4.0, 5.0, Err("no model".into()));
        assert_eq!(missing["reason"], "no model");
        assert!(missing["force_n"].is_null());
        assert!(missing["spindle_pct"].is_null());
        let reading = Reading {
            coverage: "resolved",
            status: "exceeds_limits",
            reason: None,
            advance_per_tooth_mm: None,
            loads: Some(Loads {
                peak_resultant_force_n: 23.0,
                ..Default::default()
            }),
            controlling: Some(LimitId::TorqueNm),
            margins: vec![
                Margin {
                    id: LimitId::TorqueNm,
                    bound: 4.0,
                    actual: Some(5.0),
                },
                Margin {
                    id: LimitId::PowerKw,
                    bound: 2.0,
                    actual: Some(1.0),
                },
            ],
            suggested_feed_mm_min: None,
            suggested_limit: None,
        };
        let loaded = interval(5.0, 6.0, Ok(reading));
        assert_eq!(loaded["force_n"], 23.0);
        assert_eq!(loaded["spindle_pct"], 125.0);
    }
}
