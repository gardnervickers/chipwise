use super::TriangleFeature;
use crate::mesh::{checked_range, norm};
use crate::{Aabb3, GeomError, Point3, Unit3, Vec3};
use robust::{Coord, orient2d};

pub(super) struct Ray {
    pub origin: Point3,
    pub dir: Vec3,
    axes: [usize; 3],
    shear: [f64; 2],
}

impl Ray {
    pub(super) fn new(origin: Point3, direction: Unit3, max_t: f64) -> Option<Self> {
        if !origin.is_finite() || max_t.is_nan() || max_t < 0.0 {
            return None;
        }
        let dir = direction.get();
        let d = dir.abs();
        let z = if d.x >= d.y && d.x >= d.z {
            0
        } else if d.y >= d.z {
            1
        } else {
            2
        };
        let (mut x, mut y) = ((z + 1) % 3, (z + 2) % 3);
        if dir[z] < 0.0 {
            std::mem::swap(&mut x, &mut y);
        }
        Some(Self {
            origin,
            dir,
            axes: [x, y, z],
            shear: [dir[x] / dir[z], dir[y] / dir[z]],
        })
    }

    pub(super) fn triangle(&self, vertices: [Point3; 3], max_t: f64) -> Option<(f64, [f64; 3])> {
        // Ray-aligned shear as in Woop, Benthin and Wald (2013). Adjacent
        // triangles evaluate their shared projected edge with the same input
        // coordinates and opposite signs.
        let [x, y, z] = self.axes;
        let relative = vertices.map(|vertex| vertex - self.origin);
        let mut projected = relative.map(|v| Coord {
            x: v[x] - self.shear[0] * v[z],
            y: v[y] - self.shear[1] * v[z],
        });
        let scale = projected
            .iter()
            .fold(0.0_f64, |max, p| max.max(p.x.abs()).max(p.y.abs()));
        if scale == 0.0 || !scale.is_finite() {
            return None;
        }
        if !(1e-145..=1e145).contains(&scale) {
            // Scale by a power of two so shared endpoints keep their
            // significands even when adjacent triangles use different scales.
            let exponent = (scale.log2().floor() as i32).clamp(-1022, 1023);
            let scale = 2.0_f64.powi(exponent);
            for p in &mut projected {
                p.x /= scale;
                p.y /= scale;
            }
        }
        let [a, b, c] = projected;
        let weights = [edge(b, c), edge(c, a), edge(a, b)];
        if weights.iter().any(|&w| w < 0.0) && weights.iter().any(|&w| w > 0.0) {
            return None;
        }
        let sum = weights.iter().sum::<f64>();
        if sum == 0.0 || !sum.is_finite() {
            return None;
        }
        let depth_at = |index: usize| relative[index][z];
        let (depth, barycentric) = if let Some(opposite) = weights.iter().position(|&w| w == 0.0) {
            let mut a = (opposite + 1) % 3;
            let mut b = (opposite + 2) % 3;
            if relative[a]
                .x
                .total_cmp(&relative[b].x)
                .then(relative[a].y.total_cmp(&relative[b].y))
                .then(relative[a].z.total_cmp(&relative[b].z))
                .is_gt()
            {
                std::mem::swap(&mut a, &mut b);
            }
            // Calculate a boundary hit entirely from the shared edge.
            // The third triangle vertex cannot move its parameter by an ulp.
            let (u, v) = (projected[a], projected[b]);
            let (l, r) = if (u.x - v.x).abs() >= (u.y - v.y).abs() {
                (u.x.abs(), v.x.abs())
            } else {
                (u.y.abs(), v.y.abs())
            };
            let fraction = l / (l + r);
            let mut barycentric = [0.0; 3];
            barycentric[a] = 1.0 - fraction;
            barycentric[b] = fraction;
            let depth = if fraction == 1.0 {
                depth_at(b)
            } else {
                fraction.mul_add(vertices[b][z] - vertices[a][z], depth_at(a))
            };
            (depth, barycentric)
        } else {
            let barycentric = weights.map(|w| w / sum);
            let za = depth_at(0);
            let zb = vertices[1][z] - vertices[0][z];
            let zc = vertices[2][z] - vertices[0][z];
            let depth = barycentric[2].mul_add(zc, barycentric[1].mul_add(zb, za));
            (depth, barycentric)
        };
        let t = (depth / self.dir[z]) + 0.0;
        (t.is_finite() && t >= 0.0 && t <= max_t).then_some((t, barycentric))
    }
}

