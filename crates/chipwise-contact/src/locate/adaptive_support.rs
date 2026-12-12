//! Separating-plane proof for the complete wall between two guide samples.

use chipwise_cutter::ProfilePoint;
use chipwise_geom::{Point3, Vec2, Vec3, glam::DQuat};
use std::f64::consts::{FRAC_PI_2, TAU};

use crate::locate::directional::Meridian;

/// The two endpoint cutter placements. The orientations have the same roll
/// transported about the shortest-arc rotation axis.
#[derive(Clone, Copy)]
pub(super) struct Pose {
    pub(super) tip: Vec3,
    pub(super) direction: Vec3,
    pub(super) rotation: DQuat,
}

#[derive(Clone, Copy)]
pub(super) struct Sweep {
    pub(super) poses: [Pose; 2],
    pub(super) lo: f64,
    pub(super) hi: f64,
    // The actual swept placements are contained in the endpoint hull thickened
    // by this much. Support generation may be approximate, but the returned
    // separating plane is checked against this entire hull.
    pub(super) margin: f64,
}

impl Sweep {
    pub(super) fn clears(self, tri: [Point3; 3], band: Meridian) -> bool {
        self.clears_patch(tri, band, None, 0)
    }

    /// Role checks need the physical shell. Testing only a filled band
    /// falsely reports the opposite role when a cap contacts well inside
    /// the adjacent flank's rim.
    pub(super) fn clears_role(self, tri: [Point3; 3], band: Meridian) -> bool {
        if self.separates_patch(tri, band, None) {
            return true;
        }
        (0..4).all(|i| {
            let start = f64::from(i) * FRAC_PI_2;
            self.clears_patch(tri, band, Some([start, start + FRAC_PI_2]), 0)
        })
    }

    /// For an upward cutter approach into its top cap, an interior
    /// maximum of travel over the disc must minimize axial mesh height.
    /// If the cap interior had a point on the triangle at higher axial
    /// height, a step toward a lower vertex would stay in the disc and
    /// raise the attainable travel. The remaining maxima lie on the rim.
    pub(super) fn clears_cap_interior(self, tri: [Point3; 3], cap: Meridian) -> bool {
        let axes = self.poses.map(|pose| pose.rotation * Vec3::Z);
        let mut extreme = [tri[0]; 3];
        let mut count = 0;
        for candidate in tri {
            let dominated = tri.into_iter().any(|other| {
                axes.into_iter()
                    .all(|axis| (candidate - other).dot(axis) > self.margin)
            });
            if !dominated {
                extreme[count] = candidate;
                count += 1;
            }
        }
        if count == 0 {
            return false;
        }
        let first = extreme[0];
        extreme[count..].fill(first);
        self.clears_role(extreme, cap)
    }

    fn clears_patch(
        self,
        tri: [Point3; 3],
        band: Meridian,
        sector: Option<[f64; 2]>,
        depth: usize,
    ) -> bool {
        if self.separates_patch(tri, band, sector) {
            return true;
        }
        if depth >= 12 {
            return false;
        }
        let [a, b] = band.rims();
        // Refine the largest angular or meridian sagitta. Discs and
        // straight meridians are linear after a radial direction is fixed.
        let meri_error = match band {
            Meridian::Circle { cr, cz, r, .. } => {
                let normal = |p: ProfilePoint| ((p.r - cr) / r, (p.z - cz) / r);
                let (ax, ay) = normal(a);
                let (bx, by) = normal(b);
                let theta = chipwise_trig::atan2(ax * by - ay * bx, ax * bx + ay * by);
                r * theta * theta / 8.0
            }
            _ => 0.0,
        };
        if let Some([lo, hi]) = sector {
            let angular_error =
                a.r.max(b.r).max(band.radius(a.z.midpoint(b.z))) * (hi - lo).powi(2) / 8.0;
            if angular_error >= meri_error {
                let middle = lo.midpoint(hi);
                return self.clears_patch(tri, band, Some([lo, middle]), depth + 1)
                    && self.clears_patch(tri, band, Some([middle, hi]), depth + 1);
            }
        }
        if let Meridian::Circle {
            cr, cz, r, outer, ..
        } = band
            && (sector.is_some() || !outer)
        {
            let z = a.z.midpoint(b.z);
            let mid = ProfilePoint::new(band.radius(z), z);
            let slice = |a, b| Meridian::Circle {
                a,
                b,
                cr,
                cz,
                r,
                outer,
                fast_segment: false,
            };
            return self.clears_patch(tri, slice(a, mid), sector, depth + 1)
                && self.clears_patch(tri, slice(mid, b), sector, depth + 1);
        }
        false
    }

