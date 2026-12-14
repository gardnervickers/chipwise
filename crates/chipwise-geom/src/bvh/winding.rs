//! Multipole winding for triangle meshes, following the Taylor expansion and
//! near/far traversal of Barill et al., *Fast Winding Numbers for Soups and
//! Clouds* (2018), DOI 10.1145/3197517.3201337. Moments integrate over each
//! triangle, including its covariance about its centroid.

use super::{Bvh, Children, Node, Primitive};
use crate::glam::Vec3Swizzles;
use crate::mesh::checked_range;
use crate::{GeomError, Point3, TriMesh, Vec3};
use rayon::prelude::*;
use std::f64::consts::PI;

const FULL_SPHERE: f64 = 4.0 * PI;
const INSIDE_THRESHOLD: f64 = 0.5;
const SIGN_ROUNDOFF_MARGIN: f64 = 0.005;
const MIN_APPROXIMATE_ERROR: f64 = 1e-10;

impl Bvh<'_> {
    /// Default absolute Taylor truncation budget for generalized winding.
    pub const DEFAULT_WINDING_ERROR: f64 = 0.01;

    /// Generalized winding number using the default absolute error budget.
    ///
    /// An outward-oriented closed shell contributes one inside and zero
    /// outside, within the documented budget and floating-point roundoff.
    /// Open shells can return fractional values. Non-finite queries yield
    /// NaN. Use [Self::is_inside] to classify points near the 0.5 threshold.
    pub fn winding_number(&self, p: Point3) -> f64 {
        if !p.is_finite() {
            return f64::NAN;
        }
        self.winding_with_budget(p, Self::DEFAULT_WINDING_ERROR)
    }

    /// Evaluates winding with a specified absolute Taylor truncation budget.
    ///
    /// Error is in winding units (one for a full sphere). A node can replace
    /// its triangles by a second-order expansion only if the query is more
    /// than twice its radius away and the summed Taylor error stays within
    /// the budget. The traversal apportions that budget by triangle area.
    /// A budget at or below 1e-10 uses the direct sum. Floating-point roundoff
    /// is additional. The budget must be finite and nonnegative.
    pub fn winding_number_with_accuracy(
        &self,
        p: Point3,
        max_abs_error: f64,
    ) -> Result<f64, GeomError> {
        if !p.is_finite() {
            return Err(GeomError::NonFinite {
                what: "winding query point",
            });
        }
        checked_range("winding error budget", max_abs_error, 0.0, f64::MAX)?;
        Ok(self.winding_with_budget(p, max_abs_error))
    }

    fn winding_with_budget(&self, p: Point3, max_abs_error: f64) -> f64 {
        if max_abs_error <= MIN_APPROXIMATE_ERROR {
            return self.winding_number_exact(p);
        }
        let Some(root) = self.moments().first() else {
            return 0.0;
        };
        if !root.area.is_normal() {
            return self.winding_number_exact(p);
        }
        // Angle-space budget per unit area. Sum the accepted disjoint
        // subtree budgets to get the requested winding-space bound.
        let per_area = (max_abs_error / root.area) * FULL_SPHERE * (1.0 - 64.0 * f64::EPSILON);
        self.winding_estimate(p, per_area).sum.value() / FULL_SPHERE
    }

    /// Returns the direct, compensated sum of triangle solid angles in source
    /// index order. A degenerate triangle or a computed determinant of zero
    /// contributes zero. Non-finite queries yield NaN.
    pub fn winding_number_exact(&self, p: Point3) -> f64 {
        if !p.is_finite() {
            return f64::NAN;
        }
        let mut sum = CompensatedSum::default();
        for i in 0..self.mesh.triangles().len() as u32 {
            sum.add(solid_angle(self.mesh, i, p));
        }
        sum.value() / FULL_SPHERE
    }

    /// Returns generalized winding numbers in input order.
    pub fn winding_number_batch(&self, points: &[Point3]) -> Vec<f64> {
        points
            .par_iter()
            .map(|&point| self.winding_number(point))
            .collect()
    }

    /// Tests whether the direct winding number is at least 0.5.
    ///
    /// For closed meshes a transverse ray gives the signed integer winding.
    /// For open meshes and ambiguous rays, the traversal bounds the error for
    /// accepted nodes. If its interval, widened by another 0.005 winding
    /// units for floating-point error, contains 0.5, the direct sum decides.
    /// A non-finite point is classified as outside.
    pub fn is_inside(&self, p: Point3) -> bool {
        if !p.is_finite() {
            return false;
        }
        if let Some(n) = self.closed_winding(p) {
            return n > 0;
        }
        let estimate = self.winding_estimate(p, f64::INFINITY);
        let value = estimate.sum.value() / FULL_SPHERE;
        let margin = estimate.error.value() / FULL_SPHERE + SIGN_ROUNDOFF_MARGIN;
        if (value - INSIDE_THRESHOLD).abs() > margin {
            value >= INSIDE_THRESHOLD
        } else {
            self.winding_number_exact(p) >= INSIDE_THRESHOLD
        }
    }

    // On an oriented cycle, the winding number is the algebraic intersection
    // count of any transverse ray to infinity. Multiplicity and sign matter
    // for nested, reversed and overlapping shells. Open meshes can have
    // fractional winding and must still use the solid angle sum.
    fn closed_winding(&self, p: Point3) -> Option<i64> {
        if !self.oriented_boundary_edges().is_empty() {
            return None;
        }
        let mut winding = Some(0_i64);
        self.visit_candidates(
            |b| {
                b.max.z >= p.z
                    && b.min.x <= p.x
                    && b.max.x >= p.x
                    && b.min.y <= p.y
                    && b.max.y >= p.y
            },
            |i| {
                if winding.is_none() || self.mesh.triangle_normal(i).is_none() {
                    return;
                }
                let triangle = self.mesh.triangle(i).expect("BVH primitive");
                winding = winding.and_then(|n| Some(n + vertical_crossing(triangle, p)?));
            },
        );
        winding
    }

    /// Returns inside tests in input order.
    pub fn is_inside_batch(&self, points: &[Point3]) -> Vec<bool> {
        points
            .par_iter()
            .map(|&point| self.is_inside(point))
            .collect()
    }

    fn moments(&self) -> &[Expansion] {
        self.data
            .winding
            .get_or_init(|| build_moments(self.mesh, &self.data.nodes, &self.data.primitives))
    }

    fn winding_estimate(&self, p: Point3, per_area: f64) -> Estimate {
        let mut estimate = Estimate::default();
        let moments = self.moments();
        if !moments.is_empty() {
            self.winding_node(moments, 0, p, per_area, &mut estimate);
        }
        estimate
    }

    fn winding_node(
        &self,
        moments: &[Expansion],
        index: usize,
        p: Point3,
        per_area: f64,
        estimate: &mut Estimate,
    ) {
        if let Some((angle, error)) = moments[index].evaluate(p, per_area) {
            estimate.sum.add(angle);
            estimate.error.add(error);
            return;
        }
        match self.data.nodes[index].children {
            Children::Leaf { start, count } => {
                for primitive in &self.data.primitives[start..start + count] {
                    estimate
                        .sum
                        .add(solid_angle(self.mesh, primitive.triangle, p));
                }
            }
            Children::Branch { right } => {
                self.winding_node(moments, index + 1, p, per_area, estimate);
                self.winding_node(moments, right, p, per_area, estimate);
            }
        }
    }
}

