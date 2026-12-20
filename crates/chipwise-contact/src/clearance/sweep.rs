use chipwise_cutter::{Assembly, Profile};
use chipwise_geom::{Aabb3, Curve3, Point3, Unit3, Vec3};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use super::{
    extended,
    pose_query::{
        Certificate, ClearanceOptions, ClearanceReport, GougeReport, GougeTool, Query, evaluate,
        validate_pose,
    },
    scene::ClearanceScene,
    solid::{Prepared, prepare_assembly, prepare_cutting},
    support::{ContactError, ToolPose, invalid},
};

/// Continuous motion in normalized parameter space, with a certified travel bound.
pub trait PoseCurve: Send + Sync {
    /// Pose for a parameter in `[0, 1]`.
    fn pose(&self, s: f64) -> ToolPose;

    /// Upper bound on the path length of any material point over `[s0, s1]`.
    ///
    /// The bound must include translation and rotation (axial roll can be
    /// omitted for these solids of revolution). A bound on just the endpoint
    /// separation or the span's diameter is insufficient.
    fn displacement_bound(&self, s0: f64, s1: f64) -> f64;

    /// If known, the maximum tip-relative radius covered by the bound.
    ///
    /// Custom curves that leave this unspecified guarantee coverage of the
    /// actual tool geometry themselves.
    fn covered_radius(&self) -> Option<f64> {
        None
    }

    /// An exact part-frame tip curve for a fixed tool axis, when available.
    fn fixed_curve(&self) -> Option<(Curve3, Unit3)> {
        None
    }

    /// Conservative bounds on the entire tip motion and its fixed axis, if known.
    fn fixed_axis_bounds(&self) -> Option<(Aabb3, Unit3)> {
        None
    }

    /// Whether the caller no longer needs the move classified. A sweep asks
    /// before each pose and leaves what it has not proved `Unknown`.
    fn abandoned(&self) -> bool {
        false
    }

    /// A copy of this motion that owns everything it reads and gives every
    /// answer of this trait with the same bits, [Self::abandoned] included,
    /// with the bytes the copy keeps. A question asked of the motion can
    /// then be asked again later. `None` for a motion that borrows or
    /// watches state it cannot keep, such as a caller's cancellation.
    fn owned(&self) -> Option<(Box<dyn PoseCurve>, usize)> {
        None
    }
}

impl<T: PoseCurve + ?Sized> PoseCurve for &T {
    fn pose(&self, s: f64) -> ToolPose {
        (**self).pose(s)
    }

    fn displacement_bound(&self, s0: f64, s1: f64) -> f64 {
        (**self).displacement_bound(s0, s1)
    }

    fn covered_radius(&self) -> Option<f64> {
        (**self).covered_radius()
    }

    fn fixed_curve(&self) -> Option<(Curve3, Unit3)> {
        (**self).fixed_curve()
    }

    fn fixed_axis_bounds(&self) -> Option<(Aabb3, Unit3)> {
        (**self).fixed_axis_bounds()
    }

    fn abandoned(&self) -> bool {
        (**self).abandoned()
    }

    fn owned(&self) -> Option<(Box<dyn PoseCurve>, usize)> {
        (**self).owned()
    }
}

/// Part-frame linear tip motion with a great-circle interpolation of the tool axis.
#[derive(Clone, Copy, Debug)]
pub struct LinearMove {
    start: ToolPose,
    end: ToolPose,
    tangent: Vec3,
    angle: f64,
    radius: f64,
    travel: f64,
}

impl LinearMove {
    /// Constructs a move with a displacement bound for the whole assembly.
    pub fn new(start: ToolPose, end: ToolPose, assembly: &Assembly) -> Result<Self, ContactError> {
        Self::with_radius(start, end, radius(assembly.profile()))
    }

    /// Constructs a move bounded for the supplied cutter or assembly profile.
    pub fn for_gouge(
        start: ToolPose,
        end: ToolPose,
        tool: &dyn GougeTool,
    ) -> Result<Self, ContactError> {
        Self::with_radius(start, end, radius(tool.cutting_profile()))
    }

