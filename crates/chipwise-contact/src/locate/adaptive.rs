//! Adaptive sampling of located polylines with a swept interval certificate.
//!
//! Cutter axes and approach directions can rotate independently. The proof
//! bounds their two secant errors separately before certifying each interval.

use std::sync::atomic::{AtomicBool, Ordering};

use chipwise_cutter::{Profile, SegmentRole};
use chipwise_geom::tolerance::{ToleranceBudget, ToleranceStage};
use chipwise_geom::{Aabb3, Point3, Polyline3, TriMesh, Unit3, Vec3, VecIn, glam::DQuat};
use rayon::prelude::*;
use serde::Serialize;

#[path = "adaptive_support.rs"]
mod adaptive_support;

use self::adaptive_support::{Pose, Sweep};
use super::directional::{ball_interval, bands_below, enclosed_ball, solid_intervals};
use super::surface::roundoff;
use super::{Contact, ContactError, LocateQuery, Locator, Scratch, ToolPose};

/// Axes for a polyline guide. Per-vertex axes follow the shortest spherical arc
/// on each segment, parameterized by the segment's fractional length.
#[derive(Debug, Clone, Copy)]
pub enum GuideAxes<'a> {
    /// One orientation for the whole guide.
    Fixed(Unit3),
    /// One axis per retained polyline point. Consecutive antipodes are ambiguous.
    PerVertex(&'a [Unit3]),
}

/// Projection direction along a guide.
#[derive(Debug, Clone, Copy)]
pub enum GuideProjection<'a> {
    /// Project along the interpolated cutter axis.
    ToolAxis,
    /// Use one part-frame direction for the whole guide.
    Fixed(Unit3),
    /// One part-frame direction per retained polyline point. Directions
    /// follow the shortest spherical arc at constant angle per guide
    /// millimetre, independently of the cutter axes. Consecutive antipodes
    /// require an intermediate direction.
    PerVertex(&'a [Unit3]),
}

/// A guide and the locate interval at every point. Parameters use guide
/// arc length. Every polyline corner is retained.
#[derive(Debug, Clone, Copy)]
pub struct Guide<'a> {
    /// Guide in the part frame.
    pub path: &'a Polyline3,
    /// Orientation rule.
    pub axes: GuideAxes<'a>,
    /// Projection rule.
    pub projection: GuideProjection<'a>,
    /// Lower locate limit, in millimetres.
    pub t_min: f64,
    /// Upper locate limit, in millimetres.
    pub t_max: f64,
}

/// Initial sampling and termination criteria for guide subdivision.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AdaptiveOptions {
    /// Nominal initial spacing in guide millimetres. See [Self::initial_intervals].
    pub initial_spacing: f64,
    /// Maximum width of a reported phase-transition bracket and the
    /// minimum subdivision step for an uncertified interval.
    pub minimum_step: f64,
    /// Maximum bisection depth per initial interval, at most 64.
    pub max_depth: usize,
}

impl AdaptiveOptions {
    /// Initial subdivision count shared by guide sampling and selection.
    /// For nonnegative lengths and positive spacing, treat a ratio within
    /// floating-point roundoff of an integer as that integer. A rigid move
    /// can perturb the measured length by several ulps. This only seeds
    /// refinement, which still has to certify every interval independently.
    pub fn initial_intervals(length: f64, spacing: f64) -> f64 {
        let ratio = length / spacing;
        let nearest = ratio.round();
        if (ratio - nearest).abs() <= 256.0 * f64::EPSILON * ratio {
            nearest.max(1.0)
        } else {
            ratio.ceil().max(1.0)
        }
    }
}

impl Default for AdaptiveOptions {
    fn default() -> Self {
        Self {
            initial_spacing: 1.0,
            minimum_step: 0.001,
            max_depth: 24,
        }
    }
}

/// Located tip at a guide parameter.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct LocatedSample {
    /// Arc length along the guide, in millimetres.
    pub s: f64,
    /// Tool axis at the sample.
    pub axis: Unit3,
    /// Result of projecting this guide point.
    pub contact: Contact,
}

/// Status of the interval between two consecutive returned samples.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AdaptiveInterval {
    /// One phase throughout, with a continuous tip deviation certificate.
    Certified {
        /// Bound on the deviation from the tip chord in millimetres.
        bound_mm: f64,
    },
    /// A phase change or height jump bracketed within the minimum step.
    /// Height jumps are indexed in [AdaptivePath::jump_intervals]. No chord
    /// certificate applies.
    Transition,
    /// Refinement ended without a certificate or a sufficiently small bracket.
    Unresolved,
}

/// Conservative bounds and diagnostic counts for a sampled guide.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct AdaptiveStats {
    /// Largest certified tip deviation bound, to record under Contact.
    pub max_chord_deviation: f64,
    /// Largest measured midpoint deviation among certified intervals.
    pub max_observed_chord_deviation: f64,
    /// Largest tool-point secant deviation due to axis rotation, for Orientation.
    pub max_orientation_deviation: f64,
    /// Count of intervals that reached a refinement limit without certification.
    pub unresolved_intervals: usize,
    /// Count of phase-change and height-jump brackets.
    pub transition_intervals: usize,
    /// Count of same-phase height-jump brackets.
    pub jump_intervals: usize,
    /// Count of unresolved intervals with grazing-like contact samples.
    pub grazing_intervals: usize,
    /// Deepest bisection reached.
    pub max_depth_reached: usize,
    /// Number of locate queries, including midpoints used for verification.
    pub locate_queries: usize,
}

/// Input-order samples, with a status for every adjacent pair.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct AdaptivePath {
    /// Samples in increasing guide-parameter order.
    pub samples: Vec<LocatedSample>,
    /// One status per adjacent pair of samples.
    pub intervals: Vec<AdaptiveInterval>,
    /// Sorted transition indices with a height jump inferred from successive
    /// bisections at the requested resolution.
    pub jump_intervals: Vec<usize>,
    /// Tolerance and termination information.
    pub stats: AdaptiveStats,
}

