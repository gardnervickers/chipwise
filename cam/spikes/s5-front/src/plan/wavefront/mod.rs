//! One live-stock front at a time. The Poisson solve is a guide;
//! the existing cutter certificate decides which motion can be committed.

pub(super) mod arrival;
pub(super) mod bites;
mod chart;
mod closed;
mod closed_corner;
mod closed_entry;
mod crossings;
pub(super) mod departure;
mod entry_seed;
mod frame;
pub(super) mod inline_departure;
mod inventory;
mod level_track;
pub(super) const TRACKED_BRIDGE_RADII: f64 = 8.0;

pub(super) fn tracked_bridges_enabled() -> bool {
    level_track::bridges_enabled()
}
mod passes;
mod poisson;
mod retessellate;
mod split;
mod split_roll;
pub(super) mod stepper;
#[cfg(test)]
mod tests;
mod tracker_coverage;
mod variable_front;
mod wall;
pub(super) mod wall_lead;
pub(super) mod wedge;

use std::{
    collections::{HashMap, HashSet},
    time::Instant,
};

use serde::Serialize;

use crate::section::{MoveKind, PassFamily, Point};

use passes::{Candidate, Ending};

use super::{
    Block, Notice, Planner,
    contour::Contour,
    field::Polygon,
    geometry::{distance, segment_distance},
    material::Material,
    order::RegionPose,
};

pub(super) use chart::certificate_frame;
pub(crate) use chart::cleaned_wall_offsets;
pub(super) use chart::plan_in_chart;

#[derive(Default, Serialize)]
pub(super) struct Stats {
    #[serde(skip)]
    pub(super) closed_regions: bool,
    #[serde(skip)]
    pub(super) exterior_rim: bool,
    solves: usize,
    solve_ms: f64,
    iterations: usize,
    max_component_iterations: usize,
    repeated_levels: usize,
    open_starts: EndingCounts,
    open_ends: EndingCounts,
    #[serde(skip_serializing_if = "Option::is_none")]
    stepper: Option<stepper::Counts>,
    #[serde(skip_serializing_if = "Option::is_none")]
    level_track: Option<level_track::Counts>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    residue_sites: Vec<Point>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    trace_walls: Vec<Vec<Point>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    trace_pitch_r: Option<f64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    wall_refusals: Vec<WallRefusal>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    field_retirements: Vec<FieldRetirement>,
    exact_wall_bridges: stepper::BridgeCounts,
}

#[derive(Serialize)]
struct WallRefusal {
    at: Point,
    reason: &'static str,
}

#[derive(Serialize)]
struct FieldRetirement {
    reason: &'static str,
    stage: &'static str,
    visits: usize,
    seed: Point,
    active_sites: usize,
    tracker_refusal: Option<stepper::Refusal>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    sites: Vec<Point>,
}

pub(super) struct WallBridge {
    pub(super) first: usize,
    pub(super) route: Vec<Point>,
    receipt: stepper::BridgeReceipt,
}

struct ScheduledWall {
    run: wall::Run,
    remaining: usize,
    bridges: Option<Vec<WallBridge>>,
}

#[derive(Default, Serialize)]
struct EndingCounts {
    cleared: usize,
    tangent: usize,
    roll_off: usize,
    lift: usize,
    retrace: usize,
    #[serde(skip_serializing_if = "is_zero")]
    wall_lead: usize,
}

impl Stats {
    pub(super) fn map_trace(&mut self, map: impl Fn(Point) -> Point) {
        for point in self
            .residue_sites
            .iter_mut()
            .chain(self.trace_walls.iter_mut().flatten())
        {
            *point = map(*point);
        }
        if let Some(tracker) = &mut self.level_track {
            tracker.map_trace(&map);
        }
        for refusal in &mut self.wall_refusals {
            refusal.at = map(refusal.at);
        }
        for retirement in &mut self.field_retirements {
            retirement.seed = map(retirement.seed);
            for point in &mut retirement.sites {
                *point = map(*point);
            }
        }
    }

    pub(super) fn stepper_access_blocked(&self) -> bool {
        self.stepper
            .as_ref()
            .is_some_and(stepper::Counts::all_approaches_inaccessible)
    }

    pub(super) fn tracker_needs_open_floor(&self) -> bool {
        self.level_track
            .as_ref()
            .is_some_and(level_track::Counts::needs_open_floor)
    }

    pub(super) fn tracks_levels(&self) -> bool {
        self.level_track.is_some()
    }
}

pub(super) fn tracks_levels(mode: super::FrontMode) -> bool {
    !mode.default_wavefront && level_track::enabled()
}

fn is_zero(count: &usize) -> bool {
    *count == 0
}

const SHORT_FRONT_DIAMETERS: f64 = 3.0;
const FIELD_PITCH_RADIUS: f64 = 0.25;
const MIN_REMOVED_CELLS: usize = 4;
const COMPONENT_ITERATION_LIMIT: usize = 96;
const REPEATED_LEVEL_TOLERANCE: f64 = 1e-8;

#[derive(Default)]
struct TrialLevels {
    normal: Vec<f64>,
    finishing: Vec<f64>,
}

