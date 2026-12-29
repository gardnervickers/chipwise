//! Translation against the physical meridian boundary. For a clear start,
//! a first event is on a vertex, an edge tangent/rim, or a facet support/rim.

use chipwise_cutter::{BandSurface, Profile, ProfilePoint, SegmentRole};
use chipwise_geom::{Aabb3, Part, Point3, Rigid, Tool, Vec2, Vec3, VecIn};

use super::arc::Arc;
use super::polynomial::quadratic;
use super::surface::{circle_half_chord, radial, roundoff};
use super::{Contact, ContactError, ContactFeature, LocateQuery, Locator, ToolPose};

#[derive(Clone, Copy)]
pub(super) struct Band {
    pub(super) meridian: Meridian,
    pub(super) index: Option<usize>,
    pub(super) role: SegmentRole,
}

#[derive(Clone, Copy)]
pub(super) enum Meridian {
    Disc {
        z: f64,
        inner: f64,
        outer: f64,
    },
    Line {
        a: ProfilePoint,
        b: ProfilePoint,
    },
    Circle {
        a: ProfilePoint,
        b: ProfilePoint,
        cr: f64,
        cz: f64,
        r: f64,
        outer: bool,
        fast_segment: bool,
    },
}

impl Meridian {
    pub(super) fn rims(self) -> [ProfilePoint; 2] {
        match self {
            Self::Disc { z, inner, outer } => {
                [ProfilePoint::new(inner, z), ProfilePoint::new(outer, z)]
            }
            Self::Line { a, b } | Self::Circle { a, b, .. } => [a, b],
        }
    }

    pub(super) fn radius(self, z: f64) -> f64 {
        match self {
            Self::Disc { outer, .. } => outer,
            Self::Line { a, b } => a.r + (b.r - a.r) * ((z - a.z) / (b.z - a.z)),
            Self::Circle {
                cr, cz, r, outer, ..
            } => cr + circle_half_chord(r, (z - cz).abs()).copysign(if outer { 1.0 } else { -1.0 }),
        }
    }

    fn radius_max(self) -> f64 {
        let [a, b] = self.rims();
        match self {
            Self::Circle {
                cr,
                cz,
                r,
                outer: true,
                ..
            } if a.z < cz && cz < b.z => cr + r,
            _ => a.r.max(b.r),
        }
    }

    fn check(self, q: Point3, eps: f64) -> bool {
        let [a, b] = self.rims();
        let radial = chipwise_trig::hypot(q.x, q.y);
        q.z >= a.z - eps
            && q.z <= b.z + eps
            && match self {
                Self::Disc { inner, outer, .. } => radial >= inner - eps && radial <= outer + eps,
                Self::Line { .. } => (radial - self.radius(q.z.clamp(a.z, b.z))).abs() <= eps,
                Self::Circle {
                    cr, cz, r, outer, ..
                } => {
                    let dr = radial - cr;
                    (if outer { dr >= -eps } else { dr <= eps })
                        && (chipwise_trig::hypot(dr, q.z - cz) - r).abs() <= eps
                }
            }
    }

    fn support(self, n: Vec3) -> f64 {
        let rho = chipwise_trig::hypot(n.x, n.y);
        let [a, b] = self.rims();
        let score = |p: ProfilePoint| n.z * p.z + rho * p.r;
        let mut best = score(a).max(score(b));
        if let Self::Circle {
            cz, r, outer: true, ..
        } = self
        {
            let z = cz + r * n.z / chipwise_trig::hypot(rho, n.z);
            if z >= a.z && z <= b.z {
                best = best.max(score(ProfilePoint::new(self.radius(z), z)));
            }
        }
        best
    }
}

pub(super) fn bands(profile: &Profile) -> Vec<Band> {
    let mut bands: Vec<_> = profile
        .bands()
        .into_iter()
        .enumerate()
        .map(|(i, b)| {
            let p = ProfilePoint::new;
            let meridian = match b.surface {
                BandSurface::Disc {
                    z,
                    r_inner,
                    r_outer,
                } => Meridian::Disc {
                    z,
                    inner: r_inner,
                    outer: r_outer,
                },
                BandSurface::Cylinder { z_low, z_high, r } => Meridian::Line {
                    a: p(r, z_low),
                    b: p(r, z_high),
                },
                BandSurface::Cone {
                    z_low,
                    z_high,
                    r_low,
                    r_high,
                } => Meridian::Line {
                    a: p(r_low, z_low),
                    b: p(r_high, z_high),
                },
                BandSurface::Sphere {
                    center_z,
                    radius,
                    z_low,
                    z_high,
                } => {
                    let at = |z: f64| p(circle_half_chord(radius, (z - center_z).abs()), z);
                    Meridian::Circle {
                        a: at(z_low),
                        b: at(z_high),
                        cr: 0.0,
                        cz: center_z,
                        r: radius,
                        outer: true,
                        fast_segment: false,
                    }
                }
                BandSurface::Torus {
                    center_r,
                    center_z,
                    radius,
                    z_low,
                    z_high,
                    outer,
                } => {
                    let at = |z: f64| {
                        p(
                            center_r
                                + circle_half_chord(radius, (z - center_z).abs())
                                    * if outer { 1.0 } else { -1.0 },
                            z,
                        )
                    };
                    Meridian::Circle {
                        a: at(z_low),
                        b: at(z_high),
                        cr: center_r,
                        cz: center_z,
                        r: radius,
                        outer,
                        fast_segment: false,
                    }
                }
            };
            Band {
                meridian,
                index: Some(i),
                role: b.role,
            }
        })
        .collect();
    if let Some(last) = profile
        .segments()
        .last()
        .map(|s| s.end())
        .filter(|p| p.r > 0.0)
    {
        bands.push(Band {
            meridian: Meridian::Disc {
                z: last.z,
                inner: 0.0,
                outer: last.r,
            },
            index: None,
            role: SegmentRole::NonCutting,
        });
    }
    bands
}

pub(super) fn enable_circle_segments(bands: &mut [Band]) {
    for band in bands {
        if let Meridian::Circle {
            outer: true,
            fast_segment,
            ..
        } = &mut band.meridian
            && band.role == SegmentRole::Cutting
        {
            *fast_segment = true;
        }
    }
}

#[derive(Default)]
pub(super) struct Scratch {
    indices: Vec<u32>,
    simd: bool,
    spans: Vec<BandProjection>,
    space: Option<ProjectionSpace>,
    projections: Vec<ProjectedTriangle>,
    order: [Vec<usize>; 2],
}

#[derive(Clone, Copy)]
struct ProjectionSpace {
    anchor: Point3,
    axis: Vec3,
    basis: [Vec3; 3],
    direction: Vec3,
    half_span: f64,
    reuse_radius: f64,
    error: f64,
}

struct ProjectedTriangle {
    index: u32,
    ranges: [[f64; 2]; 3],
}

impl Scratch {
    pub(super) fn batch(backend: crate::ContactBackend) -> Self {
        Self {
            simd: backend == crate::ContactBackend::Simd,
            ..Self::default()
        }
    }

    pub(super) fn begin_packet(&mut self) {
        self.space = None;
    }

