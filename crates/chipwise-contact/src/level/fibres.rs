use std::sync::OnceLock;

use chipwise_cutter::{Cutter, Profile, ProfilePoint, ProfileSegment};
use chipwise_geom::tolerance::{ToleranceBudget, ToleranceStage};
use chipwise_geom::{Aabb3, Bvh, Point3, Vec3};
use rayon::prelude::*;
use serde::Serialize;

use crate::clearance::{LevelDistance, MeshSource, PreparedLevelDistance};
use crate::locate::PushNarrow;
use crate::{ContactError, LocateQuery, ToolPose};

const PACKET_SIZE: usize = 32;
const MAX_COORDINATE: f64 = 1e100;

/// Closed parameter ranges along one directed fibre, in ascending order.
#[derive(Debug, Default, Clone, PartialEq, Serialize)]
pub struct Fibre {
    /// The union of detected penetrating intervals. The outer end of a
    /// boundary bracket is used where numerical refinement is necessary.
    pub blocked: Vec<[f64; 2]>,
    /// Ranges in which the solver could not certify occupancy. Treat these
    /// ranges as unknown even where an adjacent blocked bracket touches them.
    pub unresolved: Vec<[f64; 2]>,
}

/// Prepared contact queries against one part BVH and one cutter envelope.
pub struct LevelContact<'m> {
    bvh: &'m Bvh<'m>,
    narrow: PushNarrow,
    distance: PreparedLevelDistance,
    nose_shank: Option<(PreparedLevelDistance, f64)>,
    distance_source: OnceLock<MeshSource<'m>>,
    closed: OnceLock<bool>,
    pub(super) tolerance: f64,
    pub(super) contact_share: f64,
    pub(super) z: [f64; 2],
    pub(super) radius: f64,
}

impl<'m> LevelContact<'m> {
    /// Prepare the cutter by applying the allowance in its programmed frame.
    pub fn new(
        bvh: &'m Bvh<'m>,
        cutter: &Cutter,
        allowance: f64,
        budget: &ToleranceBudget,
    ) -> Result<Self, ContactError> {
        Self::from_profile(bvh, cutter.profile(), allowance, budget)
    }

    /// Prepare a custom or assembly profile with the same tip convention.
    pub fn from_profile(
        bvh: &'m Bvh<'m>,
        profile: &Profile,
        allowance: f64,
        budget: &ToleranceBudget,
    ) -> Result<Self, ContactError> {
        if !allowance.is_finite() {
            return Err(super::finite_error("Level allowance", None));
        }
        if allowance < 0.0 {
            return Err(ContactError::InvalidAllowance(allowance));
        }
        let (start, end) = profile.z_range();
        if (end + allowance)
            .abs()
            .max((start - allowance).abs())
            .max(profile.max_radius() + allowance)
            > MAX_COORDINATE
        {
            return Err(ContactError::InvalidCutter(
                "The allowance exceeds the supported profile bounds.".into(),
            ));
        }
        let profile = profile
            .offset(allowance)
            .map_err(|error| ContactError::InvalidCutter(error.to_string()))?;
        let (low, high) = profile.z_range();
        let radius = profile.max_radius();
        let contact_share = budget.share(ToleranceStage::Contact);
        let tolerance = (contact_share * 0.25).min(1e-6);
        let distance = PreparedLevelDistance::new(&profile)?;
        let narrow = PushNarrow::new(profile.clone(), tolerance);
        let nose_shank = narrow.nose_ball().and_then(|(center, _)| {
            let line = profile
                .segments()
                .iter()
                .find_map(|&segment| match segment {
                    ProfileSegment::Line { start, end, role }
                        if start.z == center && start.r == end.r =>
                    {
                        Some((start, end.z, segment, role))
                    }
                    _ => None,
                })?;
            let (corner, shank_end, side, role) = line;
            let cap = ProfileSegment::Line {
                start: ProfilePoint::new(0.0, center),
                end: corner,
                role,
            };
            Profile::new(vec![cap, side])
                .ok()
                .and_then(|part| PreparedLevelDistance::new(&part).ok())
                .map(|distance| (distance, shank_end))
        });
        Ok(Self {
            bvh,
            narrow,
            distance,
            nose_shank,
            distance_source: OnceLock::new(),
            closed: OnceLock::new(),
            tolerance,
            contact_share,
            z: [low, high],
            radius,
        })
    }

