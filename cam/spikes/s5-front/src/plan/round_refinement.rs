//! A circular taper can use its local cutter-centre wall directly as a guide.

use crate::section::{PassFamily, Point};

use super::{
    EPS, Join, Notice, Planner, Shape,
    geometry::{add, distance, lerp, scale, sub, unit},
    pocket::{ArcLength, align_at_seam},
};

impl Planner<'_> {
    pub(super) fn round_refinement(
        &mut self,
        seed: Point,
        entry_radius: f64,
        wall_margin: f64,
    ) -> bool {
        let Some(index) = self.pocket_domain(seed) else {
            return false;
        };
        let ring = &self.level.section.centre_domain_polylines[index];
        let (near, far) = ring
            .iter()
            .map(|&p| distance(seed, p))
            .fold((f64::INFINITY, 0.0_f64), |(lo, hi), r| {
                (lo.min(r), hi.max(r))
            });
        if far - near > 2.0 * self.material.pitch || entry_radius >= near - wall_margin {
            return false;
        }
        let current = self.current().unwrap_or(seed);
        let Some(mut wall) = align_at_seam(ring, seed, unit(sub(current, seed))) else {
            return false;
        };
        if wall_margin > 0.0 {
            for point in &mut wall {
                *point = add(*point, scale(unit(sub(seed, *point)), wall_margin));
            }
        }
        let stations = ArcLength::new(&wall);
        let n = ((std::f64::consts::TAU * far) / (0.5 * self.spacing)).ceil() as usize;
        let n = n.clamp(32, super::MAX_VERTICES);
        let mut phase = 0.0;
        for _ in 0..12 {
            if phase >= 1.0 - EPS {
                break;
            }
            let mut best = None;
            let mut lo = phase;
            let mut hi = 1.0;
            for attempt in 0..7 {
                let next = if attempt == 0 { hi } else { (lo + hi) * 0.5 };
                let mut path = vec![self.current().unwrap_or(current)];
                for i in 1..=n {
                    let t = i as f64 / n as f64;
                    let end = stations.at(t);
                    let start = add(seed, scale(unit(sub(end, seed)), entry_radius));
                    let transition = (t / 0.4).min(1.0);
                    let blend = transition.powi(2) * (3.0 - 2.0 * transition);
                    path.push(lerp(start, end, phase + (next - phase) * blend));
                }
                match self.try_chain(path, Join::Continue, false, Shape::Front) {
                    Ok(trial)
                        if trial.blocked.is_none() && (next == 1.0 || trial.peak <= self.aim) =>
                    {
                        best = Some((next, trial));
                        lo = next;
                        if next == 1.0 {
                            break;
                        }
                    }
                    _ => hi = next,
                }
            }
            let Some((next, mut trial)) = best else {
                break;
            };
            trial.spiral = true;
            self.commit_as(trial, PassFamily::SpiralToOffset);
            phase = next;
        }
        if phase >= 1.0 - EPS {
            let mut closed = wall.clone();
            closed.push(wall[0]);
            if let Ok(mut trial) = self.try_chain(closed, Join::Continue, false, Shape::Front)
                && trial.blocked.is_none()
            {
                trial.wall_contour_start = Some(0);
                self.commit_as(trial, PassFamily::SpiralToOffset);
            }
        }
        if phase > 0.0 {
            self.fallbacks.push(Notice {
                kind: "round_refinement_spiral",
                location: wall[0],
                reason: "the near-circular cutter-centre wall guides the taper's checked spiral",
            });
        }
        phase > 0.0
    }
}
