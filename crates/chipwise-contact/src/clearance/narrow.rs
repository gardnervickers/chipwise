use chipwise_geom::{Aabb3, FaceId, Point3, Vec3, glam::DVec2};

use super::{
    axial::AxialBounds,
    candidates,
    scene::{BoundaryPoint, BoundaryTriangle, DistanceSource},
    solid::{Exclusion, Fast, Feature, MAX_COORDINATE, PlacedTool, Solid},
    support::{ContactError, invalid},
};

const MAX_CELLS: usize = 200_000;

#[derive(Clone, Copy)]
pub(super) struct Precision {
    pub tolerance: f64,
    pub cutoff: f64,
    pub motion: bool,
}

impl Precision {
    fn can_prune(self, lower: f64, upper: f64) -> bool {
        if lower < upper - self.tolerance {
            return false;
        }
        // Sweeps also need enough endpoint margin to pay for the travel
        // between samples. Ordinary pose queries refine at the cutoff itself.
        let target = if self.motion {
            self.cutoff + self.tolerance / 2.0
        } else {
            self.cutoff
        };
        upper < self.cutoff || lower >= target || lower >= upper - self.tolerance / 16.0
    }
}

#[derive(Clone, Copy)]
pub(super) struct Witness {
    pub obstacle: Point3,
    pub tool: Point3,
    pub face_id: Option<FaceId>,
    pub distance: f64,
    pub buried: bool,
}

#[derive(Clone, Copy)]
pub(super) struct OpenProbe {
    pub unsigned: f64,
    pub inside: bool,
    pub outside_radius: f64,
    pub threshold: f64,
}

pub(super) struct Distance {
    pub witness: Option<(Witness, Feature)>,
    pub lower: f64,
    // Omits open-mesh burial terms, which need a separate interval proof.
    pub continuous_lower: f64,
    pub open_probe: Option<OpenProbe>,
}

pub(super) fn distance(
    source: &dyn DistanceSource,
    placed: &PlacedTool,
    solid: &Solid,
    exclusion: Option<Exclusion>,
    precision: Precision,
) -> Result<Distance, ContactError> {
    distance_impl(source, placed, solid, exclusion, precision, true, None)
}

pub(super) fn distance_with_axis(
    source: &dyn DistanceSource,
    placed: &PlacedTool,
    solid: &Solid,
    precision: Precision,
    axis: &AxialBounds,
) -> Result<Distance, ContactError> {
    distance_impl(source, placed, solid, None, precision, true, Some(axis))
}

