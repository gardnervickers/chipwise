//! Verify recovery proposals against the stock the schedule can reach.

use crate::{
    clearance::ClearedColumns,
    eval::{FinishStretch, SectionTravelStock},
    section::{Level, MoveKind, PassFamily, PathPoint, Point},
};

use super::super::{Block, EPS, Join, Planner, Trial, geometry::distance, motion::CutReplay};
use super::chart::Chart;

#[derive(Clone)]
pub(in super::super) struct Replay {
    chart: Chart,
    depth: f64,
    stock: Option<ClearedColumns>,
    section: Option<CutReplay>,
    travel: SectionTravelStock,
    consumed: usize,
    entries: Vec<std::ops::Range<usize>>,
}

impl Replay {
    pub(super) fn new(
        level: &Level,
        stock: Option<&ClearedColumns>,
        chart: Chart,
    ) -> Result<Self, String> {
        Ok(Self {
            chart,
            depth: level.depth,
            stock: stock.cloned(),
            section: stock.map(|_| CutReplay::new(level)).transpose()?,
            travel: SectionTravelStock::new(level, &level.before_path)?,
            consumed: 1,
            entries: Vec::new(),
        })
    }

    fn sync(&mut self, path: &[PathPoint]) {
        for i in self.consumed..path.len() {
            let [a, b] = [path[i - 1], path[i]].map(|p| self.chart.world_pose(p));
            self.travel.stamp(a, b);
            if b.kind.is_cut_pass() {
                if let Some(stock) = &mut self.stock {
                    stock.stamp(a, b);
                }
                if let Some(section) = &mut self.section {
                    let _ = section.sweep(a.xy(), b.xy(), false, false);
                }
            } else if let Some(entry) = self.entries.iter().find(|entry| entry.contains(&i)) {
                if let Some(stock) = &mut self.stock {
                    stock.stamp(a, b);
                    if i + 1 == entry.end {
                        let endpoint = PathPoint {
                            kind: MoveKind::Cut,
                            ..b
                        };
                        stock.stamp(endpoint, endpoint);
                    }
                }
                if let Some(section) = &mut self.section {
                    section.stamp_entry(a, b, self.depth);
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
    let [from, to] = [from, to].map(|point| replay.chart.world(point));
    replay.travel.clear(from, to)
        && replay
            .stock
            .as_ref()
            .is_none_or(|stock| stock.clear_link(from, to, replay.depth))
}

pub(super) struct SectionTravel {
    chart: Chart,
    depth: f64,
    stock: SectionTravelStock,
}

impl SectionTravel {
    pub(super) fn clear(&self, from: Point, to: Point) -> bool {
        self.stock
            .clear(self.chart.world(from), self.chart.world(to))
    }

    pub(super) fn stamp(&mut self, from: Point, to: Point) {
        let pose = |point| {
            let [x, y] = self.chart.world(point);
            PathPoint {
                x,
                y,
                z_chart_depth: self.depth,
                kind: MoveKind::Cut,
            }
        };
        self.stock.stamp(pose(from), pose(to));
    }
}

fn section_travel(planner: &mut Planner<'_>, unposted_only: bool) -> Option<SectionTravel> {
    let replay = planner.closed_arrivals.as_mut()?;
    if unposted_only && replay.stock.is_some() {
        return None;
    }
    replay.sync(&planner.path);
    Some(SectionTravel {
        chart: replay.chart,
        depth: replay.depth,
        stock: replay.travel.clone(),
    })
}

pub(super) fn unposted_travel(planner: &mut Planner<'_>) -> Option<SectionTravel> {
    section_travel(planner, true)
}

/// The section raster follows the emitted prefix, including the cuts on
/// this run. Keep a chord fed if that raster cannot clear it as travel.
pub(super) fn certify_wall_travel(planner: &mut Planner<'_>, trial: &mut Trial) {
    if !trial.clear_chords.contains(&true) {
        return;
    }
    let Some(mut travel) = section_travel(planner, false) else {
        return;
    };
    for (pair, clear) in trial.chain.windows(2).zip(&mut trial.clear_chords) {
        let [a, b] = [pair[0], pair[1]];
        *clear &= travel.clear(a, b);
        if !*clear {
            travel.stamp(a, b);
        }
    }
}

pub(super) fn check(planner: &mut Planner<'_>, trial: &Trial) -> Result<(), Block> {
    let Some(replay) = &mut planner.closed_arrivals else {
        return Ok(());
    };
    if replay.stock.is_none() {
        return Ok(());
    }
    replay.sync(&planner.path);
    let (Some(stock), Some(section)) = (&replay.stock, &replay.section) else {
        return Ok(());
    };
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
    if !continuous && !stock.clear_arrival(world(start).xy(), replay.depth) {
        return Err(Block {
            at: start,
            reason: "pass has no axial arrival on scheduled stock",
        });
    }
    let mut section = section.clone();
    for (index, pair) in trial.chain.windows(2).enumerate() {
        // The scheduler certifies transfers separately. They do not stamp
        // stock ahead of the next loaded chord.
        if trial.wall_contour_start.is_some() && trial.clear_chords.get(index) == Some(&true) {
            continue;
        }
        let [a, b] = [pair[0], pair[1]].map(world);
        let finishing = trial
            .finish
            .iter()
            .any(|span| span.from == pair[0] && span.to == pair[1]);
        if section.sweep(a.xy(), b.xy(), true, finishing).is_err() {
            return Err(Block {
                at: pair[1],
                reason: "pass exceeds climb or engagement in the posted section chart",
            });
        }
    }
    Ok(())
}

/// The unscheduled planner lacks the world-section load replay above. Test a
/// chosen peel and its finishing records in the independent chart first.
pub(super) fn planar_load(planner: &Planner<'_>, trial: &Trial) -> Result<(), Block> {
    if planner
        .closed_arrivals
        .as_ref()
        .is_some_and(|replay| replay.stock.is_some())
    {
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