fn edge(a: Coord<f64>, b: Coord<f64>) -> f64 {
    // Canonical endpoint order guarantees antisymmetry even when the
    // adaptive predicate estimates a nonzero determinant near cancellation.
    if a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)).is_gt() {
        return -edge(b, a);
    }
    let (p, q) = (a.x * b.y, a.y * b.x);
    let det = p - q;
    if det.abs() <= 4.0 * f64::EPSILON * (p.abs() + q.abs()) {
        orient2d(a, b, Coord { x: 0.0, y: 0.0 })
    } else {
        det
    }
}

pub(super) fn ray_box(bounds: &Aabb3, ray: &Ray, max_t: f64) -> bool {
    slabs(
        bounds.min,
        bounds.max,
        ray.origin,
        ray.dir,
        max_t,
        Vec3::ZERO,
    )
}

pub(super) struct SegmentBounds {
    a: Point3,
    direction: Vec3,
    margin: Vec3,
    coarse: Aabb3,
    aligned_interior: Option<Aabb3>,
}

impl SegmentBounds {
    pub(super) fn new(a: Point3, b: Point3, radius: f64) -> Result<Self, GeomError> {
        if !a.is_finite() || !b.is_finite() {
            return Err(GeomError::NonFinite {
                what: "BVH segment endpoint",
            });
        }
        checked_range("BVH segment radius", radius, 0.0, f64::MAX)?;
        let direction = b - a;
        // Widen by the rounding error in b-a over a parameter in [0, 1].
        let margin = Vec3::splat(radius) + direction.abs() * f64::EPSILON;
        let limit = Vec3::splat(f64::MAX);
        let coarse = Aabb3 {
            min: (a.min(b) - radius).to_array().map(|v| v.next_down()).into(),
            max: (a.max(b) + radius).to_array().map(|v| v.next_up()).into(),
        };
        let coarse = Aabb3 {
            min: coarse.min.max(-limit),
            max: coarse.max.min(limit),
        };
        let aligned_interior = if direction.is_finite()
            && radius > 0.0
            && direction.to_array().iter().filter(|&&d| d != 0.0).count() <= 1
        {
            let low = (a.min(b) - radius).map(f64::next_up);
            let high = (a.max(b) + radius).map(f64::next_down);
            (low.is_finite() && high.is_finite() && low.cmple(high).all()).then_some(Aabb3 {
                min: low,
                max: high,
            })
        } else {
            None
        };
        Ok(Self {
            a,
            direction,
            margin,
            coarse,
            aligned_interior,
        })
    }

    pub(super) fn coarse(&self) -> &Aabb3 {
        &self.coarse
    }

    pub(super) fn axes(&self) -> (Point3, Vec3, Vec3) {
        (self.a, self.direction, self.margin)
    }

    pub(super) fn aligned(&self) -> bool {
        self.direction
            .to_array()
            .iter()
            .filter(|&&d| d != 0.0)
            .count()
            <= 1
    }

    pub(super) fn overlaps_slabs(&self, bounds: &Aabb3) -> bool {
        // For parallel-to-axis travel the inward-rounded enclosing box
        // certifies a parameter in all three slabs. The exact slab path
        // still resolves bounds at the numerical fringe.
        if self.aligned_interior.is_some_and(|inner| {
            inner.min.cmple(bounds.max).all() && bounds.min.cmple(inner.max).all()
        }) {
            return true;
        }
        slabs(
            bounds.min,
            bounds.max,
            self.a,
            self.direction,
            1.0,
            self.margin,
        )
    }
}

