//! Leading-surface contact, with signed angular intervals by axial band.
use crate::{
    AnalyticStock, Pose, Profile, Result, StockBlank, StockError, StockModel,
    analytic::linear_angles, commit::Motion, positive, views::profile_key,
};
use chipwise_cutter::{BandSurface, SegmentRole};
use chipwise_dexel::stock::planning::PlanningStock;
use chipwise_geom::{Point3, Unit3, Vec3, glam::DQuat};
use rayon::prelude::*;
use serde::Serialize;
use std::{
    f64::consts::{PI, TAU},
    sync::Arc,
};

mod adaptive;
mod probes;
mod refinement;
mod replay;
pub use replay::{ReplayBandSample, ReplayEngagement, ReplayEngagementSample};
mod summary;
use probes::Probes;
pub use summary::{EngagementSeries, EngagementSummary, EngagementSummarySample};
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct EngagementDensity {
    pub angular_samples: usize,
    pub axial_step_mm: f64,
    /// Also subdivide lowered cutting moves by this maximum travel, including axis swing.
    pub path_step_mm: Option<f64>,
}

impl Default for EngagementDensity {
    fn default() -> Self {
        Self {
            angular_samples: 36,
            axial_step_mm: 0.5,
            path_step_mm: None,
        }
    }
}

impl EngagementDensity {
    pub(crate) fn adaptive_step(self, step_mm: f64) -> Result<Option<f64>> {
        positive(
            step_mm,
            "Adaptive engagement step must be positive and finite",
        )?;
        if self.path_step_mm == Some(step_mm) {
            return Ok(None);
        }
        if !self.path_step_mm.is_some_and(|base| step_mm < base) {
            return Err(StockError::InvalidInput(
                "Adaptive step requires an equal or larger base path step",
            ));
        }
        Ok(Some(step_mm))
    }

