//! Compact observations of the same posted replay used by offline cut review.
use super::{Operation, Result, Row, evidence, review};
use chipwise::{Simulation, frame::Frame};
use chipwise_cam::spec::OpKind;
use chipwise_kinematics::{Kinematics, cross, dot, norm, scale, sub};
use chipwise_sim::{
    motion::{JointMove, MoveSemantic},
    verdict::{DeviationQuery, DeviationScope},
};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default, Serialize)]
struct CutEvidence {
    cut_s: f64,
    full_probe_mm: f64,
    full_probe_s: f64,
    partially_resolved_s: f64,
    other_cut_s: f64,
    air_mm: Option<f64>,
    air_s: Option<f64>,
    unmeasured_cut: BTreeMap<&'static str, f64>,
    contact_samples: usize,
    angular_mean_deg: Option<f64>,
    angular_peak_deg: Option<f64>,
    largest_air_row: Option<AirRow>,
    #[serde(skip)]
    engaging_mm: f64,
    #[serde(skip)]
    weighted_degrees: f64,
}

#[derive(Serialize)]
struct AirRow {
    line: usize,
    op: Option<usize>,
    length_mm: f64,
    start: evidence::Point,
}

impl CutEvidence {
    fn add(&mut self, row: &Row) {
        let seconds = row.t1 - row.t0;
        self.cut_s += seconds;
        let full = row.coverage == "sampled" && row.unresolved == 0;
        if full {
            self.full_probe_s += seconds;
            self.full_probe_mm += row.length();
            let air_mm = self.air_mm.get_or_insert(0.);
            let air_s = self.air_s.get_or_insert(0.);
            if row.empty_cut() {
                *air_mm += row.length();
                *air_s += seconds;
                if self
                    .largest_air_row
                    .as_ref()
                    .is_none_or(|a| a.length_mm < row.length())
                {
                    self.largest_air_row = Some(AirRow {
                        line: row.line,
                        op: row.op,
                        length_mm: row.length(),
                        start: row.from,
                    });
                }
            }
        } else {
            let why = if row.coverage == "sampled" {
                "unresolved contact"
            } else {
                row.coverage
            };
            *self.unmeasured_cut.entry(why).or_default() += seconds;
            if row.coverage == "sampled" && row.probes > row.unresolved {
                self.partially_resolved_s += seconds;
            } else {
                self.other_cut_s += seconds;
            }
        }
        if row.coverage == "sampled" && row.contacts > 0 {
            self.contact_samples += row.contacts;
            // Midpoints are equally spaced within each probed line.
            let step = row.length() / row.probes as f64;
            self.engaging_mm += row.contacts as f64 * step;
            self.weighted_degrees += row.angular_degree_sum * step;
            let maximum = self.angular_peak_deg.get_or_insert(0.);
            *maximum = maximum.max(row.angular_peak_deg);
            self.angular_mean_deg = Some(self.weighted_degrees / self.engaging_mm);
        }
    }
}

#[derive(Default, Serialize)]
struct Smoothness {
    candidate_joins: usize,
    measured_joins: usize,
    position_gaps: usize,
    sharp_joins: Option<usize>,
    reversals: Option<usize>,
    peak: Option<Turn>,
}

#[derive(Serialize)]
struct Turn {
    before: usize,
    after: usize,
    op: Option<usize>,
    point: evidence::Point,
    degrees: f64,
}

// Estimate each endpoint derivative in progress coordinates. A one-sided
// quadratic difference avoids using an arc's full chord as its tangent.
fn tangent(machine: &dyn Kinematics, m: &JointMove, end: bool) -> Option<evidence::Point> {
    let h = 1e-4;
    let sample = |step| m.pose(machine, if end { 1. - step } else { step }).tip;
    let p = sample(0.);
    let near = sub(sample(h), p);
    let far = sub(sample(2. * h), p);
    let vector = sub(scale(near, 4.), far);
    let length = norm(vector);
    (length.is_finite() && length > 1e-12)
        .then(|| scale(vector, if end { -1. / length } else { 1. / length }))
}