    fn project_candidates(
        &mut self,
        mesh: &chipwise_geom::TriMesh,
        mut space: ProjectionSpace,
        envelope: [[f64; 2]; 3],
    ) {
        self.projections.clear();
        self.projections
            .extend(self.indices.iter().filter_map(|&index| {
                let ids = mesh.triangles()[index as usize];
                let points = ids.map(|i| mesh.vertices()[i as usize] - space.anchor);
                let p = points[0].abs().max(points[1].abs()).max(points[2].abs());
                let error = (8.0 * roundoff(p.max_element())).max(space.error);
                space.error = error;
                let margin = space.reuse_radius + error;
                let mut ranges = [[0.0; 2]; 3];
                for (i, (n, [lo, hi])) in space.basis.into_iter().zip(envelope).enumerate() {
                    let [a, b, c] = points.map(|p| p.dot(n));
                    let [min, max] = [a.min(b).min(c), a.max(b).max(c)];
                    if max < lo - margin || min > hi + margin {
                        return None;
                    }
                    ranges[i] = [min, max];
                }
                Some(ProjectedTriangle { index, ranges })
            }));
        self.order.iter_mut().for_each(Vec::clear);
        self.space = Some(space);
    }

    fn order_from(&mut self, reverse: bool) {
        let order = &mut self.order[usize::from(reverse)];
        if !order.is_empty() {
            return;
        }
        // A band cannot enter above triangle.max(d) - tool.min(d).
        // Sort the inexpensive bounds once for this end of the packet.
        order.extend(0..self.projections.len());
        let front = |candidate: usize| {
            let forward = self.projections[candidate].ranges[2];
            if reverse { -forward[0] } else { forward[1] }
        };
        order.sort_unstable_by(|&a, &b| front(b).total_cmp(&front(a)).then(a.cmp(&b)));
    }
}

struct BandProjection {
    band: Band,
    radius: f64,
    cross: [f64; 2],
    forward: [f64; 2],
}

#[derive(Clone, Copy)]
struct Event {
    t: f64,
    point: Point3,
    feature: ContactFeature,
    triangle: u32,
    band: Band,
}

struct Search {
    d: Vec3,
    low: f64,
    high: f64,
    eps: f64,
    tolerance: f64,
    unresolved: f64,
    best: Option<Event>,
}

impl Search {
    fn submit(
        &mut self,
        t: f64,
        point: Point3,
        feature: ContactFeature,
        triangle: u32,
        band: Band,
    ) {
        if !t.is_finite() || t < self.low - self.eps || t > self.high + self.eps {
            return;
        }
        let t = t.clamp(self.low, self.high);
        let mut event = Event {
            t,
            point,
            feature,
            triangle,
            band,
        };
        if let Some(best) = self.best {
            if (t - best.t).abs() <= self.eps {
                // At a shared rim or feature the algebraically identical
                // parameters can differ by a few ulps. Preserve a stable
                // witness and the larger safe endpoint of the two.
                let order = |hit: Event| {
                    (
                        hit.triangle,
                        hit.feature,
                        hit.band.index.unwrap_or(usize::MAX),
                    )
                };
                if order(best) <= order(event) {
                    event = best;
                }
                event.t = t.max(best.t);
            } else if t < best.t {
                return;
            }
        }
        self.best = Some(event);
    }

    fn resolve(&mut self, t: f64, width: f64) -> Option<f64> {
        let width = if width.is_finite() {
            width.max(0.0)
        } else {
            f64::INFINITY
        };
        if !t.is_finite() || t - width > self.high + self.eps || t + width < self.low - self.eps {
            return None;
        }
        if width <= self.tolerance {
            Some((t + width).min(self.high))
        } else {
            if t - width <= self.high && t + width >= self.low {
                self.unresolved = self.unresolved.max((t + width).min(self.high));
            }
            None
        }
    }

    fn certified(&self) -> bool {
        self.unresolved == f64::NEG_INFINITY
            || self.best.is_some_and(|hit| self.unresolved <= hit.t)
    }

    fn minimum(&self) -> f64 {
        self.best.map_or(self.low, |e| e.t) - self.eps
    }
}

