//! Free-heading and wall-tangent offers share the same chronological chord test.

use std::{
    cmp::Reverse,
    collections::HashMap,
    hash::{Hash, Hasher},
    rc::Rc,
};

use crate::{
    clearance::ClearedColumns,
    eval::{
        TravelDomain,
        angular::{AngularRefusal, AngularReplay},
    },
    section::{Level, MoveKind, Point, segments},
    tolerance,
};

use super::super::{
    EPS,
    geometry::{add, distance, dot, left, lerp, scale, sub, unit},
    motion::{CutRejection, CutReplay, at},
};
use super::{bite_mask::Mask, chart::Chart};

#[derive(Clone)]
pub(super) struct Stock {
    chart: Chart,
    section: CutReplay,
    angular: Option<AngularReplay>,
    scheduled: Option<ClearedColumns>,
    world_domain: Option<Rc<TravelDomain>>,
    depth: f64,
    fingerprint: u64,
}

impl Stock {
    pub(super) fn new(
        chart: Chart,
        section: CutReplay,
        angular: AngularReplay,
        scheduled: Option<ClearedColumns>,
        world_domain: Option<Rc<TravelDomain>>,
        depth: f64,
    ) -> Self {
        Self {
            chart,
            section,
            angular: Some(angular),
            scheduled,
            world_domain,
            depth,
            fingerprint: 0,
        }
    }

    pub(super) fn fingerprint(&self, mask: &Mask) -> u64 {
        self.fingerprint.rotate_left(17) ^ mask.fingerprint()
    }

    pub(super) fn stamp(&mut self, a: Point, b: Point) {
        let [a, b] = [a, b].map(|p| self.chart.world(p));
        let _ = self.section.sweep(a, b, false, false);
        let [from, to] = [a, b].map(|p| at(p, self.depth, MoveKind::Cut));
        if self
            .angular
            .as_mut()
            .is_some_and(|angular| angular.stamp(from, to).is_err())
        {
            self.angular = None;
        }
        if let Some(stock) = &mut self.scheduled {
            stock.stamp(from, to);
        }
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        (self.fingerprint, a.map(f64::to_bits), b.map(f64::to_bits)).hash(&mut hash);
        self.fingerprint = hash.finish();
    }

    pub(super) fn full_height(&self, a: Point, b: Point) -> bool {
        let Some(stock) = &self.scheduled else {
            return true;
        };
        let [a, b] = [a, b].map(|p| at(self.chart.world(p), self.depth, MoveKind::Cut));
        [a, b]
            .into_iter()
            .all(|p| stock.station_on_full_sweep(a, b, p.xy(), self.depth))
    }

