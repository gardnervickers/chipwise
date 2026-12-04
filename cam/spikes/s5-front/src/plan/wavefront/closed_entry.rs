//! Access for enclosed regions separated by a legal wall or a narrow neck.

use super::inventory::mark;
use std::collections::HashMap;

use crate::section::{MoveKind, PassFamily, PathPoint, Point, Polylines, segments};

use super::super::{
    Block, EPS, Join, Notice, Planner, Trial,
    field::Polygon,
    geometry::{add, distance, left, lerp, scale, segment_distance, sub, unit},
};
use super::{
    arrival, closed, entry_seed, passes,
    poisson::{Component, Grid},
    remaining_after_pass,
};

#[derive(Default)]
pub(super) struct Search {
    interior: Option<Polygon>,
    region_of: HashMap<usize, usize>,
    relocated: HashMap<usize, Point>,
}

impl Search {
    pub(super) fn activate(
        &mut self,
        planner: &mut Planner<'_>,
        component: &Component,
        grid: &Grid,
        interior: &Polylines,
    ) -> Result<Option<Vec<Point>>, Block> {
        mark("entry.activate");
        if planner.level.section.centre_domain_polylines.len() < 2
            || !closed::owns(planner, component)
        {
            return Ok(None);
        }
        let inset = self.interior.get_or_insert_with(|| Polygon::new(interior));
        let (points, neighbors) = grid.centre_graph();
        let mut failure = None;
        for &seed in component.indices() {
            if self.region_of.contains_key(&seed) {
                continue;
            }
            self.region_of.insert(seed, seed);
            if !inset.contains(points[seed]) {
                continue;
            }

            let mut region = vec![seed];
            let mut cursor = 0;
            while let Some(&i) = region.get(cursor) {
                region.extend(neighbors[i].into_iter().flatten().filter(|&j| {
                    !self.region_of.contains_key(&j)
                        && inset.contains_chord(points[i], points[j])
                        && self.region_of.insert(j, seed).is_none()
                }));
                cursor += 1;
            }
            let has_floor_access = planner.path.iter().copied().any(|p| {
                on_floor(planner, p)
                    && (p.kind.is_entry() || p.kind.is_cut_pass() || p.kind == MoveKind::Link)
                    && inset.contains(p.xy())
                    && region.iter().any(|&i| {
                        distance(p.xy(), points[i]) <= 2.0 * planner.field.pitch
                            && inset.contains_chord(p.xy(), points[i])
                    })
            });
            if has_floor_access {
                mark("entry.floor_access");
                continue;
            }
            if let Some(route) = feed_across(planner, region.iter().map(|&i| points[i])) {
                return Ok(Some(route));
            }

            let eligible = component
                .indices()
                .iter()
                .copied()
                .filter(|index| self.region_of.get(index) == Some(&seed))
                .map(|index| points[index]);
            if let Some((centre, sweep)) = place_helix(planner, eligible, component.seed, grid) {
                self.relocated.insert(seed, centre);
                return Ok(Some(sweep));
            }
            mark("entry.no_region_access");
            failure = Some(Block {
                at: points[seed],
                reason: "enclosed region has no cleared fed route or legal source helix placement",
            });
        }
        failure.map_or(Ok(None), Err)
    }

    pub(super) fn recover(
        &mut self,
        planner: &mut Planner<'_>,
        component: &Component,
        grid: &Grid,
    ) -> Option<Vec<Point>> {
        let region = component.indices().iter().find_map(|index| {
            self.region_of
                .get(index)
                .filter(|id| self.relocated.contains_key(id))
        })?;
        // Try one separated footprint if a relocated entry's bank stalls.
        let previous = *self.relocated.get(region)?;
        let (points, _) = grid.centre_graph();
        let diameter = 2.0 * planner.radius;
        let eligible = component
            .indices()
            .iter()
            .copied()
            .filter(|index| self.region_of.get(index) == Some(region))
            .map(|index| points[index])
            .filter(|&point| distance(point, previous) >= diameter);
        mark("entry.relocation_retry");
        let (_, sweep) = place_helix(planner, eligible, component.seed, grid)?;
        mark("entry.relocation_accepted");
        self.relocated.remove(region);
        Some(sweep)
    }
}

fn on_floor(planner: &Planner<'_>, p: PathPoint) -> bool {
    (p.z_chart_depth - planner.level.depth).abs() <= EPS
}