impl TrialLevels {
    fn insert(&mut self, level: f64, finishing: bool) -> bool {
        let levels = if finishing {
            &mut self.finishing
        } else {
            &mut self.normal
        };
        if levels
            .iter()
            .any(|&prior| (prior - level).abs() <= REPEATED_LEVEL_TOLERANCE)
        {
            return false;
        }
        levels.push(level);
        true
    }
}

fn remaining_after_pass(before: usize, after: &Material) -> Option<usize> {
    let remaining = after.residue_cells().count();
    (before.saturating_sub(remaining) >= MIN_REMOVED_CELLS).then_some(remaining)
}

impl EndingCounts {
    fn record(&mut self, ending: Ending) {
        match ending {
            Ending::Cleared => self.cleared += 1,
            Ending::Tangent => self.tangent += 1,
            Ending::RollOff => self.roll_off += 1,
            Ending::Lift => self.lift += 1,
            Ending::Retrace => self.retrace += 1,
            Ending::WallLead(_) => self.wall_lead += 1,
        }
    }
}

impl Planner<'_> {
    fn wavefront_pose(&self) -> Option<Point> {
        self.current()
            .or_else(|| self.level.before_path.first().map(|pose| pose.xy()))
    }

    pub(super) fn clear_wavefront(&mut self) -> Stats {
        if !bites::enabled() {
            return self.clear_wavefront_once();
        }
        bites::plan(self)
    }

    fn clear_wavefront_once(&mut self) -> Stats {
        let mut stepper = self.wavefront_stepper.take();
        let mut stats = Stats::default();
        let tracking = tracks_levels(self.front_mode);
        if tracking {
            stats.level_track = Some(level_track::Counts::default());
        }
        if stepper.is_some() {
            stats.stepper = Some(stepper::Counts::default());
        }
        self.replay_wavefront_entries();
        let Some(mut grid) = poisson::Grid::new(self) else {
            self.stops.push(Block {
                at: self.field.origin,
                reason: "no resolved intrinsic wavefront lattice for the legal domain",
            });
            return stats;
        };
        let mut tracker = level_track::Tracker::new(self, &mut grid);
        let mut coverage = tracking.then(|| tracker_coverage::Coverage::new(&grid, &self.material));
        let trace_geometry = tracking && level_track::trace_geometry();
        stats.closed_regions = grid.enclosed;
        let interior = wall::interior_boundary(self);
        let walls = wall::contours(self);
        let mm_per_unit =
            crossings::in_world(|_, chart| chart.local_length(1.0).recip()).unwrap_or(1.0);
        let skin_radius =
            (self.radius - crate::eval::wall_skin::tolerance(self.radius, mm_per_unit)).max(0.0);
        let mut wall_only_iterations = 0;
        let mut wall_refused_at = None;
        let mut deferred_tips = HashSet::new();
        let mut attempted = HashMap::new();
        let mut region_entries = closed_entry::Search::default();
        let mut retessellation_stock = retessellate::Stock::default();
        let variable = variable_front::enabled();
        let mut finishing_tips = false;
        let mut tried_thin_floor = false;
        let mut tracker_wall_refusal = None;
        let mut remaining = self.material.residue_cells().count();
        let mut seen_inline_transfers = self.inline_transfers.len();
        loop {
            let sweeps = self.bites.take_sweeps();
            if !sweeps.is_empty() || seen_inline_transfers < self.inline_transfers.len() {
                for sweep in sweeps {
                    grid.update(self, &sweep);
                }
                for inline in &self.inline_transfers[seen_inline_transfers..] {
                    let transfer: Vec<_> = self.path[inline.source_chord..=inline.landing_chord]
                        .iter()
                        .map(|p| p.xy())
                        .collect();
                    grid.update(self, &transfer);
                }
                seen_inline_transfers = self.inline_transfers.len();
                remaining = self.material.residue_cells().count();
                finishing_tips = false;
            }
            let mut components = grid.components();
            if components.is_empty() {
                if (tracking && !tracker.finishes_walls())
                    || (!tracking && stepper.is_some() && !grid.enclosed)
                {
                    break;
                }
                // A cutter can remove a strip that has no active field site.
                // Its exact wall is still eligible on the fine stock raster.
                if !tracking && wall_only_iterations == COMPONENT_ITERATION_LIMIT {
                    self.stops.push(Block {
                        at: self.field.origin,
                        reason: "wavefront wall strips reached their iteration limit",
                    });
                    break;
                }
                let exact_walls: Vec<_> = if tracking {
                    walls
                        .iter()
                        .filter(|wall| {
                            contour_edges(wall)
                                .any(|(a, b)| !self.material.clear_capsule(a, b, skin_radius))
                        })
                        .cloned()
                        .collect()
                } else {
                    Vec::new()
                };
                if tracking && exact_walls.is_empty() {
                    break;
                }
                let candidate = match self.scheduled_wavefront_wall(
                    if tracking { &exact_walls } else { &walls },
                    grid.frame,
                    remaining,
                    0.0,
                    &mut retessellation_stock,
                    stepper.as_mut().filter(|_| tracker.finishes_walls()),
                    &mut stats.exact_wall_bridges,
                ) {
                    Ok(result) => result,
                    Err(block) => {
                        if trace_geometry {
                            stats.wall_refusals.push(WallRefusal {
                                at: block.at,
                                reason: block.reason,
                            });
                        }
                        if tracking {
                            self.stops.push(block);
                            tracker_wall_refusal = Some(block);
                        }
                        break;
                    }
                };
                remaining = candidate.remaining;
                self.commit_wall(candidate, &mut stats);
                wall_only_iterations += 1;
                continue;
            }
            if !finishing_tips {
                components.retain(|component| !deferred_tips.contains(&component.membership()));
                if components.is_empty() {
                    finishing_tips = true;
                    continue;
                }
            }
            let current = self.wavefront_pose();
            let radius = self.radius;
            let score = |c: &poisson::Component| {
                let approach = current.map_or(0.0, |p| {
                    c.points
                        .iter()
                        .map(|&q| distance(p, q) / radius)
                        .fold(f64::INFINITY, f64::min)
                });
                (approach, -(c.points.len() as f64))
            };
            let frame = grid.frame;
            let Some(component) = components.into_iter().min_by(|a, b| {
                compare_score(score(a), score(b))
                    .then_with(|| frame.point_key(&a.points).cmp(&frame.point_key(&b.points)))
            }) else {
                break;
            };
            if !tracking
                && let (Some(search), Some(counts)) = (&mut stepper, &mut stats.stepper)
                && component.points.iter().any(|&p| !self.field.enclosed_at(p))
            {
                let time = Instant::now();
                let solved = component.touches_clear && grid.solve(&component);
                stats.solves += usize::from(component.touches_clear);
                stats.solve_ms += time.elapsed().as_secs_f64() * 1000.0;
                let result = if !solved {
                    Err(stepper::Refusal::Field)
                } else {
                    search.pass(self, &grid, &component, counts)
                };
                match result {
                    Ok(sweep) => {
                        remaining = self.material.residue_cells().count();
                        grid.update(self, &sweep);
                        finishing_tips = false;
                    }
                    Err(refusal) => {
                        counts.retire(refusal);
                        grid.retire(&component);
                        self.stops.extend(component.points.iter().map(|&at| Block {
                            at,
                            reason: refusal.description(),
                        }));
                    }
                }
                continue;
            }
            let key = component.membership();
            stats.closed_regions |= closed::owns(self, &component);
            match region_entries.activate(self, &component, &grid, &interior) {
                Ok(Some(sweep)) => {
                    remaining = self.material.residue_cells().count();
                    grid.update(self, &sweep);
                    finishing_tips = false;
                    continue;
                }
                Ok(None) => {}
                Err(block) => self.stops.push(block),
            }
            let tracking_component = tracking
                && coverage
                    .as_ref()
                    .is_some_and(|scope| !scope.uses_default(&component));
            let visits = grid.visit(&component);
            stats.iterations += 1;
            stats.max_component_iterations = stats.max_component_iterations.max(visits);
            let mut scalar_trial = None;
            if std::env::var_os("S5_TRACE_SOLVED_FIELD").is_some() {
                eprintln!(
                    "wavefront component at {:?}: {} cells, iteration {visits}",
                    component.seed,
                    component.points.len()
                );
            }
            if (tracking_component || visits <= COMPONENT_ITERATION_LIMIT)
                && wall_refused_at != Some(remaining)
                && (!tracking_component
                    || level_track::Tracker::wall_strip(self, &component, &grid))
            {
                match self.scheduled_wavefront_wall(
                    &walls,
                    grid.frame,
                    remaining,
                    SHORT_FRONT_DIAMETERS * 2.0 * self.radius,
                    &mut retessellation_stock,
                    stepper
                        .as_mut()
                        .filter(|_| (!tracking || tracking_component) && tracker.finishes_walls()),
                    &mut stats.exact_wall_bridges,
                ) {
                    Ok(candidate) => {
                        let sweep = candidate.run.cut.trial.chain.clone();
                        remaining = candidate.remaining;
                        self.commit_wall(candidate, &mut stats);
                        grid.update(self, &sweep);
                        finishing_tips = false;
                        continue;
                    }
                    Err(block) => {
                        wall_refused_at = Some(remaining);
                        if trace_geometry {
                            stats.wall_refusals.push(WallRefusal {
                                at: block.at,
                                reason: block.reason,
                            });
                        }
                    }
                }
            }
            if tracking_component
                && let (Some(search), Some(track_counts), Some(bite_counts)) =
                    (&mut stepper, &mut stats.level_track, &mut stats.stepper)
            {
                let time = Instant::now();
                let mut refined = grid.refine_entry_bank(self, &component);
                let (track_grid, track_component) = match &mut refined {
                    Some((fine, resolved)) => {
                        tracker.prepare_grid(self, fine);
                        (fine, &*resolved)
                    }
                    None => (&mut grid, &component),
                };
                let family = tracker.family(self, track_grid, track_component, track_counts);
                let solved = track_component.touches_clear
                    && (family == level_track::Family::Wall || track_grid.solve(track_component));
                stats.solves += usize::from(
                    track_component.touches_clear && family != level_track::Family::Wall,
                );
                stats.solve_ms += time.elapsed().as_secs_f64() * 1000.0;
                let mut stage = "bite handoff";
                let mut tracker_refusal = None;
                let mut outcome = "tracked";
                let first = self.path.len().saturating_sub(1);
                let result = if solved {
                    *track_counts.field_attempts.entry(family).or_default() += 1;
                    tracker
                        .pass(
                            self,
                            search,
                            track_grid,
                            track_component,
                            family,
                            track_counts,
                        )
                        .or_else(|refusal| {
                            tracker_refusal = Some(refusal);
                            if self.material.residue_cells().count() < remaining {
                                return Ok(self.path[first..].iter().map(|p| p.xy()).collect());
                            }
                            outcome = "bite";
                            if family != level_track::Family::Poisson {
                                let time = Instant::now();
                                let solved = track_grid.solve(track_component);
                                stats.solves += 1;
                                stats.solve_ms += time.elapsed().as_secs_f64() * 1000.0;
                                if !solved {
                                    stage = "Poisson solve for Wall handoff";
                                    return Err(stepper::Refusal::Field);
                                }
                            }
                            tracker.bites(
                                self,
                                search,
                                track_grid,
                                track_component,
                                track_counts,
                                bite_counts,
                            )
                        })
                } else {
                    stage = if !track_component.touches_clear {
                        "no adjoining cleared face"
                    } else {
                        "Poisson solve before tracking"
                    };
                    Err(stepper::Refusal::Field)
                };
                let after = self.material.residue_cells().count();
                let progressed = after < remaining;
                track_counts.finish_decision(if progressed { outcome } else { stage });
                match result {
                    Ok(sweep) if progressed => {
                        remaining = after;
                        grid.update(self, &sweep);
                    }
                    Err(_) if progressed => {
                        remaining = after;
                        let sweep: Vec<_> = self.path[first..].iter().map(|p| p.xy()).collect();
                        grid.update(self, &sweep);
                    }
                    result => {
                        // A visit exhausts the available tracker and bite offers.
                        // Every repeat consumes live stock or retires active sites.
                        let refusal = result.err().unwrap_or(stepper::Refusal::NoRemoval);
                        if let Some(sweep) = region_entries.recover(self, &component, &grid) {
                            remaining = self.material.residue_cells().count();
                            grid.update(self, &sweep);
                            finishing_tips = false;
                            continue;
                        }
                        let level_has_cut = self.path.iter().any(|p| p.kind.is_cut_pass());
                        if (!component.touches_clear || !level_has_cut)
                            && !tried_thin_floor
                            && self.reused_entry_chords > 0
                            && component.points.iter().all(|&p| self.field.enclosed_at(p))
                        {
                            tried_thin_floor = true;
                            let first = self.path.len().saturating_sub(1);
                            closed_entry::recover_thin_floor(self);
                            let after = self.material.residue_cells().count();
                            if after < remaining {
                                let sweep: Vec<_> =
                                    self.path[first..].iter().map(|p| p.xy()).collect();
                                remaining = after;
                                grid.update(self, &sweep);
                                finishing_tips = false;
                                continue;
                            }
                        }
                        stats.field_retirements.push(FieldRetirement {
                            reason: refusal.description(),
                            stage,
                            visits,
                            seed: component.seed,
                            active_sites: component.points.len(),
                            tracker_refusal,
                            sites: if trace_geometry {
                                component.points.clone()
                            } else {
                                Vec::new()
                            },
                        });
                        bite_counts.retire(refusal);
                        if let Some(scope) = &mut coverage
                            && scope.below_floor(
                                &mut grid,
                                &component,
                                &self.material,
                                level_has_cut,
                            )
                        {
                            self.fallbacks.push(Notice {
                                kind: "tracker_region_fallback",
                                location: component.seed,
                                reason: if stage == "bite handoff" {
                                    tracker_refusal.unwrap_or(refusal).description()
                                } else {
                                    stage
                                },
                            });
                            wall_refused_at = None;
                            finishing_tips = false;
                            continue;
                        }
                        grid.retire(&component);
                        self.stops.extend(component.points.iter().map(|&at| Block {
                            at,
                            reason: refusal.description(),
                        }));
                    }
                }
                continue;
            }
            let closed = (visits <= COMPONENT_ITERATION_LIMIT)
                .then(|| closed::next(self, &component, grid.frame, remaining, &mut stats))
                .flatten();
            let result = if visits > COMPONENT_ITERATION_LIMIT {
                Err(Block {
                    at: component.seed,
                    reason: "wavefront component reached its iteration limit",
                })
            } else if let Some(next) = closed {
                match next {
                    Ok(closed::Next::Runs(sweeps)) => {
                        remaining = self.material.residue_cells().count();
                        for sweep in sweeps {
                            grid.update(self, &sweep);
                        }
                        finishing_tips = false;
                        continue;
                    }
                    Ok(closed::Next::Candidate(candidate, family)) => Ok((candidate, family)),
                    Err(block) => Err(block),
                }
            } else if !component.touches_clear {
                Err(Block {
                    at: component.seed,
                    reason: "active component has no cleared centre at its boundary",
                })
            } else {
                let time = Instant::now();
                let solved = grid.solve(&component);
                stats.solves += 1;
                stats.solve_ms += time.elapsed().as_secs_f64() * 1000.0;
                if solved {
                    let proposal = if variable {
                        variable_front::next(self, &grid, &component, remaining)
                    } else {
                        None
                    };
                    proposal
                        .unwrap_or_else(|| {
                            let stock = grid.reachable_stock_cells(&component, &self.material);
                            let mut levels = attempted.remove(&(key, stock)).unwrap_or_default();
                            let result = self.next_wavefront(
                                &grid,
                                &component,
                                &interior,
                                &mut levels,
                                &mut stats,
                                remaining,
                            );
                            scalar_trial = Some((stock, levels));
                            result
                        })
                        .and_then(|(candidate, family)| {
                            if candidate.trial.length >= SHORT_FRONT_DIAMETERS * 2.0 * self.radius {
                                return Ok((candidate, family));
                            }
                            // The closed-front certificate already joined this lap
                            // tangentially to the preceding cut.
                            if candidate.trial.spiral {
                                return Ok((candidate, family));
                            }
                            if !candidate.endings.is_some_and(passes::has_wall_lead)
                                && let Some(tip) = passes::merge_tip(self, &candidate)
                                && remaining_after_pass(remaining, &tip.trial.material).is_some()
                                && tip
                                    .trial
                                    .chain
                                    .windows(2)
                                    .all(|chord| wall::field_clear(self, chord[0], chord[1]))
                            {
                                return Ok((tip, family));
                            }
                            Ok((candidate, family))
                        })
                } else {
                    Err(Block {
                        at: component.seed,
                        reason: "wavefront Poisson CG did not converge",
                    })
                }
            };
            let result = result.and_then(|(mut candidate, family)| {
                let enclosed = closed::owns(self, &component);
                retessellate::front(
                    self,
                    &mut retessellation_stock,
                    &mut candidate.trial,
                    family,
                    enclosed,
                    candidate.endings.is_some_and(passes::has_wall_lead),
                )?;
                let Some(after) = remaining_after_pass(remaining, &candidate.trial.material) else {
                    return Err(Block {
                        at: component.seed,
                        reason: "wavefront removes less than the minimum live stock area",
                    });
                };
                Ok((candidate, family, after))
            });
            match result {
                Ok((Candidate { trial, endings }, family, after)) => {
                    let sweep = trial.chain.clone();
                    if !trial.spiral
                        && !closed::owns(self, &component)
                        && !matches!(trial.join, super::Join::Continue)
                        && trial.length < SHORT_FRONT_DIAMETERS * 2.0 * self.radius
                    {
                        if !finishing_tips {
                            // Another component can still reduce the load on
                            // the same wall contour. Revisit on live stock.
                            deferred_tips.insert(key);
                            continue;
                        }
                        self.fallbacks.push(Notice {
                            kind: "wavefront_short_pass",
                            location: sweep[0],
                            reason: "live short front could neither join the prior cut nor finish within the exact wall allowance",
                        });
                    }
                    if let Some([start, end]) = endings {
                        stats.open_starts.record(start);
                        stats.open_ends.record(end);
                    }
                    let lifted_end = endings.is_some_and(|[_, end]| end == Ending::Lift);
                    if lifted_end {
                        self.fallbacks.push(Notice {
                            kind: "wavefront_wall_lift",
                            location: sweep.last().copied().unwrap_or(component.seed),
                            reason: "neither a certified tangent run-out nor a roll-off reached cleared space",
                        });
                    }
                    if let Some((stock, levels)) = scalar_trial {
                        attempted.insert((key, stock), levels);
                    }
                    let first = self.path.len();
                    let inline_before = self.inline_transfers.len();
                    self.commit_as(trial, family);
                    if let Some(endings) = endings.filter(|&ends| passes::has_wall_lead(ends)) {
                        let first = self
                            .inline_transfers
                            .get(inline_before)
                            .map_or(first, |inline| inline.landing_chord + 1);
                        passes::tag_wall_leads(self, &sweep, first, endings);
                    }
                    remaining = after;
                    if lifted_end && let Some(end) = self.current() {
                        self.emit(end, self.safe_z, crate::section::MoveKind::Retract);
                    }
                    grid.update(self, &sweep);
                    finishing_tips = false;
                }
                Err(block) => {
                    if let Some(sweep) = region_entries.recover(self, &component, &grid) {
                        remaining = self.material.residue_cells().count();
                        grid.update(self, &sweep);
                        finishing_tips = false;
                        continue;
                    }
                    if std::env::var_os("S5_TRACE_SOLVED_FIELD").is_some() {
                        eprintln!("wavefront gap at {:?}: {}", block.at, block.reason);
                    }
                    grid.retire(&component);
                    self.stops.extend(component.points.iter().map(|&at| Block {
                        at,
                        reason: block.reason,
                    }));
                }
            }
        }
        if !tracking {
            stats.exterior_rim = closed::finish_walls(self, grid.frame);
            closed_entry::recover_thin_floor(self);
        } else {
            if coverage
                .as_ref()
                .is_some_and(|scope| scope.wall_scope_below_floor(self))
            {
                let block = tracker_wall_refusal.unwrap_or(Block {
                    at: self.field.origin,
                    reason: "reachable wall stock remained after the tracker exhausted its offers",
                });
                self.fallbacks.push(Notice {
                    kind: "tracker_wall_fallback",
                    location: block.at,
                    reason: block.reason,
                });
                stats.exterior_rim = closed::finish_walls(self, grid.frame);
            }
            if !tried_thin_floor && !self.path.iter().any(|p| p.kind.is_cut_pass()) {
                closed_entry::recover_thin_floor(self);
            }
        }
        if trace_geometry {
            stats.residue_sites = grid.residue_sites(&self.material);
            stats.trace_walls = self.level.section.wall_offset_polylines.clone();
            stats.trace_pitch_r = Some(grid.pitch() / self.radius);
        }
        self.drop_terminal_wall_travel();
        stats
    }

    fn drop_terminal_wall_travel(&mut self) {
        let retract = self
            .path
            .last()
            .copied()
            .filter(|point| point.kind == MoveKind::Retract);
        let end = self.path.len() - usize::from(retract.is_some());
        let Some(last) = self.path[..end].iter().rposition(|point| {
            !matches!(point.kind, MoveKind::Link | MoveKind::Rapid)
                || (point.z_chart_depth - self.level.depth).abs() > super::EPS
        }) else {
            return;
        };
        let point = self.path[last];
        if last + 1 == end || point.kind != MoveKind::WallContour {
            return;
        }
        self.path.truncate(last + 1);
        self.lead_tags.retain(|tag| tag.last_chord <= last);
        self.fallbacks
            .retain(|notice| notice.kind != "contour_air_link" || notice.location != point.xy());
        if let Some(retract) = retract {
            self.emit(point.xy(), retract.z_chart_depth, MoveKind::Retract);
        }
    }

    fn replay_wavefront_entries(&mut self) {
        let source = &self.level.before_path;
        let mut entries = Vec::new();
        let mut first = None;
        for (index, chord) in source.windows(2).enumerate() {
            if matches!(chord[1].kind, MoveKind::Ramp | MoveKind::Plunge) {
                first.get_or_insert(index);
            } else if let Some(start) = first.take() {
                entries.push(&source[start..=index]);
            }
        }
        if let Some(start) = first {
            entries.push(&source[start..]);
        }
        let poses: Vec<_> = entries
            .iter()
            .map(|entry| RegionPose {
                entry: entry[0],
                exit: entry[entry.len() - 1].xy(),
            })
            .collect();
        for index in self.region_order(&poses) {
            let entry = entries[index];
            let reused = self.reused_entry_chords;
            self.replay_entry_only(entry);
            if self.reused_entry_chords > reused {
                arrival::record_entry(self, self.path.len() - (entry.len() - 1));
                entry_seed::grow(self, entry);
            }
        }
    }

    fn next_wavefront(
        &mut self,
        grid: &poisson::Grid,
        component: &poisson::Component,
        interior: &crate::section::Polylines,
        levels: &mut TrialLevels,
        stats: &mut Stats,
        remaining: usize,
    ) -> Result<(Candidate, PassFamily), Block> {
        let (mut level, peak) = grid.levels(component, self.step);
        let minimum = level * 0.125;
        let mut lower = 0.0;
        let mut upper = peak * 0.98;
        let mut best = None;
        let mut failure = Block {
            at: component.seed,
            reason: "no certified live level-set pass",
        };
        for attempt in 0..=2 {
            if attempt == 2 && best.is_none() {
                level = minimum;
            }
            let front = if levels.insert(level, false) {
                self.wavefront_at(grid, component, interior, level, false, remaining)
            } else {
                stats.repeated_levels += 1;
                Err(Block {
                    at: component.seed,
                    reason: "repeated wavefront trial level on the same active component",
                })
            };
            if std::env::var_os("S5_TRACE_SOLVED_FIELD").is_some() {
                match &front {
                    Ok((candidate, family)) => eprintln!(
                        "wavefront trial {:?} level={level:.8} peak={:.3} length={:.3}",
                        family, candidate.trial.peak, candidate.trial.length
                    ),
                    Err(block) => eprintln!(
                        "wavefront trial level={level:.8} at {:?}: {}",
                        block.at, block.reason
                    ),
                }
            }
            match front {
                Ok((candidate, family)) => {
                    let measured = candidate.trial.peak;
                    let error = (measured - self.aim).abs();
                    if best.as_ref().is_none_or(|(prior, _, _)| error < *prior) {
                        best = Some((error, candidate, family));
                    }
                    if error <= self.aim * 0.04 {
                        break;
                    }
                    let radial = |engagement: f64| 1.0 - engagement.to_radians().cos();
                    let ratio = radial(self.aim) / radial(measured);
                    let prediction = level * ratio;
                    if measured < self.aim {
                        lower = level;
                        level = if prediction < upper {
                            prediction
                        } else {
                            (lower + upper) * 0.5
                        };
                    } else {
                        upper = level;
                        level = prediction.max((lower + upper) * 0.5);
                    }
                }
                Err(block) => {
                    failure = block;
                    upper = level;
                    level = (lower + upper) * 0.5;
                }
            }
        }
        if let Some((_, candidate, family)) = best {
            return Ok((candidate, family));
        }
        if failure.reason == "engagement above normal ceiling"
            && levels.insert(minimum, true)
            && let Ok((candidate, family)) =
                self.wavefront_at(grid, component, interior, minimum, true, remaining)
        {
            return Ok((candidate, family));
        }
        Err(failure)
    }

    fn wavefront_at(
        &mut self,
        grid: &poisson::Grid,
        component: &poisson::Component,
        interior: &crate::section::Polylines,
        level: f64,
        finishing: bool,
        remaining: usize,
    ) -> Result<(passes::Candidate, PassFamily), Block> {
        let mut failure = Block {
            at: component.seed,
            reason: "Poisson level had no legal contour",
        };
        let current = self.wavefront_pose();
        let inside = Polygon::new(interior);
        let mut contours: Vec<_> = grid
            .trace(component, level)
            .iter()
            .flat_map(|contour| {
                passes::clip(self, contour, interior, 0.0, |a, b| {
                    inside.contains_chord(a, b)
                })
            })
            .collect();
        if grid.enclosed {
            contours.retain(|contour| contour.closed);
        }
        if std::env::var_os("S5_TRACE_SOLVED_FIELD").is_some() {
            for contour in &contours {
                eprintln!(
                    "wavefront contour level={level:.8} closed={} points={:?}",
                    contour.closed, contour.points
                );
            }
        }
        contours.sort_by(|a, b| compare_contours(a, b, current, self.radius, grid.frame));
        for mut contour in contours {
            // Marching squares puts low values on the right. Cut with the
            // high-value (stock) side on the right instead.
            contour.points.reverse();
            match passes::prepare(self, &contour, finishing, false, grid.frame) {
                Ok(candidate)
                    if remaining_after_pass(remaining, &candidate.trial.material).is_some()
                        && candidate
                            .trial
                            .chain
                            .windows(2)
                            .all(|chord| wall::field_clear(self, chord[0], chord[1])) =>
                {
                    let family = if contour.closed
                        && !candidate.endings.is_some_and(passes::has_wall_lead)
                    {
                        PassFamily::OffsetRing
                    } else {
                        PassFamily::OneWayOffset
                    };
                    return Ok((candidate, family));
                }
                Ok(_) => {
                    failure = Block {
                        at: component.seed,
                        reason: "interior front lacks wall clearance or minimum live stock removal",
                    }
                }
                Err(block) => failure = block,
            }
        }
        Err(failure)
    }

    fn wavefront_wall(
        &mut self,
        walls: &[Contour],
        frame: frame::Frame,
        remaining: usize,
        minimum_wall_body: f64,
        exact_skin: bool,
    ) -> Result<(wall::Run, usize), Block> {
        let current = self.wavefront_pose();
        let mut runs: Vec<_> = walls
            .iter()
            .flat_map(|wall| {
                wall::loaded_spans(self, wall)
                    .into_iter()
                    .map(|run| (run, wall.closed))
            })
            .collect();
        runs.sort_by(|(a, _), (b, _)| compare_contours(a, b, current, self.radius, frame));
        let mut failure = Block {
            at: self.field.origin,
            reason: "no loaded wall run with certified climb and engagement",
        };
        let mut split = Vec::new();
        let advances = |material: &Material| {
            let after = material.residue_cells().count();
            let minimum = if exact_skin { 1 } else { MIN_REMOVED_CELLS };
            (remaining.saturating_sub(after) >= minimum).then_some(after)
        };
        for (run, from_lap) in runs {
            // The live chord replay measures the strip's engagement. A run
            // that exceeds the allowance yields to another interior front.
            let mut result = if run.closed {
                passes::prepare(self, &run, true, true, frame).map(|cut| wall::Run {
                    cut,
                    exit: Vec::new(),
                    scheduled: false,
                })
            } else {
                wall::from_cleared_wall(self, &run, true)
            };
            if let Ok(candidate) = &mut result {
                let trial = &mut candidate.cut.trial;
                trial.wall_contour_start.get_or_insert(0);
                wall::record_finishing_runs(trial, self.spacing);
                if !self.finish_budget(trial) {
                    if run.closed {
                        split.push(wall::open_lap(
                            &run,
                            wall::finishing_block(trial, self.field.origin),
                            frame,
                        ));
                    }
                    continue;
                }
                // A dead-end retrace is certified against the outgoing
                // sweep, including its exact chords and vertices.
                if candidate.exit.is_empty() {
                    wall::coalesce_trial(self, trial, true, frame);
                }
                passes::certify_travel(self, trial);
                arrival::certify_wall_travel(self, trial);
            }
            if let Ok(candidate) = &result
                && let Err(block) = arrival::check_continuous_trial(self, &candidate.cut.trial)
            {
                result = Err(block);
            }
            match result {
                Ok(candidate) => {
                    if let Some(after) = advances(&candidate.cut.trial.material) {
                        return Ok((candidate, after));
                    }
                }
                Err(block) => {
                    if std::env::var_os("S5_TRACE_SOLVED_FIELD").is_some() {
                        eprintln!("wavefront wall at {:?}: {}", block.at, block.reason);
                    }
                    if from_lap {
                        if run.closed {
                            split.extend(wall::loaded_spans(
                                self,
                                &wall::open_lap(&run, block, frame),
                            ));
                        } else {
                            split.push(run);
                        }
                    }
                    failure = block;
                }
            }
        }
        // Only a long, narrow split run can precede the interior front.
        // Once the field has no active sites, allow short wall finishes too.
        split.sort_by(|a, b| compare_contours(a, b, current, self.radius, frame));
        for span in split {
            match wedge::recover_wall(self, &span, remaining, minimum_wall_body) {
                Ok(candidate) => {
                    if let Some(after) = advances(&candidate.cut.trial.material) {
                        return Ok((candidate, after));
                    }
                }
                Err(block) => {
                    if std::env::var_os("S5_TRACE_SOLVED_FIELD").is_some() {
                        eprintln!("wavefront wall span at {:?}: {}", block.at, block.reason);
                    }
                    failure = block;
                }
            }
        }
        Err(failure)
    }

    #[allow(clippy::too_many_arguments)]
    fn scheduled_wavefront_wall(
        &mut self,
        walls: &[Contour],
        frame: frame::Frame,
        remaining: usize,
        minimum_wall_body: f64,
        retessellation_stock: &mut retessellate::Stock,
        search: Option<&mut stepper::Search>,
        counts: &mut stepper::BridgeCounts,
    ) -> Result<ScheduledWall, Block> {
        let exact_skin = search.is_some() && minimum_wall_body == 0.0;
        let (mut run, _) =
            self.wavefront_wall(walls, frame, remaining, minimum_wall_body, exact_skin)?;
        let mut bridges = None;
        if arrival::wall_retry(self) && !run.scheduled {
            if let Some(search) = search.filter(|_| level_track::bridges_enabled())
                && !self.contour_air(&run.cut.trial).is_empty()
            {
                match arrival::check_wall(self, &mut run.cut.trial) {
                    Ok(()) => run.scheduled = true,
                    Err(block) if block.reason == wall::AIR_TRANSFER_REFUSAL => {
                        // check_wall certified the original approach before
                        // reporting this failure inside the contour.
                        match wall::air_bridges(self, search, &run) {
                            Ok(proof) => {
                                bridges = Some(proof);
                                run.scheduled = true;
                            }
                            Err(reason) => counts.refuse(reason),
                        }
                    }
                    Err(_) => {}
                }
            }
            run = wedge::scheduled_wall(self, run, remaining, minimum_wall_body)?;
        }
        retessellate::wall(self, retessellation_stock, &mut run, minimum_wall_body);
        let after = run.cut.trial.material.residue_cells().count();
        if after >= remaining {
            return Err(Block {
                at: self.field.origin,
                reason: "certified wall run removes no replayed stock",
            });
        }
        Ok(ScheduledWall {
            run,
            remaining: after,
            bridges,
        })
    }

    fn commit_wall(&mut self, scheduled: ScheduledWall, stats: &mut Stats) {
        let ScheduledWall { run, bridges, .. } = scheduled;
        let Candidate { trial, endings } = run.cut;
        if let Some([start, end]) = endings {
            stats.open_starts.record(start);
            stats.open_ends.record(end);
        }
        if let Some(bridges) = &bridges {
            for bridge in bridges {
                stats.exact_wall_bridges.take(bridge.receipt);
            }
        }
        self.commit_with_air(trial, PassFamily::WallOffset, bridges);
        if let Some(at) = self.current() {
            let record = match endings {
                Some([_, Ending::Retrace]) => Some((
                    "wavefront_wall_retrace",
                    "wall run dead end returns through its own swept capsule",
                )),
                Some([_, Ending::RollOff]) => Some((
                    "wavefront_wall_roll_off",
                    "wall run dead end rolls off into its cleared swath",
                )),
                Some([_, Ending::Lift]) => Some((
                    "wavefront_wall_lift",
                    "neither a certified tangent run-out nor a roll-off reached cleared space",
                )),
                _ => None,
            };
            if let Some((kind, reason)) = record {
                self.fallbacks.push(Notice {
                    kind,
                    location: at,
                    reason,
                });
            }
            if endings.is_some_and(|[_, end]| end == Ending::Lift) {
                self.emit(at, self.safe_z, MoveKind::Retract);
            }
        }
        for point in run.exit {
            self.emit(point, self.level.depth, MoveKind::Link);
        }
    }
}

