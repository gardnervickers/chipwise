//! A convex wall admits nested, rounded bands from the entry orbit.
use std::f64::consts::{PI, TAU};

use clipper2_rust::{EndType, JoinType, PointD, inflate_paths_d};

use super::pocket_start::{blend, lap_stations, rotate};
use super::{
    Block, Contour, Core, EPS, FrontHistory, Join, Planner, Point, Progress, RegionGrid,
    RungCheckpoint, WallRegion, add, distance, dot, left, lerp, scale, sub, unit,
};
use crate::plan::pocket::ray_hit;

const MAX_LAPS: usize = 96;
const LAP_ATTEMPTS: usize = 7;

struct ConvexWall<'a> {
    points: &'a [Point],
    near: f64,
    far: f64,
    max_turn: f64,
}

impl<'a> ConvexWall<'a> {
    fn new(points: &'a [Point], seed: Point) -> Option<Self> {
        if points.len() < 3 {
            return None;
        }
        let edges = points
            .iter()
            .copied()
            .zip(points.iter().copied().cycle().skip(1));
        let normals = edges
            .clone()
            .map(|(a, b)| left(unit(sub(a, b))))
            .collect::<Vec<_>>();
        let near = edges
            .zip(&normals)
            .map(|((a, _), &normal)| dot(sub(a, seed), normal))
            .fold(f64::INFINITY, f64::min);
        let far = points
            .iter()
            .map(|&p| distance(p, seed))
            .fold(0.0, f64::max);
        if normals
            .iter()
            .cycle()
            .skip(normals.len() - 1)
            .zip(&normals)
            .any(|(&a, &b)| dot(left(a), b) < -1e-5 || dot(a, a) <= EPS)
        {
            return None;
        }
        let max_turn = normals
            .iter()
            .cycle()
            .skip(normals.len() - 1)
            .zip(&normals)
            .map(|(&a, &b)| dot(left(a), b).atan2(dot(a, b)))
            .fold(0.0, f64::max);
        (near > EPS).then_some(Self {
            points,
            near,
            far,
            max_turn,
        })
    }

    fn inset(&self, width: f64, pitch: f64) -> Option<Vec<Point>> {
        let path = self
            .points
            .iter()
            .map(|&[x, y]| PointD::new(x, y))
            .collect();
        let inset = inflate_paths_d(
            &vec![path],
            -width,
            JoinType::Round,
            EndType::Polygon,
            2.0,
            5,
            0.05 * pitch,
        );
        let [ring] = inset.as_slice() else {
            return None;
        };
        Some(ring.iter().map(|p| [p.x, p.y]).collect())
    }
}

struct RoundedBand {
    vertices: Vec<Point>,
    normals: Vec<Point>,
}

impl RoundedBand {
    fn new(vertices: Vec<Point>, seed: Point) -> Self {
        let vertices: Vec<_> = vertices.into_iter().map(|p| sub(p, seed)).collect();
        let normals = vertices
            .iter()
            .zip(vertices.iter().cycle().skip(1))
            .map(|(&a, &b)| left(unit(sub(a, b))))
            .collect();
        Self { vertices, normals }
    }

    fn corner_angles(&self, radius: f64, seam: Point) -> impl Iterator<Item = f64> + '_ {
        let n = self.vertices.len();
        self.vertices
            .iter()
            .enumerate()
            .flat_map(move |(i, &vertex)| {
                let start = self.normals[(i + n - 1) % n];
                let end = self.normals[i];
                let turn = dot(left(start), end).atan2(dot(start, end));
                let stations = (turn / (TAU / 36.0)).ceil().max(1.0) as usize;
                (0..=stations).map(move |j| {
                    let at = add(
                        vertex,
                        scale(rotate(start, turn * j as f64 / stations as f64), radius),
                    );
                    dot(left(seam), at).atan2(dot(seam, at)).rem_euclid(TAU)
                })
            })
    }

    // Ray intersection with a Minkowski sum of a scaled convex polygon
    // and a disc. The ray can meet either a straight side or a fillet.
    fn at(&self, phase: f64, radius: f64, ray: Point) -> Option<Point> {
        if phase <= EPS {
            return Some(scale(ray, radius));
        }
        let side = left(ray);
        let n = self.vertices.len();
        for i in 0..n {
            let normal = self.normals[i];
            let centre = scale(self.vertices[i], phase);
            let a = add(centre, scale(normal, radius));
            let b = add(
                a,
                scale(sub(self.vertices[(i + 1) % n], self.vertices[i]), phase),
            );
            let da = dot(a, side);
            let db = dot(b, side);
            if da <= 0.0 && db > 0.0 {
                let at = lerp(a, b, da / (da - db));
                if dot(at, ray) > 0.0 {
                    return Some(at);
                }
            }
            let transverse = dot(centre, side);
            let discriminant = radius * radius - transverse * transverse;
            if discriminant < 0.0 {
                continue;
            }
            let length = dot(centre, ray) + discriminant.sqrt();
            let at = scale(ray, length);
            let radial = sub(at, centre);
            let previous = self.normals[(i + n - 1) % n];
            if length > 0.0
                && dot(left(previous), radial) >= -EPS
                && dot(left(radial), normal) >= -EPS
            {
                return Some(at);
            }
        }
        None
    }
}

