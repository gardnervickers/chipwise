//! Tangential joins, seam blending, and transactional chord verification.
use crate::{eval::engagement_degrees, section::Point};

use super::{
    Block, Candidate, EPS, Finish, Join, LINK_MARGIN, Planner, Shape, Trial,
    contour::signed_curvature,
    geometry::{add, distance, dot, left, lerp, proper_crossing, scale, sub, unit},
    material::Material,
};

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
        if c.closed
            && let Some(blend) = self.blend(&points)
            && let Ok(mut trial) = self.try_chain(blend, Join::Continue, finishing, Shape::Closed)
        {
            trial.spiral = trial.blocked.is_none();
            return Ok(trial);
        }
        self.approach(
            &points,
            finishing,
            if c.closed { Shape::Closed } else { Shape::Open },
        )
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
        let mut out = Vec::with_capacity(points.len());
        out.push(current);
        for i in 1..=n {
            let before = points[i - 1];
            let after = points[if i == n { 1 } else { i + 1 }];
            let dir = left(unit(sub(after, before)));
            let t = i as f64 / n as f64;
            // Linear width blend for one revolution, with the tangential
            // seam error distributed through the first few chords.
            let seam = sub(delta, scale(normal, shift));
            out.push(add(
                add(points[i], scale(dir, shift * (1.0 - t))),
                scale(seam, (1.0 - i as f64 / 8.0).max(0.0)),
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
        for angle in [0.42, 0.72, 1.05, 1.35, 0.0] {
            let lead_r = (1.05 * self.minimum_radius(p)).max(self.radius * 0.66);
            let mut lead = roll(p, heading, lead_r, -angle, self.spacing);
            if angle != 0.0 {
                lead.pop();
            }
            lead.extend_from_slice(points);
            let Some(join) = self.join(lead[0]) else {
                continue;
            };
            match self.try_chain(lead, join, finishing, shape) {
                Ok(trial) => return Ok(trial),
                Err(reason) => failure = reason,
            }
        }
        Err(failure)
    }

    fn join(&self, at: Point) -> Option<Join> {
        let r = self.radius + LINK_MARGIN;
        if !self.legal(at, at) || !self.clear_between(at, at, r) {
            return None;
        }
        if let Some(current) = self.current() {
            if self.legal(current, at) && self.clear_between(current, at, r) {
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
            })
            .min_by(|&a, &b| distance(a, at).total_cmp(&distance(b, at)))
            .map(|at| Join::Lift(Some(at)))
    }

    fn try_chain(
        &self,
        chain: Vec<Point>,
        join: Join,
        finishing: bool,
        shape: Shape,
    ) -> Result<Trial, Block> {
        let mut trial = Trial {
            chain: vec![chain[0]],
            join,
            material: self.material.clone(),
            engaged: 0.0,
            work: 0.0,
            length: 0.0,
            finish: Vec::new(),
            blocked: None,
            corner: None,
            spiral: false,
            shape,
            peak: 0.0,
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
        if trial.engaged
            < if finishing {
                self.material.pitch
            } else {
                self.spacing * 2.0
            }
            || trial.length < self.spacing * 2.0
        {
            return Err(trial.blocked.unwrap_or(Block {
                at: chain[0],
                reason: "candidate had no sustained right-side cutting",
            }));
        }
        if shape != Shape::Closed || trial.blocked.is_some() {
            self.roll_out(&mut trial);
        }
        Ok(trial)
    }

    fn roll_out(&self, trial: &mut Trial) {
        let at = trial.chain.len() - 1;
        let p = trial.chain[at];
        let margin = self.radius + LINK_MARGIN;
        if self.clear_between(p, p, margin) {
            return;
        }
        let d = unit(sub(p, trial.chain[at - 1]));
        let r = (1.05 * self.minimum_radius(p)).max(self.radius * 0.66);
        for to in roll(p, d, r, 0.9, self.spacing).into_iter().skip(1) {
            if self.advance(trial, to, None, false).is_err() {
                break;
            }
            if self.clear_between(to, to, margin) {
                break;
            }
        }
    }

    fn advance(
        &self,
        trial: &mut Trial,
        b: Point,
        prior: Option<Point>,
        finishing: bool,
    ) -> Result<(), &'static str> {
        let a = *trial.chain.last().unwrap();
        let length = distance(a, b);
        if length < EPS {
            return Ok(());
        }
        if !self.legal(a, b) {
            return Err("centre-domain or protected-stock chord limit");
        }
        let n = trial.chain.len();
        if let Some(previous) = n.checked_sub(2).map(|i| trial.chain[i]).or(prior) {
            let r_min = self.minimum_radius(a);
            if signed_curvature(previous, a, b).abs() > 1.0 / r_min + 1e-6
                || dot(unit(sub(a, previous)), unit(sub(b, a))) < 0.0
            {
                return Err("minimum three-point cutting radius");
            }
        }
        if trial.shape != Shape::Trochoid
            && trial.chain[..n.saturating_sub(1)]
                .windows(2)
                .any(|span| proper_crossing(a, b, span[0], span[1]))
        {
            return Err("self-intersecting contour chord");
        }
        let samples = (length / trial.material.pitch).ceil() as usize;
        let d = unit(sub(b, a));
        let mut engaged = 0.0;
        let mut peak = 0.0_f64;
        let mut work = 0.0;
        let points = (1..=samples).map(|i| lerp(a, b, i as f64 / samples as f64));
        trial.material.try_sweep(a, points, |material, p| {
            let sides = self.probe(material, p, d, &[]);
            if sides[1] > 0 {
                return Err("material intercepted on the left");
            }
            let engagement = engagement_degrees(sides);
            if engagement > self.aim * if finishing { 1.25 } else { 1.10 } {
                return Err(if finishing {
                    "engagement above finishing ceiling"
                } else {
                    "engagement above normal ceiling"
                });
            }
            if sides[0] > 0 {
                engaged += length / samples as f64;
            }
            peak = peak.max(engagement);
            work += self.radius * (1.0 - engagement.to_radians().cos()) * length / samples as f64;
            Ok(())
        })?;
        if peak > self.aim * 1.10 {
            trial.finish.push(Finish {
                from: a,
                to: b,
                length_mm: length,
            });
        }
        trial.chain.push(b);
        trial.length += length;
        trial.engaged += engaged;
        trial.work += work;
        trial.peak = trial.peak.max(peak);
        Ok(())
    }

    pub(super) fn clear_between(&self, a: Point, b: Point, r: f64) -> bool {
        self.field.stock_clear(a, b, r) || self.field.clear_link(a, b, r)
    }
}

pub(super) fn stamp_material(material: &mut Material, a: Point, b: Point) {
    let samples = (distance(a, b) / material.pitch).ceil() as usize;
    material.stamp(a);
    for i in 1..=samples {
        material.stamp(lerp(a, b, i as f64 / samples as f64));
    }
}

fn roll(p: Point, heading: Point, r: f64, angle: f64, spacing: f64) -> Vec<Point> {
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