impl Locator<'_> {
    /// Locate and certify intervals of a part-frame polyline. A zero-length
    /// guide with one vertex returns one sample. Review each interval status
    /// before using the tip chord as machining motion.
    pub fn sample_guide(
        &self,
        guide: &Guide<'_>,
        options: &AdaptiveOptions,
        budget: &ToleranceBudget,
    ) -> Result<AdaptivePath, ContactError> {
        self.sample_guide_impl(guide, options, budget, None, None, None)
    }

    /// [Self::sample_guide_with_query_count] that stops with
    /// [ContactError::Stopped] soon after `stop` is set.
    pub fn sample_guide_until(
        &self,
        guide: &Guide<'_>,
        options: &AdaptiveOptions,
        budget: &ToleranceBudget,
        stop: &AtomicBool,
        queries: Option<&mut usize>,
    ) -> Result<AdaptivePath, ContactError> {
        let mut count = 0;
        let result =
            self.sample_guide_impl(guide, options, budget, Some(&mut count), Some(stop), None);
        if let Some(queries) = queries {
            *queries = count;
        }
        result
    }

    /// As [Self::sample_guide_until], with a synchronous request for
    /// additional stations on an otherwise certified interval. Receives
    /// the original guide's start, midpoint and end samples in travel order.
    /// Returning true requests subdivision. Both children must independently
    /// certify. A request at the depth or spacing limit yields
    /// [AdaptiveInterval::Unresolved]. Returning false confers no evidence
    /// about selection or any other property between the supplied samples.
    /// All refinements share this guide's work, cancellation and query count.
    pub fn sample_guide_refining_until(
        &self,
        guide: &Guide<'_>,
        options: &AdaptiveOptions,
        budget: &ToleranceBudget,
        stop: &AtomicBool,
        queries: Option<&mut usize>,
        refine: &mut dyn FnMut([&LocatedSample; 3]) -> bool,
    ) -> Result<AdaptivePath, ContactError> {
        let mut count = 0;
        let result = self.sample_guide_impl(
            guide,
            options,
            budget,
            Some(&mut count),
            Some(stop),
            Some(refine),
        );
        if let Some(queries) = queries {
            *queries = count;
        }
        result
    }

    /// Locate and certify a guide, reporting the number of locate queries
    /// attempted even when the guide cannot be solved. Overwrites the count.
    pub fn sample_guide_with_query_count(
        &self,
        guide: &Guide<'_>,
        options: &AdaptiveOptions,
        budget: &ToleranceBudget,
        queries: &mut usize,
    ) -> Result<AdaptivePath, ContactError> {
        *queries = 0;
        self.sample_guide_impl(guide, options, budget, Some(queries), None, None)
    }

    fn sample_guide_impl(
        &self,
        guide: &Guide<'_>,
        options: &AdaptiveOptions,
        budget: &ToleranceBudget,
        queries: Option<&mut usize>,
        stop: Option<&AtomicBool>,
        request: Option<&mut dyn FnMut([&LocatedSample; 3]) -> bool>,
    ) -> Result<AdaptivePath, ContactError> {
        let points = guide.path.points();
        let invalid = |what| ContactError::InvalidGuide {
            location: points[0],
            what,
        };
        let axis = |i| match guide.axes {
            GuideAxes::Fixed(axis) => axis,
            GuideAxes::PerVertex(axes) => axes[i],
        };
        let direction = |i| match guide.projection {
            GuideProjection::ToolAxis => axis(i),
            GuideProjection::Fixed(direction) => direction,
            GuideProjection::PerVertex(directions) => directions[i],
        };
        if !options.initial_spacing.is_finite()
            || options.initial_spacing <= 0.0
            || !options.minimum_step.is_finite()
            || options.minimum_step <= 0.0
            || options.max_depth > 64
        {
            return Err(invalid(
                "Specify finite positive spacings and a maximum depth at most 64.",
            ));
        }
        if let GuideAxes::PerVertex(axes) = guide.axes {
            if axes.len() != points.len() {
                return Err(invalid("Supply one tool axis per retained polyline point."));
            }
            if has_antipodes(axes) {
                return Err(invalid(
                    "Consecutive antipodal axes require an intermediate axis.",
                ));
            }
        }
        if let GuideProjection::PerVertex(directions) = guide.projection {
            if directions.len() != points.len() {
                return Err(invalid(
                    "Supply one projection direction per retained polyline point.",
                ));
            }
            if has_antipodes(directions) {
                return Err(invalid(
                    "Consecutive antipodal projection directions require an intermediate direction.",
                ));
            }
        }
        LocateQuery {
            direction: direction(0),
            ..LocateQuery::axial(points[0], axis(0), guide.t_min, guide.t_max)
        }
        .validate()?;
        let mut refine = Refine {
            locator: self,
            guide,
            options,
            budget,
            path: AdaptivePath::default(),
            locate: Scratch::default(),
            candidates: Vec::new(),
            coverage: Vec::new(),
            sphere: enclosed_ball(&self.directional_bands),
            stop,
            request,
            steps: 0,
        };
        let result = refine.sample_path(points, axis, direction);
        if let Some(queries) = queries {
            *queries = refine.path.stats.locate_queries;
        }
        result?;
        Ok(refine.path)
    }

    /// Sample multiple guides in input order using the active Rayon pool.
    pub fn sample_guides(
        &self,
        guides: &[Guide<'_>],
        options: &AdaptiveOptions,
        budget: &ToleranceBudget,
    ) -> Vec<Result<AdaptivePath, ContactError>> {
        guides
            .par_iter()
            .map(|guide| self.sample_guide(guide, options, budget))
            .collect()
    }
}

