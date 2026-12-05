//! One harmonic front for all reachable stock components.

use super::{closed::morph::field::Field, *};
use crate::certification::TravelDomain;
use crate::tolerance::POSTED_TOLERANCE_MM;

mod engagement;
use engagement::{Gauge, Probe};

const PITCH: f64 = 0.30;
const BISECTIONS: usize = 10;
const MAX_BANDS: usize = 256;

pub(super) struct FieldPlanner;

impl LevelPlanner for FieldPlanner {
    fn plan(&self, level: &Level, incoming: &ClearedColumns) -> Result<Planned, String> {
        submit(plan(level, incoming)?, level, incoming, true)
    }
}

fn plan(level: &Level, incoming: &ClearedColumns) -> Result<Plan, String> {
    let radius = level.tool_radius;
    let step = level
        .stepover
        .min(radius * (1.0 - level.max_engagement_rad.cos()));
    let section = &level.section;
    let domain = offset(
        &rings(&section.centre_domain_polylines),
        -WALL_MARGIN,
        EndType::Polygon,
    );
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
    Ok(Plan {
        passes: core.passes,
        entries: core.entries,
        gaps: core.gaps,
    })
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
            self.grow(legal, blocked)?;
        } else if let Some(entry) = pocket::helix(legal, radius, self.passes.len()) {
            let orbit = entry.orbit.iter().copied().map(scaled).collect();
            self.clear(&orbit);
            self.entries.push(entry);
            self.grow(legal, blocked)?;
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
        // Subtracting each swept disc from the initial stock is the
        // incremental complement of unioning it into cleared stock.
        self.live = difference_64(
            &self.live,
            &sweep(path, self.level.tool_radius),
            FillRule::NonZero,
        );
    }

    fn grow(&mut self, legal: &Paths64, blocked: &Paths64) -> Result<(), String> {
        let reach = offset(legal, self.level.tool_radius, EndType::Polygon);
        let mut touching = self.touching(legal);
        let mut topology = Topology::new(&touching, &self.live, &reach);
        let mut fronts = self.solve(&touching, legal, blocked, false);
        let mut rails = offset(legal, -2.0 / GRID, EndType::Polygon);
        for rail in &mut rails {
            rail.push(rail[0]);
        }
        for _ in 0..MAX_BANDS {
            if touching.is_empty() {
                break;
            }
            let before = self.passes.len();
            let wall_load = self.wall_band(&rails, false);
            if wall_load.is_empty() {
                for front in &mut fronts {
                    self.advance(front, legal, &rails)?;
                }
            } else {
                self.commit(wall_load, true);
            }
            if before == self.passes.len() {
                break;
            }
            touching = self.touching(legal);
            let next = Topology::new(&touching, &self.live, &reach);
            if topology != next {
                topology = next;
                fronts = self.solve(&touching, legal, blocked, true);
            }
        }
        // A field can pinch before reaching the wall. Admit only the wall
        // stretches which already satisfy the same last-band bounds.
        let last = self.wall_band(&rails, true);
        self.commit(last, true);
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
                self.solves += 1;
                self.resolves += usize::from(refresh);
                Field::mixed(&component, &clear, blocked, PITCH, |p| {
                    self.air_edge.sources(p)
                })
                .map(|field| Front { field, level: 0.0 })
            })
            .collect()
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
        for rail in rails {
            let path = sampled(rail);
            let probes = gauge.probes(&path);
            if !split
                && path.windows(2).zip(&probes).any(|(edge, &load)| {
                    load.middle.angle() > self.minimum_load()
                        && (!load.climb(limit) || thick.contains(midpoint(edge)))
                })
            {
                return Vec::new();
            }
            paths.extend(stretches(
                &path,
                &probes,
                self.minimum_load(),
                |edge, load| load.climb(limit) && !thick.contains(midpoint(edge)),
            ));
        }
        paths.retain(|path| pocket::length(path) >= 6.0 * radius);
        paths
    }

    fn advance(
        &mut self,
        front: &mut Front,
        legal: &Paths64,
        rails: &Paths64,
    ) -> Result<(), String> {
        if front.level >= 1.0 - f64::EPSILON {
            return Ok(());
        }
        let radius = self.level.tool_radius;
        let gauge = Gauge::new(&self.live, radius);
        let near_wall = Region::indexed(&offset(legal, -radius / 4.0, EndType::Polygon));
        let aim = self.rough_aim(rails);
        let mut low = front.level;
        let mut high = 1.0;
        let mut offers = Vec::new();
        let mut deferred = None;
        for _ in 0..BISECTIONS {
            let iso = (low + high) * 0.5;
            let mut loads = Vec::new();
            let mut paths = Vec::new();
            let mut strict = Vec::new();
            for contour in front.field.contours(iso) {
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
                    let probes = gauge.probes(&path);
                    let allowed = |edge: &[Point64], load: Probe, limit| {
                        load.climb(limit) && near_wall.contains(midpoint(edge))
                    };
                    loads.extend(path.windows(2).zip(&probes).filter_map(|(edge, probe)| {
                        (near_wall.contains(midpoint(edge))
                            && probe.middle.angle() > self.minimum_load())
                        .then_some(probe.middle.angle())
                    }));
                    paths.extend(stretches(
                        &path,
                        &probes,
                        self.minimum_load(),
                        |edge, load| allowed(edge, load, self.limit()),
                    ));
                    strict.extend(stretches(
                        &path,
                        &probes,
                        self.minimum_load(),
                        |edge, load| allowed(edge, load, aim),
                    ));
                }
            }
            for offers in [&mut paths, &mut strict] {
                offers.retain(|path| pocket::length(path) >= 6.0 * radius);
            }
            if !strict.is_empty() {
                let length = strict.iter().map(pocket::length).sum::<f64>();
                if deferred.as_ref().is_none_or(|&(_, _, best)| length > best) {
                    deferred = Some((iso, strict, length));
                }
            }
            let p95 = if paths.is_empty() {
                percentile95(&mut loads)
            } else {
                let mut cut_loads: Vec<_> = paths
                    .iter()
                    .flat_map(|path| {
                        gauge
                            .probes(path)
                            .into_iter()
                            .map(|probe| probe.middle.angle())
                    })
                    .collect();
                percentile95(&mut cut_loads)
            };
            if p95 <= aim {
                low = iso;
                if !paths.is_empty() {
                    offers.push((iso, paths));
                }
            } else {
                high = iso;
            }
        }
        for (iso, paths) in offers
            .into_iter()
            .rev()
            .chain(deferred.map(|(iso, paths, _)| (iso, paths)))
        {
            if self.commit(paths, false) {
                front.level = iso;
                return Ok(());
            }
        }
        front.level = 1.0;
        Ok(())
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
            rails.iter().all(|rail| {
                sampled(rail)
                    .iter()
                    .all(|&point| !remaining.contains(mm(point)))
            })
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

    fn commit(&mut self, mut paths: Paths64, wall: bool) -> bool {
        let before = self.passes.len();
        let radius = self.level.tool_radius;
        while !paths.is_empty() {
            let position = self
                .passes
                .last()
                .and_then(|pass| pass.points.last().copied());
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
            let mut path = simplify_path(&source, SAG * GRID / 2.0, false);
            remove_short_chords(&mut path);
            if path.len() < 2 || pocket::length(&path) < 6.0 * radius {
                continue;
            }
            let gauge = Gauge::new(&self.live, radius);
            let fits = |path: &Path64| {
                gauge.fits(path, self.limit())
                    && path
                        .windows(2)
                        .all(|edge| self.domain.legal(mm(edge[0]), mm(edge[1])))
            };
            if !fits(&path) {
                path = source;
                remove_short_chords(&mut path);
                if path.len() < 2 || !fits(&path) {
                    continue;
                }
            }
            if !gauge
                .probes(&sampled(&path))
                .iter()
                .any(|probe| probe.middle.angle() > self.minimum_load())
            {
                continue;
            }
            let open = path.first() != path.last();
            let approach = open && self.extend_air(&mut path, &gauge, true);
            let departure = open && self.extend_air(&mut path, &gauge, false);
            let points_before_retreat = path.len();
            let Some(exit) = retreat_floor_exit(&mut path, self.posted, radius) else {
                continue;
            };
            let departure = departure && path.len() == points_before_retreat;
            let cut_end = path.len() - usize::from(departure);
            if path.get(usize::from(approach)..cut_end).is_none_or(|cut| {
                cut.windows(2)
                    .map(|edge| distance(mm(edge[0]), mm(edge[1])))
                    .sum::<f64>()
                    < 6.0 * radius
            }) {
                continue;
            }
            let mut points: Vec<_> = path.iter().copied().map(mm).collect();
            *points.last_mut().unwrap() = exit;
            self.clear(&path);
            self.passes.push(Pass {
                points,
                wall,
                cleanup: false,
                approach_chords: usize::from(approach),
                departure_chords: usize::from(departure),
                air_exit: None,
                pocket_shortcut: true,
            });
        }
        self.passes.len() != before
    }

    fn extend_air(&self, path: &mut Path64, gauge: &Gauge, start: bool) -> bool {
        let [a, b] = if start {
            [mm(path[0]), mm(path[1])]
        } else {
            [mm(path[path.len() - 1]), mm(path[path.len() - 2])]
        };
        if !self.outside_air.contains(a) {
            return false;
        }
        let outward = direction(b, a);
        let length = 2.0 * self.level.tool_radius;
        let at = |d| std::array::from_fn(|i| a[i] + d * outward[i]);
        if self.outside_air.contains(at(length)) {
            return false;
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
        let p = scaled(at(hi + LINK_MARGIN));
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

struct Front {
    field: Field,
    level: f64,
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