    fn separates_patch(
        mut self,
        tri: [Point3; 3],
        band: Meridian,
        sector: Option<[f64; 2]>,
    ) -> bool {
        let axis = (self.poses[0].direction + self.poses[1].direction)
            .try_normalize()
            .unwrap_or(self.poses[0].direction);
        let speeds = self.poses.map(|pose| pose.direction.dot(axis));
        if speeds[0] > 0.0 && speeds[1] > 0.0 {
            let mesh = tri
                .into_iter()
                .map(|p| p.dot(axis))
                .fold(f64::NEG_INFINITY, f64::max);
            let tool = self
                .poses
                .into_iter()
                .map(|pose| {
                    let q = pose.rotation.conjugate() * -axis;
                    pose.tip.dot(axis) - support_point(band, q, sector).dot(q)
                })
                .fold(f64::INFINITY, f64::min);
            let delta = mesh - tool + self.margin;
            let speed = if delta >= 0.0 {
                speeds[0].min(speeds[1])
            } else {
                speeds[0].max(speeds[1])
            };
            self.hi = self.hi.min(delta / speed);
            if self.hi < self.lo {
                return true;
            }
        }
        let support = |n: Vec3| {
            let mesh = tri
                .into_iter()
                .max_by(|a, b| a.dot(n).total_cmp(&b.dot(n)))
                .unwrap_or(tri[0]);
            let tool = self.poses.map(|pose| {
                let axial = if pose.direction.dot(n) > 0.0 {
                    self.lo
                } else {
                    self.hi
                };
                let toward = pose.rotation.conjugate() * -n;
                pose.tip
                    + axial * pose.direction
                    + pose.rotation * support_point(band, toward, sector)
            });
            let nearer = if tool[0].dot(n) < tool[1].dot(n) {
                tool[0]
            } else {
                tool[1]
            };
            mesh - nearer
        };
        let d = self.poses[0].direction;
        // Check the approach projection first. Most candidates are behind
        // the threshold and can be excluded without forming a simplex.
        let normal = (tri[1] - tri[0]).cross(tri[2] - tri[0]).try_normalize();
        if support(d).dot(d) < -self.margin
            || normal.is_some_and(|n| {
                support(n).dot(n) < -self.margin || support(-n).dot(-n) < -self.margin
            })
        {
            return true;
        }
        // Start the search from a point of the difference fixed by the
        // geometry alone. The approach is a tool axis and often parallel
        // to mesh edges, so its support points are ties that rounding
        // breaks differently in each part frame, and the search with them.
        // The two hub points are in the convex hulls of the endpoint
        // patches, so their average is in the swept hull.
        let [rim, _] = band.rims();
        let hub = match sector {
            Some([lo, hi]) => {
                let (sin, cos) = chipwise_trig::sin_cos(lo.midpoint(hi));
                Vec3::new(cos * rim.r, sin * rim.r, rim.z)
            }
            None => Vec3::new(0.0, 0.0, rim.z),
        };
        let [a, b] = self
            .poses
            .map(|pose| pose.tip + self.lo * pose.direction + pose.rotation * hub);
        let centroid = (tri[0] + tri[1] + tri[2]) / 3.0;
        separates(support, self.margin, centroid - (a + b) * 0.5)
    }
}

