//! Entry audit shared by checked stock and the LinuxCNC readback.
use camlib::{
    motion::{Curve, Motion, MoveKind, Plane},
    pocket::Operation,
};
use chipwise_gcode::{
    contract::{Finding, Severity},
    finish_entry::{FeedRole, FinishFeed, check},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::ops::Range;

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct OperationRange {
    pub motions: Range<usize>,
    pub diameter_mm: f64,
}

impl OperationRange {
    pub fn new(operation: &Operation, motions: Range<usize>, diameter_mm: f64) -> Option<Self> {
        let checked_entry = matches!(operation, Operation::Parallel(op) if op.ramp_entry);
        checked_entry.then_some(Self {
            motions,
            diameter_mm,
        })
    }

    pub fn stock_problems(&self, motions: &[Motion], tolerance_mm: f64) -> Vec<Value> {
        let samples = motions.iter().filter_map(|motion| {
            let role = role(motion.kind)?;
            let feed = motion.feed_mm_min.filter(|rate| *rate > 0.)?;
            let start = motion.curve.start();
            let end = motion.curve.end();
            let z_mm = (end[2] - start[2]).abs();
            let xy_mm = match motion.curve {
                Curve::Helix {
                    center,
                    plane: Plane::Xy,
                    sweep_rad,
                    ..
                }
                | Curve::Arc {
                    center,
                    plane: Plane::Xy,
                    sweep_rad,
                    ..
                } => (start[0] - center[0]).hypot(start[1] - center[1]) * sweep_rad.abs(),
                _ => (end[0] - start[0]).hypot(end[1] - start[1]),
            };
            Some(FinishFeed {
                line: motion.id as usize,
                endpoint: end,
                xy_mm,
                z_mm,
                minutes: xy_mm.hypot(z_mm) / feed,
                role,
            })
        });
        check(samples, self.diameter_mm, tolerance_mm)
            .into_iter()
            .map(|finding| stock_problem(motions, finding))
            .collect()
    }
}

pub(crate) fn role(kind: MoveKind) -> Option<FeedRole> {
    match kind {
        MoveKind::Plunge => Some(FeedRole::Plunge),
        MoveKind::EntryRamp => Some(FeedRole::Ramp),
        MoveKind::Cut | MoveKind::Lead | MoveKind::Link => Some(FeedRole::Cutting),
        _ => None,
    }
}

fn stock_problem(motions: &[Motion], finding: Finding) -> Value {
    let operation = motions
        .first()
        .map_or("", |motion| motion.operation.as_str());
    let mut issue = crate::problems::problem(
        "limit",
        operation,
        finding.line.map(|id| id as u64),
        finding.xyz,
        None,
        &finding.message,
    );
    if finding.severity == Severity::Warning {
        issue["severity"] = json!("warning");
    }
    issue["what"] = json!(finding.code);
    issue["with"] = json!("stock simulation");
    issue
}
