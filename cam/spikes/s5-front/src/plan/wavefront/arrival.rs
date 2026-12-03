//! Verify recovery proposals against the stock the schedule can reach.

use super::inventory::mark;
use crate::{
    clearance::ClearedColumns,
    eval::{FinishStretch, SectionTravelStock},
    section::{Level, MoveKind, PassFamily, PathPoint, Point},
};

use super::super::{
    Block, EPS, Join, Planner, Trial,
    geometry::{distance, lerp},
    material::Material,
    motion::CutReplay,
};
use super::chart::Chart;

/// An outward withdrawal must clear the inflated capsule before feeding
/// around the blank. The exact exterior-face proof covers the cutter only.
fn exterior_departure(stock: &ClearedColumns, from: Point, to: Point) -> bool {
    let margin = super::super::LINK_MARGIN;
    stock.outside_blank(from, to)
        && stock.clear_height(to, to, margin) == f64::NEG_INFINITY
        && stock.clear_height(from, from, margin) != f64::NEG_INFINITY
}

pub(in super::super) struct PlanarTransfer {
    material: Material,
    depth: f64,
    consumed: usize,
}

impl PlanarTransfer {
    pub(in super::super) fn new(level: &Level) -> Result<Self, String> {
        Ok(Self {
            material: Material::new(level, false)?,
            depth: level.depth,
            consumed: 1,
        })
    }

    pub(in super::super) fn sync(&mut self, output: &[PathPoint]) {
        for i in self.consumed..output.len() {
            let [a, b] = [output[i - 1], output[i]];
            if !b.kind.is_cut_pass() && !b.kind.is_entry() {
                continue;
            }
            let plane = self.depth + EPS;
            if a.z_chart_depth > plane && b.z_chart_depth > plane {
                continue;
            }
            let from = if a.z_chart_depth > plane {
                let fraction = (a.z_chart_depth - plane) / (a.z_chart_depth - b.z_chart_depth);
                lerp(a.xy(), b.xy(), fraction)
            } else {
                a.xy()
            };
            let count = (distance(from, b.xy()) / self.material.pitch)
                .ceil()
                .max(1.0) as usize;
            for i in 0..=count {
                self.material
                    .stamp(lerp(from, b.xy(), i as f64 / count as f64));
            }
        }
        // The raw schedule can retract a provisional travel-only suffix.
        self.consumed = output.len().max(1);
    }

    pub(in super::super) fn allows(&self, stock: &ClearedColumns, from: Point, to: Point) -> bool {
        !exterior_departure(stock, from, to)
            || self
                .material
                .clear_capsule(from, to, self.material.radius * (1.0 + 1.0 / 120.0))
    }
}

#[derive(Clone)]
pub(in super::super) struct Replay {
    chart: Chart,
    depth: f64,
    wall_retry: bool,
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
        wall_retry: bool,
    ) -> Result<Self, String> {
        Ok(Self {
            chart,
            depth: level.depth,
            wall_retry,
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
    mark("arrival.posted_pass");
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
        mark("arrival.posted_pass_no_arrival");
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
            mark("arrival.posted_pass_load_refused");
            return Err(Block {
                at: pair[1],
                reason: "pass exceeds climb or engagement in the posted section chart",
            });
        }
    }
    mark("arrival.posted_pass_accepted");
    Ok(())
}

