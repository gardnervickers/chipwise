//! Entry audit shared by checked stock and the LinuxCNC readback.
use camlib::{
    motion::{Curve, Motion, MoveKind, Plane},
    pocket::Operation,
};
use chipwise_gcode::{
    contract::{Finding, Severity},
    finish_entry::{FeedRole, FinishFeed, check_entry},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::ops::Range;

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct OperationRange {
    pub motions: Range<usize>,
    pub diameter_mm: f64,
    pub plunge_feed_mm_min: Option<f64>,
    cut_feed_mm_min: Option<f64>,
    pub audit_entry_time: bool,
}

impl OperationRange {
    pub fn new(
        operation: &Operation,
        source: &Value,
        motions: Range<usize>,
        diameter_mm: f64,
    ) -> Self {
        Self {
            motions,
            diameter_mm,
            plunge_feed_mm_min: source["plunge_mm_min"]
                .as_f64()
                .or_else(|| source["entry_feed_mm_min"].as_f64()),
            cut_feed_mm_min: source["feed_mm_min"].as_f64(),
            audit_entry_time: !matches!(
                operation,
                Operation::Drilling(_)
                    | Operation::Reaming(_)
                    | Operation::Tapping(_)
                    | Operation::Bore(_)
                    | Operation::ThreadMill(_)
                    | Operation::ThermalCut(_)
            ),
        }
    }

    pub fn role(&self, motion: &Motion) -> FeedRole {
        let start = motion.curve.start();
        let end = motion.curve.end();
        let descending = end[2] < start[2] - 1e-9;
        let lateral = start[..2] != end[..2] || matches!(motion.curve, Curve::Helix { .. });
        let at_entry_feed =
            motion
                .feed_mm_min
                .zip(self.plunge_feed_mm_min)
                .is_some_and(|(feed, plunge)| {
                    (feed - plunge).abs() < 1e-7
                        && self
                            .cut_feed_mm_min
                            .is_none_or(|cut| (cut - feed).abs() >= 1e-7)
                });
        match motion.kind {
            MoveKind::EntryRamp => FeedRole::Ramp,
            MoveKind::Plunge if descending && lateral => FeedRole::Ramp,
            MoveKind::Plunge => FeedRole::Plunge,
            // Older plans used Lead for ramps. Entry-fed links are also
            // included in the time audit, even when they stay at one Z.
            MoveKind::Lead | MoveKind::Link if self.audit_entry_time && at_entry_feed => {
                if descending && lateral {
                    FeedRole::Ramp
                } else {
                    FeedRole::Plunge
                }
            }
            _ if motion.feed_mm_min.is_none() => FeedRole::Transit,
            _ => FeedRole::Cutting,
        }
    }

    pub fn stock_problems(&self, motions: &[Motion], tolerance_mm: f64) -> Vec<Value> {
        let samples = motions.iter().map(|motion| {
            let role = self.role(motion);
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
            FinishFeed {
                line: motion.id as usize,
                endpoint: end,
                xy_mm,
                z_mm,
                minutes: motion
                    .feed_mm_min
                    .filter(|rate| *rate > 0.)
                    .map_or(0., |feed| xy_mm.hypot(z_mm) / feed),
                role,
            }
        });
        check_entry(
            samples,
            self.diameter_mm,
            tolerance_mm,
            self.audit_entry_time,
        )
        .into_iter()
        .map(|finding| stock_problem(motions, finding))
        .collect()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stock_audit_recognizes_legacy_roughing_ramps_at_entry_feed() {
        let motions: Vec<_> = (0..25)
            .map(|step| {
                let point = |index: usize| [(index % 2) as f64 * 0.1, 0., -(index as f64) * 0.02];
                Motion {
                    id: step as u64 + 1,
                    operation: "rough".into(),
                    tool: "flat-12".into(),
                    kind: MoveKind::Link,
                    curve: Curve::Line {
                        start: point(step),
                        end: point(step + 1),
                    },
                    feed_mm_min: Some(600.),
                }
            })
            .collect();
        let entry = OperationRange {
            motions: 0..motions.len(),
            diameter_mm: 12.,
            plunge_feed_mm_min: Some(600.),
            cut_feed_mm_min: Some(4000.),
            audit_entry_time: true,
        };
        let issues = entry.stock_problems(&motions, 0.001);
        let codes = issues
            .iter()
            .map(|issue| issue["what"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(
            codes,
            [
                "finish_ramp_too_short",
                "finish_ramp_too_steep",
                "finish_ramp_excessive_strokes",
                "finish_entry_dominates_time",
            ]
        );
    }
}
