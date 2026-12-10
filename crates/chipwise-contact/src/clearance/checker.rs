use std::sync::OnceLock;

use chipwise_cutter::{Assembly, Profile};
use chipwise_geom::{Point3, Unit3};
use rayon::prelude::*;

use super::{
    pose_query::{
        Certificate, ClearanceOptions, PoseReport, Query, evaluate, query, validate_pose,
    },
    scene::{ClearanceScene, DistanceSource},
    solid::{
        MAX_COORDINATE, PlacedTool, Prepared, prepare_assembly, prepare_cutting, radial_scale,
    },
    support::{ContactError, ToolPose},
    sweep::{
        PoseCurve, SweepOptions, SweepStatus, SweptClearance, SweptGouge, interval_legacy_range,
        interval_lower, radius, sweep, sweep_collision, sweep_collision_with, sweep_cutting,
        two_sided,
    },
    threshold,
};

/// Reusable, thread-safe clearance facade for kinematics and motion planning.
pub struct ClearanceChecker<'scene> {
    scene: &'scene ClearanceScene<'scene>,
    solids: Prepared,
    profile: Profile,
    gouge_solids: OnceLock<Result<Prepared, ContactError>>,
    radius: f64,
    options: SweepOptions,
}

impl<'scene> ClearanceChecker<'scene> {
    /// Prepares an assembly for repeated pose and move queries.
    pub fn new(
        scene: &'scene ClearanceScene<'scene>,
        assembly: &Assembly,
        options: SweepOptions,
    ) -> Result<Self, ContactError> {
        options.validate()?;
        Ok(Self {
            scene,
            solids: prepare_assembly(assembly)?,
            profile: assembly.profile().clone(),
            gouge_solids: OnceLock::new(),
            radius: radius(assembly.profile()),
            options,
        })
    }