    fn with_radius(start: ToolPose, end: ToolPose, radius: f64) -> Result<Self, ContactError> {
        validate_pose(start, 1.0)?;
        validate_pose(end, 1.0)?;
        let a = start.axis.get().normalize();
        let b = end.axis.get().normalize();
        let cross = a.cross(b);
        let angle = chipwise_trig::atan2(
            chipwise_trig::hypot(chipwise_trig::hypot(cross.x, cross.y), cross.z),
            a.dot(b),
        );
        // Antipodal axes have multiple geodesics. Choose a fixed one.
        let tangent = Unit3::new(cross).map_or_else(
            || start.axis.any_orthonormal_pair().0.get(),
            |normal| normal.get().cross(a).normalize(),
        );
        let travel = start.tip.distance(end.tip) + radius * angle;
        if !travel.is_finite() || !radius.is_finite() {
            return Err(invalid(
                start.tip,
                "Tool travel exceeds the supported coordinate range",
            ));
        }
        Ok(Self {
            start,
            end,
            tangent,
            angle,
            radius,
            travel,
        })
    }
}

impl PoseCurve for LinearMove {
    fn pose(&self, s: f64) -> ToolPose {
        if s <= 0.0 || s.is_nan() {
            return self.start;
        }
        if s >= 1.0 {
            return self.end;
        }
        let (sin, cos) = chipwise_trig::sin_cos(self.angle * s);
        let axis = Unit3::new(self.start.axis.get().normalize() * cos + self.tangent * sin)
            .unwrap_or(self.start.axis);
        ToolPose {
            tip: self.start.tip.lerp(self.end.tip, s),
            axis,
        }
    }

    fn displacement_bound(&self, s0: f64, s1: f64) -> f64 {
        if !s0.is_finite() || !s1.is_finite() {
            return f64::INFINITY;
        }
        let span = (s1.clamp(0.0, 1.0) - s0.clamp(0.0, 1.0)).abs();
        if span == 0.0 || self.travel == 0.0 {
            0.0
        } else {
            self.travel * span + 64.0 * f64::EPSILON * (self.travel + self.radius)
        }
    }

    fn covered_radius(&self) -> Option<f64> {
        Some(self.radius)
    }

    fn fixed_curve(&self) -> Option<(Curve3, Unit3)> {
        (self.start.axis == self.end.axis)
            .then(|| {
                Curve3::line(self.start.tip, self.end.tip)
                    .ok()
                    .map(|curve| (curve, self.start.axis))
            })
            .flatten()
    }

    fn fixed_axis_bounds(&self) -> Option<(Aabb3, Unit3)> {
        (self.start.axis == self.end.axis).then(|| {
            (
                Aabb3::from_points([self.start.tip, self.end.tip]),
                self.start.axis,
            )
        })
    }

    fn owned(&self) -> Option<(Box<dyn PoseCurve>, usize)> {
        Some((Box::new(*self), size_of::<Self>()))
    }
}

/// A sequence of great-circle linear moves with equal parameter widths.
#[derive(Clone, Debug)]
pub struct PolylineMove {
    first: ToolPose,
    segments: Vec<LinearMove>,
    radius: f64,
}

impl PolylineMove {
    /// Constructs a polyline with a displacement bound for the whole assembly.
    pub fn new(poses: &[ToolPose], assembly: &Assembly) -> Result<Self, ContactError> {
        Self::with_radius(poses, radius(assembly.profile()))
    }

    /// Constructs a polyline bounded for the supplied cutter or assembly profile.
    pub fn for_gouge(poses: &[ToolPose], tool: &dyn GougeTool) -> Result<Self, ContactError> {
        Self::with_radius(poses, radius(tool.cutting_profile()))
    }

    fn with_radius(poses: &[ToolPose], radius: f64) -> Result<Self, ContactError> {
        let first = *poses
            .first()
            .ok_or_else(|| invalid(Point3::ZERO, "Supply at least one pose for a polyline"))?;
        validate_pose(first, 1.0)?;
        let segments = poses
            .windows(2)
            .map(|pair| LinearMove::with_radius(pair[0], pair[1], radius))
            .collect::<Result<_, _>>()?;
        Ok(Self {
            first,
            segments,
            radius,
        })
    }
}

impl PoseCurve for PolylineMove {
    fn pose(&self, s: f64) -> ToolPose {
        if self.segments.is_empty() || s <= 0.0 || s.is_nan() {
            return self.first;
        }
        let t = s.min(1.0) * self.segments.len() as f64;
        let segment = (t as usize).min(self.segments.len() - 1);
        self.segments[segment].pose(t - segment as f64)
    }