fn support_point(band: Meridian, direction: Vec3, sector: Option<[f64; 2]>) -> Point3 {
    let radial = direction.truncate();
    let rdir = radial.try_normalize().unwrap_or(Vec2::X);
    let rdir = if let Some([lo, hi]) = sector {
        let bearing = chipwise_trig::atan2(radial.y, radial.x).rem_euclid(TAU);
        if bearing >= lo && bearing <= hi {
            rdir
        } else {
            let at = |a: f64| {
                let (sin, cos) = chipwise_trig::sin_cos(a);
                Vec2::new(cos, sin)
            };
            let low = at(lo);
            let high = at(hi);
            if radial.dot(low) >= radial.dot(high) {
                low
            } else {
                high
            }
        }
    } else {
        rdir
    };
    let rho = radial.dot(rdir);
    let [a, b] = band.rims();
    let score = |p: ProfilePoint| direction.z * p.z + rho * p.r;
    let mut best = if score(a) > score(b) { a } else { b };
    if let Meridian::Circle { cz, r, outer, .. } = band
        && ((rho > 0.0 && outer) || (rho < 0.0 && !outer))
    {
        let length = chipwise_trig::hypot(rho, direction.z);
        let z = cz + r * direction.z / length;
        if z >= a.z && z <= b.z {
            let candidate = ProfilePoint::new(band.radius(z), z);
            if score(candidate) > score(best) {
                best = candidate;
            }
        }
    }
    (rdir * best.r).extend(best.z)
}

// GJK provides candidate normals; only a fresh separating support can
// certify. Stalling, a degenerate simplex or exhaustion stays inconclusive.
// `start` is a point of the difference, so no plane separates by more than
// its length.
fn separates(support: impl Fn(Vec3) -> Vec3, margin: f64, start: Vec3) -> bool {
    let mut points = [Vec3::ZERO; 4];
    let mut size = 0;
    let mut q = start;
    // A point in the difference hull bounds the gap from above. The
    // support plane below bounds it from below. A small improvement
    // relative to the clearance margin says nothing about which side
    // of that margin the gap lies on. Refine until the bounds decide,
    // progress stops or the bounded search runs out of iterations.
    for _ in 0..64 {
        if q.length() <= margin {
            return false;
        }
        let Some(direction) = (-q).try_normalize() else {
            return false;
        };
        let new = support(direction);
        if new.dot(direction) < -margin {
            return true;
        }
        if new.dot(direction) <= q.dot(direction) || points[..size].contains(&new) {
            return false;
        }
        points[size] = new;
        size += 1;
        let Some((closest, keep)) = closest_to_origin(&points[..size]) else {
            return false;
        };
        q = closest;
        let mut retained = 0;
        for i in 0..size {
            if keep & (1 << i) != 0 {
                points[retained] = points[i];
                retained += 1;
            }
        }
        size = retained;
    }
    false
}

