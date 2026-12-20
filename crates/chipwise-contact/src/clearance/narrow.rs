use chipwise_geom::{Aabb3, FaceId, Point3, Vec3, glam::DVec2};

use super::{
    axial::AxialBounds,
    candidates,
    scene::{BoundaryPoint, BoundaryTriangle, DistanceSource},
    solid::{Exclusion, Fast, Feature, MAX_COORDINATE, PlacedTool, Solid, axis_hypot},
    support::{ContactError, invalid},
    threshold,
};

const MAX_CELLS: usize = 200_000;

#[cfg(test)]
thread_local! {
    static TRIANGLE_SUPPORT_DISABLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static CELL_SUPPORT_DISABLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
pub(super) fn without_triangle_support<T>(run: impl FnOnce() -> T) -> T {
    disabled(&TRIANGLE_SUPPORT_DISABLED, run)
}

#[cfg(test)]
fn disabled<T>(
    flag: &'static std::thread::LocalKey<std::cell::Cell<bool>>,
    run: impl FnOnce() -> T,
) -> T {
    struct Restore(&'static std::thread::LocalKey<std::cell::Cell<bool>>, bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            self.0.set(self.1);
        }
    }
    let _restore = Restore(flag, flag.replace(true));
    run()
}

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
    pub legacy_lower_range: Option<[f64; 2]>,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Separation<'a> {
    pub canceled: Option<&'a std::sync::atomic::AtomicBool>,
    pub threshold_only: bool,
    // Stop visiting triangles once a witness is below the cutoff. The
    // cutoff decision is unchanged; the reported distance and lower bound
    // can be less refined.
    pub stop_below_cutoff: bool,
    pub simd: bool,
    pub axial: Option<&'a AxialBounds>,
    pub cartesian: bool,
}

pub(super) fn distance(
    source: &dyn DistanceSource,
    placed: &PlacedTool,
    solid: &Solid,
    exclusion: Option<Exclusion>,
    precision: Precision,
) -> Result<Distance, ContactError> {
    distance_impl(
        source,
        placed,
        solid,
        exclusion,
        precision,
        true,
        Separation::default(),
    )
}

pub(super) fn query_distance(
    source: &dyn DistanceSource,
    placed: &PlacedTool,
    solid: &Solid,
    exclusion: Option<Exclusion>,
    precision: Precision,
    separation: Separation<'_>,
) -> Result<Distance, ContactError> {
    distance_impl(
        source, placed, solid, exclusion, precision, true, separation,
    )
}

// The machine sweep only consumes the cutoff decision and a blocking witness.
// Keep the usual distance refinement for callers that report a distance.
pub(super) fn query_body_threshold(
    source: &dyn DistanceSource,
    placed: &PlacedTool,
    solid: &Solid,
    precision: Precision,
    simd: bool,
) -> Result<Distance, ContactError> {
    distance_impl(
        source,
        placed,
        solid,
        None,
        precision,
        true,
        Separation {
            threshold_only: true,
            stop_below_cutoff: false,
            simd,
            cartesian: true,
            axial: None,
            canceled: None,
        },
    )
}

pub(super) fn probe_witness_below(
    source: &dyn DistanceSource,
    placed: &PlacedTool,
    solid: &Solid,
    cutoff: f64,
) -> bool {
    let probe = placed.part(solid.probe);
    nearest_boundary(source, probe).is_some_and(|hit| {
        let local = placed.local(hit.point);
        let scale = local.abs().max_element();
        local.is_finite()
            && scale <= MAX_COORDINATE / 2.0
            && solid.distance(local, true).0 + solid.roundoff(scale) < cutoff
    })
}

