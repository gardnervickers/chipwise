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
        // The offset core is the default; "field" selects the solved field.
        offset_mode: std::env::var(PolygonFlow::FLOW_CORE_ENV).as_deref() != Ok("field"),
        offset_gap: None,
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
            "field-time level={} total_ms={:.3} solve_ms={:.3} resolve_ms={:.3} extraction_ms={:.3} bisection_ms={:.3} update_ms={:.3} probes={} wall_ms={:.3} topology_ms={:.3} cut_metrics_ms={:.3} commit_ms={:.3} leads_ms={:.3}",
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
            ms(core.timing.commit),
            ms(core.timing.leads),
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
    commit: Duration,
    leads: Duration,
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
            commit: Duration::ZERO,
            leads: Duration::ZERO,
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
    /// Advance by offsets of the cleared region instead of field level sets.
    offset_mode: bool,
    offset_gap: Option<f64>,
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
        // Centres in regions or necks narrower than the minimum clearing
        // width are not planned; the stock only they reach is reported.
        let narrow = if self.offset_mode {
            let clearing = OFFSET_MIN_CLEARING * radius;
            let opened = intersect_64(
                &offset(
                    &offset(legal, -clearing, EndType::Polygon),
                    clearing,
                    EndType::Polygon,
                ),
                legal,
                FillRule::NonZero,
            );
            let pinched = difference_64(legal, &opened, FillRule::NonZero);
            (area_paths(&pinched) > significant).then(|| (opened, pinched))
        } else {
            None
        };
        if let Some((opened, pinched)) = narrow {
            let wide_reach = offset(&opened, radius, EndType::Polygon);
            if area_paths(&opened) > significant {
                self.component_within(&opened, blocked)?;
            }
            let remaining = intersect_64(&self.live, &reach, FillRule::NonZero);
            let only_narrow = difference_64(
                &intersect_64(
                    &remaining,
                    &offset(&pinched, radius, EndType::Polygon),
                    FillRule::NonZero,
                ),
                &wide_reach,
                FillRule::NonZero,
            );
            self.gaps.extend(
                pocket::components(&only_narrow)
                    .iter()
                    .filter(|part| area_paths(part) > significant)
                    .map(|part| {
                        Gap::new(AdaptiveGapReason::NarrowerThanMinimumClearingWidth, part)
                    }),
            );
            return Ok(());
        }
        self.component_within(legal, blocked)
    }

    fn component_within(&mut self, legal: &Paths64, blocked: &Paths64) -> Result<(), String> {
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
        self.offset_gap = None;
        let mut fronts = if self.offset_mode {
            Vec::new()
        } else if let Some(entry) = entry {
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
        if self.offset_mode {
            return Vec::new();
        }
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
        if self.offset_mode {
            return self.advance_offsets(legal, rails, interior, arrival);
        }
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

    /// The next pass is the boundary of the centres whose cutter still bites
    /// the stock at a radial depth, clipped to the wall rails so the same
    /// loop continues along the wall wherever the front reaches it. Air
    /// outside the blank and every cut already made count as cleared.
    fn advance_offsets(
        &mut self,
        legal: &Paths64,
        rails: &Paths64,
        interior: Option<&Region>,
        arrival: Arrival,
    ) -> Result<(), String> {
        let radius = self.level.tool_radius;
        let inside = offset(legal, -WALL_MARGIN - 2.0 / GRID, EndType::Polygon);
        let live = self.live.clone();
        let smooth = OFFSET_SMOOTHING * self.step;
        let walled = difference_64(
            &offset(&live, radius - OFFSET_SKIM, EndType::Polygon),
            &inside,
            FillRule::NonZero,
        );
        if std::env::var_os("CHIPWISE_CAM_OFFSET_DEBUG").is_some() {
            let probe = offset_rings(&live, &walled, radius, 0.3 * radius, smooth);
            let bbox = |paths: &Paths64| {
                let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
                for p in paths.iter().flatten() {
                    let q = mm(*p);
                    b = [b[0].min(q[0]), b[1].min(q[1]), b[2].max(q[0]), b[3].max(q[1])];
                }
                b
            };
            eprintln!(
                "offset-state level={} live_mm2={:.1} live_bbox={:?} legal_mm2={:.1} legal_bbox={:?} inside_mm2={:.1} rings={} ring_bbox={:?} passes={}",
                self.level.level,
                area_paths(&live) / GRID / GRID,
                bbox(&live),
                area_paths(legal) / GRID / GRID,
                bbox(legal),
                area_paths(&inside) / GRID / GRID,
                probe.len(),
                bbox(&probe),
                self.passes.len(),
            );
            if let Some(dump) = std::env::var_os("CHIPWISE_CAM_OFFSET_DUMP") {
                use std::io::Write;
                let mm_paths = |paths: &Paths64| -> Vec<Vec<[f64; 2]>> {
                    paths.iter().map(|p| p.iter().map(|q| mm(*q)).collect()).collect()
                };
                let line = format!(
                    "{{\"level\":{},\"passes\":{},\"live\":{:?},\"legal\":{:?},\"inside\":{:?},\"rings\":{:?}}}\n",
                    self.level.level,
                    self.passes.len(),
                    mm_paths(&live),
                    mm_paths(legal),
                    mm_paths(&inside),
                    mm_paths(&probe),
                );
                if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(dump) {
                    let _ = file.write_all(line.as_bytes());
                }
            }
        }
        if let Some(advance) = self.advance(
            legal,
            rails,
            interior,
            0.0..1.0,
            self.offset_gap,
            arrival,
            |iso| offset_rings(&live, &walled, radius, iso * radius, smooth),
        )? {
            self.offset_gap = Some(advance.gap);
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
                        (in_band(edge) && load.angle() > self.minimum_load())
                            .then_some(load.angle())
                    }));
                    pieces.push((path, middles));
                }
            }
            let p95 = percentile95(&mut loads);
            let limit = if p95 <= aim { self.limit() } else { aim };
            let mut paths = Vec::new();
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
                let allowed = |edge: &[Point64], probe: Probe| probe.climb(limit) && in_band(edge);
                let found = if self.offset_mode {
                    bridged_stretches(&path, &probes, self.minimum_load(), limit, OFFSET_BRIDGE * radius, allowed)
                } else {
                    stretches(&path, &probes, self.minimum_load(), allowed)
                };
                if found.len() > 1 && std::env::var_os("CHIPWISE_CAM_OFFSET_DEBUG").is_some() {
                    let minimum = self.minimum_load();
                    let mut prev = None;
                    let mut notes = String::new();
                    for (i, probe) in probes.iter().enumerate() {
                        let state = if probe.middle.angle() <= minimum {
                            "light"
                        } else if !probe.climb(limit) {
                            if probe.middle.angle() > limit { "heavy" } else { "conventional" }
                        } else {
                            "ok"
                        };
                        if prev != Some(state) {
                            let at = mm(path[i]);
                            notes += &format!(" {state}@[{:.1},{:.1}]({:.0})", at[0], at[1], probe.middle.angle().to_degrees());
                            prev = Some(state);
                        }
                    }
                    eprintln!("offset-band-split level={} iso={iso:.3} pieces={}{notes}", self.level.level, found.len());
                }
                paths.extend(found);
            }
            if arrival == Arrival::ClosedRing {
                paths.retain(|path| path.first() == path.last());
            } else {
                self.defer_joinable(&mut paths);
            }
            let has_paths = !paths.is_empty();
            if std::env::var_os("CHIPWISE_CAM_OFFSET_DEBUG").is_some() {
                eprintln!(
                    "offset-probe level={} iso={iso:.4} p95_deg={:.2} aim_deg={:.2} loads={} paths={} removal={removal:.3}",
                    self.level.level,
                    p95.to_degrees(),
                    aim.to_degrees(),
                    loads.len(),
                    paths.len(),
                );
            }
            if p95 <= aim {
                low = iso;
                if has_paths {
                    offers.push((iso, paths, removal));
                    if offers.len() >= 2 && p95 >= 0.92 * aim {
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
        for (iso, paths) in offers
            .into_iter()
            .rev()
            .chain(deferred)
            .map(|(iso, paths, _)| (iso, paths))
        {
            let committing = Instant::now();
            let committed = self.commit(paths, false, arrival);
            self.timing.commit += committing.elapsed();
            if committed {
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
        let neighbours: Vec<_> = paths
            .iter()
            .filter(|path| path.first() == path.last() || pocket::length(path) >= diameter)
            .flat_map(|path| [mm(path[0]), mm(*path.last().unwrap())])
            .collect();
        paths.retain(|path| {
            path.first() == path.last()
                || pocket::length(path) >= diameter
                || ![mm(path[0]), mm(*path.last().unwrap())].iter().any(|&end| {
                    neighbours.iter().any(|&start| {
                        distance(end, start) <= self.step && self.domain.legal(end, start)
                    })
                })
        });
    }

    fn minimum_load(&self) -> f64 {
        // Offset rings keep their light stretches so a ring stays one pass.
        let fraction = if self.offset_mode { 0.05 } else { 0.25 };
        self.level.max_engagement_rad * fraction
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
            let mut path = simplify_cut(&source);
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
            let stretches = if self.offset_mode {
                bridged_stretches(
                    &path_samples,
                    &probes,
                    self.minimum_load(),
                    self.limit(),
                    OFFSET_BRIDGE * radius,
                    |_, probe| probe.climb(self.limit()),
                )
            } else {
                stretches(&path_samples, &probes, self.minimum_load(), |_, probe| {
                    probe.climb(self.limit())
                })
            };
            if stretches.len() != 1 && std::env::var_os("CHIPWISE_CAM_OFFSET_DEBUG").is_some() {
                let limit = self.limit();
                let minimum = self.minimum_load();
                let mut prev = None;
                let mut notes = String::new();
                for (i, probe) in probes.iter().enumerate() {
                    let state = if probe.middle.angle() <= minimum {
                        "light"
                    } else if !probe.climb(limit) {
                        "unclimb"
                    } else {
                        "ok"
                    };
                    if prev != Some(state) {
                        let at = mm(path_samples[i]);
                        notes += &format!(" {i}:{state}@[{:.1},{:.1}]({:.0}deg)", at[0], at[1], probe.middle.angle().to_degrees());
                        prev = Some(state);
                    }
                }
                eprintln!("offset-split level={} pieces={}{notes}", self.level.level, stretches.len());
            }
            if stretches.len() != 1 {
                // Revisit split pieces against the updated stock in path order.
                paths.extend(stretches);
                self.defer_joinable(&mut paths);
                continue;
            }
            let contact = &stretches[0];
            if contact.first() != path.first() || contact.last() != path.last() {
                path = simplify_cut(contact);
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
            let leading = Instant::now();
            let approach = if self.nearby_clear_start(mm(path[0]), position) {
                0
            } else if self.offset_mode && self.starts_clear(&path) {
                0
            } else if self.offset_mode
                && let Some(chords) = self.trimmed_lead(&mut path, &gauge)
            {
                chords
            } else if open && self.extend_air(&mut path, &gauge, true) {
                1
            } else {
                match self.lead_from_clear(&mut path, &gauge) {
                    // Offset passes only claim stock they can enter. An
                    // unreachable band stays live, and the next front is
                    // derived from what was actually cut.
                    Some(0) | None if self.offset_mode => continue,
                    Some(chords) => chords,
                    None if arrival != Arrival::Adapter => continue,
                    None => 0,
                }
            };
            let cut_end = path.len();
            let ends_clear = self.offset_mode && {
                let end = vec![path[path.len() - 1]; 2];
                intersect_64(
                    &self.stock_near_end(&path),
                    &sweep(&end, radius + LINK_MARGIN),
                    FillRule::NonZero,
                )
                .is_empty()
            };
            if open
                && !ends_clear
                && !self.extend_air(&mut path, &gauge, false)
                && !(self.offset_mode && self.normal_lead(&mut path, &gauge, false, None))
            {
                self.depart_into_clear(&mut path);
            }
            self.timing.leads += leading.elapsed();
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
            if std::env::var_os("CHIPWISE_CAM_OFFSET_DEBUG").is_some() {
                let length: f64 = points.windows(2).map(|w| distance(w[0], w[1])).sum();
                eprintln!(
                    "offset-pass level={} n={} wall={wall} approach={approach} departure={departure} points={} length={length:.2} from={:?} to={:?}",
                    self.level.level,
                    self.passes.len(),
                    points.len(),
                    points[0],
                    points[points.len() - 1],
                );
                if let Some(dump) = std::env::var_os("CHIPWISE_CAM_OFFSET_DUMP") {
                    use std::io::Write;
                    let line = format!(
                        "{{\"pass\":{},\"level\":{},\"approach\":{approach},\"departure\":{departure},\"points\":{:?}}}\n",
                        self.passes.len(),
                        self.level.level,
                        points,
                    );
                    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(dump) {
                        let _ = file.write_all(line.as_bytes());
                    }
                }
            }
            let before_area = self.offset_mode.then(|| area_paths(&self.live));
            self.clear(&path);
            // A pass that removes nothing would be offered again unchanged.
            if let Some(before_area) = before_area
                && before_area - area_paths(&self.live) < OFFSET_MIN_REMOVAL * GRID * GRID
            {
                continue;
            }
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

    /// Enter or leave on an arc tangent to the pass from its cleared side
    /// (the left of a climb cut), so the bite builds up to the pass load
    /// instead of arriving across the band.
    fn normal_lead(
        &self,
        path: &mut Path64,
        gauge: &Gauge,
        start: bool,
        entry_touching: Option<&Region>,
    ) -> bool {
        let radius = self.level.tool_radius;
        if path.len() < 2 {
            return false;
        }
        let (station, heading) = if start {
            (mm(path[0]), direction(mm(path[0]), mm(path[1])))
        } else {
            let n = path.len();
            (mm(path[n - 1]), direction(mm(path[n - 2]), mm(path[n - 1])))
        };
        let normal = [-heading[1], heading[0]];
        let stock = if start {
            Paths64::new()
        } else {
            self.stock_near_end(path)
        };
        // The adapter links to the lead's far end, so that end keeps the
        // link clearance from the stock.
        let owned;
        let touching = match entry_touching {
            Some(touching) if start => touching,
            _ => {
                let stock = if start { &self.live } else { &stock };
                owned = Region::indexed(&offset(stock, radius + LINK_MARGIN, EndType::Polygon));
                &owned
            }
        };
        let exit_gauge;
        let gauge = if start {
            gauge
        } else {
            exit_gauge = Gauge::new(&stock, radius);
            &exit_gauge
        };
        // Along the pass: backwards for an entry, forwards for an exit.
        let along = if start { -1.0 } else { 1.0 };
        let mut why = String::new();
        for scale in [2.0, 1.5, 1.0, 0.75, 0.6, 0.5, 0.4, 0.3] {
            let bend = scale * radius;
            let arc = |angle: f64| -> Point {
                let (sin, cos) = angle.sin_cos();
                std::array::from_fn(|i| {
                    station[i] + bend * (1.0 - cos) * normal[i] + along * bend * sin * heading[i]
                })
            };
            let steps = ((bend * std::f64::consts::FRAC_PI_2) / SAMPLE).ceil().max(8.0) as usize;
            let mut lead = vec![station];
            let mut clear = false;
            for k in 1..=steps {
                let p = arc(std::f64::consts::FRAC_PI_2 * k as f64 / steps as f64);
                if !self.domain.legal(*lead.last().unwrap(), p) {
                    why += &format!(" {scale}:illegal@{k}/{steps}");
                    break;
                }
                lead.push(p);
                if !touching.contains(p) {
                    clear = true;
                    break;
                }
            }
            if !clear && lead.len() == steps + 1 {
                // Past a quarter turn, continue square out of the cut.
                let end = *lead.last().unwrap();
                let mut d = SAMPLE;
                while d <= 2.0 * radius {
                    let p = std::array::from_fn(|i| end[i] + d * normal[i]);
                    if !self.domain.legal(*lead.last().unwrap(), p) {
                        why += &format!(" {scale}:illegal-out");
                        break;
                    }
                    lead.push(p);
                    if !touching.contains(p) {
                        clear = true;
                        break;
                    }
                    d += SAMPLE;
                }
            }
            if !clear {
                why += &format!(" {scale}:touching");
                continue;
            }
            let mut lead: Path64 = lead.into_iter().map(scaled).collect();
            if start {
                lead.reverse();
            }
            remove_short_chords(&mut lead);
            if lead.len() < 2 {
                continue;
            }
            if !gauge.fits(&lead, self.limit()) {
                let probes = gauge.probes(&lead);
                let worst = probes
                    .iter()
                    .map(|probe| probe.middle.angle().to_degrees())
                    .fold(0.0, f64::max);
                why += &format!(" {scale}:fits(max{worst:.0})");
                continue;
            }
            if start {
                let chords = lead.len() - 1;
                lead.pop();
                path.splice(..0, lead);
                return chords > 0;
            }
            path.extend(lead.into_iter().skip(1));
            return true;
        }
        if std::env::var_os("CHIPWISE_CAM_OFFSET_DEBUG").is_some() {
            eprintln!("normal-lead start={start} station={station:?} fail{why}");
        }
        false
    }

    /// Find an arc entry, moving the start forward along the pass where the
    /// walls leave no room for one. Stock skipped at the head is thin and
    /// lies against the wall; the wall offset of a later ring takes it with
    /// the wall on the climb side.
    fn trimmed_lead(&self, path: &mut Path64, gauge: &Gauge) -> Option<usize> {
        let radius = self.level.tool_radius;
        let mut trimmed = path.clone();
        let mut skipped = 0.0;
        let touching =
            Region::indexed(&offset(&self.live, radius + LINK_MARGIN, EndType::Polygon));
        while skipped <= OFFSET_TRIM * radius && trimmed.len() >= 2 {
            let before = trimmed.len();
            if self.normal_lead(&mut trimmed, gauge, true, Some(&touching)) {
                let chords = trimmed.len() - before;
                *path = trimmed;
                return Some(chords);
            }
            trimmed = trim_head(&trimmed, SAMPLE);
            skipped += SAMPLE;
        }
        None
    }

    /// The pass begins with the cutter clear of stock, so the adapter can
    /// link straight to it.
    fn starts_clear(&self, path: &Path64) -> bool {
        let radius = self.level.tool_radius;
        let start = mm(path[0]);
        intersect_64(
            &self.live,
            &sweep(&vec![scaled(start), scaled(start)], radius + LINK_MARGIN),
            FillRule::NonZero,
        )
        .is_empty()
    }

    /// Stock left around the end of `path` once it is cut, within the reach
    /// of an exit lead. Clipping to that window keeps the booleans local.
    fn stock_near_end(&self, path: &Path64) -> Paths64 {
        let radius = self.level.tool_radius;
        let end = mm(path[path.len() - 1]);
        let window = |half: f64| -> Paths64 {
            vec![
                [end[0] - half, end[1] - half],
                [end[0] + half, end[1] - half],
                [end[0] + half, end[1] + half],
                [end[0] - half, end[1] + half],
            ]
            .into_iter()
            .map(scaled)
            .collect::<Path64>()
            .into_iter()
            .collect::<Vec<_>>()
            .chunks(4)
            .map(|chunk| chunk.to_vec())
            .collect()
        };
        let near = intersect_64(&self.live, &window(5.0 * radius), FillRule::NonZero);
        if near.is_empty() {
            return near;
        }
        let pieces = clip_open(path, &window(6.0 * radius)).unwrap_or_else(|_| vec![path.clone()]);
        let swept: Paths64 = pieces.iter().flat_map(|piece| sweep(piece, radius)).collect();
        difference_64(&near, &swept, FillRule::NonZero)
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

fn simplify_cut(path: &Path64) -> Path64 {
    // Preserve both the ordered contour and the closing station of a ring.
    simplify_path(path, SAG * GRID / 2.0, false)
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

/// Contact stretches of an offset ring, kept as one pass across short gaps
/// where the ring runs through cleared stock. The tool stays on the ring
/// there at no load instead of leaving and entering again.
fn bridged_stretches(
    path: &Path64,
    loads: &[Probe],
    minimum: f64,
    limit: f64,
    bridge: f64,
    allowed: impl Fn(&[Point64], Probe) -> bool,
) -> Paths64 {
    let mut runs: Vec<(usize, usize)> = Vec::new();
    let mut first = None;
    let mut engaged = false;
    for i in 0..loads.len() {
        let threshold = if engaged { 0.85 * minimum } else { minimum };
        let active = loads[i].middle.angle() > threshold && allowed(&path[i..=i + 1], loads[i]);
        match (first, active) {
            (None, true) => first = Some(i),
            (Some(start), false) => {
                runs.push((start, i));
                first = None;
            }
            _ => {}
        }
        engaged = active;
    }
    if let Some(start) = first {
        runs.push((start, loads.len()));
    }
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for run in runs {
        if let Some(last) = merged.last_mut() {
            let gap = &path[last.1..=run.0];
            let length: f64 = gap.windows(2).map(|w| distance(mm(w[0]), mm(w[1]))).sum();
            let quiet = (last.1..run.0).all(|i| loads[i].climb(limit) && allowed(&path[i..=i + 1], loads[i]) || loads[i].middle.angle() <= minimum && loads[i].climb(limit));
            if length <= bridge && quiet {
                last.1 = run.1;
                continue;
            }
        }
        merged.push(run);
    }
    // Start each pass back along the ring where the cutter is still in
    // cleared stock, so it begins tangent to the front at no load.
    let mut floor = 0;
    for run in &mut merged {
        let mut back = 0.0;
        while run.0 > floor
            && loads[run.0 - 1].middle.angle() <= minimum
            && loads[run.0 - 1].climb(limit)
            && back < bridge / 2.0
        {
            run.0 -= 1;
            back += distance(mm(path[run.0]), mm(path[run.0 + 1]));
            if loads[run.0].middle.angle() <= 1e-6 {
                break;
            }
        }
        floor = run.1;
    }
    // Likewise finish each pass out along the ring into cleared stock.
    for index in 0..merged.len() {
        let ceiling = merged.get(index + 1).map_or(loads.len(), |next| next.0);
        let run = &mut merged[index];
        let mut ahead = 0.0;
        while run.1 < ceiling
            && loads[run.1].middle.angle() <= minimum
            && loads[run.1].climb(limit)
            && ahead < bridge / 2.0
        {
            ahead += distance(mm(path[run.1]), mm(path[run.1 + 1]));
            run.1 += 1;
            if loads[run.1 - 1].middle.angle() <= 1e-6 {
                break;
            }
        }
    }
    let mut result: Paths64 = merged.iter().map(|&(a, b)| path[a..=b].to_vec()).collect();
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

/// Opening radius, as a fraction of the stepover, that rounds the corners
/// of each offset ring.
const OFFSET_SMOOTHING: f64 = 0.5;
const OFFSET_SKIM: f64 = 0.05;
const OFFSET_TRIM: f64 = 0.75;
/// Half the minimum clearing width of the tool-centre domain, in tool radii
/// (0.3 D): narrower regions and necks are left and reported.
const OFFSET_MIN_CLEARING: f64 = 0.3;
/// Smallest radius, in tool radii, of a ring's convex corners.
const OFFSET_SOFTEN: f64 = 1.0;
/// Pieces the corner rounding trims are kept when larger than this many
/// squared softening radii, since those are bands rather than corners.
const OFFSET_SOFTEN_KEEP: f64 = 2.0;
/// Area in mm² a committed offset pass must remove.
const OFFSET_MIN_REMOVAL: f64 = 0.01;
/// Longest cleared gap, in tool radii, that an offset pass crosses on the ring.
const OFFSET_BRIDGE: f64 = 2.0;

/// Drop `length` from the start of an open path.
fn trim_head(path: &Path64, length: f64) -> Path64 {
    let mut left = length;
    for i in 1..path.len() {
        let [a, b] = [mm(path[i - 1]), mm(path[i])];
        let span = distance(a, b);
        if span > left {
            let mut rest = vec![scaled(mix(a, b, left / span))];
            rest.extend_from_slice(&path[i..]);
            return rest;
        }
        left -= span;
    }
    Vec::new()
}

/// Boundaries of the tool-centre region whose cutter reaches the stock to
/// `depth`, inside the wall rails, oriented with the stock on the right.
/// Centres where the cutter bites `depth` into the stock, joined with the
/// centres the walls keep it out of while it still touches stock there. The
/// boundary therefore follows the wall offset wherever the stock left against
/// a wall is thinner than `depth`, so thin skins and junctions join the ring.
fn offset_rings(live: &Paths64, walled: &Paths64, radius: f64, depth: f64, smooth: f64) -> Paths64 {
    let biting = offset(live, radius - depth, EndType::Polygon);
    // Round the ring's convex corners to at least the softening radius, so
    // rings cut across convex stock corners instead of wrapping them at a
    // fixed offset. Long thin bands that the opening would erase are kept;
    // only the small corner pieces it trims are given up.
    let soften = OFFSET_SOFTEN * radius;
    let opened = offset(&offset(&biting, -soften, EndType::Polygon), soften, EndType::Polygon);
    let trimmed = difference_64(&biting, &opened, FillRule::NonZero);
    let keep: Paths64 = trimmed
        .into_iter()
        .filter(|piece| area(piece).abs() > OFFSET_SOFTEN_KEEP * soften * soften * GRID * GRID)
        .collect();
    let biting = if keep.is_empty() { opened } else { union_64(&opened, &keep, FillRule::NonZero) };
    let mut region = union_64(&biting, &walled, FillRule::NonZero);
    if smooth > 0.0 {
        region = offset(&offset(&region, -smooth, EndType::Polygon), smooth, EndType::Polygon);
    }
    region
        .into_iter()
        .filter(|path| path.len() > 2)
        .map(|mut path| {
            path.reverse();
            path.push(path[0]);
            path
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simplifying_a_starter_ring_preserves_its_closed_seam() {
        let mut path = ring(&[[0.0, 0.0], [1.0, 0.0], [2.0, 0.0], [2.0, 2.0], [0.0, 2.0]]);
        path.push(path[0]);
        let simplified = simplify_cut(&path);
        assert_eq!(simplified.first(), simplified.last());
        assert!(simplified.len() >= 5);
    }
}