    pub(super) fn legal_world(&self, a: Point, b: Point) -> Result<(), Refusal> {
        if let Some(domain) = &self.world_domain {
            let [a, b] = [a, b].map(|p| self.chart.world(p));
            if !domain.centre_legal(a, b) {
                return Err(Refusal::Centre);
            }
            if !domain.protected_clear(a, b) {
                return Err(Refusal::Protected);
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Refusal {
    NoRemoval,
    Centre,
    Protected,
    Direction,
    Load,
    Aim,
    Minimum,
    Budget,
    WorkLimit,
    Sliver,
    UnforcedShort,
}

impl Refusal {
    pub(super) const ALL: [Self; 11] = [
        Self::NoRemoval,
        Self::Centre,
        Self::Protected,
        Self::Direction,
        Self::Load,
        Self::Aim,
        Self::Minimum,
        Self::Budget,
        Self::WorkLimit,
        Self::Sliver,
        Self::UnforcedShort,
    ];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::NoRemoval => "no removal",
            Self::Centre => "centre domain",
            Self::Protected => "protected",
            Self::Direction => "direction",
            Self::Load => "load",
            Self::Aim => "above first-chord aim",
            Self::Minimum => "termination minimum",
            Self::Budget => "finishing length budget",
            Self::WorkLimit => "bite heading search limit",
            Self::Sliver => "new thin reachable stock",
            Self::UnforcedShort => "single chord without a load limit",
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Offer {
    pub point: Point,
    pub heading: Point,
    pub peak: f64,
    pub allowance: bool,
    pub slide: bool,
}

/// The source of a heading prior is immaterial to the chord certificate.
/// A pass tangent can orient a free start, or a field can supply a directed
/// prior without putting a station or a route in the stepping interface.
#[derive(Clone, Copy)]
pub(super) enum HeadingPrior {
    Free(Point),
    Directed(Point),
}

#[derive(Clone, Copy)]
pub(super) struct Request<'a> {
    pub pose: Point,
    pub prior: HeadingPrior,
    pub aim: f64,
    pub start_ceiling: f64,
    pub allow_finish: bool,
    /// Optional removal scoring for a caller's target. The cutter and
    /// stock certificates are identical with or without this score.
    pub target: Option<&'a Mask>,
}

#[derive(Hash, PartialEq, Eq)]
struct Chord {
    from: [u64; 2],
    to: [u64; 2],
    stock: u64,
    allowance: bool,
}

pub(super) struct Search<'a> {
    level: &'a Level,
    domain: TravelDomain,
    edges: Vec<(Point, Point)>,
    band: f64,
    headings: Vec<Point>,
    cache: HashMap<Chord, Result<f64, Refusal>>,
    pub hits: usize,
    pub checks: usize,
    pub probes: usize,
    pub limit: usize,
}

fn squared_distance(a: Point, b: Point) -> f64 {
    let d = sub(b, a);
    dot(d, d)
}

fn max_turn(step: f64, radius: f64) -> f64 {
    2.0 * (2.0 * step / radius).min(1.0).asin()
}

fn from_cut(error: CutRejection) -> Refusal {
    if error.left_deg > 0.0 {
        Refusal::Direction
    } else {
        Refusal::Load
    }
}

impl<'a> Search<'a> {
    pub(super) fn new(level: &'a Level, limit: usize) -> Self {
        Self {
            level,
            domain: TravelDomain::new(&level.section, level.tool_radius),
            edges: segments(&level.section.centre_domain_polylines)
                .filter(|&(a, b)| squared_distance(a, b) > EPS * EPS)
                .collect(),
            band: tolerance::band(&level.section, level.tool_radius),
            headings: (0..360)
                .step_by(5)
                .map(|angle| {
                    let (s, c) = (f64::from(angle).to_radians()).sin_cos();
                    [c, s]
                })
                .collect(),
            cache: HashMap::new(),
            hits: 0,
            checks: 0,
            probes: 0,
            limit,
        }
    }

    pub(super) fn certificate(
        &mut self,
        stock: &Stock,
        mask: &Mask,
        a: Point,
        b: Point,
        allowance: bool,
    ) -> Result<f64, Refusal> {
        self.probe(stock, Some(mask), a, b, allowance)
    }

    fn probe(
        &mut self,
        stock: &Stock,
        mask: Option<&Mask>,
        a: Point,
        b: Point,
        allowance: bool,
    ) -> Result<f64, Refusal> {
        let chord = Chord {
            from: a.map(f64::to_bits),
            to: b.map(f64::to_bits),
            stock: mask.map_or(stock.fingerprint, |mask| stock.fingerprint(mask)),
            allowance,
        };
        if let Some(result) = self.cache.get(&chord) {
            self.hits += 1;
            return *result;
        }
        self.checks += 1;
        let result = self.check(stock, a, b, allowance);
        self.cache.insert(chord, result);
        result
    }

    fn check(&self, stock: &Stock, a: Point, b: Point, allowance: bool) -> Result<f64, Refusal> {
        if !self.domain.centre_legal(a, b) {
            return Err(Refusal::Centre);
        }
        if !self.domain.protected_clear(a, b) {
            return Err(Refusal::Protected);
        }
        stock.legal_world(a, b)?;
        let [a, b] = [a, b].map(|p| stock.chart.world(p));
        let section = stock
            .angular
            .as_ref()
            .ok_or(Refusal::WorkLimit)?
            .certify(a, b, allowance)
            .map_err(|reason| match reason {
                AngularRefusal::Direction => Refusal::Direction,
                AngularRefusal::Load { .. } => Refusal::Load,
                AngularRefusal::Sampling => Refusal::WorkLimit,
            })?;
        let scheduled = stock.scheduled.as_ref().map_or(Ok(0.0), |scheduled| {
            stock
                .section
                .committed_peak(scheduled, a, b, stock.depth, allowance)
                .map_err(from_cut)
        })?;
        Ok(section.max(scheduled))
    }

    fn slides(
        &self,
        a: Point,
        b: Point,
        incoming: Point,
        step: f64,
        first: bool,
    ) -> Vec<(Point, Point, bool)> {
        // Find the first boundary contact and then offer either forward tangent
        // on that edge. Every complete chord still faces the nominal certificate.
        let v = sub(b, a);
        let cross = |p: Point, q: Point| dot(left(p), q);
        let first_hit = self
            .edges
            .iter()
            .filter_map(|&(c, d)| {
                let w = sub(d, c);
                let denom = cross(v, w);
                if denom.abs() <= EPS {
                    return None;
                }
                let from = sub(c, a);
                let t = cross(from, w) / denom;
                let u = cross(from, v) / denom;
                ((-EPS..=1.0).contains(&t) && (-EPS..=1.0 + EPS).contains(&u)).then_some(t.max(0.0))
            })
            .min_by(f64::total_cmp);
        let hit = first_hit.map_or(a, |t| lerp(a, b, t));
        let band2 = self.band.powi(2);
        let mut result = Vec::new();
        for &(c, d) in &self.edges {
            let edge = sub(d, c);
            let on = lerp(
                c,
                d,
                (dot(sub(hit, c), edge) / dot(edge, edge)).clamp(0.0, 1.0),
            );
            if squared_distance(hit, on) > band2 {
                continue;
            }
            let tangent = unit(edge);
            for (heading, end) in [(tangent, d), (scale(tangent, -1.0), c)] {
                if dot(incoming, heading) <= 0.0 && !first {
                    continue;
                }
                let left = (step - distance(a, on)).max(0.0);
                let p = add(on, scale(heading, left.min(distance(on, end))));
                let chord = sub(p, a);
                let length = dot(chord, chord).sqrt();
                if length < self.level.tool_radius / 512.0 {
                    continue;
                }
                let actual = scale(chord, length.recip());
                let bound = max_turn(length, self.level.tool_radius).cos();
                if (!first && dot(actual, incoming) < bound - EPS)
                    || dot(actual, heading) < bound - EPS
                {
                    continue;
                }
                result.push((p, heading, true));
            }
        }
        result
    }

    /// Choose one removing chord under the same section, geometry and
    /// scheduled-stock checks used by the preview. The caller owns stock
    /// stamping and may supply a field tangent as its heading prior.
    pub(super) fn certified_step(
        &mut self,
        stock: &Stock,
        request: Request<'_>,
    ) -> Result<Offer, Refusal> {
        self.shortlist(stock, request, 1)?
            .into_iter()
            .next()
            .ok_or(Refusal::NoRemoval)
    }

    pub(super) fn shortlist(
        &mut self,
        stock: &Stock,
        request: Request<'_>,
        finalists: usize,
    ) -> Result<Vec<Offer>, Refusal> {
        let Request {
            pose: a,
            prior,
            aim,
            start_ceiling,
            allow_finish,
            target,
        } = request;
        let (basis, first) = match prior {
            HeadingPrior::Free(p) => (p, true),
            HeadingPrior::Directed(p) => (p, false),
        };
        let remaining = self.limit.saturating_sub(self.probes);
        if remaining == 0 || (first && remaining < 2 * self.headings.len()) {
            return Err(Refusal::WorkLimit);
        }
        let radius = self.level.tool_radius;
        let bank = target.map_or_else(|| add(a, scale(basis, radius)), Mask::centroid);
        let inward = sub(bank, a);
        let across = left(basis);
        let across = if dot(across, inward) < 0.0 {
            scale(across, -1.0)
        } else {
            across
        };
        let mut best = Vec::new();
        let mut sampled = Vec::new();
        let mut failure = (f64::INFINITY, Refusal::NoRemoval);
        'probe: for step in [radius / 16.0, radius / 32.0] {
            let bound = max_turn(step, radius);
            let directions = if first {
                self.headings.clone()
            } else {
                [0.0_f64, -5.0, 5.0, -10.0, 10.0, -15.0, 15.0]
                    .map(|angle| {
                        let (s, c) = angle.to_radians().clamp(-bound, bound).sin_cos();
                        [c, s]
                    })
                    .to_vec()
            };
            for [along, side] in directions {
                if self.probes >= self.limit {
                    break 'probe;
                }
                self.probes += 1;
                let heading = add(scale(basis, along), scale(across, side));
                let b = add(a, scale(heading, step));
                let geometry = if self.domain.centre_legal(a, b) {
                    vec![(b, heading, false)]
                } else {
                    let slides =
                        self.slides(a, b, if first { heading } else { basis }, step, first);
                    if slides.is_empty() && squared_distance(b, bank) < failure.0 {
                        failure = (squared_distance(b, bank), Refusal::Centre);
                    }
                    slides
                };
                for (b, heading, slide) in geometry {
                    if sampled.iter().any(|&p| squared_distance(p, b) <= EPS * EPS) {
                        continue;
                    }
                    sampled.push(b);
                    let cells = target.map_or(0, |mask| mask.count_cells(a, b));
                    let attempt = if cells == 0
                        && !stock
                            .section
                            .removes_at_sampled_radius(stock.chart.world(a), stock.chart.world(b))
                    {
                        Err(Refusal::NoRemoval)
                    } else {
                        match self.probe(stock, target, a, b, false) {
                            Ok(peak) if first && peak > start_ceiling => Err(Refusal::Aim),
                            Ok(peak) => Ok((peak, false)),
                            Err(Refusal::Load) if allow_finish => {
                                self.probe(stock, target, a, b, true).and_then(|peak| {
                                    if first && peak > start_ceiling {
                                        Err(Refusal::Aim)
                                    } else {
                                        Ok((peak, true))
                                    }
                                })
                            }
                            Err(reason) => Err(reason),
                        }
                    };
                    match attempt {
                        Ok((peak, allowance)) => {
                            let offer = Offer {
                                point: b,
                                heading,
                                peak,
                                allowance,
                                slide,
                            };
                            let distance = squared_distance(b, bank);
                            best.push((offer, cells, distance));
                        }
                        Err(reason) if squared_distance(b, bank) < failure.0 => {
                            failure = (squared_distance(b, bank), reason);
                        }
                        Err(_) => {}
                    }
                }
            }
        }
        best.sort_by(|(a, ac, ad), (b, bc, bd)| {
            let load = (a.peak - aim).abs().total_cmp(&(b.peak - aim).abs());
            let cells = Reverse(*ac).cmp(&Reverse(*bc));
            if first {
                cells.then(load)
            } else {
                a.allowance.cmp(&b.allowance).then(load).then(cells)
            }
            .then_with(|| ad.total_cmp(bd))
        });
        if best.is_empty() {
            return Err(failure.1);
        }
        Ok(best
            .into_iter()
            .take(finalists)
            .map(|(offer, _, _)| offer)
            .collect())
    }
}
