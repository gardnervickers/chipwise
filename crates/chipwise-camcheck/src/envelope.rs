//! First contact of swept ball and flat cutters along rays.
//!
//! The finished surface along a ray that leaves the part's interior is the
//! first point any cutter occupied. This is independent of the dexel grid:
//! measured errors are limited by the pose spacing, not the stock pitch.
//! A ball swept between two sampled centres is exact for translation; a
//! flat end mill is taken at its samples only, which misses at most
//! `spacing² / (8 radius)` beside its path.

use chipwise_dexel::{stock::PoseMove, tool::Tool};

use crate::{Case, Error};

type Point = [f64; 3];

fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The point `s` along `d` from `a`.
pub fn along(a: Point, d: Point, s: f64) -> Point {
    [a[0] + s * d[0], a[1] + s * d[1], a[2] + s * d[2]]
}

/// A convex solid a cutter occupied.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Body {
    /// Points within the radius of a segment: a ball swept between two
    /// centres, or a ball end and its shank at one pose.
    Capsule(Point, Point, f64),
    /// A flat end mill at one pose: tip, unit axis toward the spindle, reach
    /// and radius.
    Cylinder(Point, Point, f64, f64),
}

fn intersect(a: [f64; 2], b: [f64; 2]) -> Option<[f64; 2]> {
    let i = [a[0].max(b[0]), a[1].min(b[1])];
    (i[0] <= i[1]).then_some(i)
}

fn sphere(o: Point, d: Point, c: Point, r: f64) -> Option<[f64; 2]> {
    let w = sub(o, c);
    let b = dot(d, w);
    let disc = b * b - (dot(w, w) - r * r);
    (disc >= 0.0).then(|| [-b - disc.sqrt(), -b + disc.sqrt()])
}

fn cylinder(o: Point, d: Point, base: Point, axis: Point, length: f64, r: f64) -> Option<[f64; 2]> {
    let w = sub(o, base);
    let (wa, da) = (dot(w, axis), dot(d, axis));
    let slab = if da.abs() < 1e-15 {
        if !(0.0..=length).contains(&wa) {
            return None;
        }
        [f64::NEG_INFINITY, f64::INFINITY]
    } else {
        let (s0, s1) = (-wa / da, (length - wa) / da);
        [s0.min(s1), s0.max(s1)]
    };
    let wp = along(w, axis, -wa);
    let dp = along(d, axis, -da);
    let (qa, qb, qc) = (dot(dp, dp), dot(dp, wp), dot(wp, wp) - r * r);
    let side = if qa < 1e-15 {
        if qc > 0.0 {
            return None;
        }
        [f64::NEG_INFINITY, f64::INFINITY]
    } else {
        let disc = qb * qb - qa * qc;
        if disc < 0.0 {
            return None;
        }
        [(-qb - disc.sqrt()) / qa, (-qb + disc.sqrt()) / qa]
    };
    intersect(slab, side)
}

impl Body {
    /// The closed parameter interval of a unit-direction ray inside this solid.
    pub fn interval(&self, origin: Point, dir: Point) -> Option<[f64; 2]> {
        // Reject rays that miss the bounding sphere before the exact pieces.
        let (a, b, r) = self.axis();
        let centre = along(a, sub(b, a), 0.5);
        let half = sub(b, centre);
        let reach = dot(half, half).sqrt() + r;
        let w = sub(centre, origin);
        let foot = dot(w, dir);
        if dot(w, w) - foot * foot > reach * reach {
            return None;
        }
        match *self {
            Self::Cylinder(tip, axis, length, r) => cylinder(origin, dir, tip, axis, length, r),
            Self::Capsule(a, b, r) => {
                let u = sub(b, a);
                let l = dot(u, u).sqrt();
                let core = (l > 1e-12)
                    .then(|| cylinder(origin, dir, a, u.map(|x| x / l), l, r))
                    .flatten();
                // A capsule is convex, so its pieces cover one interval.
                [sphere(origin, dir, a, r), sphere(origin, dir, b, r), core]
                    .into_iter()
                    .flatten()
                    .reduce(|p, q| [p[0].min(q[0]), p[1].max(q[1])])
            }
        }
    }

