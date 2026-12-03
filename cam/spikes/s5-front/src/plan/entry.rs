//! Replay the source descent and use its floor footprint to start clearing.

mod channel;
pub(super) mod shorten;
pub(super) mod staged_arrival;

use std::f64::consts::TAU;

use crate::section::{ExceptionKind, MoveKind, PathPoint, Point};

use super::{
    Block, EPS, Join, Notice, Planner, Shape, Trial, Work, fallback,
    geometry::{add, distance, dot, left, lerp, scale, sub, unit},
    order::RegionPose,
    ring::LAP_LOADED_LENGTH,
};

const FLOOR_TOL: f64 = 1e-3;
const MAX_ENTRY_LAPS: usize = 24;

struct EntryFloor {
    core: Option<super::wall_distance::Core>,
    rail: Option<[Point; 2]>,
    first_chord: usize,
}

impl Planner<'_> {
    pub(super) fn reuse_entries(&mut self) {
        let unified =
            !self.front_mode.legacy && !self.front_mode.harmonic && !self.front_mode.poisson;
        let before = &self.level.before_path;
        let mut regions = Vec::<(Option<usize>, Vec<_>)>::new();
        let mut i = 1;
        while i < before.len() {
            if !matches!(before[i].kind, MoveKind::Ramp | MoveKind::Plunge) {
                i += 1;
                continue;
            }
            let first = i - 1;
            while i < before.len() && matches!(before[i].kind, MoveKind::Ramp | MoveKind::Plunge) {
                i += 1;
            }
            let range = first..i;
            let region = self.pocket_domain(before[i - 1].xy());
            if let Some((_, entries)) = regions.iter_mut().find(|(id, _)| *id == region) {
                entries.push(range);
            } else {
                regions.push((region, vec![range]));
            }
        }
        let poses: Vec<_> = regions
            .iter()
            .map(|(_, entries)| RegionPose {
                entry: before[entries[0].start],
                exit: before[entries.last().unwrap().end - 1].xy(),
            })
            .collect();
        for i in self.region_order(&poses) {
            let (region, entries) = &mut regions[i];
            let reused_before = self.reused_entry_chords;
            let mut floor = None;
            for range in std::mem::take(entries) {
                floor = self.reuse_entry(&before[range], unified).or(floor);
            }
            if let Some(index) = *region
                && reused_before < self.reused_entry_chords
            {
                if unified {
                    self.clear_entered_wall_region(index, floor.unwrap());
                } else {
                    self.finish_entry_pocket(index);
                }
            }
        }
    }

    fn clear_entered_wall_region(&mut self, index: usize, floor: EntryFloor) {
        let mut core = floor.core;
        if let Some(entry) = core
            && self.front_mode.solved.is_some()
        {
            let result = self.solve_pocket_region(index, entry);
            if result.complete {
                self.solved_complete.push(index);
                return;
            }
            if result.advanced {
                core = None;
            }
        }
        let checkpoint = super::wall_distance::RungCheckpoint::save(self);
        self.clear_wall_distance(index, core);
        // A few cells can survive tessellation and wall clearance. A
        // resolved patch beyond that scale warrants the existing cleanup.
        let threshold = 4;
        if self.pocket_residue_samples(index, threshold) < threshold {
            return;
        }
        let at = self.current().unwrap();
        if floor.rail.is_some() || (self.level.section.local_refinement && core.is_some()) {
            checkpoint.restore(self);
            self.fallbacks.push(Notice {
                kind: "wall_distance_entry_fallback",
                location: at,
                reason: "reachable stock remained after the wall-distance pocket passes",
            });
            if let Some(rail) = floor.rail {
                self.widen_slot(rail, floor.first_chord);
            } else if let Some(core) = core {
                // The analytic centre-wall clearance test admits a small
                // tangency tolerance. Leave a micrometre at the circular
                // guide so the stricter sampled replay stays on the air side.
                self.round_refinement(core.seed, core.radius, 0.001);
            }
            return;
        }
        if self.level.section.local_refinement {
            return;
        }
        if let Some(core) = core {
            checkpoint.restore(self);
            self.fallbacks.push(Notice { kind:"wall_distance_entry_fallback", location:at,
                reason:"the entry could not complete enough wall-distance fronts to cover the pocket"});
            if !self.morph_pocket(core.seed, core.radius) {
                self.grow_entry_spiral(core.seed);
            }
        } else {
            self.fallbacks.push(Notice {
                kind: "wall_distance_entry_fallback",
                location: at,
                reason: "the wall-distance pocket left a resolved patch after its reused entry",
            });
        }
        self.finish_entry_pocket(index);
    }

    pub(super) fn replay_entry_only(&mut self, entry: &[PathPoint]) {
        self.reuse_entry(entry, true);
    }

    fn reuse_entry(&mut self, entry: &[PathPoint], unified: bool) -> Option<EntryFloor> {
        let profile = std::rc::Rc::clone(&self.profile);
        let _entries = profile.measure(super::Stage::Entries);
        let start = entry[0];
        if self.field.stock_clear(start.xy(), start.xy(), self.radius)
            || self.field.near_open(start.xy(), self.radius)
        {
            return None;
        }
        let end = *entry.last().unwrap();
        if let Some(at) = [start.xy(), end.xy()]
            .into_iter()
            .find(|&at| self.field.exact_fit_at(at).is_some())
        {
            self.fallbacks.push(Notice {
                kind: "enclosed_entry_blocked",
                location: at,
                reason: "enclosed entry refused for an exact-fit cutter",
            });
            return None;
        }
        if end.z_chart_depth > self.level.depth + FLOOR_TOL {
            self.fallbacks.push(Notice {
                kind: "enclosed_entry_above_level",
                location: end.xy(),
                reason: "production entry ends above this dumped level",
            });
            return None;
        }
        let sweeps = match self.entry_sweeps(entry) {
            Ok(sweeps) => sweeps,
            Err(block) => {
                self.stops.push(block);
                self.fallbacks.push(Notice {
                    kind: "enclosed_entry_blocked",
                    location: block.at,
                    reason: block.reason,
                });
                return None;
            }
        };
        self.travel_above(start.xy(), start.z_chart_depth);
        let first_entry_chord = self.path.len();
        self.path.extend_from_slice(&entry[1..]);
        self.reused_entry_chords += entry.len() - 1;
        self.profile.count(Work::SourceEntryGroups);
        self.profile.add(Work::SourceEntryChords, entry.len() - 1);
        for &[from, to] in &sweeps {
            let n = (distance(from, to) / self.material.pitch).ceil() as usize;
            self.material.stamp(from);
            for i in 1..=n {
                self.material.stamp(lerp(from, to, i as f64 / n as f64));
            }
            self.field.stamp(from, to, self.radius);
        }
        self.profile.count(Work::DistanceUpdates);
        self.field.update();
        self.fallbacks.push(Notice {
            kind: "enclosed_entry_reused",
            location: end.xy(),
            reason: "source descent and its floor footprint passed the geometry checks",
        });
        if unified {
            let either_winding = matches!(self.front_mode.solved, Some(super::Equation::Laplace));
            let core = floor_circle(&sweeps, self.material.pitch, either_winding).map(|seed| {
                super::wall_distance::Core {
                    seed,
                    radius: distance(seed, end.xy()),
                }
            });
            let rail = sweeps
                .iter()
                .copied()
                .max_by(|a, b| distance(a[0], a[1]).total_cmp(&distance(b[0], b[1])))
                .filter(|p| distance(p[0], p[1]) > 2.0 * self.radius);
            return Some(EntryFloor {
                core,
                rail,
                first_chord: first_entry_chord,
            });
        }
        if let Some(seed) = floor_circle(&sweeps, self.material.pitch, false) {
            let radius = distance(seed, end.xy());
            if self.front_mode.poisson && self.try_poisson_front(seed, radius) {
                return None;
            }
            if self.level.section.local_refinement && self.round_refinement(seed, radius, 0.0) {
                return None;
            }
            if self.morph_pocket(seed, radius) {
                return None;
            }
            let laps = self.spiral_revolutions;
            self.grow_entry_spiral(seed);
            if self.spiral_revolutions == laps
                && self.field.sample_clearance(seed) < radius + self.step
            {
                self.slot_from_seed(seed);
            }
        } else if let Some(rail) = sweeps
            .iter()
            .copied()
            .max_by(|a, b| distance(a[0], a[1]).total_cmp(&distance(b[0], b[1])))
            .filter(|p| distance(p[0], p[1]) > 2.0 * self.radius)
        {
            self.widen_slot(rail, first_entry_chord);
        }
        None
    }

    fn entry_sweeps(&self, entry: &[PathPoint]) -> Result<Vec<[Point; 2]>, Block> {
        let plane = self.level.depth + FLOOR_TOL;
        let start = entry[0];
        if start.z_chart_depth <= plane
            && !self.clear_between(start.xy(), start.xy(), self.radius + super::LINK_MARGIN)
        {
            return Err(Block {
                at: start.xy(),
                reason: "enclosed entry starts at depth without swept clearance",
            });
        }
        let mut sweeps = Vec::new();
        let mut descending_ramp = false;
        for pair in entry.windows(2) {
            let [a, b] = [pair[0], pair[1]];
            if !self.legal(a.xy(), b.xy()) || b.z_chart_depth < self.level.depth - FLOOR_TOL {
                return Err(Block {
                    at: b.xy(),
                    reason: "enclosed entry fails centre-domain, protected-stock or depth checks",
                });
            }
            let lateral = distance(a.xy(), b.xy()) > EPS;
            if lateral
                && (b.kind != MoveKind::Ramp
                    || (!descending_ramp && a.z_chart_depth <= plane && b.z_chart_depth <= plane))
            {
                return Err(Block {
                    at: b.xy(),
                    reason: "planar entry motion has no source ramp descent",
                });
            }
            descending_ramp |= lateral && b.z_chart_depth < a.z_chart_depth - EPS;
            if a.z_chart_depth > plane && b.z_chart_depth > plane {
                continue;
            }
            let cross = || {
                let t = (plane - a.z_chart_depth) / (b.z_chart_depth - a.z_chart_depth);
                lerp(a.xy(), b.xy(), t.clamp(0.0, 1.0))
            };
            let from = if a.z_chart_depth > plane {
                cross()
            } else {
                a.xy()
            };
            let to = if b.z_chart_depth > plane {
                cross()
            } else {
                b.xy()
            };
            sweeps.push([from, to]);
        }
        Ok(sweeps)
    }

    /// A long, narrow source racetrack has already slotted the ridge.
    /// Follow the two remaining fronts from that capsule towards the walls.
    fn widen_slot(&mut self, section: [Point; 2], first_entry_chord: usize) {
        let across = left(unit(sub(section[1], section[0])));
        let middle = lerp(section[0], section[1], 0.5);
        let limit = |planner: &Self, p: Point, d: Point, scale_mm: f64| {
            let mut low = 0.0;
            let mut high = scale_mm;
            for _ in 0..12 {
                let mid = (low + high) * 0.5;
                let at = add(p, scale(d, mid));
                if planner.legal(p, at) {
                    low = mid;
                } else {
                    high = mid;
                }
            }
            low
        };
        let a = limit(self, middle, across, self.radius);
        let b = limit(self, middle, scale(across, -1.0), self.radius);
        if a + b >= self.step || a.min(b) <= 0.012 {
            return;
        }
        self.record_pocket_exception(
            first_entry_chord,
            &[ExceptionKind::TinyMove],
            "The verified floor entry follows the reused racetrack inside a slot narrower than one stepover.",
        );
        let ridge = scale(across, (a - b) * 0.5);
        let width = a + b;
        let transition = (2.0 * width).clamp(1.5 * self.spacing, self.radius);
        self.fallbacks.push(Notice {
            kind: "racetrack_ridge_slotted",
            location: add(middle, ridge),
            reason: "the reused floor racetrack already sweeps the narrow centre ridge",
        });
        for i in 0..2 {
            let from = add(section[i], ridge);
            let stop = add(section[1 - i], ridge);
            let heading = unit(sub(stop, from));
            let outward = scale(left(heading), -1.0);
            let Some(start) = [0.05, 0.15, 0.3, 0.0]
                .into_iter()
                .map(|f| add(from, scale(heading, self.radius * f)))
                .find(|&p| self.legal(p, p) && self.clear_between(p, p, self.radius))
            else {
                continue;
            };
            // This is an axial arrival in the previously swept raceway.
            // It needs a clear disc but does not traverse a lateral link.
            let join = Join::Lift(None);
            let extension = limit(self, stop, heading, self.radius);
            let end = add(stop, scale(heading, (extension - 0.012).max(0.0)));
            let length = distance(start, end);
            let prefix = (length - self.spacing).max(0.0);
            let lead_intervals = (prefix / (0.5 * self.spacing)).ceil().max(1.0) as usize;
            let tip_intervals = ((length - prefix) / self.material.pitch).ceil() as usize;
            // Reaching the side promptly keeps the other flank off the left
            // of the first cut in a very narrow raceway. Finer stations at
            // the tip allow the certificate to stop at the actual end load.
            let points = (0..=lead_intervals + tip_intervals)
                .map(|i| {
                    let travel = if i <= lead_intervals {
                        prefix * i as f64 / lead_intervals as f64
                    } else {
                        prefix
                            + (length - prefix) * (i - lead_intervals) as f64 / tip_intervals as f64
                    };
                    let t = (travel / transition).min(1.0);
                    let requested = (0.5 * width - 0.012) * t * t * (3.0 - 2.0 * t);
                    add(
                        add(start, scale(heading, travel)),
                        scale(outward, requested),
                    )
                })
                .collect::<Vec<_>>();
            let mut trial = match self.try_chain(points.clone(), join, false, Shape::Open) {
                Ok(trial) => trial,
                Err(block) => {
                    self.fallbacks.push(Notice {
                        kind: "slot_rail_blocked",
                        location: block.at,
                        reason: block.reason,
                    });
                    continue;
                }
            };
            if trial
                .blocked
                .is_some_and(|block| block.reason == "engagement above normal ceiling")
                && trial.length >= prefix
                && let Ok(finish) = self.try_chain(points, join, true, Shape::Open)
                && finish.length > trial.length
                && self.finish_budget(&finish)
            {
                trial = finish;
            }
            if let Some(block) = trial.blocked {
                self.fallbacks.push(Notice {
                    kind: "slot_rail_limit",
                    location: block.at,
                    reason: block.reason,
                });
            }
            self.fallbacks.push(Notice {
                kind: "slot_front",
                location: start,
                reason: "one-way wall approach from the source racetrack ridge",
            });
            let first = self.path.len();
            self.commit(trial);
            self.record_pocket_exception(
                first,
                &[ExceptionKind::Lead, ExceptionKind::TinyMove],
                "The slotted racetrack is narrower than one stepover and the side rail starts axially in the swept raceway.",
            );
        }
        let bottleneck = self.front_mode.solved.is_some().then(|| {
            section.iter().fold(width, |width, &at| {
                let at = add(at, ridge);
                let span = limit(self, at, across, self.step)
                    + limit(self, at, scale(across, -1.0), self.step);
                width.min(span)
            })
        });
        for i in 0..2 {
            let end = add(section[i], ridge);
            let outward = unit(sub(section[i], section[1 - i]));
            let extension = limit(self, end, outward, self.radius);
            if extension > self.material.pitch {
                if let Some(width) = bottleneck {
                    self.try_channel_end(end, outward, extension, width);
                }
                self.slot_end(end, outward, extension - 0.012, (a + b) * 0.5 - 0.012);
            }
        }
    }

    fn slot_end(&mut self, center: Point, outward: Point, axial: f64, half_width: f64) {
        let heading = left(outward);
        let query_radius = self.radius + 2.0 * axial + half_width;
        for _ in 0..5 {
            let occupied = self.material.residue_near(center, query_radius).count();
            let mut best: Option<(Trial, usize)> = None;
            for inset in [0.06, 0.18, 0.35, 0.60, 0.86, 1.15] {
                for start_side in [-1.0, -0.7, -0.3, 0.0] {
                    let start = add(
                        add(center, scale(outward, -inset)),
                        scale(heading, half_width * start_side),
                    );
                    if !self.legal(start, start) || !self.clear_between(start, start, self.radius) {
                        continue;
                    }
                    for (reach, side) in [
                        (0.98, 0.98),
                        (0.7, 0.98),
                        (0.45, 0.98),
                        (0.98, 0.6),
                        (0.98, 0.2),
                    ] {
                        let end = add(
                            add(center, scale(outward, axial * reach)),
                            scale(heading, half_width * side),
                        );
                        let length = distance(start, end);
                        let n = (length / (self.spacing * 0.3)).ceil() as usize;
                        let points = (0..=n)
                            .map(|i| lerp(start, end, i as f64 / n as f64))
                            .collect();
                        if let Ok(trial) =
                            self.try_chain(points, Join::Lift(None), false, Shape::SlotEnd)
                            && trial.engaged > 2.0 * self.material.pitch
                        {
                            let swept = occupied.saturating_sub(
                                trial.material.residue_near(center, query_radius).count(),
                            );
                            if swept > 0
                                && best.as_ref().is_none_or(|(_, earlier)| *earlier < swept)
                            {
                                best = Some((trial, swept));
                            }
                        }
                    }
                }
            }
            let Some((trial, _)) = best else {
                break;
            };
            self.fallbacks.push(Notice {
                kind: "slot_end",
                location: trial.chain[0],
                reason: "short terminal front across the end of the cleared slot",
            });
            let first = self.path.len();
            self.commit(trial);
            self.record_pocket_exception(
                first,
                &[ExceptionKind::Lead, ExceptionKind::Family, ExceptionKind::TinyMove, ExceptionKind::ShortFamilyPass],
                "The slotted racetrack is narrower than one stepover and its end stock requires a separate short climb advance.",
            );
        }
    }

    /// Start a narrow-pocket trochoid in the swept seed. Rank headings
    /// by centre clearance so drift follows the ridge, and size the loop
    /// to fit the available transverse clearance.
    fn slot_from_seed(&mut self, seed: Point) {
        let available = self.field.sample_clearance(seed);
        let mut headings: Vec<_> = (0..16)
            .map(|i| {
                let angle = TAU * i as f64 / 16.0;
                let d = [angle.cos(), angle.sin()];
                let along = add(seed, scale(d, self.step));
                (d, self.field.sample_clearance(along))
            })
            .collect();
        headings.sort_by(|a, b| b.1.total_cmp(&a.1));
        let mut best: Option<Trial> = None;
        let mut reason = "no drifting orbit fits the centre-clearance ridge at the seed";
        for (heading, _) in headings.into_iter().take(6) {
            for fraction in [0.28, 0.17, 0.09] {
                let drift = self.step * fraction;
                let radius = available.min(self.minimum_radius(seed)) * 0.62;
                if radius <= self.material.pitch * 2.0 {
                    continue;
                }
                for side in [1.0, -1.0] {
                    let Some(points) = fallback::trochoid(
                        &self.field,
                        seed,
                        heading,
                        radius,
                        drift,
                        2,
                        self.spacing.min(radius * 0.22),
                        super::MAX_VERTICES,
                        side,
                    ) else {
                        continue;
                    };
                    match self.approach(&points, false, Shape::Trochoid) {
                        Ok(trial) if trial.blocked.is_none() => {
                            if best.as_ref().is_none_or(|old| old.work < trial.work) {
                                best = Some(trial);
                            }
                        }
                        Ok(trial) => {
                            reason = trial.blocked.unwrap().reason;
                        }
                        Err(block) => reason = block.reason,
                    }
                }
            }
        }
        if let Some(trial) = best {
            self.fallbacks.push(Notice {
                kind: "trochoid",
                location: trial.chain[0],
                reason: "seeded a narrow slot with verified drifting loops along the centre ridge",
            });
            self.commit(trial);
        } else {
            self.fallbacks.push(Notice {
                kind: "trochoid_blocked",
                location: seed,
                reason,
            });
        }
    }

    fn grow_entry_spiral(&mut self, center: Point) {
        let pitch_options = [1.0, 0.86, 0.72, 0.57, 0.43, 0.30];
        for _ in 0..MAX_ENTRY_LAPS {
            let start = self.current().unwrap();
            let radial = sub(start, center);
            let rho = distance(start, center);
            let outward = unit(radial);
            let tangent = left(outward);
            // Counterclockwise viewed from +Z. The solid band beyond the
            // cleared disc is on the right of the tangent.
            let n = (TAU * (rho + self.step) / (0.65 * self.spacing)).ceil() as usize;
            let points_at = |advance| -> Vec<Point> {
                (0..=n)
                    .map(|i| {
                        let t = i as f64 / n as f64;
                        let angle = TAU * t;
                        let phase = (t / 0.36).min(1.0);
                        let rise = phase * phase * (3.0 - 2.0 * phase);
                        let direction =
                            add(scale(outward, angle.cos()), scale(tangent, angle.sin()));
                        add(center, scale(direction, rho + advance * rise))
                    })
                    .collect()
            };
            let fits = |advance| {
                let _timer = self.profile.measure(super::Stage::Checks);
                points_at(advance)
                    .windows(2)
                    .all(|w| self.legal(w[0], w[1]))
            };
            let mut cap = self.step;
            let limited = !fits(cap);
            if limited {
                let mut lo = 0.0;
                for _ in 0..10 {
                    let mid = (lo + cap) * 0.5;
                    if fits(mid) {
                        lo = mid;
                    } else {
                        cap = mid;
                    }
                }
                cap = lo;
            }
            let mut stopped = None;
            let mut chosen = None;
            let mut wall_at = None;
            for advance in std::iter::once(cap)
                .chain(
                    pitch_options
                        .into_iter()
                        .map(|fraction| self.step * fraction)
                        .filter(|&advance| advance < cap - EPS),
                )
                .filter(|&advance| advance > self.material.pitch * 0.25 && advance <= cap)
            {
                let points = points_at(advance);
                let Ok(mut trial) = self.try_chain(points, Join::Continue, false, Shape::Spiral)
                else {
                    continue;
                };
                if trial.blocked.is_none() && trial.loaded >= LAP_LOADED_LENGTH * trial.length {
                    if limited && (advance - cap).abs() <= EPS {
                        wall_at = trial.chain.iter().copied().min_by(|&a, &b| {
                            self.field
                                .sample_clearance(a)
                                .total_cmp(&self.field.sample_clearance(b))
                        });
                    }
                    trial.spiral = true;
                    chosen = Some(trial);
                    break;
                }
                stopped = stopped.or(trial.blocked);
            }
            let Some(trial) = chosen else {
                self.fallbacks.push(Notice {
                    kind: "entry_spiral_end",
                    location: stopped.map_or(start, |block| block.at),
                    reason: stopped.map_or_else(
                        || {
                            if limited && cap <= self.material.pitch * 0.25 {
                                "legal radial advance ends at the pocket wall"
                            } else {
                                "less than 90 percent of the lap carries half aim"
                            }
                        },
                        |b| b.reason,
                    ),
                });
                return;
            };
            self.commit_entry_lap(trial);
            if let Some(location) = wall_at {
                self.fallbacks.push(Notice {
                    kind: "entry_spiral_wall_touch",
                    location,
                    reason: "complete loaded lap reached the pocket wall",
                });
                return;
            }
        }
    }

    fn commit_entry_lap(&mut self, trial: Trial) {
        self.fallbacks.push(Notice {
            kind: "entry_spiral",
            location: trial.chain[0],
            reason: "counterclockwise outward wrap with at least 90 percent loaded length",
        });
        self.commit(trial);
    }
}

