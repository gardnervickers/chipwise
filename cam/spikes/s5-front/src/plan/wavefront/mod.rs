//! One live-stock front at a time. The Poisson solve is a guide;
//! the existing cutter certificate decides which motion can be committed.

pub(super) mod arrival;
mod chart;
mod closed;
mod closed_corner;
mod closed_entry;
mod entry_seed;
mod frame;
mod passes;
mod poisson;
#[cfg(test)]
mod tests;
mod wall;
pub(super) mod wedge;

use std::{
    collections::{HashMap, HashSet},
    time::Instant,
};

use serde::Serialize;

use crate::section::{MoveKind, PassFamily, Point, segments};

use passes::{Candidate, Ending};

use super::{
    Block, Notice, Planner,
    contour::Contour,
    geometry::{add, distance, left, lerp, scale, segment_distance, sub, unit},
    material::Material,
    order::RegionPose,
};

pub(super) use chart::plan_in_chart;

#[derive(Default, Serialize)]
pub(super) struct Stats {
    #[serde(skip)]
    pub(super) closed_regions: bool,
    solves: usize,
    solve_ms: f64,
    iterations: usize,
    max_component_iterations: usize,
    repeated_levels: usize,
    open_starts: EndingCounts,
    open_ends: EndingCounts,
}

#[derive(Default, Serialize)]
struct EndingCounts {
    cleared: usize,
    tangent: usize,
    roll_off: usize,
    lift: usize,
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
        }
    }
}