impl Refine<'_, '_, '_> {
    fn sample_path(
        &mut self,
        points: &[Point3],
        axis: impl Fn(usize) -> Unit3,
        direction: impl Fn(usize) -> Unit3,
    ) -> Result<(), ContactError> {
        let invalid = |what| ContactError::InvalidGuide {
            location: points[0],
            what,
        };
        let first = self.sample(0.0, points[0], axis(0), direction(0))?;
        self.path.samples.push(first);
        let mut start = first;
        let mut initial_parameters = Vec::new();
        let mut initial_queries = Vec::new();
        for (i, pair) in points.windows(2).enumerate() {
            let delta = pair[1] - pair[0];
            let length = chipwise_trig::hypot(chipwise_trig::hypot(delta.x, delta.y), delta.z);
            let end = start.s + length;
            if end <= start.s || !end.is_finite() {
                return Err(ContactError::Precision { location: pair[0] });
            }
            let segments = AdaptiveOptions::initial_intervals(length, self.options.initial_spacing);
            if segments >= usize::MAX as f64 {
                return Err(invalid("Initial sample count is unrepresentable."));
            }
            let segments = segments as usize;
            self.path
                .samples
                .try_reserve(segments)
                .map_err(|_| invalid("Guide has too many initial samples."))?;
            self.path
                .intervals
                .try_reserve(segments)
                .map_err(|_| invalid("Guide has too many initial intervals."))?;
            let segment = Segment {
                from: pair[0],
                to: pair[1],
                start: start.s,
                end,
                axes: SphericalArc::new(axis(i), axis(i + 1)),
                projection: SphericalArc::new(direction(i), direction(i + 1)),
            };
            if segments == 1 {
                let next = self.sample_at(&segment, end)?;
                self.interval(&segment, start, next, 0, None)?;
                start = next;
                continue;
            }
            // Initial endpoints are independent. Consume the batch in the
            // original endpoint-then-refinement order so an earlier interval
            // still determines the first error and the reported query count.
            const BATCH_SIZE: usize = 128;
            for first in (1..=segments).step_by(BATCH_SIZE) {
                initial_parameters.clear();
                initial_queries.clear();
                let mut previous = start.s;
                let last = first.saturating_add(BATCH_SIZE - 1).min(segments);
                for j in first..=last {
                    let s = if j == segments {
                        end
                    } else {
                        length.mul_add(j as f64 / segments as f64, segment.start)
                    };
                    if s <= previous {
                        break;
                    }
                    initial_parameters.push(s);
                    initial_queries.push(self.query_at(&segment, s));
                    previous = s;
                }
                let contacts = self.locator.locate_batch_unshared(&initial_queries);
                for ((&s, query), contact) in initial_parameters
                    .iter()
                    .zip(&initial_queries)
                    .zip(contacts)
                {
                    self.path.stats.locate_queries += 1;
                    let next = LocatedSample {
                        s,
                        axis: query.axis,
                        contact: contact?,
                    };
                    self.interval(&segment, start, next, 0, None)?;
                    start = next;
                }
                if initial_parameters.len() < last - first + 1 {
                    return Err(ContactError::Precision { location: pair[0] });
                }
            }
        }
        Ok(())
    }
}

fn has_antipodes(directions: &[Unit3]) -> bool {
    directions.windows(2).any(|pair| {
        pair[0].get().dot(pair[1].get()) < 0.0
            && pair[0].get().cross(pair[1].get()).length() <= 16.0 * f64::EPSILON
    })
}

struct Segment {
    from: Point3,
    to: Point3,
    start: f64,
    end: f64,
    axes: SphericalArc,
    projection: SphericalArc,
}

impl Segment {
    fn fraction(&self, s: f64) -> f64 {
        (s - self.start) / (self.end - self.start)
    }

    fn point_at(&self, s: f64) -> Point3 {
        if s == self.end {
            self.to
        } else {
            self.from.lerp(self.to, self.fraction(s))
        }
    }

    fn direction_at(&self, s: f64) -> Unit3 {
        self.projection.at(self.fraction(s))
    }
}

struct SphericalArc {
    from: Unit3,
    to: Unit3,
    tangent: Vec3,
    angle: f64,
}

impl SphericalArc {
    fn new(from: Unit3, to: Unit3) -> Self {
        if from == to {
            return Self {
                from,
                to,
                tangent: Vec3::ZERO,
                angle: 0.0,
            };
        }
        let u = from.get().normalize();
        let v = to.get().normalize();
        let cross = u.cross(v);
        let angle = chipwise_trig::atan2(cross.length(), u.dot(v));
        let tangent = cross.cross(u).try_normalize().unwrap_or(Vec3::ZERO);
        Self {
            from,
            to,
            tangent,
            angle,
        }
    }

    fn at(&self, fraction: f64) -> Unit3 {
        if fraction == 1.0 {
            return self.to;
        }
        if fraction == 0.0 || self.angle == 0.0 {
            return self.from;
        }
        let angle = self.angle * fraction;
        let (sin, cos) = chipwise_trig::sin_cos(angle);
        Unit3::new(cos * self.from.get().normalize() + sin * self.tangent).unwrap_or(self.from)
    }

    fn normal(&self) -> Vec3 {
        self.from.get().cross(self.tangent)
    }
}

fn phase(contact: Contact) -> Option<SegmentRole> {
    contact.touched.then_some(contact.role)
}

struct Refine<'a, 'm, 'r> {
    locator: &'a Locator<'m>,
    guide: &'a Guide<'a>,
    options: &'a AdaptiveOptions,
    budget: &'a ToleranceBudget,
    path: AdaptivePath,
    locate: Scratch,
    candidates: Vec<u32>,
    coverage: Vec<[f64; 2]>,
    sphere: Option<(f64, f64)>,
    /// Set by the caller to stop refining.
    stop: Option<&'a AtomicBool>,
    request: Option<&'r mut dyn FnMut([&LocatedSample; 3]) -> bool>,
    /// Intervals examined so far.
    steps: usize,
}

/// Most intervals one guide may examine. Ordinary guides take a few
/// thousand; one ring of a rotary rough on the bearing block took millions
/// and ran for minutes, holding the planner.
const MAX_REFINEMENT_STEPS: usize = 500_000;
/// Height of the cutter's bottom used to cover a turning interval piece by
/// piece, in millimetres.
const BOTTOM_COVER_MM: f64 = 0.5;
/// Most pieces a turning interval's coverage is split into.
const MAX_COVER_PIECES: usize = 64;
/// Intervals between checks of the stop flag.
const STOP_CHECK_STEPS: usize = 256;