    fn displacement_bound(&self, s0: f64, s1: f64) -> f64 {
        if !s0.is_finite() || !s1.is_finite() {
            return f64::INFINITY;
        }
        let n = self.segments.len();
        let a = s0.min(s1).clamp(0.0, 1.0) * n as f64;
        let b = s0.max(s1).clamp(0.0, 1.0) * n as f64;
        if a == b {
            return 0.0;
        }
        let first = a.floor() as usize;
        let last = (b.ceil() as usize).min(n);
        let travel: f64 = self.segments[first..last]
            .iter()
            .enumerate()
            .map(|(i, segment)| {
                let start = (first + i) as f64;
                segment.displacement_bound((a - start).max(0.0), (b - start).min(1.0))
            })
            .sum();
        travel + 64.0 * f64::EPSILON * travel * (last - first) as f64
    }

    fn covered_radius(&self) -> Option<f64> {
        Some(self.radius)
    }

    fn owned(&self) -> Option<(Box<dyn PoseCurve>, usize)> {
        let bytes = size_of::<Self>() + self.segments.len() * size_of::<LinearMove>();
        Some((Box::new(self.clone()), bytes))
    }
}

pub(super) fn radius(profile: &Profile) -> f64 {
    profile
        .bounding_cylinders()
        .into_iter()
        .map(|band| chipwise_trig::hypot(band.z_low.abs().max(band.z_high.abs()), band.r_max))
        .fold(0.0, f64::max)
}

/// Limits and target margin for certified sweeps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SweepOptions {
    /// Pose distance accuracy in mm. Sweeps stop at half this interval travel.
    pub tolerance: f64,
    /// Additional margin beyond the pose rules, in mm.
    pub required_margin: f64,
    /// Maximum number of pose evaluations, including endpoints.
    pub max_evaluations: usize,
}

impl SweepOptions {
    pub(super) fn validate(self) -> Result<(), ContactError> {
        if !self.tolerance.is_finite()
            || self.tolerance <= 0.0
            || !self.required_margin.is_finite()
            || self.required_margin < 0.0
        {
            return Err(invalid(
                Point3::ZERO,
                "Supply a positive sweep tolerance and nonnegative finite required margin",
            ));
        }
        Ok(())
    }
}

impl Default for SweepOptions {
    fn default() -> Self {
        Self {
            tolerance: 0.003,
            required_margin: 0.0,
            max_evaluations: 4096,
        }
    }
}

/// Outcome of a swept query.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SweepStatus<R> {
    /// The lower bound proves that the entire move satisfies the requested margin.
    Clear,
    /// A sampled witness proves failure to satisfy the requested margin.
    Violation {
        /// Normalized parameter of the witness.
        s: f64,
        /// Pose report at the witness.
        report: R,
    },
    /// The requested margin could not be certified within the search limits.
    Unknown {
        /// A normalized subinterval that remains unresolved.
        s_range: [f64; 2],
    },
}

/// Outcome and certificate gathered while sweeping a pose query.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SweptReport<R> {
    /// Classification of the move.
    pub status: SweepStatus<R>,
    /// Lower bound over the entire interval, in mm.
    #[serde(with = "extended")]
    pub lower_bound: f64,
    /// Smallest sampled witness margin, in mm.
    #[serde(with = "extended")]
    pub min_sampled: f64,
    /// Number of pose samples charged to the budget, including repeated endpoints.
    pub evaluations: usize,
}

/// Swept collision report, in pose collision-margin units.
pub type SweptClearance = SweptReport<ClearanceReport>;

/// Swept cutting report, in allowance-adjusted gouge margin units plus pose tolerance.
pub type SweptGouge = SweptReport<GougeReport>;

/// Certifies collision clearance along the move using its displacement bound.
pub fn swept_clearance(
    scene: &ClearanceScene<'_>,
    assembly: &Assembly,
    curve: &dyn PoseCurve,
    options: SweepOptions,
) -> Result<SweptClearance, ContactError> {
    let solids = prepare_assembly(assembly)?;
    sweep_collision(scene, &solids, radius(assembly.profile()), curve, options)
}