    /// Travel refinement tolerance for the translating solver.
    pub const fn numerical_tolerance(&self) -> f64 {
        self.tolerance
    }

    /// Return the complete blocked set for each parallel translating fibre.
    ///
    /// Axis and direction are normalized and must be perpendicular. The
    /// support at strict penetration is used, so grazing by itself is free.
    /// An interior probe classifies gaps between surface intervals using
    /// generalized winding. An open part is interpreted by the same winding
    /// rule and may have no well-defined retained volume.
    pub fn blocked_fibres(
        &self,
        guides: &[Point3],
        axis: Vec3,
        direction: Vec3,
        limits: [f64; 2],
    ) -> Result<Vec<Fibre>, ContactError> {
        let first = guides.first().copied().unwrap_or(Point3::ZERO);
        let basis = self.basis(first, axis, direction, limits)?;
        let packets: Vec<Result<Vec<Fibre>, ContactError>> = guides
            .par_chunks(PACKET_SIZE)
            .map_init(Packet::default, |packet, guides| {
                packet.anchor = None;
                guides
                    .iter()
                    .map(|&guide| self.fibre(guide, basis, limits, packet, guides.len() > 1))
                    .collect()
            })
            .collect();
        packets
            .into_iter()
            .try_fold(Vec::with_capacity(guides.len()), |mut fibres, packet| {
                fibres.extend(packet?);
                Ok(fibres)
            })
    }

    /// Classify a programmed pose against the full translating envelope.
    pub fn blocked_at(&self, pose: ToolPose) -> Result<bool, ContactError> {
        let axis = pose.axis.get();
        let reference = if axis.x.abs() < 0.8 { Vec3::X } else { Vec3::Y };
        let basis = self.basis(pose.tip, axis, axis.cross(reference), [0.0; 2])?;
        let fibre = self.fibre(pose.tip, basis, [0.0; 2], &mut Packet::default(), false)?;
        if fibre.blocked.is_empty() && !fibre.unresolved.is_empty() {
            return Err(ContactError::Precision { location: pose.tip });
        }
        Ok(!fibre.blocked.is_empty())
    }

    pub(super) fn rotary_inputs(&self) -> (&Bvh<'_>, &Profile) {
        (self.bvh, self.narrow.profile())
    }

