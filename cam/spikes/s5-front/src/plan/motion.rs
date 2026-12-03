//! Tangential joins, seam blending, and transactional chord verification.
use crate::{
    eval::engagement_degrees,
    section::{MoveKind, Point},
};

use super::{
    Block, Candidate, EPS, Finish, Join, LINK_MARGIN, Planner, Shape, Stage, Trial, Work,
    contour::signed_curvature,
    geometry::{ChordBounds, add, distance, dot, left, lerp, proper_crossing, scale, sub, unit},
    ring::LAP_LOADED_LENGTH,
};

const CHORDS_PER_BLOCK: usize = 16;

impl Planner<'_> {
    pub(super) fn try_candidate(
        &self,
        candidate: &Candidate,
        finishing: bool,
    ) -> Result<Trial, Block> {
        let c = &candidate.contour;
        let n = c.points.len();
        let start = candidate.start;
        let length = if c.closed { n + 1 } else { n - start };
        let points: Vec<_> = (0..length).map(|i| c.points[(i + start) % n]).collect();
        let mut prefix = None;
        if c.closed
            && self.reused_entry_chords == 0
            && let Some(blend) = self.blend(&points)
            && let Ok(mut trial) = self.try_chain(blend, Join::Continue, finishing, Shape::Closed)
            && trial.loaded >= LAP_LOADED_LENGTH * trial.length
        {
            if trial.blocked.is_none() {
                trial.spiral = true;
                trial.front = true;
                return Ok(trial);
            }
            prefix = Some(trial);
        }
        let shape = if c.closed { Shape::Closed } else { Shape::Open };
        let mut direct = self.approach(&points, finishing, shape);
        if direct
            .as_ref()
            .map_or(true, |trial| trial.blocked.is_some())
            && let Some(other) = self.contour_approach(&points, finishing, shape)
            && direct
                .as_ref()
                .map_or(true, |trial| other.work > trial.work)
        {
            direct = Ok(other);
        }
        let chosen = match (prefix, direct) {
            (Some(trial), Ok(other)) if other.blocked.is_some() && trial.work > other.work => {
                Ok(trial)
            }
            (Some(trial), Err(_)) => Ok(trial),
            (_, direct) => direct,
        };
        chosen.map(|mut trial| {
            trial.front = true;
            trial
        })
    }

    fn contour_approach(&self, points: &[Point], finishing: bool, shape: Shape) -> Option<Trial> {
        let mut best: Option<Trial> = None;
        let normal = left(unit(sub(points[1], points[0])));
        for (shift, run_in) in [
            (0.12, 1.6),
            (0.19, 1.6),
            (0.28, 2.0),
            (0.40, 2.5),
            (0.52, 2.5),
        ] {
            let mut run = 0.0;
            let mut chain = Vec::with_capacity(points.len());
            for (i, &point) in points.iter().enumerate() {
                if i > 0 {
                    run += distance(points[i - 1], point);
                }
                let t = (run / (run_in * self.radius)).min(1.0);
                let smooth = 1.0 - t * t * (3.0 - 2.0 * t);
                chain.push(add(point, scale(normal, shift * self.radius * smooth)));
            }
            let entry = chain[0];
            let Some(mut join) = self.join(entry).or_else(|| {
                (self.legal(entry, entry) && self.clear_between(entry, entry, self.radius))
                    .then_some(Join::Lift(None))
            }) else {
                continue;
            };
            let heading = unit(sub(chain[1], chain[0]));
            if matches!(join, Join::Down) && !self.forward_link(chain[0], chain[0], heading, &[]) {
                join = Join::Lift(None);
            }
            if let Ok(trial) = self.try_chain(chain, join, finishing, shape) {
                if trial.blocked.is_none() {
                    return Some(trial);
                }
                if best
                    .as_ref()
                    .is_none_or(|earlier| earlier.work < trial.work)
                {
                    best = Some(trial);
                }
            }
        }
        best
    }

    fn blend(&self, points: &[Point]) -> Option<Vec<Point>> {
        let current = self.current()?;
        let heading = unit(sub(points[1], points[0]));
        if dot(heading, self.heading()?) < 0.985 {
            return None;
        }
        let normal = left(unit(sub(points[1], points[points.len() - 2])));
        let delta = sub(current, points[0]);
        let shift = dot(delta, normal);
        if !(0.05..=1.6 * self.step).contains(&shift) || dot(delta, heading).abs() > self.spacing {
            return None;
        }
        let n = points.len() - 1;
        let run_in = (2.0 * self.radius / self.spacing).max(0.10 * n as f64);
        let seam = sub(delta, scale(normal, shift));
        let mut out = Vec::with_capacity(points.len());
        out.push(current);
        for i in 1..=n {
            let before = points[i - 1];
            let after = points[if i == n { 1 } else { i + 1 }];
            let dir = left(unit(sub(after, before)));
            let t = (i as f64 / run_in).min(1.0);
            // Complete the one-step advance near the seam. A blend spread
            // around the entire lap spends too much of it recutting air.
            let blend = 1.0 - t * t * (3.0 - 2.0 * t);
            out.push(add(
                add(points[i], scale(dir, shift * blend)),
                scale(seam, blend),
            ));
        }
        Some(out)
    }

    pub(super) fn approach(
        &self,
        points: &[Point],
        finishing: bool,
        shape: Shape,
    ) -> Result<Trial, Block> {
        let p = points[0];
        let heading = unit(sub(points[1], p));
        let mut failure = Block {
            at: p,
            reason: "no cleared tangential entry or swept-clearance link",
        };
        if let Some(current) = self.current()
            && let Some(previous) = self.heading()
        {
            let gap = distance(p, current);
            let join = unit(sub(p, current));
            if gap <= self.radius * 0.7
                && ((gap < EPS && dot(previous, heading) > 0.985)
                    || (dot(previous, join) > 0.985 && dot(join, heading) > 0.985))
            {
                let mut chain = Vec::with_capacity(points.len() + 1);
                if gap > EPS {
                    chain.push(current);
                }
                chain.extend_from_slice(points);
                if let Ok(trial) = self.try_chain(chain, Join::Continue, finishing, shape) {
                    return Ok(trial);
                }
            }
        }
        let _links = self.profile.measure(Stage::Links);
        let margin = self.radius + LINK_MARGIN;
        let lead_radius = (1.05 * self.minimum_radius(p)).max(self.radius * 0.66);
        for run_up in [0.0, 0.5, 1.0, 1.5, 2.0] {
            let tangent = sub(p, scale(heading, self.radius * run_up));
            for angle in [0.0, 0.42, 0.72, 1.05, 1.35] {
                let lead = roll(tangent, heading, lead_radius, -angle, self.spacing);
                if !lead.windows(2).all(|pair| {
                    self.legal(pair[0], pair[1])
                        && self.clear_between(pair[0], pair[1], margin)
                        && !self.crosses_link(pair[0], pair[1])
                }) {
                    continue;
                }
                let start = lead.first().copied().unwrap_or(tangent);
                let Some(mut join) = self.join(start) else {
                    continue;
                };
                if matches!(join, Join::Down) && !self.forward_link(start, tangent, heading, &lead)
                {
                    join = Join::Lift(None);
                }
                let mut cut = Vec::with_capacity(points.len() + 1);
                if run_up > 0.0 {
                    cut.push(tangent);
                }
                cut.extend_from_slice(points);
                match self.try_chain(cut, join, finishing, shape) {
                    Ok(mut trial) => {
                        trial.lead = lead;
                        return Ok(trial);
                    }
                    Err(reason) => {
                        // The cleared lead may change the return to this
                        // station. Its angle cannot change the already
                        // rejected cut beginning at the fixed tangent.
                        failure = reason;
                        break;
                    }
                }
            }
        }
        Err(failure)
    }

    pub(super) fn join(&self, at: Point) -> Option<Join> {
        let _timer = self.profile.measure(Stage::Links);
        let r = self.radius + LINK_MARGIN;
        if !self.legal(at, at) || !self.clear_between(at, at, r) {
            return None;
        }
        if let Some(current) = self.current() {
            if self.legal(current, at)
                && self.clear_between(current, at, r)
                && !self.crosses_link(current, at)
            {
                return Some(Join::Down);
            }
            return Some(Join::Lift(None));
        }
        if self.field.stock_clear(at, at, r) {
            return Some(Join::Lift(None));
        }
        // A resting-stock patch can start inside the projected stock
        // outline, but the first descent is still from fully outside stock.
        (0..16)
            .flat_map(|ray| {
                let theta = ray as f64 * std::f64::consts::TAU / 16.0;
                let d = [theta.cos(), theta.sin()];
                [0.5, 1.0, 1.5, 2.0, 3.0, 4.0, 6.0, 9.0, 13.0]
                    .into_iter()
                    .map(move |s| add(at, scale(d, s * self.radius)))
            })
            .filter(|&air| {
                self.field.stock_clear(air, air, r)
                    && self.legal(air, at)
                    && self.clear_between(air, at, r)
                    && !self.crosses_link(air, at)
            })
            .min_by(|&a, &b| distance(a, at).total_cmp(&distance(b, at)))
            .map(|at| Join::Lift(Some(at)))
    }

    pub(super) fn crosses_link(&self, a: Point, b: Point) -> bool {
        self.path.windows(2).any(|pair| {
            matches!(pair[1].kind, MoveKind::Lead | MoveKind::Link)
                && pair
                    .iter()
                    .all(|p| (p.z_chart_depth - self.level.depth).abs() <= EPS)
                && proper_crossing(a, b, pair[0].xy(), pair[1].xy())
        })
    }

    fn forward_link(&self, start: Point, tangent: Point, heading: Point, lead: &[Point]) -> bool {
        let Some(previous) = self.heading() else {
            return true;
        };
        let current = self.current().unwrap();
        let gap = distance(current, start);
        let incoming = if lead.len() > 1 {
            unit(sub(lead[1], lead[0]))
        } else {
            heading
        };
        let link = unit(sub(start, current));
        // Use a stronger bound than the evaluator's 148-degree reversal guard.
        let short = gap + distance(start, tangent) <= 2.0 * self.radius;
        (gap < EPS || (dot(previous, link) >= 0.0 && dot(link, incoming) >= 0.0))
            && (!short || dot(previous, heading) >= 0.0)
    }

    pub(super) fn try_chain(
        &self,
        chain: Vec<Point>,
        join: Join,
        finishing: bool,
        shape: Shape,
    ) -> Result<Trial, Block> {
        let _timer = self.profile.measure(Stage::Checks);
        self.profile.count(Work::CandidateTrials);
        let mut trial = Trial {
            chain: vec![chain[0]],
            lead: Vec::new(),
            return_link: Vec::new(),
            chord_bounds: Vec::new(),
            clear_chords: Vec::new(),
            join,
            material: self.material.clone(),
            engaged: 0.0,
            loaded: 0.0,
            work: 0.0,
            length: 0.0,
            finish: Vec::new(),
            blocked: None,
            corner: None,
            spiral: false,
            wall_contour_start: None,
            shape,
            peak: 0.0,
            front: false,
            wall_front_lead: None,
        };
        let prior = if matches!(join, Join::Continue) {
            self.path
                .iter()
                .rev()
                .find(|p| distance(p.xy(), chain[0]) > EPS)
                .map(|p| p.xy())
        } else {
            None
        };
        for &to in &chain[1..] {
            if let Err(reason) = self.advance(&mut trial, to, prior, finishing) {
                trial.blocked = Some(Block { at: to, reason });
                if reason == "minimum three-point cutting radius" && trial.chain.len() >= 2 {
                    let end = trial.chain.len() - 1;
                    trial.corner = Some([trial.chain[end - 1], trial.chain[end], to]);
                }
                break;
            }
        }
        if !matches!(shape, Shape::Spiral | Shape::SlotEnd)
            && (trial.engaged
                < if finishing || shape == Shape::Front {
                    self.material.pitch
                } else {
                    self.spacing * 2.0
                }
                || trial.length
                    < if shape == Shape::Front {
                        self.material.pitch * 2.0
                    } else {
                        self.spacing * 2.0
                    })
        {
            return Err(trial.blocked.unwrap_or(Block {
                at: chain[0],
                reason: "candidate had no sustained right-side cutting",
            }));
        }
        Ok(trial)
    }

    pub(super) fn advance(
        &self,
        trial: &mut Trial,
        b: Point,
        prior: Option<Point>,
        finishing: bool,
    ) -> Result<(), &'static str> {
        self.profile.count(Work::ChordChecks);
        let a = *trial.chain.last().unwrap();
        let length = distance(a, b);
        if length < EPS {
            return Ok(());
        }
        if !self.legal(a, b) {
            self.profile.guard("legal_chord", b, 0.0, 1.0);
            return Err("centre-domain or protected-stock chord limit");
        }
        let n = trial.chain.len();
        let cleared = || {
            trial
                .material
                .clear_capsule(a, b, self.radius + LINK_MARGIN)
        };
        let front_link = trial.shape == Shape::Front && cleared();
        let crossing = !front_link && self.cut_chords.crosses(a, b, self.step);
        let clear = front_link || (crossing && trial.shape != Shape::Front && cleared());
        if crossing && !clear {
            if std::env::var_os("S5_TRACE_SOLVED_FIELD").is_some() {
                for [c, d] in self.cut_chords.near(b, length, self.step) {
                    if let Some((t, _)) = super::geometry::intersection(a, b, c, d) {
                        let owner =
                            self.path.windows(2).enumerate().find_map(|(i, w)| {
                                (w[0].xy() == c && w[1].xy() == d).then_some(i + 1)
                            });
                        let pass = owner.and_then(|i| {
                            self.pass_tags
                                .iter()
                                .find(|tag| tag.first_chord <= i && i <= tag.last_chord)
                        });
                        eprintln!(
                            "crossing at={:?} candidate={a:?}->{b:?} committed={c:?}->{d:?} chord={owner:?} pass={pass:?}",
                            lerp(a, b, t),
                        );
                    }
                }
            }
            self.profile.guard("committed_cut_crossings", b, 1.0, 0.0);
            return Err("candidate crosses a committed cut outside a swept-clear link");
        }
        if !clear && let Some(previous) = n.checked_sub(2).map(|i| trial.chain[i]).or(prior) {
            let ordinary = self.minimum_radius(a);
            let r_min = if matches!(trial.shape, Shape::Open | Shape::Closed)
                && self.field.enclosed_at(a)
            {
                // At a clamped wall the central corridor sets the room
                // available to turn. Preserve continuous forward tangents
                // while admitting a corner that fits this corridor.
                ordinary.min(
                    (self.field.sample_clearance(a) + self.field.pitch).max(self.spacing * 1.4),
                )
            } else {
                ordinary
            };
            if (!matches!(trial.shape, Shape::Trochoid | Shape::Front)
                && signed_curvature(previous, a, b).abs() > 1.0 / r_min + 1e-6)
                || dot(unit(sub(a, previous)), unit(sub(b, a))) < 0.0
            {
                self.profile.guard(
                    "three_point_radius_mm",
                    a,
                    signed_curvature(previous, a, b).abs().recip().min(f64::MAX),
                    r_min,
                );
                return Err("minimum three-point cutting radius");
            }
        }
        let bounds = ChordBounds::new(a, b);
        if trial.shape != Shape::Trochoid
            && trial.chord_bounds.iter().enumerate().any(|(block, range)| {
                let start = block * CHORDS_PER_BLOCK;
                let end = (start + CHORDS_PER_BLOCK + 1).min(n);
                bounds.overlaps(*range)
                    && trial.chain[start..end]
                        .windows(2)
                        .any(|span| proper_crossing(a, b, span[0], span[1]))
            })
        {
            return Err("self-intersecting contour chord");
        }
        let samples = (length / trial.material.pitch).ceil() as usize;
        let d = unit(sub(b, a));
        let mut engaged = 0.0;
        let mut loaded = 0.0;
        let mut peak = 0.0_f64;
        let mut work = 0.0;
        let probe = trial.material.may_probe(a, b, d);
        let points = (1..=samples).map(|i| lerp(a, b, i as f64 / samples as f64));
        if clear || !probe {
            self.profile.count(Work::ClearChords);
        }
        if !clear {
            trial.material.try_sweep(a, points, |material, p| {
                if !probe {
                    return Ok(());
                }
                self.profile.count(Work::EngagementSamples);
                let limit = self.aim * if finishing { 1.25 } else { 1.10 };
                let sides = if trial.shape == Shape::Front {
                    self.probe_front(material, p, d, limit)
                } else {
                    self.probe(material, p, d, &[])
                };
                if sides[1] > 0 {
                    self.profile.guard(
                        "left_engagement_deg",
                        p,
                        engagement_degrees([0, sides[1]]),
                        0.0,
                    );
                    return Err("material intercepted on the left");
                }
                let engagement = engagement_degrees(sides);
                if engagement > limit {
                    self.profile.guard("engagement_deg", p, engagement, limit);
                    return Err(if finishing {
                        "engagement above finishing ceiling"
                    } else {
                        "engagement above normal ceiling"
                    });
                }
                if sides[0] > 0 {
                    engaged += length / samples as f64;
                }
                if engagement >= super::ring::LAP_LOAD_FRACTION * self.aim {
                    loaded += length / samples as f64;
                }
                peak = peak.max(engagement);
                work +=
                    self.radius * (1.0 - engagement.to_radians().cos()) * length / samples as f64;
                Ok(())
            })?;
        }
        if peak > self.aim * 1.10 {
            trial.finish.push(Finish {
                from: a,
                to: b,
                length_mm: length,
            });
        }
        if (n - 1) % CHORDS_PER_BLOCK == 0 {
            trial.chord_bounds.push(bounds);
        } else {
            trial.chord_bounds.last_mut().unwrap().include(b);
        }
        trial.chain.push(b);
        trial.clear_chords.push(clear);
        trial.length += length;
        trial.engaged += engaged;
        trial.loaded += loaded;
        trial.work += work;
        trial.peak = trial.peak.max(peak);
        Ok(())
    }

    pub(super) fn clear_between(&self, a: Point, b: Point, r: f64) -> bool {
        self.field.stock_clear(a, b, r)
            || ([a, lerp(a, b, 0.5), b]
                .into_iter()
                .all(|p| self.field.sample_distance(p) >= r - 1.5 * self.field.pitch)
                && (self.field.clear_link(a, b, r)
                    || (self.field.legal(a, b) && self.material.clear_capsule(a, b, r))))
    }
}

pub(super) fn roll(p: Point, heading: Point, r: f64, angle: f64, spacing: f64) -> Vec<Point> {
    if angle == 0.0 {
        return Vec::new();
    }
    let n = (r * angle.abs() / spacing).ceil() as usize;
    let normal = left(heading);
    (0..=n)
        .map(|i| {
            let fraction = i as f64 / n as f64;
            let t = angle
                * if angle < 0.0 {
                    1.0 - fraction
                } else {
                    fraction
                };
            add(
                add(p, scale(heading, r * t.sin())),
                scale(normal, r * (1.0 - t.cos())),
            )
        })
        .collect()
}