    /// A certificate for fixed-axis moves with the tip at `height` along
    /// `axis`. `None` when the scene does not support one.
    pub fn level_certificate(
        &self,
        axis: Unit3,
        height: f64,
    ) -> Option<super::LevelCertificate<'scene>> {
        super::LevelCertificate::build(self.scene, &self.solids, self.options, axis, height)
    }

    /// Runs the swept collision report using the prepared assembly.
    pub fn swept_clearance(
        &self,
        curve: &dyn PoseCurve,
        options: SweepOptions,
    ) -> Result<SweptClearance, ContactError> {
        sweep_collision(self.scene, &self.solids, self.radius, curve, options)
    }

    /// [Self::swept_clearance] for callers that use only
    /// [super::SweptReport::status], as [super::swept_clearance_status]: a
    /// pose stops scanning an obstacle once a witness violates the required
    /// margin. The status is the same; the margins, witness and lower bound
    /// reported for a violation can be less refined.
    pub fn swept_clearance_status(
        &self,
        curve: &dyn PoseCurve,
        options: SweepOptions,
    ) -> Result<SweptClearance, ContactError> {
        sweep_collision_with(
            self.scene,
            &self.solids,
            self.radius,
            curve,
            options,
            ClearanceOptions {
                stop_at_margin_witness: true,
                ..ClearanceOptions::default()
            },
        )
    }

    /// Runs the swept gouge report, preparing the cutting profile on first use.
    pub fn swept_gouge(
        &self,
        curve: &dyn PoseCurve,
        options: SweepOptions,
    ) -> Result<SweptGouge, ContactError> {
        // The standalone gouge report attributes surfaces to the cutter.
        // Keep its preparation independent of the component-tagged assembly.
        let solids = self
            .gouge_solids
            .get_or_init(|| prepare_cutting(&self.profile))
            .as_ref()
            .map_err(Clone::clone)?;
        sweep_cutting(
            self.scene,
            &self.profile,
            solids,
            self.radius,
            curve,
            options,
        )
    }

    /// Conservative pose margin including both gouge and collision.
    ///
    /// A negative value means the pose failed certification. Invalid inputs
    /// map to negative infinity. Use [Self::pose_report] for diagnostics.
    pub fn pose_margin(&self, tip: Point3, axis: Unit3) -> f64 {
        self.pose_report(tip, axis)
            .map_or(f64::NEG_INFINITY, |report| {
                report
                    .clearance
                    .lower_bound
                    .min(report.gouge.lower_bound + self.options.tolerance)
            })
    }

    /// Certifies a straight translation by separating enclosing boxes. False
    /// leaves the clearance unresolved. Use the narrow phase for those moves.
    pub fn translation_is_clear(&self, from: Point3, to: Point3, axis: Unit3) -> bool {
        threshold::enabled()
            && threshold::translation_clear(self.scene, &self.solids, from, to, axis, self.options)
    }

    /// Certifies collision clearance and permitted gouge at a pose.
    pub fn pose_clear(&self, tip: Point3, axis: Unit3) -> bool {
        if !threshold::enabled() || self.scene.authorized_removal().has_cylinders() {
            return self.pose_margin(tip, axis) >= 0.0;
        }
        threshold::pose_clear(
            self.scene,
            &self.solids,
            ToolPose { tip, axis },
            self.options.tolerance,
        )
        .unwrap_or(false)
    }

    /// Looks for a boundary point that violates the collision or gouge
    /// threshold at this pose. A miss leaves clearance unresolved.
    pub fn sampled_violation(&self, pose: ToolPose) -> bool {
        self.sampled_violation_within(pose, self.options.tolerance, false)
    }

    /// Whether a boundary point proves that [Self::pose_report] at this pose
    /// reports a collision, or a gouge lower bound below `-gouge_tolerance`.
    ///
    /// A hit is a point of an obstacle's boundary closer to the tool than
    /// the rule allows, so the certified lower bounds of the report cannot
    /// be above it. A miss proves nothing: the report still has to be read.
    /// Where removal is authorized the report can certify a pose that such a
    /// point would rule out, so this always misses there.
    ///
    /// A search over many blocked poses can ask this first. The report on a
    /// tool buried in an obstacle resolves its depth, which costs far more.
    /// It looks from more points of the tool than [Self::sampled_violation]:
    /// the middle and the sides of every band of its profile, so that a
    /// holder resting on a wall beside a clear cutter is found.
    pub fn proves_blocked(&self, pose: ToolPose, gouge_tolerance: f64) -> bool {
        self.scene.authorized_removal.is_empty()
            && gouge_tolerance.is_finite()
            && gouge_tolerance >= 0.0
            && self.sampled_violation_within(pose, gouge_tolerance, true)
    }

    /// Look for an obstacle boundary point nearer the tool than its rule
    /// allows, from the probe and the low end of each solid, and with
    /// `bands` from the middle and four sides of each band of its profile.
    fn sampled_violation_within(&self, pose: ToolPose, gouge_tolerance: f64, bands: bool) -> bool {
        if validate_pose(pose, self.options.tolerance).is_err() {
            return false;
        }
        let placed = PlacedTool::new(pose);
        self.scene.obstacles.iter().any(|obstacle| {
            let Some(bounds) = obstacle.source.bounds() else {
                return false;
            };
            Query::All
                .solids(&self.solids, obstacle.kind)
                .into_iter()
                .any(|(solids, gouge)| {
                    if gouge && !self.scene.authorized_removal.is_empty() {
                        return false;
                    }
                    let limit = if gouge {
                        obstacle.allowance - gouge_tolerance
                    } else {
                        obstacle.required_clearance
                    };
                    solids.iter().any(|solid| {
                        let tool = placed.bounds(solid);
                        if !tool.expanded(limit.max(0.0)).intersects(&bounds) {
                            return false;
                        }
                        let band_points = solid
                            .cylinders
                            .iter()
                            .filter(|band| bands && band.z_low < band.z_high)
                            .flat_map(|band| {
                                let center = Point3::Z * band.z_low.midpoint(band.z_high);
                                let reach = 0.75 * band.r_max;
                                [Point3::ZERO, Point3::X, -Point3::X, Point3::Y, -Point3::Y]
                                    .map(|direction| center + direction * reach)
                            });
                        [solid.probe, Point3::Z * solid.z_low]
                            .into_iter()
                            .chain(band_points)
                            .any(|local| {
                                let point = placed.part(local);
                                let Some(hit) = obstacle.source.nearest_boundary(point) else {
                                    return false;
                                };
                                let scale = hit.point.abs().max(point.abs()).max_element();
                                scale <= MAX_COORDINATE / 2.0
                                    && solid.distance(placed.local(hit.point), true).0
                                        < limit - 4.0 * solid.roundoff(scale)
                            })
                    })
                })
        })
    }

    /// Looks for occupied points inside the stock sweep’s required tool clearance.
    ///
    /// The occupancy query must use the same fixed stock snapshot as the
    /// sweep. During cutting, only probes in the non-cutting body count.
    pub fn sampled_stock_violation(
        &self,
        pose: ToolPose,
        cutting: bool,
        margin: f64,
        mut occupied: impl FnMut(Point3) -> bool,
    ) -> bool {
        if validate_pose(pose, self.options.tolerance).is_err() {
            return false;
        }
        let placed = PlacedTool::new(pose);
        let solids = if cutting {
            &self.solids.non_cutting
        } else {
            &self.solids.full
        };
        solids.iter().any(|solid| {
            if solid.z_low >= solid.z_high {
                return false;
            }
            // A connected assembly's midpoint can sit high in the shank
            // while the tip is buried. Probe the axial profile bands too.
            let band_centers = solid
                .cylinders
                .iter()
                .filter(|band| band.z_low < band.z_high)
                .map(|band| Point3::Z * band.z_low.midpoint(band.z_high))
                .filter(|point| *point != solid.probe);
            let band_sides = solid
                .cylinders
                .iter()
                .filter(|band| band.z_low < band.z_high)
                .flat_map(|band| {
                    let center = Point3::Z * band.z_low.midpoint(band.z_high);
                    let radius = band.r_max + 0.5 * margin;
                    [Point3::X, -Point3::X, Point3::Y, -Point3::Y]
                        .into_iter()
                        .flat_map(move |direction| {
                            [
                                center + direction * (0.75 * band.r_max),
                                center + direction * radius,
                            ]
                        })
                });
            std::iter::once(solid.probe)
                .chain(band_centers)
                .chain([Point3::Z * (solid.z_low - 0.5 * margin)])
                .chain(band_sides)
                .any(|probe| {
                    let point = placed.part(probe);
                    let scale = point.abs().max(pose.tip.abs()).max_element();
                    // Require strict tool interior even if occupancy
                    // includes points on the stock boundary.
                    scale <= MAX_COORDINATE / 2.0
                        && solid.distance(placed.local(point), true).0
                            < margin - 4.0 * solid.roundoff(scale)
                        && occupied(point)
                })
        })
    }

    /// Check the winding classification of all open-source burial probes
    /// through a fixed-axis translation within `travel` of this tip.
    ///
    /// This complements a separate continuous boundary clearance proof,
    /// for example on a projected tool envelope. It does not check
    /// distances from the assembly to the obstacle boundary.
    pub fn open_probes_clear(&self, tip: Point3, axis: Unit3, travel: f64) -> bool {
        if !valid_probe_request(tip, travel) {
            return false;
        }
        let placed = PlacedTool::new(ToolPose { tip, axis });
        self.open_probes().all(|(source, probe)| {
            exterior_probe_radius(source, placed.part(probe), travel).is_some()
        })
    }

    /// Check successive fixed-axis translations against this scene and
    /// assembly. Each probe can reuse its own exterior ball when it
    /// contains all the requested travel.
    pub fn open_probe_checker(&self, axis: Unit3) -> impl FnMut(Point3, f64) -> bool + '_ {
        let at_origin = PlacedTool::new(ToolPose {
            tip: Point3::ZERO,
            axis,
        });
        let mut probes: Vec<_> = self
            .open_probes()
            .map(|(source, probe)| (source, at_origin.part(probe), None::<(Point3, f64)>))
            .collect();
        move |tip, travel| {
            if !valid_probe_request(tip, travel) {
                return false;
            }
            probes.iter_mut().all(|(source, offset, anchor)| {
                let centre = *offset + tip;
                if let Some((previous, radius)) = *anchor {
                    let reach = previous.distance(centre) + travel;
                    let scale = previous.abs().max(centre.abs()).max_element();
                    let guard = 64.0 * f64::EPSILON * (1.0 + scale + reach);
                    let extent = reach + guard;
                    if extent.is_finite() && extent <= radius {
                        return true;
                    }
                }
                let Some(radius) = exterior_probe_radius(*source, centre, travel) else {
                    return false;
                };
                *anchor = Some((centre, radius));
                true
            })
        }
    }

    fn open_probes(&self) -> impl Iterator<Item = (&dyn DistanceSource, Point3)> {
        self.scene
            .obstacles
            .iter()
            .filter(|obstacle| {
                !obstacle.source.signed_distance_is_lipschitz()
                    && obstacle.source.bounds().is_some()
            })
            .flat_map(|obstacle| {
                Query::All
                    .solids(&self.solids, obstacle.kind)
                    .into_iter()
                    .flat_map(|(solids, _)| solids)
                    .map(move |solid| (obstacle.source.as_ref(), solid.probe))
            })
    }

    /// Detailed gouge and collision reports at the same pose.
    pub fn pose_report(&self, tip: Point3, axis: Unit3) -> Result<PoseReport, ContactError> {
        self.report(ToolPose { tip, axis })
    }

    /// Detailed gouge and collision reports for prepared poses, in input order.
    pub fn pose_report_batch(&self, poses: &[ToolPose]) -> Vec<Result<PoseReport, ContactError>> {
        poses.par_iter().map(|&pose| self.report(pose)).collect()
    }

    fn report(&self, pose: ToolPose) -> Result<PoseReport, ContactError> {
        query(
            self.scene,
            &self.solids,
            pose,
            self.options.tolerance,
            Query::All,
        )
        .map(|evaluated| evaluated.report())
    }

    /// Certify clearance from the bounds of an entire fixed-axis motion.
    /// Inconclusive bounds leave the regular swept checks to the caller.
    pub fn sweep_bounds_clear(&self, curve: &dyn PoseCurve, gouge_tolerance: f64) -> bool {
        let Some((tip, axis)) = curve.fixed_axis_bounds() else {
            return false;
        };
        if !tip.min.is_finite()
            || !tip.max.is_finite()
            || tip.min.cmpgt(tip.max).any()
            || tip.min.abs().max(tip.max.abs()).max_element() > MAX_COORDINATE
            || !gouge_tolerance.is_finite()
            || gouge_tolerance < 0.0
        {
            return false;
        }
        let axis = axis.get().normalize();
        let radial = radial_scale(axis);
        self.scene.obstacles.iter().all(|obstacle| {
            let Some(body) = obstacle.source.bounds() else {
                return true;
            };
            if !body.min.is_finite() || !body.max.is_finite() || body.min.cmpgt(body.max).any() {
                return false;
            }
            Query::All
                .solids(&self.solids, obstacle.kind)
                .into_iter()
                .all(|(solids, cutting)| {
                    let clearance = if cutting {
                        obstacle.allowance - gouge_tolerance
                    } else {
                        obstacle.required_clearance
                    };
                    solids
                        .iter()
                        .flat_map(|solid| &solid.cylinders)
                        .all(|band| {
                            let a = axis * band.z_low;
                            let b = axis * band.z_high;
                            let r = radial * band.r_max;
                            let min = tip.min + a.min(b) - r;
                            let max = tip.max + a.max(b) + r;
                            let scale = tip
                                .min
                                .abs()
                                .max(tip.max.abs())
                                .max(body.min.abs())
                                .max(body.max.abs())
                                .max_element()
                                + band.z_low.abs().max(band.z_high.abs())
                                + band.r_max;
                            let separation = (min - body.max).max(body.min - max).max_element();
                            // Each separating plane also bounds permitted penetration.
                            separation
                                > clearance
                                    + self.options.required_margin
                                    + 128.0 * f64::EPSILON * scale
                        })
                })
        })
    }

    /// Conservative margin for the entire motion, less the requested extra margin.
    ///
    /// Invalid or unresolved moves have a negative result.
    pub fn move_margin(&self, curve: &dyn PoseCurve) -> f64 {
        let result = sweep(curve, self.options, self.radius, |pose, cartesian| {
            let evaluated = evaluate(
                self.scene,
                &self.solids,
                pose,
                self.options.tolerance,
                Query::All,
                Some(self.options.required_margin),
                cartesian,
            )?;
            let upper = evaluated
                .clearance
                .min_margin
                .min(evaluated.gouge.min_distance + self.options.tolerance);
            Ok((upper, (), evaluated.certificate))
        });
        result.map_or(f64::NEG_INFINITY, |report| match report.status {
            SweepStatus::Clear => report.lower_bound - self.options.required_margin,
            _ => (report.lower_bound - self.options.required_margin).min(-f64::MIN_POSITIVE),
        })
    }

    /// Certifies the requested additional margin throughout a move.
    ///
    /// Invalid and unresolved moves fail certification.
    pub fn move_clear(&self, curve: &dyn PoseCurve) -> bool {
        self.move_clear_with(curve, |pose| self.pose_lower(pose))
    }

    /// Certifies successive moves with the same scene and assembly, retaining
    /// the previous endpoint's lower bound for an exactly matching pose.
    pub fn move_clear_checker(&self) -> impl FnMut(&dyn PoseCurve) -> bool + '_ {
        let mut previous = None;
        move |curve| {
            self.move_clear_with(curve, |pose| {
                if let Some((prior, lower)) = previous
                    && pose == prior
                {
                    return lower;
                }
                let lower = self.pose_lower(pose);
                previous = Some((pose, lower));
                lower
            })
        }
    }

    /// Certifies a move from conservative margins at its two end poses and
    /// its travel alone, with no sweep. False leaves the move unresolved: a
    /// caller that needs a verdict or a witness then runs the swept reports.
    pub fn move_clear_from_ends(&self, curve: &dyn PoseCurve) -> bool {
        self.ends_clear(curve, |pose| self.pose_lower(pose))
    }

    fn ends_clear(
        &self,
        curve: &dyn PoseCurve,
        mut pose_lower: impl FnMut(ToolPose) -> f64,
    ) -> bool {
        if threshold::enabled()
            && self.options.max_evaluations >= 2
            && curve
                .covered_radius()
                .is_none_or(|covered| covered.is_finite() && covered >= self.radius)
        {
            let travel = curve.displacement_bound(0.0, 1.0);
            if travel.is_finite() && travel >= 0.0 {
                let from = pose_lower(curve.pose(0.0));
                let to = pose_lower(curve.pose(1.0));
                return from > f64::NEG_INFINITY
                    && to > f64::NEG_INFINITY
                    && two_sided(from, to, travel) > self.options.required_margin;
            }
        }
        false
    }

    fn move_clear_with(
        &self,
        curve: &dyn PoseCurve,
        pose_lower: impl FnMut(ToolPose) -> f64,
    ) -> bool {
        self.ends_clear(curve, pose_lower) || self.move_margin(curve) >= 0.0
    }

    /// Certifies each span using supplied bounds without assuming interpolation.
    ///
    /// A bound is required for each adjacent pair. As with [PoseCurve], it must
    /// bound total material-point travel over the span. Returns the first span
    /// start index that cannot be certified. An empty or malformed path fails
    /// at index zero. A singleton path is checked as a stationary pose.
    pub fn path_clear(
        &self,
        poses: &[(Point3, Unit3)],
        displacement_bounds: &[f64],
    ) -> Result<(), usize> {
        if poses.is_empty() || displacement_bounds.len() != poses.len() - 1 {
            return Err(0);
        }
        if threshold::enabled() && self.path_lower_clear(poses, displacement_bounds) {
            return Ok(());
        }
        if threshold::enabled()
            && let Some(result) = self.path_certificate(poses, displacement_bounds, true)
        {
            return result;
        }
        self.path_certificate(poses, displacement_bounds, false)
            .expect("the original pose bounds always classify a span")
    }

    fn path_certificate(
        &self,
        poses: &[(Point3, Unit3)],
        bounds: &[f64],
        cartesian: bool,
    ) -> Option<Result<(), usize>> {
        let sample = |tip, axis| {
            evaluate(
                self.scene,
                &self.solids,
                ToolPose { tip, axis },
                self.options.tolerance,
                Query::All,
                Some(self.options.required_margin),
                cartesian,
            )
            .map(|e| e.certificate)
        };
        let clear = |from: &Certificate, to: &Certificate, travel| {
            let lower = interval_lower(from, to, travel);
            let clear = lower >= self.options.required_margin;
            if cartesian
                && interval_legacy_range(from, to, travel, lower)
                    .iter()
                    .any(|&lower| (lower >= self.options.required_margin) != clear)
            {
                return None;
            }
            Some(clear)
        };
        let (tip, axis) = poses[0];
        let Ok(mut previous) = sample(tip, axis) else {
            return Some(Err(0));
        };
        if bounds.is_empty() {
            return Some(clear(&previous, &previous, 0.0)?.then_some(()).ok_or(0));
        }
        for (index, (&(tip, axis), &bound)) in poses[1..].iter().zip(bounds).enumerate() {
            if !bound.is_finite() || bound < 0.0 {
                return Some(Err(index));
            }
            let Ok(next) = sample(tip, axis) else {
                return Some(Err(index));
            };
            if !clear(&previous, &next, bound)? {
                return Some(Err(index));
            }
            previous = next;
        }
        Some(Ok(()))
    }

    fn path_lower_clear(&self, poses: &[(Point3, Unit3)], bounds: &[f64]) -> bool {
        let (tip, axis) = poses[0];
        let mut previous = self.pose_lower(ToolPose { tip, axis });
        if bounds.is_empty() {
            return two_sided(previous, previous, 0.0) > self.options.required_margin;
        }
        if previous == f64::NEG_INFINITY {
            return false;
        }
        for (&(tip, axis), &travel) in poses[1..].iter().zip(bounds) {
            if !travel.is_finite() || travel < 0.0 {
                return false;
            }
            let next = self.pose_lower(ToolPose { tip, axis });
            if next == f64::NEG_INFINITY
                || two_sided(previous, next, travel) <= self.options.required_margin
            {
                return false;
            }
            previous = next;
        }
        true
    }

    fn pose_lower(&self, pose: ToolPose) -> f64 {
        threshold::pose_lower(self.scene, &self.solids, pose, self.options.tolerance)
    }
}

fn valid_probe_request(tip: Point3, travel: f64) -> bool {
    tip.is_finite() && travel.is_finite() && travel >= 0.0
}

fn exterior_probe_radius(source: &dyn DistanceSource, centre: Point3, travel: f64) -> Option<f64> {
    let hit = source.nearest_boundary(centre)?;
    let distance = centre.distance(hit.point);
    let guard = 64.0 * f64::EPSILON * (1.0 + centre.abs().max_element() + distance);
    let (inside, radius) = source.open_probe(centre, (distance - guard).max(0.0));
    // Reuse a slightly smaller ball to cover arithmetic at the probe
    // centre as well as the boundary distance.
    (!inside && radius >= travel + guard).then(|| (radius.min(distance) - 2.0 * guard).max(0.0))
}