impl Locator<'_> {
    pub(super) fn locate_directional_with(
        &self,
        query: &LocateQuery,
        scratch: &mut Scratch,
        axial: &mut crate::pose::CandidateScratch,
        reuse: bool,
    ) -> Result<Contact, ContactError> {
        let axis = query.axis.get().normalize();
        let direction = query.direction.get().normalize();
        let origin_t = query.t_min.midpoint(query.t_max);
        let pose = ToolPose {
            tip: query.guide + origin_t * direction,
            axis: query.axis,
        };
        let frame = pose.to_tool_frame()?;
        let d = frame.apply_vec(VecIn::new(direction)).into_inner();
        // Unit-vector normalization and the roll transform contribute a
        // few ulps at exact axial and transverse orientations.
        let d = if d.z.abs() <= 4.0 * f64::EPSILON {
            d.with_z(0.0).normalize()
        } else if chipwise_trig::hypot(d.x, d.y) <= 4.0 * f64::EPSILON {
            Vec3::Z * d.z.signum()
        } else {
            d.normalize()
        };
        let start = query.guide + query.t_max * direction;
        let end = query.guide + query.t_min * direction;
        let bound = self.swept_bound;
        let extent = axis.map(|v| bound.r_max * (1.0 - v * v).max(0.0).sqrt());
        let bottom = axis * bound.z_low;
        let top = axis * bound.z_high;
        let scale = start
            .abs()
            .max(end.abs())
            .max(pose.tip.abs())
            .max_element()
            .max(bound.r_max)
            .max(bound.z_low.abs())
            .max(bound.z_high.abs())
            .max(query.t_max - origin_t)
            .max(origin_t - query.t_min);
        let pad = roundoff(scale);
        let start_box = Aabb3 {
            min: start + bottom.min(top) - extent - pad,
            max: start + bottom.max(top) + extent + pad,
        };
        let sweep = Aabb3 {
            min: start.min(end) + bottom.min(top) - extent - pad,
            max: start.max(end) + bottom.max(top) + extent + pad,
        };
        let invalid = || ContactError::NonFinite {
            what: "Directional locate bounds",
            location: Some(query.guide),
        };
        // On a short transverse cast the two endpoints need nearly the
        // same candidates. Share one ordered list for the start test and
        // the moving query. Keep long packet searches and the original
        // precision checks on poorly scaled inputs.
        let mesh_bounds = self.bvh.mesh().bounds();
        let span = (mesh_bounds.min - pose.tip)
            .abs()
            .max((mesh_bounds.max - pose.tip).abs())
            .max_element();
        let rounded = self.axial_ball.filter(|_| {
            d.z == 0.0
                && query.t_max - query.t_min <= bound.r_max
                && 16.0 * roundoff(span.max(scale)) < self.tolerance
        });
        if let Some((center, radius)) = rounded {
            let nose = center * axis;
            let core = Aabb3 {
                min: start.min(end) + nose.min(top),
                max: start.max(end) + nose.max(top),
            };
            scratch.space = None;
            self.bvh
                .triangles_near_box_in_aabb(
                    &core,
                    radius.max(bound.r_max) + self.tolerance,
                    &sweep.expanded(self.tolerance),
                    &mut scratch.indices,
                )
                .map_err(|_| invalid())?;
        }
        if self
            .bvh
            .any_triangle_in_aabb(&start_box)
            .map_err(|_| invalid())?
        {
            let stationary = self.locate_axial_candidates(
                &LocateQuery::axial(start, query.axis, 0.0, 0.0),
                axial,
                rounded.map(|_| scratch.indices.as_slice()),
                None,
            )?;
            if stationary.touched {
                return Ok(Contact {
                    t: query.t_max,
                    ..stationary
                });
            }
        }
        if !sweep.min.is_finite() || !sweep.max.is_finite() {
            return Err(invalid());
        }
        let transverse = Vec3::new(-d.y, d.x, 0.0).try_normalize().unwrap_or(Vec3::X);
        let other = d.cross(transverse);
        let [dx, dy, dz] = direction.to_array();
        let main = if dx.abs() >= dy.abs().max(dz.abs()) {
            dx
        } else if dy.abs() >= dz.abs() {
            dy
        } else {
            dz
        };
        let reverse = main < 0.0;
        let sign = if reverse { -1.0 } else { 1.0 };
        let half_span = (query.t_max - query.t_min) * 0.5;
        let canonical = sign * direction;
        let to_part = frame.inverse();
        let basis = [sign * transverse, other, sign * d]
            .map(|v| to_part.apply_vec(VecIn::new(v)).into_inner());
        let mesh = self.bvh.mesh();
        if !reuse
            || !scratch.space.is_some_and(|space| {
                space.axis == axis
                    && space.half_span == half_span
                    && (space.direction - canonical).abs().max_element() <= 4.0 * f64::EPSILON
                    && space
                        .basis
                        .iter()
                        .zip(basis)
                        .all(|(&a, b)| (a - b).abs().max_element() <= 8.0 * f64::EPSILON)
                    && (space.anchor - pose.tip).length_squared()
                        <= space.reuse_radius * space.reuse_radius
            })
        {
            let reuse_radius = if reuse && rounded.is_none() {
                bound.r_max * 0.45
            } else {
                0.0
            };
            let diagonal = (start - end).abs();
            let narrow = diagonal.min_element().max(
                (diagonal.element_sum() - diagonal.max_element() - diagonal.min_element()).max(0.0),
            );
            if narrow > bound.r_max * 2.0 {
                let center = bottom.lerp(top, 0.5);
                let half_height = (bound.z_high - bound.z_low) * 0.5;
                let transverse_height = axis.cross(direction).length() * half_height;
                let longitudinal_height = axis.dot(direction).abs() * half_height;
                self.bvh
                    .triangles_near_segment_cylinder_with_simd(
                        end + center - longitudinal_height * direction,
                        start + center + longitudinal_height * direction,
                        bound.r_max + transverse_height + 4.0 * pad + reuse_radius,
                        &mut scratch.indices,
                        scratch.simd,
                    )
                    .map_err(|_| invalid())?;
            } else if rounded.is_none() {
                let margin = reuse_radius + 3.0 * pad;
                self.bvh
                    .triangles_in_aabb_with_simd(
                        &Aabb3 {
                            min: sweep.min - margin,
                            max: sweep.max + margin,
                        },
                        &mut scratch.indices,
                        scratch.simd,
                    )
                    .map_err(|_| invalid())?;
            }
            let cylinder_projection = |n: Vec3| {
                let radial = chipwise_trig::hypot(n.x, n.y) * bound.r_max;
                let a = n.z * bound.z_low;
                let b = n.z * bound.z_high;
                [a.min(b) - radial, a.max(b) + radial]
            };
            let [lo, hi] = cylinder_projection(sign * d);
            scratch.project_candidates(
                mesh,
                ProjectionSpace {
                    anchor: pose.tip,
                    axis,
                    basis,
                    direction: canonical,
                    half_span,
                    reuse_radius,
                    error: 8.0 * pad,
                },
                [
                    [-bound.r_max, bound.r_max],
                    cylinder_projection(other),
                    [lo - half_span, hi + half_span],
                ],
            );
        }
        scratch.order_from(reverse);
        if !scratch.indices.is_empty() && pad * 2.0 > self.tolerance {
            return Err(ContactError::Precision {
                location: query.guide,
            });
        }
        let mut search = Search {
            d,
            low: query.t_min - origin_t,
            high: query.t_max - origin_t,
            eps: pad * 2.0,
            tolerance: self.tolerance,
            unresolved: f64::NEG_INFINITY,
            best: None,
        };
        scratch.spans.clear();
        scratch.spans.extend(
            self.directional_bands
                .iter()
                .copied()
                .filter(|band| {
                    // The interior of the implicit top cap can only exit on
                    // descent with a positive axial component. Its rim belongs
                    // to the adjacent band, and the start was checked above.
                    d.z <= 0.0 || band.index.is_some()
                })
                .map(|band| {
                    let m = band.meridian;
                    BandProjection {
                        band,
                        radius: m.radius_max(),
                        cross: [-m.support(-other), m.support(other)],
                        forward: [-m.support(-d), m.support(d)],
                    }
                }),
        );
        let space = scratch.space.ok_or_else(invalid)?;
        let shift = space.basis.map(|n| (pose.tip - space.anchor).dot(n));
        let pad = pad.max(space.error);
        let bottom_support = scratch
            .spans
            .iter()
            .map(|span| span.forward[0])
            .fold(f64::INFINITY, f64::min);
        for &candidate in &scratch.order[usize::from(reverse)] {
            let projected = &scratch.projections[candidate];
            let [side_min, side_max] = projected.ranges[0].map(|x| x - shift[0]);
            let [cross_min, cross_max] = projected.ranges[1].map(|x| x - shift[1]);
            let mut forward = projected.ranges[2].map(|x| sign * (x - shift[2]));
            if reverse {
                forward.swap(0, 1);
            }
            let [forward_min, forward_max] = forward;
            if forward_max - bottom_support + pad < search.minimum() {
                break;
            }
            if side_min > bound.r_max + pad || side_max < -bound.r_max - pad {
                continue;
            }
            let triangle = projected.index;
            let mut shape = None;
            for &BandProjection {
                band,
                radius,
                cross: [cross_lo, cross_hi],
                forward: [forward_lo, forward_hi],
            } in &scratch.spans
            {
                if side_min > radius + pad
                    || side_max < -radius - pad
                    || cross_min > cross_hi + pad
                    || cross_max < cross_lo - pad
                    || forward_max - forward_lo + pad < search.minimum()
                    || forward_min - forward_hi > search.high + pad
                {
                    continue;
                }
                if shape.is_none() {
                    let ids = mesh.triangles()[triangle as usize];
                    let points = ids.map(|i| mesh.vertices()[i as usize] - pose.tip);
                    let points = if axis == Vec3::Z {
                        points
                    } else {
                        points.map(|p| frame.apply_vec(VecIn::new(p)).into_inner())
                    };
                    if points.iter().any(|p| !p.is_finite()) {
                        return Err(invalid());
                    }
                    if points
                        .iter()
                        .any(|p| roundoff(p.abs().max_element()) * 2.0 > self.tolerance)
                    {
                        return Err(ContactError::Precision {
                            location: query.guide,
                        });
                    }
                    shape = Some(Triangle::new(points, ids, triangle, d));
                }
                let Some(shape) = &shape else {
                    continue;
                };
                let previous = search.unresolved;
                let inner = matches!(band.meridian, Meridian::Circle { outer: false, .. });
                if !inner {
                    shape.test(band, &mut search);
                }
                if inner || (search.unresolved > previous && !search.certified()) {
                    match shape.refine_profile_band(band, &self.offset, &search) {
                        Ok(refined) => {
                            search.unresolved = previous;
                            if let Some(hit) = refined {
                                search.submit(
                                    hit.t,
                                    hit.point,
                                    hit.feature,
                                    hit.triangle,
                                    hit.band,
                                );
                            }
                        }
                        Err(()) => {
                            search.unresolved = search
                                .unresolved
                                .max((forward_max - forward_lo).min(search.high));
                        }
                    }
                }
            }
        }
        if !search.certified() {
            return Err(ContactError::Precision {
                location: query.guide,
            });
        }
        let Some(event) = search.best else {
            return Ok(super::miss(query.t_min, end));
        };
        let cc_point = in_part(frame, event.point, pose.tip);
        let t = (origin_t + event.t).clamp(query.t_min, query.t_max);
        let tip = query.guide + t * direction;
        let q = frame.apply_vec(VecIn::new(cc_point - tip)).into_inner();
        let distance = self
            .offset
            .signed_distance(chipwise_trig::hypot(q.x, q.y), q.z);
        if !distance
            .as_ref()
            .is_ok_and(|sd| sd.abs() <= self.tolerance + search.eps)
        {
            return Err(ContactError::Precision {
                location: query.guide,
            });
        }
        let band = if event.band.index.is_none()
            && (chipwise_trig::hypot(q.x, q.y) - event.band.meridian.radius_max()).abs()
                <= 8.0 * search.eps
        {
            self.directional_bands
                .iter()
                .rev()
                .copied()
                .find(|band| band.index.is_some())
                .unwrap_or(event.band)
        } else {
            event.band
        };
        Ok(Contact {
            t,
            tip,
            touched: true,
            triangle: Some(event.triangle),
            feature: event.feature,
            cc_point,
            cc_normal: super::contact_normal(mesh, event.triangle, event.feature),
            tool_normal: self.tool_normal(band.index, event.point - d * event.t, to_part),
            band_index: band.index,
            role: band.role,
        })
    }
}

