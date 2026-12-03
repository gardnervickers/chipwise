//! Tangential joins, seam blending, and transactional chord verification.
use crate::section::{LeadTag, PathPoint};

use crate::{
    eval::{
        Frame,
        angular::{AngularRefusal, AngularReplay},
        engagement_degrees,
    },
    section::{MoveKind, Point},
};

use super::{
    Block, Candidate, EPS, Finish, Join, LINK_MARGIN, Planner, Shape, Stage, Trial, Work,
    contour::signed_curvature,
    geometry::{ChordBounds, add, distance, dot, left, lerp, proper_crossing, scale, sub, unit},
    link::stock_route::{Router, Search, blocked_at},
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
            let _timer = self.profile.measure(Stage::EngagementReplay);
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

/// Section stock used to recheck a cut after a failed predecessor or a new
/// lead-in. A rejected chord is rolled back before another start is tried.
#[derive(Clone)]
pub(super) struct CutReplay {
    material: super::Material,
    angles: crate::eval::EngagementAngles,
    aim: f64,
    depth: f64,
    intrinsic: Option<AngularReplay>,
}

#[derive(Clone, Copy, Debug, serde::Serialize)]
pub(super) struct CutRejection {
    at: Point,
    right_deg: f64,
    pub(super) left_deg: f64,
    limit_deg: f64,
}

impl CutRejection {
    fn check(at: Point, sides: [usize; 2], limit_deg: f64) -> Result<(), Self> {
        if sides[1] == 0 && engagement_degrees(sides) <= limit_deg {
            return Ok(());
        }
        Err(Self {
            at,
            right_deg: engagement_degrees([sides[0], 0]),
            left_deg: engagement_degrees([0, sides[1]]),
            limit_deg,
        })
    }
}

impl CutReplay {
    pub(super) fn new(level: &crate::section::Level, frame: Option<Frame>) -> Result<Self, String> {
        Ok(Self {
            material: super::Material::new(level, false)?,
            angles: crate::eval::engagement_angles(),
            aim: level.max_engagement_rad.to_degrees(),
            depth: level.depth,
            intrinsic: frame
                .map(|frame| AngularReplay::with_frame(level, frame))
                .transpose()?,
        })
    }

    pub(super) fn intrinsic_peak(
        &self,
        a: Point,
        b: Point,
        finishing: bool,
    ) -> Result<f64, AngularRefusal> {
        self.intrinsic
            .as_ref()
            .ok_or(AngularRefusal::Sampling)?
            .certify(a, b, finishing)
    }

    pub(super) fn sweep(
        &mut self,
        a: Point,
        b: Point,
        check: bool,
        finishing: bool,
    ) -> Result<(), CutRejection> {
        self.sweep_peak(a, b, check, finishing).map(|_| ())
    }

    pub(super) fn sweep_peak(
        &mut self,
        a: Point,
        b: Point,
        check: bool,
        finishing: bool,
    ) -> Result<f64, CutRejection> {
        if let Some(certificate) = &mut self.intrinsic {
            let limit_deg = self.aim * if finishing { 1.25 } else { 1.10 };
            let rejected = |failure| match failure {
                AngularRefusal::Direction {
                    at,
                    right_deg,
                    left_deg,
                } => CutRejection {
                    at,
                    right_deg,
                    left_deg,
                    limit_deg,
                },
                AngularRefusal::Load {
                    at, measured_deg, ..
                } => CutRejection {
                    at,
                    right_deg: measured_deg,
                    left_deg: 0.0,
                    limit_deg,
                },
                AngularRefusal::Sampling => CutRejection {
                    at: b,
                    right_deg: 0.0,
                    left_deg: 0.0,
                    limit_deg,
                },
            };
            let peak = if check {
                certificate.certify(a, b, finishing).map_err(rejected)?
            } else {
                0.0
            };
            let [from, to] = [a, b].map(|p| at(p, self.depth, MoveKind::Cut));
            certificate
                .stamp(from, to)
                .map_err(|_| rejected(AngularRefusal::Sampling))?;
            // Keep the world-space material for telemetry and legacy stock
            // helpers. It cannot veto the intrinsic section certificate.
            let _ = self.sweep_world(a, b, false, finishing);
            return Ok(peak);
        }
        self.sweep_world(a, b, check, finishing)
    }

    fn sweep_world(
        &mut self,
        a: Point,
        b: Point,
        check: bool,
        finishing: bool,
    ) -> Result<f64, CutRejection> {
        let length = distance(a, b);
        if length <= EPS {
            return Ok(0.0);
        }
        let pitch = self.material.pitch;
        let radius = self.material.radius;
        let n = (length / pitch).ceil() as usize;
        let points = (1..=n).map(|i| lerp(a, b, i as f64 / n as f64));
        let heading = unit(sub(b, a));
        if !check || !self.material.may_probe(a, b, heading) {
            self.material.stamp(a);
            for point in points {
                self.material.stamp(point);
            }
            return Ok(0.0);
        }
        let limit = self.aim * if finishing { 1.25 } else { 1.10 };
        let mut peak = 0.0_f64;
        self.material.try_sweep(a, points, |stock, p| {
            let sides = crate::eval::forward_engagement(
                |q| stock.occupied(q),
                p,
                heading,
                &self.angles,
                radius,
                pitch,
            );
            peak = peak.max(engagement_degrees(sides));
            CutRejection::check(p, sides, limit)
        })?;
        Ok(peak)
    }

    pub(super) fn stamp_entry(&mut self, a: PathPoint, b: PathPoint, depth: f64) {
        if let Some(certificate) = &mut self.intrinsic {
            let _ = certificate.stamp(a, b);
        }
        let plane = depth + 0.001;
        let at = if a.z_chart_depth <= plane {
            a.xy()
        } else if b.z_chart_depth < plane {
            let fraction = (a.z_chart_depth - plane) / (a.z_chart_depth - b.z_chart_depth);
            lerp(a.xy(), b.xy(), fraction)
        } else {
            return;
        };
        let _ = self.sweep_world(at, b.xy(), false, false);
    }

    pub(super) fn committed_climb(
        &self,
        stock: &crate::clearance::ClearedColumns,
        from: Point,
        to: Point,
        depth: f64,
        finishing: bool,
    ) -> Result<bool, CutRejection> {
        self.committed_peak(stock, from, to, depth, finishing)
            .map(|peak| peak > 0.0)
    }

    pub(super) fn committed_peak(
        &self,
        stock: &crate::clearance::ClearedColumns,
        from: Point,
        to: Point,
        depth: f64,
        finishing: bool,
    ) -> Result<f64, CutRejection> {
        let length = distance(from, to);
        let heading = unit(sub(to, from));
        let radius = self.material.radius;
        let pitch = self.material.pitch;
        let limit = self.aim * if finishing { 1.25 } else { 1.10 };
        let n = (length / pitch).ceil() as usize;
        let mut peak = 0.0_f64;
        for i in 1..=n {
            let a = lerp(from, to, (i - 1) as f64 / n as f64);
            let b = lerp(from, to, i as f64 / n as f64);
            let sides = crate::eval::forward_engagement(
                |q| distance(q, a) >= radius - 0.0001 && !stock.point_clear(q, depth + 0.0001),
                b,
                heading,
                &self.angles,
                radius,
                pitch,
            );
            CutRejection::check(b, sides, limit)?;
            peak = peak.max(engagement_degrees(sides));
        }
        Ok(peak)
    }

    pub(super) fn removes_at_sampled_radius(&self, a: Point, b: Point) -> bool {
        let count = (distance(a, b) / self.material.pitch).ceil().max(1.0) as usize;
        (0..=count).any(|i| {
            let p = lerp(a, b, i as f64 / count as f64);
            !self.material.clear_capsule(p, p, self.material.radius)
        })
    }
}

fn recover_open_lead(
    output: &mut Vec<PathPoint>,
    end: PathPoint,
    next: PathPoint,
    stock: &mut crate::clearance::ClearedColumns,
    domain: &crate::eval::TravelDomain,
    replay: &mut CutReplay,
    connections: &mut Connections<'_>,
    source_chord: usize,
) -> bool {
    let heading = unit(sub(next.xy(), end.xy()));
    let radius = replay.material.radius;
    let depth = end.z_chart_depth;
    let nearby = [
        (0.05, 0.0),
        (0.10, 0.0),
        (0.25, 0.0),
        (0.50, 0.0),
        (1.0, 0.0),
        (0.50, 0.06),
        (0.90, 0.12),
        (1.35, 0.25),
        (1.8, 0.35),
        (0.15, 0.08),
        (0.4, 0.20),
        (0.8, 0.38),
        (1.4, 0.68),
        (2.5, 1.0),
    ];
    let candidates = nearby.into_iter().map(|(back, side)| {
        add(
            sub(end.xy(), scale(heading, back * radius)),
            scale(left(heading), side * radius),
        )
    });
    let rails = stock.rail_arrivals(end.xy(), depth);
    let model = stock.model;
    let edge_starts = (0..2).flat_map(|axis| {
        let along = 1 - axis;
        [
            model.blank_min[axis] - radius - LINK_MARGIN,
            model.blank_max[axis] + radius + LINK_MARGIN,
        ]
        .into_iter()
        .filter(move |&boundary| (boundary - end.xy()[axis]).abs() <= 1.5 * radius)
        .flat_map(move |boundary| {
            [0.35, 0.7, 1.25, 2.0].into_iter().map(move |back| {
                let mut start = end.xy();
                start[axis] = boundary;
                start[along] -= heading[along].signum() * back * radius;
                start
            })
        })
    });
    let mut projected =
        std::iter::once_with(|| stock.nearby_floor_arrivals(end.xy(), heading, depth)).flatten();
    let alternate = [0.10, 0.28, 0.55, 0.85, 1.25]
        .into_iter()
        .flat_map(|offset| {
            [0.0, 0.40, -0.30, 0.75, -0.70, 1.2]
                .into_iter()
                .map(move |angle: f64| {
                    let direction = add(
                        scale(heading, angle.cos()),
                        scale(left(heading), -angle.sin()),
                    );
                    sub(end.xy(), scale(direction, offset * radius))
                })
        });
    let mut tried = Vec::new();
    let starts = rails.into_iter().chain(candidates).chain(edge_starts);
    // Evaluate likely departures first. The indexed sweep search can be
    // expensive and should run only after those departures fail.
    let mut choice = |start: Point, stock: &crate::clearance::ClearedColumns| {
        if tried.contains(&start) {
            return None;
        }
        tried.push(start);
        let advance = sub(end.xy(), start);
        let length = distance(start, end.xy());
        if length < EPS
            || dot(heading, unit(advance)) < -0.05
            || !domain.legal(start, end.xy())
            || !stock.clear_arrival(start, depth)
        {
            return None;
        }
        let engaged = replay
            .committed_climb(stock, start, end.xy(), depth, false)
            .ok()?;
        (engaged || stock.clear_link(start, end.xy(), depth)).then_some((start, engaged))
    };
    let selected = starts
        .into_iter()
        .find_map(|start| choice(start, stock))
        .or_else(|| projected.find_map(|start| choice(start, stock)))
        .or_else(|| alternate.into_iter().find_map(|start| choice(start, stock)));
    let Some((start, engaged)) = selected else {
        return false;
    };
    let start = at(start, depth, MoveKind::Rapid);
    assert!(connections.connect(output, start, stock, source_chord));
    if engaged {
        let _ = replay.sweep(start.xy(), end.xy(), false, false);
        let cut = at(end.xy(), depth, MoveKind::Cut);
        stock.stamp(start, cut);
        output.push(cut);
    } else {
        assert!(connections.connect(output, end, stock, source_chord));
    }
    true
}

fn recover_staged_lead(
    output: &mut Vec<PathPoint>,
    end: PathPoint,
    next: PathPoint,
    stock: &mut crate::clearance::ClearedColumns,
    replay: &mut CutReplay,
    connections: &mut Connections<'_>,
    source_chord: usize,
) -> bool {
    let check = super::entry::staged_arrival::LeadCheck {
        stock,
        domain: connections.domain,
        angles: &replay.angles,
        radius: connections.radius,
        pitch: replay.material.pitch,
        limit_deg: 1.10 * replay.aim,
        depth: end.z_chart_depth,
    };
    let Some(route) = check.staged(end.xy(), unit(sub(next.xy(), end.xy()))) else {
        return false;
    };
    for [start, finish] in [[route.start, route.prepass_end], [route.station, end.xy()]] {
        let start = at(start, end.z_chart_depth, MoveKind::Rapid);
        let finish = at(finish, end.z_chart_depth, MoveKind::Cut);
        assert!(connections.connect(output, start, stock, source_chord));
        let _ = replay.sweep(start.xy(), finish.xy(), false, false);
        stock.stamp(start, finish);
        output.push(finish);
    }
    true
}

fn tangent_arrival(
    output: &mut Vec<PathPoint>,
    end: PathPoint,
    next: Option<PathPoint>,
    stock: &mut crate::clearance::ClearedColumns,
    replay: &mut CutReplay,
    connections: &mut Connections<'_>,
    source_chord: usize,
) -> Option<bool> {
    let next = next.filter(|point| point.kind.is_cut_pass())?;
    let &[.., previous, from] = output.as_slice() else {
        return None;
    };
    if !from.kind.is_cut_pass()
        || [previous, from, end, next]
            .iter()
            .any(|point| (point.z_chart_depth - connections.depth).abs() > EPS)
    {
        return None;
    }
    let gap = distance(from.xy(), end.xy());
    let heading = unit(sub(end.xy(), from.xy()));
    if gap <= EPS
        || gap > 0.7 * connections.radius
        || dot(unit(sub(from.xy(), previous.xy())), heading) < 0.985
        || dot(heading, unit(sub(next.xy(), end.xy()))) < 0.985
        || !connections.domain.legal(from.xy(), end.xy())
    {
        return None;
    }
    let chord = output.len();
    let loaded = if stock.clear_link(from.xy(), end.xy(), connections.depth) {
        connections.record_travel_stock(output);
        if !connections.section_clear(from.xy(), end.xy()) {
            return None;
        }
        let lead = at(end.xy(), connections.depth, MoveKind::Lead);
        if connections.replace_clear_run(
            output,
            lead,
            stock,
            source_chord,
            crate::eval::posted_block_seconds(from, lead, stock.model),
        ) {
            return Some(false);
        }
        output.push(lead);
        false
    } else {
        if !replay
            .committed_climb(stock, from.xy(), end.xy(), connections.depth, false)
            .ok()?
        {
            return None;
        }
        // A loaded lead is a recovery for a blocked arrival. When the
        // original start is already accessible, keep the original cuts.
        if stock.clear_arrival(end.xy(), connections.depth) {
            return None;
        }
        let cut = at(end.xy(), connections.depth, MoveKind::Cut);
        let _ = replay.sweep(from.xy(), cut.xy(), false, false);
        stock.stamp(from, cut);
        output.push(cut);
        true
    };
    connections.tangents.push(LeadTag {
        first_chord: chord,
        last_chord: chord,
    });
    Some(loaded)
}

/// Final route certificate, based on the emitted sweep history rather than
/// the stock that the kernel expected at the start of an isolated level.
#[derive(Default, serde::Serialize)]
pub(crate) struct LinkChecks {
    pub wall_ms: f64,
    checked_routes: usize,
    shortened_descents: usize,
    shortened_entry_groups: usize,
    shortened_entry_air_mm: f64,
    shortened_slot_entries: Vec<[PathPoint; 2]>,
    direct_returns: usize,
    collapsed_transfer_chords: usize,
    pub(crate) uncertified_chords: Vec<usize>,
    blocked_arrivals: Vec<BlockedArrival>,
    pub(crate) omitted_cut_mm: f64,
    pub(crate) omitted_cut_chords: usize,
    input_cut_chords: usize,
    omitted_chords: Vec<OmittedChord>,
    recorded_gaps: Vec<RecordedGap>,
    deferred_cut_chords: Vec<usize>,
    pub(crate) omitted_entry_chords: usize,
    reentered_cut_runs: usize,
    open_edge_leads: usize,
    staged_edge_leads: usize,
    rejected_cut_chords: usize,
    cut_rejections: Vec<RejectedChord>,
    restored_on_committed_stock: usize,
    deferred_leads: usize,
    clipped_arrivals: usize,
    cut_replay_ms: f64,
    entry_ms: f64,
    routing_ms: f64,
    family_order_ms: f64,
    family_order: super::order::family::FamilyOrder,
    recovery_ms: f64,
    staged_arrival_ms: f64,
    regular_returns: usize,
    certified_stay_down_fed: usize,
    certified_stay_down_rapid: usize,
    chosen_connection_s: f64,
    lifts: Vec<Lift>,
    pub(crate) boundary_fed_chords: Vec<usize>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    departures: Vec<super::wavefront::departure::Receipt>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    bite_blocks: Vec<PostedBiteBlock>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    input_cut_edges: Vec<SourceCutEdge>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    posted_cut_map: Vec<PostedCutEdge>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    posted_noncuts_map: Vec<PostedNonCutEdge>,
    departure_ms: f64,
    tangent_connections: usize,
    lower_shelf_lifts: usize,
}

#[derive(serde::Serialize)]
struct BlockedArrival {
    source_chord: usize,
    destination: Point,
    depth: f64,
}

#[derive(serde::Serialize)]
struct OmittedChord {
    source_chord: usize,
    from: PathPoint,
    to: PathPoint,
    reason: &'static str,
}

#[derive(serde::Serialize)]
struct PostedBiteBlock {
    source_chord: usize,
    first_chord: Option<usize>,
    last_chord: Option<usize>,
    refusal: Option<&'static str>,
}

#[derive(serde::Serialize)]
struct SourceCutEdge {
    source_chord: usize,
    from: PathPoint,
    to: PathPoint,
}

#[derive(serde::Serialize)]
struct PostedCutEdge {
    source_chord: usize,
    posted_chord: usize,
}

#[derive(serde::Serialize)]
struct PostedNonCutEdge {
    source_chord: usize,
    posted_chord: usize,
    reason: &'static str,
}

#[derive(serde::Serialize)]
struct RecordedGap {
    pass_first_chord: usize,
    first_chord: usize,
    last_chord: usize,
    length_mm: f64,
    area_mm2: f64,
    reason: &'static str,
}

const MAX_DEFERRED_LEADS_PER_LEVEL: usize = 32;

fn recorded_gaps(
    omitted: &[OmittedChord],
    material: &super::Material,
    pass_start: impl Fn(usize) -> usize,
    source: impl Fn(usize) -> usize,
) -> Vec<RecordedGap> {
    let mut gaps: Vec<RecordedGap> = Vec::new();
    let mut counted = std::collections::BTreeSet::new();
    for chord in omitted {
        let a = chord.from.xy();
        let b = chord.to.xy();
        let length_mm = distance(a, b);
        let area_mm2 = material
            .residue_near(lerp(a, b, 0.5), material.radius + length_mm / 2.0)
            .filter(|&p| {
                super::geometry::segment_distance(p, a, b) <= material.radius
                    && counted.insert(p.map(f64::to_bits))
            })
            .count() as f64
            * material.pitch.powi(2);
        let index = source(chord.source_chord);
        let pass_first_chord = pass_start(chord.source_chord);
        if let Some(gap) = gaps.last_mut().filter(|gap| {
            gap.pass_first_chord == pass_first_chord
                && gap.last_chord + 1 == index
                && gap.reason == chord.reason
        }) {
            gap.last_chord = index;
            gap.length_mm += length_mm;
            gap.area_mm2 += area_mm2;
        } else {
            gaps.push(RecordedGap {
                pass_first_chord,
                first_chord: index,
                last_chord: index,
                length_mm,
                area_mm2,
                reason: chord.reason,
            });
        }
    }
    gaps
}

#[derive(serde::Serialize)]
struct RejectedChord {
    source_chord: usize,
    section: CutRejection,
    committed: CutRejection,
}

#[derive(serde::Serialize)]
struct Lift {
    source_chord: usize,
    from: PathPoint,
    to: PathPoint,
    transit_z: f64,
    reason: &'static str,
    failing_point: Option<Point>,
    stay_down_s: Option<f64>,
    lift_s: f64,
}

pub(super) fn at(xy: Point, z_chart_depth: f64, kind: MoveKind) -> PathPoint {
    PathPoint {
        x: xy[0],
        y: xy[1],
        z_chart_depth,
        kind,
    }
}

fn cut_lead(
    output: &mut Vec<PathPoint>,
    stock: &mut crate::clearance::ClearedColumns,
    replay: &mut CutReplay,
    start: PathPoint,
    finish: PathPoint,
) {
    let _ = replay.sweep(start.xy(), finish.xy(), false, false);
    stock.stamp(start, finish);
    output.push(finish);
}

fn same_pose(a: PathPoint, b: PathPoint) -> bool {
    a.xy() == b.xy() && (a.z_chart_depth - b.z_chart_depth).abs() <= EPS
}

fn swept_edge(a: PathPoint, b: PathPoint) -> [[u64; 3]; 2] {
    let key = |p: PathPoint| {
        [p.x, p.y, p.z_chart_depth].map(|axis| if axis == 0.0 { 0 } else { axis.to_bits() })
    };
    let mut pair = [key(a), key(b)];
    pair.sort_unstable();
    pair
}

/// Dry-run a closed bite insertion before changing the posted path or stock.
/// Each nominal-radius link repeats an already emitted complete floor sweep.
fn replay_bite_block(
    block: &[PathPoint],
    output: &[PathPoint],
    stock: &crate::clearance::ClearedColumns,
    section: &CutReplay,
    travel: Option<&crate::eval::SectionTravelStock>,
    domain: &crate::eval::TravelDomain,
    depth: f64,
    finishing: impl Fn(PathPoint, PathPoint) -> bool,
) -> Result<(crate::clearance::ClearedColumns, CutReplay), &'static str> {
    let (Some(&start), Some(&end)) = (block.first(), block.last()) else {
        return Err("empty bite replay");
    };
    if !same_pose(start, end) {
        return Err("bite does not return to its committed station");
    }
    let on_floor = |point: PathPoint| (point.z_chart_depth - depth).abs() <= EPS;
    let needed: std::collections::HashSet<_> = block
        .windows(2)
        .filter(|pair| pair[1].kind == MoveKind::Link)
        .map(|pair| swept_edge(pair[0], pair[1]))
        .collect();
    let full_sweep = |a: PathPoint, b: PathPoint| {
        on_floor(a)
            && on_floor(b)
            && stock.station_on_full_sweep(a, b, a.xy(), depth)
            && stock.station_on_full_sweep(a, b, b.xy(), depth)
    };
    let mut swept: std::collections::HashSet<_> = output
        .windows(2)
        .filter(|pair| pair[1].kind.is_cut_pass())
        .filter_map(|pair| {
            let [a, b] = [pair[0], pair[1]];
            let edge = swept_edge(a, b);
            (needed.contains(&edge) && full_sweep(a, b)).then_some(edge)
        })
        .collect();
    let mut trial_stock = stock.clone();
    let mut trial_section = section.clone();
    let mut trial_travel = travel.cloned();
    for pair in block.windows(2) {
        let [a, b] = [pair[0], pair[1]];
        if !on_floor(a) || !on_floor(b) || !domain.legal(a.xy(), b.xy()) {
            return Err("bite left the posted centre or protected-stock domain");
        }
        if b.kind.is_cut_pass() {
            let finishing = finishing(a, b);
            trial_section
                .sweep(a.xy(), b.xy(), true, finishing)
                .map_err(|_| "bite failed the intrinsic section cut certificate")?;
            trial_section
                .committed_climb(&trial_stock, a.xy(), b.xy(), depth, finishing)
                .map_err(|_| "bite failed the posted scheduled-stock cut certificate")?;
            trial_stock.stamp(a, b);
            if let Some(section) = &mut trial_travel {
                section.stamp(a, b);
            }
            let edge = swept_edge(a, b);
            if needed.contains(&edge) && full_sweep(a, b) {
                swept.insert(edge);
            }
        } else if b.kind != MoveKind::Link
            || !(swept.contains(&swept_edge(a, b))
                || trial_travel.as_ref().is_some_and(|section| {
                    section.fed_travel_clear_at_true_radius(a.xy(), b.xy())
                        && (trial_stock.retraces_cut(a.xy(), b.xy(), depth)
                            || trial_stock.clear_fed_strip(a.xy(), b.xy(), depth))
                }))
        {
            return Err("bite travel has no previously emitted exact floor sweep");
        }
    }
    Ok((trial_stock, trial_section))
}