/// Fit the cutter-centre orbit from source floor chords. Reject strokes and
/// racetracks, and require a complete orbit with a consistent winding.
fn floor_circle(sweeps: &[[Point; 2]], pitch: f64, either_winding: bool) -> Option<Point> {
    let n = sweeps.len().checked_sub(1)?;
    if n < 12 {
        return None;
    }
    let [a, b, c] = [sweeps[n][1], sweeps[2 * n / 3][1], sweeps[n / 3][1]];
    let u = sub(b, a);
    let v = sub(c, a);
    let denominator = 2.0 * dot(left(u), v);
    if denominator.abs() <= EPS {
        return None;
    }
    let center = add(
        a,
        scale(
            sub(scale(left(u), dot(v, v)), scale(left(v), dot(u, u))),
            denominator.recip(),
        ),
    );
    let rho = distance(center, a);
    if rho < pitch || distance(sweeps[0][1], a) > 2.0 * pitch {
        return None;
    }
    let [from, to] = sweeps[n];
    let clockwise = dot(left(sub(from, center)), sub(to, center)) < 0.0;
    let winding = if either_winding && clockwise {
        -1.0
    } else {
        1.0
    };
    sweeps[1..]
        .iter()
        .all(|&[from, to]| {
            (distance(center, to) - rho).abs() < pitch
                && winding * dot(left(sub(from, center)), sub(to, center)) > 0.0
        })
        .then_some(center)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn harmonic_floor_circle_accepts_either_consistent_winding() {
        let centre = [3.0, -2.0];
        let pitch = 0.07;
        for winding in [1.0, -1.0] {
            let orbit: Vec<_> = (0..=36)
                .map(|i| {
                    let angle = winding * TAU * i as f64 / 36.0;
                    add(centre, [angle.cos(), angle.sin()])
                })
                .collect();
            let mut sweeps = vec![[orbit[0]; 2]];
            sweeps.extend(orbit.windows(2).map(|w| [w[0], w[1]]));
            let fit = floor_circle(&sweeps, pitch, true).expect("complete circular orbit");
            assert!(distance(centre, fit) < pitch);
            assert_eq!(floor_circle(&sweeps, pitch, false).is_some(), winding > 0.0);

            sweeps[2].swap(0, 1);
            assert!(floor_circle(&sweeps, pitch, true).is_none());
        }
    }
}