fn distance_impl(
    source: &dyn DistanceSource,
    placed: &PlacedTool,
    solid: &Solid,
    exclusion: Option<Exclusion>,
    precision: Precision,
    fast: bool,
    Separation {
        canceled,
        axial,
        cartesian,
        simd,
        threshold_only,
        stop_below_cutoff,
    }: Separation<'_>,
) -> Result<Distance, ContactError> {
    let mut result = Distance {
        witness: None,
        lower: f64::INFINITY,
        continuous_lower: f64::INFINITY,
        open_probe: None,
        legacy_lower_range: None,
    };
    let Some(source_bounds) = source.bounds() else {
        return Ok(result);
    };
    #[cfg(test)]
    super::profile::count_precision(precision);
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
    let closed = source.signed_distance_is_lipschitz();
    let cartesian = if fast && cartesian && exclusion.is_none() {
        cartesian_separation(source, placed, solid, source_bounds, tool_bounds, precision)
    } else {
        None
    };
    if let Some((witness, lower, legacy_lower_range)) = cartesian
        && closed
    {
        // The probe belongs to the tool and lies outside the body box.
        // Its distance to the boundary cannot be less than the tool gap.
        return Ok(Distance {
            witness: Some(placed_witness(placed, solid, witness)),
            lower,
            continuous_lower: lower,
            open_probe: None,
            legacy_lower_range: Some(legacy_lower_range),
        });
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
    let nearest = match (axial_hit, canceled) {
        (Some((point, _, _)), _) => Some(point),
        (None, Some(flag)) => source.nearest_boundary_until(origin, flag)?,
        (None, None) => nearest_boundary(source, origin),
    }
    .ok_or_else(|| invalid(origin, "The obstacle has no usable boundary point"))?;
    let triangle_support = fast && exclusion.is_none();
    #[cfg(test)]
    let triangle_support = triangle_support && !TRIANGLE_SUPPORT_DISABLED.get();
    let nose_center = triangle_support.then(|| solid.nose_center()).flatten();
    let mut scan = Scan {
        solid,
        exclusion,
        precision,
        threshold_only,
        fast,
        triangle_support,
        arithmetic: if simd {
            crate::ContactBackend::Simd.arch()
        } else {
            pulp::Arch::Scalar
        },
        nose_center,
        best: None,
        lower: f64::INFINITY,
        remaining: MAX_CELLS,
        #[cfg(test)]
        work: None,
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
    let mut separated = axial_hit.is_some() || cartesian.is_some();
    if let Some((witness, lower, legacy_lower_range)) = cartesian {
        scan.sample_projection(
            witness.obstacle,
            witness.face_id,
            (witness.distance, witness.tool),
        );
        scan.lower = lower;
        result.legacy_lower_range = Some(legacy_lower_range);
    } else if let Some((_, _, lower)) = axial_hit {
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
        if scan.can_prune(lower) {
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
        if let Some(center) = nose_center
            && let Some(hit) = nearest_boundary(source, placed.part(center))
        {
            scan.sample(placed.local(hit.point), hit.face_id);
        }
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
            if threshold_only && scan.upper() <= precision.cutoff
                || stop_below_cutoff && scan.upper() < precision.cutoff
            {
                return;
            }
            #[cfg(test)]
            let clock = super::profile::clock();
            let points = triangle.vertices.map(|p| placed.local(p));
            #[cfg(test)]
            let remaining = scan.remaining;
            #[cfg(test)]
            if clock.is_some() {
                scan.work = Some(TriangleWork::default());
            }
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
                if let Some(work) = scan.work.take() {
                    stats.record_triangle(solid, work, remaining > 0 && scan.remaining == 0);
                }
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
                simd,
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
    result.witness = scan.best.map(|best| placed_witness(placed, solid, best));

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
        let probe_lower = axial_hit.map(|(_, lower, _)| lower);
        let pad_at = |distance| 64.0 * f64::EPSILON * (1.0 + point.abs().max_element() + distance);
        #[cfg(test)]
        let clock = super::profile::clock();
        let (inside, exterior) =
            if precision.motion && !closed && threshold::enabled() && distance > 0.0 {
                let lower = (probe_lower.unwrap_or(distance) - pad_at(distance)).max(0.0);
                let (inside, radius) = source.open_probe(point, lower);
                (inside, Some(radius))
            } else {
                (distance > 0.0 && source.contains(point), None)
            };
        #[cfg(test)]
        super::profile::record(clock, |stats, elapsed| {
            stats.inside_calls += usize::from(distance > 0.0);
            stats.inside += elapsed;
        });
        // The support plane and the ray witness bracket the nearest distance.
        // Use the plane side for an exterior certificate and restore the exact
        // nearest query when a buried witness is needed.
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
        let pad = pad_at(distance);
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
                    (exterior
                        .unwrap_or_else(|| source.outside_radius(point, (signed - pad).max(0.0)))
                        - pad)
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
                let mut probe = OpenProbe {
                    unsigned: distance + pad,
                    inside,
                    outside_radius,
                    threshold: 0.0,
                };
                if let Some(previous) = result.open_probe {
                    probe.unsigned = probe.unsigned.max(previous.unsigned);
                    probe.inside |= previous.inside;
                    probe.outside_radius = probe.outside_radius.min(previous.outside_radius);
                }
                result.open_probe = Some(probe);
            }
        }
    }
    Ok(result)
}

fn cartesian_separation(
    source: &dyn DistanceSource,
    placed: &PlacedTool,
    solid: &Solid,
    body: Aabb3,
    tool: Aabb3,
    precision: Precision,
) -> Option<(Witness, f64, [f64; 2])> {
    let axis = placed.cartesian_axis()?;
    if matches!(solid.fast, Some(Fast::Disc { .. }))
        || (tool.min[axis] <= body.max[axis] && body.min[axis] <= tool.max[axis])
        || source.boundary_bvh().is_none()
    {
        return None;
    }
    let tip = placed.tip();
    let scale = body
        .min
        .abs()
        .max(body.max.abs())
        .max(tip.abs())
        .max_element();
    if scale > MAX_COORDINATE / 4.0 {
        return None;
    }
    // The box is beyond an axial end of the tool. Its closest axial
    // coordinate is also the closest to each tool slice. Each slice fills
    // a disc, so its distance increases with the transverse radius.
    // Clamp the transverse coordinates of the tip to minimize that radius.
    let mut closest = tip.clamp(body.min, body.max);
    closest[axis] = if tool.min[axis] > body.max[axis] {
        body.max[axis]
    } else {
        body.min[axis]
    };
    let pad = 4.0 * solid.roundoff(scale);
    let lower = solid.distance(placed.local(closest), true).0 - pad;
    if lower <= precision.cutoff + precision.tolerance || lower <= 0.0 {
        return None;
    }
    // A general mesh may leave the minimizing corner or face unoccupied.
    // Only skip its triangles when a real boundary witness closes the gap.
    let hit = nearest_boundary(source, closest)?;
    let obstacle = placed.local(hit.point);
    let (distance, tool_point) = solid.distance(obstacle, true);
    if !distance.is_finite() || !precision.can_prune(lower, distance) {
        return None;
    }
    let axial_gap = (tool.min[axis] - body.max[axis]).max(body.min[axis] - tool.max[axis]);
    // Even at its work limit, the original scan's enclosing-cylinder
    // bound includes the axial separation. Branches pruned against a
    // witness can lower that floor by at most the distance tolerance.
    let legacy = [axial_gap - pad - precision.tolerance, distance + pad];
    if !precision.motion && legacy[0] <= precision.cutoff {
        return None;
    }
    Some((
        Witness {
            obstacle,
            tool: tool_point,
            face_id: hit.face_id,
            distance,
            buried: false,
        },
        lower.min(distance),
        legacy,
    ))
}

fn placed_witness(placed: &PlacedTool, solid: &Solid, witness: Witness) -> (Witness, Feature) {
    (
        Witness {
            obstacle: placed.part(witness.obstacle),
            tool: placed.part(witness.tool),
            ..witness
        },
        solid.feature_at(witness.tool),
    )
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
    threshold_only: bool,
    fast: bool,
    triangle_support: bool,
    arithmetic: pulp::Arch,
    nose_center: Option<Point3>,
    best: Option<Witness>,
    lower: f64,
    remaining: usize,
    #[cfg(test)]
    work: Option<TriangleWork>,
}

#[cfg(test)]
#[derive(Default)]
pub(super) struct TriangleWork {
    pub cells: usize,
    pub depth: u8,
    pub limited: bool,
    pub best: Option<Witness>,
}

impl Scan<'_> {
    fn upper(&self) -> f64 {
        self.best.map_or(f64::INFINITY, |best| best.distance)
    }

    fn can_prune(&self, lower: f64) -> bool {
        let upper = self.upper();
        (self.threshold_only && (lower > self.precision.cutoff || upper <= self.precision.cutoff))
            || self.precision.can_prune(lower, upper)
    }

    fn sample(&mut self, point: Point3, face: Option<FaceId>) -> f64 {
        let projection = self.solid.distance(point, self.fast);
        self.sample_projection(point, face, projection);
        projection.0
    }

    fn sample_group<const N: usize>(&mut self, points: [Point3; N], face: Option<FaceId>) {
        if matches!(self.arithmetic, pulp::Arch::Scalar) || (self.fast && self.solid.fast.is_some())
        {
            for point in points {
                self.sample(point, face);
            }
        } else {
            let projections = self
                .solid
                .distance_samples(points, self.fast, self.arithmetic);
            for (point, projection) in points.into_iter().zip(projections) {
                self.sample_projection(point, face, projection);
            }
        }
    }

    fn sample_projection(
        &mut self,
        point: Point3,
        face: Option<FaceId>,
        (distance, tool): (f64, Point3),
    ) {
        #[cfg(test)]
        if let Some(work) = &mut self.work
            && work.best.is_none_or(|best| distance < best.distance)
        {
            work.best = Some(Witness {
                distance,
                obstacle: point,
                tool,
                face_id: face,
                buried: false,
            });
        }
        if distance < self.upper() && self.exclusion.is_none_or(|e| e.retains(point)) {
            self.best = Some(Witness {
                distance,
                obstacle: point,
                tool,
                face_id: face,
                buried: false,
            });
        }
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
        let normal = (b - a).cross(c - a);
        let length = norm(normal);
        let normal = if length.is_normal() {
            normal / length
        } else {
            Vec3::ZERO
        };
        let mut extra_bound = f64::NEG_INFINITY;
        if let Some(center) = self.nose_center {
            // On the spherical tip the center-to-triangle direction gives
            // the sphere minimum. Still measure the point and take support
            // against the whole solid, which can extend beyond the sphere.
            let candidate = closest_on_triangle(points, normal, length, center);
            extra_bound = support_bound(self.solid, points, candidate - center);
            if extra_bound - roundoff < self.upper() {
                self.sample(candidate, face);
            }
            if self.can_prune(extra_bound - roundoff) {
                self.lower = self.lower.min(extra_bound - roundoff);
                return;
            }
        }
        let radial_nearest = nearest_radial(points);
        // A composite profile's root cell already uses this bound. If the
        // whole triangle lies farther away than a retained witness, no
        // projection can replace it, the root would prune without splitting,
        // and its lower bound cannot affect min(lower, upper). Keep ties,
        // penetration, and the dedicated nose and planar paths unchanged.
        if self.fast
            && self.solid.fast.is_none()
            && self.nose_center.is_none()
            && self.solid.cylinders.len() > 1
            && self.upper().is_finite()
        {
            let z_low = a.z.min(b.z).min(c.z);
            let z_high = a.z.max(b.z).max(c.z);
            let radial_low = radial_lower(points, radial_nearest);
            if self.band_bound(z_low, z_high, radial_low) - roundoff > self.upper().max(0.0) {
                return;
            }
        }
        self.sample_group([radial_nearest, a, b, c], face);

        // In the tool frame each solid section is a filled disc. At a
        // fixed height signed distance is nondecreasing in radius, even
        // under an overhanging shoulder. Outside, moving out cannot get
        // closer to any filled slice. Inside, it cannot get farther from
        // the exterior of any slice. So the projected radial minimum
        // bounds the entire face, including penetration. A zero-height
        // annulus is the one exception. Its closest radius may lie between
        // the radial extrema of the triangle.
        if self.fast && self.exclusion.is_none() {
            let z_low = a.z.min(b.z).min(c.z);
            let z_high = a.z.max(b.z).max(c.z);
            let span = z_high - z_low;
            // Only collapse a true cross section. A short axial span
            // on a flank can still spend the separation needed for the
            // sweep. Keep the plane and support bounds in that case.
            if span <= roundoff {
                let low = radial_lower(points, radial_nearest);
                let z = z_low.midpoint(z_high);
                let lower = match self.solid.fast {
                    Some(Fast::Disc { inner }) => {
                        let far = points
                            .into_iter()
                            .max_by(|a, b| radial(*a).total_cmp(&radial(*b)))
                            .unwrap();
                        self.sample(point_on_radius(radial_nearest, far, inner), face);
                        chipwise_trig::hypot(
                            (low - self.solid.r_max).max(inner - radial(far)).max(0.0),
                            z - self.solid.z_low,
                        )
                    }
                    _ => self.solid.distance(Point3::new(low, 0.0, z), true).0,
                };
                // A face normal to an inclined tool may have a small
                // nonzero axial span. Signed distance is 1-Lipschitz.
                let bound = lower - (z_high - z).max(z - z_low) - roundoff;
                if self.can_prune(bound) {
                    self.lower = self.lower.min(bound);
                    return;
                }
            }
        }

        let plane_bound = if length.is_normal() {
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
            if let Some(foot) = plane_foot(points, normal, length, supporting) {
                self.sample(foot, face);
            }
            above.max(below)
        } else {
            f64::NEG_INFINITY
        };
        let mut bound = plane_bound.max(extra_bound);
        if self.triangle_support
            && matches!(self.solid.fast, Some(Fast::Cylinder))
            && !self.can_prune(bound - roundoff)
        {
            // Use projections to find a witness and a tight support direction.
            // Each projected point stays on a triangle, and every direction
            // independently bounds the whole triangle.
            let mut point = radial_nearest;
            let mut projection = self.solid.distance(point, true);
            for _ in 0..8 {
                let (distance, tool) = projection;
                if distance <= 0.0 {
                    break;
                }
                bound = bound.max(support_bound(self.solid, points, point - tool));
                if self.can_prune(bound - roundoff) {
                    self.lower = self.lower.min(bound - roundoff);
                    return;
                }
                point = closest_on_triangle(points, normal, length, tool);
                projection = self.solid.distance(point, true);
                self.sample_projection(point, face, projection);
            }
        }
        // The root cell uses the same projected triangle as the sample.
        self.cell(points, face, bound, roundoff, 0, radial_nearest);
    }

    fn band_bound(&self, z_low: f64, z_high: f64, radial_low: f64) -> f64 {
        let mut outside = f64::INFINITY;
        let mut local_radius: f64 = 0.0;
        for band in &self.solid.cylinders {
            let axial = (band.z_low - z_high).max(z_low - band.z_high);
            let radial = radial_low - band.r_max;
            if axial <= 0.0 {
                local_radius = local_radius.max(band.r_max);
            }
            outside = outside.min(axis_hypot(axial.max(0.0), radial.max(0.0)));
        }
        // Outside every enclosing band, the nearest band gives a gap
        // lower bound. Inside the solid, the radial exit at the same z
        // bounds depth, even when a larger band is nearby at another z.
        if outside > 0.0 {
            outside
        } else {
            (radial_low - local_radius).min(0.0)
        }
    }

    /// A narrow section can bound penetration into a wider neighbor.
    /// Intersect the axial range with the solid. For every interior point,
    /// moving to a height strictly inside any nonzero band and radially
    /// just beyond its enclosing radius reaches the exterior. The limiting
    /// distance bounds penetration, even across several shoulders. A flat
    /// shoulder itself has no open height interval and cannot serve as an exit.
    fn shoulder_bound(&self, z_low: f64, z_high: f64, radial_low: f64) -> f64 {
        let low = z_low.max(self.solid.z_low);
        let high = z_high.min(self.solid.z_high);
        let mut bound = f64::NEG_INFINITY;
        for band in &self.solid.cylinders {
            if band.z_low >= band.z_high || band.r_max >= self.solid.r_max {
                continue;
            }
            let dz = (band.z_low - low).max(high - band.z_high).max(0.);
            let dr = (band.r_max - radial_low).max(0.);
            bound = bound.max(-axis_hypot(dr, dz));
        }
        bound
    }

    fn cell(
        &mut self,
        points: [Point3; 3],
        face: Option<FaceId>,
        plane_bound: f64,
        roundoff: f64,
        depth: u8,
        radial_nearest: Point3,
    ) {
        #[cfg(test)]
        if let Some(work) = &mut self.work {
            work.cells += 1;
            work.depth = work.depth.max(depth);
        }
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
        let radial_low = radial_lower(points, radial_nearest);
        let mut radial_gap = radial_low - self.solid.r_max;
        if let Some(Fast::Disc { inner }) = self.solid.fast {
            let high = points.into_iter().map(radial).fold(0.0, f64::max);
            radial_gap = radial_gap.max(inner - high);
        }
        let cylinder_bound = if axis_gap > 0.0 || radial_gap > 0.0 {
            axis_hypot(axis_gap.max(0.0), radial_gap.max(0.0))
        } else {
            axis_gap.max(radial_gap)
        };
        let mut bound = plane_bound.max(cylinder_bound);
        if self.solid.cylinders.len() > 1 {
            bound = bound.max(self.band_bound(z_low, z_high, radial_low));
        }
        if bound < 0. && self.solid.cylinders.len() > 1 && !self.can_prune(bound - roundoff) {
            bound = bound.max(self.shoulder_bound(z_low, z_high, radial_low));
        }
        let coarse = bound - roundoff;
        if self.can_prune(coarse) {
            self.lower = self.lower.min(coarse);
            return;
        }
        let center = (a + b + c) / 3.0;
        let radius = norm(a - center).max(norm(b - center)).max(norm(c - center));
        let (sampled, tool) = self.solid.distance(center, self.fast);
        self.sample_projection(center, face, (sampled, tool));
        let mut lower = (sampled - radius).max(bound);
        let cell_support = self.triangle_support;
        #[cfg(test)]
        let cell_support = cell_support && !CELL_SUPPORT_DISABLED.get();
        if cell_support {
            // The support plane normal to the centre's witness, outward,
            // bounds the signed distance of the whole cell for any solid:
            // a point inside leaves it before passing that plane. Near the
            // closest approach it is tight to second order in the cell's
            // size, the centre less the radius only to first. A long sliver
            // beside a straight flank, equally near all along, resolves in a
            // few cells rather than the whole budget at a fine tolerance
            // (#460).
            let outward = if sampled < 0.0 {
                tool - center
            } else {
                center - tool
            };
            lower = lower.max(support_bound(self.solid, points, outward));
        }
        // Children inherit this triangle's roundoff. Stop splitting when
        // the geometric bound and a witness agree to that precision, but
        // still subtract the full error from the certified lower bound.
        let at_precision = lower >= self.upper() - roundoff;
        let lower = lower - roundoff;
        let pruned = self.can_prune(lower);
        #[cfg(test)]
        if let Some(work) = &mut self.work
            && self.remaining == 0
            && !pruned
        {
            work.limited = true;
        }
        if pruned || at_precision || self.remaining == 0 || depth == 56 || radius <= roundoff {
            self.lower = self.lower.min(lower);
            return;
        }
        self.remaining -= 1;
        let ab = a.lerp(b, 0.5);
        let bc = b.lerp(c, 0.5);
        let ca = c.lerp(a, 0.5);
        self.sample_group([ab, bc, ca], face);
        for child in [[a, ab, ca], [ab, b, bc], [ca, bc, c], [ab, bc, ca]] {
            self.cell(
                child,
                face,
                plane_bound,
                roundoff,
                depth + 1,
                nearest_radial(child),
            );
        }
    }
}