impl Planner<'_> {
    fn wavefront_pose(&self) -> Option<Point> {
        self.current()
            .or_else(|| self.level.before_path.first().map(|pose| pose.xy()))
    }

    pub(super) fn clear_wavefront(&mut self) -> Stats {
        let mut stats = Stats::default();
        self.replay_wavefront_entries();
        let Some(mut grid) = poisson::Grid::new(self) else {
            self.stops.push(Block {
                at: self.field.origin,
                reason: "no resolved intrinsic wavefront lattice for the legal domain",
            });
            return stats;
        };
        let mut attempted = HashMap::<_, TrialLevels>::new();
        let mut deferred_tips = HashSet::new();
        let mut region_entries = closed_entry::Search::default();
        let mut finishing_tips = false;
        let mut remaining = self.material.residue_cells().count();
        loop {
            let mut components = grid.components();
            if components.is_empty() {
                break;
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
            let key = component.membership();
            stats.closed_regions |= closed::owns(self, &component);
                match region_entries.activate(self, &component, grid.frame) {
                    Ok(Some(sweep)) => {
                        remaining = self.material.residue_cells().count();
                        grid.update(self, &sweep);
                        finishing_tips = false;
                        continue;
                    }
                    Ok(None) => {}
                    Err(block) => self.stops.push(block),
                }
            let visits = grid.visit(&component);
            stats.iterations += 1;
            stats.max_component_iterations = stats.max_component_iterations.max(visits);
            let mut levels = attempted.remove(&key).unwrap_or_default();
            if std::env::var_os("S5_TRACE_SOLVED_FIELD").is_some() {
                eprintln!(
                    "wavefront component at {:?}: {} cells, iteration {visits}",
                    component.seed,
                    component.points.len()
                );
            }
            let result = if visits > COMPONENT_ITERATION_LIMIT {
                Err(Block {
                    at: component.seed,
                    reason: "wavefront component reached its iteration limit",
                })
            } else if !component.touches_clear {
                closed::next(self, &component, grid.frame, remaining).unwrap_or(Err(Block {
                    at: component.seed,
                    reason: "active component has no cleared centre at its boundary",
                }))
            } else if let Some(Ok(wall)) = self.wavefront_wall(&component, &grid, false, remaining)
            {
                Ok((wall, PassFamily::WallOffset))
            } else if let Some(next) = closed::next(self, &component, grid.frame, remaining) {
                next
            } else {
                let time = Instant::now();
                let solved = grid.solve(&component);
                stats.solves += 1;
                stats.solve_ms += time.elapsed().as_secs_f64() * 1000.0;
                if solved {
                    self.next_wavefront(&grid, &component, &mut levels, &mut stats, remaining)
                        .and_then(|(candidate, family)| {
                            if candidate.trial.length >= SHORT_FRONT_DIAMETERS * 2.0 * self.radius {
                                return Ok((candidate, family));
                            }
                            // The closed-front certificate already joined this lap
                            // tangentially to the preceding cut.
                            if candidate.trial.spiral {
                                return Ok((candidate, family));
                            }
                            if let Some(tip) = passes::merge_tip(self, &candidate)
                                && remaining_after_pass(remaining, &tip.trial.material).is_some()
                            {
                                return Ok((tip, family));
                            }
                            if let Some(Ok(wall)) =
                                self.wavefront_wall(&component, &grid, true, remaining)
                            {
                                return Ok((wall, PassFamily::WallOffset));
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
                closed::certify_travel(self, &mut candidate.trial, closed::owns(self, &component));
                if closed::owns(self, &component) {
                    arrival::check(self, &candidate.trial)?;
                }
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
                    if family != PassFamily::WallOffset
                        && !trial.spiral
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
                    self.commit_as(trial, family);
                    remaining = after;
                    attempted.insert(key, levels);
                    if lifted_end && let Some(end) = self.current() {
                        self.emit(end, self.safe_z, crate::section::MoveKind::Retract);
                    }
                    grid.update(self, &sweep);
                    finishing_tips = false;
                }
                Err(block) => {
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
        closed::finish_walls(self, grid.frame);
        stats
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
                self.wavefront_at(grid, component, level, false, remaining)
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
                self.wavefront_at(grid, component, minimum, true, remaining)
        {
            return Ok((candidate, family));
        }
        Err(failure)
    }

    fn wavefront_at(
        &mut self,
        grid: &poisson::Grid,
        component: &poisson::Component,
        level: f64,
        finishing: bool,
        remaining: usize,
    ) -> Result<(passes::Candidate, PassFamily), Block> {
        let mut failure = Block {
            at: component.seed,
            reason: "Poisson level had no legal contour",
        };
        let current = self.wavefront_pose();
        let mut contours: Vec<_> = grid
            .trace(component, level)
            .iter()
            .flat_map(|contour| passes::clip(self, contour))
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
            let family = if contour.closed {
                PassFamily::OffsetRing
            } else {
                PassFamily::OneWayOffset
            };
            match passes::prepare(self, &contour, finishing, false, grid.frame) {
                Ok(candidate)
                    if remaining_after_pass(remaining, &candidate.trial.material).is_some() =>
                {
                    return Ok((candidate, family));
                }
                Ok(_) => {
                    failure = Block {
                        at: component.seed,
                        reason: "wavefront removes less than the minimum live stock area",
                    }
                }
                Err(block) => failure = block,
            }
        }
        Err(failure)
    }

    fn wavefront_wall(
        &mut self,
        component: &poisson::Component,
        grid: &poisson::Grid,
        finishing_tip: bool,
        remaining: usize,
    ) -> Option<Result<Candidate, Block>> {
        let section = &self.level.section;
        let walls = &section.wall_offset_polylines;
        let mut candidates = self.exact_wall_spans();
        let adjacent = self.step + self.radius * FIELD_PITCH_RADIUS;
        let supported = |a, b| {
            component
                .points
                .iter()
                .any(|&p| segment_distance(p, a, b) <= adjacent)
        };
        let nearby = |contour: &Contour| contour_edges(contour).any(|(a, b)| supported(a, b));
        candidates.retain(nearby);
        let current = self.wavefront_pose();
        candidates.sort_by(|a, b| compare_contours(a, b, current, self.radius, grid.frame));
        // The active bank is sampled on the field lattice. Allow half a
        // stencil interval when screening for a final wall strip. The exact
        // chord replay still enforces the engagement ceiling.
        let strip_width = self.step + 0.5 * grid.pitch();
        let reaches_past_wall = |planner: &Planner<'_>, at, normal, width| {
            [1.0, -1.0].into_iter().any(|side| {
                let p = add(at, scale(normal, side * width));
                planner.field.legal(at, p) && !planner.material.clear_capsule(p, p, planner.radius)
            })
        };
        let full_strip =
            finishing_tip
                || (component.points.iter().all(|&p| {
                    segments(walls).any(|(a, b)| segment_distance(p, a, b) <= strip_width)
                }) && !candidates.iter().any(|contour| {
                    contour.points.windows(2).any(|w| {
                        let normal = left(unit(sub(w[1], w[0])));
                        let count = (distance(w[0], w[1]) / self.spacing).ceil().max(1.0) as usize;
                        (0..=count).any(|i| {
                            let at = lerp(w[0], w[1], i as f64 / count as f64);
                            component
                                .points
                                .iter()
                                .any(|&p| distance(p, at) <= adjacent)
                                && reaches_past_wall(self, at, normal, strip_width)
                        })
                    })
                }));
        if !full_strip && grid.enclosed {
            return None;
        }
        let mut failure = Block {
            at: component.seed,
            reason: "thin wall strip had no certified exact offset pass",
        };
        for mut contour in candidates {
            // Classify the side of remaining stock without depending on input
            // ring winding. The exact replay still checks every cut chord.
            let support = |c: &Contour| {
                c.points
                    .windows(2)
                    .map(|w| {
                        let p = lerp(w[0], w[1], 0.5);
                        let right = super::contour::right_normal(w[0], w[1]);
                        let [r, l] = [1.0, -1.0].map(|sign| {
                            let target = super::geometry::add(
                                p,
                                super::geometry::scale(
                                    right,
                                    sign * (self.radius - self.material.pitch),
                                ),
                            );
                            usize::from(self.material.occupied(target))
                        });
                        (r as f64 - l as f64) * distance(w[0], w[1])
                    })
                    .sum::<f64>()
            };
            if support(&contour) < 0.0 {
                contour.points.reverse();
            }
            wall::subdivide(&mut contour, self.spacing);
            let finishing = finishing_tip || grid.enclosed;
            let local_thin = |a, b| {
                let normal = left(unit(sub(b, a)));
                supported(a, b)
                    && [a, lerp(a, b, 0.5), b]
                        .into_iter()
                        .all(|at| !reaches_past_wall(self, at, normal, self.step))
            };
            let mut spans = if full_strip {
                vec![contour.clone()]
            } else {
                let mut strips = wall::loaded_spans(self, contour.clone(), local_thin);
                strips.retain(|strip| {
                    contour_edges(strip)
                        .map(|(a, b)| distance(a, b))
                        .sum::<f64>()
                        >= SHORT_FRONT_DIAMETERS * 2.0 * self.radius
                });
                strips.sort_by(|a, b| compare_contours(b, a, current, self.radius, grid.frame));
                strips
            };
            let mut tried_whole = false;
            while let Some(span) = spans.pop() {
                let closed = span.closed;
                let Some(span) = wall::certified_offset(self, span) else {
                    failure.reason = "dump wall offset exceeds the protected-stock chord limit";
                    if full_strip && closed {
                        spans = wall::loaded_spans(self, contour.clone(), supported);
                        spans.retain(|part| !part.closed);
                        spans.sort_by(|a, b| {
                            compare_contours(b, a, current, self.radius, grid.frame)
                        });
                        tried_whole = true;
                    }
                    continue;
                };
                if tried_whole && finishing_tip && !wall::covers(self, &span, &component.points) {
                    failure.reason = "loaded wall span does not cover the active tip";
                    continue;
                }
                tried_whole = true;
                match passes::prepare(self, &span, finishing, true, grid.frame) {
                    Ok(mut candidate)
                        if !candidate
                            .endings
                            .is_some_and(|[_, end]| end == Ending::Lift)
                            && remaining_after_pass(remaining, &candidate.trial.material)
                                .is_some()
                            && (!finishing_tip
                                || component.points.iter().all(|&p| {
                                    candidate.trial.material.clear_capsule(p, p, self.radius)
                                })) =>
                    {
                        candidate.trial.wall_contour_start.get_or_insert(0);
                        wall::record_finishing_runs(&mut candidate.trial, self.spacing);
                        if self.finish_budget(&candidate.trial) {
                            wall::coalesce_trial(self, &mut candidate.trial, finishing, grid.frame);
                            if std::env::var_os("S5_TRACE_SOLVED_FIELD").is_some() {
                                eprintln!(
                                    "wavefront wall accepted: strip={} length={:.3}",
                                    !full_strip, candidate.trial.length
                                );
                            }
                            return Some(Ok(candidate));
                        }
                        failure.reason = "exact wall finishing run exceeds the length allowance";
                    }
                    Ok(_) => {}
                    Err(block) => {
                        if std::env::var_os("S5_TRACE_SOLVED_FIELD").is_some() {
                            eprintln!("wavefront wall at {:?}: {}", block.at, block.reason);
                        }
                        if full_strip
                            && span.closed
                            && block.reason == "minimum three-point cutting radius"
                        {
                            // A rejected corner can separate otherwise
                            // finishable wall stretches. Keep the full lap
                            // when it certifies and consider local runs when
                            // the continuous geometry cannot be cut.
                            spans = wall::loaded_spans(self, contour.clone(), supported);
                            spans.retain(|part| !part.closed);
                            spans.sort_by(|a, b| {
                                compare_contours(b, a, current, self.radius, grid.frame)
                            });
                        }
                        failure = block;
                    }
                }
            }
        }
        Some(Err(failure))
    }
    fn exact_wall_spans(&self) -> Vec<Contour> {
        let section = &self.level.section;
        let walls = &section.wall_offset_polylines;
        let precision = 2.0 * wall::dump_tolerance(self.radius);
        section
            .centre_domain_polylines
            .iter()
            .flat_map(|ring| {
                let mut spans = Vec::new();
                let mut chain = Vec::new();
                let mut broken = false;
                for (&a, &b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
                    let mid = lerp(a, b, 0.5);
                    let on_wall = [a, mid, b].into_iter().all(|p| {
                        segments(walls).any(|(c, d)| segment_distance(p, c, d) <= precision)
                    });
                    if on_wall {
                        if chain.is_empty() {
                            chain.push(a);
                        }
                        chain.push(b);
                    } else {
                        broken = true;
                        if chain.len() > 1 {
                            spans.push(Contour {
                                points: std::mem::take(&mut chain),
                                closed: false,
                            });
                        }
                    }
                }
                if chain.len() > 1 {
                    if !broken {
                        chain.pop();
                    } else if spans.first().and_then(|span| span.points.first()) == chain.last() {
                        chain.extend(spans.remove(0).points.into_iter().skip(1));
                    }
                    spans.push(Contour {
                        points: chain,
                        closed: !broken,
                    });
                }
                spans
            })
            .collect()
    }
}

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
