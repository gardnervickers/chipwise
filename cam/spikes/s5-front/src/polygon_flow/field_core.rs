//! One harmonic front for all reachable stock components.

use super::{closed::morph::field::Field, *};
use crate::certification::TravelDomain;
use crate::tolerance::POSTED_TOLERANCE_MM;
use std::{
    ops::Range,
    time::{Duration, Instant},
};

mod engagement;
use engagement::{Gauge, Probe};

const PITCH: f64 = 0.30;
const COLD_PROBES: usize = 10;
const WARM_PROBES: usize = 6;
const MAX_BANDS: usize = 256;

pub(super) struct FieldPlanner;

impl LevelPlanner for FieldPlanner {
    fn plan(&self, level: &Level, incoming: &ClearedColumns) -> Result<Planned, String> {
        submit(plan(level, incoming)?, level, incoming, true)
    }
}

fn plan(level: &Level, incoming: &ClearedColumns) -> Result<Plan, String> {
    let started = Instant::now();
    let radius = level.tool_radius;
    let step = level
        .stepover
        .min(radius * (1.0 - level.max_engagement_rad.cos()));
    let section = &level.section;
    // A uniform inset can seal a legal throat. Reserve margin on the wall
    // rails, while the field and its clipped contours use the native domain.
    let domain = rings(&section.centre_domain_polylines);
    let blocked = offset(
        &rings(&section.wall_offset_polylines),
        WALL_MARGIN,
        EndType::Polygon,
    );
    let blank = rings(&section.stock_polylines);
    let outside_air = Region::indexed(&offset(&blank, radius + LINK_MARGIN, EndType::Polygon));
    let air_edge = AirEdge::new(&offset(&blank, radius, EndType::Polygon), &blocked);
    let protected = union_subjects_64(&rings(&section.protected_polylines), FillRule::NonZero);
    let mut live = initial_stock(section, &protected);
    let carried_clearance: Paths64 = incoming
        .floor_sweeps(level.depth)
        .filter(|[a, b]| scaled(*a) != scaled(*b))
        .flat_map(|edge| sweep(&edge.map(scaled).to_vec(), radius - POSTED_TOLERANCE_MM))
        .collect();
    if !carried_clearance.is_empty() {
        live = difference_64(&live, &carried_clearance, FillRule::NonZero);
    }
    let mut core = Core {
        level,
        step,
        live,
        outside_air,
        air_edge,
        domain: TravelDomain::new(section, radius),
        posted: incoming.model,
        passes: Vec::new(),
        entries: Vec::new(),
        gaps: pocket::unreachable(section, radius, &domain),
        solves: 0,
        resolves: 0,
        timing: Timing::default(),
        metrics: std::env::var_os("CHIPWISE_CAM_FIELD_CUT_METRICS").map(|_| CutMetrics::default()),
    };
    let reach = offset(&domain, radius, EndType::Polygon);
    for legal in pocket::components(&domain) {
        core.component(&legal, &blocked)?;
    }
    core.gaps.extend(pocket::clearance_margin(
        section, &core.live, &reach, radius,
    ));
    eprintln!(
        "field-core level={} depth={:.6} solves={} re-solves={}",
        level.level, level.depth, core.solves, core.resolves,
    );
    if core.timing.enabled {
        eprintln!(
            "field-time level={} total_ms={:.3} solve_ms={:.3} resolve_ms={:.3} extraction_ms={:.3} bisection_ms={:.3} update_ms={:.3} probes={} wall_ms={:.3} topology_ms={:.3} cut_metrics_ms={:.3}",
            level.level,
            ms(started.elapsed()),
            ms(core.timing.solve),
            ms(core.timing.resolve),
            ms(core.timing.extraction),
            ms(core.timing.bisection),
            ms(core.timing.update),
            core.timing.probes,
            ms(core.timing.wall),
            ms(core.timing.topology),
            ms(core.timing.cut_metrics),
        );
    }
    if let Some(metrics) = &mut core.metrics {
        metrics.report(level.level);
    }
    Ok(Plan {
        passes: core.passes,
        entries: core.entries,
        gaps: core.gaps,
    })
}

struct Timing {
    enabled: bool,
    solve: Duration,
    resolve: Duration,
    extraction: Duration,
    bisection: Duration,
    update: Duration,
    wall: Duration,
    topology: Duration,
    cut_metrics: Duration,
    probes: usize,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            enabled: std::env::var_os("CHIPWISE_CAM_TIMINGS").is_some(),
            solve: Duration::ZERO,
            resolve: Duration::ZERO,
            extraction: Duration::ZERO,
            bisection: Duration::ZERO,
            update: Duration::ZERO,
            wall: Duration::ZERO,
            topology: Duration::ZERO,
            cut_metrics: Duration::ZERO,
            probes: 0,
        }
    }
}

fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1_000.0
}

