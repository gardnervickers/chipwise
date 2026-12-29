//! Evidence is always from the judged NC replay. In particular its stock
//! clock uses seconds and physical NC lines, unlike interactive playback.
use super::*;
use chipwise_dexel::{stock::PoseMove, tool::Tool};
use chipwise_kinematics::{Kinematics, dot, norm, sub};
use chipwise_sim::{
    motion::{JointMove, MoveSemantic},
    verdict::Simulation,
};
use chipwise_stockview::{EngagementDensity, ReplayEngagement};
use rayon::prelude::*;
use std::collections::BTreeMap;

pub type Point = [f64; 3];
#[derive(Serialize, Debug)]
pub struct Row {
    pub op: Option<usize>,
    pub line: usize,
    pub tool: Option<u32>,
    pub diameter: f64,
    pub kind: Option<MoveSemantic>,
    pub t0: f64,
    pub t1: f64,
    pub from: Point,
    pub to: Point,
    pub linear: bool,
    pub mm3: Option<f64>,
    pub coverage: &'static str,
    pub probes: usize,
    pub unresolved: usize,
    pub contacts: usize,
    #[serde(serialize_with = "width_only", rename = "peak_mm")]
    pub peak: Option<Hit>,
    #[serde(skip)]
    pub high: Vec<Hit>,
    #[serde(skip)]
    pub angular_degree_sum: f64,
    #[serde(skip)]
    pub angular_peak_deg: f64,
}

#[derive(Debug, Clone, Copy)]
pub struct Hit {
    pub index: usize,
    pub start: f64,
    pub end: f64,
    pub time: f64,
    pub tip: Point,
    pub width: f64,
    pub mm: f64,
}

fn width_only<S: serde::Serializer>(
    hit: &Option<Hit>,
    s: S,
) -> std::result::Result<S::Ok, S::Error> {
    hit.map(|h| h.width).serialize(s)
}

impl Row {
    pub fn length(&self) -> f64 {
        norm(sub(self.to, self.from))
    }
    pub fn travel(&self) -> bool {
        self.linear && self.tool.is_some() && self.kind.is_some_and(MoveSemantic::is_non_cutting)
    }

    pub fn empty_cut(&self) -> bool {
        self.coverage == "sampled"
            && self.mm3 == Some(0.)
            && self.contacts == 0
            && self.unresolved == 0
    }
}

// Bound work in NC order before parallel sampling. Never label an
// unsampled stretch as air. One probe per <= 1 mm, denser on small tools.
const GRID_BUDGET: usize = 200_000_000;
const SECTORS: usize = 72;

