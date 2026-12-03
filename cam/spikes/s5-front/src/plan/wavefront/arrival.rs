//! Verify closed-region proposals against the stock the schedule can reach.

use crate::{
    clearance::ClearedColumns,
    eval::FinishStretch,
    section::{Level, MoveKind, PassFamily, PathPoint, Point},
};

use super::super::{Block, EPS, Join, Planner, Trial, geometry::distance, motion::CutReplay};
use super::chart::Chart;

#[derive(Clone)]
pub(in super::super) struct Replay {
    chart: Chart,
    depth: f64,
    stock: ClearedColumns,
    section: CutReplay,
    consumed: usize,
    entries: Vec<std::ops::Range<usize>>,
}

impl Replay {
    pub(super) fn new(level: &Level, stock: &ClearedColumns, chart: Chart) -> Result<Self, String> {
        Ok(Self {
            chart,
            depth: level.depth,
            stock: stock.clone(),
            section: CutReplay::new(level)?,
            consumed: 1,
            entries: Vec::new(),
        })
    }

    fn sync(&mut self, path: &[PathPoint]) {
        for i in self.consumed..path.len() {
            let [a, b] = [path[i - 1], path[i]].map(|p| self.chart.world_pose(p));
            if b.kind.is_cut_pass() {
                self.stock.stamp(a, b);
                let _ = self.section.sweep(a.xy(), b.xy(), false, false);
            } else if let Some(entry) = self.entries.iter().find(|entry| entry.contains(&i)) {
                self.stock.stamp(a, b);
                self.section.stamp_entry(a, b, self.depth);
                if i + 1 == entry.end {
                    let endpoint = PathPoint {
                        kind: MoveKind::Cut,
                        ..b
                    };
                    self.stock.stamp(endpoint, endpoint);
                }
            }
        }
        self.consumed = self.consumed.max(path.len());
    }
}

pub(super) fn record_entry(planner: &mut Planner<'_>, first: usize) {
    if let Some(replay) = &mut planner.closed_arrivals {
        replay.entries.push(first..planner.path.len());
    }
}

pub(super) fn clear_link(planner: &mut Planner<'_>, from: Point, to: Point) -> bool {
    let Some(replay) = &mut planner.closed_arrivals else {
        return true;
    };
    replay.sync(&planner.path);
    replay.stock.clear_link(
        replay.chart.world(from),
        replay.chart.world(to),
        replay.depth,
    )
}

pub(super) fn check(planner: &mut Planner<'_>, trial: &Trial) -> Result<(), Block> {
    let Some(replay) = &mut planner.closed_arrivals else {
        return Ok(());
    };
    replay.sync(&planner.path);
    let start = trial.lead.first().copied().unwrap_or(trial.chain[0]);
    let world = |[x, y]: Point| {
        replay.chart.world_pose(PathPoint {
            x,
            y,
            z_chart_depth: planner.level.depth,
            kind: MoveKind::Cut,
        })
    };
    let continuous = matches!(trial.join, Join::Continue)
        && planner.path.last().is_some_and(|p| {
            p.xy() == start && (p.z_chart_depth - planner.level.depth).abs() <= EPS
        });
    if !continuous && !replay.stock.clear_arrival(world(start).xy(), replay.depth) {
        return Err(Block {
            at: start,
            reason: "closed pass has no axial arrival on committed stock",
        });
    }
    let mut section = replay.section.clone();
    for pair in trial.chain.windows(2) {
        let [a, b] = [pair[0], pair[1]].map(world);
        let finishing = trial
            .finish
            .iter()
            .any(|span| span.from == pair[0] && span.to == pair[1]);
        if section.sweep(a.xy(), b.xy(), true, finishing).is_err() {
            return Err(Block {
                at: pair[1],
                reason: "closed pass exceeds climb or engagement in the posted section chart",
            });
        }
    }
    Ok(())
}

/// The unscheduled planner lacks the world-section load replay above. Test a
/// chosen peel and its finishing records in the independent chart first.
pub(super) fn planar_load(planner: &Planner<'_>, trial: &Trial) -> Result<(), Block> {
    if planner.closed_arrivals.is_some() {
        return Ok(());
    }
    let Some(&start) = trial.chain.first() else {
        return Ok(());
    };
    super::crossings::in_world(|level, chart| {
        let mut draft = planner.clone();
        draft.profile = Default::default();
        draft.commit_as(trial.clone(), PassFamily::CornerPeel);
        let path: Vec<_> = draft.path.iter().map(|&p| chart.world_pose(p)).collect();
        let finish: Vec<_> = draft.finish_stretches.iter().map(|span| {
            let [from, to] = [span.from, span.to].map(|point| chart.world(point));
            FinishStretch { from, to, length_mm: distance(from, to) }
        }).collect();
        let at = trial.chain.last().copied().unwrap_or(start);
        let (_, verification) = crate::eval::evaluate_tagged_after(
            level,
            &path,
            &finish,
            finish.iter().map(|span| span.length_mm).sum(),
            &draft.pass_tags,
            &draft.lead_tags,
            &draft.path_exceptions,
        ).map_err(|_| Block {
            at,
            reason: "terminal peel cannot be replayed in the independent section chart",
        })?;
        if verification.non_climb_mm > 0.0 {
            return Err(Block {
                at,
                reason: "terminal peel has left-side stock in the independent section chart",
            });
        }
        if verification.over_normal_unrecorded_mm > 0.0
            || verification.over_finishing_limit_mm > 0.0
            || verification.unmatched_finish_stretches > 0
            || !verification.finish_budget_ok
        {
            return Err(Block {
                at,
                reason: "terminal peel exceeds its recorded allowance in the independent section chart",
            });
        }
        Ok(())
    })
    .unwrap_or(Ok(()))
}