    pub(crate) fn validate(self) -> Result<()> {
        if !(8..=16_384).contains(&self.angular_samples) {
            return Err(StockError::InvalidInput(
                "Engagement requires 8 to 16384 angular samples",
            ));
        }
        positive(
            self.axial_step_mm,
            "Engagement axial step must be positive and finite",
        )?;
        if let Some(step) = self.path_step_mm {
            positive(step, "Engagement path step must be positive and finite")?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub enum EngagementHeading {
    /// Angle zero is the lateral projection of the tip velocity.
    Lateral { forward: Unit3, axial_fraction: f64 },
    /// Parallel to the tool axis. Angle zero is an arbitrary reference.
    Axial {
        toward_spindle: bool,
        reference: Unit3,
    },
    /// A swing with no lateral tip heading. Angle zero is toward the axis velocity.
    Swing { reference: Unit3 },
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct AngleInterval {
    pub start_rad: f64,
    pub end_rad: f64,
}

/// Whether sampled contact has material support at the stock resolution.
/// A resolved ring still estimates the contact between sector centres.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum BandResolution {
    Resolved,
    Unresolved,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EngagementBand {
    /// Extent represented by this ring. For a radial face both heights are equal.
    pub axial_mm: [f64; 2],
    /// Radius at each axial endpoint in profile order. On a radial face
    /// increasing radius points the outward normal away from the spindle.
    pub radial_mm: [f64; 2],
    /// Local dr/dz at the sample, absent for a radial face.
    pub slope: Option<f64>,
    pub sample_z_mm: f64,
    pub radius_mm: f64,
    pub resolution: BandResolution,
    /// Sorted, non-overlapping intervals in [-π,π]. A wrap uses two intervals.
    pub angles: Vec<AngleInterval>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Engagement {
    pub heading: EngagementHeading,
    pub bands: Vec<EngagementBand>,
    /// Max sum of angular interval widths over any one ring.
    pub max_angle_rad: f64,
    /// True when all engaged rings were unresolved and their maxima are reported.
    pub summary_uses_unresolved: bool,
    /// Bounding extent of the nonempty axial bands.
    pub axial_extent_mm: Option<[f64; 2]>,
    pub ap_mm: f64,
    /// Equivalent straight-wall immersion. Undefined for axial or swing-only feed.
    pub ae_mm: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EngagementSample {
    /// Fraction of this lowered move represented by this sample.
    pub interval_fraction: f64,
    /// Nearest-sample interval clipped to the move, on the stock clock.
    pub interval_time_s: [f64; 2],
    /// Corresponding travel within the commit, including all prior tip moves.
    pub interval_distance_mm: [f64; 2],
    pub span: usize,
    pub item: usize,
    pub lowered_move: usize,
    pub time_s: f64,
    pub pose: Pose,
    pub engagement: Engagement,
}

struct Evaluated {
    summary: EngagementSummary,
    bands: Vec<EngagementBand>,
}

impl Evaluated {
    fn into_full(self) -> Engagement {
        let EngagementSummary {
            heading,
            max_angle_rad,
            summary_uses_unresolved,
            axial_extent_mm,
            ap_mm,
            ae_mm,
        } = self.summary;
        Engagement {
            heading,
            bands: self.bands,
            max_angle_rad,
            summary_uses_unresolved,
            axial_extent_mm,
            ap_mm,
            ae_mm,
        }
    }
}

#[derive(Clone, Copy)]
struct Ring {
    axial: [f64; 2],
    radial: [f64; 2],
    z: f64,
    r: f64,
    surface: RingKind,
    straight_edge: Option<[f64; 2]>,
}

#[derive(Clone, Copy)]
enum RingKind {
    Side(f64), // dr/dz
    Face(f64), // axial outward normal sign
}

pub(crate) struct Prepared {
    profile: Profile,
    rings: Vec<Ring>,
    angles: Vec<(f64, f64, f64)>,
    extent: f64,
    lowest: f64,
}

impl Prepared {
    pub(crate) fn cached(
        model: &impl StockModel,
        cutter: &Profile,
        density: EngagementDensity,
    ) -> Result<Arc<Self>> {
        let key = [
            density.angular_samples as u64,
            density.axial_step_mm.to_bits(),
        ]
        .into_iter()
        .chain(profile_key(cutter))
        .collect();
        density.validate()?;
        crate::cached(model.cache().map(|cache| &cache.engagement), key, || {
            Self::new(cutter, density, model.analytic().is_some())
        })
    }

    pub(crate) fn at(
        &self,
        model: &impl StockModel,
        pose: Pose,
        heading: Unit3,
    ) -> Result<Engagement> {
        self.at_with::<false, true>(model, pose, heading, None)
            .map(Evaluated::into_full)
    }

    pub(crate) fn summary_at(
        &self,
        model: &impl StockModel,
        pose: Pose,
        heading: Unit3,
    ) -> Result<EngagementSummary> {
        self.at_with::<true, false>(model, pose, heading, None)
            .map(|result| result.summary)
    }

    pub(crate) fn engaged_flanks_above(
        &self,
        model: &impl StockModel,
        pose: Pose,
        heading: Unit3,
        height: f64,
    ) -> Result<Vec<EngagementBand>> {
        self.at_with::<true, true>(model, pose, heading, Some(height))
            .map(|result| result.bands)
    }

    fn at_with<const BATCH: bool, const BANDS: bool>(
        &self,
        model: &impl StockModel,
        pose: Pose,
        heading: Unit3,
        flank_height: Option<f64>,
    ) -> Result<Evaluated> {
        let blank = model.dexel_blank();
        // Without an analytic boundary (for example a mesh-seeded grid)
        // a static query cannot rule out a machined floor at an empty probe.
        let inside_blank = |point| blank.is_none_or(|blank| blank.contains(point));
        self.evaluate::<BATCH, BANDS>(
            pose,
            heading.get(),
            Vec3::ZERO,
            flank_height,
            model.analytic(),
            (blank.is_some() || model.native_dimensions().is_some()).then(|| {
                (
                    model.sampling_error(),
                    &inside_blank as &dyn Fn(Point3) -> bool,
                )
            }),
            Probes {
                prior: None,
                point: |point| model.contains(point),
                batch: BATCH.then_some(|points: &[Point3], inside: &mut [bool]| {
                    model.contains_batch(points, inside);
                }),
            },
        )
    }

    pub(crate) fn batch<T: Send>(
        model: &impl StockModel,
        cutter: &Profile,
        queries: &[(Pose, Unit3)],
        density: EngagementDensity,
        evaluate: impl Fn(&Self, Pose, Unit3) -> Result<T> + Sync,
    ) -> Vec<Result<T>> {
        if queries.is_empty() {
            return Vec::new();
        }
        let prepared = match Self::cached(model, cutter, density) {
            Ok(prepared) => prepared,
            Err(error) => return queries.iter().map(|_| Err(error.clone())).collect(),
        };
        let evaluate = |&(pose, heading): &(Pose, Unit3)| evaluate(&prepared, pose, heading);
        if queries.len() < 16 || rayon::current_num_threads() == 1 {
            queries.iter().map(evaluate).collect()
        } else {
            queries.par_iter().with_min_len(8).map(evaluate).collect()
        }
    }

    pub(crate) fn new(
        profile: &Profile,
        density: EngagementDensity,
        analytic: bool,
    ) -> Result<Self> {
        density.validate()?;
        let rings = rings(profile, density.axial_step_mm)?;
        if rings.len().saturating_mul(density.angular_samples) > 2_000_000 {
            return Err(StockError::LimitExceeded(
                "Engagement exceeds the per-pose sample budget",
            ));
        }
        let angles = if analytic {
            Vec::new()
        } else {
            (0..density.angular_samples)
                .map(|i| {
                    let a = -PI + TAU * (i as f64 + 0.5) / density.angular_samples as f64;
                    let (sin, cos) = a.sin_cos();
                    (a, sin, cos)
                })
                .collect()
        };
        let (lo, hi) = profile.z_range();
        Ok(Self {
            profile: profile.clone(),
            rings,
            angles,
            extent: lo.abs().max(hi.abs()) + profile.max_radius(),
            lowest: lo,
        })
    }

    fn evaluate<const BATCH: bool, const BANDS: bool>(
        &self,
        pose: Pose,
        velocity: Vec3,
        axis_velocity: Vec3,
        flank_height: Option<f64>,
        analytic: Option<&AnalyticStock>,
        dexel: Option<(f64, &dyn Fn(Point3) -> bool)>,
        probes: Probes<impl Fn(Point3) -> bool, impl Fn(&[Point3], &mut [bool])>,
    ) -> Result<Evaluated> {
        if !pose.tip.is_finite() || !(pose.tip.abs() + Vec3::splat(self.extent)).is_finite() {
            return Err(StockError::InvalidInput("Unrepresentable engagement pose"));
        }
        let axis = pose.axis.get();
        let axial = velocity.dot(axis);
        let lateral = axis.cross(velocity).cross(axis);
        let (forward, heading) = if let Some(forward) = Unit3::new(lateral) {
            (
                forward,
                EngagementHeading::Lateral {
                    forward,
                    axial_fraction: axial / velocity.length(),
                },
            )
        } else if let Some(reference) = Unit3::new(axis_velocity) {
            (reference, EngagementHeading::Swing { reference })
        } else {
            let reference = pose.axis.any_orthonormal_pair().0;
            (
                reference,
                EngagementHeading::Axial {
                    toward_spindle: axial > 0.0,
                    reference,
                },
            )
        };
        let mut result = EngagementSummary {
            heading,
            max_angle_rad: 0.0,
            summary_uses_unresolved: false,
            axial_extent_mm: None,
            ap_mm: 0.0,
            ae_mm: matches!(heading, EngagementHeading::Lateral { .. }).then_some(0.0),
        };
        let mut bands = if BANDS {
            Vec::with_capacity(self.rings.len())
        } else {
            Vec::new()
        };
        if flank_height.is_some() && result.ae_mm.is_none() {
            return Ok(Evaluated {
                summary: result,
                bands,
            });
        }
        let u = forward.get();
        let v = axis.cross(u);
        let threshold = 64.0
            * f64::EPSILON
            * (velocity.length() + self.extent * axis_velocity.length()).max(1.0);
        let mut resolved = [0.0_f64; 2]; // coverage, equivalent width
        let mut unresolved = [0.0_f64; 2];
        let occupied = &probes.point;
        let mut ring_masks = if BATCH && analytic.is_none() {
            vec![0; self.angles.len().div_ceil(64)]
        } else {
            Vec::new()
        };
        let mut ring_scratch = (BATCH && analytic.is_none()).then(probes::Scratch::default);
        let mut splits = self.extra_rings();
        let mut pending = self.rings.iter().copied();
        let mut upper = None;
        loop {
            let child = upper.is_some();
            let Some(mut ring) = upper.take().or_else(|| pending.next()) else {
                break;
            };
            if flank_height.is_some_and(|height| ring.z <= height || ring.axial[0] >= ring.axial[1])
            {
                continue;
            }
            if splits > 0
                && probes.prior.is_some()
                && axis_velocity == Vec3::ZERO
                && let RingKind::Side(slope) = ring.surface
                && !child
                && ring.straight_edge.is_some()
                && let Some([low, high]) = ring.split_at_transition(
                    &self.angles,
                    |sin, cos| {
                        let radial = cos * u + sin * v;
                        (lateral.dot(radial) - slope * axial > threshold).then_some(radial)
                    },
                    |r, z, radial| occupied(pose.tip + axis * z + radial * r),
                )
            {
                splits -= 1;
                ring = low;
                upper = Some(high);
            }
            let center = pose.tip + axis * ring.z;
            // Normal of r(z) is (radial - r'(z)*axis). Rotation also
            // changes the axial velocity of an off-axis point.
            let (constant, vector) = match ring.surface {
                RingKind::Side(slope) => (
                    -slope * axial,
                    lateral + (ring.z + slope * ring.r) * axis_velocity,
                ),
                RingKind::Face(sign) => (sign * axial, -sign * ring.r * axis_velocity),
            };
            let a = vector.dot(u);
            let b = vector.dot(v);
            let forward_test = |sin: f64, cos: f64| constant + a * cos + b * sin > threshold;
            let on_ring = |sin: f64, cos: f64| center + ring.r * (cos * u + sin * v);
            let mut intervals = Intervals::default();
            let near_tip = dexel.is_some_and(|(e, _)| ring.z - self.lowest <= e);
            let mut resolution = if near_tip {
                BandResolution::Unresolved
            } else {
                BandResolution::Resolved
            };
            if constant + a.hypot(b) <= threshold {
                // No leading surface at this ring.
            } else if let Some(blank) = analytic {
                let mut cuts = vec![-PI, PI];
                blank.boundary_angles(center, ring.r * u, ring.r * v, &mut cuts);
                linear_angles(constant - threshold, a, b, &mut cuts);
                cuts.sort_unstable_by(f64::total_cmp);
                cuts.dedup_by(|a, b| (*a - *b).abs() <= 1e-13);
                for pair in cuts.windows(2) {
                    let (sin, cos) = pair[0].midpoint(pair[1]).sin_cos();
                    if forward_test(sin, cos) && occupied(center + ring.r * (cos * u + sin * v)) {
                        intervals.append::<BANDS>(pair[0], pair[1]);
                    }
                }
            } else {
                let step = TAU / self.angles.len() as f64;
                let inside = |sin, cos| forward_test(sin, cos) && occupied(on_ring(sin, cos));
                if BATCH {
                    ring_scratch.as_mut().unwrap().sampled_angles(
                        &mut ring_masks,
                        &self.angles,
                        |sin, cos| forward_test(sin, cos).then(|| on_ring(sin, cos)),
                        probes.batch.as_ref().unwrap(),
                    );
                }
                let sample_inside = |i: usize, sin, cos| {
                    if BATCH {
                        ring_masks[i / 64] & (1 << (i % 64)) != 0
                    } else {
                        inside(sin, cos)
                    }
                };
                let last_index = self.angles.len() - 1;
                let (first_angle, first_sin, first_cos) = self.angles[0];
                let (last_angle, last_sin, last_cos) = self.angles[last_index];
                let first = sample_inside(0, first_sin, first_cos);
                let last = sample_inside(last_index, last_sin, last_cos);
                let seam = (first != last)
                    .then(|| refine_angle(last_angle, first_angle + TAU, last, &inside));
                let mut previous = first;
                let mut start = -PI;
                if let Some(boundary) = seam.filter(|&boundary| boundary > PI) {
                    if last {
                        intervals.append::<BANDS>(-PI, boundary - TAU);
                    }
                    start = boundary - TAU;
                }
                let mut crossing = |i: usize| {
                    let angle = self.angles[i].0;
                    let boundary = refine_angle(angle - step, angle, previous, &inside);
                    if previous {
                        intervals.append::<BANDS>(start, boundary);
                    } else {
                        start = boundary;
                    }
                    previous = !previous;
                };
                if BATCH {
                    probes::transitions(&ring_masks, self.angles.len()).for_each(crossing);
                } else {
                    let mut before = first;
                    for (i, &(_, sin, cos)) in self.angles.iter().enumerate().skip(1) {
                        let current = inside(sin, cos);
                        if before != current {
                            crossing(i);
                        }
                        before = current;
                    }
                }
                if let Some(boundary) = seam.filter(|&boundary| boundary <= PI) {
                    if previous {
                        intervals.append::<BANDS>(start, boundary);
                    } else {
                        intervals.append::<BANDS>(boundary, PI);
                    }
                } else if previous {
                    intervals.append::<BANDS>(start, PI);
                }

                if intervals.pending.is_some()
                    && let Some((error, inside_blank)) = dexel
                {
                    // In an axial cut, stock toward the spindle has
                    // already been swept away. Probe ahead along the
                    // outward surface normal. For lateral contact follow
                    // the meridian, outside the widening cutter's interior.
                    let (dz, radius, require_support) = match ring.surface {
                        RingKind::Face(sign) => (sign * error, ring.r, true),
                        RingKind::Side(slope) if constant > threshold => {
                            let dr = error / (1.0 + slope * slope).sqrt();
                            (-slope * dr, ring.r + dr, true)
                        }
                        RingKind::Side(_) => (
                            error,
                            self.profile.radius_at(ring.z + error).unwrap_or(ring.r),
                            near_tip,
                        ),
                    };
                    let support_center = center + axis * dz;
                    // Only a sector contributing contact can make that contact
                    // uncertain. A neighbouring cleared sector often still has
                    // material *below* the tool tip on a same-floor side cut.
                    let unsupported = self.angles.iter().enumerate().any(|(i, &(_, sin, cos))| {
                        if !sample_inside(i, sin, cos) {
                            return false;
                        }
                        let support = support_center + radius * (cos * u + sin * v);
                        if (!require_support && !inside_blank(support)) || occupied(support) {
                            return false;
                        }
                        // A fixed-axis lateral pass may meet a prior floor
                        // from below. Only material on the flute counts.
                        if let Some(prior) = probes.prior
                            && axis_velocity == Vec3::ZERO
                            && axial.abs() <= threshold
                            && let RingKind::Side(slope) = ring.surface
                        {
                            let radial = cos * u + sin * v;
                            if slope == 0.
                                && let Some([low, high]) = ring.straight_edge
                            {
                                // Fit a full uncertainty span on the same flute.
                                // A skim can support this span from its base
                                // even when a span above its midpoint cannot.
                                let base = (ring.z - error).max(low + error * 1e-6);
                                if base <= ring.z
                                    && base + error <= high
                                    && (0..=4).all(|i| {
                                        let z = base + error * (i as f64 / 4.);
                                        occupied(pose.tip + axis * z + radial * ring.r)
                                    })
                                {
                                    return false;
                                }
                            }
                            // A widening edge can exit sideways even though
                            // there is ample axial stock. At fixed radius the
                            // cutter itself may already have swept the point.
                            if slope > 0.
                                && !inside_blank(support)
                                && prior(support_center + ring.r * radial)
                            {
                                return false;
                            }
                        }
                        true
                    });
                    resolution = if unsupported {
                        BandResolution::Unresolved
                    } else {
                        BandResolution::Resolved
                    };
                }
            }
            if flank_height.is_some() && intervals.pending.is_none() {
                continue;
            }
            if intervals.pending.is_some() {
                intervals.finish::<BANDS>();
                let span = intervals.width;
                let summary = match resolution {
                    BandResolution::Resolved => &mut resolved,
                    BandResolution::Unresolved => &mut unresolved,
                };
                summary[0] = summary[0].max(span);
                summary[1] = summary[1].max(ring.r * (1.0 - span.min(PI).cos()));
                let extent = result.axial_extent_mm.get_or_insert(ring.axial);
                extent[0] = extent[0].min(ring.axial[0]);
                extent[1] = extent[1].max(ring.axial[1]);
            }
            if BANDS {
                bands.push(EngagementBand {
                    axial_mm: ring.axial,
                    radial_mm: ring.radial,
                    slope: match ring.surface {
                        RingKind::Side(slope) => Some(slope),
                        RingKind::Face(_) => None,
                    },
                    sample_z_mm: ring.z,
                    radius_mm: ring.r,
                    resolution,
                    angles: intervals.angles,
                });
            }
        }
        result.summary_uses_unresolved = resolved[0] == 0.0 && unresolved[0] > 0.0;
        let [angle, width] = if result.summary_uses_unresolved {
            unresolved
        } else {
            resolved
        };
        result.max_angle_rad = angle;
        result.ae_mm = result.ae_mm.map(|_| width);
        if let Some([lo, hi]) = result.axial_extent_mm {
            result.ap_mm = hi - lo;
        }
        Ok(Evaluated {
            summary: result,
            bands,
        })
    }
}

fn refine_angle(mut lo: f64, mut hi: f64, sign: bool, inside: &impl Fn(f64, f64) -> bool) -> f64 {
    for _ in 0..6 {
        let mid = lo.midpoint(hi);
        let (sin, cos) = mid.sin_cos();
        if inside(sin, cos) == sign {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    lo.midpoint(hi)
}

#[derive(Default)]
struct Intervals {
    pending: Option<AngleInterval>,
    width: f64,
    angles: Vec<AngleInterval>,
}

impl Intervals {
    fn append<const BANDS: bool>(&mut self, start_rad: f64, end_rad: f64) {
        if end_rad <= start_rad {
            return;
        }
        if let Some(last) = self
            .pending
            .as_mut()
            .filter(|last| last.end_rad == start_rad)
        {
            last.end_rad = end_rad;
        } else {
            self.finish::<BANDS>();
            self.pending = Some(AngleInterval { start_rad, end_rad });
        }
    }

    fn finish<const BANDS: bool>(&mut self) {
        // Merge touching intervals before summing, in the full output's order.
        if let Some(interval) = self.pending.take() {
            self.width += interval.end_rad - interval.start_rad;
            if BANDS {
                self.angles.push(interval);
            }
        }
    }
}

fn rings(profile: &Profile, step: f64) -> Result<Vec<Ring>> {
    let bands = profile.bands();
    let mut output = Vec::new();
    for (band, segment) in bands.into_iter().zip(profile.segments()) {
        if band.role != SegmentRole::Cutting {
            continue;
        }
        if let BandSurface::Disc {
            z,
            r_inner,
            r_outer,
        } = band.surface
        {
            let count = subdivisions(r_outer - r_inner, step, output.len())?;
            let sign = if segment.start().r < segment.end().r {
                -1.0
            } else {
                1.0
            };
            let at = |i: usize| {
                if i == count {
                    segment.end().r
                } else {
                    segment.start().r
                        + (segment.end().r - segment.start().r) * i as f64 / count as f64
                }
            };
            for i in 0..count {
                let radial = [at(i), at(i + 1)];
                let r = radial[0].midpoint(radial[1]);
                output.push(Ring {
                    axial: [z, z],
                    radial,
                    z,
                    r,
                    surface: RingKind::Face(sign),
                    straight_edge: None,
                });
            }
            continue;
        }
        let low = segment.start().z;
        let high = segment.end().z;
        let count = subdivisions(high - low, step, output.len())?;
        // At a shared radial shoulder the profile-wide maximum can
        // select the adjacent segment. Keep each incident radius exact.
        let mut start = segment.start();
        for i in 0..count {
            let end = if i + 1 == count {
                segment.end()
            } else {
                let z = low + (high - low) * (i + 1) as f64 / count as f64;
                let r = profile
                    .radius_at(z)
                    .ok_or(StockError::InvalidInput("Invalid ring endpoint"))?;
                chipwise_cutter::ProfilePoint::new(r, z)
            };
            let axial = [start.z, end.z];
            let radial = [start.r, end.r];
            start = end;
            let z = axial[0].midpoint(axial[1]);
            let (r, slope) = match band.surface {
                BandSurface::Cylinder { r, .. } => (r, 0.0),
                BandSurface::Cone { r_low, r_high, .. } => (
                    r_low.midpoint(r_high)
                        + (r_high - r_low) * ((i as f64 + 0.5) / count as f64 - 0.5),
                    (r_high - r_low) / (high - low),
                ),
                BandSurface::Sphere {
                    center_z, radius, ..
                } => {
                    let (r, slope) = circle_meridian(z, center_z, radius);
                    (r, slope)
                }
                BandSurface::Torus {
                    center_r,
                    center_z,
                    radius,
                    outer,
                    ..
                } => {
                    let (r, slope) = circle_meridian(z, center_z, radius);
                    let sign = if outer { 1.0 } else { -1.0 };
                    (center_r + sign * r, sign * slope)
                }
                BandSurface::Disc { .. } => continue,
            };
            if r > 0.0 && slope.is_finite() {
                output.push(Ring {
                    axial,
                    radial,
                    z,
                    r,
                    surface: RingKind::Side(slope),
                    straight_edge: matches!(
                        band.surface,
                        BandSurface::Cylinder { .. } | BandSurface::Cone { .. }
                    )
                    .then_some([low, high]),
                });
            }
        }
    }
    Ok(output)
}

fn subdivisions(length: f64, step: f64, used: usize) -> Result<usize> {
    let count = (length / step).ceil().max(1.0) as usize;
    if count > 16_384 - used {
        return Err(StockError::LimitExceeded(
            "Engagement exceeds the ring budget",
        ));
    }
    Ok(count)
}

fn circle_meridian(z: f64, center_z: f64, radius: f64) -> (f64, f64) {
    let dz = z - center_z;
    let r = ((radius - dz.abs()) * (radius + dz.abs())).max(0.0).sqrt();
    (r, -dz / r)
}

pub(crate) fn along(
    sim: &PlanningStock,
    blank: Option<StockBlank>,
    moves: &[Motion],
    profile: &Profile,
    density: EngagementDensity,
    axial_resolution: f64,
) -> Result<Vec<EngagementSample>> {
    along_with::<true, true, _>(
        sim,
        blank,
        moves,
        profile,
        density,
        axial_resolution,
        None,
        full_sample,
    )
}

pub(crate) fn along_adaptive(
    sim: &PlanningStock,
    blank: Option<StockBlank>,
    moves: &[Motion],
    profile: &Profile,
    density: EngagementDensity,
    axial_resolution: f64,
    step: f64,
) -> Result<Vec<EngagementSample>> {
    along_with::<true, true, _>(
        sim,
        blank,
        moves,
        profile,
        density,
        axial_resolution,
        Some(step),
        full_sample,
    )
}

pub(crate) fn along_summary(
    sim: &PlanningStock,
    blank: Option<StockBlank>,
    moves: &[Motion],
    profile: &Profile,
    density: EngagementDensity,
    axial_resolution: f64,
) -> Result<EngagementSeries> {
    along_with::<true, false, _>(
        sim,
        blank,
        moves,
        profile,
        density,
        axial_resolution,
        None,
        |motion, lowered_move, time_s, _, result, _| EngagementSummarySample {
            span: motion.span,
            item: motion.item,
            lowered_move,
            time_s,
            engagement: result.summary,
        },
    )
    .map(EngagementSeries)
}

// Use the exact stored endpoints at move boundaries. In particular, a
// short interval following a long program must not extend past its move.
fn interpolate([lo, hi]: [f64; 2], interval: [f64; 2]) -> [f64; 2] {
    interval.map(|f| if f == 1.0 { hi } else { lo + (hi - lo) * f })
}

fn full_sample(
    motion: &Motion,
    lowered_move: usize,
    time_s: f64,
    pose: Pose,
    result: Evaluated,
    interval: [f64; 2],
) -> EngagementSample {
    EngagementSample {
        interval_fraction: interval[1] - interval[0],
        interval_time_s: interpolate([motion.pose.t0, motion.pose.t1], interval),
        interval_distance_mm: interpolate(motion.distance_mm, interval),
        span: motion.span,
        item: motion.item,
        lowered_move,
        time_s,
        pose,
        engagement: result.into_full(),
    }
}

fn along_with<const BATCH: bool, const BANDS: bool, T: Send>(
    sim: &PlanningStock,
    blank: Option<StockBlank>,
    moves: &[Motion],
    profile: &Profile,
    density: EngagementDensity,
    axial_resolution: f64,
    adaptive_step: Option<f64>,
    sample: impl Fn(&Motion, usize, f64, Pose, Evaluated, [f64; 2]) -> T + Sync,
) -> Result<Vec<T>> {
    let prepared = Prepared::new(profile, density, false)?;
    let per_pose = prepared.pose_budget();
    let limit = 1_000_000.min(32_000_000 / per_pose);
    let mut series = Vec::new();
    let mut count = 0usize;
    for (i, motion) in moves.iter().enumerate() {
        if !motion.kind.is_cutting() {
            continue;
        }
        let m = motion.pose;
        let from = Point3::from_array(m.from.tip);
        let translation = Point3::from_array(m.to.tip) - from;
        let a = Vec3::from_array(m.from.axis);
        let b = Vec3::from_array(m.to.axis);
        let (angle, rotation_axis) = axis_turn(a, b);
        let travel = translation.length() + prepared.extent * angle;
        if !travel.is_finite() || travel <= 0.0 {
            return Err(StockError::InvalidInput(
                "Unrepresentable engagement path length",
            ));
        }
        let poses = density
            .path_step_mm
            .map_or(1, |step| (travel / step).ceil().max(1.0) as usize);
        count = count.saturating_add(poses);
        if count > limit {
            return Err(StockError::LimitExceeded(
                "Engagement exceeds the path sample budget",
            ));
        }
        series.push((
            i,
            motion,
            from,
            translation,
            a,
            rotation_axis,
            angle,
            travel,
            poses,
        ));
    }
    if series.is_empty() {
        return Ok(Vec::new());
    }
    let spare = std::sync::atomic::AtomicUsize::new(limit - count);
    let replay = sim.engagement_replay();
    // A mesh's bounding box contains voids. Query its initial dexel votes
    // before testing the removal history, including when the mesh is cut.
    let inside_blank = |point: Point3| {
        blank.map_or_else(
            || sim.contains(point.to_array(), f64::NEG_INFINITY),
            |shape| shape.contains(point),
        )
    };
    let batches = series
        .into_par_iter()
        .with_min_len(8)
        .map(
            |(i, motion, from, translation, a, rotation_axis, angle, travel, poses)| {
                let m = motion.pose;
                let omega = rotation_axis.map_or(Vec3::ZERO, |axis| axis * angle);
                let probe = |f: f64| {
                    let direction =
                        rotation_axis.map_or(a, |axis| DQuat::from_axis_angle(axis, angle * f) * a);
                    let axis = Unit3::new(direction)
                        .ok_or(StockError::InvalidInput("Invalid engagement tool axis"))?;
                    let pose = Pose {
                        tip: from + f * translation,
                        axis,
                    };
                    let time_s = m.t0 + (m.t1 - m.t0) * f;
                    let engagement = prepared.evaluate::<BATCH, BANDS>(
                        pose,
                        translation / travel,
                        omega.cross(axis.get()) / travel,
                        None,
                        None,
                        Some((axial_resolution, &inside_blank)),
                        Probes {
                            prior: Some(&|point: Point3| {
                                inside_blank(point)
                                    && !replay.removed_before(point.to_array(), m.t0)
                            }),
                            point: |point: Point3| {
                                inside_blank(point)
                                    && !replay.removed_before(point.to_array(), time_s)
                            },
                            batch: BATCH.then_some(|points: &[Point3], flags: &mut [bool]| {
                                let mut native = [[0.0; 3]; 64];
                                let mut active = 0_u64;
                                for (i, (&point, native)) in
                                    points.iter().zip(&mut native).enumerate()
                                {
                                    if inside_blank(point) {
                                        *native = point.to_array();
                                        active |= 1 << i;
                                    }
                                }
                                let occupied = active
                                    & !replay.removed_before_mask(
                                        &native[..points.len()],
                                        time_s,
                                        active,
                                    );
                                for (i, present) in flags.iter_mut().enumerate() {
                                    *present = occupied & (1 << i) != 0;
                                }
                            }),
                        },
                    )?;
                    Ok((time_s, pose, engagement))
                };
                let emit = |(time_s, pose, engagement), weight| {
                    sample(motion, i, time_s, pose, engagement, weight)
                };
                if let Some(step) = adaptive_step.filter(|step| *step / travel < 1.0 / poses as f64)
                {
                    return adaptive::refine(poses, step / travel, &spare, probe, emit);
                }
                (0..poses)
                    .map(|j| {
                        probe((j as f64 + 0.5) / poses as f64).map(|p| {
                            emit(p, [j as f64 / poses as f64, (j + 1) as f64 / poses as f64])
                        })
                    })
                    .collect::<Result<Vec<_>>>()
            },
        )
        .collect::<Result<Vec<_>>>()?;
    Ok(batches.into_iter().flatten().collect())
}

fn axis_turn(a: Vec3, b: Vec3) -> (f64, Option<Vec3>) {
    let turn = a.cross(b);
    let angle = turn.length().atan2(a.dot(b));
    (angle, (angle > 1e-14).then(|| turn.normalize()))
}