fn in_part(frame: Rigid<Part, Tool>, p: Point3, tip: Point3) -> Point3 {
    tip + frame.inverse().apply_vec(VecIn::new(p)).into_inner()
}

struct Triangle {
    p: [Point3; 3],
    ids: [u32; 3],
    index: u32,
    normal: Vec3,
    edges: [Vec3; 3],
    edge_casts: [Option<Edge>; 3],
}

impl Triangle {
    fn new(p: [Point3; 3], ids: [u32; 3], index: u32, d: Vec3) -> Self {
        let edges = [p[1] - p[0], p[2] - p[1], p[0] - p[2]];
        let normal = edges[0]
            .cross(edges[1])
            .try_normalize()
            .unwrap_or(Vec3::ZERO);
        Self {
            p,
            ids,
            index,
            normal,
            edges,
            edge_casts: std::array::from_fn(|i| Edge::new(p[i], edges[i], d)),
        }
    }

    fn test(&self, band: Band, search: &mut Search) {
        let m = band.meridian;
        let d = search.d;
        if self.normal != Vec3::ZERO {
            // Every witness shares the facet plane, even when it lies on
            // an edge or vertex. Project its whole cast range onto the
            // plane normal before evaluating individual features.
            let offset = self.p[0].dot(self.normal);
            let speed = self.normal.dot(d);
            let a = search.minimum() * speed;
            let b = (search.high + search.eps) * speed;
            if offset < a.min(b) - m.support(-self.normal) - search.eps
                || offset > a.max(b) + m.support(self.normal) + search.eps
            {
                return;
            }
        }
        for i in 0..3 {
            let p = self.p[i];
            let feature = ContactFeature::Vertex(self.ids[i]);
            let low = search.minimum();
            let high = search.high + search.eps;
            let eps = search.eps;
            vertex(p, d, m, [low, high], eps, |t, error| {
                if let Some(t) = search.resolve(t, error) {
                    search.submit(t, p, feature, self.index, band);
                }
            });
        }
        self.facet(band, search);
        for (i, edge) in self.edge_casts.iter().enumerate() {
            if let Some(edge) = edge {
                let mut ids = [self.ids[i], self.ids[(i + 1) % 3]];
                ids.sort_unstable();
                let eps = search.eps;
                edge.test(m, d, eps, |t, s, error| {
                    let feature = if s <= 0.0 {
                        ContactFeature::Vertex(self.ids[i])
                    } else if s >= 1.0 {
                        ContactFeature::Vertex(self.ids[(i + 1) % 3])
                    } else {
                        ContactFeature::Edge(ids)
                    };
                    if let Some(t) = search.resolve(t, error) {
                        search.submit(t, self.p[i] + s * self.edges[i], feature, self.index, band);
                    }
                });
            }
        }
    }

    // Enclose each curved slice by concentric frusta. For a concave
    // radius the chord is inside and a tangent is outside. A convex
    // radius reverses those roles. The frustum casts bound the same
    // travel parameter, so nearly tangential contact needs no conversion
    // from a radial error into a travel error.
    fn refine_profile_band(
        &self,
        band: Band,
        profile: &Profile,
        search: &Search,
    ) -> Result<Option<Event>, ()> {
        let meridian = band.meridian;
        let [first, last] = meridian.rims();
        if first.z == last.z {
            return Err(());
        }
        let d = search.d;
        let radius = meridian.radius_max();
        let extent = chipwise_trig::hypot(radius, first.z.abs().max(last.z.abs()));
        let limit =
            self.p.iter().map(|p| p.dot(d).abs()).fold(0.0, f64::max) + 2.0 * extent + search.eps;
        // Frustum radii are computed in the local frame. Their rounding
        // error depends on the local chart, independently of the
        // part-frame padding used to gather mesh candidates.
        let radial_scale = match meridian {
            Meridian::Circle { cr, cz, r, .. } => cr.abs().max(cz.abs()).max(r),
            _ => extent,
        };
        let local = self
            .p
            .iter()
            .map(|p| p.abs().max_element())
            .fold(radial_scale.max(extent), f64::max);
        let radial_eps = 4.0 * roundoff(local);
        let reverse = Triangle::new(self.p, self.ids, self.index, -d);
        let mut stack = vec![(first, last)];
        let mut best: Option<Event> = None;
        let mut upper = f64::NEG_INFINITY;
        let requested = search.tolerance * 0.125;
        let preferred = requested.min(1e-9);
        for _ in 0..4096 {
            let Some((a, b)) = stack.pop() else {
                if search.best.is_some_and(|known| {
                    upper <= known.t + search.eps
                        && best.is_none_or(|hit| hit.t <= known.t + search.eps)
                }) {
                    return Ok(None);
                }
                let lower = match (best, search.best) {
                    (Some(a), Some(b)) => Some(if a.t >= b.t { a } else { b }),
                    (a, b) => a.or(b),
                };
                let Some(hit) = lower else {
                    return Ok(None);
                };
                if upper > hit.t + requested {
                    return Err(());
                }
                return Ok(Some(Event {
                    t: hit.t.max(upper),
                    ..hit
                }));
            };
            let mid = a.z.midpoint(b.z);
            let radial = profile.radius_at(mid).ok_or(())?;
            let mut tangent = [a, b];
            let mut outer_curve = false;
            if let Meridian::Circle { cz, r, outer, .. } = meridian {
                let radial_leg = circle_half_chord(r, (mid - cz).abs());
                let slope = (cz - mid) / radial_leg * if outer { 1.0 } else { -1.0 };
                if !slope.is_finite() {
                    return Err(());
                }
                tangent = tangent.map(|p| ProfilePoint::new(slope.mul_add(p.z - mid, radial), p.z));
                outer_curve = outer;
            }
            let (outside, inside) = if outer_curve {
                (tangent, [a, b])
            } else {
                ([a, b], tangent)
            };
            let outside = outside.map(|p| ProfilePoint::new(p.r.max(0.0) + radial_eps, p.z));
            let config = Search {
                d,
                low: search.minimum(),
                high: limit,
                eps: search.eps,
                tolerance: requested,
                unresolved: f64::NEG_INFINITY,
                best: None,
            };
            let Some(top) = self.frustum(band, outside, &config)? else {
                continue;
            };
            if top.t > search.high {
                let backwards = Search {
                    d: -d,
                    low: -search.high,
                    high: limit,
                    ..config
                };
                if reverse.frustum(band, outside, &backwards)?.is_none() {
                    continue;
                }
            }
            let ceiling = top.t.min(search.high) + search.eps;
            let samples = Search {
                high: search.high,
                ..config
            };
            if inside.iter().all(|p| p.r >= radial_eps) {
                let inside = inside.map(|p| ProfilePoint::new(p.r - radial_eps, p.z));
                if let Some(hit) = self.frustum(band, inside, &samples)?
                    && best.is_none_or(|previous| hit.t > previous.t)
                {
                    best = Some(hit);
                }
            }
            // A sampled disc also supplies a feasible hit if an inner
            // tangent extrapolates to negative radius near a thin tip.
            let mut slice = Search { best, ..samples };
            self.test(
                Band {
                    meridian: Meridian::Disc {
                        z: mid,
                        inner: 0.0,
                        outer: radial,
                    },
                    ..band
                },
                &mut slice,
            );
            best = slice.best;
            let known = search.best.map_or(f64::NEG_INFINITY, |h| h.t);
            let lower = best.map_or(f64::NEG_INFINITY, |h| h.t);
            if ceiling <= lower.max(known) + preferred.max(4.0 * search.eps) {
                upper = upper.max(ceiling);
            } else {
                if (b.z - a.z) <= 32.0 * radial_eps || mid == a.z || mid == b.z {
                    if ceiling <= lower.max(known) + requested {
                        upper = upper.max(ceiling);
                        continue;
                    }
                    return Err(());
                }
                let m = ProfilePoint::new(radial, mid);
                stack.push((a, m));
                stack.push((m, b));
            }
        }
        Err(())
    }