fn smoothness(
    machine: &dyn Kinematics,
    moves: &[JointMove],
    ops: &[Operation],
    frame: Frame,
) -> (Smoothness, BTreeMap<String, Smoothness>) {
    let cutting = |m: &JointMove| m.semantic == Some(MoveSemantic::Cut) && !m.is_non_cutting();
    let mut result = Smoothness::default();
    let mut by_op = BTreeMap::<String, Smoothness>::new();
    for pair in moves.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        if !cutting(a)
            || !cutting(b)
            || a.op.is_none()
            || a.op != b.op
            || a.tool.is_none()
            || a.tool != b.tool
            || (b.t0 - a.t1).abs() > 1e-6
        {
            continue;
        }
        let Some(op) = b.op.and_then(|index| ops.get(index)) else {
            continue;
        };
        let local = by_op.entry(op.id.clone()).or_default();
        result.candidate_joins += 1;
        local.candidate_joins += 1;
        let point = b.pose(machine, 0.).tip;
        if norm(sub(a.pose(machine, 1.).tip, point)) > 1e-6 {
            result.position_gaps += 1;
            local.position_gaps += 1;
            continue;
        }
        let (Some(before), Some(after)) = (tangent(machine, a, true), tangent(machine, b, false))
        else {
            continue;
        };
        let degrees = norm(cross(before, after))
            .atan2(dot(before, after))
            .to_degrees();
        for stats in [&mut result, local] {
            stats.measured_joins += 1;
            *stats.sharp_joins.get_or_insert(0) += usize::from(degrees >= 60. - 1e-6);
            *stats.reversals.get_or_insert(0) += usize::from(degrees >= 150. - 1e-6);
            if stats.peak.as_ref().is_none_or(|p| p.degrees < degrees) {
                stats.peak = Some(Turn {
                    before: a.line,
                    after: b.line,
                    op: a.op,
                    point: frame.model(point),
                    degrees,
                });
            }
        }
    }
    (result, by_op)
}

fn phase(kind: OpKind) -> &'static str {
    match kind {
        OpKind::Facing => "facing",
        OpKind::Roughing | OpKind::RotaryRough | OpKind::WrappedPocket => "clearing",
        OpKind::RestRough | OpKind::Rest | OpKind::Pencil => "rest",
        OpKind::ParallelFinish
        | OpKind::WaterlineFinish
        | OpKind::SwarfFinish
        | OpKind::SteepShallowFinish
        | OpKind::ScallopFinish
        | OpKind::FlatFinish
        | OpKind::OutsideProfile
        | OpKind::RotaryFinish
        | OpKind::EdgeChamfer
        | OpKind::Trace
        | OpKind::WrappedTrace => "finishing",
        _ => "other",
    }
}

