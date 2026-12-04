//! Continuous climb handoff from a swept circular entry.
use std::f64::consts::TAU;

use super::{
    CertifiedFront, Core, EPS, FrontHistory, Join, Planner, Point, add, align_at_seam, distance,
    dot, left, scale, sub, unit,
};
use crate::plan::pocket::ray_hit;

pub(super) struct PocketStart {
    pub(super) seam: Point,
    pub(super) approach: Vec<Point>,
}

impl Planner<'_> {
    pub(super) fn pocket_starts(&self, entry: Core) -> Vec<PocketStart> {
        let Some(exit) = self.current() else {
            return Vec::new();
        };
        let Some(prior) = self
            .path
            .iter()
            .rev()
            .find(|p| distance(p.xy(), exit) > EPS)
        else {
            return Vec::new();
        };
        let radial = unit(sub(exit, entry.seed));
        let tangent = left(radial);
        let heading = unit(sub(exit, prior.xy()));
        if entry.radius <= EPS {
            return Vec::new();
        }
        if dot(heading, tangent) > 0.0 {
            return vec![PocketStart {
                seam: radial,
                approach: vec![exit],
            }];
        }

        // A semicircle inside the source orbit reverses the winding.
        // Both ends lie on the same radial ray, with opposing tangents.
        // The tighter turn pulls the first chord into the swept footprint.
        [0.65, 0.50, 0.35]
            .into_iter()
            .flat_map(|inner| {
                [4, 3, 6].into_iter().map(move |count| {
                    let turn = 0.5 * (1.0 - inner) * entry.radius;
                    let centre = add(entry.seed, scale(radial, entry.radius - turn));
                    let mut approach = vec![exit];
                    approach.extend((1..=count).map(|i| {
                        let angle = -0.5 * TAU * i as f64 / count as f64;
                        add(centre, scale(rotate(radial, angle), turn))
                    }));
                    PocketStart {
                        seam: radial,
                        approach,
                    }
                })
            })
            .collect()
    }

    pub(super) fn try_entry_front(
        &mut self,
        entry: Core,
        target: &[Point],
        history: &mut FrontHistory,
    ) -> Option<(CertifiedFront, Vec<Point>)> {
        self.path.last().filter(|p| p.kind.is_entry())?;
        for start in self.pocket_starts(entry) {
            let Some(chain) = self.spiral_from_entry(&start, entry, target) else {
                continue;
            };
            let Some(aligned) = align_at_seam(target, entry.seed, start.seam) else {
                continue;
            };
            if let Ok(front) = self.certify_harmonic(chain, Join::Continue, false, false, history) {
                return Some((front, aligned));
            }
        }
        None
    }

    pub(super) fn spiral_from_entry(
        &self,
        start: &PocketStart,
        entry: Core,
        target: &[Point],
    ) -> Option<Vec<Point>> {
        let mut chain = start.approach.clone();
        let from = distance(*chain.last()?, entry.seed);
        let outer = target
            .iter()
            .map(|&p| distance(p, entry.seed))
            .fold(from, f64::max);
        let n = lap_stations(outer, self.spacing);
        for i in 1..=n {
            let t = i as f64 / n as f64;
            let ray = rotate(start.seam, TAU * t);
            let (_, at) = ray_hit(target, entry.seed, ray)?;
            let r = distance(at, entry.seed);
            if r + EPS < entry.radius {
                return None;
            }
            // A smooth radial change preserves the polar tangent on the
            // entry orbit and reaches the target with the target tangent.
            let rho = from + (r - from) * blend(t);
            chain.push(add(entry.seed, scale(ray, rho)));
        }
        Some(chain)
    }
}

pub(super) fn rotate(ray: Point, angle: f64) -> Point {
    let (sin, cos) = angle.sin_cos();
    add(scale(ray, cos), scale(left(ray), sin))
}

pub(super) fn blend(lap: f64) -> f64 {
    let t = (lap / 0.65).min(1.0);
    t * t * (3.0 - 2.0 * t)
}

pub(super) fn lap_stations(radius: f64, spacing: f64) -> usize {
    (TAU * radius / (0.55 * spacing)).ceil().clamp(32.0, 4096.0) as usize
}
