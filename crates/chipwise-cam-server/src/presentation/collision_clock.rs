//! A kept contact names a move of its published toolpath. Locate it on the
//! same lowered-motion clock that plays a setup containing a retained
//! collision.

use std::collections::BTreeMap;

use chipwise_finding::{CyclePhase, Finding, Frame};
use chipwise_geom::Point3;
use chipwise_kinematics::{Joints, Lowered, LoweredItem, TcpMove};
use chipwise_toolpath::{Span, Toolpath};
use serde_json::Value;

use super::{MotionSummary, OperationMotionSummary};

type Source = (u32, u32);

#[derive(Default)]
pub(super) struct CollisionClock(BTreeMap<Source, Vec<Segment>>);

/// One lowered move of a tracked source move, in the part frame.
struct Segment {
    t0: f64,
    dt: f64,
    from: Point3,
    to: Point3,
    fixed: bool,
    phase: Option<CyclePhase>,
}

impl Segment {
    fn time(&self, f: f64) -> f64 {
        self.t0 + self.dt * f
    }
}

impl OperationMotionSummary {
    /// Seconds from the toolpath's start to a stretch the planner cut out
    /// of it, which is placed by its share of the path's feed time.
    pub(super) fn trim_time(&self, error: &Value) -> Option<f64> {
        let start = self.first_move_start?;
        Some((self.last_move_end - start) * error["fraction"].as_f64()?)
    }

    /// Seconds from the toolpath's start to a kept contact: when playback
    /// reaches the contact's station on the move it names.
    pub(super) fn contact_time(&self, contact: &Finding) -> Option<f64> {
        let start = self.first_move_start?;
        let source = contact.source?;
        let segments = self.collision_moves.0.get(&(source.span, source.index))?;
        let first = segments.first()?;
        if let Some(fraction) = contact.move_fraction.filter(|_| first.fixed) {
            // Fixed arcs are subdivided at equal fractions of their sweep.
            let position = fraction.get() * segments.len() as f64;
            let index = (position as usize).min(segments.len() - 1);
            return Some(segments[index].time(position - index as f64) - start);
        }

        // A cycle can cross the same point repeatedly in either direction.
        // Count only visits in the reported phase that reach the witness.
        let at = contact.at.filter(|at| at.frame == Frame::Part)?;
        let at = Point3::from_array(at.xyz);
        let mut best: Option<(f64, f64)> = None;
        let mut visits = 0;
        let mut unique = None;
        for segment in segments {
            if contact
                .cycle_stroke
                .is_some_and(|stroke| segment.phase != Some(stroke.phase))
            {
                continue;
            }
            let delta = segment.to - segment.from;
            let f = if delta.length_squared() > 0. {
                ((at - segment.from).dot(delta) / delta.length_squared()).clamp(0., 1.)
            } else {
                0.
            };
            let separation = at.distance(segment.from + f * delta);
            if segment.phase.is_some() {
                if !separation.is_finite() || separation > 1e-6 {
                    continue;
                }
                let time = segment.time(f) - start;
                if unique == Some(time) {
                    continue; // The shared endpoint of adjoining moves.
                }
                if let Some(visit) = contact.cycle_stroke.and_then(|stroke| stroke.visit) {
                    if visits == visit {
                        return Some(time);
                    }
                } else if unique.is_some() {
                    return None;
                }
                unique = Some(time);
                visits += 1;
                continue;
            }
            let distance = (separation * 1e6).round();
            if best.is_none_or(|(nearest, _)| distance < nearest) {
                best = Some((distance, segment.time(f)));
            }
        }
        if contact
            .cycle_stroke
            .is_some_and(|stroke| stroke.visit.is_some())
        {
            return None;
        }
        unique.or_else(|| best.map(|(_, time)| time - start))
    }
}

impl CollisionClock {
    pub(super) fn track(&mut self, contact: &Finding) {
        if let Some(source) = contact.source {
            self.0.entry((source.span, source.index)).or_default();
        }
    }
}

