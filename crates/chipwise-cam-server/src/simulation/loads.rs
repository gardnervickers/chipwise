//! Commanded fixed-axis cutting loads against the playback's immutable swept stock.
//! CAM starts its milling operations clockwise (engine/spindle.rs). Posted
//! programs can reverse the spindle and must not use this playback adapter.

use std::{
    collections::HashMap,
    sync::atomic::{AtomicBool, Ordering},
};

use chipwise_cam::{
    Planned,
    cutting::{LoadGeometry, load_profile},
};
use chipwise_dexel::{stock::PoseMove, tool::Tool};
use chipwise_feeds::physics::Motion;
use chipwise_kinematics::{Kinematics, norm, sub};
use chipwise_loads::{Calculator, Policy, Preview};
use chipwise_sim::motion::{Feed, JointMove, MoveKind, Sample};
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
        let (mut profile, geometry) = load_profile(&planned.job, tool.number)?;
        // Lowering can override the catalog stickout for this assembly.
        profile.tool.stickout_mm = tool.stickout;
        if (profile.tool.diameter_mm - tool.diameter).abs() > 1e-6 {
            return Err("Playback and job cutter diameters disagree".into());
        }
        // The playback has no spindle range command. Calculator rejects
        // ambiguous profiles instead of silently selecting a belt setting.
        let calculator = match geometry {
            LoadGeometry::Analytic => Calculator::new(&profile, None, Policy::default()),
            LoadGeometry::Sampled => Calculator::from_profile(&profile, None, Policy::default()),
        }
        .map_err(|error| error.message)?;
        let density = load_density(tool.diameter, resolution);
        let step_mm = density.path_step_mm.unwrap();
        let probe = ReplayEngagement::new(tool.revolved.profile(), density)
            .map_err(|error| error.to_string())?;
        Ok(Self {
            calculator,
            probe,
            step_mm,
        })
    }
}

// Ring spacing follows the replay grid, even for thin finishing cuts.
// Longitudinal spacing remains bounded by cutter size and the probe budget.
fn load_density(diameter: f64, resolution: f64) -> EngagementDensity {
    EngagementDensity {
        axial_step_mm: resolution,
        path_step_mm: Some((diameter / 4.0).min(1.0).max(resolution)),
        ..Default::default()
    }
}

fn command(movement: &JointMove) -> Result<Motion, &'static str> {
    if movement.is_non_cutting() {
        return Err("Non-cutting move");
    }
    if movement.has_rotary_motion() {
        return Err("Load estimation requires fixed tool orientation");
    }
    if !matches!(movement.kind, MoveKind::Linear | MoveKind::Arc { .. }) {
        return Err("Unsupported cutting motion");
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
    json!({ "start_s":start_s, "end_s":end_s, "force_n":null, "thrust_n":null, "spindle_pct":null, "reason":reason })
}

