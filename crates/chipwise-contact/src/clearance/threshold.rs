use chipwise_geom::Aabb3;

use super::{
    narrow::{self, Precision},
    pose_query::{Query, validate_pose},
    scene::{ClearanceScene, DistanceSource, Obstacle},
    solid::{MAX_COORDINATE, PlacedTool, Prepared, Solid},
    support::{ContactError, ToolPose},
};

#[cfg(test)]
thread_local! {
    static ENABLED: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

#[cfg(test)]
pub(super) fn without_threshold_pruning<T>(run: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            ENABLED.set(self.0);
        }
    }
    let _restore = Restore(ENABLED.replace(false));
    run()
}

pub(super) fn enabled() -> bool {
    #[cfg(test)]
    {
        ENABLED.get()
    }
    #[cfg(not(test))]
    true
}

/// Pose certification can stop as soon as a rule fails its threshold.
pub(super) fn pose_clear(
    scene: &ClearanceScene<'_>,
    solids: &Prepared,
    pose: ToolPose,
    tolerance: f64,
) -> Result<bool, ContactError> {
    if !scene.authorized_removal.is_empty() {
        let report = super::pose_query::query(scene, solids, pose, tolerance, Query::All)?.report();
        return Ok(report.clearance.ok && !report.gouge.gouging);
    }
    validate_pose(pose, tolerance)?;
    let placed = PlacedTool::new(pose);
    for (obstacle, solid, debit, penetration) in checks(scene, solids, tolerance) {
        let source = obstacle.source.as_ref();
        if body_lower(source, &placed, solid, tolerance)
            .is_some_and(|lower| lower - debit + penetration > 0.0)
        {
            continue;
        }
        if narrow::probe_witness_below(source, &placed, solid, debit - penetration) {
            return Ok(false);
        }
        let distance = narrow::distance(
            source,
            &placed,
            solid,
            None,
            Precision {
                tolerance,
                cutoff: debit - penetration,
                motion: false,
            },
        )?;
        if distance.lower - debit + penetration < 0.0 {
            return Ok(false);
        }
    }
    Ok(true)
}

/// A continuous margin lower bound usable with a material-point travel bound.
pub(super) fn pose_lower(
    scene: &ClearanceScene<'_>,
    solids: &Prepared,
    pose: ToolPose,
    tolerance: f64,
) -> f64 {
    if validate_pose(pose, tolerance).is_err() {
        return f64::NEG_INFINITY;
    }
    let placed = PlacedTool::new(pose);
    checks(scene, solids, tolerance)
        .try_fold(
            f64::INFINITY,
            |lower, (obstacle, solid, debit, penetration)| {
                let body = body_lower(obstacle.source.as_ref(), &placed, solid, tolerance)?;
                Some(lower.min(body - debit + penetration))
            },
        )
        .unwrap_or(f64::NEG_INFINITY)
}

fn checks<'a>(
    scene: &'a ClearanceScene<'_>,
    solids: &'a Prepared,
    tolerance: f64,
) -> impl Iterator<Item = (&'a Obstacle<'a>, &'a Solid, f64, f64)> {
    scene.obstacles.iter().flat_map(move |obstacle| {
        Query::All
            .solids(solids, obstacle.kind)
            .into_iter()
            .flat_map(move |(solids, is_gouge)| {
                let (debit, penetration) = if is_gouge {
                    (obstacle.allowance, tolerance)
                } else {
                    (obstacle.required_clearance, 0.0)
                };
                solids
                    .iter()
                    .map(move |solid| (obstacle, solid, debit, penetration))
            })
    })
}

fn body_lower(
    source: &dyn DistanceSource,
    placed: &PlacedTool,
    solid: &Solid,
    tolerance: f64,
) -> Option<f64> {
    let Some(body) = source.bounds() else {
        return Some(f64::INFINITY);
    };
    if !source.signed_distance_is_lipschitz() || source.boundary_bvh().is_none() {
        return None;
    }
    let axis = placed.cartesian_axis()?;
    let Aabb3 { min, max } = body;
    let tip = placed.tip();
    let scale = min.abs().max(max.abs()).max(tip.abs()).max_element();
    if !min.is_finite() || !max.is_finite() || !min.cmple(max).all() || scale > MAX_COORDINATE / 4.0
    {
        return None;
    }
    let tool = placed.bounds(solid);
    let gap = (tool.min[axis] - max[axis]).max(min[axis] - tool.max[axis])
        - 4.0 * solid.roundoff(scale)
        - tolerance;
    // An axial plane also proves the probe exterior and bounds the old
    // narrow-phase result, even if its subdivision reaches a work limit.
    (gap > 0.0).then_some(gap)
}
