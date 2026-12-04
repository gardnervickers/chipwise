use chipwise_camcore::{
    chart::OffsetModel,
    link::ClearedPlane,
    pattern::{Pass, PassInfo, PatternCtx},
    pipeline::{PlanError, PlanErrorKind, Projection, Stage},
};
use chipwise_geom::{
    Aabb2, BooleanOp, Chart, Part, Point2, PointIn, Region2, Rigid, StandardChart, Unit3, UnitIn,
    plane2d::{EdgeKind, OffsetOptions},
    tolerance::ToleranceStage,
};
use chipwise_toolpath::{Feed, MoveKind, PoseSample};
use chipwise_trig as trig;
use std::collections::{HashMap, HashSet};

use crate::facing::CutDirection;

use super::{
    Adaptive, AdaptiveSection, RoughingLevel,
    entry::{self, Helix, air_candidates},
    error,
    raster::Raster,
};

const MAX_MOVES_PER_LEVEL: usize = 500_000;

#[cfg(test)]
mod tests;

pub(super) fn clear_level(
    strategy: &Adaptive<'_>,
    ctx: &PatternCtx<'_>,
    level: RoughingLevel,
    top: f64,
    section: &AdaptiveSection,
    local: bool,
    passes: &mut Vec<Pass>,
) -> Result<(), PlanError> {
    let timings = std::env::var_os("CHIPWISE_CAM_TIMINGS").is_some();
    let analytic_entry = strategy.levels.uses_chart_lift()
        && matches!(ctx.chart.offset_model(), Some(OffsetModel::Plane));
    let started = std::time::Instant::now();
    let radius = ctx.cutter.profile().max_radius();
    let tolerance = ctx.tolerance.total();
    let climb = strategy.params.cut_direction == CutDirection::Climb;
    let geometry = |detail: String| error(ctx, PlanErrorKind::ToleranceNotAchievable, detail);
    let build_raster = if local {
        Raster::new_local
    } else {
        Raster::new
    };
    let mut stock = build_raster(
        &section.stock,
        &section.centre_domain,
        radius,
        strategy.params.stepover,
        strategy.params.max_engagement,
        climb,
        tolerance,
    )
    .map_err(geometry)?;
    let material_before = stock.residue_area();
    let air_gap = (tolerance * 0.4).max(0.005);
    // The approach station needs room for stock section/replay error as
    // well as the gap at the grazing point used by the steering search.
    let station_gap = (4.0 * tolerance).max(0.4).min(radius * 0.35);
    let entry_height = top + station_gap;
    let selected = ctx.region.is_some();
    let approach_stock = section.approach_stock.as_ref().unwrap_or(&section.stock);
    let mut air = air_candidates(
        &section.edges,
        &section.stock,
        &section.centre_domain,
        radius,
        air_gap,
    );
    if local {
        air.sort_by(|a, b| {
            section
                .removable
                .signed_clearance(*b)
                .total_cmp(&section.removable.signed_clearance(*a))
        });
    }
    let mut level_moves = 0;
    let first = passes.len();
    let wall_tolerance = ctx.tolerance.share(ToleranceStage::Tessellation) / 4.0;
    let wall_inset = tolerance / 8.0 + 2.0 * wall_tolerance;
    let wall_offset = section
        .wall_offset
        .offset(
            wall_inset,
            OffsetOptions {
                tolerance_mm: (wall_tolerance / 8.0).clamp(1e-7, 0.001),
            },
        )
        .map_err(|err| geometry(err.to_string()))?
        .region;

    let walls = wall_paths(&wall_offset, climb, wall_tolerance, radius)
        .map_err(|err| geometry(err.to_string()))?;
    let shortcut_frame = match ctx.chart.standard() {
        Some(StandardChart::Plane(frame)) if strategy.levels.uses_chart_lift() => {
            let axis = frame.apply_unit(UnitIn::new(Unit3::Z)).into_inner();
            (axis == Unit3::Z || axis == -Unit3::Z).then_some(frame)
        }
        _ => None,
    };
    let stock_bound = shortcut_frame.and_then(|_| {
        ctx.stock?
            .clearance_bounds()
            .ok()
            .flatten()
            .map(|bounds| Aabb2 {
                min: bounds.min.truncate(),
                max: bounds.max.truncate(),
            })
    });
    for (index, boundary) in section.centre_domain.components().iter().enumerate() {
        ctx.cancellation.check(ctx.op, Stage::Pattern)?;
        let component = Region2::from_contours(
            std::iter::once(boundary.outer.clone())
                .chain(boundary.holes.iter().cloned())
                .collect(),
            wall_tolerance,
        )
        .map_err(|err| geometry(err.to_string()))?;
        if local && !stock.has_reachable_residue(&section.removable, &component, tolerance) {
            continue;
        }
        if let Some(extent) = ctx.region {
            // An air-side component can overlap the cut by its cutter edge
            // without admitting the cutter centre anywhere in the pocket.
            let inside = component
                .boolean(
                    extent,
                    BooleanOp::Intersection,
                    OffsetOptions {
                        tolerance_mm: wall_tolerance,
                    },
                )
                .map_err(|err| geometry(err.to_string()))?;
            if inside.region.components().is_empty()
                || !stock.has_reachable_residue(&section.removable, &component, tolerance)
            {
                continue;
            }
        }
        let mut starts = air
            .iter()
            .copied()
            .filter(|&point| section.centre_domain.interior_component(point, 0.0) == Some(index));
        let component_before = stock.residue_area();
        let mut branch = ComponentPass {
            points: Vec::new(),
            trail: Trail::default(),
            cut_count: 0,
            depth: level.depth,
            shortcut: shortcut_frame.map(|frame| {
                (
                    frame,
                    ClearedPlane::new(radius)
                        .with_stock_bound(stock_bound)
                        .with_execution_margin(ctx.tolerance.share(ToleranceStage::Post)),
                )
            }),
            used_shortcuts: false,
        };
        let mut helical_chart = None;
        let first_air = starts.next();
        let mut open = first_air.is_some()
            || !(selected || local)
                && section.edges.iter().any(|edge| {
                    edge.kind == EdgeKind::Open
                        && component.signed_clearance(
                            edge.segment
                                .point_at(edge.fraction.start.midpoint(edge.fraction.end)),
                        ) >= -radius
                });
        stock.set_open_component(open);
        let mut full_open_wall = false;
        let target = local.then_some(&section.removable);
        if open {
            let Some(first_air) = first_air else {
                return Err(error(
                    ctx,
                    PlanErrorKind::NoAdmissibleEntry,
                    "An open roughing region has no full-cutter approach from air.",
                ));
            };
            // The same open component may have more than one usable stock edge.
            // Look for a low-load first chord from each launch station in order.
            let contour = branch.open_contour(
                &mut stock,
                &walls,
                approach_stock,
                &component,
                radius,
                station_gap,
                target,
            );
            full_open_wall = contour == Some(true);
            if contour.is_none() {
                let launch = std::iter::once(first_air).chain(starts).find_map(|point| {
                    if !stock.swept_clear(point, point) {
                        return None;
                    }
                    let (_, next) = stock.next_start(std::iter::once(point), false)?;
                    let heading = (next - point).normalize();
                    let start = (1..=24)
                        .map(|i| point - heading * (radius * f64::from(i) / 8.0))
                        .find(|&start| {
                            approach_stock.signed_clearance(start) <= -radius - station_gap
                        })?;
                    let trimmed = air_station(approach_stock, start, point, radius + station_gap);
                    [trimmed, start]
                        .into_iter()
                        .find(|&at| stock.swept_clear(at, at) && admissible(&stock, at, next))
                        .map(|at| (at, next))
                });
                if let Some((start, next)) = launch {
                    branch.start(start, MoveKind::Cut);
                    branch.cut(&mut stock, next);
                } else if selected || local {
                    open = false;
                } else {
                    continue;
                }
            }
        }
        if !open {
            stock.set_open_component(false);
            // A component of the expanded stock that is wholly on the air
            // side needs no entry. Air-only appendages can arise at rest edges.
            let bounds = component.bounds();
            if !bounds.expanded(radius).intersects(&section.stock.bounds()) {
                continue;
            }
            let descent = entry_height - level.depth;
            // The uncut wall is outside the entry orbit, on its right for
            // counterclockwise travel in the tool's plane.
            let clockwise = !climb;
            let Some(helix) = Helix::fit(
                &component,
                radius,
                descent,
                wall_tolerance.max(1e-7),
                clockwise,
                strategy.ramp_angle,
                // An extended picked pocket can have its widest spot
                // outside the stock. Use a helix that opens the material
                // in this level so the following levels have an entry.
                |at| !selected || section.stock.signed_clearance(at) >= -radius,
            ) else {
                if local {
                    continue;
                }
                return Err(error(
                    ctx,
                    PlanErrorKind::NoAdmissibleEntry,
                    "No helical entry fits a reachable enclosed roughing region.",
                ));
            };
            if section.stock.signed_clearance(helix.center) < -radius {
                continue;
            }
            if let Some(ramp) = entry::contour_ramp(
                &component,
                &helix,
                radius,
                descent,
                wall_tolerance,
                clockwise,
                strategy.ramp_angle,
                |from, to| stock.legal(from, to),
            ) {
                if timings {
                    eprintln!(
                        "roughing level {:.3} component {index}: enclosed contour entry, {} turns of {:.3} mm with {} chords per turn",
                        level.depth,
                        ramp.turns,
                        ramp.distance / ramp.turns as f64,
                        ramp.points.len() - 1,
                    );
                }
                branch.ramp(&mut stock, &ramp, entry_height);
                branch.finish_walls(
                    ctx,
                    &mut stock,
                    &walls,
                    &component,
                    wall_tolerance,
                    radius,
                    MAX_MOVES_PER_LEVEL - level_moves,
                    None,
                )?;
            } else {
                if !helix.within_motion_budget() {
                    if local {
                        continue;
                    }
                    return Err(error(
                        ctx,
                        PlanErrorKind::NoAdmissibleEntry,
                        "The enclosed roughing helix exceeds the entry motion budget.",
                    ));
                }
                if timings {
                    eprintln!(
                        "roughing level {:.3} component {index}: enclosed helix at {:?}, radius {:.3} mm",
                        level.depth, helix.center, helix.radius
                    );
                }
                if analytic_entry {
                    helical_chart = Some(helix.chart_path(
                        entry_height,
                        level.depth,
                        strategy.entry_feed_mm_min,
                    ));
                    branch.start(helix.point(0), MoveKind::Ramp);
                    branch.helix_lap(&mut stock, &helix);
                } else {
                    branch.helix(&mut stock, &helix, entry_height);
                }
            }
        }

        let helix_moves = helical_chart.as_ref().map_or(0, |path| path.segments.len());
        let remaining = MAX_MOVES_PER_LEVEL.saturating_sub(level_moves + helix_moves);
        let needs_clearing = stock.has_reachable_residue(&section.removable, &component, tolerance);
        let focus = (local && open).then_some(&component);
        if needs_clearing {
            branch.steer(ctx, &mut stock, &section.removable, false, remaining, focus)?;
        }
        if needs_clearing || !full_open_wall {
            branch.finish_walls(
                ctx,
                &mut stock,
                &walls,
                &component,
                wall_tolerance,
                radius,
                remaining,
                target.filter(|_| open),
            )?;
            if needs_clearing
                && stock.has_reachable_residue(&section.removable, &component, tolerance)
            {
                branch.steer(ctx, &mut stock, &section.removable, true, remaining, focus)?;
                branch.finish_walls(
                    ctx,
                    &mut stock,
                    &walls,
                    &component,
                    wall_tolerance,
                    radius,
                    remaining,
                    target.filter(|_| open),
                )?;
            }
        }
        branch.budget(ctx, remaining)?;
        if timings {
            let residue = stock.has_reachable_residue(&section.removable, &component, tolerance);
            eprintln!(
                "roughing level {:.3} component {index}: {} cuts, {:.3} mm² removed, reachable residue beyond tolerance: {residue}",
                level.depth,
                branch.cut_count,
                component_before - stock.residue_area(),
            );
        }
        if (selected || branch.cut_count == 0) && stock.residue_area() == component_before {
            continue;
        }
        // A retrace only serves the next cut. End the piece at its last
        // cutting station so the linker can withdraw along that column.
        while branch
            .points
            .last()
            .is_some_and(|point| point.kind == MoveKind::Link)
        {
            branch.points.pop();
        }
        if analytic_entry && !branch.used_shortcuts {
            branch.points = compact_straights(
                branch.points,
                &stock,
                ctx.tolerance.share(ToleranceStage::Fitting),
                if open { 2.0 * radius } else { radius },
            );
        }
        let closed_cavity_depth_mm = match branch.points.last() {
            Some(station) if !open => {
                // The path already has a checked cutting domain. An
                // inconclusive rim classification cannot certify a chip clear.
                strategy
                    .levels
                    .deep_cavity_depth(ctx, station.at, level.depth)
                    .ok()
                    .flatten()
            }
            _ => None,
        };
        level_moves += branch.points.len() + helix_moves;
        if let Some(path) = helical_chart {
            let id = u32::try_from(passes.len()).map_err(|err| geometry(err.to_string()))?;
            passes.push(Pass::Chart {
                info: PassInfo {
                    kind: MoveKind::Ramp,
                    prepared_entry: true,
                    ..PassInfo::cut(id, level.depth)
                },
                path,
                projection: Some(Projection::CheckOnly),
            });
        }
        let id = u32::try_from(passes.len()).map_err(|err| geometry(err.to_string()))?;
        let samples = branch
            .points
            .into_iter()
            .map(|point| {
                let lifted = strategy.levels.lift(ctx, point.at, point.depth)?;
                Ok(PoseSample {
                    tip: lifted.point,
                    axis: lifted.normal,
                    kind: point.kind,
                    feed: Feed::PerMinute(if point.kind == MoveKind::Ramp {
                        strategy.entry_feed_mm_min
                    } else {
                        strategy.feed_mm_min
                    }),
                    contact: None,
                    tag: Default::default(),
                })
            })
            .collect::<Result<_, PlanError>>()?;
        passes.push(Pass::Poses {
            info: PassInfo {
                prepared_entry: true,
                closed_cavity_depth_mm,
                ..PassInfo::cut(id, level.depth)
            },
            samples,
        });
    }
    if timings {
        eprintln!(
            "roughing {} depth {:.3} mm kernel {:.3} ms, {} moves, {:.3} mm² of {:.3} mm² incoming section left (includes protected stock)",
            ctx.op.0,
            level.depth,
            started.elapsed().as_secs_f64() * 1_000.0,
            level_moves,
            stock.residue_area(),
            material_before,
        );
    }
    if passes.len() == first && !local && !selected {
        return Err(error(
            ctx,
            PlanErrorKind::NoAdmissibleEntry,
            format!(
                "No load-bounded roughing pass reaches material at level {:.3} mm.",
                level.depth
            ),
        ));
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct ChartMove {
    at: Point2,
    depth: f64,
    kind: MoveKind,
}

struct ComponentPass {
    points: Vec<ChartMove>,
    trail: Trail,
    cut_count: usize,
    depth: f64,
    shortcut: Option<(Rigid<Chart, Part>, ClearedPlane)>,
    used_shortcuts: bool,
}

impl ComponentPass {
    fn append(&mut self, at: Point2, depth: f64, kind: MoveKind) {
        self.points.push(ChartMove { at, depth, kind });
    }

    fn start(&mut self, at: Point2, kind: MoveKind) {
        self.append(at, self.depth, kind);
        self.trail.add(at);
    }

    fn helix(&mut self, stock: &mut Raster<'_>, entry: &Helix, top: f64) {
        let chords = entry.turns * entry.segments_per_turn;
        for i in 0..=chords {
            let depth = if i == chords {
                self.depth
            } else {
                top + (self.depth - top) * (i as f64 / chords as f64)
            };
            self.append(entry.point(i), depth, MoveKind::Ramp);
        }
        self.trail.add(entry.point(0));
        self.helix_lap(stock, entry);
    }

    fn helix_lap(&mut self, stock: &mut Raster<'_>, entry: &Helix) {
        // The first flat lap establishes a completely cleared footprint at
        // this depth. It is part of the enclosed entry exception. The
        // descending chords alone do not clear this floor projection.
        for i in 1..=entry.segments_per_turn {
            let next = entry.point(i);
            self.commit_chord(stock, next);
            self.append(next, self.depth, MoveKind::Ramp);
            self.trail.add(next);
        }
    }

    fn ramp(&mut self, stock: &mut Raster<'_>, ramp: &entry::ContourRamp, top: f64) {
        let chords = ramp.points.len() - 1;
        let mut travelled = 0.0;
        self.append(ramp.points[0], top, MoveKind::Ramp);
        for i in 1..=ramp.turns * chords {
            let from = ramp.points[(i - 1) % chords];
            let to = ramp.points[i % chords];
            travelled += from.distance(to);
            let fraction = (travelled / ramp.distance).min(1.0);
            let depth = if i == ramp.turns * chords {
                self.depth
            } else {
                top + (self.depth - top) * fraction
            };
            self.append(to, depth, MoveKind::Ramp);
        }
        self.trail.add(ramp.points[0]);
        for &to in &ramp.points[1..] {
            self.commit_chord(stock, to);
            self.append(to, self.depth, MoveKind::Ramp);
            self.trail.add(to);
        }
    }

    fn cut(&mut self, stock: &mut Raster<'_>, to: Point2) -> usize {
        let from = self.trail.point();
        let cleared = self.shortcut.as_ref().is_some_and(|(frame, swept)| {
            let project = |at: Point2| {
                frame
                    .apply_point(PointIn::new(at.extend(self.depth)))
                    .into_inner()
                    .truncate()
            };
            swept.contains(project(from), project(to))
        });
        let (kind, removed) = if cleared {
            self.used_shortcuts = true;
            (MoveKind::Link, 0)
        } else {
            self.cut_count += 1;
            (MoveKind::Cut, self.commit_chord(stock, to))
        };
        self.append(to, self.depth, kind);
        self.trail.add(to);
        removed
    }

    fn commit_chord(&mut self, stock: &mut Raster<'_>, to: Point2) -> usize {
        let from = self.trail.point();
        if let Some((frame, swept)) = &mut self.shortcut {
            let project = |at: Point2| {
                frame
                    .apply_point(PointIn::new(at.extend(self.depth)))
                    .into_inner()
                    .truncate()
            };
            swept.cut(project(from), project(to));
        }
        stock.stamp(from, to)
    }

    fn follow_track(&mut self, stock: &Raster<'_>, target: usize) {
        let route = self.trail.route(target);
        let mut station = self.trail.point();
        let mut start = 0;
        while start < route.len() {
            let mut end = start;
            if route.len() - start >= 2
                && let Some((frame, swept)) = &self.shortcut
            {
                let project = |at: Point2| {
                    frame
                        .apply_point(PointIn::new(at.extend(self.depth)))
                        .into_inner()
                        .truncate()
                };
                let from = project(station);
                // Tree distance and physical distance can differ greatly
                // when the clearing front loops back on itself. Probe a
                // nearby station far along the route as well as lookahead
                // stations spaced by path progress.
                let stride = ((route.len() - start) / 256).max(8);
                let nearby = (start + 32..route.len())
                    .step_by(stride)
                    .rev()
                    .find(|&index| {
                        self.trail.nodes[route[index]].at.distance_squared(station) < 16.0
                    });
                let candidates = [
                    Some(route.len() - 1),
                    nearby,
                    Some(start + 63),
                    Some(start + 15),
                    Some(start + 3),
                    Some(start + 1),
                ];
                if let Some(index) = candidates.into_iter().flatten().find(|&index| {
                    index < route.len() && index > start && {
                        let to = self.trail.nodes[route[index]].at;
                        swept.contains(from, project(to)) && stock.legal(station, to)
                    }
                }) {
                    end = index;
                    self.used_shortcuts = true;
                }
            }
            station = self.trail.nodes[route[end]].at;
            self.append(station, self.depth, MoveKind::Link);
            start = end + 1;
        }
        self.trail.current = target;
    }

    fn budget(&self, ctx: &PatternCtx<'_>, max: usize) -> Result<(), PlanError> {
        ctx.cancellation.check(ctx.op, Stage::Pattern)?;
        if self.points.len() >= max {
            return Err(error(
                ctx,
                PlanErrorKind::ToleranceNotAchievable,
                format!(
                    "Roughing at {:.3} mm exceeded its motion budget.",
                    self.depth
                ),
            ));
        }
        Ok(())
    }

    fn steer(
        &mut self,
        ctx: &PatternCtx<'_>,
        stock: &mut Raster<'_>,
        removable: &Region2,
        recovery: bool,
        max: usize,
        focus: Option<&Region2>,
    ) -> Result<(), PlanError> {
        let stride = if recovery { 2 } else { 5 };
        let narrow = stock.narrow_stepover();
        let advance = |stock: &Raster<'_>, from, previous: Option<Point2>| {
            if !narrow {
                return stock.step(from, previous, recovery);
            }
            let next = stock
                .step(from, previous, recovery)
                .or_else(|| previous.and_then(|prior| stock.join_next_strip(from, prior)))?;
            (previous.is_some()
                || stock.productive_restart(from, next)
                || stock.may_cut_remnant(from, removable, ctx.tolerance.total()))
            .then_some(next)
        };
        self.steer_with(ctx, stock, stride, max, advance, |stock| {
            focus.is_some_and(|component| {
                !stock.has_reachable_residue(removable, component, ctx.tolerance.total())
            })
        })
    }

    fn steer_with(
        &mut self,
        ctx: &PatternCtx<'_>,
        stock: &mut Raster<'_>,
        stride: usize,
        max: usize,
        advance: impl Fn(&Raster<'_>, Point2, Option<Point2>) -> Option<Point2>,
        finished: impl Fn(&Raster<'_>) -> bool,
    ) -> Result<(), PlanError> {
        // Nearby stations can require a long tree retrace without planar
        // shortcut certificates. Keep the original order in that case.
        let narrow = stock.narrow_stepover();
        let local_distance = ctx.cutter.profile().max_radius() / if narrow { 2.0 } else { 3.0 };
        let mut frontier = Frontier::new(local_distance, self.shortcut.is_some());
        let mut remnants = Frontier::new(frontier.cell_width, self.shortcut.is_some());
        let mut deferred_chords = HashMap::new();
        let minimum_alignment = trig::cos(148.0_f64.to_radians());
        for index in (0..self.trail.nodes.len()).step_by(stride) {
            frontier.push(index, self.trail.nodes[index].at);
        }
        let mut stalled = 0;
        let mut next_check = self.cut_count + 64;
        loop {
            self.budget(ctx, max)?;
            if self.cut_count >= next_check {
                next_check = self.cut_count + 64;
                if finished(stock) {
                    return Ok(());
                }
            }
            let previous = if self.points.len() >= 2
                && self
                    .points
                    .last()
                    .is_some_and(|point| point.kind == MoveKind::Cut)
            {
                Some(self.points[self.points.len() - 2].at)
            } else {
                None
            };
            if stalled < 3
                && let Some(next) = advance(stock, self.trail.point(), previous)
            {
                if self.cut(stock, next) == 0 {
                    stalled += 1;
                } else {
                    stalled = 0;
                }
                let current = self.trail.current;
                if current.is_multiple_of(stride) {
                    frontier.push(current, self.trail.nodes[current].at);
                }
                continue;
            }
            // Use already-cut chords as the certified stay-down route. Each
            // Prefer nearby stations with a substantial cut and a forward
            // approach. A neighbouring pass can then clear a light remnant
            // before it needs a separate return to its station.
            let Some((source, next)) = (|| {
                while let Some(source) = frontier.next(&self.trail, narrow) {
                    let from = self.trail.nodes[source].at;
                    if source != self.trail.current
                        && let Some(next) = advance(stock, from, None)
                    {
                        if !narrow {
                            return Some((source, next));
                        }
                        let arrival = (from - self.trail.point()).normalize_or_zero();
                        let cut = (next - from).normalize();
                        if arrival.dot(cut) >= minimum_alignment
                            && stock.productive_restart(from, next)
                        {
                            return Some((source, next));
                        }
                        remnants.push(source, from);
                        deferred_chords.insert(source, (self.trail.nodes.len(), next));
                    }
                }
                while let Some(source) = remnants.next(&self.trail, true) {
                    // A committed chord adds a track node. Reuse a deferred
                    // result only while it still describes the current stock.
                    let cached = deferred_chords
                        .remove(&source)
                        .filter(|&(track_size, _)| track_size == self.trail.nodes.len())
                        .map(|(_, next)| next);
                    if source != self.trail.current
                        && let Some(next) =
                            cached.or_else(|| advance(stock, self.trail.nodes[source].at, None))
                    {
                        return Some((source, next));
                    }
                }
                None
            })() else {
                return Ok(());
            };
            self.follow_track(stock, source);
            self.cut(stock, next);
            stalled = 0;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn open_contour(
        &mut self,
        stock: &mut Raster<'_>,
        walls: &[Vec<Point2>],
        incoming: &Region2,
        component: &Region2,
        radius: f64,
        air_gap: f64,
        target: Option<&Region2>,
    ) -> Option<bool> {
        for vertices in walls {
            let count = vertices.len();
            if count < 3 {
                continue;
            }
            let loads: Vec<_> = (0..count)
                .map(|i| {
                    let [a, b] = [vertices[i], vertices[(i + 1) % count]];
                    (component.signed_clearance(a) > 0.0)
                        .then(|| admissible_load(stock, a, b))
                        .flatten()
                })
                .collect();
            let target_reach = target.map(|region| {
                (0..count)
                    .map(|i| touches_target(region, vertices[i], vertices[(i + 1) % count], radius))
                    .collect::<Vec<_>>()
            });
            let contributes = |i: usize| {
                loads[i].is_some_and(|load| load > 0.0)
                    && target_reach.as_ref().is_none_or(|reach| reach[i])
            };
            let mut seams: Vec<_> = (0..count)
                .step_by((count / 32).max(1))
                .filter(|&seam| loads[seam].is_some_and(|load| load > 0.0))
                .filter_map(|seam| {
                    let run = (0..count)
                        .take_while(|&n| loads[(seam + n) % count].is_some())
                        .count();
                    let relevant = |n| contributes((seam + n) % count);
                    let first = (0..run).find(|&n| relevant(n))?;
                    let last = (first..run).rfind(|&n| relevant(n)).unwrap();
                    Some((first, last + 1, seam))
                })
                .collect();
            seams.sort_by_key(|&(first, run, seam)| (first, std::cmp::Reverse(run), seam));
            for (_, run, seam) in seams {
                let to = vertices[seam];
                let after = vertices[(seam + 1) % count];
                let tangent = (after - to).normalize();
                for i in 1..=16 {
                    let from = to - tangent * (radius * f64::from(i) / 4.0);
                    if incoming.signed_clearance(from) > -radius - air_gap {
                        continue;
                    }
                    let trimmed = air_station(incoming, from, to, radius + air_gap);
                    if let Some(at) = [trimmed, from].into_iter().find(|&at| {
                        component.signed_clearance(at) > 0.0
                            && stock.swept_clear(at, at)
                            && admissible(stock, at, to)
                    }) {
                        self.start(at, MoveKind::Cut);
                        let traced = self.trace_wall(stock, vertices, 0, seam, run, 2.0 * radius);
                        return Some(traced == count + 1);
                    }
                    break;
                }
            }
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_walls(
        &mut self,
        ctx: &PatternCtx<'_>,
        stock: &mut Raster<'_>,
        walls: &[Vec<Point2>],
        component: &Region2,
        tolerance: f64,
        radius: f64,
        max: usize,
        target: Option<&Region2>,
    ) -> Result<(), PlanError> {
        for vertices in walls {
            self.budget(ctx, max)?;
            let count = vertices.len();
            if count < 3 {
                continue;
            }
            // Each allowable edge is checked against the current stock. A
            // pass can end before a protected corner or high-load span.
            let allowed: Vec<_> = (0..count)
                .map(|i| {
                    let [a, b] = [vertices[i], vertices[(i + 1) % count]];
                    component.signed_clearance(a) > 0.0
                        && target.is_none_or(|region| touches_target(region, a, b, radius))
                        && admissible_load(stock, a, b).is_some_and(|load| load > 0.0)
                })
                .collect();
            if allowed.iter().all(|&edge| edge) {
                let seams = (0..count).step_by((count / 32).max(1));
                if let Some((source, seam)) =
                    self.wall_approach(stock, vertices, seams, tolerance, radius)
                {
                    self.trace_wall(stock, vertices, source, seam, count, radius);
                }
            } else {
                for i in 0..count {
                    if !allowed[i] || allowed[(i + count - 1) % count] {
                        continue;
                    }
                    let run = (0..count)
                        .take_while(|&offset| allowed[(i + offset) % count])
                        .count();
                    let approach = self
                        .wall_approach(stock, vertices, std::iter::once(i), tolerance, radius)
                        .or_else(|| {
                            let stride = (run / 8).max(1);
                            let seams = (stride..run).step_by(stride).map(|n| (i + n) % count);
                            self.wall_approach(stock, vertices, seams, tolerance, radius)
                        });
                    if let Some((source, seam)) = approach {
                        let span = run - (seam + count - i) % count;
                        self.trace_wall(stock, vertices, source, seam, span, radius);
                    }
                    self.budget(ctx, max)?;
                }
            }
        }
        self.budget(ctx, max)
    }

    fn wall_approach(
        &self,
        stock: &Raster<'_>,
        vertices: &[Point2],
        seams: impl Iterator<Item = usize>,
        tolerance: f64,
        radius: f64,
    ) -> Option<(usize, usize)> {
        seams
            .filter_map(|seam| {
                let to = vertices[seam];
                let after = vertices[(seam + 1) % vertices.len()];
                let mut near = Vec::with_capacity(8);
                for (id, node) in self.trail.nodes.iter().enumerate().rev() {
                    let distance = node.at.distance(to);
                    if distance > radius
                        || distance <= tolerance
                        || !turn_fits(node.at, to, after, radius)
                    {
                        continue;
                    }
                    if id == self.trail.current
                        && !turn_fits(self.trail.nodes[node.parent].at, node.at, to, radius)
                    {
                        continue;
                    }
                    let slot = near.partition_point(|&(other, _)| other < distance);
                    if slot >= 8 {
                        continue;
                    }
                    if near.len() == 8 {
                        near.pop();
                    }
                    near.insert(slot, (distance, id));
                }
                let source = near
                    .into_iter()
                    .find(|&(_, id)| admissible(stock, self.trail.nodes[id].at, to))?;
                let travel = self.trail.point().distance(self.trail.nodes[source.1].at);
                Some((source.0 + travel, source.1, seam))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, source, seam)| (source, seam))
    }

    fn trace_wall(
        &mut self,
        stock: &mut Raster<'_>,
        vertices: &[Point2],
        source: usize,
        seam: usize,
        span: usize,
        radius: f64,
    ) -> usize {
        self.trace_wall_with(stock, vertices, source, seam, span, |a, b, c| {
            turn_fits(a, b, c, radius)
        })
    }

    fn trace_wall_with(
        &mut self,
        stock: &mut Raster<'_>,
        vertices: &[Point2],
        source: usize,
        seam: usize,
        span: usize,
        join_allowed: impl Fn(Point2, Point2, Point2) -> bool,
    ) -> usize {
        if source != self.trail.current {
            self.follow_track(stock, source);
        }
        for i in 0..=span {
            let to = vertices[(seam + i) % vertices.len()];
            if !admissible(stock, self.trail.point(), to) {
                return i;
            }
            if i > 0 {
                let current = self.trail.current;
                let previous = self.trail.nodes[current].parent;
                if !join_allowed(self.trail.nodes[previous].at, self.trail.point(), to) {
                    // Stop at the corner. The previously cut chord supplies
                    // an exact fed withdrawal and approach for the next wall.
                    self.follow_track(stock, previous);
                    self.follow_track(stock, current);
                }
            }
            self.cut(stock, to);
        }
        span + 1
    }
}

fn compact_straights(
    points: Vec<ChartMove>,
    stock: &Raster<'_>,
    tolerance: f64,
    turn_diameter: f64,
) -> Vec<ChartMove> {
    if points.len() < 3 || tolerance <= 0.0 {
        return points;
    }
    let key = |point: Point2| {
        point
            .to_array()
            .map(|x| if x == 0.0 { 0 } else { x.to_bits() })
    };
    // The linker must still find each historical cutting chord that a fed
    // retrace references. Keep both stations of every such link.
    let linked: HashSet<_> = points
        .windows(2)
        .filter(|pair| pair[1].kind == MoveKind::Link)
        .flat_map(|pair| [key(pair[0].at), key(pair[1].at)])
        .collect();
    let mut compact = Vec::with_capacity(points.len());
    compact.push(points[0]);
    let mut start = 0;
    while start + 1 < points.len() {
        let origin = points[start];
        let first = points[start + 1];
        let delta = first.at - origin.at;
        let axis = delta.normalize_or_zero();
        let mut end = start + 1;
        if first.kind == MoveKind::Cut && axis != Point2::ZERO {
            // Preserve the ordered sweep and its engagement. Only discard
            // stations on the same directed line to floating-point precision.
            // An offset chord within the fitting budget could change the
            // stock seen by an arbitrary suffix, so it remains subdivided.
            for next in end + 1..points.len().min(start + 65) {
                let at = points[next];
                let previous = points[next - 1];
                if at.kind != MoveKind::Cut
                    || at.depth != origin.depth
                    || first.depth != origin.depth
                    || linked.contains(&key(previous.at))
                    || (at.at - previous.at).dot(axis) <= 0.0
                {
                    break;
                }
                let roundoff =
                    32.0 * f64::EPSILON * origin.at.abs().max(at.at.abs()).max_element().max(1.0);
                if (at.at - origin.at).perp_dot(axis).abs() > tolerance.min(roundoff) {
                    break;
                }
                end = next;
            }
        }
        if end > start + 1 && !stock.legal(origin.at, points[end].at) {
            end = start + 1;
        }
        compact.push(points[end]);
        start = end;
    }
    if compact.windows(3).any(|pair| {
        pair[1].kind == MoveKind::Cut
            && pair[2].kind == MoveKind::Cut
            && !turn_fits(pair[0].at, pair[1].at, pair[2].at, turn_diameter)
    }) {
        return points;
    }
    compact
}

fn wall_paths(
    walls: &Region2,
    climb: bool,
    tolerance: f64,
    radius: f64,
) -> Result<Vec<Vec<Point2>>, chipwise_geom::plane2d::Plane2dError> {
    walls
        .components()
        .iter()
        .flat_map(|retained| std::iter::once(&retained.outer).chain(&retained.holes))
        .map(|wall| {
            let wall = if climb { wall.reversed() } else { wall.clone() };
            let flat = wall.flatten(tolerance)?;
            let mut vertices = Vec::new();
            for chord in flat.points().windows(2) {
                let count = (chord[0].distance(chord[1]) / (radius / 4.0))
                    .ceil()
                    .max(1.0) as usize;
                for i in 0..count {
                    vertices.push(chord[0].lerp(chord[1], i as f64 / count as f64));
                }
            }
            Ok(vertices)
        })
        .collect()
}

fn admissible(stock: &Raster<'_>, from: Point2, to: Point2) -> bool {
    admissible_load(stock, from, to).is_some()
}

fn touches_target(region: &Region2, from: Point2, to: Point2, radius: f64) -> bool {
    // The distance at the chord midpoint bounds the full chord by its
    // half-length. Include a wall run whenever its sweep can reach the shelf.
    region.signed_clearance(from.midpoint(to)) >= -(radius + from.distance(to) / 2.0)
}

fn admissible_load(stock: &Raster<'_>, from: Point2, to: Point2) -> Option<f64> {
    stock
        .legal(from, to)
        .then(|| stock.cutting_load(from, to, stock.limit()))
        .flatten()
        .filter(|&angle| angle <= stock.limit())
}

/// Move the station toward the cut while retaining the clearance reserve.
/// This only proposes a station. The linker still certifies access and
/// the first cutter sweep is checked from the new start.
fn air_station(incoming: &Region2, mut from: Point2, mut to: Point2, clearance: f64) -> Point2 {
    for _ in 0..12 {
        let point = from.midpoint(to);
        if incoming.signed_clearance(point) <= -clearance {
            from = point;
        } else {
            to = point;
        }
    }
    from
}

fn turn_fits(a: Point2, b: Point2, c: Point2, diameter_of_turn: f64) -> bool {
    let incoming = b - a;
    let outgoing = c - b;
    let product = incoming.length() * outgoing.length();
    let sine = incoming.perp_dot(outgoing).abs() / product;
    product > 0.0
        && (sine >= 1e-12 || incoming.dot(outgoing) > 0.0)
        && a.distance(c) >= diameter_of_turn * sine
}

struct TrackNode {
    at: Point2,
    parent: usize,
    order: usize,
}

#[derive(Default)]
struct Trail {
    nodes: Vec<TrackNode>,
    current: usize,
}

impl Trail {
    fn add(&mut self, at: Point2) {
        let index = self.nodes.len();
        let (parent, order) = if index == 0 {
            (0, 0)
        } else {
            (self.current, self.nodes[self.current].order + 1)
        };
        self.nodes.push(TrackNode { at, parent, order });
        self.current = index;
    }

    fn point(&self) -> Point2 {
        self.nodes[self.current].at
    }

    fn route(&self, destination: usize) -> Vec<usize> {
        let mut from = self.current;
        let mut to = destination;
        let mut prefix = Vec::new();
        let mut suffix = Vec::new();
        while from != to {
            if self.nodes[from].order >= self.nodes[to].order {
                from = self.nodes[from].parent;
                prefix.push(from);
            } else {
                suffix.push(to);
                to = self.nodes[to].parent;
            }
        }
        prefix.extend(suffix.into_iter().rev());
        prefix
    }
}

// Keep a bounded local search and the original newest-first order as a
// fallback. A station is consumed only once through either index.
struct Frontier {
    pending: Vec<usize>,
    active: Vec<bool>,
    cells: Option<HashMap<(i32, i32), Vec<usize>>>,
    cell_width: f64,
}

impl Frontier {
    fn new(cell_width: f64, prefer_local: bool) -> Self {
        Self {
            pending: Vec::new(),
            active: Vec::new(),
            cells: prefer_local.then(HashMap::new),
            cell_width,
        }
    }

    fn cell(at: Point2, width: f64) -> (i32, i32) {
        let grid = (at / width).floor();
        (grid.x as i32, grid.y as i32)
    }

    fn push(&mut self, index: usize, at: Point2) {
        self.pending.push(index);
        if let Some(cells) = &mut self.cells {
            if self.active.len() <= index {
                self.active.resize(index + 1, false);
            }
            self.active[index] = true;
            let cell = Self::cell(at, self.cell_width);
            cells.entry(cell).or_default().push(index);
        }
    }

    fn next(&mut self, trail: &Trail, prefer_forward: bool) -> Option<usize> {
        let Some(cells) = &mut self.cells else {
            return self.pending.pop();
        };
        let current = trail.point();
        let heading = if prefer_forward {
            (current - trail.nodes[trail.nodes[trail.current].parent].at).normalize_or_zero()
        } else {
            Point2::ZERO
        };
        let (x, y) = Self::cell(current, self.cell_width);
        let mut nearest = None;
        let radius2 = self.cell_width.powi(2);
        for dx in -1_i32..=1 {
            for dy in -1_i32..=1 {
                let key = (x.saturating_add(dx), y.saturating_add(dy));
                let Some(indices) = cells.get_mut(&key) else {
                    continue;
                };
                while indices.last().is_some_and(|&index| !self.active[index]) {
                    indices.pop();
                }
                for &index in indices.iter().rev().take(8) {
                    if !self.active[index] {
                        continue;
                    }
                    let offset = trail.nodes[index].at - current;
                    let distance = offset.length_squared();
                    let score = distance + (-offset.dot(heading)).max(0.0) * self.cell_width;
                    if distance <= radius2
                        && nearest.is_none_or(|(best, previous)| {
                            score < best || (score == best && index > previous)
                        })
                    {
                        nearest = Some((score, index));
                    }
                }
            }
        }
        if let Some((_, index)) = nearest {
            self.active[index] = false;
            return Some(index);
        }
        while let Some(index) = self.pending.pop() {
            if self.active[index] {
                self.active[index] = false;
                return Some(index);
            }
        }
        None
    }
}
