//! Compare source occurrences, not cut length or the number of reports.
//! A whole occurrence is implicit when it has no gaps. A clipped occurrence
//! keeps its directed intervals, and its reconstructed cuts still have to
//! match every emitted move before this proof can be used.

use super::{ResolvedPass, Route, order};
use crate::link::{
    LinkReport,
    delivery::{Delivery, Station},
    trim::Run,
};
use std::{collections::BTreeMap, ops::Range};

#[derive(Debug, PartialEq)]
enum Gap {
    Whole,
    Intervals {
        reversed: bool,
        spans: Vec<Range<Station>>,
    },
}

#[derive(Default, Debug, PartialEq)]
pub(super) struct Gaps(BTreeMap<usize, Gap>);

impl Gaps {
    pub(super) fn complete(&self) -> bool {
        self.0.is_empty()
    }

    /// Every gap left by this route must already be missing in the
    /// incumbent. Opposite directed clips are incomparable. Complete
    /// strokes may still use the strategy's authorized direction choices.
    pub(super) fn preserves(&self, incumbent: &Self) -> bool {
        self.0
            .iter()
            .all(|(id, new)| match (new, incumbent.0.get(id)) {
                (_, Some(Gap::Whole)) => true,
                (
                    Gap::Intervals {
                        reversed: a,
                        spans: x,
                    },
                    Some(Gap::Intervals {
                        reversed: b,
                        spans: y,
                    }),
                ) if a == b => {
                    let mut old = y.iter().peekable();
                    x.iter().all(|want| {
                        while old.peek().is_some_and(|gap| gap.end <= want.start) {
                            old.next();
                        }
                        old.peek()
                            .is_some_and(|gap| gap.start <= want.start && want.end <= gap.end)
                    })
                }
                _ => false,
            })
    }

