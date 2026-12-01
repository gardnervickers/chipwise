//! Clearance-independent load and first-removal evidence from posted replay.

use std::{collections::BTreeMap, ops::AddAssign};

use chipwise_camcheck::sweep::{MoveOrigin, Sweep};
use chipwise_geom::{Bvh, Vec3};
use chipwise_toolpath::MoveKind;
use serde::Serialize;

use crate::Bounds;

use super::oracles::{LEVEL_EPSILON, turn_geometry};

const ENGAGEMENT_BINS: [&str; 6] = ["air", "0–25%", "25–50%", "50–75%", "75–100%", ">100%"];
const MRR_BINS: [&str; 8] = [
    "zero",
    "0–100",
    "100–500",
    "500–1000",
    "1000–2000",
    "2000–4000",
    "4000–8000",
    ">=8000",
];
const VOLUME_EPSILON: f64 = 1e-6;

#[derive(Clone, Copy, Default, Serialize)]
struct Weight {
    time_s: f64,
    length_mm: f64,
}

impl AddAssign for Weight {
    fn add_assign(&mut self, other: Self) {
        self.time_s += other.time_s;
        self.length_mm += other.length_mm;
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct EngagementBins([Weight; ENGAGEMENT_BINS.len()]);

impl EngagementBins {
    pub fn observe(&mut self, angle: u8, target: f64, length_mm: f64, time_s: f64) {
        let relative = f64::from(angle) / target;
        let bin = match relative {
            0.0 => 0,
            ..0.25 => 1,
            ..0.50 => 2,
            ..0.75 => 3,
            ..=1.0 => 4,
            _ => 5,
        };
        self.0[bin] += Weight { time_s, length_mm };
    }

    fn add(&mut self, other: Self) {
        for (total, weight) in self.0.iter_mut().zip(other.0) {
            *total += weight;
        }
    }

    fn report(self) -> BTreeMap<&'static str, Weight> {
        ENGAGEMENT_BINS.into_iter().zip(self.0).collect()
    }
}

#[derive(Default, Serialize)]
struct Source {
    time_s: f64,
    air_s: f64,
    below_25_engaged_s: f64,
    below_50_engaged_s: f64,
    removed_mm3: f64,
}

#[derive(Serialize)]
pub(super) struct Efficiency {
    lateral_engagement: BTreeMap<&'static str, Weight>,
    ramp_engagement: BTreeMap<&'static str, Weight>,
    cutting_mrr_histogram: BTreeMap<&'static str, Weight>,
    entry_mrr_histogram: BTreeMap<&'static str, Weight>,
    below_25_cut_time_fraction: Option<f64>,
    pub below_50_cut_time_fraction: Option<f64>,
    below_25_engaged_time_fraction: Option<f64>,
    below_50_engaged_time_fraction: Option<f64>,
    pub cutting_mrr_mm3_min: Option<f64>,
    pub cycle_mrr_mm3_min: Option<f64>,
    sources: BTreeMap<&'static str, Source>,
}

impl Efficiency {
    pub fn measure(
        sweep: &Sweep,
        part: &Bvh<'_>,
        stock: Bounds,
        radius: f64,
        allowance: f64,
        load: &[EngagementBins],
    ) -> Self {
        let motion = &sweep.motion;
        let volume_by_line = sweep.simulation.removed_volume_by_line();
        let volumes: Vec<_> = motion
            .moves
            .iter()
            .map(|m| volume_by_line[&m.line])
            .collect();
        let mut lateral_load = EngagementBins::default();
        let mut ramp_load = EngagementBins::default();
        let mut cutting_mrr = [Weight::default(); MRR_BINS.len()];
        let mut entry_mrr = [Weight::default(); MRR_BINS.len()];
        let mut sources = BTreeMap::<_, Source>::new();
        let mut cut_volume = 0.0;
        let mut cut_time = 0.0;
        let mut start = 0;
        while start < motion.origins.len() {
            let next = start + 1;
            let end = if lateral(&motion.origins[start]) {
                motion.origins[start..]
                    .windows(2)
                    .position(|pair| !joined(&pair[0], &pair[1]))
                    .map_or(motion.origins.len(), |offset| next + offset)
            } else {
                next
            };
            let run = &motion.origins[start..end];
            let run_length = run
                .iter()
                .map(|m| m.from.tip.distance(m.to.tip))
                .sum::<f64>();
            let remnant = run_length < 2.0 * radius
                && volumes[start..end].iter().sum::<f64>() < 0.12 * radius.powi(3);
            for (offset, origin) in run.iter().enumerate() {
                let index = start + offset;
                let timed = motion.moves[index];
                let time_s = timed.t1 - timed.t0;
                let length_mm = origin.from.tip.distance(origin.to.tip);
                let volume = volumes[index];
                let entry = matches!(origin.kind, MoveKind::Ramp | MoveKind::Plunge);
                if time_s <= 0.0 || !origin.kind.is_cutting() {
                    continue;
                }
                let rate = 60.0 * volume / time_s;
                let bin = if volume <= VOLUME_EPSILON {
                    0
                } else {
                    1 + [100.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0]
                        .partition_point(|&edge| edge <= rate)
                };
                if entry {
                    ramp_load.add(load[index]);
                    entry_mrr[bin] += Weight { time_s, length_mm };
                } else {
                    lateral_load.add(load[index]);
                    cutting_mrr[bin] += Weight { time_s, length_mm };
                    cut_volume += volume;
                    cut_time += time_s;
                }
                let tip = origin.from.tip.lerp(origin.to.tip, 0.5);
                let inside_blank = tip.cmpge(Vec3::from_array(stock.min)).all()
                    && tip.cmple(Vec3::from_array(stock.max)).all();
                let wall_distance = radius + allowance;
                let low = load[index].0;
                let source = if entry {
                    "ramp_or_plunge"
                } else if low[0].time_s >= time_s - 1e-8 && volume <= VOLUME_EPSILON {
                    if inside_blank {
                        "cleared_stock_retrace"
                    } else {
                        "outside_blank_air"
                    }
                } else if tight_turn(run, offset, radius) {
                    "tight_turn_or_orbit_tail"
                } else if remnant {
                    "small_cut_run"
                } else if part
                    .closest_point(tip + 0.25 * Vec3::Z, wall_distance + 0.75)
                    .is_some_and(|hit| {
                        hit.normal.get().z.abs() < 0.5 && hit.distance >= wall_distance - 0.25
                    })
                {
                    "wall_adjacent"
                } else {
                    "rest_edge_or_general_cut"
                };
                let source = sources.entry(source).or_default();
                source.time_s += time_s;
                source.air_s += low[0].time_s;
                source.below_25_engaged_s += low[1].time_s;
                source.below_50_engaged_s += low[1].time_s + low[2].time_s;
                source.removed_mm3 += volume;
            }
            start = end;
        }
        let [air, under_25, under_50, ..] = lateral_load.0;
        let sampled = lateral_load.0.iter().map(|bin| bin.time_s).sum::<f64>();
        let engaged = sampled - air.time_s;
        let fraction = |amount, total| (total > 0.0).then(|| amount / total);
        Self {
            lateral_engagement: lateral_load.report(),
            ramp_engagement: ramp_load.report(),
            cutting_mrr_histogram: MRR_BINS.into_iter().zip(cutting_mrr).collect(),
            entry_mrr_histogram: MRR_BINS.into_iter().zip(entry_mrr).collect(),
            below_25_cut_time_fraction: fraction(air.time_s + under_25.time_s, sampled),
            below_50_cut_time_fraction: fraction(
                air.time_s + under_25.time_s + under_50.time_s,
                sampled,
            ),
            below_25_engaged_time_fraction: fraction(under_25.time_s, engaged),
            below_50_engaged_time_fraction: fraction(under_25.time_s + under_50.time_s, engaged),
            cutting_mrr_mm3_min: fraction(60.0 * cut_volume, cut_time),
            cycle_mrr_mm3_min: fraction(60.0 * volumes.iter().sum::<f64>(), motion.cycle_time_s),
            sources,
        }
    }
}

fn lateral(m: &MoveOrigin) -> bool {
    matches!(m.kind, MoveKind::Cut | MoveKind::Lead)
        && (m.from.tip.z - m.to.tip.z).abs() < LEVEL_EPSILON
}

fn joined(a: &MoveOrigin, b: &MoveOrigin) -> bool {
    lateral(b) && a.to.tip.distance(b.from.tip) < 1e-6
}

fn tight_turn(run: &[MoveOrigin], offset: usize, cutter_radius: f64) -> bool {
    let at = &run[offset];
    let from = at.from.tip.truncate();
    let to = at.to.tip.truncate();
    let tight = |(radius, heading, _): (f64, f64, _)| {
        radius < cutter_radius && heading.abs().to_degrees() >= 8.0
    };
    offset
        .checked_sub(1)
        .is_some_and(|i| tight(turn_geometry(run[i].from.tip.truncate(), from, to)))
        || run
            .get(offset + 1)
            .is_some_and(|next| tight(turn_geometry(from, to, next.to.tip.truncate())))
}
