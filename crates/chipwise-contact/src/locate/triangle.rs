use chipwise_geom::{Point3, Vec2, Vec3};

use super::ContactFeature;
use super::edge::Edge;
use super::surface::{Patch, Peak, circle_half_chord, length, radial, roundoff};

pub(super) struct Triangle {
    points: [Point3; 3],
    ids: [u32; 3],
    radii: [f64; 3],
    edges: [Edge; 3],
    facet: Option<Facet>,
    xy_distance: f64,
    pub(super) min_z: f64,
    pub(super) max_z: f64,
    /// Largest coordinate, whose roundoff bounds a tie between features.
    pub(super) scale: f64,
}

impl Triangle {
    pub(super) fn new(points: [Point3; 3], ids: [u32; 3]) -> Self {
        let [a, b, c] = points;
        let min = a.min(b).min(c);
        let max = a.max(b).max(c);
        let closest = Vec2::ZERO.clamp(radial(min), radial(max));
        let scale = min.abs().max(max.abs()).max_element();
        Self {
            points,
            ids,
            radii: points.map(|p| length(radial(p))),
            edges: std::array::from_fn(|i| {
                let j = (i + 1) % 3;
                Edge::new(points[i], points[j], [ids[i], ids[j]], scale)
            }),
            facet: Facet::new(points, scale),
            xy_distance: length(closest),
            min_z: min.z,
            max_z: max.z,
            scale,
        }
    }

    pub(super) fn may_reach(&self, r: f64) -> bool {
        self.xy_distance - r <= roundoff(r.max(self.xy_distance))
    }

    pub(super) fn min_radius(&self) -> f64 {
        if self
            .facet
            .as_ref()
            .is_some_and(|face| face.contains(Vec2::ZERO))
        {
            return 0.0;
        }
        self.edges
            .iter()
            .map(Edge::min_radius)
            .fold(f64::INFINITY, f64::min)
    }

    pub(super) fn feature_at(&self, point: Point3) -> ContactFeature {
        let scale = self
            .points
            .iter()
            .map(|p| p.abs().max_element())
            .fold(point.abs().max_element(), f64::max);
        let eps = roundoff(scale);
        for (i, p) in self.points.iter().enumerate() {
            if (*p - point).abs().max_element() <= eps {
                return ContactFeature::Vertex(self.ids[i]);
            }
        }
        for (i, a) in self.points.iter().enumerate() {
            let j = (i + 1) % 3;
            let ab = self.points[j] - a;
            let norm = ab.length();
            if norm > 0.0 {
                let unit = ab / norm;
                let p = point - a;
                let along = p.dot(unit);
                if along >= -eps
                    && along <= norm + eps
                    && (p - unit * along).abs().max_element() <= eps
                {
                    let mut edge = [self.ids[i], self.ids[j]];
                    edge.sort_unstable();
                    return ContactFeature::Edge(edge);
                }
            }
        }
        ContactFeature::Facet
    }

    pub(super) fn reflected(&self) -> Self {
        Self::new(self.points.map(|p| Point3::new(p.x, p.y, -p.z)), self.ids)
    }

    // A cheap bound before constructing edges for broad-phase false positives.
    pub(super) fn bounds_reach(points: [Point3; 3], radius: f64) -> bool {
        let padded = radius + roundoff(radius);
        // Both sides can overflow only at extreme scales. Retain the
        // candidate in that case.
        Self::radial_bounds_distance_squared(points) <= padded * padded
    }

    pub(super) fn radial_bounds_distance_squared(points: [Point3; 3]) -> f64 {
        let [a, b, c] = points.map(radial);
        let p = Vec2::ZERO.clamp(a.min(b).min(c), a.max(b).max(c));
        p.length_squared()
    }

    pub(super) fn maximize(&self, patch: Patch, tolerance: f64, best: &mut Peak) -> Result<(), ()> {
        // A patch that could tie the best is still solved for its feature.
        if best.top().is_some_and(|hit| {
            self.max_z - patch.start.z < hit.t - roundoff(self.scale.max(hit.t.abs()))
        }) {
            return Ok(());
        }
        let pad = roundoff(patch.end.r);
        for i in 0..3 {
            if self.radii[i] >= patch.start.r - pad && self.radii[i] <= patch.end.r + pad {
                let r = if (self.radii[i] - patch.end.r).abs() <= pad {
                    patch.end.r
                } else if (self.radii[i] - patch.start.r).abs() <= pad {
                    patch.start.r
                } else {
                    self.radii[i]
                };
                patch.hit(
                    self.points[i],
                    r,
                    ContactFeature::Vertex(self.ids[i]),
                    self.scale,
                    best,
                );
            }
        }
        if let Some(facet) = &self.facet {
            facet.test(patch, best);
        }
        for edge in &self.edges {
            edge.test(patch, tolerance, best)?;
        }
        Ok(())
    }
}