#[derive(Default)]
struct CompensatedSum {
    sum: f64,
    correction: f64,
}

impl CompensatedSum {
    fn add(&mut self, term: f64) {
        let adjusted = term - self.correction;
        let next = self.sum + adjusted;
        self.correction = (next - self.sum) - adjusted;
        self.sum = next;
    }

    fn value(&self) -> f64 {
        self.sum
    }
}

#[derive(Default)]
struct Estimate {
    sum: CompensatedSum,
    error: CompensatedSum,
}

// Signed intersection with the positive Z ray. The three projected edge
// functions are unnormalized barycentric coordinates at the ray. Opposite
// signs exclude a hit. Otherwise their common sign gives the orientation,
// and the weighted height determines which half of the line contains it.
fn vertical_crossing(triangle: [Point3; 3], p: Point3) -> Option<i64> {
    let [a, b, c] = triangle.map(|v| v - p);
    let scale = a.abs().max(b.abs()).max(c.abs()).max_element();
    // Keep squared and cubed bounds normal. Each product in a projected
    // determinant is bounded by scale², and the six terms of the height
    // determinant by scale³. Leave room for the coordinate subtractions,
    // products and sums. A tie, including a shared edge, vertex, parallel
    // face or probe on the surface, goes back to generalized winding.
    if !(1e-90..1e90).contains(&scale) {
        return None;
    }
    let tolerance = 64.0 * f64::EPSILON * scale * scale;
    let side = |u: Vec3, v: Vec3| u.x * v.y - u.y * v.x;
    let ab = side(a, b);
    let bc = side(b, c);
    let ca = side(c, a);
    let lo = ab.min(bc).min(ca);
    let hi = ab.max(bc).max(ca);
    if lo < -tolerance && hi > tolerance {
        return Some(0);
    }
    if lo <= tolerance && hi >= -tolerance {
        return None;
    }
    let height = ab * c.z + bc * a.z + ca * b.z;
    if height.abs() <= tolerance * scale {
        return None;
    }
    Some(match (lo > 0.0, height > 0.0) {
        (true, true) => 1,
        (false, false) => -1,
        _ => 0,
    })
}