struct Core<'a> {
    level: &'a Level,
    step: f64,
    live: Paths64,
    outside_air: Region,
    air_edge: AirEdge,
    domain: TravelDomain,
    posted: PostedModel,
    passes: Vec<Pass>,
    entries: Vec<HelixEntry>,
    gaps: Vec<Gap>,
    solves: usize,
    resolves: usize,
    timing: Timing,
    metrics: Option<CutMetrics>,
}

#[derive(Default)]
struct CutMetrics {
    loads: Vec<(f64, f64)>,
    rings: usize,
    bands: usize,
}

impl CutMetrics {
    fn report(&mut self, level: usize) {
        self.loads.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        let length: f64 = self.loads.iter().map(|sample| sample.1).sum::<f64>().abs();
        let air: f64 = self
            .loads
            .iter()
            .take_while(|sample| sample.0 < 1.0)
            .map(|sample| sample.1)
            .sum::<f64>()
            .abs();
        let mut cumulative = 0.0;
        let median = self
            .loads
            .iter()
            .find_map(|&(load, span)| {
                cumulative += span;
                (cumulative >= length / 2.0).then_some(load)
            })
            .unwrap_or_default();
        eprintln!(
            "field-cut level={level} length_mm={length:.3} air_mm={air:.3} median_deg={median:.3} rings={} bands={}",
            self.rings, self.bands
        );
    }
}