pub(super) fn lifted_path(
    from: PathPoint,
    target: PathPoint,
    stock: &crate::clearance::ClearedColumns,
    transit: f64,
    across: impl IntoIterator<Item = Point>,
) -> Vec<PathPoint> {
    let stock_top = stock.model.blank_max[2] + LINK_MARGIN;
    // The axial arrival proof can touch the edge of an earlier cutter
    // column. Promote only the suffix above the inflated stock certificate.
    // The original stock-bound policy also applies to the tip trajectory.
    let rapid_axial_z = |p| {
        if stock.outside_blank(p, p) {
            stock.clear_height(p, p, LINK_MARGIN) + LINK_MARGIN
        } else {
            stock_top
        }
    };
    let mut path = Vec::with_capacity(5);
    let release = rapid_axial_z(from.xy());
    if from.z_chart_depth < release {
        path.push(at(from.xy(), transit.min(release), MoveKind::Link));
    }
    path.push(at(from.xy(), transit, MoveKind::Retract));
    let mut a = from.xy();
    for b in across {
        let lateral_kind = if transit >= stock_top || stock.outside_blank(a, b) {
            MoveKind::Rapid
        } else {
            MoveKind::Link
        };
        path.push(at(b, transit, lateral_kind));
        a = b;
    }
    let approach = rapid_axial_z(target.xy());
    if target.z_chart_depth < approach {
        path.push(at(target.xy(), transit.min(approach), MoveKind::Rapid));
        path.push(at(target.xy(), target.z_chart_depth, MoveKind::Link));
    } else {
        path.push(at(target.xy(), target.z_chart_depth, MoveKind::Rapid));
    }
    path
}