impl Refine<'_, '_, '_> {
    fn sample(
        &mut self,
        s: f64,
        point: Point3,
        axis: Unit3,
        direction: Unit3,
    ) -> Result<LocatedSample, ContactError> {
        let query = LocateQuery {
            direction,
            ..LocateQuery::axial(point, axis, self.guide.t_min, self.guide.t_max)
        };
        self.locate_sample(s, &query)
    }

    fn locate_sample(
        &mut self,
        s: f64,
        query: &LocateQuery,
    ) -> Result<LocatedSample, ContactError> {
        self.path.stats.locate_queries += 1;
        let contact = self.locator.locate_with(query, &mut self.locate)?;
        Ok(LocatedSample {
            s,
            axis: query.axis,
            contact,
        })
    }

    fn query_at(&self, segment: &Segment, s: f64) -> LocateQuery {
        LocateQuery {
            direction: segment.direction_at(s),
            ..LocateQuery::axial(
                segment.point_at(s),
                segment.axes.at(segment.fraction(s)),
                self.guide.t_min,
                self.guide.t_max,
            )
        }
    }

    fn sample_at(&mut self, segment: &Segment, s: f64) -> Result<LocatedSample, ContactError> {
        self.locate_sample(s, &self.query_at(segment, s))
    }

    fn interval(
        &mut self,
        segment: &Segment,
        a: LocatedSample,
        b: LocatedSample,
        depth: usize,
        parent_jump: Option<(f64, usize)>,
    ) -> Result<(), ContactError> {
        self.path.stats.max_depth_reached = self.path.stats.max_depth_reached.max(depth);
        self.steps += 1;
        // Checked on the first step and every STOP_CHECK_STEPS after it.
        if self.steps % STOP_CHECK_STEPS == 1 {
            let location = self.guide.path.points()[0];
            if self.stop.is_some_and(|stop| stop.load(Ordering::Relaxed)) {
                return Err(ContactError::Stopped { location });
            }
            if self.steps > MAX_REFINEMENT_STEPS {
                return Err(ContactError::WorkLimit {
                    location,
                    steps: MAX_REFINEMENT_STEPS,
                });
            }
        }
        let first = phase(a.contact);
        let last = phase(b.contact);
        let middle = a.s.midpoint(b.s);
        let size = b.s - a.s;
        if first != last && size <= self.options.minimum_step {
            self.push(b, AdaptiveInterval::Transition);
            return Ok(());
        }
        if middle == a.s || middle == b.s {
            self.push(b, AdaptiveInterval::Unresolved);
            return Ok(());
        }
        let midpoint = self.sample_at(segment, middle)?;
        let observed = midpoint
            .contact
            .tip
            .distance(a.contact.tip.lerp(b.contact.tip, 0.5));
        let contact = self.budget.share(ToleranceStage::Contact);
        let gap = (a.contact.t - b.contact.t).abs();
        let jump_evidence = (first.is_some()
            && first == last
            && first == phase(midpoint.contact)
            && gap > (8.0 * contact).max(16.0 * size))
        .then(|| {
            let levels = parent_jump.map_or(
                0,
                |(previous, levels)| {
                    if gap >= 0.9 * previous { levels + 1 } else { 0 }
                },
            );
            (gap, levels)
        });
        if first == last
            && first == phase(midpoint.contact)
            && observed <= contact
            && let Some((bound_mm, orientation)) = self.certify(segment, a, midpoint, b)?
        {
            if let Some(request) = self.request.as_mut() {
                let split = request([&a, &midpoint, &b]);
                if self.stop.is_some_and(|stop| stop.load(Ordering::Relaxed)) {
                    return Err(ContactError::Stopped {
                        location: a.contact.tip,
                    });
                }
                if split {
                    if depth == self.options.max_depth || size <= self.options.minimum_step {
                        self.push(b, AdaptiveInterval::Unresolved);
                    } else {
                        self.interval(segment, a, midpoint, depth + 1, jump_evidence)?;
                        self.interval(segment, midpoint, b, depth + 1, jump_evidence)?;
                    }
                    return Ok(());
                }
            }
            self.path.stats.max_chord_deviation = self.path.stats.max_chord_deviation.max(bound_mm);
            self.path.stats.max_observed_chord_deviation =
                self.path.stats.max_observed_chord_deviation.max(observed);
            self.path.stats.max_orientation_deviation =
                self.path.stats.max_orientation_deviation.max(orientation);
            self.push(b, AdaptiveInterval::Certified { bound_mm });
        } else if depth == self.options.max_depth || size <= self.options.minimum_step {
            // A steep continuous entry may exceed the tolerance on one
            // narrow interval. A jump bracket also retains almost all of
            // its height gap across successive bisections.
            let jump = size <= self.options.minimum_step
                && observed > 2.0 * contact
                && jump_evidence.is_some_and(|(_, levels)| levels >= 2);
            if jump {
                self.path.jump_intervals.push(self.path.intervals.len());
                self.path.stats.jump_intervals += 1;
                self.push(b, AdaptiveInterval::Transition);
            } else {
                if [a, midpoint, b]
                    .into_iter()
                    .any(|sample| self.is_grazing(sample, segment.direction_at(sample.s), contact))
                {
                    self.path.stats.grazing_intervals += 1;
                }
                self.push(b, AdaptiveInterval::Unresolved);
            }
        } else {
            self.interval(segment, a, midpoint, depth + 1, jump_evidence)?;
            self.interval(segment, midpoint, b, depth + 1, jump_evidence)?;
        }
        Ok(())
    }

    fn is_grazing(&self, sample: LocatedSample, direction: Unit3, stage: f64) -> bool {
        if !sample.contact.touched {
            return false;
        }
        let n = sample.axis.get().normalize();
        let inward = sample.contact.cc_point - sample.contact.tip + 0.25 * stage * direction.get();
        let z = inward.dot(n);
        let r = (inward - z * n).length();
        self.locator
            .offset
            .signed_distance(r, z)
            .is_ok_and(|distance| distance >= -0.0125 * stage)
    }

    fn push(&mut self, last: LocatedSample, interval: AdaptiveInterval) {
        match interval {
            AdaptiveInterval::Certified { .. } => {}
            AdaptiveInterval::Transition => self.path.stats.transition_intervals += 1,
            AdaptiveInterval::Unresolved => self.path.stats.unresolved_intervals += 1,
        }
        self.path.intervals.push(interval);
        self.path.samples.push(last);
    }

    fn certify(
        &mut self,
        segment: &Segment,
        a: LocatedSample,
        midpoint: LocatedSample,
        b: LocatedSample,
    ) -> Result<Option<(f64, f64)>, ContactError> {
        let locator = self.locator;
        let stage = self.budget.share(ToleranceStage::Contact);
        let cutter = locator.swept_bound;
        let radius =
            chipwise_trig::hypot(cutter.r_max, cutter.z_low.abs().max(cutter.z_high.abs()));
        let span = (b.s - a.s) / (segment.end - segment.start);
        let angle = segment.axes.angle * span;
        let motion = 2.0 * chipwise_trig::sin(angle * 0.25);
        let orientation = radius * angle * angle / 8.0;
        if orientation > self.budget.share(ToleranceStage::Orientation) {
            return Ok(None);
        }
        let t0 = a.contact.t;
        let t1 = b.contact.t;
        let far = self.guide.t_max - t0.min(t1);
        let axis = midpoint.axis;
        let d = segment.direction_at(midpoint.s).get().normalize();
        let u = axis.get().normalize();
        let direction_angle = segment.projection.angle * span;
        // This is the chord sagitta of t(s)d(s), bounded by one eighth
        // of the second derivative with respect to fractional interval length.
        // Its two terms bound t*d'' and 2*t'*d', respectively. The axis
        // and projection may have different angles and rotation planes.
        let approach_error = |max_t| {
            if direction_angle == 0.0 {
                0.0
            } else {
                max_t * direction_angle * direction_angle / 8.0
                    + (t1 - t0).abs() * direction_angle / 4.0
            }
        };
        let projection_error = approach_error(t0.abs().max(t1.abs()));
        let rotation = 2.0 * chipwise_trig::sin(direction_angle * 0.25);
        let remaining = stage - projection_error;
        if remaining < 0.0 {
            return Ok(None);
        }
        let pose = ToolPose {
            tip: a.contact.tip,
            axis,
        };
        let chord = b.contact.tip - a.contact.tip;
        let frame = pose.to_tool_frame()?;
        let d_local = frame.apply_vec(VecIn::new(d)).into_inner();
        let chord_local = frame.apply_vec(VecIn::new(chord)).into_inner();
        let pad = 4.0
            * roundoff(
                a.contact
                    .tip
                    .abs()
                    .max(b.contact.tip.abs())
                    .max_element()
                    .max(radius)
                    .max(far),
            );
        let near = if a.contact.touched { -stage } else { 0.0 };
        let widen = radius * motion + projection_error + far.max(near.abs()) * rotation;
        let bottom = u * cutter.z_low;
        let top = u * cutter.z_high;
        let extent = u.map(|x| cutter.r_max * (1.0 - x * x).max(0.0).sqrt()) + (widen + pad);
        let bounds = Aabb3 {
            min: a.contact.tip.min(b.contact.tip) + bottom.min(top) + (near * d).min(far * d)
                - extent,
            max: a.contact.tip.max(b.contact.tip)
                + bottom.max(top)
                + (near * d).max(far * d)
                + extent,
        };
        let precision = || ContactError::Precision {
            location: segment.point_at(a.s),
        };
        locator
            .bvh
            .triangles_in_aabb(&bounds, &mut self.candidates)
            .map_err(|_| precision())?;
        let mesh = locator.bvh.mesh();
        let phase = phase(a.contact);
        let start_clearance = self.guide.t_max - t0.max(t1);
        let upper = if phase.is_some() {
            remaining.min(start_clearance) - locator.tolerance - pad
        } else {
            -pad
        };
        let lower = (-remaining + locator.tolerance + pad).max(self.guide.t_min - t0.min(t1));
        if phase.is_some() && lower >= 0.0 {
            return Ok(None);
        }
        let directions = [a.s, b.s].map(|s| segment.direction_at(s).get().normalize());
        let d_ends =
            directions.map(|direction| frame.apply_vec(VecIn::new(direction)).into_inner());
        let local_normal = |arc: &SphericalArc| {
            frame
                .apply_vec(VecIn::new(arc.normal()))
                .into_inner()
                .try_normalize()
                .unwrap_or(Vec3::X)
        };
        let rotate_about = local_normal(&segment.axes);
        // A cutter point on the interior of the implicit top cap is an
        // exit from solid material when the relative mesh direction has
        // positive axial component. Its rim uses the adjoining flank's role.
        let (cap_is_exit, cap_is_entry) =
            if matches!(self.guide.projection, GuideProjection::ToolAxis) {
                (true, false)
            } else if angle == 0.0 || direction_angle == 0.0 {
                // Only one vector moves, with nonnegative spherical
                // interpolation weights whose sum is at least one.
                let dots = [
                    a.axis.get().dot(directions[0]),
                    b.axis.get().dot(directions[1]),
                ];
                (
                    dots.into_iter().all(|dot| dot > 1e-14),
                    dots.into_iter().all(|dot| dot < -1e-14),
                )
            } else {
                // Bound dot-product variation from the midpoint by the
                // sum of the two unit vectors' maximum displacements.
                let center = u.dot(d);
                (
                    center - motion - rotation > 1e-14,
                    center + motion + rotation < -1e-14,
                )
            };
        let top_flank_role = locator
            .directional_bands
            .iter()
            .rfind(|band| band.index.is_some())
            .map(|band| band.role);
        let endpoints = [
            Pose {
                tip: Vec3::ZERO,
                direction: d_ends[0],
                rotation: DQuat::from_axis_angle(rotate_about, -angle * 0.5),
            },
            Pose {
                tip: chord_local,
                direction: d_ends[1],
                rotation: DQuat::from_axis_angle(rotate_about, angle * 0.5),
            },
        ];
        let ball_chord = self
            .sphere
            .filter(|_| angle != 0.0 || direction_angle != 0.0)
            .and_then(|(center, radius)| {
                let [start, end] = endpoints.map(|pose| {
                    pose.tip + lower * pose.direction + center * (pose.rotation * Vec3::Z)
                });
                let chord = end - start;
                let direction = chord.try_normalize()?;
                let length = chord.length();
                // The enclosed ball is rotation invariant. Its center's
                // rotational sagitta depends on the center's axial offset,
                // and its lower-travel tip uses the approach sagitta bound.
                let center_error = center.abs() * angle.powi(2) / 8.0;
                let tip_error = approach_error((t0 + lower).abs().max((t1 + lower).abs()));
                let reduced_radius = radius - center_error - tip_error - pad;
                (reduced_radius > 0.0 && length.is_finite()).then_some((
                    start,
                    direction,
                    length,
                    reduced_radius,
                ))
            });
        let sweep = |lo: f64| {
            let max_t = [t0 + lo, t1 + lo, t0 + far, t1 + far]
                .map(f64::abs)
                .into_iter()
                .fold(0.0, f64::max);
            Sweep {
                poses: endpoints,
                lo,
                hi: far,
                margin: orientation + approach_error(max_t) + pad,
            }
        };
        let axial = angle == 0.0
            && direction_angle == 0.0
            && (d_local - Vec3::Z).abs().max_element() <= 8.0 * f64::EPSILON;
        let upper_sweep = sweep(upper);
        let chord_length = chord_local.length();
        let chord_direction = chord_local.try_normalize().unwrap_or(Vec3::X);
        let lower_margin = radius * motion + projection_error + lower.abs() * rotation + pad;
        let tool_local = |p: Vec3| frame.apply_vec(VecIn::new(p - a.contact.tip)).into_inner();
        let lower_path = WitnessPath {
            chord: chord_local,
            d: d_local,
            d_ends,
            rotate_about,
            angle,
            direction_rotation: local_normal(&segment.projection),
            direction_angle,
            t0,
            t1,
        };
        // The supplied witness is strictly inside the full profile at
        // the lower travel parameter. A signed-distance ball certifies
        // an interval around that sample, including internal band seams.
        let mut role_lower = lower;
        let mut have_coverage = false;
        let mut witness_coverage = WitnessCoverage::default();
        let first_sphere = axial && self.sphere.is_some();
        let witnesses = [a, midpoint, b].map(|sample| {
            sample
                .contact
                .triangle
                .and_then(|index| mesh_witness(mesh, sample.contact, index))
                .map(|(point, index)| (tool_local(point), index))
        });
        if phase.is_some() && !first_sphere {
            // Tighten the phase probe towards the chord when possible.
            // Nearby opposite-role exits then need not defeat a certificate
            // whose first hit is strictly above them.
            for fraction in [0.125, 0.5, 1.0] {
                role_lower = lower * fraction;
                witness_coverage =
                    lower_path.witnesses(&locator.offset, witnesses, role_lower, pad);
                if witness_coverage.covers() {
                    have_coverage = true;
                    break;
                }
            }
        }
        let role_sweep = sweep(role_lower);
        self.coverage.clear();
        self.coverage
            .extend_from_slice(witness_coverage.intervals());
        for &i in &self.candidates {
            let Some(points) = mesh.triangle(i) else {
                return Err(precision());
            };
            let local = points.map(&tool_local);
            if local.iter().any(|p| !p.is_finite()) {
                return Err(precision());
            }
            if axial {
                for face in prism(local, chord_local) {
                    if axial_front(locator, face, upper, pad, None).map_err(|()| precision())?
                        || (phase.is_some()
                            && axial_front(locator, face, role_lower, pad, phase)
                                .map_err(|()| precision())?)
                    {
                        return Ok(None);
                    }
                }
            } else {
                for band in &locator.directional_bands {
                    if !upper_sweep.clears(local, band.meridian)
                        || (phase.is_some_and(|role| role != band.role)
                            && match band.index {
                                None if cap_is_exit => false,
                                None if cap_is_entry && top_flank_role == phase => {
                                    !role_sweep.clears_cap_interior(local, band.meridian)
                                }
                                _ => !role_sweep.clears_role(local, band.meridian),
                            })
                    {
                        return Ok(None);
                    }
                }
            }
            if phase.is_none() || have_coverage {
                continue;
            }
            if let Some((start, direction, length, radius)) = ball_chord
                && let Some([lo, hi]) = ball_interval(local.map(|p| p - start), direction, radius)
            {
                have_coverage = record_coverage(&mut self.coverage, length, [lo + pad, hi - pad]);
                if have_coverage {
                    continue;
                }
            }
            let mut covered_candidate = false;
            let mut record = |interval| {
                covered_candidate |= record_coverage(&mut self.coverage, chord_length, interval);
            };
            if let Some((center, radius)) = self.sphere
                && radius > lower_margin
            {
                let sphere_triangle = local.map(|p| p - center * Vec3::Z - lower * d_local);
                if let Some([lo, hi]) =
                    ball_interval(sphere_triangle, chord_direction, radius - lower_margin)
                {
                    record([lo + pad, hi - pad]);
                }
            }
            if self.sphere.is_none() || !axial {
                // The ball fast path may miss a flank or an overlapping
                // cap, so the full union also contributes coverage.
                solid_intervals(
                    local.map(|p| p - lower * d_local),
                    chord_direction,
                    &locator.directional_bands,
                    lower_margin,
                    record,
                );
            }
            have_coverage = covered_candidate;
        }
        if phase.is_some() && !have_coverage && first_sphere {
            // The axial sphere fast path usually suffices. If even the
            // complete-profile witnesses leave a gap, add the other solid
            // slabs too. This second pass avoids casting the flank on every
            // ordinary axial ball contact.
            let coverage = lower_path.witnesses(&locator.offset, witnesses, lower, pad);
            self.coverage.extend_from_slice(coverage.intervals());
            if !covers_range(&mut self.coverage, 1.0) {
                for &i in &self.candidates {
                    let points = mesh.triangle(i).ok_or_else(precision)?;
                    let local = points.map(|p| tool_local(p) - lower * d_local);
                    solid_intervals(
                        local,
                        chord_direction,
                        &locator.directional_bands,
                        lower_margin,
                        |interval| {
                            have_coverage |=
                                record_coverage(&mut self.coverage, chord_length, interval);
                        },
                    );
                    if have_coverage {
                        break;
                    }
                }
            }
        }
        if phase.is_some()
            && !have_coverage
            && !covers_range(&mut self.coverage, 1.0)
            && angle > 0.0
        {
            // One frame for the whole turning interval needs a margin first
            // order in the turn, which can swamp the contact share at a
            // sharp rim no enclosed ball reaches. Re-centre the frame on
            // pieces of the chord, each with its own exact orientation, and
            // use only the cutter's bottom so the turn moves its points
            // least: each piece's margin is that many times smaller.
            let bottom = bands_below(&locator.directional_bands, BOTTOM_COVER_MM);
            let reach = bottom
                .iter()
                .flat_map(|band| band.meridian.rims())
                .map(|rim| chipwise_trig::hypot(rim.r, rim.z.abs()))
                .fold(0.0, f64::max);
            let wanted = 0.5 * lower.abs();
            let pieces = ((reach * motion + lower.abs() * rotation) / wanted)
                .ceil()
                .max(1.0);
            if !bottom.is_empty() && wanted > 0.0 && pieces <= MAX_COVER_PIECES as f64 {
                let pieces = pieces as usize;
                let span = b.s - a.s;
                let piece_length = chord_length / pieces as f64;
                let piece_turn = 2.0 * chipwise_trig::sin(angle / (4.0 * pieces as f64));
                let piece_rotation =
                    2.0 * chipwise_trig::sin(direction_angle / (4.0 * pieces as f64));
                let margin =
                    reach * piece_turn + projection_error + lower.abs() * piece_rotation + pad;
                for piece in 0..pieces {
                    let [from, to] = [piece, piece + 1].map(|end| end as f64 / pieces as f64);
                    let middle = 0.5 * (from + to);
                    let s = a.s + middle * span;
                    let axis = segment.axes.at(segment.fraction(s));
                    let direction = segment.direction_at(s).get().normalize();
                    let start = a.contact.tip + chord * from;
                    let frame = ToolPose { tip: start, axis }.to_tool_frame()?;
                    let local_direction = frame.apply_vec(VecIn::new(direction)).into_inner();
                    let along = frame.apply_vec(VecIn::new(chord)).into_inner();
                    let along = along.try_normalize().unwrap_or(Vec3::X);
                    let offset = piece as f64 * piece_length;
                    for &i in &self.candidates {
                        let points = mesh.triangle(i).ok_or_else(precision)?;
                        let local = points.map(|p| {
                            frame.apply_vec(VecIn::new(p - start)).into_inner()
                                - lower * local_direction
                        });
                        solid_intervals(local, along, &bottom, margin, |[lo, hi]| {
                            let [lo, hi] = [lo.max(0.0), hi.min(piece_length)];
                            if lo < hi {
                                record_coverage(
                                    &mut self.coverage,
                                    chord_length,
                                    [offset + lo, offset + hi],
                                );
                            }
                        });
                    }
                }
            }
        }
        if phase.is_some() && !have_coverage && !covers_range(&mut self.coverage, 1.0) {
            return Ok(None);
        }
        let deviation = if phase.is_some() {
            stage
        } else {
            projection_error
        };
        Ok((deviation <= stage).then_some((deviation, orientation)))
    }
}