// Interior tetrahedra contain the origin. For all other simplices the
// closest point is in a vertex, segment or triangular face.
fn closest_to_origin(p: &[Vec3]) -> Option<(Vec3, u8)> {
    if let [a, b, c, d] = *p {
        let x = b - a;
        let y = c - a;
        let z = d - a;
        let det = x.dot(y.cross(z));
        if det != 0.0 {
            let v = -a.dot(y.cross(z)) / det;
            let w = -x.dot(a.cross(z)) / det;
            let t = -x.dot(y.cross(a)) / det;
            if v >= 0.0 && w >= 0.0 && t >= 0.0 && v + w + t <= 1.0 {
                return None;
            }
        }
    }
    let mut best = (p[0], 1);
    let mut record = |q: Vec3, ids: u8| {
        if q.length_squared() < best.0.length_squared() {
            best = (q, ids);
        }
    };
    for (i, &a) in p.iter().enumerate() {
        record(a, 1 << i);
        for (j, &b) in p.iter().enumerate().skip(i + 1) {
            let ab = b - a;
            let t = -a.dot(ab) / ab.length_squared();
            if t > 0.0 && t < 1.0 {
                record(a + t * ab, (1 << i) | (1 << j));
            }
            for (k, &c) in p.iter().enumerate().skip(j + 1) {
                let ac = c - a;
                let n = ab.cross(ac);
                let n2 = n.length_squared();
                let u = ac.cross(a).dot(n) / n2;
                let v = a.cross(ab).dot(n) / n2;
                if u > 0.0 && v > 0.0 && u + v < 1.0 {
                    record(a + u * ab + v * ac, (1 << i) | (1 << j) | (1 << k));
                }
            }
        }
    }
    Some(best)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MARGIN: f64 = 1e-4;
    const R: f64 = 3.0;

    fn pose(tip: Vec3, rotation: DQuat) -> Pose {
        Pose {
            tip,
            direction: rotation * Vec3::Z,
            rotation,
        }
    }

    fn flat() -> Meridian {
        Meridian::Disc {
            z: 0.0,
            inner: 0.0,
            outer: R,
        }
    }

    fn ball() -> Meridian {
        Meridian::Circle {
            a: ProfilePoint::new(0.0, 0.0),
            b: ProfilePoint::new(R, R),
            cr: 0.0,
            cz: R,
            r: R,
            outer: true,
            fast_segment: false,
        }
    }

    /// One sweep with a tool point `touch` whose outward normal `u` is
    /// the sweep's unique support there.
    struct Case {
        name: &'static str,
        sweep: Sweep,
        band: Meridian,
        sector: Option<[f64; 2]>,
        touch: Vec3,
        u: Vec3,
    }

    fn cases() -> [Case; 4] {
        let sweep = |poses| Sweep {
            poses,
            lo: 0.0,
            hi: 10.0,
            margin: MARGIN,
        };
        let still = [pose(Vec3::ZERO, DQuat::IDENTITY); 2];
        let rim = Vec3::new(1.0, 0.0, -1.0).normalize();
        let (sin, cos) = chipwise_trig::sin_cos(0.6);
        let low = Vec3::new(sin, 0.0, -cos);
        let centre = Vec3::new(0.0, 0.0, R);
        // Tilted and moving: the ball whose centre reaches farther along
        // `u` carries the closest point.
        let tilted = [
            pose(Vec3::ZERO, DQuat::from_rotation_x(-0.15)),
            pose(Vec3::new(0.5, 0.0, 0.0), DQuat::from_rotation_x(0.15)),
        ];
        let oblique = Vec3::new(1.0, 0.3, -1.0).normalize();
        let centres = tilted.map(|pose| pose.tip + pose.rotation * centre);
        let reach = centres[0].dot(oblique).max(centres[1].dot(oblique));
        let nearest = centres.into_iter().find(|c| c.dot(oblique) == reach);
        [
            Case {
                name: "flat",
                sweep: sweep(still),
                band: flat(),
                sector: None,
                touch: Vec3::new(R, 0.0, 0.0),
                u: rim,
            },
            Case {
                name: "flat quarter",
                sweep: sweep(still),
                band: flat(),
                sector: Some([0.0, FRAC_PI_2]),
                touch: Vec3::new(R, 0.0, 0.0),
                u: rim,
            },
            Case {
                name: "ball",
                sweep: sweep(still),
                band: ball(),
                sector: None,
                touch: centre + R * low,
                u: low,
            },
            Case {
                name: "tilted ball",
                sweep: sweep(tilted),
                band: ball(),
                sector: None,
                touch: nearest.unwrap() + R * oblique,
                u: oblique,
            },
        ]
    }

    /// A wall exactly `gap` from the sweep: its near vertex is `gap` along
    /// `u` from `touch`, and the rest lie farther along `u`. Its two far
    /// vertices tie along the approach, as a mesh edge across it does.
    fn wall(case: &Case, gap: f64) -> [Point3; 3] {
        let d = case.sweep.poses[0].direction;
        let rise = (d - d.dot(case.u) * case.u).normalize();
        let across = d.cross(case.u).normalize();
        let near = case.touch + gap * case.u;
        let high = near + 4.0 * rise + case.u;
        [near, high, high + 5.0 * across]
    }

    /// The same placement in other part frames, from a rounding-sized turn
    /// to a turn about the tool axis and oblique turns with shifts.
    fn twins() -> [(DQuat, Vec3); 5] {
        let about = |axis: Vec3, angle| DQuat::from_axis_angle(axis.normalize(), angle);
        [
            (DQuat::IDENTITY, Vec3::ZERO),
            (about(Vec3::new(3.0, -1.0, 2.0), 1e-12), Vec3::ZERO),
            (
                about(Vec3::Z, 50_f64.to_radians()),
                Vec3::new(12.5, -7.25, 3.0),
            ),
            (about(Vec3::ONE, TAU / 3.0), Vec3::ZERO),
            (
                about(Vec3::new(1.0, 2.0, 3.0), 0.7),
                Vec3::new(-40.0, 3.5, 120.0),
            ),
        ]
    }

    /// Whether each twin, with its vertices in each cyclic order, separates.
    fn outcomes(case: &Case, tri: [Point3; 3]) -> Vec<bool> {
        let mut seen = Vec::new();
        for (turn, shift) in twins() {
            let poses = case.sweep.poses.map(|pose| Pose {
                tip: turn * pose.tip + shift,
                direction: turn * pose.direction,
                rotation: turn * pose.rotation,
            });
            let sweep = Sweep {
                poses,
                ..case.sweep
            };
            let mut moved = tri.map(|p| turn * p + shift);
            for _ in 0..3 {
                seen.push(sweep.separates_patch(moved, case.band, case.sector));
                moved.rotate_left(1);
            }
        }
        seen
    }

    /// Wall, edge and vertex gaps on both sides of the margin, including
    /// small positive gaps where an early progress cutoff can make a
    /// conclusive result depend on frame or vertex order.
    #[test]
    fn adaptive_support_separation_is_the_same_in_every_frame() {
        let ratios = [
            0.5, 0.999, 0.99999, 1.00001, 1.0001, 1.001, 1.01, 1.05, 1.1, 1.2, 1.25, 1.3, 1.5, 2.0,
            16.0, 1e3,
        ];
        let mut failures = Vec::new();
        for case in cases() {
            for ratio in ratios {
                let [near, high, far] = wall(&case, ratio * MARGIN);
                let shapes = [
                    ("wall", [near, high, far]),
                    ("edge", [near, high, high]),
                    ("vertex", [near; 3]),
                ];
                for (shape, tri) in shapes {
                    let seen = outcomes(&case, tri);
                    if !seen.iter().all(|&clear| clear == (ratio > 1.0)) {
                        failures.push(format!("{} {shape} at {ratio}: {seen:?}", case.name));
                    }
                }
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// A triangle centred inside the moving tool, whose search starts at
    /// the origin of the difference, and one reaching across its axis are
    /// never separated, in any frame.
    #[test]
    fn adaptive_support_centred_start_inside_the_tool_never_separates() {
        let [.., tilted] = cases();
        let middle = tilted
            .sweep
            .poses
            .map(|pose| pose.tip + pose.rotation * Vec3::new(0.0, 0.0, R));
        let centre = (middle[0] + middle[1]) * 0.5;
        let spread = [
            Vec3::X,
            Vec3::new(-0.5, 0.8, 0.1),
            Vec3::new(-0.5, -0.8, -0.1),
        ];
        for band in [flat(), ball()] {
            let case = Case { band, ..tilted };
            for scale in [0.0, 0.5, 8.0] {
                let tri = spread.map(|v| centre + scale * v);
                assert!(
                    outcomes(&case, tri).iter().all(|&s| !s),
                    "{} scale {scale}",
                    case.name
                );
            }
        }
    }
}