/// Recover an enclosed floor bank when the wall leaves less than one
/// stepover of legal centre room on the stock side of the entry sweep.
pub(super) fn recover_thin_floor(planner: &mut Planner<'_>) {
    mark("entry.thin_floor");
    if planner.reused_entry_chords == 0 {
        return;
    }
    let mut bank: Vec<_> = planner
        .path
        .windows(2)
        .filter(|pair| {
            pair[1].kind.is_entry()
                && pair
                    .iter()
                    .all(|&p| on_floor(planner, p) && planner.field.enclosed_at(p.xy()))
                && distance(pair[0].xy(), pair[1].xy()) > EPS
        })
        .map(|pair| [pair[0].xy(), pair[1].xy()])
        .filter(|&[a, b]| {
            let at = lerp(a, b, 0.5);
            let right = scale(left(unit(sub(b, a))), -planner.step);
            !planner.field.legal(at, add(at, right))
        })
        .collect();
    if bank.is_empty() {
        return;
    }
    mark("entry.thin_floor_bank");
    let orbit: Vec<_> = planner
        .path
        .iter()
        .rev()
        .take_while(|&&p| {
            p.kind.is_entry() && on_floor(planner, p) && planner.field.enclosed_at(p.xy())
        })
        .copied()
        .collect();
    if let Some(centre) = entry_seed::orbit_centre(&orbit, planner.material.pitch)
        && recover_floor_coil(planner, centre)
    {
        return;
    }
    let mut remaining = planner.material.residue_cells().count();
    for _ in 0..closed::START_LIMIT {
        let mut best = None;
        let prior = closed::prior_bodies(planner, PassFamily::CornerPeel);
        let stride = bank.len().div_ceil(closed::START_LIMIT).max(1);
        for &[a, b] in bank.iter().rev().step_by(stride) {
            let tangent = unit(sub(b, a));
            for offset in [0.0, 0.25, 0.5, 1.0, 2.0] {
                let shift = scale(left(tangent), -offset * planner.material.pitch);
                let end = add(b, scale(tangent, planner.radius * 0.5));
                let count = (distance(a, end) / planner.material.pitch).ceil() as usize;
                for tapered in [true, false] {
                    mark("entry.tangent_advance");
                    let chain = (0..=count)
                        .map(|i| {
                            let t = i as f64 / count as f64;
                            add(
                                lerp(a, end, t),
                                scale(shift, if tapered { t * t } else { 1.0 }),
                            )
                        })
                        .collect();
                    rank_thin_floor(planner, &prior, chain, remaining, &mut best);
                }
            }
        }
        let Some((after, trial)) = best else {
            break;
        };
        mark("entry.tangent_committed");
        planner.fallbacks.push(Notice {
            kind: "thin_floor_recovery",
            location: trial.chain[0],
            reason: "verified entry rail has less than one stepover to the legal wall on its stock side",
        });
        bank = trial
            .chain
            .windows(2)
            .map(|pair| [pair[0], pair[1]])
            .collect();
        let run = trial.chain.clone();
        planner.commit_as(trial, PassFamily::CornerPeel);
        super::wedge::withdraw(planner, &run);
        remaining = after;
    }
}

fn recover_floor_coil(planner: &mut Planner<'_>, centre: Point) -> bool {
    let edge = segments(&planner.level.section.centre_domain_polylines)
        .map(|(a, b)| segment_distance(centre, a, b))
        .fold(f64::INFINITY, f64::min);
    let mut remaining = planner.material.residue_cells().count();
    let mut committed = false;
    if planner
        .current()
        .is_none_or(|start| edge - distance(centre, start) >= planner.step)
    {
        return false;
    }
    for _ in 0..closed::START_LIMIT {
        let Some(start) = planner.current() else {
            break;
        };
        let outward = unit(sub(start, centre));
        let radius = distance(centre, start);
        let room = edge - radius;
        if room < planner.material.pitch * 0.25 || radius <= EPS {
            break;
        }
        let prior = closed::prior_bodies(planner, PassFamily::CornerPeel);
        let mut best = None;
        for scale in [1.0, 0.5, 0.25, 0.125] {
            mark("entry.coil_advance");
            let advance = scale * room.min(planner.step);
            let chain = entry_seed::coil(
                centre,
                start,
                outward,
                left(outward),
                radius,
                advance,
                planner.spacing,
            );
            rank_thin_floor(planner, &prior, chain, remaining, &mut best);
        }
        let Some((count, trial)) = best else { break };
        planner.fallbacks.push(Notice {
            kind: "thin_floor_recovery",
            location: start,
            reason: "verified entry orbit has less than one stepover of radial room to the legal wall",
        });
        planner.commit_as(trial, PassFamily::CornerPeel);
        mark("entry.coil_committed");
        remaining = count;
        committed = true;
    }
    committed
}

