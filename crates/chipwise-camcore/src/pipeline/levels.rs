//! Sequential planning against the stock left by each completed level.

use std::sync::Arc;

use chipwise_geom::Point3;
use chipwise_stockview::{CommitOptions, StockView, ToolTable};
use chipwise_toolpath::Toolpath;

use super::{PlanError, PlanErrorKind, Stage};

/// Canonical paths and the immutable stock state after their replay.
pub struct PlannedLevels {
    /// One path per level in the input order.
    pub paths: Vec<Toolpath>,
    /// Stock after the last path, or the input stock for an empty sequence.
    pub stock: Arc<dyn StockView>,
}

/// Plan and replay each level in order, passing the current stock to the next
/// planning callback. The callback can use this view in its pattern, planning
/// environment and linker. Each path replays with the supplied tool table
/// and commit options.
///
/// Stops at the first planning or replay failure, including a collision
/// recorded by a successful replay. Callers can retain their initial
/// snapshot by passing a clone of its `Arc`.
pub fn plan_levels<I>(
    levels: I,
    mut stock: Arc<dyn StockView>,
    tools: &ToolTable,
    commit: CommitOptions,
    mut plan_level: impl FnMut(I::Item, &dyn StockView) -> Result<Toolpath, PlanError>,
) -> Result<PlannedLevels, PlanError>
where
    I: IntoIterator,
{
    let mut paths = Vec::new();
    for level in levels {
        let path = plan_level(level, stock.as_ref())?;
        let next = stock.commit(&path, tools, commit).map_err(|error| {
            PlanError::new(
                &path.op,
                Stage::Validation,
                None,
                PlanErrorKind::CollisionUnresolved,
                format!("Could not replay level against in-process stock. {error}"),
            )
        })?;
        if let Some(collision) = next
            .last_commit()
            .and_then(|record| record.collisions.first())
        {
            return Err(PlanError::new(
                &path.op,
                Stage::Validation,
                Some(Point3::from_array(collision.location)),
                PlanErrorKind::CollisionUnresolved,
                format!("Stock replay found a collision in a planned level. {collision:?}"),
            ));
        }
        stock = next;
        paths.push(path);
    }
    Ok(PlannedLevels { paths, stock })
}