impl Core<'_> {
    fn component(&mut self, legal: &Paths64, blocked: &Paths64) -> Result<(), String> {
        let radius = self.level.tool_radius;
        let reach = offset(legal, radius, EndType::Polygon);
        let significant = radius * SAG * GRID.powi(2);
        if area_paths(&intersect_64(&self.live, &reach, FillRule::NonZero)) <= significant {
            return Ok(());
        }

        let touching = self.touching(legal);
        let has_source =
            area_paths(&difference_64(legal, &touching, FillRule::NonZero)) > significant;
        let mut reason = if has_source {
            AdaptiveGapReason::BoundedOpenFront
        } else {
            AdaptiveGapReason::BoundedPocketFront
        };
        // A slot that cannot admit a band from both sides gets no floor lap.
        if !has_source && offset(legal, -self.step, EndType::Polygon).is_empty() {
            reason = AdaptiveGapReason::EngagementLimitedSlot;
        } else if has_source {
            self.grow(legal, blocked, None)?;
        } else if let Some(entry) = pocket::helix(legal, radius, self.passes.len()) {
            let orbit = entry.orbit.iter().copied().map(scaled).collect();
            self.clear(&orbit);
            let source = vec![ring(&entry.orbit)];
            self.entries.push(entry);
            self.grow(legal, blocked, Some(&source))?;
        } else {
            reason = AdaptiveGapReason::NoLegalHelix;
        }

        let remaining = intersect_64(&self.live, &reach, FillRule::NonZero);
        self.gaps.extend(
            pocket::components(&remaining)
                .iter()
                .filter(|part| area_paths(part) > significant)
                .map(|part| Gap::new(reason, part)),
        );
        Ok(())
    }

    fn touching(&self, legal: &Paths64) -> Paths64 {
        intersect_64(
            legal,
            &offset(&self.live, self.level.tool_radius, EndType::Polygon),
            FillRule::NonZero,
        )
    }

    fn clear(&mut self, path: &Path64) {
        let started = Instant::now();
        // Subtracting each swept disc from the initial stock is the
        // incremental complement of unioning it into cleared stock.
        self.live = difference_64(
            &self.live,
            &sweep(path, self.level.tool_radius),
            FillRule::NonZero,
        );
        self.timing.update += started.elapsed();
    }

    fn grow(
        &mut self,
        legal: &Paths64,
        blocked: &Paths64,
        entry: Option<&Paths64>,
    ) -> Result<(), String> {
        let reach = offset(legal, self.level.tool_radius, EndType::Polygon);
        let mut touching = self.touching(legal);
        let mut topology = Topology::new(&touching, &self.live, &reach);
        let mut fronts = if let Some(entry) = entry {
            let started = Instant::now();
            let field = Field::new(legal, entry, PITCH);
            self.record_solve(&field, false, started.elapsed());
            field.map(Front::new).into_iter().collect()
        } else {
            self.solve(&touching, legal, blocked, false)
        };
        let arrival = if entry.is_some() {
            Arrival::ClearedStart
        } else {
            Arrival::Adapter
        };
        let mut entry_advance = entry.map(|_| 0.0);
        let mut prefer_closed = entry.is_some();
        let mut rails = offset(legal, -WALL_MARGIN - 2.0 / GRID, EndType::Polygon);
        let interior = Region::indexed(&offset(
            legal,
            -self.level.tool_radius / 4.0,
            EndType::Polygon,
        ));
        for rail in &mut rails {
            rail.push(rail[0]);
            *rail = sampled(rail);
        }
        for _ in 0..MAX_BANDS {
            if touching.is_empty() {
                break;
            }
            let before = self.passes.len();
            let started = Instant::now();
            let wall_load = self.wall_band(&rails, false);
            self.timing.wall += started.elapsed();
            if !self.commit(wall_load, true, arrival) {
                if let (Some(entry), Some(advance)) = (entry, entry_advance) {
                    // A split first guide can start outside the entry's swept
                    // footprint. Prefer a whole ring with a cleared approach.
                    if advance == 0.0 {
                        self.advance_fronts(&mut fronts, legal, &rails, None, Arrival::ClosedRing)?;
                    }
                    entry_advance = None;
                    if before == self.passes.len() {
                        entry_advance = self
                            .advance(
                                legal,
                                &rails,
                                None,
                                advance..self.step,
                                None,
                                Arrival::ClosedRing,
                                |advance| {
                                    let mut offsets = offset(entry, advance, EndType::Polygon);
                                    for path in &mut offsets {
                                        path.push(path[0]);
                                    }
                                    offsets
                                },
                            )?
                            .map(|advance| advance.level)
                            .filter(|&next| next < self.step - SAG);
                    }
                } else if prefer_closed {
                    self.advance_fronts(&mut fronts, legal, &rails, None, Arrival::ClosedRing)?;
                    prefer_closed = before != self.passes.len();
                }
                if before == self.passes.len() {
                    self.advance_fronts(&mut fronts, legal, &rails, Some(&interior), arrival)?;
                }
                if before == self.passes.len() {
                    // Narrow parts of D can disappear in the wall inset.
                    // Offer the same level sets there under the normal load limits.
                    self.advance_fronts(&mut fronts, legal, &rails, None, arrival)?;
                }
            }
            if before == self.passes.len() {
                break;
            }
            let started = Instant::now();
            touching = self.touching(legal);
            let next = Topology::new(&touching, &self.live, &reach);
            self.timing.topology += started.elapsed();
            if topology != next {
                topology = next;
                fronts = self.solve(&touching, legal, blocked, true);
                prefer_closed = false;
            }
        }
        // A field can pinch before reaching the wall. Admit only the wall
        // stretches which already satisfy the same last-band bounds.
        let started = Instant::now();
        let last = self.wall_band(&rails, true);
        self.timing.wall += started.elapsed();
        self.commit(last, true, arrival);
        Ok(())
    }

    fn solve(
        &mut self,
        touching: &Paths64,
        legal: &Paths64,
        blocked: &Paths64,
        refresh: bool,
    ) -> Vec<Front> {
        let clear = difference_64(legal, touching, FillRule::NonZero);
        pocket::components(touching)
            .into_iter()
            .filter_map(|component| {
                if area_paths(&component) <= GRID.powi(2) * PITCH.powi(2) {
                    return None;
                }
                let started = Instant::now();
                let field = Field::mixed(&component, &clear, blocked, PITCH, |p| {
                    self.air_edge.sources(p)
                });
                self.record_solve(&field, refresh, started.elapsed());
                field.map(Front::new)
            })
            .collect()
    }

    fn record_solve(&mut self, field: &Option<Field>, refresh: bool, elapsed: Duration) {
        self.solves += 1;
        self.resolves += usize::from(refresh);
        self.timing.solve += elapsed;
        if refresh {
            self.timing.resolve += elapsed;
        }
        if self.timing.enabled {
            eprintln!(
                "field-solve level={} refresh={} cells={} ms={:.3}",
                self.level.level,
                refresh,
                field.as_ref().map_or(0, Field::cell_count),
                ms(elapsed),
            );
        }
    }

    fn wall_band(&self, rails: &Paths64, split: bool) -> Paths64 {
        let radius = self.level.tool_radius;
        let limit = self.limit();
        let thick = Region::indexed(&offset(
            &self.live,
            radius - 1.25 * self.step,
            EndType::Polygon,
        ));
        let gauge = Gauge::new(&self.live, radius);
        let mut paths = Vec::new();
        if !split
            && rails.iter().any(|rail| {
                rail.windows(2).any(|edge| {
                    thick.contains(midpoint(edge))
                        && gauge.midpoint_load(edge).angle() > self.minimum_load()
                })
            })
        {
            return paths;
        }
        for rail in rails {
            let probes = gauge.probes(rail);
            if !split
                && probes
                    .iter()
                    .any(|load| load.middle.angle() > self.minimum_load() && !load.climb(limit))
            {
                return Vec::new();
            }
            paths.extend(stretches(
                rail,
                &probes,
                self.minimum_load(),
                |edge, load| load.climb(limit) && !thick.contains(midpoint(edge)),
            ));
        }
        paths
    }

    fn advance_fronts(
        &mut self,
        fronts: &mut [Front],
        legal: &Paths64,
        rails: &Paths64,
        interior: Option<&Region>,
        arrival: Arrival,
    ) -> Result<(), String> {
        for front in fronts {
            if let Some(advance) = self.advance(
                legal,
                rails,
                interior,
                front.level..1.0,
                front.gap,
                arrival,
                |iso| front.field.contours(iso),
            )? {
                front.gap = Some(advance.gap);
                front.level = advance.level;
            }
        }
        Ok(())
    }

    fn advance(
        &mut self,
        legal: &Paths64,
        rails: &Paths64,
        interior: Option<&Region>,
        range: Range<f64>,
        previous_gap: Option<f64>,
        arrival: Arrival,
        contours: impl Fn(f64) -> Paths64,
    ) -> Result<Option<Advance>, String> {
        let (mut low, mut high) = (range.start, range.end);
        if low >= high - f64::EPSILON {
            return Ok(None);
        }
        let started = Instant::now();
        let mut extraction = Duration::ZERO;
        let radius = self.level.tool_radius;
        let gauge = Gauge::new(&self.live, radius);
        let aim = self.rough_aim(rails);
        let in_band =
            |edge: &[Point64]| interior.is_none_or(|region| region.contains(midpoint(edge)));
        let mut offers = Vec::new();
        let mut deferred = None;
        let mut productive = None;
        let warm = previous_gap.filter(|gap| *gap < high - low);
        let budget = if warm.is_some() {
            WARM_PROBES
        } else {
            COLD_PROBES
        };
        let mut iso = warm.map_or((low + high) * 0.5, |gap| low + gap);
        let mut capped = warm.is_none();
        for _ in 0..budget {
            self.timing.probes += 1;
            let mut loads = Vec::new();
            let mut pieces = Vec::new();
            let started = Instant::now();
            let contours = contours(iso);
            extraction += started.elapsed();
            for contour in contours {
                let mut contour = simplify_path(&contour, SAG * GRID / 2.0, false);
                remove_short_chords(&mut contour);
                if contour.len() < 2 {
                    continue;
                }
                for mut piece in clipped(&contour, legal)? {
                    remove_short_chords(&mut piece);
                    if piece.len() < 2 {
                        continue;
                    }
                    let path = sampled(&piece);
                    let middles = gauge.midpoints(&path);
                    loads.extend(path.windows(2).zip(&middles).filter_map(|(edge, load)| {
                        (in_band(edge)
                            && load.angle() > self.minimum_load()
                            && load.climb(f64::INFINITY))
                        .then_some(load.angle())
                    }));
                    pieces.push((path, middles));
                }
            }
            let p95 = percentile95(&mut loads);
            let limit = if p95 <= aim { self.limit() } else { aim };
            let mut paths = Vec::new();
            let mut loaded_paths = Vec::new();
            let mut removal = 0.0;
            for (path, middles) in pieces {
                let probes =
                    gauge.probes_with_midpoints(&path, &middles, self.minimum_load(), limit);
                removal += path
                    .windows(2)
                    .zip(&probes)
                    .filter_map(|(edge, probe)| {
                        let angle = probe.middle.angle();
                        (angle > self.minimum_load() && probe.climb(limit) && in_band(edge)).then(
                            || distance(mm(edge[0]), mm(edge[1])) * radius * (1.0 - angle.cos()),
                        )
                    })
                    .sum::<f64>();
                paths.extend(stretches(
                    &path,
                    &probes,
                    self.minimum_load(),
                    |edge, probe| probe.climb(limit) && in_band(edge),
                ));
                if arrival == Arrival::Adapter {
                    loaded_paths.extend(stretches(&path, &probes, 0.75 * aim, |edge, probe| {
                        probe.climb(limit) && in_band(edge)
                    }));
                }
            }
            if arrival == Arrival::ClosedRing {
                paths.retain(|path| path.first() == path.last());
            } else {
                self.defer_joinable(&mut paths);
            }
            let has_paths = !paths.is_empty();
            self.defer_joinable(&mut loaded_paths);
            let loaded_length: f64 = loaded_paths.iter().map(pocket::length).sum();
            if loaded_length >= 2.0 * radius
                && productive
                    .as_ref()
                    .is_none_or(|&(_, _, best)| loaded_length > best)
            {
                productive = Some((iso, loaded_paths, loaded_length));
            }
            if p95 <= aim {
                low = iso;
                if has_paths {
                    offers.push((iso, paths, removal));
                    if p95 >= 0.92 * aim {
                        break;
                    }
                }
            } else {
                high = iso;
                capped = true;
                if has_paths && deferred.as_ref().is_none_or(|&(_, _, best)| removal > best) {
                    deferred = Some((iso, paths, removal));
                }
            }
            let next = if capped {
                (low + high) * 0.5
            } else {
                (range.start + 2.0 * (iso - range.start)).min((low + high) * 0.5)
            };
            if next == iso {
                break;
            }
            iso = next;
        }
        self.timing.extraction += extraction;
        self.timing.bisection += started.elapsed().saturating_sub(extraction);
        // A small fast-moving sector can set the spacing for an entire
        // front. When a substantial stretch can cut close to aim, clear it
        // first and let the rest of the front build a useful radial band.
        if let Some((iso, paths, length)) = productive {
            let full_length: f64 = offers
                .last()
                .iter()
                .flat_map(|(_, paths, _)| paths)
                .map(pocket::length)
                .sum();
            if length >= 0.45 * full_length
                && length < 0.95 * full_length
                && self.commit(paths, false, arrival)
            {
                if let Some(metrics) = &mut self.metrics {
                    metrics.bands += 1;
                }
                return Ok(Some(Advance {
                    level: range.start,
                    gap: iso - range.start,
                }));
            }
        }
        for (iso, paths) in offers
            .into_iter()
            .rev()
            .chain(deferred)
            .map(|(iso, paths, _)| (iso, paths))
        {
            if self.commit(paths, false, arrival) {
                if let Some(metrics) = &mut self.metrics {
                    metrics.bands += 1;
                }
                return Ok(Some(Advance {
                    level: iso,
                    gap: iso - range.start,
                }));
            }
        }
        Ok(None)
    }

    fn defer_joinable(&self, paths: &mut Paths64) {
        let diameter = 2.0 * self.level.tool_radius;
        let candidates: Vec<_> = paths
            .iter()
            .map(|path| {
                (
                    path.first() == path.last(),
                    pocket::length(path),
                    [mm(path[0]), mm(*path.last().unwrap())],
                )
            })
            .collect();
        let mut index = 0;
        paths.retain(|_| {
            let i = index;
            index += 1;
            let (closed, length, endpoints) = candidates[i];
            closed
                || length >= diameter
                || !candidates
                    .iter()
                    .enumerate()
                    .any(|(j, &(closed, other, neighbours))| {
                        j != i
                            && (closed || other > length || (other == length && j < i))
                            && endpoints.iter().any(|&end| {
                                neighbours.iter().any(|&start| {
                                    distance(end, start) <= diameter
                                        && self.domain.legal(end, start)
                                })
                            })
                    })
        });
    }

    fn minimum_load(&self) -> f64 {
        self.level.max_engagement_rad * 0.25
    }

    fn limit(&self) -> f64 {
        self.level.max_engagement_rad * 1.25
    }

    fn rough_aim(&self, rails: &Paths64) -> f64 {
        let radius = self.level.tool_radius;
        let aim_at = |width: f64| (1.0 - width / radius).clamp(-1.0, 1.0).acos();
        let fits = |width| {
            let remaining = Region::indexed(&offset(&self.live, radius - width, EndType::Polygon));
            rails
                .iter()
                .all(|rail| rail.iter().all(|&point| !remaining.contains(mm(point))))
        };
        let mut low = 1.25 * self.step;
        let mut high = 2.0 * self.step;
        if low < high && fits(high) {
            for _ in 0..5 {
                let middle = (low + high) * 0.5;
                if fits(middle) {
                    high = middle;
                } else {
                    low = middle;
                }
            }
            let half = (high + low) * 0.25;
            if half >= radius / 4.0 {
                return self.level.max_engagement_rad.min(aim_at(half));
            }
        }
        self.level.max_engagement_rad.min(aim_at(self.step))
    }

    fn commit(&mut self, mut paths: Paths64, wall: bool, arrival: Arrival) -> bool {
        let before = self.passes.len();
        let radius = self.level.tool_radius;
        self.defer_joinable(&mut paths);
        while !paths.is_empty() {
            let position = self
                .entries
                .last()
                .filter(|entry| entry.before_pass == self.passes.len())
                .map(|entry| entry.orbit[0])
                .or_else(|| self.passes.last()?.points.last().copied());
            if let Some(position) = position {
                for path in &mut paths {
                    if path.first() == path.last() {
                        path.pop();
                        let seam = nearest(path, position);
                        path.rotate_left(seam);
                        path.push(path[0]);
                    }
                }
                paths.sort_by(|a, b| {
                    distance(mm(a[0]), position).total_cmp(&distance(mm(b[0]), position))
                });
            }
            let source = paths.remove(0);
            let mut path = ramer_douglas_peucker(&source, SAG * GRID);
            remove_short_chords(&mut path);
            if path.len() < 2 {
                continue;
            }
            let gauge = Gauge::new(&self.live, radius);
            let fits = |path: &Path64| {
                path.len() > 1
                    && gauge.fits(path, self.limit())
                    && path
                        .windows(2)
                        .all(|edge| self.domain.legal(mm(edge[0]), mm(edge[1])))
            };
            if !fits(&path) {
                path = source;
                remove_short_chords(&mut path);
                if !fits(&path) {
                    continue;
                }
            }
            // An open contour can bend back toward a source/wall junction.
            // Leave along the tangent when that chord reaches air at target load.
            if !wall && path.first() != path.last() {
                self.run_out_to_air(&mut path, &gauge);
            }
            // Earlier stretches of the same band may have removed an end of
            // this one. Trim against current stock before authoring the lead.
            let path_samples = sampled(&path);
            let probes = gauge.probes(&path_samples);
            let stretches = stretches(&path_samples, &probes, self.minimum_load(), |_, probe| {
                probe.climb(self.limit())
            });
            if stretches.len() != 1 {
                // Revisit split pieces against the updated stock in path order.
                paths.extend(stretches);
                self.defer_joinable(&mut paths);
                continue;
            }
            let contact = &stretches[0];
            if contact.first() != path.first() || contact.last() != path.last() {
                path = ramer_douglas_peucker(contact, SAG * GRID);
                remove_short_chords(&mut path);
                if !fits(&path) {
                    path = contact.clone();
                    remove_short_chords(&mut path);
                    if !fits(&path) {
                        continue;
                    }
                }
            }
            if arrival == Arrival::ClosedRing && !wall && path.first() != path.last() {
                continue;
            }
            let open = path.first() != path.last();
            let approach = if self.nearby_clear_start(mm(path[0]), position) {
                0
            } else if open && self.extend_air(&mut path, &gauge, true) {
                1
            } else {
                match self.lead_from_clear(&mut path, &gauge) {
                    Some(chords) => chords,
                    None if arrival != Arrival::Adapter => continue,
                    None => 0,
                }
            };
            let cut_end = path.len();
            if open && !self.extend_air(&mut path, &gauge, false) {
                self.depart_into_clear(&mut path);
            }
            let Some(exit) = retreat_floor_exit(&mut path, self.posted, radius) else {
                continue;
            };
            let departure = path.len().saturating_sub(cut_end);
            let cut_end = cut_end.min(path.len());
            if cut_end < 2 + approach {
                continue;
            }
            let mut points: Vec<_> = path.iter().copied().map(mm).collect();
            *points.last_mut().unwrap() = exit;
            if let Some(metrics) = &mut self.metrics {
                let started = Instant::now();
                let cut = sampled(&path[approach..cut_end].to_vec());
                for (edge, probe) in cut.windows(2).zip(gauge.probes(&cut)) {
                    metrics.loads.push((
                        probe.middle.angle().to_degrees(),
                        distance(mm(edge[0]), mm(edge[1])),
                    ));
                }
                metrics.rings += usize::from(!wall);
                self.timing.cut_metrics += started.elapsed();
            }
            self.clear(&path);
            self.passes.push(Pass {
                points,
                wall,
                cleanup: false,
                approach_chords: approach,
                departure_chords: departure,
                air_exit: None,
                pocket_shortcut: true,
            });
        }
        self.passes.len() != before
    }

    fn nearby_clear_start(&self, start: Point, previous: Option<Point>) -> bool {
        let radius = self.level.tool_radius;
        previous.is_some_and(|previous| {
            distance(previous, start) <= 4.0 * radius
                && self.domain.legal(previous, start)
                && intersect_64(
                    &self.live,
                    &sweep(&vec![scaled(previous), scaled(start)], radius + LINK_MARGIN),
                    FillRule::NonZero,
                )
                .is_empty()
        })
    }

    /// Shape a lead from the cleared side of the contour. The adapter still
    /// has to certify the transfer to its starting station.
    fn lead_from_clear(&self, path: &mut Path64, gauge: &Gauge) -> Option<usize> {
        let radius = self.level.tool_radius;
        if !self.outside_air.contains(mm(path[0])) {
            return Some(0);
        }
        let touching = Region::indexed(&offset(&self.live, radius + 8.0 * SAG, EndType::Polygon));
        if !touching.contains(mm(path[0])) {
            return Some(0);
        }
        let closed = path.first() == path.last();
        let stations = path.len() - 1;
        let seams = if closed { stations } else { 1 };
        let valid = |lead: &Path64| {
            lead.len() > 1
                && !touching.contains(mm(lead[0]))
                && gauge.fits(lead, self.limit())
                && lead
                    .windows(2)
                    .all(|edge| self.domain.legal(mm(edge[0]), mm(edge[1])))
        };
        for seam in (0..seams).step_by((seams / 12).max(1)) {
            let start = mm(path[seam]);
            let heading = direction(start, mm(path[seam + 1]));
            for span in [0.5 * radius, radius, 1.5 * radius, 2.0 * radius] {
                for setback in [self.step + 8.0 * SAG, 1.5 * self.step + 8.0 * SAG] {
                    let retreat = |fraction: f64| {
                        let t = fraction.min(1.0);
                        setback * t * t * (3.0 - 2.0 * t)
                    };
                    let mut lead = vec![path[seam]];
                    if closed {
                        let mut travelled = 0.0;
                        for back in 1..stations {
                            let index = (seam + stations - back) % stations;
                            let point = mm(path[index]);
                            let next = mm(path[(index + 1) % stations]);
                            let prev = mm(path[(index + stations - 1) % stations]);
                            travelled += distance(point, next);
                            let lead_point =
                                shifted(point, direction(prev, next), retreat(travelled / span));
                            lead.push(scaled(lead_point));
                            if !touching.contains(lead_point) || travelled >= span {
                                break;
                            }
                        }
                    } else {
                        let count = (span / SAMPLE).ceil() as usize;
                        lead.extend((1..=count).map(|i| {
                            let t = i as f64 / count as f64;
                            let centre =
                                std::array::from_fn(|axis| start[axis] - t * span * heading[axis]);
                            scaled(shifted(centre, heading, retreat(t)))
                        }));
                    }
                    lead.reverse();
                    remove_short_chords(&mut lead);
                    if valid(&lead) {
                        let chords = lead.len() - 1;
                        if closed {
                            path.pop();
                            path.rotate_left(seam);
                            path.push(path[0]);
                        }
                        path.splice(..1, lead);
                        return Some(chords);
                    }
                }
            }
        }
        None
    }

    /// Follow the terminal tangent, easing toward the cleared side. Check
    /// the proposed lead against stock after the cut, with the same climb
    /// and engagement bounds. The adapter certifies the resulting exit.
    fn depart_into_clear(&self, path: &mut Path64) {
        let radius = self.level.tool_radius;
        let &[previous, end] = path.last_chunk::<2>().expect("cut has a chord");
        let end = mm(end);
        let heading = direction(mm(previous), end);
        let remaining = difference_64(&self.live, &sweep(path, radius), FillRule::NonZero);
        let touching = Region::indexed(&offset(&remaining, radius + 8.0 * SAG, EndType::Polygon));
        if !touching.contains(end) {
            return;
        }
        let gauge = Gauge::new(&remaining, radius);
        for span in [radius / 2.0, radius, 2.0 * radius] {
            let count = (span / SAMPLE).ceil() as usize;
            let mut lead = vec![scaled(end)];
            for i in 1..=count {
                let t = i as f64 / count as f64;
                let forward = std::array::from_fn(|axis| end[axis] + t * span * heading[axis]);
                let setback = self.step * t * t * (3.0 - 2.0 * t);
                let point = shifted(forward, heading, setback);
                if !self.domain.legal(mm(*lead.last().unwrap()), point) {
                    break;
                }
                lead.push(scaled(point));
                if !touching.contains(point) {
                    if gauge.fits(&lead, self.limit()) {
                        path.extend(lead.into_iter().skip(1));
                        return;
                    }
                    break;
                }
            }
        }
    }

    fn run_out_to_air(&self, path: &mut Path64, gauge: &Gauge) {
        let radius = self.level.tool_radius;
        let aim = (1.0 - self.step / radius)
            .clamp(-1.0, 1.0)
            .acos()
            .min(self.level.max_engagement_rad);
        let mut stations = sampled(path);
        let mut changed = false;
        for start in [false, true] {
            if start {
                stations.reverse();
            }
            let end = mm(*stations.last().unwrap());
            let mut travelled = 0.0;
            for i in (1..stations.len() - 1).rev() {
                let station = mm(stations[i]);
                travelled += distance(station, mm(stations[i + 1]));
                if travelled > 2.0 * radius {
                    break;
                }
                let heading = direction(mm(stations[i - 1]), station);
                let Some(air) = self.air_station(station, heading) else {
                    continue;
                };
                if near_segment(end, station, mm(air)) <= PITCH
                    || !self.domain.legal(station, mm(air))
                {
                    continue;
                }
                let mut chord = vec![stations[i], air];
                if start {
                    chord.reverse();
                }
                if gauge.fits(&chord, aim) {
                    stations.truncate(i + 1);
                    stations.push(air);
                    changed = true;
                    break;
                }
            }
            if start {
                stations.reverse();
            }
        }
        if !changed {
            return;
        }
        let mut candidate = simplify_path(&stations, SAG * GRID / 2.0, false);
        remove_short_chords(&mut candidate);
        if candidate.len() >= 2
            && gauge.fits(&candidate, self.limit())
            && candidate
                .windows(2)
                .all(|edge| self.domain.legal(mm(edge[0]), mm(edge[1])))
        {
            *path = candidate;
        }
    }

    fn air_station(&self, a: Point, outward: Point) -> Option<Point64> {
        let length = 2.0 * self.level.tool_radius;
        let at = |d| std::array::from_fn(|i| a[i] + d * outward[i]);
        if !self.outside_air.contains(a) || self.outside_air.contains(at(length)) {
            return None;
        }
        let (mut lo, mut hi) = (0.0, length);
        while hi - lo > SAG {
            let mid = (lo + hi) * 0.5;
            if self.outside_air.contains(at(mid)) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        Some(scaled(at(hi + LINK_MARGIN)))
    }

    fn extend_air(&self, path: &mut Path64, gauge: &Gauge, start: bool) -> bool {
        let [a, b] = if start {
            [mm(path[0]), mm(path[1])]
        } else {
            [mm(path[path.len() - 1]), mm(path[path.len() - 2])]
        };
        let Some(p) = self.air_station(a, direction(b, a)) else {
            return false;
        };
        let ends = if start {
            [p, scaled(a)]
        } else {
            [scaled(a), p]
        };
        if !self.domain.legal(mm(ends[0]), mm(ends[1])) || !gauge.fits(&ends.to_vec(), self.limit())
        {
            return false;
        }
        if start {
            path.insert(0, p);
        } else {
            path.push(p);
        }
        true
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Arrival {
    Adapter,
    ClearedStart,
    ClosedRing,
}

struct Front {
    field: Field,
    level: f64,
    gap: Option<f64>,
}

impl Front {
    fn new(field: Field) -> Self {
        Self {
            field,
            level: 0.0,
            gap: None,
        }
    }
}

struct Advance {
    level: f64,
    gap: f64,
}

#[derive(PartialEq, Eq)]
struct Topology {
    touching: Vec<usize>,
    stock: Vec<usize>,
}

impl Topology {
    fn new(touching: &Paths64, live: &Paths64, reach: &Paths64) -> Self {
        let rooms = |paths: &Paths64| {
            let minimum = (GRID * PITCH).powi(2);
            let mut holes: Vec<_> = pocket::components(paths)
                .iter()
                .filter(|component| area_paths(component) > minimum)
                .map(|part| {
                    part[1..]
                        .iter()
                        .filter(|hole| area(hole).abs() > minimum)
                        .count()
                })
                .collect();
            holes.sort_unstable();
            holes
        };
        Self {
            touching: rooms(touching),
            stock: rooms(&intersect_64(live, reach, FillRule::NonZero)),
        }
    }
}

/// An air edge that faces a wall supplies the advancing front. If its inward
/// normal leaves the stock again before meeting a wall, the edge serves as
/// an open end of that front and reflects the field instead.
struct AirEdge {
    contact: Region,
    perimeter: Vec<[Point; 2]>,
    walls: Vec<[Point; 2]>,
}

impl AirEdge {
    fn new(contact: &Paths64, blocked: &Paths64) -> Self {
        let edges = |polygons: &Paths64| {
            polygons
                .iter()
                .flat_map(|path| path.iter().zip(path.iter().cycle().skip(1)))
                .filter(|(a, b)| a != b)
                .map(|(&a, &b)| [mm(a), mm(b)])
                .collect()
        };
        Self {
            contact: Region::indexed(contact),
            perimeter: edges(contact),
            walls: edges(blocked),
        }
    }

    fn sources(&self, p: Point) -> bool {
        if self.contact.contains(p) {
            // This boundary moved into the blank as the cutter swept it.
            return true;
        }
        let Some(&[a, b]) = self
            .perimeter
            .iter()
            .min_by(|&&[a, b], &&[c, d]| near_segment(p, a, b).total_cmp(&near_segment(p, c, d)))
        else {
            return false;
        };
        let tangent = direction(a, b);
        let normal = [-tangent[1], tangent[0]];
        let station = mix(
            a,
            b,
            (dot(sub(p, a), tangent) / distance(a, b)).clamp(0.0, 1.0),
        );
        self.walls.iter().any(|&[a, b]| {
            let lateral = [dot(sub(a, station), tangent), dot(sub(b, station), tangent)];
            let span = lateral[1] - lateral[0];
            if span.abs() <= 1e-9 {
                return false;
            }
            let fraction = -lateral[0] / span;
            if !(0.0..=1.0).contains(&fraction) {
                return false;
            }
            let hit = mix(a, b, fraction);
            dot(sub(hit, station), normal) > SAG && self.contact.contains(hit)
        })
    }
}

fn nearest(path: &Path64, position: Point) -> usize {
    path.iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| {
            distance(mm(**a), position).total_cmp(&distance(mm(**b), position))
        })
        .map_or(0, |(index, _)| index)
}

fn midpoint(edge: &[Point64]) -> Point {
    mix(mm(edge[0]), mm(edge[1]), 0.5)
}

fn percentile95(loads: &mut [f64]) -> f64 {
    if loads.is_empty() {
        return 0.0;
    }
    let index = (95 * loads.len()).div_ceil(100) - 1;
    *loads.select_nth_unstable_by(index, f64::total_cmp).1
}

fn clipped(contour: &Path64, legal: &Paths64) -> Result<Paths64, String> {
    let mut pieces = clip_open(contour, legal)?;
    if contour.first() == contour.last()
        && let Some(end) = pieces
            .iter()
            .position(|path| path.last() == contour.first())
        && let Some(start) = pieces
            .iter()
            .position(|path| path.first() == contour.first())
        && end != start
    {
        let tail = pieces.remove(start);
        let end = if end > start { end - 1 } else { end };
        pieces[end].extend(tail.into_iter().skip(1));
    }
    Ok(pieces)
}

fn stretches(
    path: &Path64,
    loads: &[Probe],
    minimum: f64,
    allowed: impl Fn(&[Point64], Probe) -> bool,
) -> Paths64 {
    let active = |i: usize, engaged| {
        let load = loads[i];
        let threshold = if engaged { 0.85 * minimum } else { minimum };
        load.middle.angle() > threshold && allowed(&path[i..=i + 1], load)
    };
    let mut result: Paths64 = Vec::new();
    let mut first = 0;
    let mut engaged = false;
    for i in 0..loads.len() {
        match (engaged, active(i, engaged)) {
            (false, true) => {
                first = i;
                engaged = true;
            }
            (true, false) => {
                result.push(path[first..=i].to_vec());
                engaged = false;
            }
            _ => {}
        }
    }
    if engaged {
        result.push(path[first..].to_vec());
    }
    if path.first() == path.last()
        && result.len() > 1
        && result[0].first() == path.first()
        && result.last().and_then(|path| path.last()) == path.last()
    {
        let head = result.remove(0);
        result.last_mut().unwrap().extend(head.into_iter().skip(1));
    }
    result
}
