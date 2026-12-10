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
        support(d).dot(d) < -self.margin
            || normal.is_some_and(|n| {
                support(n).dot(n) < -self.margin || support(-n).dot(-n) < -self.margin
            })
            || separates(support, self.margin, d)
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
fn separates(support: impl Fn(Vec3) -> Vec3, margin: f64, first: Vec3) -> bool {
    let mut points = [Vec3::ZERO; 4];
    points[0] = support(first);
    let mut size = 1;
    let mut q = points[0];
    for _ in 0..24 {
        let Some(direction) = (-q).try_normalize() else {
            return false;
        };
        let new = support(direction);
        if new.dot(direction) < -margin {
            return true;
        }
        if new.dot(direction) <= q.dot(direction) + margin * 0.25 || points[..size].contains(&new) {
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