fn support_bound(solid: &Solid, points: [Point3; 3], direction: Vec3) -> f64 {
    let length = norm(direction);
    if !length.is_normal() {
        return f64::NEG_INFINITY;
    }
    let direction = direction / length;
    let [a, b, c] = points.map(|point| direction.dot(point));
    a.min(b).min(c) - solid.support(direction).0
}

fn plane_foot([a, b, c]: [Point3; 3], normal: Vec3, length: f64, point: Point3) -> Option<Point3> {
    let delta = point - a;
    let ab = b - a;
    let ac = c - a;
    let u = delta.cross(ac).dot(normal) / length;
    let v = ab.cross(delta).dot(normal) / length;
    (u >= 0.0 && v >= 0.0 && u + v <= 1.0).then(|| a + u * ab + v * ac)
}

fn closest_on_triangle(points: [Point3; 3], normal: Vec3, length: f64, point: Point3) -> Point3 {
    if length.is_normal()
        && let Some(foot) = plane_foot(points, normal, length, point)
    {
        return foot;
    }
    let [a, b, c] = points;
    [(a, b), (b, c), (c, a)]
        .map(|(start, end)| {
            let edge = end - start;
            let length_sq = edge.length_squared();
            if length_sq > 0.0 {
                let fraction = (point - start).dot(edge) / length_sq;
                return start.lerp(end, fraction.clamp(0.0, 1.0));
            }
            start
        })
        .into_iter()
        .min_by(|a, b| {
            a.distance_squared(point)
                .total_cmp(&b.distance_squared(point))
        })
        .unwrap_or(a)
}