/// Certifies collision clearance for a parallel batch of moves, in input order.
pub fn swept_clearance_batch<C: PoseCurve>(
    scene: &ClearanceScene<'_>,
    assembly: &Assembly,
    curves: &[C],
    options: SweepOptions,
) -> Vec<Result<SweptClearance, ContactError>> {
    let solids = prepare_assembly(assembly);
    let radius = radius(assembly.profile());
    curves
        .par_iter()
        .map(|curve| {
            sweep_collision(
                scene,
                solids.as_ref().map_err(Clone::clone)?,
                radius,
                curve,
                options,
            )
        })
        .collect()
}

/// [swept_clearance] for callers that use only [SweptReport::status]. A pose
/// stops scanning an obstacle once a witness violates the required margin.
/// The status matches [swept_clearance]; reported margins, witnesses and
/// lower bounds of a violation can be less refined.
pub fn swept_clearance_status(
    scene: &ClearanceScene<'_>,
    assembly: &Assembly,
    curve: &dyn PoseCurve,
    options: SweepOptions,
) -> Result<SweptClearance, ContactError> {
    swept_clearance_status_until(scene, assembly, curve, options, None)
}

/// Like [swept_clearance_status], allowing a mesh sweep to stop during a
/// nearest boundary query. Box proofs do not poll the flag.
pub fn swept_clearance_status_until(
    scene: &ClearanceScene<'_>,
    assembly: &Assembly,
    curve: &dyn PoseCurve,
    options: SweepOptions,
    canceled: Option<&std::sync::atomic::AtomicBool>,
) -> Result<SweptClearance, ContactError> {
    let solids = prepare_assembly(assembly)?;
    sweep_collision_until(
        scene,
        &solids,
        radius(assembly.profile()),
        curve,
        options,
        ClearanceOptions {
            stop_at_margin_witness: true,
            ..ClearanceOptions::default()
        },
        canceled,
    )
}

pub(super) fn sweep_collision(
    scene: &ClearanceScene<'_>,
    solids: &Prepared,
    radius: f64,
    curve: &dyn PoseCurve,
    options: SweepOptions,
) -> Result<SweptClearance, ContactError> {
    sweep_collision_with(
        scene,
        solids,
        radius,
        curve,
        options,
        ClearanceOptions::default(),
    )
}

pub(super) fn sweep_collision_with(
    scene: &ClearanceScene<'_>,
    solids: &Prepared,
    radius: f64,
    curve: &dyn PoseCurve,
    options: SweepOptions,
    query: ClearanceOptions,
) -> Result<SweptClearance, ContactError> {
    sweep_collision_until(scene, solids, radius, curve, options, query, None)
}

fn sweep_collision_until(
    scene: &ClearanceScene<'_>,
    solids: &Prepared,
    radius: f64,
    curve: &dyn PoseCurve,
    options: SweepOptions,
    query: ClearanceOptions,
    canceled: Option<&std::sync::atomic::AtomicBool>,
) -> Result<SweptClearance, ContactError> {
    let classify = |options: SweepOptions| {
        sweep(curve, options, radius, |pose, cartesian| {
            let evaluated = super::pose_query::evaluate_until(
                scene,
                solids,
                pose,
                options.tolerance,
                Query::Collision(query),
                Some(options.required_margin),
                cartesian,
                canceled,
            )?;
            Ok((
                evaluated.clearance.min_margin,
                evaluated.clearance,
                evaluated.certificate,
            ))
        })
    };
    let first = classify(options)?;
    let remaining = options.max_evaluations.saturating_sub(first.evaluations);
    let spare = first.min_sampled - options.required_margin;
    // A short straight move beside a wall can run out of spatial resolution
    // long before it runs out of samples. Use the witnessed gap only to set
    // the next resolution. Only a continuous lower bound can clear the move.
    // A residual within roundoff at the scale of the tool and the margin
    // is not a usable resolution. Keep the original Unknown in that case.
    if matches!(first.status, SweepStatus::Unknown { .. })
        && remaining > first.evaluations
        && spare > arithmetic_pad(first.min_sampled.abs(), radius)
        && spare < options.tolerance
        && matches!(curve.fixed_curve(), Some((Curve3::Line { .. }, _)))
        && !curve.abandoned()
        && !canceled.is_some_and(|stop| stop.load(std::sync::atomic::Ordering::Relaxed))
    {
        let mut refined = classify(SweepOptions {
            tolerance: spare,
            max_evaluations: remaining,
            ..options
        })?;
        refined.evaluations += first.evaluations;
        refined.min_sampled = refined.min_sampled.min(first.min_sampled);
        return Ok(refined);
    }
    Ok(first)
}

