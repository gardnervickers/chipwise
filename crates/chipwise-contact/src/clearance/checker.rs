use chipwise_cutter::Assembly;
use chipwise_geom::{Point3, Unit3};

use super::{
    pose_query::{PoseReport, Query, evaluate, query},
    scene::ClearanceScene,
    solid::{Prepared, prepare_assembly},
    support::{ContactError, ToolPose},
    sweep::{PoseCurve, SweepOptions, SweepStatus, interval_lower, radius, sweep},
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
        let result = sweep(curve, self.options, self.radius, |pose| {
            let evaluated = evaluate(
                self.scene,
                &self.solids,
                pose,
                self.options.tolerance,
                Query::All,
                Some(self.options.required_margin),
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
        let Some(&(tip, axis)) = poses.first() else {
            return Err(0);
        };
        if displacement_bounds.len() != poses.len() - 1 {
            return Err(0);
        }
        let sample = |tip, axis| {
            evaluate(
                self.scene,
                &self.solids,
                ToolPose { tip, axis },
                self.options.tolerance,
                Query::All,
                Some(self.options.required_margin),
            )
            .map(|e| e.certificate)
        };
        let mut previous = sample(tip, axis).map_err(|_| 0_usize)?;
        if poses.len() == 1 {
            return (interval_lower(&previous, &previous, 0.0) >= self.options.required_margin)
                .then_some(())
                .ok_or(0);
        }
        for (index, (&(tip, axis), &bound)) in
            poses[1..].iter().zip(displacement_bounds).enumerate()
        {
            if !bound.is_finite() || bound < 0.0 {
                return Err(index);
            }
            let next = sample(tip, axis).map_err(|_| index)?;
            if interval_lower(&previous, &next, bound) < self.options.required_margin {
                return Err(index);
            }
            previous = next;
        }
        Ok(())
    }
}