/// Only record the segments needed for a marked source. Synthesized start
/// motion can share its source indices with the first authored move.
pub(super) fn record<'a>(
    summaries: &mut MotionSummary,
    lowered: &Lowered,
    moves: impl Iterator<Item = (&'a TcpMove, f64, f64)>,
    paths: &[Toolpath],
) {
    let items = lowered.items.iter().flat_map(|item| {
        let count = match item {
            LoweredItem::Move(_) => 1,
            LoweredItem::Cycle(c) => c.expanded.len(),
            LoweredItem::Reposition(r) => r.expanded.len(),
            LoweredItem::Event(_) => 0,
        };
        std::iter::repeat_n(item, count)
    });
    for ((movement, start, duration), item) in moves.zip(items) {
        let Some(id) = lowered.ops.get(movement.op).map(|op| &op.0) else {
            continue;
        };
        let Some(op) = summaries.operations.get_mut(id) else {
            continue;
        };
        if op.collision_moves.0.is_empty() {
            continue;
        }
        // A preview may have omitted other operations. Look up the path
        // by identity if its original position no longer matches.
        let Some(source) = paths
            .get(movement.op)
            .filter(|path| &path.op.0 == id)
            .or_else(|| paths.iter().find(|path| &path.op.0 == id))
            .and_then(|path| path.spans.get(movement.source.span as usize))
        else {
            continue;
        };
        let authored = match (source, item) {
            (Span::Cycle { .. }, LoweredItem::Cycle(_)) => true,
            (Span::Reposition { reason, .. }, LoweredItem::Reposition(r)) => *reason == r.reason,
            (_, LoweredItem::Move(m)) => m.tag.is_some(),
            _ => false,
        };
        if !authored {
            continue;
        }
        // The tip in the part frame, as a contact's witness is.
        let tip = |[x, y, z, ..]: Joints| Point3::new(x, y, z);
        let from = tip(movement.from);
        let to = tip(movement.to);
        for (key, [begin, end]) in movement.source_intervals() {
            let Some(segments) = op.collision_moves.0.get_mut(&(key.span, key.index)) else {
                continue;
            };
            segments.push(Segment {
                t0: start + begin * duration,
                dt: (end - begin) * duration,
                from: from.lerp(to, begin),
                to: from.lerp(to, end),
                fixed: matches!(source, Span::ConstantAxis { .. }),
                phase: match source {
                    Span::Cycle { .. } => {
                        chipwise_cam::verification::cycle_phase(movement.semantic)
                    }
                    _ => None,
                },
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_finding::{At, Class, Code, MoveFraction, Severity};
    use serde_json::json;

    fn segment(t0: f64, dt: f64, x0: f64, x1: f64, fixed: bool) -> Segment {
        Segment {
            t0,
            dt,
            from: Point3::new(x0, 0., 0.),
            to: Point3::new(x1, 0., 0.),
            fixed,
            phase: (!fixed).then_some(if x1 > x0 {
                CyclePhase::Plunge
            } else {
                CyclePhase::Retract
            }),
        }
    }

    /// A cut out and back along X, each way in two chords, then a hole
    /// whose retract retraces its plunge. `slow` stretches every move.
    fn summary(slow: f64) -> OperationMotionSummary {
        let segment = |t0: f64, dt: f64, x0, x1, fixed| {
            segment(10. + (t0 - 10.) * slow, dt * slow, x0, x1, fixed)
        };
        OperationMotionSummary {
            first_move_start: Some(10.),
            last_move_end: 10. + 30. * slow,
            collision_moves: CollisionClock(BTreeMap::from([
                (
                    (4, 0),
                    vec![
                        segment(14., 2., 0., 1., true),
                        segment(16., 8., 1., 2., true),
                    ],
                ),
                ((4, 1), vec![segment(24., 4., 2., 0., true)]),
                (
                    (5, 3),
                    vec![
                        segment(28., 10., 0., 12., false),
                        segment(38., 2., 12., 0., false),
                    ],
                ),
            ])),
            ..Default::default()
        }
    }

    fn contact(span: u32, index: u32, fraction: Option<f64>, x: f64) -> Finding {
        Finding {
            setup: Some("top".into()),
            op: Some("cut".into()),
            at: Some(At {
                frame: Frame::Part,
                xyz: [x, 0., 0.],
            }),
            source: Some(chipwise_finding::Span { span, index }),
            move_fraction: fraction.and_then(MoveFraction::new),
            ..Finding::new(
                Code::scoped("plan", "stock_contact"),
                Class::Collision,
                Severity::Error,
            )
        }
    }

    /// Three cuts of unequal length share one physical command. Contact
    /// fractions belong to their own cuts, including the last one.
    #[test]
    fn joined_contacts_keep_each_source_on_the_command_clock() {
        use chipwise_geom::{Curve3, Unit3};
        use chipwise_kinematics::{LowerOptions, Setup, lower, profiles};
        use chipwise_toolpath::{Feed, Move, MoveKind, OpId, ToolId};
        let moves = [0., 2., 6., 16.]
            .windows(2)
            .map(|pair| Move {
                curve: Curve3::line(Point3::new(pair[0], 0., 0.), Point3::new(pair[1], 0., 0.))
                    .unwrap(),
                feed: Feed::PerMinute(300.),
                kind: MoveKind::Cut,
                tag: Default::default(),
            })
            .collect();
        let path = Toolpath {
            op: OpId("cut".into()),
            tool: ToolId("mill".into()),
            spans: vec![Span::ConstantAxis {
                axis: Unit3::Z,
                moves,
            }],
            tolerance: Default::default(),
        };
        let paths = [path];
        let machine = profiles::named("xyz").unwrap().without_bodies();
        let lowered = lower(
            &paths,
            &machine,
            &Setup::default(),
            &LowerOptions::default(),
            None,
        )
        .unwrap();
        assert_eq!(lowered.moves().count(), 1);
        let cmd = lowered.moves().next().unwrap();
        let mut summaries = MotionSummary::default();
        let op = summaries.operations.entry("cut".into()).or_default();
        op.first_move_start = Some(cmd.start_s);
        let hits = [1., 4., 11.];
        for (index, x) in hits.iter().enumerate() {
            op.collision_moves
                .track(&contact(0, index as u32, Some(0.5), *x));
        }
        // A generated move or a filtered-out path has no entry here.
        let mut preview = lowered.clone();
        let mut synthetic = cmd.clone();
        synthetic.source.span = u32::MAX;
        preview.items.push(LoweredItem::Move(synthetic));
        let mut omitted = paths[0].clone();
        omitted.op.0 = "omitted".into();
        omitted.spans.clear();
        let moves = preview
            .moves()
            .map(|m| (m, m.start_s, m.achievable_duration_s()));
        record(
            &mut summaries,
            &preview,
            moves,
            &[omitted, paths[0].clone()],
        );
        for (index, x) in hits.into_iter().enumerate() {
            let hit = contact(0, index as u32, Some(0.5), x);
            let t = summaries.operations["cut"].contact_time(&hit).unwrap();
            assert!((t - cmd.achievable_duration_s() * x / 16.).abs() < 1e-10);
        }
    }

    #[test]
    fn a_contact_is_timed_at_its_station_on_the_achievable_segments() {
        let clock = summary(1.);
        // Three quarters of the way along a move lowered as two chords:
        // half way along the second, slower one.
        let out = contact(4, 0, Some(0.75), 1.5);
        assert_eq!(clock.contact_time(&out), Some(10.));
        // The way back passes the same point. It is another station, and
        // another contact, at another time.
        let back = contact(4, 1, Some(0.25), 1.5);
        assert_eq!(out.at, back.at);
        assert_ne!(out.id(), back.id());
        assert_eq!(clock.contact_time(&back), Some(15.));
        // Without stroke evidence this point alone cannot distinguish visits.
        let mut hole = contact(5, 3, Some(0.5), 6.);
        assert_eq!(clock.contact_time(&hole), None, "either visit is possible");
        hole.cycle_stroke = Some(chipwise_finding::CycleStroke {
            phase: CyclePhase::Plunge,
            visit: None,
        });
        assert_eq!(clock.contact_time(&hole), Some(23.));
        hole.cycle_stroke.as_mut().unwrap().phase = CyclePhase::Retract;
        assert_eq!(clock.contact_time(&hole), Some(29.));
        // A witness with no station on a fixed move is found the same way.
        assert_eq!(clock.contact_time(&contact(4, 0, None, 1.5)), Some(10.));
        // No clock for a move that was not lowered, or a contact with
        // neither a station nor a part-frame witness.
        assert_eq!(clock.contact_time(&contact(9, 0, Some(0.5), 1.)), None);
        let mut elsewhere = contact(5, 3, None, 6.);
        elsewhere.at.as_mut().unwrap().frame = Frame::Setup;
        assert_eq!(clock.contact_time(&elsewhere), None);
        // A stretch cut out of the path is placed by its share of feed time.
        assert_eq!(clock.trim_time(&json!({"fraction":0.5})), Some(15.));
        assert_eq!(clock.trim_time(&json!({"span":4,"item":0})), None);
    }

    /// The same contacts on a slower clock: each keeps its identity and its
    /// station, and only its time moves.
    #[test]
    fn a_change_of_timebase_moves_the_time_and_not_the_contact() {
        let (fast, slow) = (summary(1.), summary(3.));
        for found in [
            contact(4, 0, Some(0.75), 1.5),
            contact(4, 1, Some(0.25), 1.5),
            Finding {
                cycle_stroke: Some(chipwise_finding::CycleStroke {
                    phase: CyclePhase::Retract,
                    visit: None,
                }),
                ..contact(5, 3, Some(0.5), 6.)
            },
        ] {
            let before = found.id();
            let (early, late) = (
                fast.contact_time(&found).unwrap(),
                slow.contact_time(&found).unwrap(),
            );
            assert!((late - 3. * early).abs() < 1e-9, "{early} {late}");
            assert_eq!(found.id(), before);
        }
    }

    #[test]
    fn pecks_revisit_the_same_point_and_only_known_visits_get_a_time() {
        // Two pecks from X0 into the part, with a rapid re-entry to X3.
        // X3.5 lies on both plunges and on both withdrawals.
        for feed_time in [1., 3.] {
            let mut clock = summary(1.);
            let mut reentry = segment(14. + 4. * feed_time, 1., 0., 3., false);
            reentry.phase = Some(CyclePhase::Rapid);
            clock.collision_moves.0.insert(
                (5, 3),
                vec![
                    segment(10., 4. * feed_time, 0., 4., false),
                    segment(10. + 4. * feed_time, 4., 4., 0., false),
                    reentry,
                    segment(15. + 4. * feed_time, 5. * feed_time, 3., 8., false),
                    segment(15. + 9. * feed_time, 8., 8., 0., false),
                ],
            );
            for (phase, first, second) in [
                (CyclePhase::Plunge, 3.5 * feed_time, 5. + 4.5 * feed_time),
                (
                    CyclePhase::Retract,
                    4. * feed_time + 0.5,
                    9.5 + 9. * feed_time,
                ),
            ] {
                let found = |visit, x| Finding {
                    cycle_stroke: Some(chipwise_finding::CycleStroke { phase, visit }),
                    ..contact(5, 3, None, x)
                };
                let time = |visit| clock.contact_time(&found(visit, 3.5));
                assert_eq!(time(None), None);
                assert_eq!(time(Some(0)), Some(first));
                assert_eq!(time(Some(1)), Some(second));
                assert_eq!(time(Some(2)), None);
                assert_ne!(found(Some(0), 3.5).id(), found(Some(1), 3.5).id());
                assert!(clock.contact_time(&found(None, 7.)).is_some());
                assert_eq!(clock.contact_time(&found(None, 9.)), None);
            }
        }
    }
}
