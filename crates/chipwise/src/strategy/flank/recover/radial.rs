//! Recover a radial profile of a complete external wall about chart Z.
use super::{FitError, Triangle};
use chipwise_geom::{Point2, Point3};
use std::{collections::BTreeMap, f64::consts::TAU};

/// A nonincreasing radial section with separate horizontal error bounds.
#[derive(Debug)]
pub struct RevolvedFit {
    /// Increasing chart heights and fitted radii in mm.
    pub profile: Vec<(f64, f64)>,
    /// Upper bound on mesh radius minus fitted radius, clamped at zero.
    /// Reserve at least this much on the minimum stock side.
    pub outside: f64,
    /// Upper bound on fitted radius minus mesh radius, clamped at zero.
    /// Reserve at least this much on the maximum stock side.
    pub inside: f64,
    /// Larger of the two radial discrepancy bounds in mm.
    pub deviation: f64,
}

type Key = [u64; 3];
fn key(p: [f64; 3]) -> Key {
    p.map(|x| if x == 0. { 0 } else { x.to_bits() })
}

impl RevolvedFit {
    /// Propose a centre in chart XY from the lower rim of a wall rising
    /// off the specified floor. The chart supplies the axial direction.
    /// Shift the planning chart by the returned XY before using the fit.
    /// This construction is exact for circular input rings in real
    /// arithmetic. It can miss a feasible centre for a noncircular rim.
    /// Check the same reserves and assumptions as [Self::recover].
    pub fn locate(
        mesh: &[[[f64; 3]; 3]],
        floor: f64,
        budget: f64,
    ) -> Result<(Point2, Self), FitError> {
        if !floor.is_finite()
            || !budget.is_finite()
            || budget < 0.
            || mesh.is_empty()
            || mesh.iter().flatten().flatten().any(|x| !x.is_finite())
        {
            return Err(FitError::Input);
        }
        let mut rim: Vec<_> = mesh
            .iter()
            .filter(|t| t.iter().any(|v| v[2] > floor))
            .flatten()
            .filter(|v| v[2] == floor)
            .map(|v| Point2::new(v[0], v[1]))
            .collect();
        rim.sort_by(|p, q| p.x.total_cmp(&q.x).then(p.y.total_cmp(&q.y)));
        rim.dedup();
        if rim.len() < 3 {
            return Err(FitError::Floor);
        }
        // Span the ring with a long chord and a point far from its
        // supporting line. The fit checks the entire recentered mesh.
        let a = rim[0];
        let u = rim
            .iter()
            .map(|p| *p - a)
            .max_by(|x, y| x.length_squared().total_cmp(&y.length_squared()))
            .unwrap();
        let v = rim
            .iter()
            .map(|p| *p - a)
            .max_by(|x, y| u.perp_dot(*x).abs().total_cmp(&u.perp_dot(*y).abs()))
            .unwrap();
        let scale = u.abs().max(v.abs()).max_element();
        let (u, v) = (u / scale, v / scale);
        let det = u.perp_dot(v);
        if !det.is_finite() || det.abs() <= 64. * f64::EPSILON {
            return Err(FitError::Coverage);
        }
        let centre = a
            + (u.perp() * v.length_squared() - v.perp() * u.length_squared())
                * (scale / (2. * det));
        if !centre.is_finite() {
            return Err(FitError::Input);
        }
        let local: Vec<_> = mesh
            .iter()
            .map(|t| t.map(|[x, y, z]| [x - centre.x, y - centre.y, z]))
            .collect();
        Ok((centre, Self::recover(&local, floor, budget)?))
    }