    /// The reports are in execution order. A single source piece can
    /// produce multiple runs. They must be contiguous in that order.
    pub(super) fn register(
        &mut self,
        passes: &[ResolvedPass],
        route: &Route<'_>,
        report: &LinkReport,
    ) -> Option<BTreeMap<usize, ResolvedPass>> {
        let mut intervals: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for gap in report.omitted.iter().filter_map(|o| o.interval) {
            intervals.entry(gap.piece_index).or_default().push(gap);
        }
        let mut clipped = BTreeMap::new();
        let mut row = 0;
        for step in route.steps {
            let i = step.index;
            let first = row;
            while let Some(piece) = report.pieces.get(row).filter(|p| p.piece_index == i) {
                if step.reversed != piece.reversed || piece.pass_id != passes[i].info.id {
                    return None;
                }
                row += 1;
            }
            let Some(gaps) = intervals.remove(&i) else {
                match row - first {
                    0 => {
                        self.0.insert(i, Gap::Whole);
                    }
                    1 => {}
                    _ => return None,
                }
                continue;
            };
            // Unknown origin after a seam rotation cannot establish
            // containment on the original occurrence.
            if first == row
                || step.movable_start()
                || route.seams.iter().any(|(j, p)| *j == i && p.is_some())
            {
                return None;
            }
            let reversed = step.reversed.then(|| order::reverse_piece(&passes[i]));
            let pass = reversed.as_ref().unwrap_or(&passes[i]);
            let mut source = Delivery::new(0..pass.samples.len() - 1);
            let mut spans: Vec<Range<Station>> = Vec::new();
            let mut index = first;
            let mut retain = |span| {
                clipped.insert(index, Run::from_interval(span).piece(pass)?);
                index += 1;
                Some(())
            };
            for gap in gaps {
                if gap.reversed != step.reversed
                    || ![gap.start, gap.end]
                        .iter()
                        .all(|s| (0.0..1.0).contains(&s.1))
                {
                    return None;
                }
                let left =
                    Station::new(gap.start.0, gap.start.1)..Station::new(gap.end.0, gap.end.1);
                if spans.last().is_some_and(|last| left.start < last.end) {
                    return None;
                }
                if let Some(before) = source.record(left.clone()).ok()? {
                    retain(before)?;
                }
                if let Some(last) = spans.last_mut()
                    && left.start == last.end
                {
                    last.end = left.end;
                } else {
                    spans.push(left);
                }
            }
            if let Some(tail) = source.remaining() {
                retain(tail)?;
            }
            if index != row {
                return None;
            }
            self.0.insert(
                i,
                Gap::Intervals {
                    reversed: step.reversed,
                    spans,
                },
            );
        }
        (intervals.is_empty() && row == report.pieces.len()).then_some(clipped)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn one(id: usize, range: Range<f64>, reversed: bool) -> Gaps {
        Gaps(BTreeMap::from([(
            id,
            Gap::Intervals {
                reversed,
                spans: vec![Station::new(2, range.start)..Station::new(2, range.end)],
            },
        )]))
    }
    #[test]
    fn shifted_equal_count_or_shorter_gaps_cannot_trade_source_intervals() {
        let old = one(3, 0.25..0.75, false);
        for candidate in [
            one(4, 0.25..0.75, false),
            one(3, 0.375..0.875, false),
            one(3, 0.125..0.375, false),
            one(3, 0.375..0.5, true),
        ] {
            assert!(!candidate.preserves(&old));
            assert!(!old.preserves(&candidate));
        }
        let split = Gaps(BTreeMap::from([(
            3,
            Gap::Intervals {
                reversed: false,
                spans: vec![
                    Station::new(2, 0.25)..Station::new(2, 0.375),
                    Station::new(2, 0.5)..Station::new(2, 0.75),
                ],
            },
        )]));
        assert!(split.preserves(&old));
        assert!(!old.preserves(&split));
        assert!(Gaps::default().preserves(&split));
        assert!(split.preserves(&Gaps(BTreeMap::from([(3, Gap::Whole)]))));
    }
    /// Two cut spans separated by a lift. Equal gap counts and even equal
    /// lengths say nothing about which portions of the source were kept.
    #[test]
    fn split_delivery_must_match_the_report_before_containment_can_decide() {
        use super::super::{Cost, LinkOptions};
        use crate::link::{
            LeadSelection, LinkKind, PieceLinkReport,
            order::{PieceOrder, Start},
        };
        use crate::{
            pattern::PassInfo,
            pipeline::{OmittedCut, OmittedInterval, PlanError, PlanErrorKind, Stage},
        };
        use chipwise_geom::{Curve3, Point3, Unit3, Vec3};
        use chipwise_toolpath::{Clearance, Feed, Move, MoveKind, OpId, PoseSample, Span};
        let feed = Feed::PerMinute(100.);
        let source = ResolvedPass {
            info: PassInfo::cut(7, 0.),
            samples: [Point3::ZERO, 4. * Vec3::X]
                .map(|tip| PoseSample {
                    tip,
                    axis: Unit3::Z,
                    kind: MoveKind::Cut,
                    feed,
                    contact: None,
                    tag: Default::default(),
                })
                .into(),
            curves: vec![],
            guide_parameters: None,
            axis_decisions: vec![],
            off_contact: vec![],
            split_before: None,
            split_after: None,
        };
        let steps = [PieceOrder {
            index: 0,
            reversed: false,
            start: Start::Fixed,
        }];
        let route = Route::new(&steps);
        let piece = PieceLinkReport {
            piece_index: 0,
            pass_id: 7,
            reversed: false,
            incoming: LinkKind::Start,
            lead_in: LeadSelection::None,
            lead_out: LeadSelection::None,
            entry: None,
            lead_in_blocked: None,
            lead_out_blocked: None,
            lead_in_obstacle: None,
            lead_out_obstacle: None,
            lead_in_at: None,
            lead_out_at: None,
        };
        let mut options = LinkOptions::default();
        options.leads.at_run_ends = true;
        let measure = |from: f64, to: f64, reported: f64, lift: f64| {
            let mut gap = OmittedCut::piece(&PlanError::new(
                &OpId("wall".into()),
                Stage::Linking,
                None,
                PlanErrorKind::CollisionUnresolved,
                "Blocked run.",
            ));
            gap.interval = Some(OmittedInterval {
                piece_index: 0,
                reversed: false,
                start: (0, reported),
                end: (0, to),
            });
            let report = LinkReport {
                trials: 0,
                clearance: Clearance::Plane {
                    point: lift * Vec3::Z,
                    normal: Unit3::Z,
                },
                pieces: vec![
                    piece,
                    PieceLinkReport {
                        incoming: LinkKind::FullRetract,
                        ..piece
                    },
                ],
                swept_queries: 0,
                stock_commits: 0,
                omitted: vec![gap],
            };
            let a = 4. * from * Vec3::X;
            let b = 4. * to * Vec3::X;
            let top = lift * Vec3::Z;
            let line = |from, to, kind| Move {
                curve: Curve3::Line { from, to },
                kind,
                feed,
                tag: Default::default(),
            };
            let spans = vec![Span::ConstantAxis {
                axis: Unit3::Z,
                moves: vec![
                    line(Point3::ZERO, a, MoveKind::Cut),
                    line(a, a + top, MoveKind::Retract),
                    line(a + top, b + top, MoveKind::Link),
                    line(b + top, b, MoveKind::Plunge),
                    line(b, 4. * Vec3::X, MoveKind::Cut),
                ],
            }];
            Cost::measure(
                std::slice::from_ref(&source),
                &route,
                &options,
                &(spans, report, vec![]),
            )
        };
        let original = measure(0.25, 0.75, 0.25, 2.).unwrap();
        let shorter = measure(0.125, 0.625, 0.125, 1.).unwrap();
        let more = measure(0.375, 0.5, 0.375, 5.).unwrap();
        assert!(!shorter.better(&original) && !original.better(&shorter));
        assert!(more.better(&original) && !original.better(&more));
        assert!(measure(0.25, 0.75, 0.375, 2.).is_none());
    }
}