fn transfer_height(
    from: PathPoint,
    to: PathPoint,
    stock: &crate::clearance::ClearedColumns,
) -> f64 {
    let end_height = from.z_chart_depth.max(to.z_chart_depth);
    let clearance = stock.clear_height(from.xy(), to.xy(), LINK_MARGIN) + LINK_MARGIN;
    if clearance > end_height {
        clearance.max(end_height + 1.0)
    } else {
        end_height
    }
}

fn append(output: &mut Vec<PathPoint>, points: impl IntoIterator<Item = PathPoint>) {
    for point in points {
        if !same_pose(*output.last().unwrap(), point) {
            output.push(point);
        }
    }
}

struct Connections<'a> {
    domain: &'a crate::eval::TravelDomain,
    travel_stock: Option<crate::eval::SectionTravelStock>,
    travel_stock_cursor: usize,
    require_clear_capsule: bool,
    planar_transfer: Option<super::wavefront::PlanarTransfer>,
    radius: f64,
    depth: f64,
    router: Router,
    lifts: Vec<Lift>,
    fed: usize,
    rapid: usize,
    seconds: f64,
    boundary_fed_chords: Vec<usize>,
    tangents: Vec<LeadTag>,
    lower_shelves: usize,
    routing_ms: f64,
    return_lanes: Vec<bool>,
    regular_returns: usize,
}

/// Find a source transfer followed by cutting. A synthetic descent is the
/// third block of the planner's retract/rapid/plunge triple. Native entry
/// blocks and all cut chords remain outside the transfer.
fn transfer_end(path: &[PathPoint], first: usize, depth: f64) -> Option<usize> {
    let (end, has_retract) = next_floor_cut(path, first, depth)?;
    has_retract.then_some(end)
}

fn next_floor_cut(path: &[PathPoint], first: usize, depth: f64) -> Option<(usize, bool)> {
    let mut i = first;
    let mut has_retract = false;
    while let Some(p) = path.get(i) {
        match p.kind {
            MoveKind::Retract => has_retract = true,
            MoveKind::Rapid | MoveKind::Link | MoveKind::Lead => {}
            MoveKind::Plunge
                if i >= first + 2
                    && path[i - 1].kind == MoveKind::Rapid
                    && path[i - 2].kind == MoveKind::Retract
                    && path[i - 1].xy() == p.xy()
                    && path[i - 2].z_chart_depth == path[i - 1].z_chart_depth => {}
            _ => break,
        }
        i += 1;
    }
    (i > first
        && path.get(i).is_some_and(|p| p.kind.is_cut_pass())
        && (path[i - 1].z_chart_depth - depth).abs() <= EPS)
        .then_some((i, has_retract))
}

