//! Planning budgets and motion observations for machining benchmarks.

use std::time::Instant;

use chipwise_geom::Unit3;
use serde::{Deserialize, Serialize};

use crate::{
    Case,
    gate::{Gate, Location, Measurement, Threshold},
    metrics::Metrics,
};

/// Cycle-time observation selected by a finishing benchmark gate.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CycleTimeModel {
    /// The canonical L3 clock, available in both L3 and L4 reports.
    #[default]
    Nominal,
    /// The decoded exact-stop clock, gated only at L4.
    Achievable,
    /// The L4 scalar path estimate, requiring a machine profile with jerk.
    JerkLimited,
}

/// Whether this run should enforce wall-clock planning budgets.
pub fn enforce_plan_budget() -> bool {
    std::env::var_os("CHIPWISE_ENFORCE_PLAN_BUDGET").is_some_and(|value| value == "1")
}

/// Report the measured planning time and enforce its ceiling in opt-in runs.
pub fn report_plan_budget(label: &str, elapsed_ms: f64, limit_ms: f64) {
    let message = format!("{label} took {elapsed_ms:.3} ms (limit {limit_ms} ms)");
    eprintln!("{message}");
    assert!(!enforce_plan_budget() || elapsed_ms < limit_ms, "{message}");
}

const COLD_PLAN_WORKERS: usize = 4;
const COLD_PLAN_TRIALS: usize = 3;

/// Wall-clock evidence for the roughing plan budget.
#[derive(Serialize)]
pub struct ColdPlanTimings {
    /// Rayon workers available to each plan.
    pub rayon_threads: usize,
    /// Elapsed seconds in execution order.
    pub trials_s: [f64; COLD_PLAN_TRIALS],
    /// Fastest elapsed time, used by the budget.
    pub min_s: f64,
    /// Median elapsed time.
    pub median_s: f64,
    /// One-based trial number, matching the log.
    pub fastest_trial: usize,
}

/// Time fresh plans in the same fixed-size pool and retain the fastest result.
///
/// The callback builds a fresh planner and any per-plan state each time.
/// Observations such as checking determinism occur outside the measured interval.
pub fn cold_plan_trials<T: Send>(
    label: &str,
    mut plan: impl FnMut() -> T + Send,
    mut observe: impl FnMut(&T),
) -> (T, ColdPlanTimings) {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(COLD_PLAN_WORKERS)
        .build()
        .unwrap();
    let mut trials_s = [0.0; COLD_PLAN_TRIALS];
    let mut fastest: Option<(usize, f64, T)> = None;
    for (i, elapsed) in trials_s.iter_mut().enumerate() {
        eprintln!("{label} cold plan trial {}", i + 1);
        let start = Instant::now();
        let planned = pool.install(&mut plan);
        *elapsed = start.elapsed().as_secs_f64();
        observe(&planned);
        if fastest.as_ref().is_none_or(|(_, best, _)| *elapsed < *best) {
            fastest = Some((i, *elapsed, planned));
        }
    }
    let (fastest_index, min_s, planned) = fastest.unwrap();
    let mut sorted = trials_s;
    sorted.sort_by(f64::total_cmp);
    (
        planned,
        ColdPlanTimings {
            rayon_threads: COLD_PLAN_WORKERS,
            trials_s,
            min_s,
            median_s: sorted[COLD_PLAN_TRIALS / 2],
            fastest_trial: fastest_index + 1,
        },
    )
}

/// Additional acceptance limits for a finishing case.
///
/// The standard camcheck gates still apply. Motion smoothness and rewinds
/// are evaluated on decoded NC when a post is selected.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limits {
    /// Area-weighted mean positive excess above allowance on each target face set.
    pub leftover_mean: Threshold,
    /// Maximum part-frame tool-axis angle between the ends of a decoded cut block.
    pub cut_axis_step_deg: f64,
    /// Maximum change in mean joint velocity between contiguous cut blocks,
    /// divided by the time between their midpoints.
    pub cut_rotary_acceleration_deg_s2: f64,
    /// Maximum unwrapped travel on one rotary joint in a canonical cut move.
    /// Absolute travel across its decoded subdivisions is accumulated.
    pub cut_rotary_step_deg: f64,
    /// Maximum number of rewind repositions in the lowered program.
    pub rewind_count: usize,
    /// Maximum program duration in seconds, including dwell and event gaps.
    pub cycle_time_s: f64,
    /// Selects the measurement to which the cycle-time threshold applies.
    pub cycle_time_model: CycleTimeModel,
}