fn solid_angle(mesh: &TriMesh, index: u32, p: Point3) -> f64 {
    if mesh.triangle_normal(index).is_none() {
        return 0.0;
    }
    let Some([a, b, c]) = mesh.triangle(index) else {
        return 0.0;
    };
    let Some(a) = unit_direction(a, p) else {
        return 0.0;
    };
    let Some(b) = unit_direction(b, p) else {
        return 0.0;
    };
    let Some(c) = unit_direction(c, p) else {
        return 0.0;
    };
    let determinant = a.dot(b.cross(c));
    if determinant != 0.0 {
        return 2.0 * determinant.atan2(1.0 + a.dot(b) + b.dot(c) + c.dot(a));
    }
    0.0
}

#[inline]
fn unit_direction(vertex: Point3, probe: Point3) -> Option<Vec3> {
    let delta = vertex - probe;
    let length_squared = delta.length_squared();
    if length_squared.is_normal() {
        return Some(delta * length_squared.sqrt().recip());
    }
    let delta = if delta.is_finite() {
        delta
    } else {
        let scale = vertex.abs().max_element().max(probe.abs().max_element());
        vertex / scale - probe / scale
    };
    let scale = delta.abs().max_element();
    if scale == 0.0 {
        return None;
    }
    // Vertex and probe are finite. Scaling makes one component ±1, so
    // neither the scaled length nor the unit direction can underflow.
    let scaled = delta / scale;
    Some(scaled / scaled.length())
}

#[derive(Default, Clone, Copy)]
struct Quadratic {
    diagonal: Vec3,
    cyclic: Vec3,
}

impl Quadratic {
    // Coefficients of (a·x)(b·x): diagonal x_i² and cyclic x_i x_(i+1).
    fn product(a: Vec3, b: Vec3) -> Self {
        Self {
            diagonal: a * b,
            cyclic: a * b.yzx() + b * a.yzx(),
        }
    }

    fn add(&mut self, rhs: Self) {
        self.diagonal += rhs.diagonal;
        self.cyclic += rhs.cyclic;
    }

    fn scaled(self, factor: f64) -> Self {
        Self {
            diagonal: self.diagonal * factor,
            cyclic: self.cyclic * factor,
        }
    }
}

#[derive(Default, Clone, Copy)]
struct Cubic {
    diagonal: Vec3,
    next: Vec3,
    previous: Vec3,
    mixed: f64,
}