fn distance_impl(
    source: &dyn DistanceSource,
    placed: &PlacedTool,
    solid: &Solid,
    exclusion: Option<Exclusion>,
    precision: Precision,
    fast: bool,
    axial: Option<&AxialBounds>,
) -> Result<Distance, ContactError> {
    let mut result = Distance {
        witness: None,
        lower: f64::INFINITY,
        continuous_lower: f64::INFINITY,
        open_probe: None,
    };
    let Some(source_bounds) = source.bounds() else {
        return Ok(result);
    };
    let origin = placed.part(solid.probe);
    let tool_bounds = placed.bounds(solid);
    if !origin.is_finite()
        || !tool_bounds.min.is_finite()
        || !tool_bounds.max.is_finite()
        || !source_bounds.min.is_finite()
        || !source_bounds.max.is_finite()
        || !source_bounds.min.cmple(source_bounds.max).all()
    {
        return Err(invalid(
            origin,
            "Clearance bounds exceed the supported coordinate range",
        ));
    }
    let exclusion = exclusion.map(|keepout| Exclusion {
        center: placed.local(keepout.center),
        radius: keepout.radius,
    });
    if exclusion.is_some_and(|e| !e.center.is_finite()) {
        return Err(invalid(
            origin,
            "The intended contact location is outside the supported coordinate range",
        ));
    }
    let axial_hit = axial.and_then(|axis| {
        let (direction, plane) = axis.toward(origin);
        let world_direction = direction.get();
        let (support, _) = solid.support(placed.local_vector(world_direction));
        let lower = (plane - placed.tip().dot(world_direction))
            - support
            - solid.roundoff(axis.scale(origin).max(axis.scale(placed.tip())));
        if lower < precision.cutoff + precision.tolerance / 2.0 {
            return None;
        }
        let (hit, probe_lower) = axis.ray_witness(
            source.boundary_bvh()?,
            origin,
            direction,
            plane,
            precision.tolerance,
        )?;
        let upper = solid.distance(placed.local(hit.point), fast).0;
        precision
            .can_prune(lower, upper)
            .then_some((hit, probe_lower, lower))
    });
    let nearest = axial_hit
        .map(|(point, _, _)| point)
        .or_else(|| nearest_boundary(source, origin))
        .ok_or_else(|| invalid(origin, "The obstacle has no usable boundary point"))?;
    let mut scan = Scan {
        solid,
        exclusion,
        precision,
        fast,
        best: None,
        lower: f64::INFINITY,
        remaining: MAX_CELLS,
    };
    let nearest_local = placed.local(nearest.point);
    if !nearest_local.is_finite() {
        return Err(invalid(
            origin,
            "The obstacle boundary distance is outside the supported coordinate range",
        ));
    }
    scan.sample(nearest_local, nearest.face_id);
    let gap = (tool_bounds.min - source_bounds.max).max(source_bounds.min - tool_bounds.max);
    let axis = gap.max_position();
    let mut separated = axial_hit.is_some();
    if let Some((_, _, lower)) = axial_hit {
        #[cfg(test)]
        super::profile::count_axial_prune();
        scan.lower = lower;
    } else if gap[axis] > 0.0 {
        // A world-coordinate plane separates the entire obstacle and tool.
        // A nearest boundary point from the tool support often attains that
        // bound directly, including long moves above planar mesh faces.
        let mut direction = Vec3::ZERO;
        let boundary = if tool_bounds.min[axis] > source_bounds.max[axis] {
            direction[axis] = -1.0;
            source_bounds.max[axis]
        } else {
            direction[axis] = 1.0;
            source_bounds.min[axis]
        };
        let (_, support) = solid.support(placed.local_vector(direction));
        let support = placed.part(support);
        let lower = (boundary - support[axis]) * direction[axis]
            - solid.roundoff(boundary.abs().max(support[axis].abs()));
        if let Some(hit) = nearest_boundary(source, support) {
            scan.sample(placed.local(hit.point), hit.face_id);
        }
        if precision.can_prune(lower, scan.upper()) {
            scan.lower = lower;
            separated = true;
        }
    }

    // Keep the original candidate validation when a mesh could contain
    // vertices outside the supported range for the local projection.
    let mesh_span = (source_bounds.min - placed.tip())
        .abs()
        .max((source_bounds.max - placed.tip()).abs())
        .max_element();
    let bvh = if !separated && mesh_span <= MAX_COORDINATE / 2.0 {
        source.boundary_bvh()
    } else {
        None
    };
    if bvh.is_some()
        && scan.upper() > precision.tolerance
        && solid.z_high - solid.z_low > 2.0 * solid.r_max
        && (solid.fast.is_none() || placed.axis().abs().max_element() < 1.0)
    {
        // On a long tool the burial probe can be far from the closest
        // contact at the tip or an exposed shoulder. Try those points
        // before choosing the radius of the broad phase.
        let mut radius = 0.0;
        let mut last_z = f64::NEG_INFINITY;
        for band in &solid.cylinders {
            if band.r_max <= radius {
                continue;
            }
            radius = band.r_max;
            if band.z_low == last_z {
                continue;
            }
            let cap = placed.part(Point3::Z * band.z_low);
            let gap = (source_bounds.min - cap).max(cap - source_bounds.max);
            if gap.max_element() > radius + scan.upper() {
                continue;
            }
            last_z = band.z_low;
            if let Some(hit) = nearest_boundary(source, cap) {
                scan.sample(placed.local(hit.point), hit.face_id);
            }
        }
    }
    let bounds = scan.best.map_or(source_bounds, |best| {
        let pad = best.distance.max(0.0) + solid.roundoff(best.obstacle.abs().max_element());
        Aabb3 {
            min: (tool_bounds.min - Vec3::splat(pad)).max(source_bounds.min),
            max: (tool_bounds.max + Vec3::splat(pad)).min(source_bounds.max),
        }
    });

    let mut invalid_triangle = false;
    if !separated && bounds.min.cmple(bounds.max).all() {
        #[cfg(test)]
        let clock = super::profile::clock();
        let upper = scan.upper();
        let mut visit = |triangle: BoundaryTriangle| {
            #[cfg(test)]
            let clock = super::profile::clock();
            let points = triangle.vertices.map(|p| placed.local(p));
            if points
                .iter()
                .all(|p| p.is_finite() && p.abs().max_element() <= MAX_COORDINATE)
            {
                scan.triangle(points, triangle.face_id);
            } else {
                invalid_triangle = true;
            }
            #[cfg(test)]
            super::profile::record(clock, |stats, elapsed| {
                stats.triangles += 1;
                stats.narrow += elapsed;
            });
        };
        if let Some(bvh) = bvh.filter(|_| upper.is_finite()) {
            candidates::visit(
                bvh,
                placed,
                solid,
                &bounds,
                upper,
                axial.map(|axis| axis.local_range(placed, solid)),
                &mut visit,
            )?;
        } else {
            source.boundary_candidates(&bounds, &mut visit)?;
        }
        #[cfg(test)]
        super::profile::record(clock, |stats, elapsed| stats.candidates += elapsed);
    }
    if invalid_triangle || scan.best.is_some_and(|best| !best.distance.is_finite()) {
        return Err(invalid(
            origin,
            "A clearance triangle exceeds the supported coordinate range",
        ));
    }

    result.continuous_lower = scan.lower.min(scan.upper());
    result.lower = result.continuous_lower;
    result.witness = scan.best.map(|best| {
        (
            Witness {
                obstacle: placed.part(best.obstacle),
                tool: placed.part(best.tool),
                ..best
            },
            solid.feature_at(best.tool),
        )
    });

    let closed = source.signed_distance_is_lipschitz();
    for probe in solid.probes(exclusion) {
        let point = placed.part(probe);
        let mut boundary = if probe == solid.probe {
            nearest
        } else {
            nearest_boundary(source, point)
                .ok_or_else(|| invalid(point, "The obstacle has no usable boundary point"))?
        };
        let mut distance = norm(point - boundary.point);
        if !distance.is_finite() {
            return Err(invalid(
                point,
                "The burial probe exceeds the supported coordinate range",
            ));
        }
        #[cfg(test)]
        let clock = super::profile::clock();
        let inside = distance > 0.0 && source.contains(point);
        #[cfg(test)]
        super::profile::record(clock, |stats, elapsed| {
            stats.inside_calls += usize::from(distance > 0.0);
            stats.inside += elapsed;
        });
        // The support plane and the ray witness bracket the nearest distance.
        // Use the plane side for an exterior certificate and restore the exact
        // nearest query when a buried witness is needed.
        let probe_lower = axial_hit.map(|(_, lower, _)| lower);
        if inside && probe_lower.is_some() {
            boundary = nearest_boundary(source, point)
                .ok_or_else(|| invalid(point, "The obstacle has no usable boundary point"))?;
            distance = norm(point - boundary.point);
        }
        let signed = if inside {
            -distance
        } else {
            probe_lower.unwrap_or(distance)
        };
        let pad = 64.0 * f64::EPSILON * (1.0 + point.abs().max_element() + distance);
        if inside {
            // With the accessibility mask, the retained probe is itself
            // outside the ball. Its depth into retained material is no
            // larger than its distance to that ball.
            let mut hit = Witness {
                obstacle: boundary.point,
                tool: point,
                face_id: boundary.face_id,
                distance: signed,
                buried: true,
            };
            if let Some(exclusion) = exclusion {
                let radial = probe - exclusion.center;
                let length = norm(radial);
                let ball_depth = exclusion.radius - length;
                if length > 0.0 && ball_depth > signed {
                    hit.distance = ball_depth;
                    hit.obstacle =
                        placed.part(exclusion.center + radial / length * exclusion.radius);
                    hit.face_id = None;
                }
            }
            result.lower = result.lower.min(hit.distance - pad);
            if result
                .witness
                .is_none_or(|(previous, _)| hit.distance < previous.distance)
            {
                result.witness = Some((hit, solid.feature_at(probe)));
            }
        }
        if precision.motion {
            if closed {
                result.continuous_lower = result.continuous_lower.min(signed - pad);
            } else {
                // Sweeps never use an exclusion, so there is one fixed
                // material probe per queried connected sub-solid.
                #[cfg(test)]
                let clock = super::profile::clock();
                let outside_radius = if inside {
                    0.0
                } else {
                    (source.outside_radius(point, (signed - pad).max(0.0)) - pad)
                        .clamp(0.0, (distance - pad).max(0.0))
                };
                #[cfg(test)]
                super::profile::record(clock, |stats, elapsed| stats.outside += elapsed);
                if !outside_radius.is_finite() {
                    return Err(invalid(
                        point,
                        "The obstacle returned an invalid occupancy bound",
                    ));
                }
                result.open_probe = Some(OpenProbe {
                    unsigned: distance + pad,
                    inside,
                    outside_radius,
                    threshold: 0.0,
                });
            }
        }
    }
    Ok(result)
}