    fn frustum(
        &self,
        band: Band,
        [a, b]: [ProfilePoint; 2],
        config: &Search,
    ) -> Result<Option<Event>, ()> {
        let mut cast = Search { ..*config };
        for meridian in [
            Meridian::Line { a, b },
            Meridian::Disc {
                z: a.z,
                inner: 0.0,
                outer: a.r,
            },
            Meridian::Disc {
                z: b.z,
                inner: 0.0,
                outer: b.r,
            },
        ] {
            self.test(Band { meridian, ..band }, &mut cast);
        }
        if cast.certified() {
            Ok(cast.best)
        } else {
            Err(())
        }
    }

    fn facet(&self, band: Band, search: &mut Search) {
        let n = self.normal;
        let component = n.dot(search.d);
        if component == 0.0 {
            return;
        }
        let m = band.meridian;
        let [a, b] = m.rims();
        let rho = chipwise_trig::hypot(n.x, n.y);
        let side = if rho > 0.0 {
            radial(n) / rho
        } else {
            self.edges
                .iter()
                .find_map(|v| radial(*v).try_normalize())
                .unwrap_or(Vec2::X)
        };
        let mut submit = |r: f64, z: f64, sign: f64| {
            let q = (sign * r * side).extend(z);
            let t = (self.p[0] - q).dot(n) / component;
            if t < search.minimum() || t > search.high + search.eps {
                return;
            }
            let p = q + t * search.d;
            let mut feature = ContactFeature::Facet;
            for i in 0..3 {
                let offset = p - self.p[i];
                let edge = self.edges[i];
                let eps = edge.length() * search.eps;
                let signed = edge.cross(offset).dot(n);
                if signed < -eps {
                    return;
                }
                if offset.abs().max_element() <= search.eps {
                    feature = feature.min(ContactFeature::Vertex(self.ids[i]));
                } else if signed <= eps {
                    let mut ids = [self.ids[i], self.ids[(i + 1) % 3]];
                    ids.sort_unstable();
                    feature = feature.min(ContactFeature::Edge(ids));
                }
            }
            search.submit(t, p, feature, self.index, band);
        };
        for sign in [-1.0, 1.0] {
            submit(a.r, a.z, sign);
            submit(b.r, b.z, sign);
            if let Meridian::Circle {
                cr, cz, r, outer, ..
            } = m
            {
                let axial_sign = sign * if outer { 1.0 } else { -1.0 };
                let z = cz + axial_sign * r * n.z / chipwise_trig::hypot(rho, n.z);
                if z > a.z && z < b.z {
                    let radial = cr
                        + (if outer { 1.0 } else { -1.0 }) * r * rho
                            / chipwise_trig::hypot(rho, n.z);
                    submit(radial, z, sign);
                }
            }
        }
    }
}

// Roots where a moving point crosses a circular cylinder or sphere.
// Use the perpendicular distance instead of a discriminant at near tangency.
fn ball_roots(p: Vec3, d: Vec3, r: f64) -> [Option<f64>; 2] {
    let speed = d.length();
    if speed == 0.0 {
        return [None, None];
    }
    let unit = d / speed;
    let along = p.dot(unit);
    let distance = (p - along * unit).length();
    if distance > r + roundoff(p.abs().max_element().max(r)) {
        return [None, None];
    }
    let gap = circle_half_chord(r, distance);
    [Some((along - gap) / speed), Some((along + gap) / speed)]
}

fn vertex(
    p: Point3,
    d: Vec3,
    m: Meridian,
    mut range: [f64; 2],
    eps: f64,
    mut submit: impl FnMut(f64, f64),
) {
    let [a, b] = m.rims();
    let height = |t: f64| (-d.z).mul_add(t, p.z);
    let z0 = height(range[0]);
    let z1 = height(range[1]);
    if z0.min(z1) > b.z + eps || z0.max(z1) < a.z - eps {
        return;
    }
    if d.z != 0.0 {
        // Only divide when the line actually crosses an end plane in
        // this finite bracket. An inverse axial tolerance is unbounded
        // as the approach becomes transverse.
        let first = if d.z > 0.0 { b.z } else { a.z };
        let last = if d.z > 0.0 { a.z } else { b.z };
        if (z0 - first) * d.z.signum() > eps {
            range[0] = (p.z - first) / d.z;
        }
        if (last - z1) * d.z.signum() > eps {
            range[1] = (p.z - last) / d.z;
        }
    }
    if range[0] > range[1] {
        return;
    }
    let mut visit = |t: f64, width: f64, verified_bracket: bool| {
        if t < range[0] || t > range[1] || !t.is_finite() {
            return;
        }
        let q = (-d).mul_add(Vec3::splat(t), p);
        if m.check(q, 4.0 * eps) {
            submit(t, width);
        } else if verified_bracket {
            // An exact geometric bracket has a candidate in this band.
            // A failed reconstruction leaves its travel bound unresolved.
            submit(t, f64::INFINITY);
        }
    };
    if d.z == 0.0 {
        let r = m.radius(p.z.clamp(a.z, b.z));
        for t in ball_roots(p.with_z(0.0), d, r).into_iter().flatten() {
            visit(t, 0.0, false);
        }
        if matches!(m, Meridian::Disc { .. }) {
            for t in ball_roots(p.with_z(0.0), d, a.r).into_iter().flatten() {
                visit(t, 0.0, false);
            }
        }
        return;
    }
    match m {
        Meridian::Disc { z, .. } => visit((p.z - z) / d.z, 0.0, false),
        Meridian::Circle { cr: 0.0, cz, r, .. } => {
            for t in ball_roots(p - cz * Vec3::Z, d, r).into_iter().flatten() {
                // Check axial clipping directly. Computing the radius again
                // from z at a pole amplifies errors in the contact parameter.
                let z = p.z - t * d.z;
                if z >= a.z - eps && z <= b.z + eps && t >= range[0] && t <= range[1] {
                    submit(t, 0.0);
                }
            }
        }
        Meridian::Line { .. } if a.r == b.r => {
            for t in ball_roots(p.with_z(0.0), d.with_z(0.0), a.r)
                .into_iter()
                .flatten()
            {
                visit(t, 0.0, false);
            }
        }
        Meridian::Line { .. } => {
            let slope = (b.r - a.r) / (b.z - a.z);
            let xy = radial(p);
            let xy_direction = radial(d);
            let speed = xy_direction.length();
            let gap = |t: f64| {
                let x = (-d.x).mul_add(t, p.x);
                let y = (-d.y).mul_add(t, p.y);
                chipwise_trig::hypot(x, y) - slope.mul_add(height(t) - a.z, a.r)
            };
            let [lo, hi] = range;
            let minimum = if speed > 0.0 {
                let unit = xy_direction / speed;
                let center = xy.dot(unit);
                let distance = xy.perp_dot(unit).abs();
                let derivative = slope * d.z / speed;
                if derivative >= 1.0 {
                    lo
                } else if derivative <= -1.0 {
                    hi
                } else {
                    let x = distance * derivative
                        / ((1.0 - derivative.abs()) * (1.0 + derivative.abs())).sqrt();
                    ((center - x) / speed).clamp(lo, hi)
                }
            } else if gap(lo) < gap(hi) {
                lo
            } else {
                hi
            };
            convex_crossings(gap, range, minimum, eps, |t, width| visit(t, width, true));
        }
        Meridian::Circle {
            cr,
            cz,
            r,
            outer: true,
            fast_segment,
            ..
        } => {
            let arc = Arc {
                center_r: cr,
                center_z: cz,
                radius: r,
                z: [a.z, b.z],
                fast_segment,
            };
            for root in arc.vertex(p, d, range, eps).into_iter().flatten() {
                visit(root.value, root.width, true);
            }
        }
        Meridian::Circle { outer: false, .. } => {}
    }
}