/// Certifies cutting clearance against the part throughout a move.
pub fn swept_gouge(
    scene: &ClearanceScene<'_>,
    tool: &dyn GougeTool,
    curve: &dyn PoseCurve,
    options: SweepOptions,
) -> Result<SweptGouge, ContactError> {
    let profile = tool.cutting_profile();
    let solids = prepare_cutting(profile)?;
    sweep_cutting(scene, profile, &solids, radius(profile), curve, options)
}

/// Certifies cutting clearance for several moves in input order, using one prepared tool.
pub fn swept_gouge_batch<C: PoseCurve>(
    scene: &ClearanceScene<'_>,
    tool: &dyn GougeTool,
    curves: &[C],
    options: SweepOptions,
) -> Vec<Result<SweptGouge, ContactError>> {
    let profile = tool.cutting_profile();
    let solids = prepare_cutting(profile);
    let radius = radius(profile);
    curves
        .par_iter()
        .map(|curve| {
            sweep_cutting(
                scene,
                profile,
                solids.as_ref().map_err(Clone::clone)?,
                radius,
                curve,
                options,
            )
        })
        .collect()
}

pub(super) fn sweep_cutting(
    scene: &ClearanceScene<'_>,
    profile: &Profile,
    solids: &Prepared,
    radius: f64,
    curve: &dyn PoseCurve,
    options: SweepOptions,
) -> Result<SweptGouge, ContactError> {
    if let Some(report) = authorized_sweep(scene, solids, curve, options) {
        return Ok(report);
    }
    if let Some(report) =
        super::axial_gouge::certify(scene, profile, solids, curve, options, radius)
    {
        return Ok(report);
    }
    sweep(curve, options, radius, |pose, cartesian| {
        let evaluated = evaluate(
            scene,
            solids,
            pose,
            options.tolerance,
            Query::Gouge,
            Some(options.required_margin),
            cartesian,
        )?;
        Ok((
            evaluated.gouge.min_distance + options.tolerance,
            evaluated.gouge,
            evaluated.certificate,
        ))
    })
}

fn authorized_sweep(
    scene: &ClearanceScene<'_>,
    tool: &Prepared,
    path: &dyn PoseCurve,
    options: SweepOptions,
) -> Option<SweptGouge> {
    if scene.authorized_removal.cells().next().is_none()
        || scene.authorized_removal.has_cylinders()
        || options.validate().is_err()
    {
        return None;
    }
    let (curve, axis) = path.fixed_curve()?;
    let chord = (options.tolerance / 20.0).min(0.005);
    let count = curve.segments_for_chord_error(chord);
    if count == 0 || count >= options.max_evaluations {
        return None;
    }
    let points = curve.flatten(chord);
    if points.len() < 2 || points.len() > options.max_evaluations {
        return None;
    }
    // Prove the entire untranslated assembly part by part against the
    // original design. Clearance here applies only to cutting solids.
    let margin = scene
        .obstacles
        .iter()
        .filter(|obstacle| obstacle.kind == super::scene::ObstacleKind::Part)
        .map(|obstacle| obstacle.allowance)
        .fold(0.0, f64::max);
    let reserve = chord + options.required_margin + margin;
    let remaining = points.len() - 1;
    for (i, endpoints) in points.windows(2).enumerate() {
        let from = ToolPose {
            tip: endpoints[0],
            axis,
        };
        if scene
            .obstacles
            .iter()
            .filter(|obstacle| obstacle.kind == super::scene::ObstacleKind::Part)
            .any(|obstacle| {
                tool.cutting.iter().any(|solid| {
                    !super::removal::chord_clear(
                        obstacle.source.as_ref(),
                        &scene.authorized_removal,
                        solid,
                        from,
                        endpoints[1],
                        reserve,
                    )
                })
            })
        {
            return Some(SweptReport {
                status: SweepStatus::Unknown {
                    s_range: [
                        i as f64 / remaining as f64,
                        (i + 1) as f64 / remaining as f64,
                    ],
                },
                lower_bound: f64::NEG_INFINITY,
                min_sampled: f64::INFINITY,
                evaluations: i + 1,
            });
        }
    }
    Some(SweptReport {
        status: SweepStatus::Clear,
        lower_bound: options.tolerance + options.required_margin,
        min_sampled: f64::INFINITY,
        evaluations: remaining,
    })
}