    pub(super) fn rotary_mesh_source(&self) -> &MeshSource<'m> {
        self.distance_source
            .get_or_init(|| MeshSource::new(self.bvh.mesh()))
    }

    pub(super) fn rotary_ball_has_shank(&self) -> bool {
        self.nose_shank.is_some()
    }

    pub(super) fn projection_range(&self, origin: Point3, axis: Vec3) -> [f64; 2] {
        self.bvh.mesh().vertices().iter().fold(
            [f64::INFINITY, f64::NEG_INFINITY],
            |[low, high], &p| {
                let x = (p - origin).dot(axis);
                [low.min(x), high.max(x)]
            },
        )
    }

    pub(super) fn basis(
        &self,
        guide: Point3,
        axis: Vec3,
        direction: Vec3,
        limits: [f64; 2],
    ) -> Result<[Vec3; 3], ContactError> {
        let query = LocateQuery::new(guide, axis, direction, limits[0], limits[1])?;
        let axis = query.axis.get().normalize();
        let d = query.direction.get().normalize();
        if d.dot(axis).abs() > 16.0 * f64::EPSILON {
            return Err(ContactError::InvalidPushDirection {
                location: Some(guide),
            });
        }
        let side = axis.cross(d).normalize();
        Ok([side.cross(axis).normalize(), side, axis])
    }

    pub(super) fn fibre(
        &self,
        guide: Point3,
        basis: [Vec3; 3],
        limits: [f64; 2],
        packet: &mut Packet,
        reuse: bool,
    ) -> Result<Fibre, ContactError> {
        let [low, high] = limits;
        let [d, side, axis] = basis;
        let middle = low.midpoint(high);
        let tip = guide + middle * d;
        let half = (high - middle).max(middle - low);
        if !tip.is_finite()
            || !half.is_finite()
            || tip.abs().max_element().max(half) > MAX_COORDINATE
        {
            return Err(super::finite_error(
                "Level fibre bounds",
                guide.is_finite().then_some(guide),
            ));
        }
        if self.bvh.mesh().triangles().is_empty() {
            return Ok(Fibre::default());
        }

        // Work near the middle of the fibre. Packets reuse only broad phase
        // data. Each narrow-phase triangle gets the same local coordinates
        // regardless of neighbours or the number of worker threads.
        let mesh_bounds = self.bvh.mesh().bounds();
        let scale = tip
            .abs()
            .max(mesh_bounds.min.abs())
            .max(mesh_bounds.max.abs())
            .max_element()
            .max(half)
            .max(self.radius)
            .max(self.z[0].abs())
            .max(self.z[1].abs())
            .max(1.0);
        let eps = 64.0 * f64::EPSILON * scale;
        if eps * 16.0 >= self.tolerance {
            return Err(ContactError::Precision { location: tip });
        }
        let reuse_radius = if reuse { self.radius * 0.35 } else { 0.0 };
        self.gather(tip, basis, half, reuse_radius, eps, packet)?;
        let mut result = Fibre::default();
        let [z_min, z_max] = self.z;
        let point_query = low == high;
        let output_limits = [low - middle, high - middle];
        for &index in &packet.indices {
            let Some(triangle) = self.bvh.mesh().triangle(index) else {
                continue;
            };
            let [a, b, c] = triangle.map(|p| p - tip);
            let range = |n| {
                let [a, b, c] = [a.dot(n), b.dot(n), c.dot(n)];
                [a.min(b).min(c), a.max(b).max(c)]
            };
            let [zl, zh] = range(axis);
            if zh < z_min - eps || zl > z_max + eps {
                continue;
            }
            let [yl, yh] = range(side);
            let lateral = yl.max(-yh).max(0.0);
            let radius = self.radius + eps;
            if lateral > radius {
                continue;
            }
            let reach = ((radius - lateral) * (radius + lateral)).sqrt() + eps;
            let [xl, xh] = range(d);
            let clipped = [
                (xl - reach).max(output_limits[0]),
                (xh + reach).min(output_limits[1]),
            ];
            if clipped[0] > clipped[1] || covers(&result.blocked, clipped) {
                continue;
            }

            let points = [a, b, c].map(|p| Vec3::new(p.dot(d), p.dot(side), p.dot(axis)));
            self.narrow.intervals(
                points,
                eps,
                |range| {
                    if (!point_query || (range[0] < -2.0 * eps && range[1] > 2.0 * eps))
                        && let Some(range) = intersect(range, output_limits)
                    {
                        insert(&mut result.blocked, range);
                    }
                },
                |range| {
                    if let Some(range) = intersect(range, output_limits) {
                        insert(&mut result.unresolved, range);
                    }
                },
            );
        }

        // When there is no strictly penetrating surface, a point in the
        // axial interior is in material iff the whole cutter is buried.
        // Seamed shells use the BVH's robust 0.5 winding threshold.
        let probe = tip + z_min.midpoint(z_max) * axis;
        if point_query {
            if !result.blocked.is_empty() || self.probe_inside(probe, eps) {
                return Ok(Fibre {
                    blocked: vec![[low, high]],
                    unresolved: vec![],
                });
            }
            if !result.unresolved.is_empty() {
                result.unresolved = vec![[low, high]];
            }
            return Ok(result);
        }
        let intervals = std::mem::take(&mut result.blocked);
        let mut previous = output_limits[0];
        for range in intervals.into_iter().chain([[output_limits[1]; 2]]) {
            let end = range[0];
            if end > previous && self.probe_inside(probe + previous.midpoint(end) * d, eps) {
                insert(&mut result.blocked, [previous, end]);
            }
            if range[1] > range[0] {
                insert(&mut result.blocked, range);
            }
            previous = range[1];
        }
        result
            .unresolved
            .retain(|&range| !covers(&result.blocked, range));
        for ranges in [&mut result.blocked, &mut result.unresolved] {
            for range in ranges.iter_mut() {
                *range = range.map(|t| from_local(t, middle, output_limits, limits));
            }
        }
        Ok(result)
    }

    fn probe_inside(&self, point: Point3, eps: f64) -> bool {
        let mesh_bounds = self.bvh.mesh().bounds();
        point.cmpgt(mesh_bounds.min - eps).all()
            && point.cmplt(mesh_bounds.max + eps).all()
            && self.bvh.is_inside(point)
            && self.bvh.closest_point(point, eps).is_none()
    }

    pub(super) fn distance(
        &self,
        pose: ToolPose,
        tolerance: f64,
        penetration: f64,
        reach: f64,
    ) -> Result<LevelDistance, ContactError> {
        if let Some(distance) = self.ball_distance(pose, tolerance, penetration, reach)? {
            return Ok(distance);
        }
        let source = self.rotary_mesh_source();
        self.distance.at(source, pose, tolerance, penetration)
    }

    fn ball_distance(
        &self,
        pose: ToolPose,
        tolerance: f64,
        penetration: f64,
        reach: f64,
    ) -> Result<Option<LevelDistance>, ContactError> {
        let Some((z, radius)) = self.narrow.nose_ball() else {
            return Ok(None);
        };
        let u = pose.axis.get().normalize();
        let center = pose.tip + z * u;
        let bounds = self.bvh.mesh().bounds();
        let scale = center
            .abs()
            .max(bounds.min.abs())
            .max(bounds.max.abs())
            .max_element()
            + self.radius
            + self.z[1].abs();
        let pad = 128.0 * f64::EPSILON * scale.max(1.0);
        let Some(hit) = self.bvh.closest_point(center, f64::INFINITY) else {
            return Ok(None);
        };
        let distance = hit.point.distance(center);
        let depth = radius - distance - pad;
        if depth > penetration {
            return Ok(Some(LevelDistance {
                free_radius: 0.0,
                blocked_radius: depth - penetration,
            }));
        }
        if !*self.closed.get_or_init(|| self.bvh.mesh().is_closed()) {
            return Ok(None);
        }
        if self.probe_inside(center, pad) {
            return Ok(Some(LevelDistance {
                free_radius: 0.0,
                blocked_radius: distance - pad - penetration,
            }));
        }

        // The complete nose is a sphere. The rest is enclosed by a
        // cylinder from its centre to the top. Test that envelope with a
        // guard as large as the interval's requested displacement or the
        // sphere's available clearance, whichever is smaller.
        let free = (distance - radius - pad + penetration).max(0.0);
        let margin = reach.min(free);
        let a = center - (margin + pad) * u;
        let b = pose.tip + (self.z[1] + margin + pad) * u;
        let radial = Vec3::new(
            chipwise_trig::hypot(u.y, u.z),
            chipwise_trig::hypot(u.x, u.z),
            chipwise_trig::hypot(u.x, u.y),
        );
        let extents = radial * (self.radius + margin + pad) + pad;
        let component_bounds = self.bvh.mesh().bounds();
        let furthest = Vec3::new(
            if u.x >= 0.0 {
                component_bounds.max.x
            } else {
                component_bounds.min.x
            },
            if u.y >= 0.0 {
                component_bounds.max.y
            } else {
                component_bounds.min.y
            },
            if u.z >= 0.0 {
                component_bounds.max.z
            } else {
                component_bounds.min.z
            },
        );
        let cap_clear =
            |end| end == self.z[1] || end - (furthest - pose.tip).dot(u) - pad >= margin;
        let bounds = Aabb3 {
            min: a.min(b) - extents,
            max: a.max(b) + extents,
        };
        let mut upper = Vec::new();
        self.bvh
            .triangles_in_aabb(&bounds, &mut upper)
            .map_err(|_| super::finite_error("Ball level clearance bounds", Some(pose.tip)))?;
        let radial_bound = self.radius + margin + pad;
        let length = self.z[1] - z;
        let reference = if u.x.abs() < 0.75 { Vec3::X } else { Vec3::Y };
        let v = u.cross(reference).normalize();
        let w = u.cross(v);
        for index in upper {
            let Some(triangle) = self.bvh.mesh().triangle(index) else {
                continue;
            };
            let points = triangle.map(|p| p - center);
            let [p, q, r] = points.map(|p| p.dot(u));
            if p.max(q).max(r) < -margin - pad || p.min(q).min(r) > length + margin + pad {
                continue;
            }
            let [p, q, r] = points.map(|p| chipwise_geom::Vec2::new(p.dot(v), p.dot(w)));
            let lo = p.min(q).min(r);
            let hi = p.max(q).max(r);
            let nearest = lo.max(-hi).max(chipwise_geom::Vec2::ZERO);
            if nearest.length() > radial_bound {
                continue;
            }
            if let Some((shank, end)) = &self.nose_shank
                && cap_clear(*end)
            {
                // The part of a standard ball nose below this cap is
                // exactly the union of the sphere and capped cylinder.
                // Any upper rounding must also clear the requested span.
                let source = self.rotary_mesh_source();
                let shank = shank.at(source, pose, tolerance, penetration)?;
                return Ok(Some(LevelDistance {
                    free_radius: margin.min(shank.free_radius),
                    blocked_radius: shank.blocked_radius,
                }));
            }
            return Ok(None);
        }
        Ok(Some(LevelDistance {
            free_radius: margin,
            blocked_radius: 0.0,
        }))
    }

    fn gather(
        &self,
        tip: Point3,
        [d, side, axis]: [Vec3; 3],
        half: f64,
        reuse: f64,
        eps: f64,
        packet: &mut Packet,
    ) -> Result<(), ContactError> {
        if packet.anchor.is_some_and(|p| (tip - p).length() <= reuse) {
            return Ok(());
        }
        packet.anchor = Some(tip);
        let [a, b] = self.z.map(|height| tip + axis * height);
        let extents = d.abs() * (half + self.radius) + side.abs() * self.radius + reuse + eps * 8.0;
        let bounds = Aabb3 {
            min: a.min(b) - extents,
            max: a.max(b) + extents,
        };
        if let Some((center, radius)) = self.narrow.nose_ball() {
            // Enclose the nose and the entire upper profile by thickening
            // the swept axis from the ball centre to the top. Include the
            // displacement to every guide allowed to share this packet.
            let a = tip + center * axis;
            let along = d.abs() * half;
            let core = Aabb3 {
                min: a.min(b) - along,
                max: a.max(b) + along,
            };
            self.bvh.triangles_near_box_in_aabb(
                &core,
                self.radius.max(radius) + reuse + 8.0 * eps,
                &bounds,
                &mut packet.indices,
            )
        } else {
            self.bvh.triangles_in_aabb_with_simd(
                &bounds,
                &mut packet.indices,
                self.bvh.simd_candidates_enabled(),
            )
        }
        .map_err(|_| super::finite_error("Level fibre candidate bounds", Some(tip)))
    }
}