fn record_coverage(intervals: &mut Vec<[f64; 2]>, length: f64, [lo, hi]: [f64; 2]) -> bool {
    if lo <= 0.0 && hi >= length {
        return true;
    }
    if hi >= 0.0 && lo <= length && hi >= lo && length > 0.0 {
        intervals.push([lo / length, hi / length]);
    }
    false
}

fn covers_range(intervals: &mut [[f64; 2]], length: f64) -> bool {
    intervals.sort_unstable_by(|a, b| a[0].total_cmp(&b[0]));
    let mut end = f64::NEG_INFINITY;
    for &[lo, hi] in intervals.iter() {
        if lo > end.max(0.0) {
            break;
        }
        end = end.max(hi);
        if end >= length {
            return true;
        }
    }
    false
}

struct WitnessPath {
    chord: Vec3,
    d: Vec3,
    d_ends: [Vec3; 2],
    rotate_about: Vec3,
    angle: f64,
    direction_rotation: Vec3,
    direction_angle: f64,
    t0: f64,
    t1: f64,
}

impl WitnessPath {
    fn pose_at(&self, fraction: f64, lower: f64) -> (Vec3, DQuat) {
        let q = DQuat::from_axis_angle(self.rotate_about, self.angle * (fraction - 0.5));
        let tip = if self.direction_angle != 0.0 {
            let t = self.t0 + fraction * (self.t1 - self.t0);
            let direction = DQuat::from_axis_angle(
                self.direction_rotation,
                self.direction_angle * (fraction - 0.5),
            ) * self.d;
            fraction * self.chord + (t + lower) * direction
                - ((1.0 - fraction) * self.t0 * self.d_ends[0]
                    + fraction * self.t1 * self.d_ends[1])
        } else {
            fraction * self.chord + lower * self.d
        };
        (tip, q)
    }