fn nearest_boundary(source: &dyn DistanceSource, point: Point3) -> Option<BoundaryPoint> {
    #[cfg(test)]
    let clock = super::profile::clock();
    let nearest = source.nearest_boundary(point);
    #[cfg(test)]
    super::profile::record(clock, |stats, elapsed| {
        stats.nearest_calls += 1;
        stats.nearest += elapsed;
    });
    nearest
}

struct Scan<'a> {
    solid: &'a Solid,
    exclusion: Option<Exclusion>,
    precision: Precision,
    fast: bool,
    best: Option<Witness>,
    lower: f64,
    remaining: usize,
}

impl Scan<'_> {
    fn upper(&self) -> f64 {
        self.best.map_or(f64::INFINITY, |best| best.distance)
    }

    fn sample(&mut self, point: Point3, face: Option<FaceId>) -> f64 {
        let (distance, tool) = self.solid.distance(point, self.fast);
        if distance < self.upper() && self.exclusion.is_none_or(|e| e.retains(point)) {
            self.best = Some(Witness {
                distance,
                obstacle: point,
                tool,
                face_id: face,
                buried: false,
            });
        }
        distance
    }

    fn triangle(&mut self, points: [Point3; 3], face: Option<FaceId>) {
        if self
            .exclusion
            .is_some_and(|e| points.iter().all(|&point| !e.retains(point)))
        {
            return;
        }
        let [a, b, c] = points;
        let roundoff = self
            .solid
            .roundoff(a.abs().max(b.abs()).max(c.abs()).max_element());
        let radial_nearest = nearest_radial(points);
        self.sample(radial_nearest, face);
        for point in points {
            self.sample(point, face);
        }

        // Exact planar slice minima for capped cylinders and annular discs.
        // Cylinders are monotone in r at fixed z. An annulus attains its
        // minimum at the intersection of its radial interval with the
        // triangle's radial interval, or at the closest interval endpoint.
        if self.fast
            && self.exclusion.is_none()
            && a.z == b.z
            && a.z == c.z
            && let Some(fast) = self.solid.fast
        {
            let witness = match fast {
                Fast::Cylinder => radial_nearest,
                Fast::Disc { inner } => {
                    let farthest = points
                        .into_iter()
                        .max_by(|a, b| radial(*a).total_cmp(&radial(*b)));
                    farthest.map_or(radial_nearest, |far| {
                        point_on_radius(radial_nearest, far, inner)
                    })
                }
            };
            self.sample(witness, face);
            let low = radial_lower(points, radial_nearest);
            let lower = match fast {
                Fast::Cylinder => self.solid.distance(Point3::new(low, 0.0, a.z), true).0,
                Fast::Disc { inner } => {
                    let high = points.into_iter().map(radial).fold(0.0, f64::max);
                    (low - self.solid.r_max)
                        .max(inner - high)
                        .max(0.0)
                        .hypot(a.z - self.solid.z_low)
                }
            };
            self.lower = self.lower.min(lower - roundoff);
            return;
        }

        let normal = (b - a).cross(c - a);
        let length = norm(normal);
        let plane_bound = if length > 0.0 {
            let normal = normal / length;
            // Both oriented supporting half-spaces of the solid furnish
            // lower bounds. Use all three vertices to cover roundoff in
            // the computed triangle plane.
            let [pa, pb, pc] = points.map(|p| normal.dot(p));
            let (above, above_point) = self.solid.support(normal);
            let (below, below_point) = self.solid.support(-normal);
            let above = pa.min(pb).min(pc) - above;
            let below = -pa.max(pb).max(pc) - below;
            let supporting = if above >= below {
                above_point
            } else {
                below_point
            };
            // If the supporting point projects onto this face, sample its
            // foot. It attains the lower bound for a separating plane.
            let delta = supporting - a;
            let u = delta.cross(c - a).dot(normal) / length;
            let v = (b - a).cross(delta).dot(normal) / length;
            if u >= 0.0 && v >= 0.0 && u + v <= 1.0 {
                self.sample(a + u * (b - a) + v * (c - a), face);
            }
            above.max(below)
        } else {
            f64::NEG_INFINITY
        };
        self.cell(points, face, plane_bound, roundoff, 0);
    }

    fn cell(
        &mut self,
        points: [Point3; 3],
        face: Option<FaceId>,
        plane_bound: f64,
        roundoff: f64,
        depth: u8,
    ) {
        #[cfg(test)]
        super::profile::count_cell();
        let [a, b, c] = points;
        if self
            .exclusion
            .is_some_and(|e| points.iter().all(|&point| !e.retains(point)))
        {
            return;
        }
        let z_low = a.z.min(b.z).min(c.z);
        let z_high = a.z.max(b.z).max(c.z);
        let axis_gap = (self.solid.z_low - z_high).max(z_low - self.solid.z_high);
        let radial_low = radial_lower(points, nearest_radial(points));
        let mut radial_gap = radial_low - self.solid.r_max;
        if let Some(Fast::Disc { inner }) = self.solid.fast {
            let high = points.into_iter().map(radial).fold(0.0, f64::max);
            radial_gap = radial_gap.max(inner - high);
        }
        let cylinder_bound = if axis_gap > 0.0 || radial_gap > 0.0 {
            axis_gap.max(0.0).hypot(radial_gap.max(0.0))
        } else {
            axis_gap.max(radial_gap)
        };
        let mut bound = plane_bound.max(cylinder_bound);
        if self.solid.cylinders.len() > 1 {
            let mut outside = f64::INFINITY;
            let mut local_radius: f64 = 0.0;
            for band in &self.solid.cylinders {
                let axial = (band.z_low - z_high).max(z_low - band.z_high);
                let radial = radial_low - band.r_max;
                if axial <= 0.0 {
                    local_radius = local_radius.max(band.r_max);
                }
                outside = outside.min(axial.max(0.0).hypot(radial.max(0.0)));
            }
            // Outside every enclosing band, the nearest band gives a gap
            // lower bound. Inside the solid, the radial exit at the same z
            // bounds depth, even when a larger band is nearby at another z.
            let band_bound = if outside > 0.0 {
                outside
            } else {
                (radial_low - local_radius).min(0.0)
            };
            bound = bound.max(band_bound);
        }
        let coarse = bound - roundoff;
        if self.precision.can_prune(coarse, self.upper()) {
            self.lower = self.lower.min(coarse);
            return;
        }
        let center = (a + b + c) / 3.0;
        let radius = norm(a - center).max(norm(b - center)).max(norm(c - center));
        let sampled = self.sample(center, face);
        let lower = (sampled - radius).max(bound) - roundoff;
        if self.precision.can_prune(lower, self.upper())
            || self.remaining == 0
            || depth == 56
            || radius <= roundoff
        {
            self.lower = self.lower.min(lower);
            return;
        }
        self.remaining -= 1;
        let ab = a.lerp(b, 0.5);
        let bc = b.lerp(c, 0.5);
        let ca = c.lerp(a, 0.5);
        for point in [ab, bc, ca] {
            self.sample(point, face);
        }
        for child in [[a, ab, ca], [ab, b, bc], [ca, bc, c], [ab, bc, ca]] {
            self.cell(child, face, plane_bound, roundoff, depth + 1);
        }
    }
}