/// Check the emitted wall approach and each subsequent chord in schedule order.
pub(super) fn check_wall(planner: &mut Planner<'_>, trial: &Trial) -> Result<(), Block> {
    let Some(start) = trial.lead.first().or_else(|| trial.chain.first()).copied() else {
        return Err(Block {
            at: planner.field.origin,
            reason: "wall recovery has no usable chord",
        });
    };
    if !wall_retry(planner) {
        return check(planner, trial);
    }
    let air = planner.contour_air(trial);
    let Some(replay) = &mut planner.closed_arrivals else {
        return Ok(());
    };
    replay.sync(&planner.path);
    let (Some(mut stock), Some(mut section)) = (replay.stock.clone(), replay.section.clone())
    else {
        return Ok(());
    };
    mark("arrival.wall_run");
    let world = |point| replay.chart.world(point);
    let depth = replay.depth;
    let current = planner
        .path
        .last()
        .filter(|p| (p.z_chart_depth - planner.level.depth).abs() <= EPS);
    let route_clear = |from: Point, route: &[Point]| {
        std::iter::once(from)
            .chain(route.iter().copied())
            .zip(route.iter().copied().chain([start]))
            .all(|(a, b)| a == b || stock.clear_link(world(a), world(b), depth))
    };
    let reachable = match trial.join {
        Join::Continue => current.is_some_and(|p| p.xy() == start),
        Join::ClearRapid | Join::Down => {
            current.is_some_and(|p| route_clear(p.xy(), &trial.return_link))
                || stock.clear_arrival(world(start), depth)
        }
        Join::Lift(air) => {
            let landing = air.unwrap_or(start);
            stock.clear_arrival(world(landing), depth)
                && (landing == start || route_clear(landing, &[]))
        }
    };
    if !reachable {
        mark("arrival.wall_run_no_arrival");
        return Err(Block {
            at: start,
            reason: "wall recovery has no arrival on scheduled stock",
        });
    }
    let chords = trial.lead.windows(2).map(|chord| (chord, false)).chain(
        trial.chain.windows(2).enumerate().map(|(i, chord)| {
            (
                chord,
                air.iter()
                    .any(|&(first, last, _)| (first..last).contains(&i)),
            )
        }),
    );
    for (chord, clear) in chords {
        let [a, b] = [world(chord[0]), world(chord[1])];
        if clear {
            if !stock.clear_link(a, b, depth) && !stock.clear_arrival(b, depth) {
                mark("arrival.wall_run_no_transfer");
                return Err(Block {
                    at: chord[1],
                    reason: "wall recovery air span has no transfer or axial arrival on scheduled stock",
                });
            }
            continue;
        }
        let finishing = trial
            .finish
            .iter()
            .any(|span| span.from == chord[0] && span.to == chord[1]);
        if section.sweep(a, b, true, finishing).is_err() {
            if section
                .committed_climb(&stock, a, b, depth, finishing)
                .is_err()
            {
                mark("arrival.wall_run_load_refused");
                return Err(Block {
                    at: chord[1],
                    reason: "wall recovery exceeds climb or engagement on scheduled stock",
                });
            }
            let _ = section.sweep(a, b, false, finishing);
        }
        let pose = |[x, y]: Point| PathPoint {
            x,
            y,
            z_chart_depth: depth,
            kind: MoveKind::Cut,
        };
        stock.stamp(pose(a), pose(b));
    }
    mark("arrival.wall_run_accepted");
    Ok(())
}

pub(super) fn has_schedule(planner: &Planner<'_>) -> bool {
    planner
        .closed_arrivals
        .as_ref()
        .is_some_and(|replay| replay.stock.is_some())
}

pub(super) fn wall_retry(planner: &Planner<'_>) -> bool {
    planner
        .closed_arrivals
        .as_ref()
        .is_some_and(|r| r.wall_retry)
}

/// The unscheduled planner lacks the world-section load replay above. Test a
/// chosen peel and its finishing records in the independent chart first.
pub(super) fn planar_load(planner: &Planner<'_>, trial: &Trial) -> Result<(), Block> {
    if has_schedule(planner) {
        return Ok(());
    }
    let Some(&start) = trial.chain.first() else {
        return Ok(());
    };
    super::crossings::in_world(|level, chart| {
        mark("arrival.planar_pass");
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
        mark("arrival.planar_pass_accepted");
        Ok(())
    })
    .unwrap_or(Ok(()))
}