    fn witnesses(
        &self,
        profile: &Profile,
        samples: [Option<(Point3, u32)>; 3],
        lower: f64,
        pad: f64,
    ) -> WitnessCoverage {
        let mut cover = WitnessCoverage::default();
        // In addition to any fixed witness, interpolate witnesses on the
        // same triangle. Convexity keeps that witness track on the mesh.
        for (lo, hi, first, last) in [
            (0.0, 1.0, 0, 0),
            (0.0, 1.0, 1, 1),
            (0.0, 1.0, 2, 2),
            (0.0, 1.0, 0, 2),
            (0.0, 0.5, 0, 1),
            (0.5, 1.0, 1, 2),
        ] {
            let (Some((p, first_id)), Some((q, last_id))) = (samples[first], samples[last]) else {
                continue;
            };
            if first_id != last_id {
                continue;
            }
            let span = hi - lo;
            let (start, _) = self.pose_at(lo, lower);
            let (end, _) = self.pose_at(hi, lower);
            let a = p - start;
            let b = q - end;
            // The lower tip curve deviates from its own chord by
            // O(angle²); the relative witness curve inherits that bound.
            let acceleration = if self.direction_angle == 0.0 {
                0.0
            } else {
                (self.t0 + lower).abs().max((self.t1 + lower).abs()) * self.direction_angle.powi(2)
                    + 2.0 * (self.t1 - self.t0).abs() * self.direction_angle
            };
            let velocity = (b - a).length() / span
                + acceleration * span * 0.5
                + self.angle * (a.length().max(b.length()) + acceleration * span * span / 8.0);
            for fraction in [0.0, 0.5, 1.0] {
                let f = lo + span * fraction;
                let (tip, rotation) = self.pose_at(f, lower);
                let witness = rotation.conjugate() * (p.lerp(q, fraction) - tip);
                let Ok(distance) =
                    profile.signed_distance(chipwise_trig::hypot(witness.x, witness.y), witness.z)
                else {
                    continue;
                };
                let depth = -distance - pad;
                if depth > 0.0 {
                    let reach = depth / velocity;
                    let range = [(f - reach).max(lo), (f + reach).min(hi)];
                    if range[0] == 0.0 && range[1] == 1.0 {
                        return WitnessCoverage {
                            ranges: [[0.0, 1.0]; 18],
                            length: 1,
                        };
                    }
                    cover.ranges[cover.length] = range;
                    cover.length += 1;
                }
            }
        }
        cover
    }
}