pub(super) fn measure(
    sim: &Simulation,
    ops: &[Operation],
    frame: Frame,
    final_setup: bool,
) -> Result<Value> {
    let replay = sim.replay();
    let stock = sim.stock();
    let moves = &sim.motion().moves;
    let machine = replay.machine.as_ref();
    let rows = evidence::measure(machine, stock, moves, &replay.tools, ops, frame);
    let mut by_phase = BTreeMap::<&str, CutEvidence>::new();
    let mut by_operation = BTreeMap::<&str, CutEvidence>::new();
    let mut move_s = BTreeMap::<&str, f64>::new();
    for (m, row) in moves.iter().zip(&rows) {
        let op = row.op.and_then(|i| ops.get(i));
        if let Some(op) = op {
            *move_s.entry(&op.id).or_default() += m.t1 - m.t0;
        }
        if m.semantic == Some(MoveSemantic::Cut) && !m.is_non_cutting() {
            let phase = op.map_or("unassigned", |op| phase(op.kind));
            by_phase.entry(phase).or_default().add(row);
            if let Some(op) = op {
                by_operation.entry(&op.id).or_default().add(row);
            }
        }
    }
    let mut large_air = review::events(&rows, ops);
    large_air.retain(|event| event.category == "empty");
    let (tangent, tangent_by_operation) = smoothness(machine, moves, ops, frame);
    let whole = stock.deviation_metrics(DeviationScope::default())?;
    let removed: BTreeMap<_, _> = stock
        .removed_volume_by_operation()
        .into_iter()
        .filter_map(|(op, volume)| ops.get(op).map(|op| (&op.id, volume)))
        .collect();
    let mut finish = BTreeMap::new();
    if final_setup {
        // One native-grid scan. This intentionally does not use the HTML
        // report's eight-voxel display floor. Face scopes can overlap.
        let pitch = stock.resolution_mm();
        let scoped: Vec<_> = ops
            .iter()
            .filter_map(|op| {
                (matches!(op.kind, OpKind::FlatFinish | OpKind::OutsideProfile)
                    && !op.faces.is_empty())
                .then(|| Some((op, op.floor_leave?.max(op.wall_leave?) + pitch)))
                .flatten()
            })
            .collect();
        let faces: Vec<BTreeSet<usize>> = scoped
            .iter()
            .map(|(op, _)| op.faces.iter().map(|id| *id as usize).collect())
            .collect();
        let queries: Vec<_> = scoped
            .iter()
            .zip(&faces)
            .map(|((_, allowance_mm), faces)| DeviationQuery {
                scope: DeviationScope {
                    operation: None,
                    faces: Some(faces),
                },
                allowance_mm: *allowance_mm,
                witness: false,
            })
            .collect();
        for (((op, allowance), sample), faces) in scoped
            .into_iter()
            .zip(stock.deviation_metrics_batch(&queries)?)
            .zip(&faces)
        {
            finish.insert(
                &op.id,
                json!({"faces": faces, "extra_threshold_mm": allowance,
                "leftover_above_allowance_mm3": sample.leftover_above_allowance_mm3,
                "leftover_max_mm": sample.raw.leftover_max_mm}),
            );
        }
    }
    Ok(json!({
        "moves": moves.len(),
        "cycle_s": sim.motion().total,
        "noncutting_s": moves.iter().filter(|m| m.is_non_cutting()).map(|m| m.t1-m.t0).sum::<f64>(),
        "deviation": whole,
        "remaining_mm3": stock.summary.remaining_mm3,
        "first_removal_by_operation_mm3": removed,
        "selected_finish": finish,
        "cut": by_phase,
        "cut_by_operation": by_operation,
        "air_intervals": {"count": large_air.len(), "longest_by_time": large_air.first()},
        "tangent": tangent,
        "tangent_by_operation": tangent_by_operation,
        "move_s_by_operation": move_s,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_kinematics::Xyz;
    use chipwise_sim::motion::MoveKind;

    #[test]
    fn half_circle_between_tangent_lines_is_smooth_but_a_reversal_is_visible() {
        let frame = Frame {
            rows: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
            origin: [0.; 3],
        };
        let make = |line: usize, kind, [x0, y0]: [f64; 2], [x1, y1]: [f64; 2]| {
            let mut m = JointMove::new(
                kind,
                [x0, y0, 0., 0., 0., 0.],
                [x1, y1, 0., 0., 0., 0.],
                line as f64,
                line as f64 + 1.,
            );
            m.op = Some(0);
            m.tool = Some(0);
            m.semantic = Some(MoveSemantic::Cut);
            m.line = line;
            m
        };
        let arc = MoveKind::Arc {
            center: [0.; 3],
            normal: [0., 0., 1.],
            sweep: std::f64::consts::PI,
        };
        let mut moves = [
            make(1, MoveKind::Linear, [-1., 1.], [-1., 0.]),
            make(2, arc, [-1., 0.], [1., 0.]),
            make(3, MoveKind::Linear, [1., 0.], [1., 1.]),
        ];
        let ops = [Operation {
            id: "cut".into(),
            name: "Cut".into(),
            kind: OpKind::FlatFinish,
            engagement_pct: None,
            faces: Vec::new(),
            floor_leave: None,
            wall_leave: None,
        }];
        let (smooth, _) = smoothness(&Xyz::default(), &moves, &ops, frame);
        assert_eq!((smooth.measured_joins, smooth.sharp_joins), (2, Some(0)));
        assert!(smooth.peak.unwrap().degrees < 0.001);
        moves[2] = make(3, MoveKind::Linear, [1., 0.], [1., -1.]);
        let (sharp, by_op) = smoothness(&Xyz::default(), &moves, &ops, frame);
        assert_eq!((sharp.sharp_joins, sharp.reversals), (Some(1), Some(1)));
        assert_eq!(by_op["cut"].peak.as_ref().unwrap().after, 3);
    }
}