fn interval(start_s: f64, end_s: f64, result: Result<Preview, String>) -> Value {
    let reading = match result {
        Ok(reading) => reading,
        Err(error) => return gap(start_s, end_s, &error),
    };
    let Some(loads) = &reading.loads else {
        return gap(
            start_s,
            end_s,
            reading.reason.as_deref().unwrap_or("No load estimate"),
        );
    };
    let spindle_pct = reading.spindle_utilization.map(|ratio| 100.0 * ratio);
    json!({
        "start_s":start_s, "end_s":end_s, "force_n":loads.peak_resultant_force_n,
        "thrust_n":loads.thrust_force_n, "spindle_pct":spindle_pct, "reason":reading.reason, "partial":reading.partial,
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

// Match chipwise_sim::joint's stock sweep, including full circles and
// helices. For fixed orientation the extent term in its subdivision bound
// vanishes, so every layer follows the same chords. Keep the original
// fractions to query the correct stock instant on every chord.
fn sweep_samples(
    movement: &JointMove,
    machine: &dyn Kinematics,
    pitch: [f64; 3],
    canceled: &AtomicBool,
) -> Result<Vec<Sample>, String> {
    if movement.is_constant_axis_linear() {
        return Ok([0.0, 1.0]
            .map(|f| Sample {
                f,
                time: movement.time_at(f),
                pose: movement.pose(machine, f),
            })
            .to_vec());
    }
    let spacing = pitch.into_iter().fold(f64::INFINITY, f64::min);
    movement
        .samples_with_extent_until(machine, spacing, 0.0, canceled)
        .map_err(|error| error.to_string())
}

// The stock compiler tessellates arcs much more finely than the load
// spacing. A reading represents a group of consecutive chords, but the
// material probe uses one *original* swept chord and its own stock clock.
struct ProbeGroup<'a> {
    witness: &'a [Sample; 2],
    bounds: [f64; 2],
}

impl ProbeGroup<'_> {
    fn path(&self, index: usize, number: u32, op: Option<usize>) -> PoseMove {
        let [from, to] = self.witness;
        PoseMove {
            from: from.pose,
            to: to.pose,
            rapid: false,
            tool: Some(number),
            op,
            line: chipwise::replay::Playback::contact_line(index),
            t0: index as f64 + from.f,
            t1: index as f64 + to.f,
        }
    }
}

fn probe_groups(
    points: &[Sample],
    step_mm: f64,
    limit: usize,
) -> Result<(Vec<ProbeGroup<'_>>, usize), &'static str> {
    if points.len() < 2 {
        return Err("No tool travel");
    }
    let length = |[a, b]: &[Sample; 2]| norm(sub(b.pose.tip, a.pose.tip));
    let mut groups = Vec::new();
    let mut count = 0usize;
    let mut first = 0;
    while first + 1 < points.len() {
        // Group by travel, not endpoint displacement: even several turns
        // ending at the same XY must retain their order and axial rise.
        let mut travel = 0.0;
        let mut last = first;
        for pair in points[first..].array_windows() {
            let d = length(pair);
            if !d.is_finite() || d <= 0.0 {
                return Err("No tool travel");
            }
            if last > first && travel + d > step_mm {
                break;
            }
            travel += d;
            last += 1;
        }
        // StockView subdivides a single long linear segment itself.
        count = count.saturating_add((travel / step_mm).ceil() as usize);
        if count > limit {
            return Err(BUDGET);
        }
        let mut mid = travel * 0.5;
        let witness = points[first..=last]
            .array_windows()
            .find(|pair| {
                mid -= length(pair);
                mid <= 0.0
            })
            .ok_or("No midpoint chord")?;
        groups.push(ProbeGroup {
            witness,
            bounds: [points[first].f, points[last].f],
        });
        first = last;
    }
    Ok((groups, count))
}

struct Trace<'a> {
    history: chipwise_dexel::stock::EngagementIndex<'a>,
    canceled: &'a AtomicBool,
    models: HashMap<usize, Result<Model, String>>,
    probes_left: usize,
    samples: Vec<Value>,
}

impl Trace<'_> {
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
            .native
            .tools
            .get(index_in_table)
            .ok_or("Missing playback tool")?;
        let model = self
            .models
            .entry(index_in_table)
            .or_insert_with(|| Model::new(planned, tool, stock.resolution_mm()))
            .as_ref()
            .map_err(Clone::clone)?;
        let points = sweep_samples(
            movement,
            playback.native.machine.as_ref(),
            stock.grid().pitch,
            self.canceled,
        )?;
        let cost = model.probe.probes_per_pose();
        let limit = (self.probes_left.min(MAX_MOVE_PROBES) / cost)
            .min(MAX_INTERVALS - self.samples.len() - 1);
        let (groups, count) = probe_groups(&points, model.step_mm, limit)?;
        self.probes_left -= count * cost;
        for group in groups {
            if self.canceled.load(Ordering::Relaxed) {
                return Err("Playback load analysis canceled".into());
            }
            let path = group.path(index, tool.number, movement.op);
            let bands = model
                .probe
                .sample_move_full(&self.history, &path, None)
                .map_err(|error| error.to_string())?;
            if bands.is_empty() {
                return Err("No engagement evidence".into());
            }
            let single = bands.len() == 1;
            for band in bands {
                let [start, end] = if single {
                    group.bounds.map(|f| movement.time_at(f))
                } else {
                    // Linear segments retain StockView's own sample bounds.
                    [band.start_s, band.end_s].map(|t| elapsed(movement, index, t))
                };
                let Some([start, end]) = span(cursor, start, end) else {
                    continue;
                };
                cursor = end;
                self.samples.push(interval(
                    start,
                    end,
                    model
                        .calculator
                        .preview_engagement(&band.engagement, motion),
                ));
            }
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
        history: playback.as_ref().engagement_index(),
        canceled,
        models: HashMap::new(),
        probes_left: MAX_PROBES,
        samples: Vec::new(),
    };
    let mut cursor = 0.0;
    for (index, movement) in playback.native.motion.moves.iter().enumerate() {
        if canceled.load(Ordering::Relaxed) {
            return Err("Playback load analysis canceled".into());
        }
        let Some([start, end]) = span(cursor, movement.t0, movement.t1) else {
            continue;
        };
        if trace.samples.len() + 2 >= MAX_INTERVALS || trace.probes_left == 0 {
            if playback.native.motion.total > cursor {
                trace
                    .samples
                    .push(gap(cursor, playback.native.motion.total, BUDGET));
                cursor = playback.native.motion.total;
            }
            break;
        }
        if start > cursor {
            trace.samples.push(gap(cursor, start, "Pause"));
        }
        let before = trace.samples.len();
        if let Err(reason) = trace.sample_move(playback, planned, index, movement, start) {
            // A failed chord invalidates this move. Never overlap a partial
            // response with a second interval spanning the complete move.
            trace.samples.truncate(before);
            trace.samples.push(gap(start, end, &reason));
        }
        cursor = end;
    }
    if canceled.load(Ordering::Relaxed) {
        return Err("Playback load analysis canceled".into());
    }
    if playback.native.motion.total > cursor {
        trace
            .samples
            .push(gap(cursor, playback.native.motion.total, "Pause"));
    }
    let mut result = json!({});
    result["stockPitchMm"] = json!(playback.as_ref().grid().pitch);
    result["samples"] = Value::Array(trace.samples);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_feeds::physics::{LimitId, Loads, Margin};

    #[test]
    fn stock_accuracy_sets_ring_spacing_even_below_a_tenth() {
        for pitch in [0.04, 0.2, 1.2] {
            assert_eq!(load_density(6., pitch).axial_step_mm, pitch);
        }
    }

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
    fn a_full_helix_uses_the_same_chords_and_fractions_as_swept_stock() {
        let machine = chipwise_kinematics::Xyz::default();
        let mut movement = JointMove::new_tcp(
            MoveKind::Arc {
                center: [0.0; 3],
                normal: [0.0, 0.0, 1.0],
                sweep: std::f64::consts::TAU,
            },
            [2.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            [2.0, 0.0, -1.0, 0.0, 0.0, 0.0],
            2.0,
            6.0,
        );
        movement.feed = Some(Feed::PerMin(300.0));
        movement.spindle_rpm = Some(2000.0);
        assert!(command(&movement).is_ok());
        let points = sweep_samples(
            &movement,
            &machine,
            [0.4, 0.2, 0.5],
            &AtomicBool::new(false),
        )
        .unwrap();
        let swept = movement.samples_with_extent(&machine, 0.2, 25.0).unwrap();
        assert_eq!(points.len(), swept.len());
        assert!(points.iter().any(|point| point.pose.tip[0] < -1.9));
        for (point, witness) in points.iter().zip(swept) {
            assert_eq!(point.pose.tip, witness.pose.tip);
            assert_eq!(elapsed(&movement, 7, 7.0 + point.f), witness.time);
        }
    }

    fn turn(radius: f64, rise: f64) -> JointMove {
        let mut movement = JointMove::new_tcp(
            MoveKind::Arc {
                center: [0.0; 3],
                normal: [0.0, 0.0, 1.0],
                sweep: std::f64::consts::TAU,
            },
            [radius, 0.0, 0.0, 0.0, 0.0, 0.0],
            [radius, 0.0, rise, 0.0, 0.0, 0.0],
            0.0,
            1.0,
        );
        movement.tool = Some(0);
        movement.line = chipwise::replay::Playback::contact_line(0);
        movement
    }

    #[test]
    fn long_turns_are_bounded_by_travel_and_charged_by_actual_probes() {
        let machine = chipwise_kinematics::Xyz::default();
        let density = load_density(6.0, 0.02);
        let step = density.path_step_mm.unwrap();
        for rise in [0.0, -8.0] {
            let movement = turn(55.0, rise);
            let dense =
                sweep_samples(&movement, &machine, [0.02; 3], &AtomicBool::new(false)).unwrap();
            assert!(dense.len() > MAX_INTERVALS);
            let cost = 3600;
            let (groups, count) = probe_groups(&dense, step, MAX_MOVE_PROBES / cost).unwrap();
            assert_eq!(count, groups.len());
            assert!(count * cost <= MAX_MOVE_PROBES);
            assert!(matches!(probe_groups(&dense, step, count - 1), Err(BUDGET)));
            let distance = chipwise_trig::hypot(55.0 * std::f64::consts::TAU, rise);
            let mut previous = 0.0;
            for group in groups {
                let [a, b] = group.bounds;
                assert_eq!(a, previous);
                assert!(b > a && (b - a) * distance <= step + 1e-6);
                assert!(group.witness[0].f <= a.midpoint(b) && group.witness[1].f >= a.midpoint(b));
                previous = b;
            }
            assert_eq!(previous, 1.0);
        }
        // A linear move uses one original chord but can consume many samples.
        let mut line = turn(1.0, -8.0);
        line.kind = MoveKind::Linear;
        let ends = sweep_samples(&line, &machine, [0.02; 3], &AtomicBool::new(false)).unwrap();
        assert_eq!(probe_groups(&ends, step, 8).unwrap().1, 8);
        assert!(matches!(probe_groups(&ends, step, 7), Err(BUDGET)));
    }

    #[test]
    fn grouped_arc_contacts_match_dense_replay_at_the_retained_chords() {
        use chipwise_dexel::stock::{Settings, StockShape};
        let machine = chipwise_kinematics::Xyz::default();
        let definition = json!({"tools":[{
            "id":"flat", "number":1, "type":"end_mill", "diameter":2.0,
            "flute_length":4.0, "shank_diameter":2.0, "stickout":6.0
        }]});
        let library = chipwise_tools::import_default(&definition.to_string(), None)
            .unwrap()
            .library;
        let tool = Tool::from_definition(1, &library.tools[0], None).unwrap();
        for rise in [0.0, -0.5] {
            let movement = turn(2.0, rise);
            let stock = chipwise_sim::verdict::simulate(
                &machine,
                std::slice::from_ref(&movement),
                StockShape::Box {
                    min: [-4., -4., -2.],
                    max: [4., 4., 1.],
                },
                std::slice::from_ref(&tool),
                None,
                Settings::default(),
            )
            .unwrap();
            let history = stock.engagement_index();
            let density = load_density(tool.diameter, stock.resolution_mm());
            let probe = ReplayEngagement::new(tool.revolved.profile(), density).unwrap();
            let points = sweep_samples(
                &movement,
                &machine,
                stock.grid().pitch,
                &AtomicBool::new(false),
            )
            .unwrap();
            let (groups, _) =
                probe_groups(&points, density.path_step_mm.unwrap(), MAX_INTERVALS).unwrap();
            let dense: Vec<_> = points
                .array_windows()
                .map(|[a, b]| {
                    let path = PoseMove {
                        from: a.pose,
                        to: b.pose,
                        t0: a.f,
                        t1: b.f,
                        rapid: false,
                        tool: Some(1),
                        op: None,
                        line: movement.line,
                    };
                    probe
                        .sample_move_full(&history, &path, None)
                        .unwrap()
                        .remove(0)
                })
                .collect();
            assert!(groups.len() < dense.len());
            let mut engaged = false;
            for group in groups {
                let path = group.path(0, 1, None);
                let sample = probe
                    .sample_move_full(&history, &path, None)
                    .unwrap()
                    .remove(0);
                let exact = dense.iter().find(|s| s.time_s == sample.time_s).unwrap();
                assert_eq!(sample.engagement, exact.engagement);
                assert_eq!(sample.line, exact.line);
                engaged |= sample.engagement.axial_extent_mm.is_some();
            }
            assert!(engaged);
        }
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
        assert_eq!(missing.get("thrust_n"), Some(&Value::Null));
        let reading = chipwise_loads::Reading {
            coverage: "resolved",
            status: "exceeds_limits",
            reason: None,
            advance_per_tooth_mm: None,
            loads: Some(Loads {
                peak_resultant_force_n: 23.0,
                thrust_force_n: 7.0,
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
        let loaded = interval(5.0, 6.0, Ok(reading.into()));
        assert_eq!(loaded["force_n"], 23.0);
        assert_eq!(loaded["thrust_n"], 7.0);
        assert_eq!(loaded["spindle_pct"], 125.0);
    }
}