impl Cubic {
    // Coefficients of q(x)(d·x). Next and previous index x_i² x_(i±1).
    fn add_product(&mut self, q: Quadratic, d: Vec3) {
        self.diagonal += q.diagonal * d;
        self.next += q.diagonal * d.yzx() + q.cyclic * d;
        self.previous += q.diagonal * d.zxy() + q.cyclic.zxy() * d;
        self.mixed += q.cyclic.dot(d.zxy());
    }

    fn add(&mut self, rhs: Self) {
        self.diagonal += rhs.diagonal;
        self.next += rhs.next;
        self.previous += rhs.previous;
        self.mixed += rhs.mixed;
    }
}

#[derive(Default)]
struct Moments {
    center: Point3,
    area: f64,
    // Unsigned position moments about center, used only to bound the remainder.
    position_first: Vec3,
    spread: f64,
    dipole: Vec3,
    linear: Quadratic,
    quadratic: Cubic,
}

impl Moments {
    fn triangle(vertices: [Point3; 3], area: f64, normal: Vec3) -> Self {
        let [a, b, c] = vertices;
        let center = a + (b - a) / 3.0 + (c - a) / 3.0;
        let relative = vertices.map(|vertex| vertex - center);
        let sum = relative[0] + relative[1] + relative[2];
        let mut second = Quadratic::product(sum, sum);
        for vertex in relative {
            second.add(Quadratic::product(vertex, vertex));
        }
        // Uniform barycentric integration gives E[uuᵀ] = (sum_v vvᵀ +
        // (sum_v v)(sum_v v)ᵀ) / 12. Keep E[u] too, since the rounded area
        // centroid need not make the first moment exactly zero.
        let second = second.scaled(1.0 / 12.0);
        let dipole = area * normal;
        let mut quadratic = Cubic::default();
        quadratic.add_product(second, dipole);
        Self {
            center,
            area,
            position_first: sum * (area / 3.0),
            spread: area * second.diagonal.element_sum(),
            dipole,
            linear: Quadratic::product(dipole, sum / 3.0),
            quadratic,
        }
    }

    fn merge(mut self, mut other: Self) -> Self {
        if self.area == 0.0 {
            return other;
        }
        if other.area == 0.0 {
            return self;
        }
        let area = self.area + other.area;
        let delta = other.center - self.center;
        let center = self.center + delta * (other.area / area);
        self.translate(center);
        other.translate(center);
        self.area = area;
        self.position_first += other.position_first;
        self.spread += other.spread;
        self.dipole += other.dipole;
        self.linear.add(other.linear);
        self.quadratic.add(other.quadratic);
        self
    }

    fn translate(&mut self, center: Point3) {
        let shift = self.center - center;
        let shifted = Quadratic::product(self.dipole, shift);
        self.quadratic.add_product(self.linear.scaled(2.0), shift);
        self.quadratic.add_product(shifted, shift);
        self.linear.add(shifted);
        self.spread += 2.0 * shift.dot(self.position_first) + self.area * shift.length_squared();
        self.position_first += self.area * shift;
        self.center = center;
    }
}

#[derive(Default, Clone)]
pub(super) struct Expansion {
    center: Point3,
    diameter_sq: f64,
    radius: f64,
    area: f64,
    mean_sq_radius: f64,
    dipole: Vec3,
    linear: Quadratic,
    quadratic: Cubic,
}

impl Expansion {
    fn new(m: &Moments, node: &Node) -> Self {
        // Bound every point on every triangle using the farthest AABB corner.
        let extent = (node.bounds.max - m.center)
            .abs()
            .max((node.bounds.min - m.center).abs());
        let radius = extent.length() * (1.0 + 64.0 * f64::EPSILON);

        // Apply the trace corrections at build time. For unit direction s,
        // the second and third Taylor numerators are tr(D)-3D(s) and
        // 7.5Q(s) - 0.75 Laplacian(Q)(s), respectively.
        let mut linear = m.linear.scaled(-3.0);
        linear.diagonal += m.linear.diagonal.element_sum();
        let q = m.quadratic;
        let trace = 1.5 * (q.diagonal * 3.0 + q.next.zxy() + q.previous.yzx());
        let quadratic = Cubic {
            diagonal: q.diagonal * 7.5 - trace,
            next: q.next * 7.5 - trace.yzx(),
            previous: q.previous * 7.5 - trace.zxy(),
            mixed: q.mixed * 7.5,
        };
        Self {
            center: m.center,
            diameter_sq: if m.spread.is_normal() && m.area.is_normal() {
                (2.0 * radius) * (2.0 * radius)
            } else {
                // Loss of scale in the moments leaves this node exact.
                f64::INFINITY
            },
            radius,
            area: m.area,
            mean_sq_radius: m.spread / m.area,
            dipole: m.dipole,
            linear,
            quadratic,
        }
    }