fn radial(point: Point3) -> f64 {
    let squared = xy(point).length_squared();
    if squared.is_normal() {
        squared.sqrt()
    } else {
        chipwise_trig::hypot(point.x, point.y)
    }
}

fn norm(point: Vec3) -> f64 {
    // Cross products of large, valid coordinates can overflow when squared.
    let squared = point.length_squared();
    if squared.is_normal() {
        squared.sqrt()
    } else {
        chipwise_trig::hypot(chipwise_trig::hypot(point.x, point.y), point.z)
    }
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
    let length = chipwise_trig::hypot(delta.x, delta.y);
    let b = xy(near).dot(delta / length);
    let c = (inner - r) * (inner + r);
    // Positive root without subtracting nearly equal terms.
    let root = c / (b + chipwise_trig::hypot(b, c.sqrt()));
    near.lerp(far, (root / length).clamp(0.0, 1.0))
}

#[cfg(test)]
use super::test_support::mold as fixtures;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clearance::test_support as fixtures_3d;
    use chipwise_cutter::{
        ComponentKind, Cutter, CutterShape, ProfilePoint, ProfileSegment, SegmentRole,
    };
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, TAU};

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
    fn band_pruning_preserves_witness_bounds_and_subdivision_budget() {
        let p = ProfilePoint::new;
        let line = |start, end| ProfileSegment::Line {
            start,
            end,
            role: SegmentRole::Cutting,
        };
        let stepped = Solid::new(
            &[
                line(p(0., 0.), p(1., 0.)),
                line(p(1., 0.), p(1., 3.)),
                line(p(1., 3.), p(2., 3.)),
                line(p(2., 3.), p(2., 5.)),
            ],
            ComponentKind::Cutter,
        )
        .unwrap();
        let bull = Cutter::new(
            CutterShape::Bull {
                diameter: 2.,
                corner_radius: 0.25,
            },
            3.,
        )
        .unwrap();
        let rounded = Solid::full_profile(bull.profile()).unwrap();
        let run = |solid: &Solid, points, fast, remaining, arithmetic| {
            // Neither profile has a separate analytic fast path. Turning
            // fast off here isolates the early band check.
            assert!(solid.fast.is_none() && solid.nose_center().is_none());
            let mut scan = Scan {
                solid,
                exclusion: None,
                precision: Precision {
                    tolerance: 0.0004,
                    cutoff: 0.25,
                    motion: true,
                },
                threshold_only: false,
                fast,
                triangle_support: true,
                arithmetic,
                nose_center: None,
                best: None,
                lower: f64::INFINITY,
                remaining,
                work: None,
            };
            scan.sample(Point3::new(1.25, 0., 1.), Some(FaceId(1)));
            scan.work = Some(TriangleWork::default());
            scan.triangle(points, Some(FaceId(2)));
            let w = scan.best.unwrap();
            let bits = |p: Point3| p.to_array().map(f64::to_bits);
            let result = (
                w.face_id,
                bits(w.obstacle),
                bits(w.tool),
                w.distance.to_bits(),
                scan.lower.min(scan.upper()).to_bits(),
                scan.remaining,
            );
            (result, scan.work.unwrap().cells)
        };
        // Inside the full radius but outside the narrow portion at this Z.
        // A tie and the two neighboring floats must still be projected.
        for x in [1.75, 1.25, 1.25_f64.next_up(), 1.25_f64.next_down(), 0.99] {
            let points = [
                Point3::new(x, 0., 1.),
                Point3::new(x, 0.5, 1.),
                Point3::new(x, 0., 1.5),
            ];
            let (result, cells) = run(&stepped, points, true, 12, pulp::Arch::Scalar);
            let (reference, full) = run(&stepped, points, false, 12, pulp::Arch::Scalar);
            assert_eq!(result, reference);
            assert!(full > 0);
            assert_eq!(cells == 0, x == 1.75);
            assert_eq!(result.0, Some(FaceId(if x < 1.25 { 2 } else { 1 })));
        }
        let mut seed = fixtures::Seed(0xb9c2_1aa4_7c61_0274);
        for solid in [&stepped, &rounded] {
            for i in 0..128 {
                let mut points = std::array::from_fn(|_| {
                    Point3::new(
                        6. * seed.uniform() - 3.,
                        6. * seed.uniform() - 3.,
                        7. * seed.uniform() - 1.,
                    )
                });
                if i % 3 == 0 {
                    points[1] = points[0];
                }
                for arch in [pulp::Arch::Scalar, pulp::Arch::new()] {
                    let budget = if i % 2 == 0 { 0 } else { 17 };
                    assert_eq!(
                        run(solid, points, true, budget, arch).0,
                        run(solid, points, false, budget, arch).0,
                        "case {i}"
                    );
                }
            }
        }
    }

    fn stepped_shoulder() -> Solid {
        let p = ProfilePoint::new;
        let line = |start, end| ProfileSegment::Line {
            start,
            end,
            role: SegmentRole::Cutting,
        };
        Solid::new(
            &[
                line(p(0., 0.), p(2., 0.)),
                line(p(2., 0.), p(2., 4.)),
                line(p(2., 4.), p(8., 4.)),
                line(p(8., 4.), p(8., 7.)),
                line(p(8., 7.), p(1., 7.)),
                line(p(1., 7.), p(1., 10.)),
            ],
            ComponentKind::Cutter,
        )
        .unwrap()
    }

    fn shoulder_scan(solid: &Solid) -> Scan<'_> {
        Scan {
            solid,
            exclusion: None,
            precision: Precision {
                tolerance: 0.01,
                cutoff: 0.,
                motion: false,
            },
            threshold_only: false,
            fast: true,
            triangle_support: true,
            arithmetic: pulp::Arch::Scalar,
            nose_center: None,
            best: None,
            lower: f64::INFINITY,
            remaining: MAX_CELLS,
            work: Some(TriangleWork::default()),
        }
    }

    #[test]
    fn a_vertical_cell_can_exit_past_either_shoulder() {
        let solid = stepped_shoulder();
        let scan = shoulder_scan(&solid);
        for (z0, z1, r, expected) in [
            (3.6, 4.65, 1.5, -chipwise_trig::hypot(0.65, 0.5)),
            (3.6, 4.65, 3., -0.65),
            (6.625, 12., 3., -0.375),
            (6.625, 8., 0.75, -chipwise_trig::hypot(0.375, 0.25)),
        ] {
            let bound = scan.shoulder_bound(z0, z1, r);
            assert!((bound - expected).abs() < 1e-10, "{bound} vs {expected}");
            for i in 0..=48 {
                let z = z0 + (z1 - z0) * i as f64 / 48.;
                for dr in [0., 0.2, 2., 7.] {
                    let p = Point3::new(r + dr, 0., z);
                    let (distance, _) = solid.distance(p, false);
                    assert!(
                        bound <= distance + 1e-10,
                        "{p:?} {bound} exceeds {distance}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_face_just_inside_or_outside_a_shoulder_needs_no_subdivision() {
        let solid = stepped_shoulder();
        for (z, expected) in [
            (4.65, -0.65),
            (3.8, 0.2),
            (7., 0.),
            (6.625, -0.375),
            (7.125, 0.125),
        ] {
            for tilt in [0., 1e-12] {
                let mut scan = shoulder_scan(&solid);
                // The middle of the long edge lies over the shoulder.
                // None of the vertices do.
                scan.triangle(
                    [
                        Point3::new(3., -40., z),
                        Point3::new(3., 40., z + tilt),
                        Point3::new(35., 0., z),
                    ],
                    None,
                );
                assert!(
                    (scan.upper() - expected).abs() < 1e-10,
                    "{z} {}",
                    scan.upper()
                );
                assert!(scan.lower <= scan.upper() && scan.upper() - scan.lower < 1e-10);
                assert_eq!(scan.work.unwrap().cells, 0, "{z}");
            }
        }
    }

    #[test]
    fn an_axially_short_flank_preserves_the_separating_plane_for_sweeps() {
        let [cylinder, _] = cylinder_and_disc();
        let stepped = stepped_shoulder();
        // Each triangle lies on a supporting plane translated by the gap.
        // Its axial span is smaller than tolerance, but it is not a section
        // normal to the tool axis. The full gap pays for sweep travel.
        for (solid, radius, z) in [(&cylinder, 0.8, 0.8), (&stepped, 8., 5.)] {
            let mut scan = shoulder_scan(solid);
            scan.precision.motion = true;
            let gap = 0.012;
            let x = radius + gap;
            scan.triangle(
                [
                    Point3::new(x, -1., z),
                    Point3::new(x, 1., z),
                    Point3::new(x, 0., z + 0.008),
                ],
                None,
            );
            assert!((scan.upper() - gap).abs() < 1e-10);
            assert!((scan.lower - gap).abs() < 1e-10, "{}", scan.lower);
        }
    }

    #[test]
    fn horizontal_fast_paths_match_certified_generic_solver() {
        let [cylinder, disc] = cylinder_and_disc();
        let bull = Cutter::new(
            CutterShape::Bull {
                diameter: 1.6,
                corner_radius: 0.3,
            },
            1.6,
        )
        .unwrap();
        let rounded = Solid::full_profile(bull.profile()).unwrap();
        for solid in &[cylinder, disc, rounded] {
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
                            threshold_only: false,
                            fast,
                            triangle_support: fast,
                            arithmetic: pulp::Arch::Scalar,
                            nose_center: None,
                            best: None,
                            lower: f64::INFINITY,
                            remaining: MAX_CELLS,
                            work: None,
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
    fn fast_paths_and_generic_agree_on_seeded_poses() {
        let [cylinder, disc] = cylinder_and_disc();
        let ball = Cutter::new(CutterShape::Ball { diameter: 1.6 }, 1.6).unwrap();
        let ball = Solid::full_profile(ball.profile()).unwrap();
        let solids = [cylinder, disc, ball];
        let mut seed = fixtures::Seed(0x636c_6561_7261_6e63);
        let tol = 0.002;
        for (name, mesh, station) in [
            ("mold", fixtures::mold(), Point3::new(38.0, 27.0, 35.0)),
            (
                "boss",
                fixtures_3d::tessellated_boss(64, 8),
                Point3::new(0.8, 0.0, 4.0),
            ),
            ("plane", fixtures_3d::floor(), Point3::ZERO),
            ("wall", fixtures_3d::wall(), Point3::X * 0.45),
            (
                "edge",
                fixtures_3d::box_mesh(Point3::splat(-2.0), Point3::ZERO),
                -Point3::Y,
            ),
            ("vertex", fixtures_3d::peak(), Point3::new(0.13, 0.0, 2.0)),
        ] {
            let source = super::super::scene::MeshSource::new(&mesh);
            for i in 0..32 {
                let (tilt, azimuth) = match i {
                    0 => (0.0, 0.0),
                    1 => (1e-9, FRAC_PI_4),
                    2 => (FRAC_PI_4, FRAC_PI_4),
                    3 => (FRAC_PI_4, 3.0 * FRAC_PI_4),
                    4 => (FRAC_PI_2, FRAC_PI_4),
                    _ => (FRAC_PI_2 * seed.uniform(), TAU * seed.uniform()),
                };
                let axis = fixtures_3d::tilted_axis(tilt, azimuth);
                let tip =
                    station + Vec3::from_array(std::array::from_fn(|_| seed.uniform() - 0.35));
                let placed = PlacedTool::new(crate::ToolPose { tip, axis });
                for (shape, solid) in ["cylinder", "disc", "ball"].into_iter().zip(&solids) {
                    for motion in [false, true] {
                        let precision = Precision {
                            tolerance: tol,
                            cutoff: if motion { -tol } else { 0.0 },
                            motion,
                        };
                        let run = |fast| {
                            distance_impl(
                                &source,
                                &placed,
                                solid,
                                None,
                                precision,
                                fast,
                                Separation::default(),
                            )
                            .unwrap()
                        };
                        let fast = run(true);
                        let generic = run(false);
                        let upper = |result: &Distance| result.witness.unwrap().0.distance;
                        let context =
                            format!("{name} {shape} pose {i}, {axis:?}, {tip}, motion={motion}");
                        assert!(
                            (upper(&fast) - upper(&generic)).abs() <= tol,
                            "{context}: fast={}, generic={}",
                            upper(&fast),
                            upper(&generic)
                        );
                        assert!(generic.lower <= upper(&fast) + 1e-10, "{context}");
                        assert!(fast.lower <= upper(&generic) + 1e-10, "{context}");
                        assert!(
                            upper(&fast) - fast.lower
                                <= (upper(&generic) - generic.lower).max(tol) + 1e-10,
                            "{context}: fast=[{}, {}], generic=[{}, {}]",
                            fast.lower,
                            upper(&fast),
                            generic.lower,
                            upper(&generic)
                        );
                        if !generic.witness.unwrap().0.buried {
                            assert!(
                                fast.continuous_lower <= upper(&generic) + 1e-10,
                                "{context}"
                            );
                        }
                    }
                }
            }
        }
    }

    /// A long, thin triangle beside a straight flank, as the A28 audit met
    /// it (#460). With its long edge along the flank's generator the flank
    /// is equally near all along it. The support plane through each cell's
    /// witness resolves it in bounded work to the 1e-4 posted step, on a
    /// bull's cylindrical flank and a tapered ball's cone, with the edge
    /// along the generator or skewed, the triangle leaning out of the
    /// tangent plane or in it, turned about the axis, far off the flank,
    /// just off it or just into it.
    #[test]
    fn support_planes_resolve_a_sliver_beside_a_flank_in_few_cells() {
        let bull = Cutter::new(
            CutterShape::Bull {
                diameter: 2.0,
                corner_radius: 0.2,
            },
            4.0,
        )
        .unwrap();
        let taper = 3.0_f64.to_radians();
        let tapered = Cutter::new(
            CutterShape::TaperedBall {
                ball_diameter: 1.0,
                half_angle: taper,
                length: 20.0,
            },
            16.0,
        )
        .unwrap();
        let bull = Solid::full_profile(bull.profile()).unwrap();
        let tapered = Solid::full_profile(tapered.profile()).unwrap();
        // A point on each flank, its outward normal and its generator. The
        // cone's point is at z = 11, so the edge below stays clear of the
        // ball's tangent circle.
        let (sine, cosine) = chipwise_trig::sin_cos(taper);
        let tangent_z = 0.5 * cosine * cosine / (1.0 + sine);
        let cone = Point3::new(0.5 * cosine + (11.0 - tangent_z) * sine / cosine, 0.0, 11.0);
        let flanks = [
            (
                "bull",
                &bull,
                (Point3::new(1.0, 0.0, 2.0), Vec3::X, Vec3::Z),
            ),
            (
                "taper",
                &tapered,
                (
                    cone,
                    Vec3::new(cosine, 0.0, -sine),
                    Vec3::new(sine, 0.0, cosine),
                ),
            ),
        ];
        let tolerance = 1e-4;
        let cutoff = -1e-4;
        let run = |solid: &Solid, points: [Point3; 3], cell_support: bool| {
            let mut scan = Scan {
                solid,
                exclusion: None,
                precision: Precision {
                    tolerance,
                    cutoff,
                    motion: true,
                },
                threshold_only: false,
                fast: true,
                triangle_support: true,
                arithmetic: pulp::Arch::Scalar,
                nose_center: solid.nose_center(),
                best: None,
                lower: f64::INFINITY,
                remaining: MAX_CELLS,
                work: Some(TriangleWork::default()),
            };
            if cell_support {
                scan.triangle(points, None);
            } else {
                disabled(&CELL_SUPPORT_DISABLED, || scan.triangle(points, None));
            }
            let work = scan.work.take().unwrap();
            (scan.lower, scan.upper(), work.cells, work.limited)
        };
        // The 16 mm long edge touches the flank, `gap` off it, along the
        // generator or `skew` across it. The apex, 0.05 mm off, leans
        // `oblique` out of the flank's tangent plane, and the whole turns
        // by `azimuth` about the axis.
        let sliver = |(surface, normal, generator): (Point3, Vec3, Vec3),
                      gap: f64,
                      skew: f64,
                      oblique: f64,
                      azimuth: f64| {
            let touch = surface + normal * gap;
            let (skew_sin, skew_cos) = chipwise_trig::sin_cos(skew);
            let along = generator * skew_cos + generator.cross(normal) * skew_sin;
            let across = normal.cross(along);
            let (oblique_sin, oblique_cos) = chipwise_trig::sin_cos(oblique);
            let width = (normal * oblique_sin + across * oblique_cos) * 0.05;
            let (sin, cos) = chipwise_trig::sin_cos(azimuth);
            [touch - along * 8.0, touch + along * 8.0, touch + width]
                .map(|p| Point3::new(p.x * cos - p.y * sin, p.x * sin + p.y * cos, p.z))
        };

        // The A28 clearance, and either side of the cutoff.
        for (name, solid, flank) in flanks {
            for gap in [0.36, 2e-4, -2e-4] {
                for skew in [0.0, 28.0_f64] {
                    for oblique in [0.0, 28.0, 60.0_f64] {
                        for azimuth in [0.0, 1.0] {
                            let context = format!(
                                "{name} gap {gap}, skew {skew}°, oblique {oblique}°, \
                                 azimuth {azimuth}"
                            );
                            let points = sliver(
                                flank,
                                gap,
                                skew.to_radians(),
                                oblique.to_radians(),
                                azimuth,
                            );
                            let (lower, upper, cells, limited) = run(solid, points, true);
                            assert!(!limited && cells <= 5_000, "{context}: {cells} cells");
                            // The flank is convex, so every point of the
                            // triangle is at least `gap` off it, and the edge
                            // touches it at `gap`.
                            assert!(lower <= gap + 1e-12, "{context}: {lower}");
                            assert!(upper >= gap - 1e-12, "{context}: {upper}");
                            assert!(upper - lower <= tolerance, "{context}: [{lower}, {upper}]");
                            assert_eq!(lower >= cutoff, gap > cutoff, "{context}: {lower}");
                        }
                    }
                }
            }
        }
        // Against the previous solver, which lacks only the cell support
        // plane. On the bull's flank its enclosing cylinder is the flank, so
        // the radial bound is already exact there. On the cone the enclosing
        // cylinders lie outside the flank below their tops, an oblique
        // triangle's plane cuts the cone, and the edge ends above the ball,
        // so the nose support direction is not the flank normal. All of
        // those bounds are loose, and the remaining one, first order in the
        // cell size, spends the budget or many times the cells along the
        // edge.
        for (gap, oblique, azimuth) in [(0.36, 60.0_f64, 0.0), (2e-4, 28.0, 1.0)] {
            let points = sliver(flanks[1].2, gap, 0.0, oblique.to_radians(), azimuth);
            let (previous, _, previous_cells, previous_limited) = run(&tapered, points, false);
            let (_, _, cells, _) = run(&tapered, points, true);
            assert!(previous <= gap + 1e-12, "gap {gap}: {previous}");
            assert!(
                previous_limited || previous_cells >= 8 * cells,
                "gap {gap}: previous {previous_cells} cells, support planes {cells}"
            );
        }
    }

    #[test]
    fn packet_clearance_retains_distance_bits_and_scan_work() {
        let part = fixtures_3d::box_mesh(Point3::splat(-2.0), Point3::ZERO);
        let source = super::super::scene::MeshSource::new(&part);
        let cutter = Cutter::new(
            CutterShape::Bull {
                diameter: 1.2,
                corner_radius: 0.2,
            },
            1.4,
        )
        .unwrap();
        let solid = Solid::full_profile(cutter.profile()).unwrap();
        let mut seed = fixtures::Seed(0x4660_bbaa_9c7a_1ef3);
        let point = |p: Point3| p.to_array().map(f64::to_bits);
        let witness = |w: Witness| {
            (
                point(w.obstacle),
                point(w.tool),
                w.face_id,
                w.distance.to_bits(),
                w.buried,
            )
        };
        let bits = |d: Distance| {
            (
                d.witness.map(|(w, feature)| (witness(w), feature)),
                d.lower.to_bits(),
                d.continuous_lower.to_bits(),
                d.open_probe.map(|p| {
                    (
                        p.unsigned.to_bits(),
                        p.inside,
                        p.outside_radius.to_bits(),
                        p.threshold.to_bits(),
                    )
                }),
                d.legacy_lower_range.map(|range| range.map(f64::to_bits)),
            )
        };
        let mut reached_limit = false;
        for i in 0..24 {
            let tip = Point3::from_array(std::array::from_fn(|_| seed.uniform() - 0.65));
            let placed = PlacedTool::new(crate::ToolPose {
                tip,
                axis: fixtures_3d::tilted_axis(seed.uniform(), 6.0 * seed.uniform()),
            });
            let exclusion = (i % 2 == 0).then_some(Exclusion {
                center: Point3::ZERO,
                radius: 0.1,
            });
            for motion in [false, true] {
                let precision = Precision {
                    tolerance: 0.01,
                    cutoff: -0.01,
                    motion,
                };
                let run = |simd| {
                    super::super::profile::profile(|| {
                        distance_impl(
                            &source,
                            &placed,
                            &solid,
                            exclusion,
                            precision,
                            true,
                            Separation {
                                simd,
                                ..Separation::default()
                            },
                        )
                        .unwrap()
                    })
                };
                let (a, scalar) = run(false);
                let (b, packet) = run(true);
                assert_eq!(bits(scalar), bits(packet), "pose {i}, motion {motion}");
                assert_eq!(
                    (
                        a.poses,
                        a.triangles,
                        a.cells,
                        a.nearest_calls,
                        a.inside_calls
                    ),
                    (
                        b.poses,
                        b.triangles,
                        b.cells,
                        b.nearest_calls,
                        b.inside_calls
                    )
                );
                // Exercise identical limit exhaustion as well as full scans.
                let run_limited = |arithmetic| {
                    let mut scan = Scan {
                        solid: &solid,
                        exclusion,
                        precision,
                        threshold_only: false,
                        fast: true,
                        triangle_support: true,
                        arithmetic,
                        nose_center: None,
                        best: None,
                        lower: f64::INFINITY,
                        remaining: 1,
                        work: Some(TriangleWork::default()),
                    };
                    scan.triangle(
                        [
                            Point3::new(-0.6, 0.9, 0.7),
                            Point3::new(0.4, -0.4, 0.3),
                            Point3::new(0.5, 0.5, -0.1),
                        ],
                        None,
                    );
                    let work = scan.work.unwrap();
                    (
                        scan.best.map(witness),
                        scan.lower.to_bits(),
                        scan.remaining,
                        work.cells,
                        work.depth,
                        work.limited,
                    )
                };
                let limited = run_limited(pulp::Arch::Scalar);
                reached_limit |= limited.5;
                assert_eq!(limited, run_limited(crate::ContactBackend::Simd.arch()));
            }
        }
        assert!(reached_limit);
        let placed = PlacedTool::new(crate::ToolPose {
            tip: Point3::new(f64::MAX, -0.0, 0.0),
            axis: chipwise_geom::Unit3::Z,
        });
        let invalid = |simd| match distance_impl(
            &source,
            &placed,
            &solid,
            None,
            Precision {
                tolerance: 0.01,
                cutoff: 0.0,
                motion: false,
            },
            true,
            Separation {
                simd,
                ..Separation::default()
            },
        )
        .err()
        {
            Some(ContactError::Clearance { location, message }) => (point(location), message),
            _ => panic!("expected clearance coordinate error"),
        };
        assert_eq!(invalid(false), invalid(true));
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
