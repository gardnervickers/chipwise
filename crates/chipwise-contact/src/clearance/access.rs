use chipwise_cutter::Assembly;
use chipwise_geom::{Point3, Unit3, Vec3};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::f64::consts::{FRAC_PI_2, PI};

use super::{
    extended,
    pose_query::{Contact, Query, query, validate_pose},
    scene::ClearanceScene,
    solid::{Exclusion, Prepared, prepare_assembly},
    support::{ContactError, ToolPose, invalid},
};

/// Tip placement and query accuracy for accessibility.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AccessibilityOptions {
    /// Part-frame displacement from the contact point to the programmed tip.
    pub offset: Vec3,
    /// Distance accuracy and allowed cutting penetration, in millimetres.
    pub tolerance: f64,
}

impl Default for AccessibilityOptions {
    fn default() -> Self {
        Self {
            offset: Vec3::ZERO,
            tolerance: 0.003,
        }
    }
}

/// Clearance along one sampled approach direction at the requested point.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DirectionAccess {
    /// Direction from the tip toward the spindle.
    pub dir: Unit3,
    /// Whether the posed tool is certified clear.
    pub ok: bool,
    /// Conservative clearance margin including cutting outside the contact ball.
    #[serde(with = "extended")]
    pub min_margin: f64,
    /// Witness from the check that prevented certification, when present.
    pub blocker: Option<Contact>,
}

/// Tests the given directions in parallel and returns them in input order.
///
/// Cutting may touch the part within a ball of radius equal to the cutter
/// radius plus tolerance around the contact point.
pub fn accessibility(
    scene: &ClearanceScene<'_>,
    assembly: &Assembly,
    point: Point3,
    directions: &[Unit3],
    options: AccessibilityOptions,
) -> Result<Vec<DirectionAccess>, ContactError> {
    let tip = point + options.offset;
    if !point.is_finite() || !options.offset.is_finite() {
        return Err(invalid(
            point,
            "Supply a finite accessibility point and tip offset",
        ));
    }
    validate_pose(
        ToolPose {
            tip,
            axis: Unit3::Z,
        },
        options.tolerance,
    )?;
    let solids = prepare_assembly(assembly)?;
    let radius = assembly.cutter().profile().max_radius() + options.tolerance;
    if !radius.is_finite() {
        return Err(invalid(
            point,
            "The intended contact ball exceeds the supported coordinate range",
        ));
    }
    let ball = Exclusion {
        center: point,
        radius,
    };
    let results: Vec<_> = directions
        .par_iter()
        .map(|&dir| {
            access_at(
                scene,
                &solids,
                ToolPose { tip, axis: dir },
                ball,
                options.tolerance,
            )
        })
        .collect();
    results.into_iter().collect()
}

fn access_at(
    scene: &ClearanceScene<'_>,
    solids: &Prepared,
    pose: ToolPose,
    ball: Exclusion,
    tolerance: f64,
) -> Result<DirectionAccess, ContactError> {
    let evaluated = query(scene, solids, pose, tolerance, Query::Access(ball))?;
    let min_margin = evaluated
        .clearance
        .lower_bound
        .min(evaluated.gouge.lower_bound + tolerance);
    Ok(DirectionAccess {
        dir: pose.axis,
        ok: min_margin >= 0.0,
        min_margin,
        blocker: if min_margin < 0.0 {
            evaluated.blocker
        } else {
            None
        },
    })
}

/// One posed accessibility test: the intended contact and the tool pose.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AccessPose {
    /// Intended contact point on the part.
    pub point: Point3,
    /// Programmed tool tip.
    pub tip: Point3,
    /// Direction from the tip toward the spindle.
    pub axis: Unit3,
}

/// Tests independent poses in parallel with one prepared assembly and
/// returns them in input order.
///
/// Each result equals [`accessibility`] at that pose's point with the
/// offset `tip - point` and its axis as the only direction.
pub fn accessibility_poses(
    scene: &ClearanceScene<'_>,
    assembly: &Assembly,
    poses: &[AccessPose],
    tolerance: f64,
) -> Result<Vec<DirectionAccess>, ContactError> {
    let solids = prepare_assembly(assembly)?;
    let radius = assembly.cutter().profile().max_radius() + tolerance;
    let results: Vec<_> = poses
        .par_iter()
        .map(|pose| {
            if !pose.point.is_finite() || !pose.tip.is_finite() {
                return Err(invalid(
                    pose.point,
                    "Supply a finite accessibility point and tip",
                ));
            }
            if !radius.is_finite() {
                return Err(invalid(
                    pose.point,
                    "The intended contact ball exceeds the supported coordinate range",
                ));
            }
            let posed = ToolPose {
                tip: pose.tip,
                axis: pose.axis,
            };
            validate_pose(posed, tolerance)?;
            access_at(
                scene,
                &solids,
                posed,
                Exclusion {
                    center: pose.point,
                    radius,
                },
                tolerance,
            )
        })
        .collect();
    results.into_iter().collect()
}

/// Generates `count` deterministic, equal-area Fibonacci cap directions.
///
/// The axis is first. Tilt is in radians, between zero and π/2 inclusive.
/// A zero tilt yields the axis for every sample.
pub fn hemisphere(axis: Unit3, max_tilt: f64, count: usize) -> Result<Vec<Unit3>, ContactError> {
    if count == 0 || !(0.0..=FRAC_PI_2).contains(&max_tilt) {
        return Err(invalid(
            Point3::ZERO,
            "Supply at least one direction and a tilt from zero through π/2",
        ));
    }
    let mut directions = Vec::new();
    directions
        .try_reserve_exact(count)
        .map_err(|_| invalid(Point3::ZERO, "The requested direction set is too large"))?;
    directions.push(axis);
    let (x, y) = axis.any_orthonormal_pair();
    let opening = 2.0 * chipwise_trig::sin(max_tilt / 2.0).powi(2);
    let turn = PI * (3.0 - 5.0_f64.sqrt());
    for i in 1..count {
        let height = opening * i as f64 / (count - 1) as f64;
        let sine = (height * (2.0 - height)).sqrt();
        let (b, a) = chipwise_trig::sin_cos(turn * i as f64);
        let direction = axis.get() * (1.0 - height) + (x.get() * a + y.get() * b) * sine;
        directions.push(Unit3::new(direction).unwrap_or(axis));
    }
    Ok(directions)
}