#[derive(Default)]
pub(super) struct Packet {
    anchor: Option<Point3>,
    indices: Vec<u32>,
}

/// Map a parameter relative to `middle` back to the caller's range. The
/// local endpoints return the caller's endpoints exactly, since
/// `(low - middle) + middle` need not round back to `low`.
fn from_local(t: f64, middle: f64, local: [f64; 2], [low, high]: [f64; 2]) -> f64 {
    if t == local[0] {
        low
    } else if t == local[1] {
        high
    } else {
        (t + middle).clamp(low, high)
    }
}

pub(crate) fn covers(ranges: &[[f64; 2]], [low, high]: [f64; 2]) -> bool {
    let i = ranges.partition_point(|range| range[1] < low);
    ranges
        .get(i)
        .is_some_and(|range| range[0] <= low && range[1] >= high)
}

pub(super) fn intersect(a: [f64; 2], b: [f64; 2]) -> Option<[f64; 2]> {
    let range = [a[0].max(b[0]), a[1].min(b[1])];
    (range[0] <= range[1]).then_some(range)
}

pub(crate) fn insert(ranges: &mut Vec<[f64; 2]>, [mut low, mut high]: [f64; 2]) {
    let first = ranges.partition_point(|range| range[1] < low);
    let mut last = first;
    while let Some(&range) = ranges.get(last).filter(|range| range[0] <= high) {
        low = low.min(range[0]);
        high = high.max(range[1]);
        last += 1;
    }
    if first == last {
        ranges.insert(first, [low, high]);
    } else {
        ranges[first] = [low, high];
        if first + 1 < last {
            ranges.drain(first + 1..last);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::from_local;

    /// Asymmetric limits of opposite and equal sign, a few ulps apart, as
    /// `fibre` splits them: `[low, high]`, `middle` and the local limits.
    fn cases() -> Vec<([f64; 2], f64, [f64; 2])> {
        let mut limits = vec![[-1.600_499_999_999_999_8, 1.6005]];
        for base in [0.1_f64, 0.7, 1.6005, 3.3, 12.7, 250.03] {
            let mut low = -base;
            let mut high = 3.0 * base;
            for _ in 0..8 {
                limits.extend([[low, base], [-base, high], [base, high]]);
                low = low.next_up();
                high = high.next_down();
            }
        }
        limits
            .into_iter()
            .map(|[low, high]| {
                let middle = low.midpoint(high);
                ([low, high], middle, [low - middle, high - middle])
            })
            .collect()
    }

    #[test]
    fn local_endpoints_return_exact_limits() {
        let mut naive_losses = 0;
        for (limits, middle, local) in cases() {
            assert_eq!(local.map(|t| from_local(t, middle, local, limits)), limits);
            naive_losses += (0..2)
                .filter(|&i| (local[i] + middle).clamp(limits[0], limits[1]) != limits[i])
                .count();
        }
        // The sweep must include limits that the plain sum fails to recover.
        assert!(naive_losses > 0);
    }

    #[test]
    fn interior_parameters_stay_ordered_inside_limits() {
        for (limits @ [low, high], middle, local) in cases() {
            let ts = [
                local[0] - 1.0,
                local[0],
                local[0].next_up(),
                local[0].next_up().next_up(),
                local[1].next_down().next_down(),
                local[1].next_down(),
                local[1],
                local[1] + 1.0,
            ];
            let mapped = ts.map(|t| from_local(t, middle, local, limits));
            assert!(
                mapped.iter().all(|&x| (low..=high).contains(&x)),
                "{limits:?}"
            );
            assert!(mapped.is_sorted(), "{limits:?}: {mapped:?}");
            // Interior parameters move only by rounding of the sum.
            for (&t, &x) in ts.iter().zip(&mapped).skip(2).take(4) {
                assert_eq!(x, (t + middle).clamp(low, high));
            }
        }
    }
}
