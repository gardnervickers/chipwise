use chipwise_geom::{Aabb3, Point3, Unit3};

use super::{
    narrow::{self, Precision},
    pose_query::{Query, validate_pose},
    scene::{ClearanceScene, DistanceSource, Obstacle},
    solid::{MAX_COORDINATE, PlacedTool, Prepared, Solid},
    support::{ContactError, ToolPose},
    sweep::SweepOptions,
};

const MAX_EXTERIOR_PROBES: usize = 256;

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

pub(super) fn translation_clear(
    scene: &ClearanceScene<'_>,
    solids: &Prepared,
    from: Point3,
    to: Point3,
    axis: Unit3,
    options: SweepOptions,
) -> bool {
    let from = ToolPose { tip: from, axis };
    let to = ToolPose { tip: to, axis };
    if validate_pose(from, options.tolerance).is_err()
        || validate_pose(to, options.tolerance).is_err()
    {
        return false;
    }
    let from = PlacedTool::new(from);
    let to = PlacedTool::new(to);
    checks(scene, solids, options.tolerance).all(|(obstacle, solid, debit, penetration)| {
        let Some(body) = obstacle.source.bounds() else {
            return true;
        };
        // Each tool point follows a straight chord. The union of the end
        // boxes encloses the swept solid.
        let tool = from.bounds(solid).union(&to.bounds(solid));
        let scale = body
            .min
            .abs()
            .max(body.max.abs())
            .max(tool.min.abs())
            .max(tool.max.abs())
            .max_element();
        if body.is_empty() || tool.is_empty() || scale > MAX_COORDINATE / 4.0 {
            return false;
        }
        let gap = (tool.min - body.max).max(body.min - tool.max).max_element();
        let roundoff = 4.0 * solid.roundoff(scale);
        let lower = gap - roundoff - options.tolerance;
        lower > 0.0
            && lower - debit + penetration > options.required_margin
            && (obstacle.source.signed_distance_is_lipschitz()
                || open_probe_translation_clear(
                    obstacle.source.as_ref(),
                    from.part(solid.probe),
                    to.part(solid.probe),
                    lower,
                    roundoff,
                ))
    })
}

fn open_probe_translation_clear(
    source: &dyn DistanceSource,
    from: Point3,
    to: Point3,
    boundary_distance: f64,
    roundoff: f64,
) -> bool {
    // For an open boundary, box separation alone cannot certify occupancy.
    // Cover the probe's chord with exterior balls from the source, using the
    // box separation as a lower bound on distance to the boundary.
    let travel = from.distance(to);
    let scale = from.abs().max(to.abs()).max_element();
    let pad = roundoff + 64.0 * f64::EPSILON * (1.0 + scale + travel);
    let mut pending = vec![(0.0_f64, 1.0_f64)];
    for _ in 0..MAX_EXTERIOR_PROBES {
        let Some((a, b)) = pending.pop() else {
            return true;
        };
        let mid = a.midpoint(b);
        let (inside, radius) = source.open_probe(from.lerp(to, mid), boundary_distance);
        if inside || !radius.is_finite() || radius <= 0.0 {
            return false;
        }
        let reach = (mid - a).max(b - mid) * travel;
        if radius <= reach + pad {
            if mid == a || mid == b {
                return false;
            }
            pending.extend([(mid, b), (a, mid)]);
        }
    }
    pending.is_empty()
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