    /// Fit all triangles between the floor and the highest point in a
    /// conforming outward-oriented closed mesh. The host supplies the
    /// chart axis and floor and is responsible for solid validity.
    /// Caps and geometry below the floor are not checked. This requires one complete outer wall with
    /// no holes, shelves or additional bodies above the floor. A missing
    /// proposal does not establish inaccessibility.
    ///
    /// The radial budget is in mm. Also check each signed bound against
    /// its own available allowance reserve before planning. Allow for
    /// roundoff, tessellation, motion and posting separately. This check
    /// refers only to the mesh. It cannot verify a solid or tool access.
    pub fn recover(mesh: &[[[f64; 3]; 3]], floor: f64, budget: f64) -> Result<Self, FitError> {
        if !floor.is_finite()
            || !budget.is_finite()
            || budget < 0.
            || mesh.is_empty()
            || mesh.iter().flatten().flatten().any(|x| !x.is_finite())
        {
            return Err(FitError::Input);
        }
        let top = mesh.iter().flatten().map(|p| p[2]).fold(floor, f64::max);
        let height = top - floor;
        if height <= 0. || !height.is_finite() {
            return Err(FitError::Input);
        }
        let mut edges = BTreeMap::new();
        let mut turns = [0.; 2];
        let mut vertices = Vec::new();
        let mut wall = Vec::new();
        for &tri in mesh {
            if tri.iter().all(|p| p[2] <= floor) || tri.iter().all(|p| p[2] == top) {
                continue;
            }
            if tri.iter().any(|p| p[2] < floor) {
                return Err(FitError::Floor);
            }
            // A positive radial component everywhere makes projection to
            // (angle,height) locally one-to-one with consistent orientation.
            let [a, b, c] = tri.map(Point3::from_array);
            let n = (b - a).cross(c - a).truncate();
            for v in [a, b, c] {
                let facing = n.dot(v.truncate());
                if !facing.is_finite() || facing <= 0. {
                    return Err(FitError::Coverage);
                }
                vertices.push((v.z, chipwise_trig::hypot(v.x, v.y)));
            }
            for i in 0..3 {
                let (p, q) = (tri[i], tri[(i + 1) % 3]);
                if p[2] == q[2] && (p[2] == floor || p[2] == top) {
                    let cross = p[0] * q[1] - p[1] * q[0];
                    let dot = p[0] * q[0] + p[1] * q[1];
                    let angle = chipwise_trig::atan2(cross, dot);
                    turns[usize::from(p[2] == top)] += angle;
                } else {
                    let (a, b) = (key(p), key(q));
                    *edges.entry((a.min(b), a.max(b))).or_insert(0i64) +=
                        if a < b { 1 } else { -1 };
                }
            }
            wall.push(tri);
        }
        // Paired interior edges imply constant coverage on the open
        // cylinder. The boundary degrees select exactly one sheet.
        if edges.values().any(|&v| v != 0)
            || !turns
                .iter()
                .zip([TAU, -TAU])
                .all(|(a, b)| (a - b).abs() < 1e-8)
        {
            return Err(FitError::Coverage);
        }
        vertices.sort_by(|a, b| a.0.total_cmp(&b.0).then(b.1.total_cmp(&a.1)));
        vertices.dedup_by(|a, b| a.0 == b.0);
        let mut outer = 0f64;
        for (_, r) in vertices.iter_mut().rev() {
            outer = outer.max(*r);
            *r = outer;
        }
        // Remove redundant triangulation rings before scheduling. Bounds
        // below use the simplified profile, including every crossed knot.
        let mut profile: Vec<(f64, f64)> = Vec::new();
        for (z, r) in vertices {
            while let [.., (u, a), (v, b)] = profile.as_slice() {
                if ((r - a) * (v - u) / (z - u) - (b - a)).abs() > 1e-9 {
                    break;
                }
                profile.pop();
            }
            profile.push((z, r));
        }
        super::super::validate(&profile).map_err(|_| FitError::Unsupported)?;
        if profile.last().unwrap().1 <= 0. || profile.len().saturating_mul(wall.len()) > 8_000_000 {
            return Err(FitError::Unsupported);
        }
        let mut result = Self {
            profile,
            inside: 0.,
            outside: 0.,
            deviation: 0.,
        };
        for tri in wall {
            result.check(tri)?;
            if result.inside.max(result.outside) > budget {
                return Err(FitError::Unsupported);
            }
        }
        result.deviation = result.inside.max(result.outside);
        Ok(result)
    }

    fn check(&mut self, tri: Triangle) -> Result<(), FitError> {
        // In each height slab R(z) is affine. The norm minus R is
        // convex, and R minus any unit radial projection is an affine
        // upper bound on R minus the norm. Both bounds peak on vertices
        // of the clipped triangle. Bisect the extreme azimuths to keep
        // the projection tight even with a duplicated vertex direction.
        let p = tri.map(Point3::from_array);
        let mut pair = (Point2::ZERO, Point2::ZERO);
        let mut smallest = f64::INFINITY;
        for i in 0..3 {
            let a = p[i].truncate().normalize();
            let b = p[(i + 1) % 3].truncate().normalize();
            if a.dot(b) < smallest {
                smallest = a.dot(b);
                pair = (a, b);
            }
        }
        let axis = (pair.0 + pair.1).normalize();
        let mut take = |v: Point2, r: f64| -> Result<(), FitError> {
            let lo = axis.dot(v);
            let hi = v.length();
            if !lo.is_finite() || !hi.is_finite() || !r.is_finite() || lo <= 0. {
                return Err(FitError::Unsupported);
            }
            self.inside = self.inside.max(r - lo);
            self.outside = self.outside.max(hi - r);
            Ok(())
        };
        for i in 0..3 {
            let (a, b) = (p[i], p[(i + 1) % 3]);
            take(a.truncate(), super::super::at(&self.profile, a.z))?;
            for &(z, r) in &self.profile {
                if z > a.z.min(b.z) && z < a.z.max(b.z) {
                    take(a.truncate().lerp(b.truncate(), (z - a.z) / (b.z - a.z)), r)?;
                }
            }
        }
        Ok(())
    }
}