    // The segment the solid surrounds and the radius around it. A flat
    // cylinder lies within its capsule.
    fn axis(&self) -> (Point, Point, f64) {
        match *self {
            Self::Capsule(a, b, r) => (a, b, r),
            Self::Cylinder(tip, axis, length, r) => (tip, along(tip, axis, length), r),
        }
    }

    fn bounds(&self) -> [Point; 2] {
        let (a, b, r) = self.axis();
        [
            [0, 1, 2].map(|k| a[k].min(b[k]) - r),
            [0, 1, 2].map(|k| a[k].max(b[k]) + r),
        ]
    }
}

/// A cutting solid the envelope can sweep, identified from its profile.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cutter {
    /// Ball radius and cutting reach from the tip.
    Ball(f64, f64),
    /// Flat end radius and cutting reach from the tip.
    Flat(f64, f64),
}

impl Cutter {
    /// Classify a replay tool. Other shapes are refused rather than
    /// approximated.
    pub fn from_tool(tool: &Tool) -> Result<Self, String> {
        let profile = tool.revolved.profile();
        let r = tool.diameter / 2.0;
        let reach = profile
            .cutting_z_range()
            .ok_or_else(|| format!("{} has no cutting surface", tool.id))?
            .1;
        let at = |z: f64| profile.radius_at(z).unwrap_or(f64::NAN);
        let close = |a: f64, b: f64| (a - b).abs() < 1e-6;
        if [0.25, 0.5, 0.75]
            .iter()
            .all(|f| close(at(r * f), r * (f * (2.0 - f)).sqrt()))
        {
            Ok(Self::Ball(r, reach))
        } else if [1e-9, 0.25 * r, r].iter().all(|&z| close(at(z), r)) {
            Ok(Self::Flat(r, reach))
        } else {
            Err(format!(
                "The envelope sweeps ball and flat cutters, not {}",
                tool.id
            ))
        }
    }

    /// Solids along consecutive `(tip, unit axis)` samples of one move.
    pub fn bodies(self, samples: &[(Point, Point)], mut push: impl FnMut(Body)) {
        match self {
            Self::Ball(r, reach) => {
                let centre = |(tip, axis): (Point, Point)| along(tip, axis, r);
                for pair in samples.windows(2) {
                    push(Body::Capsule(centre(pair[0]), centre(pair[1]), r));
                }
                for &(tip, axis) in samples {
                    push(Body::Capsule(
                        centre((tip, axis)),
                        along(tip, axis, reach - r),
                        r,
                    ));
                }
            }
            Self::Flat(r, reach) => {
                for &(tip, axis) in samples {
                    push(Body::Cylinder(tip, axis, reach, r));
                }
            }
        }
    }
}

/// Sweep every fed move of a replayed case at most `spacing` apart.
///
/// Each body keeps its simulator line. The axis is interpolated linearly
/// and renormalized between the ends of a move, as for decoded chords.
pub fn sweep(case: &Case, moves: &[PoseMove], spacing: f64) -> Result<Vec<(Body, usize)>, Error> {
    if !spacing.is_finite() || spacing <= 0.0 {
        return Err(Error::Invalid("Envelope spacing must be positive".into()));
    }
    let mut cutters = Vec::new();
    for tool in &case.tools {
        cutters.push((
            tool.number(),
            Cutter::from_tool(&tool.simulator()?).map_err(Error::Invalid)?,
        ));
    }
    let mut bodies = Vec::new();
    for m in moves.iter().filter(|m| !m.rapid) {
        let Some(number) = m.tool else { continue };
        let (_, cutter) = cutters
            .iter()
            .find(|(n, _)| *n == number)
            .ok_or_else(|| Error::Invalid(format!("Tool {number} is not in the case")))?;
        let length = dot(sub(m.to.tip, m.from.tip), sub(m.to.tip, m.from.tip)).sqrt();
        let n = ((length / spacing).ceil() as usize).max(1);
        let samples: Vec<_> = (0..=n)
            .map(|i| {
                let t = i as f64 / n as f64;
                let tip = along(m.from.tip, sub(m.to.tip, m.from.tip), t);
                let axis = along(m.from.axis, sub(m.to.axis, m.from.axis), t);
                let norm = dot(axis, axis).sqrt();
                (tip, axis.map(|x| x / norm))
            })
            .collect();
        cutter.bodies(&samples, |body| bodies.push((body, m.line)));
    }
    Ok(bodies)
}