impl Limits {
    pub(crate) fn valid(self) -> bool {
        self.leftover_mean.accepts(0.0, 1.0)
            && [
                self.cut_axis_step_deg,
                self.cut_rotary_acceleration_deg_s2,
                self.cut_rotary_step_deg,
                self.cycle_time_s,
            ]
            .into_iter()
            .all(|limit| limit.is_finite() && limit >= 0.0)
    }
}

/// Smoothness evidence from decoded physical rotary coordinates and timestamps.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PostedMotion {
    /// Maximum tool-axis step in degrees, with the destination of the block.
    pub cut_axis_step_deg: Option<Measurement>,
    /// Maximum finite difference of block-average rotary rates in degrees/s².
    /// This is a command-stream proxy for smoothness.
    pub cut_rotary_acceleration_deg_s2: Option<Measurement>,
    /// Largest unwrapped joint travel attributed to one canonical cut move.
    pub cut_rotary_step_deg: Option<Measurement>,
    /// Count of explicit lowered rewind repositions.
    pub rewind_count: usize,
    /// First decoded rotary move in a rewind, when available.
    pub rewind_location: Option<Location>,
}

pub(crate) fn gates(case: &Case, metrics: &Metrics, limits: Limits) -> Vec<Gate> {
    let mut gates = vec![Gate::at_most(
        "gouge/tolerance",
        "gouge_max_mm",
        Some(metrics.gouge_max_mm),
        case.tolerance_mm,
        metrics.gouge_location.clone(),
    )];
    let cycle = match limits.cycle_time_model {
        CycleTimeModel::Nominal => {
            let (metric, seconds) = metrics
                .nominal_cycle_time_s
                .map_or(("cycle_time_s", metrics.cycle_time_s), |seconds| {
                    ("nominal_cycle_time_s", seconds)
                });
            Some(("cycle-time/nominal", metric, Some(seconds)))
        }
        CycleTimeModel::Achievable => metrics.nominal_cycle_time_s.map(|_| {
            (
                "cycle-time/achievable",
                "cycle_time_s",
                Some(metrics.cycle_time_s),
            )
        }),
        CycleTimeModel::JerkLimited => Some((
            "cycle-time/jerk-limited",
            "cycle_time_jerk_s",
            metrics.cycle_time_jerk_s,
        )),
    };
    if let Some((name, metric, seconds)) = cycle {
        gates.push(Gate::at_most(
            name,
            metric,
            seconds,
            limits.cycle_time_s,
            None,
        ));
    }
    for operation in &case.operations {
        let op = &operation.path.op.0;
        for face in &operation.target_faces {
            let deviation = metrics
                .per_operation
                .get(op)
                .and_then(|operation| operation.faces.get(face));
            gates.push(Gate::at_most(
                format!("leftover-mean/{op}/{face}"),
                "leftover_mean_mm",
                deviation.and_then(|deviation| deviation.leftover_mean_mm),
                limits.leftover_mean.limit(metrics.sim_spacing_mm),
                deviation.and_then(|deviation| deviation.leftover_location.clone()),
            ));
        }
    }
    if let Some(motion) = &metrics.posted_motion {
        for (name, metric, observed, limit) in [
            (
                "motion/cut-axis-step",
                "axis_step_deg",
                &motion.cut_axis_step_deg,
                limits.cut_axis_step_deg,
            ),
            (
                "motion/cut-rotary-acceleration",
                "rotary_acceleration_proxy_deg_s2",
                &motion.cut_rotary_acceleration_deg_s2,
                limits.cut_rotary_acceleration_deg_s2,
            ),
            (
                "motion/cut-rotary-step",
                "rotary_step_deg",
                &motion.cut_rotary_step_deg,
                limits.cut_rotary_step_deg,
            ),
        ] {
            gates.push(Gate::at_most(
                name,
                metric,
                observed.as_ref().map(|measurement| measurement.value),
                limit,
                observed
                    .as_ref()
                    .and_then(|measurement| measurement.location.clone()),
            ));
        }
        gates.push(Gate::at_most(
            "motion/rewinds",
            "rewind_count",
            Some(motion.rewind_count as f64),
            limits.rewind_count as f64,
            motion.rewind_location.clone(),
        ));
    }
    gates
}

