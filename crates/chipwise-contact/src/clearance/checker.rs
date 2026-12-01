use chipwise_cutter::Assembly;
use chipwise_geom::{Point3, Unit3};

use super::{
    pose_query::{Certificate, PoseReport, Query, evaluate, query},
    scene::ClearanceScene,
    solid::{Prepared, prepare_assembly},
    support::{ContactError, ToolPose},
    sweep::{
        PoseCurve, SweepOptions, SweepStatus, interval_legacy_range, interval_lower, radius, sweep,
        two_sided,
    },
    threshold,
};

/// Reusable, thread-safe clearance facade for kinematics and motion planning.
pub struct ClearanceChecker<'scene> {
    scene: &'scene ClearanceScene<'scene>,
    solids: Prepared,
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
            radius: radius(assembly.profile()),
            options,
        })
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
        if !threshold::enabled() || !self.scene.permitted_removal().is_empty() {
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

    /// Detailed gouge and collision reports at the same pose.
    pub fn pose_report(&self, tip: Point3, axis: Unit3) -> Result<PoseReport, ContactError> {
        query(
            self.scene,
            &self.solids,
            ToolPose { tip, axis },
            self.options.tolerance,
            Query::All,
        )
        .map(|evaluated| evaluated.report())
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
        if threshold::enabled()
            && self.options.max_evaluations >= 2
            && curve
                .covered_radius()
                .is_none_or(|covered| covered.is_finite() && covered >= self.radius)
        {
            let travel = curve.displacement_bound(0.0, 1.0);
            if travel.is_finite()
                && travel >= 0.0
                && self.span_clear(self.pose_lower(curve.pose(0.0)), curve.pose(1.0), travel)
            {
                return true;
            }
        }
        self.move_margin(curve) >= 0.0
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

    fn span_clear(&self, from: f64, to: ToolPose, travel: f64) -> bool {
        let to = self.pose_lower(to);
        from > f64::NEG_INFINITY
            && to > f64::NEG_INFINITY
            && two_sided(from, to, travel) > self.options.required_margin
    }
}