pub(super) use arrival::PlanarTransfer;

fn contour_edges(contour: &Contour) -> impl Iterator<Item = (Point, Point)> + Clone + '_ {
    let points = contour.points.iter().copied();
    let edges = contour
        .points
        .len()
        .saturating_sub(usize::from(!contour.closed));
    points.clone().zip(points.cycle().skip(1)).take(edges)
}

fn compare_contours(
    a: &Contour,
    b: &Contour,
    current: Option<Point>,
    radius: f64,
    frame: frame::Frame,
) -> std::cmp::Ordering {
    let score = |c: &Contour| {
        let edges = contour_edges(c);
        let length: f64 = edges.clone().map(|(a, b)| distance(a, b) / radius).sum();
        let travel = current.map_or(0.0, |p| {
            edges
                .map(|(a, b)| segment_distance(p, a, b) / radius)
                .fold(f64::INFINITY, f64::min)
        });
        (travel, -length)
    };
    compare_score(score(a), score(b))
        .then_with(|| frame.point_key(&a.points).cmp(&frame.point_key(&b.points)))
}

fn compare_score(a: (f64, f64), b: (f64, f64)) -> std::cmp::Ordering {
    let quantize = |value: f64| (value / 1e-8).round();
    quantize(a.0)
        .total_cmp(&quantize(b.0))
        .then_with(|| quantize(a.1).total_cmp(&quantize(b.1)))
}