pub(crate) struct CutBlock {
    pub location: Location,
    pub t0: f64,
    pub t1: f64,
    pub axes: [Unit3; 2],
    /// Signed unwrapped A, B and C travel in degrees. Absent joints are zero.
    pub travel: [f64; 3],
}

#[derive(Default)]
pub(crate) struct MotionProbe {
    pub result: PostedMotion,
    previous: Option<CutBlock>,
    travel_in_source: [f64; 3],
}

impl MotionProbe {
    pub fn end_cut(&mut self) {
        self.previous = None;
        self.travel_in_source = [0.0; 3];
    }

    pub fn observe_cut(&mut self, block: CutBlock) {
        let location = &block.location;
        let angle = block.axes[0].angle_to(&block.axes[1]).to_degrees();
        record_max(&mut self.result.cut_axis_step_deg, angle, location);

        let contiguous = self.previous.as_ref().filter(|prev| {
            prev.location.op_id == location.op_id && (block.t0 - prev.t1).abs() <= 1e-9
        });
        let same_source = contiguous.is_some_and(|prev| {
            prev.location.span == location.span && prev.location.item == location.item
        });
        if !same_source {
            self.travel_in_source = [0.0; 3];
        }
        for (total, travel) in self.travel_in_source.iter_mut().zip(block.travel) {
            *total += travel.abs();
        }
        let rotary_step = self.travel_in_source.into_iter().fold(0.0, f64::max);
        record_max(&mut self.result.cut_rotary_step_deg, rotary_step, location);

        if let Some(prev) = contiguous {
            let before = prev.t1 - prev.t0;
            let after = block.t1 - block.t0;
            if before > 0.0 && after > 0.0 {
                let dt = block.t0.midpoint(block.t1) - prev.t0.midpoint(prev.t1);
                let acceleration = prev
                    .travel
                    .into_iter()
                    .zip(block.travel)
                    .map(|(old, new)| (new / after - old / before).abs() / dt)
                    .fold(0.0, f64::max);
                record_max(
                    &mut self.result.cut_rotary_acceleration_deg_s2,
                    acceleration,
                    location,
                );
            }
        }
        self.previous = Some(block);
    }
}

fn record_max(observation: &mut Option<Measurement>, value: f64, location: &Location) {
    if observation.as_ref().is_none_or(|prev| value > prev.value) {
        *observation = Some(Measurement {
            value,
            location: Some(location.clone()),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotary_metrics_retain_unwrapped_travel_and_measure_adjacent_rate_changes() {
        let mut probe = MotionProbe::default();
        let block = |t0, item, travel| CutBlock {
            location: Location {
                span: Some(0),
                item: Some(item),
                ..Location::default()
            },
            t0,
            t1: t0 + 1.0,
            axes: [Unit3::Z; 2],
            travel: [0.0, 0.0, travel],
        };
        // A stationary tool axis can still hide an unwind at a rotary pole.
        probe.observe_cut(block(0.0, 0, 180.0));
        probe.observe_cut(block(1.0, 0, 180.0));
        probe.observe_cut(block(2.0, 1, -20.0));
        probe.end_cut();
        probe.observe_cut(block(3.0, 2, 30.0));
        let result = probe.result;
        assert_eq!(result.cut_axis_step_deg.unwrap().value, 0.0);
        assert_eq!(result.cut_rotary_step_deg.unwrap().value, 360.0);
        let acceleration = result.cut_rotary_acceleration_deg_s2.unwrap();
        assert_eq!(acceleration.value, 200.0);
        assert_eq!(acceleration.location.unwrap().item, Some(1));
    }
}
