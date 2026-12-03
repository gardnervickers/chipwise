//! Marching-square candidates, strip-width control, and protected-wall rails.
use std::rc::Rc;

use crate::{
    eval::{engagement_degrees, forward_engagement, near_engagement_limit, refined_engagement_deg},
    section::Point,
};

use super::{
    Candidate, MAX_VERTICES, Planner, Stage, Work,
    contour::{self, Contour, signed_curvature},
    fallback,
    geometry::{add, distance, dot, left, lerp, scale, sub, unit},
    material::Material,
};

impl Planner<'_> {
    pub(super) fn candidates(&self, component: usize, fraction: f64, rail: bool) -> Vec<Candidate> {
        let _timer = self.profile.measure(Stage::Tracing);
        let radial = self.step * fraction;
        let iso = (self.radius - radial).max(self.field.pitch * 0.25);
        self.profile.count(Work::ContourTraces);
        let raw = if rail {
            fallback::open_edge_rails(
                &self.field,
                &self.level.section.edges,
                self.radius,
                radial,
                self.spacing,
                MAX_VERTICES,
            )
        } else if fraction == 0.0 {
            self.wall_contours()
        } else {
            let mut fronts = contour::trace_clamped(&self.field, iso, self.field.pitch * 0.42);
            if fraction <= 0.25 {
                self.profile.count(Work::ContourTraces);
                fronts.extend(contour::trace(&self.field, iso));
            }
            fronts
        };
        let mut output = Vec::new();
        for raw in raw {
            let Some(mut clean) = raw.resample(self.spacing, MAX_VERTICES) else {
                continue;
            };
            if clean.points.len() < 3 {
                continue;
            }
            if fraction > 0.0 && !rail {
                clean.smooth(7);
                if fraction > 0.25 {
                    self.adjust_width(&mut clean, component, radial);
                }
                self.clamp_to_wall(&mut clean, radial);
            }
            for contour in self.clip(clean, component) {
                let contour = Rc::new(contour);
                let n = contour.points.len();
                let stride = if contour.closed {
                    (n / 40).max(1)
                } else {
                    ((self.radius / self.spacing) as usize / 2).max(1)
                };
                let mut starts: Vec<_> = (0..n.saturating_sub(2)).step_by(stride).collect();
                if contour.closed
                    && let Some(current) = self.current()
                    && let Some((phase, _)) =
                        contour.points.iter().enumerate().min_by(|(_, a), (_, b)| {
                            distance(**a, current).total_cmp(&distance(**b, current))
                        })
                {
                    for delta in [0, 1, n - 1] {
                        let seam = (phase + delta) % n;
                        if !starts.contains(&seam) {
                            starts.push(seam);
                        }
                    }
                }
                let mut seams = Vec::new();
                for start in starts {
                    let p = contour.points[start];
                    let travel = self.current().map_or(p[1].hypot(p[0]), |q| distance(q, p));
                    let continuation = self.heading().is_some_and(|h| {
                        travel < 0.8 * self.radius
                            && dot(h, unit(sub(contour.points[(start + 1) % n], p))) > 0.95
                    });
                    seams.push(Candidate {
                        contour: Rc::clone(&contour),
                        start,
                        score: travel
                            + (if continuation { 0.0 } else { self.radius })
                            + if contour.closed {
                                0.0
                            } else {
                                start as f64 * self.spacing * 0.4
                            },
                    });
                }
                seams.sort_by(|a, b| a.score.total_cmp(&b.score));
                output.extend(seams.into_iter().enumerate());
            }
        }
        output.sort_by(|(ai, a), (bi, b)| ai.cmp(bi).then(a.score.total_cmp(&b.score)));
        let output = output.into_iter().map(|(_, candidate)| candidate).collect();
        output
    }

    fn wall_contours(&self) -> Vec<Contour> {
        self.level
            .section
            .centre_domain_polylines
            .iter()
            .filter_map(|ring| {
                let mut points = ring.clone();
                if points.first() == points.last() {
                    points.pop();
                }
                if points.len() < 3 {
                    return None;
                }
                let n = points.len();
                let points = (0..n)
                    .map(|i| {
                        let incoming = unit(sub(points[i], points[(i + n - 1) % n]));
                        let outgoing = unit(sub(points[(i + 1) % n], points[i]));
                        let normal = unit(left(add(incoming, outgoing)));
                        add(points[i], scale(normal, self.field.pitch * 0.12))
                    })
                    .collect();
                Some(Contour {
                    points,
                    closed: true,
                })
            })
            .collect()
    }

    pub(super) fn wall_corners(&self, component: usize, near: Point) -> Vec<[Point; 3]> {
        let mut corners = Vec::new();
        for contour in self.wall_contours() {
            let Some(contour) = contour.resample(self.spacing, MAX_VERTICES) else {
                continue;
            };
            let points = contour.points;
            let n = points.len();
            for i in 0..n {
                let [a, b, c] = [points[(i + n - 1) % n], points[i], points[(i + 1) % n]];
                if signed_curvature(a, b, c) > 1.0 / self.minimum_radius(b)
                    && (self.target_on_right(a, b, component)
                        || self.target_on_right(b, c, component))
                {
                    corners.push([a, b, c]);
                }
            }
        }
        corners.sort_by(|a, b| distance(a[1], near).total_cmp(&distance(b[1], near)));
        corners.truncate(3);
        corners
    }

    pub(super) fn minimum_radius(&self, p: Point) -> f64 {
        let gradient = unit(self.field.gradient(p));
        let front = sub(p, scale(gradient, self.field.sample_distance(p)));
        if self.field.near_open(front, self.field.pitch * 1.4) {
            self.radius
        } else {
            0.5 * self.radius
        }
    }

    fn width_to_far_side(&self, p: Point, inward: Point, component: usize) -> Option<f64> {
        let pitch = self.field.pitch * 0.5;
        let cap = ((self.radius + self.step * 5.0) / pitch).ceil() as usize;
        let mut start = None;
        for i in 0..cap {
            let s = i as f64 * pitch;
            let in_strip = self
                .field
                .cell(add(p, scale(inward, s)))
                .is_some_and(|cell| self.field.remaining[cell] && self.labels[cell] == component);
            if in_strip {
                start.get_or_insert(s);
            } else if let Some(start) = start {
                return Some((s - start).max(pitch));
            }
        }
        None
    }

    fn adjust_width(&self, contour: &mut Contour, component: usize, radial: f64) {
        let _timer = self.profile.measure(Stage::EngagementControl);
        let n = contour.points.len();
        let neighbor = |i: usize, d: isize| {
            if contour.closed {
                (i as isize + d).rem_euclid(n as isize) as usize
            } else {
                (i as isize + d).clamp(0, n as isize - 1) as usize
            }
        };
        let normals: Vec<_> = (0..n)
            .map(|i| {
                left(unit(sub(
                    contour.points[neighbor(i, 2)],
                    contour.points[neighbor(i, -2)],
                )))
            })
            .collect();
        let mut shifts = Vec::with_capacity(n);
        // A forward arc with all stock on the right cannot exceed 90 degrees.
        let theta = self
            .level
            .max_engagement_rad
            .min(std::f64::consts::FRAC_PI_2);
        for (i, (&p, &normal)) in contour.points.iter().zip(&normals).enumerate() {
            if self.field.sample_clearance(p) < (0.7 * self.field.pitch)
                && self.field.sample_distance(p) > self.radius - radial
            {
                shifts.push(0.0);
                continue;
            }
            let k = signed_curvature(
                contour.points[neighbor(i, -3)],
                p,
                contour.points[neighbor(i, 3)],
            );
            let r = self.radius;
            let curvature_a = if k > 1e-5 {
                let rho = 1.0 / k;
                let term = r * r + 2.0 * rho * r * theta.cos();
                r - term / ((rho * rho + term).sqrt() + rho)
            } else {
                r * (1.0 - theta.cos())
            };
            let inward = scale(unit(self.field.gradient(p)), -1.0);
            let even = self
                .width_to_far_side(p, inward, component)
                .map_or(radial, |w| w / (w / self.step).ceil().max(1.0));
            let lo = 0.25 * self.step;
            let cap = radial.min(even.max(lo));
            let mut a = curvature_a.clamp(lo, cap);
            let heading = [normal[1], -normal[0]];
            for _ in 0..3 {
                let center = add(p, scale(normal, radial - a));
                let prev = sub(center, scale(heading, self.material.pitch));
                let sides = self.probe(&self.material, center, heading, &[prev]);
                let measured = engagement_degrees(sides).to_radians();
                a = (a + 0.65 * r * (measured.cos() - theta.cos())).clamp(lo, cap);
            }
            shifts.push(radial - a);
        }
        // Low-pass and bound the width rate so raster quantization cannot inject a cusp.
        for _ in 0..4 {
            shifts = (0..n)
                .map(|i| {
                    let avg = (-3..=3).map(|d| shifts[neighbor(i, d)]).sum::<f64>() / 7.0;
                    avg.min(
                        shifts[neighbor(i, -1)].min(shifts[neighbor(i, 1)]) + self.spacing * 0.12,
                    )
                })
                .collect();
        }
        for ((p, normal), shift) in contour.points.iter_mut().zip(normals).zip(shifts) {
            *p = add(*p, scale(normal, shift));
        }
        contour.smooth(2);
    }

    /// Move a nominal centre back towards the cleared side where the
    /// requested step is wider than the remaining room to the wall.
    fn clamp_to_wall(&self, contour: &mut Contour, radial: f64) {
        let points = contour.points.clone();
        let n = points.len();
        for (i, point) in contour.points.iter_mut().enumerate() {
            if self.legal(*point, *point) {
                continue;
            }
            let prev = if i == 0 && !contour.closed {
                0
            } else {
                (i + n - 1) % n
            };
            let next = if i + 1 == n && !contour.closed {
                i
            } else {
                (i + 1) % n
            };
            let away = left(unit(sub(points[next], points[prev])));
            let original = *point;
            let mut hi = radial + self.field.pitch;
            if !self.legal(
                add(original, scale(away, hi)),
                add(original, scale(away, hi)),
            ) {
                continue;
            }
            let mut lo = 0.0;
            for _ in 0..12 {
                let mid = (lo + hi) * 0.5;
                let p = add(original, scale(away, mid));
                if self.legal(p, p) {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            *point = add(original, scale(away, hi + self.material.pitch * 0.15));
        }
    }

    fn clip(&self, contour: Contour, component: usize) -> Vec<Contour> {
        let n = contour.points.len();
        let piece_count = if contour.closed { n } else { n - 1 };
        let _timer = self.profile.measure(Stage::Checks);
        let good: Vec<_> = (0..piece_count)
            .map(|i| {
                let a = contour.points[i];
                let b = contour.points[(i + 1) % n];
                self.legal(a, b)
            })
            .collect();
        if good.iter().all(|&v| v) {
            return if (0..piece_count).any(|i| {
                self.target_on_right(contour.points[i], contour.points[(i + 1) % n], component)
            }) {
                vec![contour]
            } else {
                Vec::new()
            };
        }
        let start = if contour.closed {
            (good.iter().position(|&v| !v).unwrap() + 1) % n
        } else {
            0
        };
        let mut output = Vec::new();
        let mut piece = Vec::new();
        for j in 0..piece_count {
            let i = (start + j) % n;
            if good[i] {
                if piece.is_empty() {
                    piece.push(contour.points[i]);
                }
                piece.push(contour.points[(i + 1) % n]);
            } else if !piece.is_empty() {
                if piece.len() >= 3 {
                    output.push(Contour {
                        points: std::mem::take(&mut piece),
                        closed: false,
                    });
                } else {
                    piece.clear();
                }
            }
        }
        if piece.len() >= 3 {
            output.push(Contour {
                points: piece,
                closed: false,
            });
        }
        output.retain(|piece| {
            piece
                .points
                .windows(2)
                .any(|w| self.target_on_right(w[0], w[1], component))
        });
        output
    }

    pub(super) fn target_on_right(&self, a: Point, b: Point, component: usize) -> bool {
        let normal = contour::right_normal(a, b);
        let p = lerp(a, b, 0.5);
        let n = (self.radius / self.field.pitch).ceil() as usize;
        (0..=n + 2).rev().any(|i| {
            let at = add(p, scale(normal, i as f64 * self.field.pitch));
            self.field
                .cell(at)
                .is_some_and(|cell| self.field.remaining[cell] && self.labels[cell] == component)
        })
    }

    pub(super) fn legal(&self, a: Point, b: Point) -> bool {
        let inside = self.field.legal(a, b);
        (inside && self.field.clears_protected(a, b, self.radius))
            || (self.front_mode.wavefront
                && self.field.legal_wall(
                    a,
                    b,
                    self.radius,
                    crate::tolerance::band(&self.level.section, self.radius),
                    inside,
                ))
    }

    pub(super) fn probe(
        &self,
        material: &Material,
        p: Point,
        heading: Point,
        stamps: &[Point],
    ) -> [usize; 2] {
        forward_engagement(
            |at| {
                material.occupied(at)
                    && !stamps.iter().any(|&s| {
                        let d = sub(at, s);
                        dot(d, d) <= self.radius * self.radius
                    })
            },
            p,
            heading,
            &self.angles,
            self.radius,
            material.pitch,
        )
    }

    /// The commit samples use the same half-degree bins as replay. A front
    /// stops as soon as a populated left bin or the (limit + 1)th right
    /// bin proves the proposed chord inadmissible.
    pub(super) fn probe_front(
        &self,
        material: &Material,
        p: Point,
        heading: Point,
        limit_deg: f64,
    ) -> [usize; 2] {
        let inner = self.radius - material.pitch;
        let hits = |&[cosine, sine]: &Point| {
            let x = heading[0] * cosine - heading[1] * sine;
            let y = heading[1] * cosine + heading[0] * sine;
            material.occupied([p[0] + x * self.radius, p[1] + y * self.radius])
                || material.occupied([p[0] + x * inner, p[1] + y * inner])
        };
        let (right, left) = self.angles.split_at(self.angles.len() / 2);
        if left.iter().any(hits) {
            return [0, 1];
        }
        let normal = self.aim * 1.10;
        let stop = (2.0 * limit_deg).floor() as usize + 2;
        let right = right.iter().filter(|angle| hits(angle)).take(stop).count();
        let binned = engagement_degrees([right, 0]);
        if !near_engagement_limit(binned, limit_deg) && !near_engagement_limit(binned, normal) {
            return [right, 0];
        }
        let measured = refined_engagement_deg(
            |at| material.occupied(at),
            p,
            heading,
            self.radius,
            material.pitch,
        );
        // Keep the existing angular-bin interface for other callers. The
        // returned bin preserves both the ceiling decision and finish flag.
        let normal_bin = (2.0 * normal).floor() as usize;
        let limit_bin = (2.0 * limit_deg).floor() as usize;
        let resolved = if measured > limit_deg {
            right.max(limit_bin + 1)
        } else if measured > normal {
            right.max(normal_bin + 1).min(limit_bin.max(normal_bin + 1))
        } else {
            right.min(normal_bin)
        };
        [resolved, 0]
    }
}