pub fn measure(
    machine: &dyn Kinematics,
    stock: &Simulation,
    moves: &[JointMove],
    tools: &[Tool],
    ops: &[Operation],
    frame: Frame,
) -> Vec<Row> {
    let pitch = stock.resolution_mm();
    let index = stock.engagement_index();
    let volumes = stock.removed_volume_by_line();
    let mut counts = BTreeMap::<usize, usize>::new();
    for m in moves {
        *counts.entry(m.line).or_default() += 1;
    }
    let probes: Vec<_> = tools
        .iter()
        .map(|t| {
            ReplayEngagement::new(
                t.revolved.profile(),
                EngagementDensity {
                    angular_samples: SECTORS,
                    axial_step_mm: pitch,
                    path_step_mm: None,
                },
            )
            .ok()
        })
        .collect();
    let mut budget = GRID_BUDGET;
    let tasks: Vec<_> = moves
        .iter()
        .map(|m| {
            let tool = m.tool.and_then(|n| tools.get(n));
            let diameter = tool.map_or(0., |t| t.diameter);
            let a = m.pose(machine, 0.);
            let b = m.pose(machine, 1.);
            let delta = sub(b.tip, a.tip);
            let length = norm(delta);
            let linear = m.is_constant_axis_linear();
            // A canned cycle can share one source line across many moves.
            let mm3 = volumes
                .get(&m.line)
                .copied()
                .filter(|_| m.line > 0 && counts[&m.line] == 1);
            let mut count = 0;
            let coverage = if m.semantic != Some(MoveSemantic::Cut) || m.is_non_cutting() {
                "outside cut scope"
            } else if m.op.is_none_or(|i| i >= ops.len()) || tool.is_none() || mm3.is_none() {
                "ambiguous attribution"
            } else if !linear
                || length <= 0.
                || m.t1 <= m.t0
                || dot(delta, a.axis).abs() > 1e-7 * length
            {
                "outside fixed-axis lateral lines"
            } else if let Some(probe) = &probes[m.tool.unwrap()] {
                let n = (length / (diameter / 4.).min(1.)).ceil() as usize;
                if let Some(remaining) =
                    budget.checked_sub(n.saturating_mul(probe.probes_per_pose()))
                {
                    budget = remaining;
                    count = n;
                    "sampled"
                } else {
                    "budget"
                }
            } else {
                "unsupported profile"
            };
            (
                Row {
                    op: m.op,
                    line: m.line,
                    tool: tool.map(|t| t.number),
                    diameter,
                    kind: m.semantic,
                    t0: m.t0,
                    t1: m.t1,
                    from: frame.model(a.tip),
                    to: frame.model(b.tip),
                    linear,
                    mm3,
                    coverage,
                    probes: 0,
                    unresolved: 0,
                    contacts: 0,
                    peak: None,
                    high: Vec::new(),
                    angular_degree_sum: 0.,
                    angular_peak_deg: 0.,
                },
                count,
            )
        })
        .collect();
    tasks
        .into_par_iter()
        .enumerate()
        .map(|(i, (mut row, n))| {
            if n == 0 {
                return row;
            }
            let m = &moves[i];
            let probe = probes[m.tool.unwrap()].as_ref().unwrap();
            let target = ops[m.op.unwrap()]
                .engagement_pct
                .map(|p| row.diameter * p / 100.);
            // Screen out a grid pitch and a full angular sector of possible
            // width error. This is a review threshold, not an error bound.
            let margin = pitch + std::f64::consts::PI * row.diameter / SECTORS as f64;
            for j in 0..n {
                let a = j as f64 / n as f64;
                let b = (j + 1) as f64 / n as f64;
                let time = m.time_at(a.midpoint(b));
                let start = m.time_at(a);
                let end = m.time_at(b);
                // ReplayEngagement uses the affine midpoint of its input.
                // Make that one instant coincide with the motion profile's
                // midpoint in travel. Use the true interval for all durations.
                let path = PoseMove {
                    from: m.pose(machine, a),
                    to: m.pose(machine, b),
                    line: m.line,
                    rapid: false,
                    tool: row.tool,
                    op: m.op,
                    t0: start,
                    t1: 2. * time - start,
                };
                let Some(sample) = probe
                    .sample_move(&index, &path)
                    .ok()
                    .and_then(|mut v| v.pop())
                else {
                    row.coverage = "probe failed";
                    row.high.clear();
                    break;
                };
                row.probes += 1;
                let e = sample.engagement;
                if e.summary_uses_unresolved {
                    row.unresolved += 1;
                } else if e.axial_extent_mm.is_some() {
                    row.contacts += 1;
                    let degrees = e.max_angle_rad.to_degrees();
                    row.angular_degree_sum += degrees;
                    row.angular_peak_deg = row.angular_peak_deg.max(degrees);
                    if let Some(width) = e.ae_mm {
                        let hit = Hit {
                            index: i,
                            start,
                            end,
                            time,
                            tip: frame.model(sample.pose.tip.to_array()),
                            width,
                            mm: row.length() / n as f64,
                        };
                        if row.peak.is_none_or(|p| p.width < width) {
                            row.peak = Some(hit);
                        }
                        if target.is_some_and(|cap| width > cap + margin) && row.mm3.unwrap() > 0. {
                            row.high.push(hit);
                        }
                    }
                }
            }
            row
        })
        .collect()
}