fn rank_thin_floor(
    planner: &mut Planner<'_>,
    prior: &super::super::geometry::CutChords,
    chain: Vec<Point>,
    remaining: usize,
    best: &mut Option<(usize, Trial)>,
) {
    mark("entry.thin_floor_trial");
    let Some(&start) = chain.first() else {
        return;
    };
    let join = if planner
        .path
        .last()
        .is_some_and(|&p| on_floor(planner, p) && Some(p.xy()) == chain.first().copied())
    {
        Join::Continue
    } else {
        if !arrival::has_schedule(planner) && !planner.pocket_link_clear(start, start) {
            return;
        }
        Join::Lift(None)
    };
    let mut trial = match passes::certify_prefix(planner, chain, false, join) {
        Ok(trial) => trial,
        Err(block) => {
            if crate::spike_flag("S5_TRACE_SOLVED_FIELD").is_some() {
                eprintln!("thin floor at {:?}: {}", block.at, block.reason);
            }
            return;
        }
    };
    let Some(after) = remaining_after_pass(remaining, &trial.material) else {
        return;
    };
    if best.as_ref().is_some_and(|(count, _)| *count <= after)
        || trial
            .chain
            .windows(2)
            .any(|pair| super::crossings::crosses_prior(planner, prior, pair))
    {
        return;
    }
    closed::certify_travel(planner, &mut trial, true);
    if arrival::check(planner, &mut trial).is_ok()
        && let Some(after) = remaining_after_pass(remaining, &trial.material)
        && best.as_ref().is_none_or(|(count, _)| after < *count)
        && arrival::planar_load(planner, &trial).is_ok()
    {
        mark("entry.thin_floor_ranked");
        *best = Some((after, trial));
    }
}

fn feed_across(
    planner: &mut Planner<'_>,
    mut stations: impl Iterator<Item = Point>,
) -> Option<Vec<Point>> {
    let from = planner
        .path
        .last()
        .copied()
        .filter(|&p| on_floor(planner, p))?
        .xy();
    let radius = passes::travel_radius(planner);
    let to = stations.find(|&to| {
        planner.field.clear_link(from, to, radius)
            && planner.material.clear_capsule(from, to, radius)
            && arrival::clear_link(planner, from, to)
    })?;
    mark("entry.fed_access");
    planner.emit(to, planner.level.depth, MoveKind::Link);
    planner.fallbacks.push(Notice {
        kind: "closed_component_entry",
        location: to,
        reason: "fed from the adjacent cleared cutter swath",
    });
    Some(vec![from, to])
}

fn place_helix(
    planner: &mut Planner<'_>,
    eligible: impl Iterator<Item = Point>,
    seed: Point,
    grid: &Grid,
) -> Option<(Point, Vec<Point>)> {
    let source = &planner.level.before_path;
    let templates: Vec<_> = source
        .chunk_by(|a, b| a.kind.is_entry() && b.kind.is_entry())
        .filter(|path| path.len() > 2 && path.iter().all(|p| p.kind == MoveKind::Ramp))
        .filter_map(|path| {
            if !on_floor(planner, *path.last()?) {
                return None;
            }
            let centre = entry_seed::orbit_centre(path, planner.material.pitch)?;
            let first = source.iter().position(|p| std::ptr::eq(p, &path[0]))?;
            let entry = source.get(first.checked_sub(1)?..first + path.len())?;
            (entry[0].z_chart_depth >= planner.level.top - EPS).then_some((centre, entry))
        })
        .collect();
    if templates.is_empty() {
        return None;
    }
    let walls = &planner.level.section.centre_domain_polylines;
    let mut placements: Vec<_> = eligible
        .map(|point| {
            let clearance = segments(walls)
                .map(|(a, b)| segment_distance(point, a, b))
                .fold(f64::INFINITY, f64::min);
            (point, clearance)
        })
        .collect();
    placements.sort_by(|&(a, a_clear), &(b, b_clear)| {
        b_clear
            .total_cmp(&a_clear)
            .then_with(|| distance(a, seed).total_cmp(&distance(b, seed)))
            .then_with(|| grid.frame.point_key(&[a]).cmp(&grid.frame.point_key(&[b])))
    });
    for (at, _) in placements.into_iter().take(closed::START_LIMIT) {
        for &(centre, entry) in &templates {
            mark("entry.helix_trial");
            let offset = sub(at, centre);
            let moved: Vec<_> = entry
                .iter()
                .copied()
                .map(|mut p| {
                    [p.x, p.y] = add(p.xy(), offset);
                    p
                })
                .collect();
            if !moved
                .windows(2)
                .all(|chord| planner.field.legal(chord[0].xy(), chord[1].xy()))
            {
                continue;
            }
            let before = planner.reused_entry_chords;
            planner.replay_entry_only(&moved);
            if planner.reused_entry_chords == before {
                continue;
            }
            let first = planner.path.len() - (moved.len() - 1);
            arrival::record_entry(planner, first);
            planner.fallbacks.push(Notice {
                kind: "closed_component_entry",
                location: moved.last().map_or(at, |p| p.xy()),
                reason: "new helical descent using the verified source entry geometry",
            });
            entry_seed::grow(planner, &moved);
            let sweep = planner.path[first - 1..].iter().map(|p| p.xy()).collect();
            mark("entry.helix_accepted");
            return Some((at, sweep));
        }
    }
    None
}