/// Swept solids in motion order under nested boxes. Consecutive bodies
/// usually occupy a much smaller box than the whole path.
pub struct Envelope<'a, T> {
    items: &'a [(Body, T)],
    lo: Point,
    hi: Point,
    children: Option<Box<[Envelope<'a, T>; 2]>>,
}

impl<'a, T> Envelope<'a, T> {
    /// Index bodies tagged with caller data, such as a line or a role.
    pub fn new(items: &'a [(Body, T)]) -> Self {
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for (body, _) in items {
            let [a, b] = body.bounds();
            for k in 0..3 {
                lo[k] = lo[k].min(a[k]);
                hi[k] = hi[k].max(b[k]);
            }
        }
        let children = (items.len() > 8).then(|| {
            let (a, b) = items.split_at(items.len() / 2);
            Box::new([Self::new(a), Self::new(b)])
        });
        Self {
            items,
            lo,
            hi,
            children,
        }
    }

    fn entry(&self, o: Point, d: Point) -> f64 {
        let mut span = [f64::NEG_INFINITY, f64::INFINITY];
        for k in 0..3 {
            if d[k].abs() < 1e-15 {
                if o[k] < self.lo[k] || o[k] > self.hi[k] {
                    return f64::INFINITY;
                }
            } else {
                let (s0, s1) = ((self.lo[k] - o[k]) / d[k], (self.hi[k] - o[k]) / d[k]);
                span = [span[0].max(s0.min(s1)), span[1].min(s0.max(s1))];
            }
        }
        if span[0] > span[1] || span[1] < 0.0 {
            f64::INFINITY
        } else {
            span[0].max(0.0)
        }
    }

    /// The first parameter at or beyond the origin, before `limit`, inside
    /// any accepted body, with that body's tag. The origin must be in
    /// material no cutter should reach, such as on the part's axis.
    pub fn first(
        &self,
        origin: Point,
        dir: Point,
        limit: f64,
        accept: &impl Fn(&T) -> bool,
    ) -> Option<(f64, &'a T)> {
        let mut best = (limit, None);
        self.search(origin, dir, &mut best, accept);
        best.1.map(|tag| (best.0, tag))
    }