// A convex signed radial gap defines one occupied interval. The point of
// minimum gap separates its two monotone branches.
fn convex_crossings(
    gap: impl Fn(f64) -> f64,
    [lo, hi]: [f64; 2],
    minimum: f64,
    eps: f64,
    mut visit: impl FnMut(f64, f64),
) {
    let depth = gap(minimum);
    if depth > eps {
        return;
    }
    if depth >= 0.0 {
        visit(minimum, 0.0);
        return;
    }
    for endpoint in [lo, hi] {
        let value = gap(endpoint);
        if value.abs() <= eps {
            visit(endpoint, 0.0);
        }
        if value <= 0.0 {
            continue;
        }
        let (mut outside, mut inside) = (endpoint, minimum);
        for _ in 0..64 {
            let mid = outside.midpoint(inside);
            if mid == outside || mid == inside {
                break;
            }
            if gap(mid) > 0.0 {
                outside = mid;
            } else {
                inside = mid;
            }
        }
        visit(outside.midpoint(inside), (outside - inside).abs());
    }
}

struct Edge {
    p: Point3,
    delta: Vec3,
    // d and delta span the edge's sweep plane, whose normal is n.
    n: Vec3,
    // Dot products with q-p give the edge fraction and the negative cast t.
    fraction: Vec3,
    parameter: Vec3,
}

impl Edge {
    fn new(p: Point3, delta: Vec3, d: Vec3) -> Option<Self> {
        let cross = d.cross(delta);
        let length = cross.length();
        if length == 0.0 {
            // The sweep is a line. Either extreme is attained by a vertex.
            return None;
        }
        let n = cross / length;
        let fraction = n.cross(d) / length;
        let parameter = delta.cross(n) / length;
        Some(Self {
            p,
            delta,
            n,
            fraction,
            parameter,
        })
    }

    fn test(&self, m: Meridian, d: Vec3, eps: f64, mut submit: impl FnMut(f64, f64, f64)) {
        let [a, b] = m.rims();
        let h = self.n.dot(self.p);
        let rho = chipwise_trig::hypot(self.n.x, self.n.y);
        let mut visit = |q: Point3, width: f64| {
            let displacement = q - self.p;
            let s = self.fraction.dot(displacement);
            // Accept only an edge witness. Reconstruct its parameter after
            // clipping roundoff at a vertex and verify against the meridian.
            let span = self.delta.length();
            if s < -eps / span || s > 1.0 + eps / span {
                return;
            }
            let s = s.clamp(0.0, 1.0);
            let p = self.p + s * self.delta;
            let t = (p - q).dot(d);
            let residual = ((-d).mul_add(Vec3::splat(t), p) - q).abs().max_element();
            if residual <= 4.0 * eps {
                submit(t, s, width);
            } else {
                submit(t, s, f64::INFINITY);
            }
        };
        if rho == 0.0 {
            // The sweep plane is horizontal. Extremize a linear functional
            // on its ring. If the edge clips the ring, a vertex takes over.
            let z = h / self.n.z;
            if z >= a.z - eps && z <= b.z + eps {
                let r = m.radius(z.clamp(a.z, b.z));
                if let Some(outward) = radial(self.parameter).try_normalize() {
                    visit((r * outward).extend(z), 0.0);
                    visit((-r * outward).extend(z), 0.0);
                    if matches!(m, Meridian::Disc { .. }) {
                        visit((a.r * outward).extend(z), 0.0);
                        visit((-a.r * outward).extend(z), 0.0);
                    }
                }
            }
            return;
        }
        let across = radial(self.n) / rho;
        let along = Vec2::new(-across.y, across.x);
        let offset_at = |z: f64| (-self.n.z).mul_add(z, h) / rho;
        let side = radial(self.parameter).dot(along);
        let mut ring = |r: f64, z: f64, w: f64, width: f64, rim_tangent: bool| {
            if w.abs() <= r + eps {
                let q = w * across;
                let half_chord = if rim_tangent {
                    0.0
                } else {
                    circle_half_chord(r, w.abs())
                };
                let z = if self.n.z.abs() > rho {
                    (-rho).mul_add(w, h) / self.n.z
                } else {
                    z
                };
                let chord = half_chord * along;
                visit((q + chord).extend(z), width);
                visit((q - chord).extend(z), width);
            }
        };
        ring(a.r, a.z, offset_at(a.z), 0.0, false);
        ring(b.r, b.z, offset_at(b.z), 0.0, false);
        match m {
            Meridian::Disc { .. } => {}
            Meridian::Line { .. } => {
                // Solve in the better-conditioned sweep-plane coordinate.
                // When the plane is nearly horizontal, use w directly and
                // compute z = (h - rho*w)/n.z instead of inverting that map.
                let horizontal = self.n.z.abs() > rho;
                let radius = a.r.max(b.r);
                let [w, dw, z, dz, r, dr] = if horizontal {
                    let z = (-rho).mul_add(-radius, h) / self.n.z;
                    let dz = -2.0 * rho * radius / self.n.z;
                    let slope = (b.r - a.r) / (b.z - a.z);
                    [
                        -radius,
                        2.0 * radius,
                        z,
                        dz,
                        slope.mul_add(z - a.z, a.r),
                        slope * dz,
                    ]
                } else {
                    let dz = b.z - a.z;
                    [
                        offset_at(a.z),
                        -self.n.z * dz / rho,
                        a.z,
                        dz,
                        a.r,
                        b.r - a.r,
                    ]
                };
                let c = (r - w) * (r + w);
                let bb = 2.0 * (r * dr - w * dw);
                let aa = (dr - dw) * (dr + dw);
                let slope = self.parameter.z * dz + radial(self.parameter).dot(across) * dw;
                let stationarity = 4.0 * slope * slope;
                let side = side * side;
                let aa2 = (stationarity - 4.0 * side * aa) * aa;
                let bb2 = (stationarity - 4.0 * side * aa) * bb;
                let cc2 = stationarity * c - side * bb * bb;
                for (roots, tangent) in [
                    (quadratic(aa, bb, c), true),
                    (quadratic(aa2, bb2, cc2), false),
                ] {
                    for x in roots.into_iter().flatten() {
                        let z = dz.mul_add(x, z);
                        if (0.0..=1.0).contains(&x) && z >= a.z - eps && z <= b.z + eps {
                            ring(dr.mul_add(x, r), z, dw.mul_add(x, w), 0.0, tangent);
                        }
                    }
                }
            }
            Meridian::Circle { cr: 0.0, cz, r, .. } => {
                // Project the sphere center and its translation onto the
                // plane perpendicular to the edge. Intersect that cylinder.
                let e = self.delta.normalize();
                let relative = self.p - cz * Vec3::Z;
                let p = relative - e * relative.dot(e);
                let ray = d - e * d.dot(e);
                for t in ball_roots(p, ray, r).into_iter().flatten() {
                    let s = (t * d - relative).dot(e) / self.delta.length();
                    let q = self.p + s * self.delta - t * d;
                    if s > 0.0
                        && s < 1.0
                        && q.z >= a.z - eps
                        && q.z <= b.z + eps
                        && ((q - cz * Vec3::Z).length() - r).abs() <= eps
                    {
                        submit(t, s, 0.0);
                    }
                }
            }
            Meridian::Circle {
                cr,
                cz,
                r,
                outer: true,
                fast_segment,
                ..
            } => {
                let arc = Arc {
                    center_r: cr,
                    center_z: cz,
                    radius: r,
                    z: [a.z, b.z],
                    fast_segment,
                };
                arc.edge(self.n, h, self.parameter, eps, &mut visit);
            }
            Meridian::Circle { outer: false, .. } => {}
        }
    }
}