impl Planner<'_> {
    pub(super) fn follow_pocket_with_start_repair(
        &mut self,
        index: usize,
        entry: Core,
        at: Point,
        solve_ms: f64,
        field: &RegionGrid,
    ) -> Progress {
        let walls = WallRegion::new(self, index).parallel_boundary(0.27 * self.material.pitch);
        let wall = match walls.as_slice() {
            [wall] => ConvexWall::new(&wall.points, entry.seed),
            _ => None,
        };
        let bulk = (PI * (self.radius / self.field.pitch).powi(2)).ceil() as usize;
        let saved = RungCheckpoint::save(self);
        let Some(wall) = wall else {
            let start_length = self.cut_mm;
            let mut progress = self.follow_harmonic_pocket(index, entry, at, solve_ms, field);
            progress.pocket_recovery = Some(super::super::PocketRecovery::Ineligible);
            let entry_lap = TAU * (entry.radius + self.step);
            if !progress.complete
                && self.cut_mm - start_length <= entry_lap
                && self.pocket_residue_samples(index, bulk) == bulk
            {
                saved.restore(self);
                progress.advanced = false;
                progress.field_owned = false;
                progress.passes = 0;
                self.field_notice(
                    "harmonic_entry_only",
                    at,
                    "the first lap left bulk stock; retry from the original entry with the distance ladder",
                );
            }
            return progress;
        };
        let saved_leftovers = self.leftover_regions.len();
        let mut ordinary = self.follow_harmonic_pocket(index, entry, at, solve_ms, field);
        // Retreat to the entry only for a bulk coverage failure. Keep
        // successful ordinary fronts and let their existing finish record
        // isolated wall stock in the usual way.
        if ordinary.complete || self.pocket_residue_samples(index, bulk) < bulk {
            ordinary.pocket_recovery = Some(super::super::PocketRecovery::Unneeded);
            return ordinary;
        }
        saved.restore(self);
        self.leftover_regions.truncate(saved_leftovers);
        let mut progress = Progress {
            grid: ordinary.grid,
            active_nodes: ordinary.active_nodes,
            active_components: ordinary.active_components,
            solve_iterations: ordinary.solve_iterations,
            solve_ms: ordinary.solve_ms,
            ..Progress::default()
        };
        if self.cut_simple_pocket(&wall, entry, &mut progress) {
            progress.pocket_recovery = Some(super::super::PocketRecovery::Committed);
            progress
        } else {
            let mut progress = self.follow_harmonic_pocket(index, entry, at, solve_ms, field);
            progress.pocket_recovery = Some(super::super::PocketRecovery::Refused);
            progress
        }
    }

    fn cut_simple_pocket(
        &mut self,
        wall: &ConvexWall<'_>,
        entry: Core,
        progress: &mut Progress,
    ) -> bool {
        let inset = 0.14 * self.step;
        let fillet = (0.45 * self.radius).min(0.67 * wall.near);
        let limit = wall.near - inset - 0.35 * self.step;
        if limit - entry.radius <= self.material.pitch {
            return false;
        }
        let Some(eroded) = wall.inset(inset + fillet, self.material.pitch) else {
            return false;
        };
        let rounded = RoundedBand::new(eroded, entry.seed);
        let first_pass = self.pass_tags.len();
        let mut history = FrontHistory::default();
        let mut seam = [0.0; 2];
        let mut rho = entry.radius;
        let radius = self.radius;
        let q = radius * self.aim.to_radians().cos();
        let reach = |r: f64| (q * q + r * (r + 2.0 * radius)).sqrt() - q - r;
        let mut blocked = None;
        for start in self.pocket_starts(entry) {
            let width = 0.72 * reach(rho).min(limit - rho);
            for attempt in 0..LAP_ATTEMPTS {
                let next = rho + width * 0.75_f64.powi(attempt as i32);
                let target: Vec<_> = (0..96)
                    .map(|i| {
                        add(
                            entry.seed,
                            scale(rotate(start.seam, TAU * i as f64 / 96.0), next),
                        )
                    })
                    .collect();
                let Some(chain) = self.spiral_from_entry(&start, entry, &target) else {
                    continue;
                };
                match self.certify_harmonic(chain, Join::Continue, false, false, &mut history) {
                    Ok(mut front) => {
                        front.trial.spiral = true;
                        self.commit_harmonic(front, &mut history);
                        seam = start.seam;
                        rho = next;
                        break;
                    }
                    Err(block) => {
                        if crate::spike_flag("S5_TRACE_SOLVED_FIELD").is_some() {
                            eprintln!("pocket entry refused at {:?}: {}", block.at, block.reason);
                        }
                        blocked = Some(block);
                    }
                }
            }
            if history.accepted > 0 {
                break;
            }
        }
        if history.accepted == 0 {
            return false;
        }

        let mut phase = 0.0_f64;
        let mut last_advance = 0.0_f64;
        for _ in 0..MAX_LAPS {
            let circle = phase <= EPS && limit - rho > 0.2 * self.material.pitch;
            let increment = if circle {
                (0.78 * reach(rho)).min(limit - rho)
            } else {
                (0.68 * reach(rho.min(fillet)) / (wall.far - rho)).min(1.0 - phase)
            };
            if increment <= EPS {
                break;
            }
            let Some(from) = self.current() else { break };
            let mut accepted = false;
            for attempt in 0..LAP_ATTEMPTS {
                let advance = increment * 0.75_f64.powi(attempt as i32);
                let next = if circle {
                    rho + advance
                } else {
                    phase + advance
                };
                let outer = if circle {
                    next
                } else {
                    rho + next * (wall.far - rho)
                };
                let n = lap_stations(outer, self.spacing);
                let mut chain = vec![from];
                for i in 1..=n {
                    let t = i as f64 / n as f64;
                    let ray = rotate(seam, TAU * t);
                    let at = if circle {
                        scale(ray, rho + advance * blend(t))
                    } else {
                        let slope = (last_advance - advance).clamp(-advance, advance);
                        let value = phase + advance * t + slope * t * (1.0 - t).powi(2);
                        let rounding = rho + value * (fillet - rho);
                        let Some(at) = rounded.at(value, rounding, ray) else {
                            break;
                        };
                        at
                    };
                    chain.push(add(entry.seed, at));
                }
                if chain.len() != n + 1 {
                    continue;
                }
                match self.certify_harmonic(chain, Join::Continue, false, false, &mut history) {
                    Ok(mut front) => {
                        front.trial.spiral =
                            front.trial.loaded >= super::LAP_LOADED_SHARE * front.trial.length;
                        front.trial.wall_front_lead = None;
                        self.commit_harmonic(front, &mut history);
                        if circle {
                            rho = next;
                        } else {
                            phase = next;
                            last_advance = advance;
                        }
                        accepted = true;
                        break;
                    }
                    Err(block) => {
                        if crate::spike_flag("S5_TRACE_SOLVED_FIELD").is_some() {
                            eprintln!(
                                "pocket band phase={phase:.6} next={next:.6} at={:?} {}",
                                block.at, block.reason
                            );
                        }
                        blocked = Some(block);
                    }
                }
            }
            if !accepted || phase >= 1.0 {
                break;
            }
        }
        let mut wall_complete = false;
        if phase >= 1.0 {
            match self.finish_convex_bands(entry, seam, wall, rounded, fillet, inset, &mut history)
            {
                Ok(()) => wall_complete = true,
                Err(block) => {
                    let vector = self.station_harmonic_wall(Contour {
                        points: wall.points.to_vec(),
                        closed: true,
                    });
                    blocked = self.finish_harmonic_wall(&[vector], &mut history);
                    wall_complete = blocked.is_none();
                    if !wall_complete {
                        self.stops.push(block);
                    }
                }
            }
        }
        if !wall_complete {
            let block = blocked.unwrap_or(Block {
                at: self.current().unwrap_or(entry.seed),
                reason: "no certified finish from the rounded band to the exact pocket wall",
            });
            self.stops.push(block);
            self.field_notice("pocket_band_blocked", block.at, block.reason);
        }
        progress.phase = phase;
        progress.rungs = history.accepted;
        progress.wall_branches = usize::from(wall_complete);
        progress.passes = self.pass_tags.len() - first_pass;
        progress.advanced = true;
        progress.field_owned = true;
        progress.complete = wall_complete;
        progress.exact_front_trials = history.trials;
        progress.harmonic_chord_checks = history.checks;
        progress.accepted_front_chains = history.accepted;
        true
    }

    fn finish_convex_bands(
        &mut self,
        entry: Core,
        seam: Point,
        wall: &ConvexWall<'_>,
        mut prior: RoundedBand,
        fillet: f64,
        inset: f64,
        history: &mut FrontHistory,
    ) -> Result<(), Block> {
        let blocked = || Block {
            at: entry.seed,
            reason: "could not construct a tangent from the inset band to the vector wall",
        };
        let n = lap_stations(wall.far, self.spacing);
        let base_rays = (1..=n)
            .map(|i| TAU * i as f64 / n as f64)
            .chain(wall.points.iter().map(|&p| {
                let radial = sub(p, entry.seed);
                dot(left(seam), radial)
                    .atan2(dot(seam, radial))
                    .rem_euclid(TAU)
            }))
            .collect::<Vec<_>>();
        let ordered = |mut angles: Vec<f64>| {
            angles.sort_by(f64::total_cmp);
            angles.dedup_by(|a, b| (*a - *b).abs() < EPS);
            angles.retain(|angle| *angle > EPS);
            angles
        };
        let exact = |ray| ray_hit(wall.points, entry.seed, ray).map(|(_, p)| sub(p, entry.seed));
        // A round wall retains its curvature when the fillet is removed.
        // A corner retreats by r (sec(turn/2) - 1), so limit the removed
        // radius in proportion to the stock exposed at the vertex.
        let vertex_reach = (0.5 * wall.max_turn).cos().recip() - 1.0;
        let count = (fillet * vertex_reach / (0.035 * self.step))
            .ceil()
            .clamp(1.0, 96.0) as usize;
        let mut old_radius = fillet;
        let slices = if count > 1 { 2 * count } else { 1 };
        let mut radii = (1..slices)
            .map(|i| (1.0 - i as f64 / slices as f64).powi(2))
            .collect::<Vec<_>>();
        radii.push(0.0);
        for remain in radii {
            let exact_wall = remain <= EPS;
            let round = fillet * remain;
            let next = if !exact_wall {
                Some(RoundedBand::new(
                    wall.inset(remain * inset + round, self.material.pitch)
                        .ok_or_else(blocked)?,
                    entry.seed,
                ))
            } else {
                None
            };
            let rays = ordered(
                base_rays
                    .iter()
                    .copied()
                    .chain(prior.corner_angles(old_radius, seam))
                    .chain(next.iter().flat_map(|band| band.corner_angles(round, seam)))
                    .collect(),
            );
            let mut chain = vec![self.current().ok_or_else(blocked)?];
            let mut wall_start = None;
            for &angle in &rays {
                let ray = rotate(seam, angle);
                let fraction = blend(angle / TAU);
                let from = prior.at(1.0, old_radius, ray).ok_or_else(blocked)?;
                let to = if let Some(band) = &next {
                    band.at(1.0, round, ray)
                } else {
                    exact(ray)
                }
                .ok_or_else(blocked)?;
                if exact_wall && fraction >= 1.0 && wall_start.is_none() {
                    wall_start = Some(chain.len());
                }
                chain.push(add(entry.seed, lerp(from, to, fraction)));
            }
            let mut front =
                match self.certify_harmonic(chain.clone(), Join::Continue, false, false, history) {
                    Err(block) if block.reason == "engagement above normal ceiling" => self
                        .certify_harmonic(chain, Join::Continue, true, false, history)
                        .map_err(|block| {
                            if crate::spike_flag("S5_TRACE_SOLVED_FIELD").is_some() {
                                eprintln!(
                                    "pocket wall band remainder={remain:.5} at {:?}: {}",
                                    block.at, block.reason
                                );
                            }
                            block
                        })?,
                    result => result?,
                };
            front.trial.wall_front_lead = None;
            front.trial.wall_contour_start = wall_start;
            self.commit_harmonic(front, history);
            if let Some(band) = next {
                prior = band;
                old_radius = round;
            }
        }
        let mut chain = vec![self.current().ok_or_else(blocked)?];
        for angle in ordered(base_rays) {
            let at = exact(rotate(seam, angle)).ok_or_else(blocked)?;
            chain.push(add(entry.seed, at));
        }
        match self.certify_harmonic(chain.clone(), Join::Continue, false, false, history) {
            Ok(mut front) => {
                front.trial.wall_front_lead = None;
                front.trial.wall_contour_start = Some(0);
                self.commit_harmonic(front, history);
                Ok(())
            }
            Err(_)
                if chain
                    .windows(2)
                    .all(|w| self.material.clear_capsule(w[0], w[1], self.radius)) =>
            {
                Ok(())
            }
            Err(block) => Err(block),
        }
    }
}