    fn search(
        &self,
        o: Point,
        d: Point,
        best: &mut (f64, Option<&'a T>),
        accept: &impl Fn(&T) -> bool,
    ) {
        if let Some(children) = &self.children {
            let entries = children.each_ref().map(|c| c.entry(o, d));
            let first = usize::from(entries[1] < entries[0]);
            for i in [first, 1 - first] {
                if entries[i] < best.0 {
                    children[i].search(o, d, best, accept);
                }
            }
            return;
        }
        for (body, tag) in self.items.iter().filter(|(_, tag)| accept(tag)) {
            if let Some([s0, s1]) = body.interval(o, d)
                && s1 >= 0.0
                && s0.max(0.0) < best.0
            {
                *best = (s0.max(0.0), Some(tag));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swept_solids_report_first_contact_from_inside_and_outside() {
        let o = [0.0, 0.0, 0.0];
        let d = [0.0, 0.0, 1.0];
        let ball = Body::Capsule([0.0, 0.0, 5.0], [0.0, 0.0, 5.0], 1.0);
        assert_eq!(ball.interval(o, d), Some([4.0, 6.0]));
        let swept = Body::Capsule([-1.0, 0.5, 5.0], [1.0, 0.5, 5.0], 1.0);
        let [s0, _] = swept.interval(o, d).unwrap();
        assert!((s0 - (5.0 - 0.75f64.sqrt())).abs() < 1e-12);
        // A flat cylinder seen along and across its axis.
        let flat = Body::Cylinder([0.0, 0.0, 3.0], [0.0, 0.0, 1.0], 4.0, 2.0);
        assert_eq!(flat.interval(o, d), Some([3.0, 7.0]));
        let side = Body::Cylinder([3.0, 0.0, -1.0], [0.0, 0.0, 1.0], 2.0, 2.0);
        assert_eq!(side.interval(o, [1.0, 0.0, 0.0]), Some([1.0, 5.0]));
        assert_eq!(side.interval(o, d), None);
        // The tree returns the nearest accepted body and its tag.
        let items = [(ball, 1), (flat, 2), (side, 3)];
        let tree = Envelope::new(&items);
        assert_eq!(tree.first(o, d, 10.0, &|_| true), Some((3.0, &2)));
        assert_eq!(tree.first(o, d, 10.0, &|t| *t != 2), Some((4.0, &1)));
        assert_eq!(tree.first(o, d, 2.0, &|_| true), None);
    }

    /// The tree and its rejection tests agree with a scan of every body
    /// along every ray, including rays that start inside a body.
    #[test]
    fn the_tree_matches_a_brute_force_scan() {
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0
        };
        let mut point = |scale: f64| [next() * scale, next() * scale, next() * scale];
        let unit = |p: Point| {
            let n = dot(p, p).sqrt();
            p.map(|x| x / n)
        };
        let mut items = Vec::new();
        for i in 0..400 {
            let a = point(4.0);
            let body = if i % 3 == 0 {
                Body::Cylinder(a, unit(point(1.0)), 0.5 + 0.5 * point(1.0)[0].abs(), 0.3)
            } else {
                Body::Capsule(a, along(a, point(0.4), 1.0), 0.1 + 0.2 * point(1.0)[0].abs())
            };
            items.push((body, i));
        }
        // Membership straight from each solid's definition, grown by `slack`.
        let inside = |body: &Body, p: Point, slack: f64| match *body {
            Body::Capsule(a, b, r) => {
                let u = sub(b, a);
                let t = (dot(sub(p, a), u) / dot(u, u).max(1e-300)).clamp(0.0, 1.0);
                let q = sub(p, along(a, u, t));
                dot(q, q).sqrt() <= r + slack
            }
            Body::Cylinder(tip, axis, length, r) => {
                let h = dot(sub(p, tip), axis);
                let q = sub(sub(p, tip), axis.map(|x| x * h));
                (-slack..=length + slack).contains(&h) && dot(q, q).sqrt() <= r + slack
            }
        };
        let tree = Envelope::new(&items);
        for _ in 0..2000 {
            let (o, d) = (point(3.0), unit(point(1.0)));
            for (body, _) in &items {
                match body.interval(o, d) {
                    Some([s0, s1]) => {
                        assert!(inside(body, along(o, d, 0.5 * (s0 + s1)), 1e-9));
                        // Away from grazing rays, just past either end is outside.
                        if s1 - s0 > 1e-2 {
                            assert!(!inside(body, along(o, d, s0 - 1e-4), -1e-9));
                            assert!(!inside(body, along(o, d, s1 + 1e-4), -1e-9));
                        }
                    }
                    None => assert!(
                        (0..=60).all(|k| !inside(body, along(o, d, -6.0 + 0.2 * f64::from(k)), -1e-9))
                    ),
                }
            }
            let scan = items
                .iter()
                .filter_map(|(body, i)| {
                    let [s0, s1] = body.interval(o, d)?;
                    (s1 >= 0.0 && s0.max(0.0) < 6.0).then_some((s0.max(0.0), *i))
                })
                .min_by(|a, b| a.0.total_cmp(&b.0));
            let found = tree.first(o, d, 6.0, &|_| true).map(|(s, i)| (s, *i));
            assert_eq!(found.map(|f| f.0), scan.map(|s| s.0));
        }
    }

    #[test]
    fn a_ball_move_sweeps_a_capsule_and_its_shank() {
        let mut bodies = Vec::new();
        let up = [0.0, 0.0, 1.0];
        Cutter::Ball(1.0, 4.0).bodies(&[([0.0; 3], up), ([2.0, 0.0, 0.0], up)], |b| {
            bodies.push(b)
        });
        assert_eq!(
            bodies,
            [
                Body::Capsule([0.0, 0.0, 1.0], [2.0, 0.0, 1.0], 1.0),
                Body::Capsule([0.0, 0.0, 1.0], [0.0, 0.0, 3.0], 1.0),
                Body::Capsule([2.0, 0.0, 1.0], [2.0, 0.0, 3.0], 1.0),
            ]
        );
    }
}