// Largest parameter for which a triangle can touch a selected profile
// boundary. The caller supplies an unrestricted high bound for the prism.
pub(super) fn prism_front(
    p: [Point3; 3],
    d: Vec3,
    bands: &[Band],
    other_than: Option<SegmentRole>,
    low: f64,
    high: f64,
    eps: f64,
) -> Option<f64> {
    let triangle = Triangle::new(p, [0, 1, 2], 0, d);
    let mut search = Search {
        d,
        low,
        high,
        eps,
        tolerance: 1e-8,
        unresolved: f64::NEG_INFINITY,
        best: None,
    };
    for &band in bands {
        if other_than != Some(band.role) {
            triangle.test(band, &mut search);
        }
    }
    if search.certified() {
        search.best.map(|hit| hit.t)
    } else {
        Some(f64::INFINITY)
    }
}

/// The part of a profile's bands at or below a height, as a solid inside the
/// cutter. A line band crossing the height is cut there; a circle band
/// crossing it is left out, which only makes the solid smaller.
pub(super) fn bands_below(bands: &[Band], height: f64) -> Vec<Band> {
    bands
        .iter()
        .filter_map(|&band| {
            let [a, b] = band.meridian.rims();
            if a.z.max(b.z) <= height {
                return Some(band);
            }
            match band.meridian {
                Meridian::Line { a, b } if a.z < height && b.z > a.z => {
                    let t = (height - a.z) / (b.z - a.z);
                    let end = ProfilePoint::new(a.r + (b.r - a.r) * t, height);
                    Some(Band {
                        meridian: Meridian::Line { a, b: end },
                        ..band
                    })
                }
                _ => None,
            }
        })
        .collect()
}

pub(super) fn enclosed_ball(bands: &[Band]) -> Option<(f64, f64)> {
    // A flat bottom of width w holds a ball of radius w resting on the tip
    // while the sides stay at least w from the axis up to the ball's top.
    // A corner arc on the outer side of its centre stays outside its
    // centre's radius.
    let flat = match bands.first().map(|band| band.meridian) {
        Some(Meridian::Disc {
            z: 0.0,
            inner: 0.0,
            outer,
        }) if outer > 0.0 => Some(outer),
        Some(Meridian::Line { a, b }) if a.z == 0.0 && b.z == 0.0 && a.r == 0.0 && b.r > 0.0 => {
            Some(b.r)
        }
        _ => None,
    };
    if let Some(width) = flat {
        let mut top = 0.0_f64;
        let mut holds = true;
        for band in &bands[1..] {
            if top >= 2.0 * width {
                break;
            }
            let [a, b] = band.meridian.rims();
            holds &= match band.meridian {
                Meridian::Line { .. } => a.r.min(b.r) >= width,
                Meridian::Circle { cr, .. } => cr >= width && a.r >= cr && b.r >= cr,
                Meridian::Disc { inner, .. } => inner >= width,
            };
            top = top.max(a.z).max(b.z);
        }
        if holds && top >= 2.0 * width {
            return Some((width, width));
        }
    }
    for (i, &band) in bands.iter().enumerate() {
        if let Meridian::Circle {
            a,
            b,
            cr: 0.0,
            cz,
            r,
            ..
        } = band.meridian
            && a.z == cz - r
            && b.z == cz
            && bands.get(i + 1).is_some_and(|next| {
                matches!(next.meridian, Meridian::Line { a, b }
                    if a.z == cz && b.z >= cz + r && a.r >= r && b.r >= r)
            })
        {
            return Some((cz, r));
        }
    }
    None
}

// Contact interval of a full sphere with a triangle, parameterized by its
// center moving along d. This is a convex configuration obstacle.
pub(super) fn ball_interval(p: [Point3; 3], d: Vec3, r: f64) -> Option<[f64; 2]> {
    let mut range = [f64::INFINITY, f64::NEG_INFINITY];
    let mut record = |t: f64| {
        range[0] = range[0].min(t);
        range[1] = range[1].max(t);
    };
    let edges = [p[1] - p[0], p[2] - p[1], p[0] - p[2]];
    for (a, edge) in p.into_iter().zip(edges) {
        for t in ball_roots(a, d, r).into_iter().flatten() {
            record(t);
        }
        let length = edge.length();
        if length == 0.0 {
            continue;
        }
        let e = edge / length;
        let v = d - e * d.dot(e);
        let a_perp = a - e * a.dot(e);
        for t in ball_roots(a_perp, v, r).into_iter().flatten() {
            let along = (t * d - a).dot(e);
            if along >= 0.0 && along <= length {
                record(t);
            }
        }
    }
    if let Some(n) = edges[0].cross(edges[1]).try_normalize() {
        let nd = n.dot(d);
        if nd != 0.0 {
            for sign in [-1.0, 1.0] {
                let t = (p[0].dot(n) - sign * r) / nd;
                let q = t * d + sign * r * n;
                if (0..3).all(|i| edges[i].cross(q - p[i]).dot(n) >= 0.0) {
                    record(t);
                }
            }
        }
    }
    (range[0] <= range[1]).then_some(range)
}

// Convex slabs give collision intervals under translation. A concave
// annular recess is covered by inscribed tangent frusta. Their union is
// an inner bound even where an individual artificial cap is too short.
pub(super) fn solid_intervals(
    points: [Point3; 3],
    direction: Vec3,
    bands: &[Band],
    margin: f64,
    mut visit: impl FnMut([f64; 2]),
) {
    for &band in bands {
        let [a, b] = band.meridian.rims();
        if a.z == b.z {
            continue;
        }
        let mut cast = |meridian| {
            if let Some(range) =
                eroded_interval(points, direction, Band { meridian, ..band }, margin)
            {
                visit(range);
            }
        };
        if let Meridian::Circle {
            cr,
            cz,
            r,
            outer: false,
            ..
        } = band.meridian
        {
            let span = b.z - a.z;
            for fraction in [0.001, 0.1, 0.25, 0.5, 0.75, 0.9, 0.999] {
                let z = a.z + fraction * span;
                let offset = z - cz;
                let half_chord = circle_half_chord(r, offset.abs());
                if half_chord <= 0.0 {
                    continue;
                }
                let radius = cr - half_chord;
                let slope = offset / half_chord;
                let zero = z - radius / slope;
                let low = if slope > 0.0 { a.z.max(zero) } else { a.z };
                let high = if slope < 0.0 { b.z.min(zero) } else { b.z };
                if low < high {
                    let at = |z_t: f64| {
                        let radius = (radius + slope * (z_t - z)).max(0.0);
                        ProfilePoint::new(radius, z_t)
                    };
                    cast(Meridian::Line {
                        a: at(low),
                        b: at(high),
                    });
                }
            }
        } else {
            cast(band.meridian);
        }
    }
}