impl Connections<'_> {
    fn bridge_floor(
        &mut self,
        output: &mut Vec<PathPoint>,
        source: &[PathPoint],
        stock: &crate::clearance::ClearedColumns,
    ) -> bool {
        let [from, .., target] = source else {
            return false;
        };
        self.record_travel_stock(output);
        let clear = |a, b| {
            self.domain.legal(a, b)
                && (stock.clear_link(a, b, self.depth) && self.section_clear(a, b)
                    || self.travel_stock.as_ref().is_some_and(|section| {
                        section.fed_travel_clear_at_true_radius(a, b)
                            && (stock.retraces_cut(a, b, self.depth)
                                || stock.clear_fed_strip(a, b, self.depth))
                    }))
        };
        let distance = distance(from.xy(), target.xy());
        if distance > super::wavefront::TRACKED_BRIDGE_RADII * self.radius {
            return false;
        }
        let end_height = self.depth + 1.0;
        let transit =
            end_height.max(stock.clear_height(from.xy(), target.xy(), LINK_MARGIN) + LINK_MARGIN);
        let lifted = lifted_path(*from, *target, stock, transit, [target.xy()]);
        let price = |route: &[PathPoint]| {
            std::iter::once(from)
                .chain(route)
                .zip(route)
                .map(|(&a, &b)| crate::eval::posted_block_seconds(a, b, stock.model))
                .sum::<f64>()
        };
        let mut best_time = price(&lifted);
        let mut best = None;
        let mut offer = |waypoints: &[PathPoint]| {
            let route: Vec<_> = waypoints
                .iter()
                .filter(|p| (p.z_chart_depth - self.depth).abs() <= EPS)
                .scan(from.xy(), |previous, p| {
                    let next = p.xy();
                    let take = (next != *previous).then(|| at(next, self.depth, MoveKind::Link));
                    *previous = next;
                    Some(take)
                })
                .flatten()
                .collect();
            let time = price(&route);
            if time >= best_time {
                return;
            }
            let mut length = 0.0;
            for (a, b) in std::iter::once(from).chain(&route).zip(&route) {
                length += super::geometry::distance(a.xy(), b.xy());
                if length > super::wavefront::TRACKED_BRIDGE_RADII * self.radius
                    || !clear(a.xy(), b.xy())
                {
                    return;
                }
            }
            best_time = time;
            best = Some(route);
        };
        offer(&[*target]);
        let floor_prefix = source[1..source.len() - 1]
            .iter()
            .take_while(|p| (p.z_chart_depth - self.depth).abs() <= EPS);
        for &via in floor_prefix.take(8) {
            offer(&[via, *target]);
        }
        offer(&source[1..]);
        let Some(route) = best else {
            return false;
        };
        self.seconds += best_time;
        self.fed += usize::from(!route.is_empty());
        for point in route {
            let last = output.last().copied().unwrap_or(*from);
            if !stock.clear_link(last.xy(), point.xy(), self.depth)
                || !self.section_clear(last.xy(), point.xy())
            {
                self.boundary_fed_chords.push(output.len());
            }
            output.push(point);
        }
        true
    }

    fn record_travel_stock(&mut self, output: &[PathPoint]) {
        if let Some(section) = &mut self.travel_stock {
            for chord in output[self.travel_stock_cursor..].windows(2) {
                section.stamp(chord[0], chord[1]);
            }
            self.travel_stock_cursor = output.len().saturating_sub(1);
        }
    }

    fn section_clear(&self, from: Point, to: Point) -> bool {
        self.travel_stock
            .as_ref()
            .is_none_or(|stock| stock.clear(from, to))
    }

    fn replace_clear_run(
        &mut self,
        output: &mut Vec<PathPoint>,
        target: PathPoint,
        stock: &crate::clearance::ClearedColumns,
        source_chord: usize,
        source_seconds: f64,
    ) -> bool {
        let start = output.len();
        let seconds = self.seconds;
        let (fed, rapid, lower_shelves, regular_returns) = (
            self.fed,
            self.rapid,
            self.lower_shelves,
            self.regular_returns,
        );
        let lifts = self.lifts.len();
        let boundary = self.boundary_fed_chords.len();
        if self.connect(output, target, stock, source_chord)
            && self.seconds - seconds < source_seconds
        {
            return true;
        }
        output.truncate(start);
        self.seconds = seconds;
        self.fed = fed;
        self.rapid = rapid;
        self.lower_shelves = lower_shelves;
        self.regular_returns = regular_returns;
        self.lifts.truncate(lifts);
        self.boundary_fed_chords.truncate(boundary);
        false
    }

    fn connect(
        &mut self,
        output: &mut Vec<PathPoint>,
        target: PathPoint,
        stock: &crate::clearance::ClearedColumns,
        source_chord: usize,
    ) -> bool {
        let started = std::time::Instant::now();
        self.record_travel_stock(output);
        let connected = self.choose_connection(output, target, stock, source_chord);
        self.routing_ms += started.elapsed().as_secs_f64() * 1000.0;
        connected
    }

    fn choose_connection(
        &mut self,
        output: &mut Vec<PathPoint>,
        target: PathPoint,
        stock: &crate::clearance::ClearedColumns,
        source_chord: usize,
    ) -> bool {
        let from = *output.last().unwrap();
        if same_pose(from, target) {
            return true;
        }
        let regular = self
            .return_lanes
            .get(source_chord)
            .copied()
            .unwrap_or(false)
            && from.kind.is_cut_pass();
        let in_lane = |route: &[Point]| {
            !regular
                || route.iter().all(|&p| {
                    super::geometry::segment_distance(p, from.xy(), target.xy()) <= self.radius
                })
        };
        let seconds = |points: &[PathPoint]| {
            std::iter::once(from)
                .chain(points.iter().copied())
                .zip(points.iter().copied())
                .map(|(a, b)| crate::eval::posted_block_seconds(a, b, stock.model))
                .sum::<f64>()
        };
        let mut lowered = false;
        let lift = stock
            .clear_arrival(target.xy(), target.z_chart_depth)
            .then(|| {
                let end_height = from.z_chart_depth.max(target.z_chart_depth);
                let clear = stock.clear_height(from.xy(), target.xy(), LINK_MARGIN) + LINK_MARGIN;
                // Match the adaptive linker's minimum lift when clearance
                // requires a rise above a pair of in-level stations.
                let section_blocks_direct = self.travel_stock.as_ref().is_some_and(|section| {
                    section.at_plane(end_height)
                        && from.xy() != target.xy()
                        && !section.clear(from.xy(), target.xy())
                });
                let transit = if clear > end_height || section_blocks_direct {
                    clear.max(end_height + 1.0)
                } else {
                    end_height
                };
                let direct = lifted_path(from, target, stock, transit, [target.xy()]);
                let shelf = stock
                    .clear_height(from.xy(), from.xy(), LINK_MARGIN)
                    .max(stock.clear_height(target.xy(), target.xy(), LINK_MARGIN))
                    + LINK_MARGIN;
                let shelf = shelf.max(end_height + 1.0);
                if shelf + 0.2 < transit
                    && let Search::Found(route) = self.router.search(
                        stock,
                        self.domain,
                        from.xy(),
                        target.xy(),
                        shelf - LINK_MARGIN,
                        self.radius,
                    )
                    && in_lane(&route)
                {
                    let lower = lifted_path(from, target, stock, shelf, route);
                    if seconds(&lower) < seconds(&direct) {
                        lowered = true;
                        return lower;
                    }
                }
                direct
            });
        let lift_s = lift.as_ref().map(|path| seconds(path));
        let mut stay_down_s = None;
        let (reason, failing_point) = if (from.z_chart_depth - self.depth).abs() <= EPS
            && (target.z_chart_depth - self.depth).abs() <= EPS
        {
            if let Some(planar) = &mut self.planar_transfer {
                planar.sync(output);
            }
            let section_stock = self.travel_stock.as_ref();
            let section_clear = |a, b| section_stock.is_none_or(|stock| stock.clear(a, b));
            let clear_fed = |a, b| {
                !self.require_clear_capsule
                    && self
                        .planar_transfer
                        .as_ref()
                        .is_none_or(|planar| planar.allows(stock, a, b))
                    && (stock.retraces_cut(a, b, self.depth)
                        || stock.clear_fed_strip(a, b, self.depth)
                        || stock.exterior_leg(a, b, self.depth))
            };
            let clear = |a, b| {
                self.domain.legal(a, b)
                    && (stock.clear_link(a, b, self.depth) || clear_fed(a, b))
                    && section_clear(a, b)
            };
            let keep_route = |route: &[Point]| {
                in_lane(route)
                    && std::iter::once(from.xy())
                        .chain(route.iter().copied())
                        .zip(route.iter().copied())
                        .all(|(a, b)| section_clear(a, b))
            };
            let kind = |a, b| {
                if stock.outside_blank(a, b) && stock.clear_link(a, b, self.depth) {
                    MoveKind::Rapid
                } else {
                    MoveKind::Link
                }
            };
            let rate_route = |route: &[Point]| {
                std::iter::once(from.xy())
                    .chain(route.iter().copied())
                    .zip(route.iter().copied())
                    .map(|(a, b)| {
                        crate::eval::posted_block_seconds(
                            at(a, self.depth, MoveKind::Link),
                            at(b, self.depth, kind(a, b)),
                            stock.model,
                        )
                    })
                    .sum::<f64>()
            };
            let mut search = if clear(from.xy(), target.xy()) {
                Search::Found(vec![target.xy()])
            } else {
                self.router.with_retrace(
                    stock,
                    self.domain,
                    from.xy(),
                    target.xy(),
                    self.depth,
                    self.radius,
                )
            };
            if distance(from.xy(), target.xy()) > self.radius
                && !stock.outside_blank(from.xy(), target.xy())
            {
                for candidate in self.router.around_blank(
                    stock,
                    self.domain,
                    from.xy(),
                    target.xy(),
                    self.depth,
                    self.radius,
                ) {
                    if keep_route(&candidate)
                        && !matches!(&search, Search::Found(route) if keep_route(route) && rate_route(route) <= rate_route(&candidate))
                    {
                        search = Search::Found(candidate);
                    }
                }
            }
            match search {
                Search::Found(route) if in_lane(&route) => {
                    if let Some((a, b)) = std::iter::once(from.xy())
                        .chain(route.iter().copied())
                        .zip(route.iter().copied())
                        .find(|&(a, b)| !clear(a, b))
                    {
                        ("certificate_failed", Some(blocked_at(a, b, clear)))
                    } else {
                        let mut a = from.xy();
                        let route = route
                            .into_iter()
                            .map(|b| {
                                let kind = kind(a, b);
                                a = b;
                                at(b, self.depth, kind)
                            })
                            .collect::<Vec<_>>();
                        let time = seconds(&route);
                        if lift_s.is_none_or(|lift| time <= lift) {
                            if route.iter().any(|p| p.kind == MoveKind::Link) {
                                self.fed += 1;
                            } else {
                                self.rapid += 1;
                            }
                            self.seconds += time;
                            self.regular_returns += usize::from(regular);
                            for point in route {
                                let last = *output.last().unwrap();
                                if !same_pose(last, point) {
                                    if point.kind == MoveKind::Link
                                        && !stock.clear_link(last.xy(), point.xy(), self.depth)
                                    {
                                        self.boundary_fed_chords.push(output.len());
                                    }
                                    output.push(point);
                                }
                            }
                            return true;
                        }
                        stay_down_s = Some(time);
                        ("route_slower_than_lift", None)
                    }
                }
                Search::Found(_) => ("outside_family_return_lane", None),
                Search::Blocked(at) => ("certificate_failed", Some(at)),
                Search::Disconnected => ("no_cleared_route", None),
                Search::Budget => ("route_search_budget", None),
            }
        } else {
            ("axial_access_required", None)
        };
        let Some(path) = lift else {
            return false;
        };
        let lift_s = lift_s.unwrap();
        self.seconds += lift_s;
        self.regular_returns += usize::from(regular);
        self.lower_shelves += usize::from(lowered);
        let transit_z = path
            .iter()
            .map(|p| p.z_chart_depth)
            .fold(f64::NEG_INFINITY, f64::max);
        if transit_z > from.z_chart_depth + EPS {
            self.lifts.push(Lift {
                source_chord,
                from,
                to: target,
                transit_z,
                reason,
                failing_point,
                stay_down_s,
                lift_s,
            });
        }
        append(output, path);
        true
    }
}

