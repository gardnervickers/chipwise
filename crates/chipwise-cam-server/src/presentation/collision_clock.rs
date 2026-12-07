//! Planner findings use canonical source indices. Locate them on the same
//! lowered-motion clock that plays a setup containing a retained collision.

use std::collections::BTreeMap;

use chipwise_geom::Point3;
use chipwise_kinematics::{Joints, Lowered, LoweredItem, TcpMove};
use chipwise_toolpath::{MoveKind, Span, Toolpath};
use serde_json::Value;

use super::{MotionSummary, OperationMotionSummary};
use crate::geometry::Frame;

type Source = (u32, u32);

fn source(error: &Value) -> Option<Source> {
    Some((
        error["span"].as_u64()?.try_into().ok()?,
        error["item"].as_u64()?.try_into().ok()?,
    ))
}

#[derive(Default)]
pub(super) struct CollisionClock(BTreeMap<Source, Vec<Segment>>);

struct Segment {
    t0: f64,
    dt: f64,
    from: Point3,
    to: Point3,
    kind: MoveKind,
    fixed: bool,
}

impl Segment {
    fn time(&self, f: f64) -> f64 {
        self.t0 + self.dt * f
    }
}

impl OperationMotionSummary {
    pub(super) fn collision_time(&self, error: &Value) -> Option<f64> {
        let start = self.first_move_start?;
        let Some(key) = source(error) else {
            // Older outcomes place a trim by overall feed time.
            return Some((self.last_move_end - start) * error["fraction"].as_f64()?);
        };
        let segments = self.collision_moves.0.get(&key)?;
        let first = segments.first()?;
        let fraction = error["moveFraction"].as_f64()?.clamp(0., 1.);
        if first.fixed {
            // Fixed arcs are subdivided at equal fractions of their sweep.
            let position = fraction * segments.len() as f64;
            let index = (position as usize).min(segments.len() - 1);
            return Some(segments[index].time(position - index as f64) - start);
        }

        // Cycles, splines and simultaneous moves may expand into unequal
        // linear segments. Resolve the witnessed tip on this source item.
        // For a repeated point, prefer the matching phase of the cycle
        // and the time nearest the original source progress.
        let at: [f64; 3] = serde_json::from_value(error["at"]["xyz"].clone()).ok()?;
        let at = Point3::from_array(at);
        let hint = first.t0 + fraction * (segments.last()?.time(1.) - first.t0);
        let kind: Option<MoveKind> = serde_json::from_value(error["motionKind"].clone()).ok();
        let mut best: Option<((f64, bool, f64), f64)> = None;
        for segment in segments {
            let delta = segment.to - segment.from;
            let f = if delta.length_squared() > 0. {
                (at - segment.from).dot(delta) / delta.length_squared()
            } else {
                (hint - segment.t0) / segment.dt
            }
            .clamp(0., 1.);
            let time = segment.time(f);
            let distance = at.distance(segment.from + f * delta);
            let mismatch = kind.is_some_and(|kind| kind != segment.kind);
            // The witness is published to four decimal places in mm.
            let rank = ((distance * 1e4).round(), mismatch, (time - hint).abs());
            if best.is_none_or(|(previous, _)| rank < previous) {
                best = Some((rank, time));
            }
        }
        Some(best?.1 - start)
    }
}

impl CollisionClock {
    pub(super) fn track(&mut self, error: &Value) {
        if let Some(source) = source(error) {
            self.0.entry(source).or_default();
        }
    }
}

/// Only record the segments needed for a marked source. Synthesized start
/// motion can share its source indices with the first authored move.
pub(super) fn record(
    summaries: &mut MotionSummary,
    lowered: &Lowered,
    paths: &[Toolpath],
    frame: Frame,
) {
    let mut add = |movement: &TcpMove, item: &LoweredItem| {
        let id = &lowered.ops[movement.op].0;
        let Some(op) = summaries.operations.get_mut(id) else {
            return;
        };
        let key = (movement.source.span, movement.source.index);
        let Some(segments) = op.collision_moves.0.get_mut(&key) else {
            return;
        };
        let source = &paths[movement.op].spans[key.0 as usize];
        let authored = match (source, item) {
            (Span::Cycle { .. }, LoweredItem::Cycle(_)) => true,
            (Span::Reposition { reason, .. }, LoweredItem::Reposition(r)) => *reason == r.reason,
            (_, LoweredItem::Move(m)) => m.tag.is_some(),
            _ => false,
        };
        if !authored {
            return;
        }
        let work = |[x, y, z, ..]: Joints| Point3::from_array(frame.work([x, y, z]));
        segments.push(Segment {
            t0: movement.start_s,
            dt: movement.achievable_duration_s(),
            from: work(movement.from),
            to: work(movement.to),
            kind: movement.semantic,
            fixed: matches!(source, Span::ConstantAxis { .. }),
        });
    };
    for item in &lowered.items {
        match item {
            LoweredItem::Move(m) => add(m, item),
            LoweredItem::Cycle(c) => c.expanded.iter().for_each(|m| add(m, item)),
            LoweredItem::Reposition(r) => r.expanded.iter().for_each(|m| add(m, item)),
            _ => (),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn collision_time_uses_achievable_segments_and_distinguishes_a_retraced_hole() {
        let segment = |t0, dt, x0, x1, kind, fixed| Segment {
            t0,
            dt,
            from: Point3::new(x0, 0., 0.),
            to: Point3::new(x1, 0., 0.),
            kind,
            fixed,
        };
        let summary = OperationMotionSummary {
            first_move_start: Some(10.),
            last_move_end: 40.,
            collision_moves: CollisionClock(BTreeMap::from([
                (
                    (4, 0),
                    vec![
                        segment(14., 2., 0., 1., MoveKind::Cut, true),
                        segment(16., 8., 1., 2., MoveKind::Cut, true),
                    ],
                ),
                (
                    (5, 3),
                    vec![
                        segment(24., 10., 0., 12., MoveKind::Plunge, false),
                        segment(34., 2., 12., 0., MoveKind::Retract, false),
                    ],
                ),
            ])),
            ..Default::default()
        };
        assert_eq!(
            summary.collision_time(&json!({"span":4,"item":0,"moveFraction":0.75})),
            Some(10.)
        );
        assert_eq!(summary.collision_time(&json!({"span":5,"item":3,"moveFraction":0.9,"at":{"xyz":[6.,0.,0.]},"motionKind":"plunge"})),Some(19.));
        assert_eq!(summary.collision_time(&json!({"fraction":0.5})), Some(15.));
    }
}