#[derive(Default)]
struct WitnessCoverage {
    ranges: [[f64; 2]; 18],
    length: usize,
}

impl WitnessCoverage {
    fn covers(&mut self) -> bool {
        covers_range(&mut self.ranges[..self.length], 1.0)
    }

    fn intervals(&self) -> &[[f64; 2]] {
        &self.ranges[..self.length]
    }
}

/// Snap the analytic witness onto its source triangle. All interpolated
/// witnesses are then convex combinations of points on the same triangle.
fn mesh_witness(mesh: &TriMesh, contact: Contact, index: u32) -> Option<(Point3, u32)> {
    use super::ContactFeature;
    let vertex = |id: u32| mesh.vertices().get(id as usize).copied();
    let point = match contact.feature {
        ContactFeature::Vertex(id) => vertex(id)?,
        ContactFeature::Edge([i, j]) => {
            let a = vertex(i)?;
            let ab = vertex(j)? - a;
            let norm2 = ab.length_squared();
            let t = if norm2 > 0.0 {
                (contact.cc_point - a).dot(ab) / norm2
            } else {
                0.0
            };
            a + t.clamp(0.0, 1.0) * ab
        }
        ContactFeature::Facet => {
            let [a, b, c] = mesh.triangle(index)?;
            let ab = b - a;
            let ac = c - a;
            let ap = contact.cc_point - a;
            let n = ab.cross(ac);
            let norm2 = n.length_squared();
            if norm2 > 0.0 {
                let v = ap.cross(ac).dot(n) / norm2;
                let w = ab.cross(ap).dot(n) / norm2;
                let weights = [1.0 - v - w, v, w].map(|weight| weight.max(0.0));
                let sum = weights.into_iter().sum::<f64>();
                a + (weights[1] / sum) * ab + (weights[2] / sum) * ac
            } else {
                a
            }
        }
    };
    point.is_finite().then_some((point, index))
}