fn radial(point: Point3) -> f64 {
    point.x.hypot(point.y)
}

fn norm(point: Vec3) -> f64 {
    radial(point).hypot(point.z)
}

fn xy(point: Point3) -> DVec2 {
    DVec2::new(point.x, point.y)
}

// Closest point to the axis in the projected triangle. If the axis pierces
// its projection use barycentric coordinates, otherwise minimize along edges.
fn nearest_radial([a, b, c]: [Point3; 3]) -> Point3 {
    let ab = xy(b - a);
    let ac = xy(c - a);
    let area = ab.perp_dot(ac);
    if area != 0.0 {
        let u = (-xy(a)).perp_dot(ac) / area;
        let v = ab.perp_dot(-xy(a)) / area;
        if u >= 0.0 && v >= 0.0 && u + v <= 1.0 {
            return a + u * (b - a) + v * (c - a);
        }
    }
    let mut best = a;
    let mut radial_sq = xy(a).length_squared();
    for (start, end) in [(a, b), (b, c), (c, a)] {
        let delta = xy(end - start);
        let length_sq = delta.length_squared();
        if length_sq > 0.0 {
            let t = (-xy(start).dot(delta) / length_sq).clamp(0.0, 1.0);
            let point = start.lerp(end, t);
            let sq = xy(point).length_squared();
            if sq < radial_sq {
                best = point;
                radial_sq = sq;
            }
        }
    }
    best
}