pub(super) fn two_sided(a: f64, b: f64, travel: f64) -> f64 {
    // Each one-sided bound is also valid and can be tighter when a pose
    // supplied a loose lower bound. Midpoint avoids overflow in a + b.
    let one_sided = (a - travel).max(b - travel);
    let bound = if a == f64::NEG_INFINITY || b == f64::NEG_INFINITY {
        one_sided
    } else {
        (a.midpoint(b) - travel / 2.0).max(one_sided)
    };
    if bound.is_finite() {
        bound - arithmetic_pad(a.abs().max(b.abs()).min(f64::MAX), travel)
    } else {
        bound
    }
}

fn arithmetic_pad(distance: f64, scale: f64) -> f64 {
    (16.0 * f64::EPSILON) * distance.max(scale)
}

fn one_endpoint_lower(certificate: &Certificate, travel: f64) -> f64 {
    let distance = certificate.continuous_lower;
    let mut lower = distance - travel;
    if distance.is_finite() {
        lower -= arithmetic_pad(distance.abs(), travel);
    }
    for probe in &certificate.open_probes {
        if probe.outside_radius > travel || (travel == 0.0 && !probe.inside) {
            continue;
        }
        let upper = probe.unsigned + travel + arithmetic_pad(probe.unsigned, travel);
        lower = lower.min(-upper - probe.threshold);
    }
    lower
}

pub(super) fn interval_lower(a: &Certificate, b: &Certificate, travel: f64) -> f64 {
    occupancy_lower(
        a,
        b,
        travel,
        two_sided(a.continuous_lower, b.continuous_lower, travel),
    )
}

pub(super) fn interval_legacy_range(
    a: &Certificate,
    b: &Certificate,
    travel: f64,
    lower: f64,
) -> [f64; 2] {
    if a.legacy_lower_range == [a.continuous_lower; 2]
        && b.legacy_lower_range == [b.continuous_lower; 2]
    {
        return [lower; 2];
    }
    [0, 1].map(|i| {
        occupancy_lower(
            a,
            b,
            travel,
            two_sided(a.legacy_lower_range[i], b.legacy_lower_range[i], travel),
        )
    })
}

fn occupancy_lower(a: &Certificate, b: &Certificate, travel: f64, mut lower: f64) -> f64 {
    if a.open_probes.len() != b.open_probes.len() {
        return f64::NEG_INFINITY;
    }
    for (a, b) in a.open_probes.iter().zip(&b.open_probes) {
        let reach = a.outside_radius + b.outside_radius;
        if (travel == 0.0 && !a.inside && !b.inside)
            || reach - arithmetic_pad(reach, travel) > travel
        {
            continue;
        }
        // The probe can lie in material somewhere in this interval. Use
        // minus the largest possible unsigned distance to the mesh (a
        // continuous function even if the winding classification jumps).
        let unsigned_upper = a.unsigned.midpoint(b.unsigned)
            + travel / 2.0
            + arithmetic_pad(a.unsigned.max(b.unsigned), travel);
        lower = lower.min(-unsigned_upper - a.threshold);
    }
    lower
}

struct Sample {
    s: f64,
    certificate: Certificate,
}

struct Interval {
    start: usize,
    end: usize,
    lower: f64,
    legacy_lower_range: [f64; 2],
    travel: f64,
}

fn interval(
    curve: &dyn PoseCurve,
    samples: &[Sample],
    start: usize,
    end: usize,
) -> Result<Interval, ContactError> {
    let a = &samples[start];
    let b = &samples[end];
    let travel = travel_bound(curve, a.s, b.s)?;
    let lower = interval_lower(&a.certificate, &b.certificate, travel);
    Ok(Interval {
        start,
        end,
        lower,
        legacy_lower_range: interval_legacy_range(&a.certificate, &b.certificate, travel, lower),
        travel,
    })
}

fn travel_bound(curve: &dyn PoseCurve, start: f64, end: f64) -> Result<f64, ContactError> {
    let travel = curve.displacement_bound(start, end);
    if !travel.is_finite() || travel < 0.0 {
        return Err(invalid(
            curve.pose(start).tip,
            "A move supplied a non-finite or negative travel bound",
        ));
    }
    Ok(travel)
}