// The triangle swept opposite the tip chord is a convex prism. Its boundary
// contains the first intersection under translation from infinity.
fn prism([a, b, c]: [Point3; 3], chord: Vec3) -> [[Point3; 3]; 8] {
    let [x, y, z] = [a - chord, b - chord, c - chord];
    [
        [a, b, c],
        [x, y, z],
        [a, b, y],
        [a, y, x],
        [b, c, z],
        [b, z, y],
        [c, a, x],
        [c, x, z],
    ]
}

fn axial_front(
    locator: &Locator<'_>,
    p: [Point3; 3],
    lo: f64,
    eps: f64,
    other_than: Option<SegmentRole>,
) -> Result<bool, ()> {
    let top = p[0].z.max(p[1].z).max(p[2].z);
    let bound = locator.swept_bound;
    if top - bound.z_low < lo - eps
        || !super::triangle::Triangle::bounds_reach(p, bound.r_max + eps)
    {
        return Ok(false);
    }
    let triangle = super::triangle::Triangle::new(p, [0, 1, 2]);
    for piece in &locator.pieces {
        if other_than == Some(piece.role) || top - piece.low.lowest_z() < lo - eps {
            continue;
        }
        if piece
            .low
            .solve(&triangle, &locator.offset, false, locator.tolerance)?
            .is_some_and(|hit| hit.t >= lo - eps)
        {
            return Ok(true);
        }
    }
    if other_than.is_none()
        && top - bound.z_high >= lo - eps
        && let Some(r) = locator.implicit_top_radius
    {
        let mut hit = super::surface::Peak::new();
        triangle.maximize(
            super::surface::Patch::disc(bound.z_high, r),
            locator.tolerance,
            &mut hit,
        )?;
        if hit.top().is_some_and(|hit| hit.t >= lo - eps) {
            return Ok(true);
        }
    }
    Ok(false)
}