fn eroded_interval(
    points: [Point3; 3],
    direction: Vec3,
    band: Band,
    margin: f64,
) -> Option<[f64; 2]> {
    let meridian = band.meridian;
    let [a, b] = meridian.rims();
    let h = (b.z - a.z) * 0.25;
    let mid = a.z.midpoint(b.z);
    let inradius = h
        .min(meridian.radius(mid - h))
        .min(meridian.radius(mid + h));
    if inradius <= margin {
        return None;
    }
    let scale = 1.0 - margin / inradius;
    let center = mid * Vec3::Z;
    let points = points.map(|p| center + (p - center) / scale);
    let eps = roundoff(
        points
            .iter()
            .map(|p| p.abs().max_element())
            .fold(b.r.max(b.z.abs()), f64::max),
    ) * 4.0;
    let extent = chipwise_trig::hypot(meridian.radius_max(), a.z.abs().max(b.z.abs()));
    let bound = points
        .iter()
        .map(|p| p.dot(direction).abs())
        .fold(0.0, f64::max)
        + extent
        + eps;
    let cap = |p: ProfilePoint| Band {
        meridian: Meridian::Disc {
            z: p.z,
            inner: 0.0,
            outer: p.r,
        },
        ..band
    };
    let candidates = [band, cap(a), cap(b)];
    let hi = prism_front(points, direction, &candidates, None, -bound, bound, eps)?;
    let negative_lo = prism_front(points, -direction, &candidates, None, -bound, bound, eps)?;
    // Shrink by the worst admitted cast bracket, plus roundoff.
    let inset = 1e-8 * scale + eps;
    (hi.is_finite() && negative_lo.is_finite())
        .then_some([-negative_lo * scale + inset, hi * scale - inset])
}

#[cfg(test)]
mod tests {
    use chipwise_cutter::{Cutter, CutterShape};

    use super::*;

    #[test]
    fn short_ball_casts_match_cylinder_search_at_the_nose_and_flank() {
        use chipwise_geom::{
            Bvh, FaceId, FaceInfo, SurfaceHint, TriMesh, Unit3, tolerance::ToleranceBudget,
        };
        let tool = Cutter::new(CutterShape::Ball { diameter: 2.0 }, 6.0).unwrap();
        let budget = ToleranceBudget::finishing();
        for axis in [Unit3::Z, Unit3::new(Vec3::new(0.0, 3.0, 4.0)).unwrap()] {
            let point = |x: f64, y: f64, z: f64| {
                Vec3::new(127.0, -26.0, 9.0)
                    + x * Vec3::X
                    + y * axis.get().cross(Vec3::X)
                    + z * axis.get()
            };
            // A horizontal edge ends at the equator of the rounded tip.
            // The second face can only be hit by the cylindrical shank.
            let mesh = TriMesh::new(
                vec![
                    point(0., -1., 0.),
                    point(0., 1., 0.),
                    point(1., 0., 0.),
                    point(-2.5, -1., 3.),
                    point(-2.5, 1., 3.),
                    point(-2.5, 0., 4.),
                ],
                vec![[0, 1, 2], [3, 4, 5]],
                vec![FaceId(1); 2],
                vec![FaceInfo {
                    id: FaceId(1),
                    hint: SurfaceHint::Freeform,
                }],
                Default::default(),
            )
            .unwrap();
            let bvh = Bvh::new(&mesh);
            for leave in [0.0, 0.05] {
                let locator = Locator::new(&bvh, &tool, leave, &budget).unwrap();
                assert!(locator.axial_ball.is_some());
                let mut reference = Locator::new(&bvh, &tool, leave, &budget).unwrap();
                reference.axial_ball = None;
                let mut queries = Vec::new();
                for x in [-1.5, -1.2, -1.0, -0.8, -0.5] {
                    for z in [-1.0, -0.4, -1e-7, 0.0, 1e-7] {
                        for along in [Unit3::X, Unit3::new(-Vec3::X).unwrap()] {
                            queries.push(LocateQuery {
                                guide: point(x, 0., z),
                                axis,
                                direction: along,
                                t_min: -0.2,
                                t_max: 0.2,
                            });
                        }
                    }
                }
                let expected = reference.locate_batch(&queries);
                assert!(
                    expected
                        .iter()
                        .any(|r| matches!(r, Err(ContactError::StartInCollision { .. })))
                );
                assert!(
                    expected
                        .iter()
                        .any(|r| r.as_ref().is_ok_and(|hit| hit.touched))
                );
                assert!(
                    expected
                        .iter()
                        .any(|r| r.as_ref().is_ok_and(|hit| !hit.touched))
                );
                assert_eq!(locator.locate_batch(&queries), expected);
            }
        }
    }

    #[test]
    fn inner_arc_lower_certificate_uses_the_interior_radial_minimum() {
        let end_radius = 3.0 - 3.0_f64.sqrt();
        let band = Band {
            meridian: Meridian::Circle {
                a: ProfilePoint::new(end_radius, 1.0),
                b: ProfilePoint::new(end_radius, 3.0),
                cz: 2.0,
                cr: 3.0,
                r: 2.0,
                outer: false,
                fast_segment: false,
            },
            index: Some(0),
            role: SegmentRole::Cutting,
        };
        let p = Vec3::new(0.0, 1.2, 2.0);
        let mut hit = None;
        solid_intervals([p; 3], Vec3::X, &[band], 0.0, |range| hit = Some(range));
        assert!(hit.is_none());
    }

    #[test]
    fn profile_slice_refinement_bounds_a_curved_edge_hit() {
        let cutter = Cutter::new(
            CutterShape::Bull {
                diameter: 6.0,
                corner_radius: 1.0,
            },
            8.0,
        )
        .unwrap();
        let band = bands(cutter.profile())
            .into_iter()
            .find(|band| matches!(band.meridian, Meridian::Circle { .. }))
            .unwrap();
        let d = Vec3::new(0.25, -0.4, 1.0).normalize();
        let points = [
            Vec3::new(-4.0, 2.2, 1.0),
            Vec3::new(3.0, 2.2, 2.0),
            Vec3::new(-3.0, 8.0, -6.0),
        ];
        let triangle = Triangle::new(points, [0, 1, 2], 0, d);
        let mut search = Search {
            d,
            low: -10.0,
            high: 10.0,
            eps: 1e-12,
            tolerance: 1e-6,
            unresolved: f64::NEG_INFINITY,
            best: None,
        };
        let refined = triangle
            .refine_profile_band(band, cutter.profile(), &search)
            .unwrap()
            .unwrap();
        triangle.test(band, &mut search);
        let direct = search.best.unwrap();
        assert!((refined.t - direct.t).abs() <= search.tolerance);
        let witness = refined.point - refined.t * d;
        let distance = cutter
            .profile()
            .signed_distance(chipwise_trig::hypot(witness.x, witness.y), witness.z)
            .unwrap();
        assert!(distance.abs() <= search.tolerance);
    }
}

#[path = "../level/push_narrow.rs"]
mod push_narrow;
pub(crate) use push_narrow::PushNarrow;