// A support line in any direction gives a certified projected radial lower bound.
fn radial_lower(points: [Point3; 3], candidate: Point3) -> f64 {
    let length = radial(candidate);
    if length == 0.0 {
        return 0.0;
    }
    let dir = xy(candidate) / length;
    points
        .into_iter()
        .map(|p| xy(p).dot(dir))
        .fold(f64::INFINITY, f64::min)
        .max(0.0)
}

fn point_on_radius(near: Point3, far: Point3, inner: f64) -> Point3 {
    let r = radial(near);
    if r >= inner {
        return near;
    }
    if radial(far) <= inner {
        return far;
    }
    let delta = xy(far - near);
    let length = delta.x.hypot(delta.y);
    let b = xy(near).dot(delta / length);
    let c = (inner - r) * (inner + r);
    // Positive root without subtracting nearly equal terms.
    let root = c / (b + b.hypot(c.sqrt()));
    near.lerp(far, (root / length).clamp(0.0, 1.0))
}

#[cfg(test)]
use super::test_support::mold as fixtures;

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_cutter::{ComponentKind, ProfilePoint, ProfileSegment, SegmentRole};
    use chipwise_geom::Unit3;
    use std::f64::consts::TAU;

    fn cylinder_and_disc() -> [Solid; 2] {
        let role = SegmentRole::Cutting;
        let line = |start, end| ProfileSegment::Line { start, end, role };
        let p = ProfilePoint::new;
        [
            Solid::new(
                &[
                    line(p(0.0, 0.0), p(0.8, 0.0)),
                    line(p(0.8, 0.0), p(0.8, 1.6)),
                ],
                ComponentKind::Cutter,
            )
            .unwrap(),
            Solid::new(&[line(p(0.25, 0.0), p(0.8, 0.0))], ComponentKind::Cutter).unwrap(),
        ]
    }

    #[test]
    fn horizontal_fast_paths_match_certified_generic_solver() {
        let solids = cylinder_and_disc();
        for solid in &solids {
            for points in [
                [(-1.0, -1.0), (1.0, -1.0), (0.0, 1.0)],
                [(0.01, 0.0), (0.03, 0.04), (0.12, 0.0)],
                [(0.95, -0.2), (1.1, -0.2), (1.0, 0.12)],
            ] {
                for z in [-0.002, 0.0, 0.002, 0.3, 1.599] {
                    let points = points.map(|(x, y)| Point3::new(x, y, z));
                    let run = |fast| {
                        let mut scan = Scan {
                            solid,
                            exclusion: None,
                            precision: Precision {
                                tolerance: 0.0004,
                                cutoff: f64::NEG_INFINITY,
                                motion: false,
                            },
                            fast,
                            best: None,
                            lower: f64::INFINITY,
                            remaining: MAX_CELLS,
                        };
                        scan.triangle(points, None);
                        (scan.lower, scan.upper())
                    };
                    let (fast_lower, fast_upper) = run(true);
                    let (lower, upper) = run(false);
                    assert!((fast_upper - fast_lower).abs() <= 1e-10);
                    assert!((fast_upper - upper).abs() <= 0.0004);
                    assert!(lower <= fast_upper + 1e-10);
                    assert!(upper - lower <= 0.0004 + 1e-10);
                }
            }
        }
    }

    #[test]
    fn fast_paths_and_generic_agree_on_seeded_mold_poses() {
        let mold = fixtures::mold();
        let source = super::super::scene::MeshSource::new(&mold);
        let solids = cylinder_and_disc();
        let mut seed = fixtures::Seed(0x636c_6561_7261_6e63);
        let tol = 0.002;
        for i in 0..32 {
            let theta = TAU * seed.uniform();
            let tilt = 1.7 * seed.uniform();
            let axis = if i % 3 == 0 {
                Unit3::Z
            } else {
                Unit3::new(Vec3::new(
                    tilt.sin() * theta.cos(),
                    tilt.sin() * theta.sin(),
                    tilt.cos(),
                ))
                .unwrap()
            };
            let tip = Point3::new(
                90.0 * seed.uniform() - 45.0,
                65.0 * seed.uniform() - 32.5,
                34.6 + 1.3 * seed.uniform(),
            );
            let placed = PlacedTool::new(crate::ToolPose { tip, axis });
            for solid in &solids {
                let precision = Precision {
                    tolerance: tol,
                    cutoff: 0.0,
                    motion: false,
                };
                let fast =
                    distance_impl(&source, &placed, solid, None, precision, true, None).unwrap();
                let generic =
                    distance_impl(&source, &placed, solid, None, precision, false, None).unwrap();
                let fast = fast.witness.unwrap().0.distance;
                let value = generic.witness.unwrap().0.distance;
                assert!(
                    (fast - value).abs() <= tol,
                    "pose {i} fast={fast} generic={value} tip={tip} axis={axis:?}"
                );
                assert!(generic.lower <= fast + 1e-10);
            }
        }
    }

    #[test]
    fn local_meridian_distances_agree_with_cutter_profiles() {
        use super::super::solid::prepare_cutting;
        use chipwise_cutter::{Cutter, CutterShape};
        let shapes = [
            CutterShape::Flat { diameter: 2.0 },
            CutterShape::Ball { diameter: 2.0 },
            CutterShape::Bull {
                diameter: 2.0,
                corner_radius: 0.25,
            },
            CutterShape::Drill {
                diameter: 2.0,
                point_angle: 1.7,
            },
            CutterShape::TaperedBall {
                ball_diameter: 1.5,
                half_angle: 0.17,
                length: 2.1,
            },
        ];
        let mut seed = fixtures::Seed(0x5750_3033_5344_4621);
        for shape in shapes {
            let cutter = Cutter::new(shape, 2.0).unwrap();
            let solids = prepare_cutting(cutter.profile()).unwrap().cutting;
            assert_eq!(solids.len(), 1);
            let (a, b) = (solids[0].z_low, solids[0].z_high);
            let profile = if cutter.profile().z_range().1 == b {
                cutter.profile().clone()
            } else {
                chipwise_cutter::Profile::new(
                    cutter
                        .profile()
                        .segments()
                        .iter()
                        .copied()
                        .filter(|segment| segment.role() == SegmentRole::Cutting)
                        .collect(),
                )
                .unwrap()
            };
            for _ in 0..300 {
                let radial = 3.0 * seed.uniform();
                let z = a - 1.0 + (b - a + 2.0) * seed.uniform();
                let point = Vec3::new(radial, 0.0, z);
                let expected = profile.signed_distance(radial, z).unwrap();
                let (value, witness) = solids[0].distance(point, false);
                assert!(
                    (value - expected).abs() <= 1e-12,
                    "{point} {value} {expected}"
                );
                assert!((witness.distance(point) - expected.abs()).abs() <= 1e-12);
            }
        }
    }
}