impl super::Planned {
    /// Connect independently planned level fragments using the committed
    /// stock snapshot from before the destination level ran. The assembler
    /// skips only air moves at either end of the two fragments.
    pub(crate) fn incoming_transfer(
        &self,
        stock: &crate::clearance::ClearedColumns,
        (departure_chord, from): (usize, PathPoint),
    ) -> Option<IncomingTransfer> {
        let &first = self.after_path.first()?;
        let (landing_chord, target) = self
            .after_path
            .get(1)
            .copied()
            .filter(|p| {
                matches!(p.kind, MoveKind::Rapid | MoveKind::Link)
                    && p.xy() == first.xy()
                    && p.z_chart_depth < first.z_chart_depth
                    && stock.clear_arrival(p.xy(), p.z_chart_depth)
            })
            .map_or((0, first), |p| (1, p));
        if !stock.clear_arrival(target.xy(), target.z_chart_depth) {
            return None;
        }
        let transit = transfer_height(from, target, stock);
        let mut path = vec![from];
        append(
            &mut path,
            lifted_path(from, target, stock, transit, [target.xy()]),
        );
        Some(IncomingTransfer {
            departure_chord,
            landing_chord,
            transit_z: transit,
            path,
        })
    }

    pub(crate) fn departure_station(&self) -> Option<(usize, PathPoint)> {
        let last = self.after_path.len().checked_sub(1)?;
        if let Some(before) = last.checked_sub(1)
            && self.after_path[last].kind == MoveKind::Retract
            && self.after_path[last].xy() == self.after_path[before].xy()
        {
            Some((before, self.after_path[before]))
        } else {
            Some((last, self.after_path[last]))
        }
    }

    pub(crate) fn plan_wall_ms(&self) -> f64 {
        self.plan_wall_ms
    }

    pub(crate) fn add_preparation_time(&mut self, elapsed_ms: f64) {
        self.plan_wall_ms += elapsed_ms;
    }