struct Facet {
    points: [Point3; 3],
    projected_edges: [Vec2; 3],
    // Unit normal oriented toward tool +Z.
    normal: Vec3,
    scale: f64,
}

impl Facet {
    fn new(points: [Point3; 3], tie_scale: f64) -> Option<Self> {
        let [a, b, c] = points;
        let ab = b - a;
        let ac = c - a;
        let scale = ab.abs().max(ac.abs()).max_element();
        if scale == 0.0 {
            return None;
        }
        let n = (ab / scale).cross(ac / scale);
        if n.z == 0.0 {
            // At a fixed projected XY, both extremal Z values of a vertical
            // triangle lie on its edges. This also covers zero area.
            return None;
        }
        let normal = (n / n.abs().max_element() * n.z.signum()).normalize();
        let projected_edges = [radial(ab), radial(c - b), radial(-ac)].map(|edge| {
            let scale = edge.abs().max_element();
            if scale > 0.0 {
                edge / scale * n.z.signum()
            } else {
                edge
            }
        });
        Some(Self {
            points,
            projected_edges,
            normal,
            scale: tie_scale,
        })
    }

    fn contains(&self, xy: Vec2) -> bool {
        self.points
            .into_iter()
            .zip(self.projected_edges)
            .all(|(p, edge)| {
                let displacement = xy - radial(p);
                edge.perp_dot(displacement)
                    >= -roundoff((edge.x * displacement.y).abs() + (edge.y * displacement.x).abs())
            })
    }

    fn test(&self, patch: Patch, best: &mut Peak) {
        let xy_normal = radial(self.normal);
        let s = length(xy_normal);
        let outward = if s == 0.0 {
            // Pick a direction from the triangle for a horizontal plane
            // with infinitely many valid rim witnesses. It rotates with
            // the triangle if the tool frame's roll changes.
            let Some((reference, radius)) = self
                .points
                .into_iter()
                .map(radial)
                .map(|p| (p, length(p)))
                .find(|&(_, r)| r > 0.0)
            else {
                return;
            };
            reference / radius
        } else {
            -xy_normal / s
        };
        let submit = |r: f64, best: &mut Peak| {
            let xy = outward * r;
            if self.contains(xy) {
                let delta = self.points.map(|p| radial(p) - xy);
                let scale = delta
                    .iter()
                    .map(|d| d.abs().max_element())
                    .fold(0.0, f64::max);
                if scale == 0.0 {
                    return;
                }
                let [a, b, c] = delta.map(|d| d / scale);
                // Barycentric lifting stays within the mesh's Z range,
                // even when the facet projects to a very narrow triangle.
                let weights = [
                    b.perp_dot(c).abs(),
                    c.perp_dot(a).abs(),
                    a.perp_dot(b).abs(),
                ];
                let sum: f64 = weights.iter().sum();
                if sum > 0.0 {
                    let [a, b, c] = self.points;
                    let z = a.z + ((b.z - a.z) * weights[1] + (c.z - a.z) * weights[2]) / sum;
                    patch.hit(xy.extend(z), r, ContactFeature::Facet, self.scale, best);
                }
            }
        };
        // The constraints truncating an elementary band are circular rims.
        // Their maxima are along the plane gradient or on a triangle edge.
        submit(patch.end.r, best);
        if patch.start.r != patch.end.r && (!patch.flat() || s == 0.0) {
            submit(patch.start.r, best);
        }
        if let Some(r) = patch.facet_stationary_radius(s)
            && r > patch.start.r
            && r < patch.end.r
        {
            submit(r, best);
        }
        if s == 0.0 && patch.flat() {
            let [a, b, c] = self.points;
            let point = a + ((b - a) + (c - a)) / 3.0;
            let r = length(radial(point));
            if (patch.start.r..=patch.end.r).contains(&r) {
                patch.hit(point, r, ContactFeature::Facet, self.scale, best);
            }
        }
    }
}

// Shared disk/line clipping. Snap the computed root at tangency if the
// perpendicular distance differs from the section radius only by roundoff.
pub(super) fn circle_limits(radius: f64, distance: f64) -> Option<f64> {
    let pad = roundoff(radius.max(distance));
    if distance > radius + pad {
        return None;
    }
    if (radius - distance).abs() <= pad {
        return Some(0.0);
    }
    Some(circle_half_chord(radius, distance))
}