pub(super) fn slabs(
    min: Point3,
    max: Point3,
    origin: Point3,
    direction: Vec3,
    max_t: f64,
    margin: Vec3,
) -> bool {
    let mut enter = 0.0_f64;
    let mut exit = max_t;
    for i in 0..3 {
        // If b-a or the slab translation overflows, skip the axis.
        // For segments the enclosing endpoint box still applies.
        let d = direction[i];
        if !d.is_finite() {
            continue;
        }
        let (mut lo, mut hi) = (min[i], max[i]);
        if margin[i] != 0.0 {
            lo = (lo - margin[i]).next_down();
            hi = (hi + margin[i]).next_up();
        }
        if d == 0.0 {
            if origin[i] < lo || origin[i] > hi {
                return false;
            }
            continue;
        }
        let (a, b) = (lo - origin[i], hi - origin[i]);
        if !a.is_finite() || !b.is_finite() {
            continue;
        }
        let (near, far) = if d > 0.0 {
            (a.next_down() / d, b.next_up() / d)
        } else {
            (b.next_up() / d, a.next_down() / d)
        };
        enter = enter.max(near.next_down());
        exit = exit.min(far.next_up());
        if enter > exit {
            return false;
        }
    }
    true
}

pub(super) fn box_distance_sq(bounds: &Aabb3, p: Point3) -> f64 {
    (bounds.min - p)
        .max(p - bounds.max)
        .max(Vec3::ZERO)
        .length_squared()
}

pub(super) fn closest_on_triangle(
    p: Point3,
    triangle: [Point3; 3],
    normal: Unit3,
) -> Option<(Point3, TriangleFeature)> {
    let n = normal.get();
    let q = p - n * (p - triangle[0]).dot(n);
    let mut interior = q.is_finite();
    let mut best = None;
    let mut best_sq = f64::INFINITY;
    for i in 0..3 {
        let [a, b] = [triangle[i], triangle[(i + 1) % 3]];
        let edge = b - a;
        let offset = q - a;
        let side = n.dot(edge.cross(offset));
        // Inside every half-plane means the orthogonal projection wins.
        // Borderline projections go through the edge/vertex classifier.
        if side > 0.0 && side.is_finite() {
            continue;
        }
        interior = false;
        if let Some((point, feature)) = nearest_edge(p, [a, b], i as u8) {
            let sq = (p - point).length_squared();
            if best.is_none_or(|(prior, _)| {
                sq < best_sq || (sq == best_sq && norm(p - point) < norm(p - prior))
            }) {
                best = Some((point, feature));
                best_sq = sq;
            }
        }
    }
    if interior {
        Some((q, TriangleFeature::Face))
    } else {
        best
    }
}

fn nearest_edge(
    p: Point3,
    [mut a, mut b]: [Point3; 2],
    i: u8,
) -> Option<(Point3, TriangleFeature)> {
    // Use the same projection for either winding of a shared edge.
    let reversed =
        a.x.total_cmp(&b.x)
            .then(a.y.total_cmp(&b.y))
            .then(a.z.total_cmp(&b.z))
            .is_gt();
    if reversed {
        std::mem::swap(&mut a, &mut b);
    }
    let edge = b - a;
    let offset = p - a;
    let (projection, length_sq) = (offset.dot(edge), edge.length_squared());
    let fraction = if projection.is_finite() && length_sq.is_normal() {
        projection / length_sq
    } else {
        let edge_scale = edge.abs().max_element();
        let offset_scale = p.abs().max_element().max(a.abs().max_element());
        let e = edge / edge_scale;
        let o = p / offset_scale - a / offset_scale;
        let projection = o.dot(e);
        if projection == 0.0 {
            0.0
        } else {
            (projection / e.length_squared()) / (edge_scale / offset_scale)
        }
    };
    if fraction.is_nan() {
        return None;
    }
    let a_index = if reversed { (i + 1) % 3 } else { i };
    let b_index = if reversed { i } else { (i + 1) % 3 };
    Some(if fraction <= 0.0 {
        (a, TriangleFeature::Vertex(a_index))
    } else if fraction >= 1.0 {
        (b, TriangleFeature::Vertex(b_index))
    } else {
        (a + edge * fraction, TriangleFeature::Edge(i))
    })
}