    pub(crate) fn certify_links(
        &mut self,
        level: &crate::section::Level,
        stock: &mut crate::clearance::ClearedColumns,
    ) -> Result<LinkChecks, String> {
        let started = std::time::Instant::now();
        let mut stats = LinkChecks::default();
        let source_path = std::mem::take(&mut self.after_path);
        let Some(&anchor) = source_path.first() else {
            return Ok(stats);
        };
        let trace_cut_coverage = std::env::var_os("S5_TRACE_CUT_COVERAGE").is_some();
        if trace_cut_coverage {
            stats.input_cut_edges = source_path
                .windows(2)
                .enumerate()
                .filter_map(|(i, pair)| {
                    pair[1].kind.is_cut_pass().then_some(SourceCutEdge {
                        source_chord: i + 1,
                        from: pair[0],
                        to: pair[1],
                    })
                })
                .collect();
        }
        let order_started = std::time::Instant::now();
        let schedule = if self.bite_receipts.is_empty() {
            super::order::family::arrange(
                &source_path,
                &self.pass_tags,
                &level.before_path,
                stock,
                level.tool_radius,
            )
        } else {
            // A bite's starts and stock certificate depend on its source pass.
            None
        };
        let (original, source_order) = if let Some(schedule) = schedule {
            stats.family_order = schedule.stats;
            (schedule.path, Some(schedule.source))
        } else {
            (source_path, None)
        };
        stats.family_order_ms = order_started.elapsed().as_secs_f64() * 1000.0;
        let to_source = |i: usize| source_order.as_ref().map_or(Some(i), |order| order[i]);
        stats.input_cut_chords = original[1..]
            .iter()
            .filter(|p| p.kind.is_cut_pass())
            .count();
        let frame = if self.wavefront.is_some() && super::wavefront::bites_enabled() {
            super::wavefront::certificate_frame(level)
        } else {
            None
        };
        let mut replay = CutReplay::new(level, frame)?;
        let mut output = vec![anchor];
        let mut remap = vec![0_usize; original.len()];
        let domain = crate::eval::TravelDomain::new(&level.section, level.tool_radius);
        let mut connections = Connections {
            domain: &domain,
            travel_stock: self
                .wavefront
                .as_ref()
                .map(|_| match frame {
                    Some(frame) => crate::eval::SectionTravelStock::with_frame(level, frame),
                    None => crate::eval::SectionTravelStock::new(level, &original),
                })
                .transpose()?,
            travel_stock_cursor: 0,
            require_clear_capsule: self
                .wavefront
                .as_ref()
                .is_some_and(|stats| stats.closed_regions || stats.exterior_rim),
            planar_transfer: self
                .wavefront
                .as_ref()
                .map(|_| super::wavefront::PlanarTransfer::new(level))
                .transpose()?,
            radius: level.tool_radius,
            depth: level.depth,
            router: Router::default(),
            lifts: Vec::new(),
            fed: 0,
            rapid: 0,
            seconds: 0.0,
            boundary_fed_chords: Vec::new(),
            tangents: Vec::new(),
            lower_shelves: 0,
            routing_ms: 0.0,
            return_lanes: super::order::family::return_lanes(&original, level.tool_radius),
            regular_returns: 0,
        };
        let on_floor = |p: PathPoint| (p.z_chart_depth - level.depth).abs() <= EPS;
        let planar_link = |a: PathPoint, b: PathPoint| {
            on_floor(a)
                && on_floor(b)
                && matches!(b.kind, MoveKind::Link | MoveKind::Rapid | MoveKind::Lead)
                && a.xy() != b.xy()
        };
        let inline_retrace = self
            .inline_transfers
            .iter()
            .flat_map(|span| span.retrace.iter())
            .map(|[a, b]| (a.map(f64::to_bits), b.map(f64::to_bits)))
            .collect::<std::collections::BTreeSet<_>>();
        let mut kept = vec![false; original.len()];
        let mut floor_joins = std::collections::BTreeSet::new();
        let track_joins = self.tracks_levels() && super::wavefront::tracked_bridges_enabled();
        let tagged_cut = |index| {
            to_source(index).is_some_and(|source| {
                self.pass_tags
                    .iter()
                    .any(|tag| (tag.first_chord..=tag.last_chord).contains(&source))
            })
        };
        let open_front = |index| {
            self.wavefront.is_some()
                && to_source(index).is_some_and(|chord| {
                    self.pass_tags.iter().any(|tag| {
                        tag.family == crate::section::PassFamily::OneWayOffset
                            && (tag.first_chord..=tag.last_chord).contains(&chord)
                    })
                })
        };
        let inline_cut = |i| {
            to_source(i).is_some_and(|source| {
                self.inline_transfers
                    .iter()
                    .any(|span| source > span.source_chord && source <= span.landing_chord)
            })
        };
        let mut changed_cut_history = false;
        let mut attempted_staged = false;
        let finishes = self
            .finish_stretches
            .iter()
            .map(|s| (s.from.map(f64::to_bits), s.to.map(f64::to_bits)))
            .collect::<std::collections::BTreeSet<_>>();
        let recheck = |a: PathPoint, b: PathPoint| {
            finishes.contains(&(a.xy().map(f64::to_bits), b.xy().map(f64::to_bits)))
        };
        let next_bite = |index| {
            self.bite_receipts.get(
                self.bite_receipts
                    .partition_point(|block| block.landing_chord < index),
            )
        };
        // A subsequent bite is allowed to reuse the emitted swath of these
        // cuts. Preserve their source motions during the ordinary air-cut pass.
        let bite_support: std::collections::HashSet<_> = self
            .bite_receipts
            .iter()
            .filter_map(|bite| original.get(bite.source_chord..=bite.landing_chord))
            .flat_map(|block| block.windows(2))
            .filter(|pair| pair[1].kind == MoveKind::Link)
            .map(|pair| swept_edge(pair[0], pair[1]))
            .collect();
        let mut i = 1;
        while i < original.len() {
            if let Some(bite) = next_bite(i).filter(|bite| bite.source_chord < i) {
                let end = bite.landing_chord.min(original.len() - 1);
                let route = &original[i - 1..=end];
                let checked = if bite.source_chord != i - 1 || end != bite.landing_chord {
                    Err("bite replay does not cover its whole committed block")
                } else if frame.is_some() {
                    connections.record_travel_stock(&output);
                    replay_bite_block(
                        route,
                        &output,
                        stock,
                        &replay,
                        connections.travel_stock.as_ref(),
                        &domain,
                        level.depth,
                        recheck,
                    )
                } else {
                    Err("posted section cut replay unavailable")
                };
                let checked = checked.and_then(|trial| {
                    let anchor = route[0];
                    if output.last().is_some_and(|&p| same_pose(p, anchor))
                        || connections.connect(
                            &mut output,
                            at(anchor.xy(), anchor.z_chart_depth, MoveKind::Link),
                            stock,
                            bite.source_chord,
                        )
                    {
                        Ok(trial)
                    } else {
                        Err("bite has no certified connection to its committed station")
                    }
                });
                let mut receipt = PostedBiteBlock {
                    source_chord: bite.source_chord,
                    first_chord: None,
                    last_chord: None,
                    refusal: None,
                };
                match checked {
                    Ok((trial_stock, trial_section)) => {
                        *stock = trial_stock;
                        replay = trial_section;
                        receipt.first_chord = Some(output.len());
                        for j in i..=end {
                            let to = original[j];
                            remap[j] = output.len();
                            if to.kind == MoveKind::Link {
                                let from = original[j - 1];
                                connections.boundary_fed_chords.push(output.len());
                                connections.seconds +=
                                    crate::eval::posted_block_seconds(from, to, stock.model);
                                connections.fed += usize::from(from.kind != MoveKind::Link);
                            }
                            output.push(to);
                            kept[j] = true;
                        }
                        receipt.last_chord = Some(output.len() - 1);
                    }
                    Err(reason) => {
                        receipt.refusal = Some(reason);
                        remap[i..=end].fill(output.len() - 1);
                        for j in i..=end {
                            let [from, to] = [original[j - 1], original[j]];
                            if to.kind.is_cut_pass() {
                                stats.omitted_cut_mm += distance(from.xy(), to.xy());
                                stats.omitted_cut_chords += 1;
                                stats.rejected_cut_chords += 1;
                                stats.omitted_chords.push(OmittedChord {
                                    source_chord: j,
                                    from,
                                    to,
                                    reason,
                                });
                            }
                        }
                        changed_cut_history = true;
                    }
                }
                stats.bite_blocks.push(receipt);
                attempted_staged = false;
                i = end + 1;
                continue;
            }
            // An ordinary recovery or route cannot consume any part of the
            // next committed bite insertion.
            let ordinary = &original[..next_bite(i).map_or(original.len(), |bite| {
                bite.source_chord.saturating_add(1).min(original.len())
            })];
            let a = original[i - 1];
            let b = original[i];
            let current = *output.last().unwrap();
            let adjacent = same_pose(current, a);
            if !a.kind.is_cut_pass() || adjacent {
                attempted_staged = false;
            }
            if track_joins
                && adjacent
                && a.kind.is_cut_pass()
                && on_floor(a)
                && !b.kind.is_cut_pass()
                && let Some((end, _)) = next_floor_cut(ordinary, i, level.depth)
                && tagged_cut(i - 1)
                && tagged_cut(end)
                && connections.bridge_floor(&mut output, &ordinary[i - 1..end], stock)
            {
                floor_joins.insert(end);
                remap[i..end].fill(output.len() - 1);
                i = end;
                continue;
            }
            if self.wavefront.is_some() && current.kind.is_cut_pass() && !b.kind.is_cut_pass() {
                let started = std::time::Instant::now();
                let transfer = super::wavefront::departure::connect(
                    ordinary,
                    i,
                    &mut output,
                    stock,
                    &domain,
                    &mut connections.travel_stock,
                    &mut connections.travel_stock_cursor,
                    level.tool_radius,
                    || {
                        let tag = to_source(i - 1).and_then(|source| {
                            self.pass_tags
                                .iter()
                                .find(|tag| (tag.first_chord..=tag.last_chord).contains(&source))
                        });
                        let Some(tag) = tag.filter(|_| adjacent && kept[i - 1]) else {
                            return 0;
                        };
                        (1..i)
                            .rev()
                            .take_while(|&j| {
                                kept[j]
                                    && original[j].kind.is_cut_pass()
                                    && remap[j].checked_add(i - 1 - j) == Some(remap[i - 1])
                                    && to_source(j).is_some_and(|source| {
                                        (tag.first_chord..=tag.last_chord).contains(&source)
                                    })
                            })
                            .count()
                    },
                );
                stats.departure_ms += started.elapsed().as_secs_f64() * 1000.0;
                if let Some(transfer) = transfer {
                    remap[i..transfer.next].fill(output.len() - 1);
                    connections.seconds += transfer.seconds;
                    connections.fed += 1;
                    connections
                        .boundary_fed_chords
                        .extend(transfer.nominal_chords);
                    stats.departures.push(transfer.receipt);
                    i = transfer.next;
                    continue;
                }
            }
            if b.kind.is_entry()
                && (!a.kind.is_entry() || (a.kind == MoveKind::Plunge && b.kind == MoveKind::Ramp))
                && let Some(prefix) =
                    super::entry::shorten::air_prefix(&ordinary[i - 1..], stock, level.depth)
            {
                let landing = i - 1 + prefix.landing;
                if connections.replace_clear_run(
                    &mut output,
                    original[landing],
                    stock,
                    i,
                    prefix.air_seconds,
                ) {
                    stats.shortened_entry_groups += 1;
                    stats.shortened_entry_air_mm +=
                        a.z_chart_depth - original[landing].z_chart_depth;
                    if prefix.slot_replay {
                        stats.shortened_slot_entries.push([a, original[landing]]);
                    }
                    remap[i..=landing].fill(output.len() - 1);
                    i = landing + 1;
                    continue;
                }
            }
            if b.kind == MoveKind::Retract
                && let Some(end) = transfer_end(ordinary, i, level.depth)
                && end - i > 3
                && domain.legal(original[end - 1].xy(), original[end - 1].xy())
                && {
                    let arrival = tangent_arrival(
                        &mut output,
                        original[end - 1],
                        ordinary.get(end).copied(),
                        stock,
                        &mut replay,
                        &mut connections,
                        end - 1,
                    );
                    changed_cut_history |= arrival == Some(true);
                    arrival.is_some()
                        || connections.connect(&mut output, original[end - 1], stock, end - 1)
                }
            {
                stats.collapsed_transfer_chords += end - i;
                remap[i..end].fill(output.len() - 1);
                i = end;
                continue;
            }
            if b.kind == MoveKind::Retract
                && let Some([across, down]) = ordinary.get(i + 1..i + 3)
                && across.kind == MoveKind::Rapid
                && down.kind == MoveKind::Plunge
                && b.z_chart_depth == across.z_chart_depth
                && across.xy() == down.xy()
            {
                let started = std::time::Instant::now();
                let tangent = tangent_arrival(
                    &mut output,
                    *down,
                    ordinary.get(i + 3).copied(),
                    stock,
                    &mut replay,
                    &mut connections,
                    i + 2,
                );
                if let Some(loaded) = tangent {
                    changed_cut_history |= loaded;
                } else if connections.connect(&mut output, *down, stock, i + 2) {
                    stats.shortened_descents += 1;
                } else if let Some(&next) = ordinary.get(i + 3)
                    && down.z_chart_depth == level.depth
                    && next.kind.is_cut_pass()
                    && recover_open_lead(
                        &mut output,
                        *down,
                        next,
                        stock,
                        &domain,
                        &mut replay,
                        &mut connections,
                        i + 2,
                    )
                {
                    stats.open_edge_leads += 1;
                    changed_cut_history = true;
                } else {
                    stats.blocked_arrivals.push(BlockedArrival {
                        source_chord: i + 2,
                        destination: down.xy(),
                        depth: down.z_chart_depth,
                    });
                }
                stats.entry_ms += started.elapsed().as_secs_f64() * 1000.0;
                remap[i..i + 3].fill(output.len() - 1);
                i += 3;
                continue;
            }
            if b.kind == MoveKind::Retract {
                if i + 1 == original.len() {
                    // Later cuts can open an exact station refused earlier.
                    // Retry only the original chords, in source order. A
                    // failed retry leaves both cutter stock models untouched.
                    let mut deferred_lead_trials = 0;
                    stats.omitted_chords.retain_mut(|omission| {
                        if inline_cut(omission.source_chord)
                            || next_bite(omission.source_chord)
                                .is_some_and(|bite| bite.source_chord < omission.source_chord)
                        {
                            return true;
                        }
                        let (from, to) = (omission.from, omission.to);
                        let finishing = recheck(from, to);
                        if !domain.legal(from.xy(), to.xy()) {
                            return true;
                        }
                        let source_chord = omission.source_chord;
                        let mut cut_from = from;
                        if stock.clear_arrival(from.xy(), level.depth)
                            && replay
                                .committed_climb(stock, from.xy(), to.xy(), level.depth, finishing)
                                .is_ok()
                        {
                            assert!(connections.connect(&mut output, from, stock, source_chord));
                        } else if deferred_lead_trials < MAX_DEFERRED_LEADS_PER_LEVEL {
                            deferred_lead_trials += 1;
                            let lead = super::entry::staged_arrival::LeadCheck {
                                stock,
                                domain: &domain,
                                angles: &replay.angles,
                                radius: level.tool_radius,
                                pitch: replay.material.pitch,
                                limit_deg: 1.10 * replay.aim,
                                depth: level.depth,
                            };
                            let source_limit = replay.aim * if finishing { 1.25 } else { 1.10 };
                            if let Some(start) =
                                lead.deferred_lead(from.xy(), to.xy(), source_limit)
                            {
                                let start = at(start, level.depth, MoveKind::Link);
                                let arrival = at(from.xy(), level.depth, MoveKind::Cut);
                                assert!(connections.connect(
                                    &mut output,
                                    start,
                                    stock,
                                    source_chord
                                ));
                                cut_lead(&mut output, stock, &mut replay, start, arrival);
                                stats.deferred_leads += 1;
                            } else if let Some(landing) = (1..8)
                                .map(|i| lerp(from.xy(), to.xy(), i as f64 / 8.0))
                                .find(|&p| {
                                    stock.clear_arrival(p, level.depth)
                                        && replay
                                            .committed_climb(
                                                stock,
                                                p,
                                                to.xy(),
                                                level.depth,
                                                finishing,
                                            )
                                            .is_ok()
                                })
                            {
                                cut_from = at(landing, level.depth, MoveKind::Link);
                                assert!(connections.connect(
                                    &mut output,
                                    cut_from,
                                    stock,
                                    source_chord
                                ));
                                omission.to = at(landing, level.depth, MoveKind::Cut);
                                stats.clipped_arrivals += 1;
                            } else {
                                return true;
                            }
                        } else {
                            return true;
                        }
                        let _ = replay.sweep(cut_from.xy(), to.xy(), false, finishing);
                        stock.stamp(cut_from, to);
                        let index = omission.source_chord;
                        kept[index] = true;
                        remap[index] = output.len();
                        output.push(to);
                        if same_pose(cut_from, from) {
                            stats.deferred_cut_chords.push(index);
                            false
                        } else {
                            true
                        }
                    });
                    stats.omitted_cut_chords = stats.omitted_chords.len();
                    stats.omitted_cut_mm = stats
                        .omitted_chords
                        .iter()
                        .map(|chord| distance(chord.from.xy(), chord.to.xy()))
                        .sum();
                }
                let current = *output.last().unwrap();
                let z = b.z_chart_depth.max(current.z_chart_depth);
                let point = at(current.xy(), z, b.kind);
                if !same_pose(current, point) {
                    let reason = if original[i + 1..].iter().any(|p| p.kind.is_entry()) {
                        "native_entry_clearance"
                    } else {
                        "terminal_safe_clearance"
                    };
                    connections.lifts.push(Lift {
                        source_chord: i,
                        from: current,
                        to: point,
                        transit_z: z,
                        reason,
                        failing_point: None,
                        stay_down_s: None,
                        lift_s: crate::eval::posted_block_seconds(current, point, stock.model),
                    });
                    output.push(point);
                }
            } else if planar_link(a, b) {
                let start = i;
                while i < ordinary.len() && planar_link(original[i - 1], original[i]) {
                    i += 1;
                }
                let end = original[i - 1];
                let route = &original[start - 1..i];
                connections.record_travel_stock(&output);
                let clear = |from, to| {
                    stock.clear_link(from, to, level.depth)
                        && connections.section_clear(from, to)
                        && (frame.is_some()
                            || replay.material.clear_capsule(
                                from,
                                to,
                                level.tool_radius + LINK_MARGIN,
                            ))
                };
                stats.checked_routes += 1;
                let keeps_inline_retrace =
                    |a: PathPoint, b: PathPoint, sections: &Connections<'_>| {
                        inline_retrace
                            .contains(&(a.xy().map(f64::to_bits), b.xy().map(f64::to_bits)))
                            && domain.legal(a.xy(), b.xy())
                            && stock.retraces_cut(a.xy(), b.xy(), level.depth)
                            && stock.clear_arrival(a.xy(), level.depth)
                            && stock.clear_arrival(b.xy(), level.depth)
                            && sections.travel_stock.as_ref().is_some_and(|section| {
                                section.fed_travel_clear_at_true_radius(a.xy(), b.xy())
                            })
                    };
                let keep_source = adjacent
                    && !connections.return_lanes[i - 1]
                    && route.windows(2).all(|p| {
                        clear(p[0].xy(), p[1].xy())
                            || keeps_inline_retrace(p[0], p[1], &connections)
                    });
                if keep_source {
                    // Price the original clear run too. It may use
                    // fewer G61 stops than the raster proposal.
                    let source_time: f64 = route
                        .windows(2)
                        .map(|p| {
                            let mut b = p[1];
                            if b.kind == MoveKind::Rapid && !stock.outside_blank(p[0].xy(), b.xy())
                            {
                                b.kind = MoveKind::Link;
                            }
                            crate::eval::posted_block_seconds(p[0], b, stock.model)
                        })
                        .sum();
                    if connections.replace_clear_run(&mut output, end, stock, i - 1, source_time) {
                        remap[start..i].fill(output.len() - 1);
                        stats.direct_returns += 1;
                        continue;
                    }
                    for j in start..i {
                        remap[j] = output.len();
                        let mut point = original[j];
                        if point.kind == MoveKind::Rapid
                            && !stock.outside_blank(original[j - 1].xy(), point.xy())
                        {
                            point.kind = MoveKind::Link;
                        }
                        if point.kind == MoveKind::Link
                            && keeps_inline_retrace(original[j - 1], point, &connections)
                        {
                            connections.boundary_fed_chords.push(output.len());
                        }
                        output.push(point);
                        kept[j] = true;
                    }
                    continue;
                }
                if ordinary.get(i).is_some_and(|p| p.kind == MoveKind::Retract) {
                    // Vacate from the actual station.
                } else if connections.connect(&mut output, end, stock, i - 1) {
                    stats.direct_returns += 1;
                } else if let Some(&next) = ordinary.get(i)
                    && next.kind.is_cut_pass()
                    && recover_open_lead(
                        &mut output,
                        end,
                        next,
                        stock,
                        &domain,
                        &mut replay,
                        &mut connections,
                        i - 1,
                    )
                {
                    stats.open_edge_leads += 1;
                    changed_cut_history = true;
                } else {
                    stats.blocked_arrivals.push(BlockedArrival {
                        source_chord: i - 1,
                        destination: end.xy(),
                        depth: end.z_chart_depth,
                    });
                }
                remap[start..i].fill(output.len() - 1);
                continue;
            } else if matches!(
                b.kind,
                MoveKind::Rapid | MoveKind::Plunge | MoveKind::Link | MoveKind::Lead
            ) {
                let started = std::time::Instant::now();
                let same_xy = current.xy() == b.xy();
                if same_xy && current.z_chart_depth <= b.z_chart_depth {
                    if !same_pose(current, b) {
                        output.push(at(b.xy(), b.z_chart_depth, MoveKind::Rapid));
                    }
                } else if connections.connect(&mut output, b, stock, i) {
                    stats.shortened_descents += usize::from(b.kind == MoveKind::Plunge);
                } else if let Some(&next) = ordinary.get(i + 1)
                    && on_floor(b)
                    && next.kind.is_cut_pass()
                    && recover_open_lead(
                        &mut output,
                        b,
                        next,
                        stock,
                        &domain,
                        &mut replay,
                        &mut connections,
                        i,
                    )
                {
                    stats.open_edge_leads += 1;
                    changed_cut_history = true;
                } else {
                    stats.blocked_arrivals.push(BlockedArrival {
                        source_chord: i,
                        destination: b.xy(),
                        depth: b.z_chart_depth,
                    });
                }
                stats.entry_ms += started.elapsed().as_secs_f64() * 1000.0;
            } else if b.kind.is_cut_pass() {
                if adjacent
                    && open_front(i)
                    && !bite_support.contains(&swept_edge(a, b))
                    && on_floor(a)
                    && on_floor(b)
                    && domain.legal(a.xy(), b.xy())
                {
                    connections.record_travel_stock(&output);
                    if connections.section_clear(a.xy(), b.xy()) {
                        let clear_capsule = stock.clear_link(a.xy(), b.xy(), level.depth);
                        let clear_fed = !connections.require_clear_capsule
                            && (stock.retraces_cut(a.xy(), b.xy(), level.depth)
                                || stock.clear_fed_strip(a.xy(), b.xy(), level.depth));
                        if clear_capsule || clear_fed {
                            if !clear_capsule {
                                connections.boundary_fed_chords.push(output.len());
                            }
                            if trace_cut_coverage && let Some(source_chord) = to_source(i) {
                                stats.posted_noncuts_map.push(PostedNonCutEdge {
                                    source_chord,
                                    posted_chord: output.len(),
                                    reason: "certified_removal_free_feed",
                                });
                            }
                            output.push(PathPoint {
                                kind: MoveKind::Link,
                                ..b
                            });
                            i += 1;
                            continue;
                        }
                    }
                }
                let recovery = std::time::Instant::now();
                let reconnect = !adjacent
                    && domain.legal(a.xy(), a.xy())
                    && stock.clear_arrival(a.xy(), a.z_chart_depth);
                let mut recovered = !adjacent
                    && !reconnect
                    && recover_open_lead(
                        &mut output,
                        a,
                        b,
                        stock,
                        &domain,
                        &mut replay,
                        &mut connections,
                        i,
                    );
                if recovered {
                    stats.open_edge_leads += 1;
                    changed_cut_history = true;
                } else if !adjacent && !reconnect && !attempted_staged {
                    attempted_staged = true;
                    let staged_at = std::time::Instant::now();
                    recovered = recover_staged_lead(
                        &mut output,
                        a,
                        b,
                        stock,
                        &mut replay,
                        &mut connections,
                        i,
                    );
                    stats.staged_arrival_ms += staged_at.elapsed().as_secs_f64() * 1000.0;
                    if recovered {
                        stats.staged_edge_leads += 1;
                        changed_cut_history = true;
                    }
                }
                if !adjacent {
                    stats.recovery_ms += recovery.elapsed().as_secs_f64() * 1000.0;
                }
                if adjacent || reconnect || recovered {
                    let started = std::time::Instant::now();
                    let finishing = recheck(a, b);
                    let inline = inline_cut(i);
                    let mut accepted = true;
                    if let Err(section) =
                        replay.sweep(a.xy(), b.xy(), changed_cut_history || inline, finishing)
                    {
                        if inline {
                            accepted = false;
                        } else {
                            match replay.committed_climb(
                                stock,
                                a.xy(),
                                b.xy(),
                                level.depth,
                                finishing,
                            ) {
                                Ok(_) => {
                                    let _ = replay.sweep(a.xy(), b.xy(), false, finishing);
                                    stats.restored_on_committed_stock += 1;
                                }
                                Err(committed) => {
                                    accepted = false;
                                    stats.cut_rejections.push(RejectedChord {
                                        source_chord: to_source(i).unwrap(),
                                        section,
                                        committed,
                                    });
                                }
                            }
                        }
                    }
                    stats.cut_replay_ms += started.elapsed().as_secs_f64() * 1000.0;
                    if accepted {
                        if reconnect {
                            assert!(connections.connect(&mut output, a, stock, i));
                            stats.reentered_cut_runs += 1;
                        }
                        stock.stamp(a, b);
                        output.push(b);
                        kept[i] = true;
                    } else {
                        stats.rejected_cut_chords += 1;
                    }
                }
                if !kept[i] {
                    stats.omitted_cut_mm += distance(a.xy(), b.xy());
                    stats.omitted_cut_chords += 1;
                    stats.omitted_chords.push(OmittedChord {
                        source_chord: i,
                        from: a,
                        to: b,
                        reason: if adjacent || reconnect || recovered {
                            "climb_or_engagement_recheck"
                        } else {
                            "no_certified_arrival"
                        },
                    });
                    changed_cut_history = true;
                }
            } else if b.kind.is_entry()
                && (adjacent || connections.connect(&mut output, a, stock, i))
            {
                replay.stamp_entry(a, b, level.depth);
                stock.stamp(a, b);
                output.push(b);
                kept[i] = true;
                if original.get(i + 1).is_none_or(|next| !next.kind.is_entry()) {
                    let endpoint = at(b.xy(), b.z_chart_depth, MoveKind::Cut);
                    stock.stamp(endpoint, endpoint);
                }
            } else if b.kind.is_entry() {
                stats.omitted_entry_chords += 1;
            }
            remap[i] = output.len() - 1;
            i += 1;
        }
        let tracked = self.tracks_levels();
        let mut destinations = vec![
            None;
            source_order.as_ref().map_or(original.len(), |order| {
                order.iter().flatten().copied().max().unwrap() + 1
            })
        ];
        for (index, &retained) in kept.iter().enumerate() {
            if retained && let Some(source) = to_source(index) {
                destinations[source] = Some(remap[index]);
            }
        }
        if trace_cut_coverage {
            stats.posted_cut_map = stats
                .input_cut_edges
                .iter()
                .filter_map(|edge| {
                    let posted_chord = destinations.get(edge.source_chord).copied().flatten()?;
                    let from = *output.get(posted_chord.checked_sub(1)?)?;
                    let to = *output.get(posted_chord)?;
                    (to.kind.is_cut_pass() && same_pose(from, edge.from) && same_pose(to, edge.to))
                        .then_some(PostedCutEdge {
                            source_chord: edge.source_chord,
                            posted_chord,
                        })
                })
                .collect();
        }
        let source = |index| to_source(index).unwrap();
        stats.recorded_gaps = recorded_gaps(
            &stats.omitted_chords,
            &replay.material,
            |index| {
                let chord = source(index);
                self.pass_tags
                    .iter()
                    .find(|tag| (tag.first_chord..=tag.last_chord).contains(&chord))
                    .map_or_else(
                        || {
                            let first = original[..index]
                                .iter()
                                .rposition(|p| !p.kind.is_cut_pass())
                                .map_or(1, |at| at + 1);
                            source(first)
                        },
                        |tag| tag.first_chord,
                    )
            },
            source,
        );
        for omission in &mut stats.omitted_chords {
            omission.source_chord = to_source(omission.source_chord).unwrap();
        }
        for chord in &mut stats.deferred_cut_chords {
            *chord = to_source(*chord).unwrap();
        }
        let runs = |first: usize, last: usize| {
            let mut spans = Vec::new();
            let mut run = None;
            for i in first..=last {
                if let Some(dest) = destinations[i] {
                    let first = run.get_or_insert(dest);
                    if i == last || destinations[i + 1] != Some(dest + 1) {
                        spans.push((*first, dest));
                        run = None;
                    }
                }
            }
            spans
        };
        let source_cuts: std::collections::BTreeSet<_> = original
            .iter()
            .enumerate()
            .filter_map(|(i, p)| p.kind.is_cut_pass().then(|| to_source(i)).flatten())
            .collect();
        let tracked_runs = |first: usize, last: usize| {
            if !tracked || (source_order.is_some() && !track_joins) {
                return runs(first, last);
            }
            let mut spans = Vec::new();
            let mut pending: Option<(usize, usize)> = None;
            for i in first..=last {
                if let Some(dest) = destinations[i] {
                    if let Some((begin, prior)) = pending {
                        let continuous = dest > prior
                            && output[prior + 1..dest].iter().all(|p| {
                                on_floor(*p) && matches!(p.kind, MoveKind::Link | MoveKind::Rapid)
                            });
                        if !continuous {
                            spans.push((begin, prior));
                            pending = None;
                        }
                    }
                    pending = Some((pending.map_or(dest, |(begin, _)| begin), dest));
                } else if source_cuts.contains(&i)
                    && let Some(span) = pending.take()
                {
                    spans.push(span);
                }
            }
            spans.extend(pending);
            spans
        };
        let joined_posted: std::collections::BTreeSet<_> = floor_joins
            .into_iter()
            .filter_map(|i| destinations[i])
            .collect();
        let mut pass_tags: Vec<crate::section::PassTag> = Vec::new();
        for tag in &self.pass_tags {
            for (first_chord, last_chord) in tracked_runs(tag.first_chord, tag.last_chord) {
                pass_tags.push(crate::section::PassTag {
                    first_chord,
                    last_chord,
                    family: tag.family,
                });
            }
        }
        pass_tags.sort_by_key(|tag| tag.first_chord);
        self.pass_tags.clear();
        for tag in pass_tags {
            if joined_posted.contains(&tag.first_chord)
                && let Some(prior) = self.pass_tags.last_mut()
                && prior.family == tag.family
                && prior.last_chord < tag.first_chord
                && output[prior.last_chord + 1..tag.first_chord]
                    .iter()
                    .all(|p| on_floor(*p) && matches!(p.kind, MoveKind::Link | MoveKind::Rapid))
            {
                prior.last_chord = tag.last_chord;
            } else {
                self.pass_tags.push(tag);
            }
        }
        self.lead_tags = self
            .lead_tags
            .iter()
            .flat_map(|tag| {
                runs(tag.first_chord, tag.last_chord)
                    .into_iter()
                    .filter_map(|(first_chord, last_chord)| {
                        (on_floor(output[first_chord - 1]) && on_floor(output[last_chord]))
                            .then_some(LeadTag {
                                first_chord,
                                last_chord,
                            })
                    })
            })
            .collect();
        self.path_exceptions.sort_by_key(|tag| tag.first_chord);
        stats.tangent_connections = connections.tangents.len();
        self.lead_tags.extend(connections.tangents);
        self.lead_tags.sort_by_key(|tag| tag.first_chord);
        self.path_exceptions = self
            .path_exceptions
            .iter()
            .flat_map(|tag| {
                runs(tag.first_chord, tag.last_chord).into_iter().map(
                    |(first_chord, last_chord)| {
                        let mut tag = tag.clone();
                        tag.first_chord = first_chord;
                        tag.last_chord = last_chord;
                        tag
                    },
                )
            })
            .collect();
        if !self.finish_stretches.is_empty() {
            let retained = original
                .windows(2)
                .enumerate()
                .filter_map(|(i, pair)| {
                    (kept[i + 1] && recheck(pair[0], pair[1])).then(|| {
                        (
                            pair[0].xy().map(f64::to_bits),
                            pair[1].xy().map(f64::to_bits),
                        )
                    })
                })
                .collect::<std::collections::BTreeSet<_>>();
            self.finish_stretches.retain(|stretch| {
                retained.contains(&(stretch.from.map(f64::to_bits), stretch.to.map(f64::to_bits)))
            });
        }
        self.finish_stretch_mm = self
            .finish_stretches
            .iter()
            .map(|stretch| stretch.length_mm)
            .sum();
        self.after_path = output;
        stats.certified_stay_down_fed = connections.fed;
        stats.certified_stay_down_rapid = connections.rapid;
        stats.chosen_connection_s = connections.seconds;
        stats.lifts = connections.lifts;
        stats.boundary_fed_chords = connections.boundary_fed_chords;
        stats.lower_shelf_lifts = connections.lower_shelves;
        stats.routing_ms = connections.routing_ms;
        stats.regular_returns = connections.regular_returns;
        stats.wall_ms = started.elapsed().as_secs_f64() * 1000.0;
        self.plan_wall_ms += stats.wall_ms;
        Ok(stats)
    }
}

#[derive(serde::Serialize)]
pub(crate) struct IncomingTransfer {
    departure_chord: usize,
    landing_chord: usize,
    transit_z: f64,
    path: Vec<PathPoint>,
}