    #[inline]
    fn evaluate(&self, p: Point3, per_area: f64) -> Option<(f64, f64)> {
        if self.area == 0.0 {
            return Some((0.0, 0.0));
        }
        let offset = self.center - p;
        let distance_sq = offset.length_squared();
        if !(distance_sq > self.diameter_sq
            && self.diameter_sq.is_normal()
            && distance_sq.is_finite())
        {
            return None;
        }

        let inverse = distance_sq.sqrt().recip();
        let inverse_sq = inverse * inverse;
        let ratio = self.radius * inverse;
        // Integrate the pointwise Taylor remainder for F(r) = r/|r|³.
        // Its third directional derivative in a unit direction has norm
        // at most 24/|r|⁵: the squared numerator in t = cos²(angle)
        // has Bernstein coefficients [81, 216, -144, 576] on [0, 1].
        // The remainder is bounded by that of (d-sR)^-2 at s=1, scaled
        // by |u|³/R³. Integrate using ∫|u|³ dA <= R ∫|u|² dA.
        let separation = 1.0 - ratio;
        let error_per_area =
            (self.mean_sq_radius * inverse_sq) * ratio * (4.0 - 3.0 * ratio) * inverse_sq
                / (separation * separation);
        if !error_per_area.is_finite() || error_per_area > per_area {
            return None;
        }

        let direction = offset * inverse;
        let square = direction * direction;
        let cyclic = direction * direction.yzx();
        let linear = self.linear.diagonal.dot(square) + self.linear.cyclic.dot(cyclic);
        let q = self.quadratic;
        let quadratic = square
            .dot(q.diagonal * direction + q.next * direction.yzx() + q.previous * direction.zxy())
            + q.mixed * cyclic.x * direction.z;
        let angle =
            (self.dipole.dot(direction) + (linear + quadratic * inverse) * inverse) * inverse_sq;
        let error = error_per_area * self.area;
        (angle.is_finite() && error.is_finite()).then_some((angle, error))
    }
}

pub(super) fn build_moments(
    mesh: &TriMesh,
    nodes: &[Node],
    primitives: &[Primitive],
) -> Vec<Expansion> {
    let mut expansions = vec![Expansion::default(); nodes.len()];
    if !nodes.is_empty() {
        build_node_moments(mesh, nodes, primitives, 0, &mut expansions);
    }
    expansions
}

fn build_node_moments(
    mesh: &TriMesh,
    nodes: &[Node],
    primitives: &[Primitive],
    index: usize,
    expansions: &mut [Expansion],
) -> Moments {
    let node = &nodes[index];
    let moments =
        match node.children {
            Children::Leaf { start, count } => primitives[start..start + count].iter().fold(
                Moments::default(),
                |moments, p| match (
                    mesh.triangle(p.triangle),
                    mesh.triangle_area(p.triangle),
                    mesh.triangle_normal(p.triangle),
                ) {
                    (Some(vertices), Some(area), Some(normal)) if area > 0.0 => {
                        moments.merge(Moments::triangle(vertices, area, normal.get()))
                    }
                    (_, _, Some(_)) => Moments {
                        area: f64::NAN,
                        ..moments
                    },
                    _ => moments,
                },
            ),
            Children::Branch { right } => {
                let left = build_node_moments(mesh, nodes, primitives, index + 1, expansions);
                let right = build_node_moments(mesh, nodes, primitives, right, expansions);
                left.merge(right)
            }
        };
    expansions[index] = Expansion::new(&moments, node);
    moments
}