pub(super) fn sweep<R>(
    curve: &dyn PoseCurve,
    options: SweepOptions,
    radius: f64,
    mut sample: impl FnMut(ToolPose, bool) -> Result<(f64, R, Certificate), ContactError>,
) -> Result<SweptReport<R>, ContactError> {
    options.validate()?;
    if curve
        .covered_radius()
        .is_some_and(|covered| !covered.is_finite() || covered < radius)
    {
        return Err(invalid(
            Point3::ZERO,
            "The move bound does not cover the tool's full radius about its tip",
        ));
    }
    if super::threshold::enabled()
        && let Some(report) = sweep_impl(curve, options, |pose| sample(pose, true), true)?
    {
        return Ok(report);
    }
    // An interval whose decision depends on the tighter Cartesian
    // distance must use the original distance refinement, including its
    // finite search budget.
    sweep_impl(curve, options, |pose| sample(pose, false), false)
        .map(|report| report.expect("the original sweep always returns its classification"))
}

fn sweep_impl<R>(
    curve: &dyn PoseCurve,
    options: SweepOptions,
    mut sample: impl FnMut(ToolPose) -> Result<(f64, R, Certificate), ContactError>,
    check_legacy: bool,
) -> Result<Option<SweptReport<R>>, ContactError> {
    let mut samples: Vec<Sample> = Vec::new();
    let mut first_pose = None;
    let mut min_sampled = f64::INFINITY;
    let mut initial_lower = f64::NEG_INFINITY;
    for s in [0.0, 1.0] {
        if samples.len() == options.max_evaluations || curve.abandoned() {
            return Ok(Some(SweptReport {
                status: SweepStatus::Unknown {
                    s_range: [0.0, 1.0],
                },
                lower_bound: initial_lower,
                min_sampled,
                evaluations: samples.len(),
            }));
        }
        let pose = curve.pose(s);
        // On this fixed snapshot the first certificate still applies at
        // an identical pose. A violation would already have returned.
        // Keep both parameter samples and the full travel bound, even
        // for a path returning to its start.
        let key = (
            pose.tip.to_array().map(f64::to_bits),
            pose.axis.get().to_array().map(f64::to_bits),
        );
        if first_pose == Some(key) {
            samples.push(Sample {
                s,
                certificate: samples[0].certificate.clone(),
            });
            continue;
        }
        first_pose = Some(key);
        let (upper, report, certificate) = sample(pose)?;
        min_sampled = min_sampled.min(upper);
        if s == 0.0 {
            initial_lower = one_endpoint_lower(&certificate, travel_bound(curve, 0.0, 1.0)?);
        }
        samples.push(Sample { s, certificate });
        if upper < options.required_margin {
            let lower = if samples.len() == 2 {
                interval(curve, &samples, 0, 1)?.lower
            } else {
                initial_lower
            };
            return Ok(Some(SweptReport {
                status: SweepStatus::Violation { s, report },
                lower_bound: lower,
                min_sampled,
                evaluations: samples.len(),
            }));
        }
    }
    let mut pending = vec![interval(curve, &samples, 0, 1)?];
    let mut finished = f64::INFINITY;
    let mut unresolved = None;
    while let Some(current) = pending.pop() {
        let [a, b] = [samples[current.start].s, samples[current.end].s];
        let mid = a.midpoint(b);
        let clear = current.lower >= options.required_margin;
        if check_legacy
            && current
                .legacy_lower_range
                .iter()
                .any(|&lower| (lower >= options.required_margin) != clear)
        {
            return Ok(None);
        }
        if clear {
            finished = finished.min(current.lower);
        } else if current.travel <= options.tolerance / 2.0
            || mid <= a
            || mid >= b
            || samples.len() >= options.max_evaluations
            || curve.abandoned()
        {
            unresolved.get_or_insert([a, b]);
            finished = finished.min(current.lower);
        } else {
            let (upper, report, certificate) = sample(curve.pose(mid))?;
            min_sampled = min_sampled.min(upper);
            let index = samples.len();
            samples.push(Sample {
                s: mid,
                certificate,
            });
            let mut right = interval(curve, &samples, index, current.end)?;
            let mut left = interval(curve, &samples, current.start, index)?;
            for next in [&mut left, &mut right] {
                next.lower = next.lower.max(current.lower);
                for (bound, parent) in next
                    .legacy_lower_range
                    .iter_mut()
                    .zip(current.legacy_lower_range)
                {
                    *bound = bound.max(parent);
                }
            }
            pending.push(right);
            pending.push(left);
            if upper < options.required_margin {
                let lower_bound = pending
                    .iter()
                    .fold(finished, |min, interval| min.min(interval.lower));
                return Ok(Some(SweptReport {
                    status: SweepStatus::Violation { s: mid, report },
                    lower_bound,
                    min_sampled,
                    evaluations: samples.len(),
                }));
            }
        }
    }
    Ok(Some(SweptReport {
        status: unresolved.map_or(SweepStatus::Clear, |s_range| SweepStatus::Unknown {
            s_range,
        }),
        lower_bound: finished,
        min_sampled,
        evaluations: samples.len(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn classify(poses: &[ToolPose], budget: usize) -> (SweptReport<()>, usize) {
        let path = PolylineMove::with_radius(poses, 1.0).unwrap();
        let options = SweepOptions {
            max_evaluations: budget,
            ..SweepOptions::default()
        };
        let mut calls = 0;
        let result = sweep_impl(
            &path,
            options,
            |pose| {
                calls += 1;
                let margin = 0.5 - pose.tip.x;
                Ok((
                    margin,
                    (),
                    Certificate {
                        continuous_lower: margin,
                        legacy_lower_range: [margin; 2],
                        open_probes: Vec::new(),
                    },
                ))
            },
            false,
        )
        .unwrap()
        .unwrap();
        (result, calls)
    }

    const START: ToolPose = ToolPose {
        tip: Point3::ZERO,
        axis: Unit3::Z,
    };

    #[test]
    fn repeated_pose_still_consumes_both_endpoint_samples() {
        let (report, calls) = classify(&[START, START], 2);
        assert!(matches!(report.status, SweepStatus::Clear));
        assert_eq!((report.evaluations, calls), (2, 1));
        let (limited, calls) = classify(&[START, START], 1);
        assert!(matches!(limited.status, SweepStatus::Unknown { .. }));
        assert_eq!((limited.evaluations, calls), (1, 1));
    }

    #[test]
    fn returning_to_start_does_not_certify_the_interior() {
        let middle = ToolPose {
            tip: Point3::X,
            ..START
        };
        let path = [START, middle, START];
        let (limited, calls) = classify(&path, 2);
        assert!(matches!(limited.status, SweepStatus::Unknown { .. }));
        assert_eq!((limited.evaluations, calls), (2, 1));
        let (report, calls) = classify(&path, 3);
        assert!(matches!(
            report.status,
            SweepStatus::Violation { s: 0.5, .. }
        ));
        assert_eq!((report.evaluations, calls), (3, 2));
    }

    #[test]
    fn endpoint_identity_includes_axis_and_signed_zero() {
        for end in [
            ToolPose {
                axis: Unit3::X,
                ..START
            },
            ToolPose {
                tip: Point3::new(-0.0, 0.0, 0.0),
                ..START
            },
            ToolPose {
                tip: Point3::X * f64::EPSILON,
                ..START
            },
        ] {
            assert_eq!(classify(&[START, end], 2).1, 2);
        }
    }

    #[test]
    fn repeated_endpoint_preserves_open_probes_and_rechecks_on_fallback() {
        let path = LinearMove::with_radius(START, START, 1.0).unwrap();
        for inside in [false, true] {
            let mut passes = Vec::new();
            let report = sweep(&path, SweepOptions::default(), 1.0, |_, cartesian| {
                passes.push(cartesian);
                // The fast pass cannot certify the legacy lower bound.
                // The fallback must evaluate the open probe independently.
                let open_probes = if cartesian {
                    Vec::new()
                } else {
                    vec![super::super::narrow::OpenProbe {
                        inside,
                        outside_radius: 0.0,
                        unsigned: 0.25,
                        threshold: 0.0,
                    }]
                };
                Ok((
                    1.0,
                    (),
                    Certificate {
                        continuous_lower: 1.0,
                        legacy_lower_range: [-0.5, 1.0],
                        open_probes,
                    },
                ))
            })
            .unwrap();
            assert_eq!(passes, [true, false]);
            assert_eq!(report.evaluations, 2);
            if inside {
                assert!(matches!(report.status, SweepStatus::Unknown { .. }));
            } else {
                assert!(matches!(report.status, SweepStatus::Clear));
            }
        }
    }
}
