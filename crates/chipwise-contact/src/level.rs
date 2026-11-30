//! Configuration-space sections for translating and rotary cutters.
//!
//! A level is a chart of programmed tips and axes. Its blocked set accounts
//! for the complete allowance-expanded cutter and the retained part material.

mod charts;
pub(crate) mod fibres;
mod geometric;
mod rotary;
mod weave;

use chipwise_geom::tolerance::ToleranceBudget;
use chipwise_geom::{Aabb2, Point2, Vec2};
use rayon::prelude::*;
use serde::Serialize;

use crate::{ContactError, ToolPose};

pub use charts::{CylinderLevel, PlanarLevel};
pub use fibres::{Fibre, LevelContact};
pub use geometric::{AxisField, ChartLevel};
pub use weave::{
    LevelLoop, LevelOptions, LevelResult, LevelStats, UnresolvedReason, UnresolvedSpot, build_level,
};

/// Which chart coordinate varies along a fibre.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum FibreDirection {
    /// Vary chart X, keeping Y fixed.
    X,
    /// Vary chart Y, keeping X fixed.
    Y,
}

/// A chart and its retained-part configuration-space queries.
///
/// Fibres use continuous chart coordinates, preserve input order and report
/// uncertainty explicitly. They use the same blocked-set convention as point
/// queries. Periods use the geometric chart convention with principal branches
/// starting at zero. Loop extraction supports wrapping the second coordinate.
pub trait LevelChart: Sync {
    /// Period of the second chart coordinate, if it wraps.
    fn period(&self) -> Option<f64> {
        None
    }

    /// Coordinate periods, with zero for a nonperiodic coordinate.
    fn periods(&self) -> Option<Vec2> {
        self.period().map(|period| Vec2::new(0.0, period))
    }

    /// Upper bound on the length of a lifted chart displacement relative
    /// to its chart length inside the cell. The default is for charts that
    /// are isometric or contractive. Without a bound, a mixed cell stays
    /// unresolved.
    fn metric_stretch(&self, _cell: Aabb2) -> Option<f64> {
        Some(1.0)
    }

    /// Maximum chart-coordinate error on a certified fibre endpoint.
    fn numerical_tolerance(&self) -> f64 {
        0.0
    }

    /// Lift a chart coordinate, including any continuous seam offset.
    fn pose(&self, point: Point2) -> Result<ToolPose, ContactError>;

    /// Upper bound on the tip deviation between the lifted chart chord and
    /// the straight part-frame chord connecting its lifted endpoints.
    /// Infinity means the lift has no certificate for this segment.
    fn lift_chord_deviation(&self, _from: Point2, _to: Point2) -> f64 {
        0.0
    }

    /// Query parallel chart fibres over the same closed parameter range.
    fn fibres(
        &self,
        direction: FibreDirection,
        fixed: &[f64],
        limits: [f64; 2],
    ) -> Result<Vec<Fibre>, ContactError>;

    /// Optional exact straight chart fibre. Its travel parameter is arc
    /// length from `from` to `to`, with limits `[0, from.distance(to)]`.
    fn linear_fibre(&self, _from: Point2, _to: Point2) -> Result<Option<Fibre>, ContactError> {
        Ok(None)
    }

    /// Classify a single chart point.
    fn blocked(&self, point: Point2) -> Result<bool, ContactError>;

    /// Optional certificate that a complete closed chart cell has uniform
    /// occupancy. Returning `None` supplies no certificate.
    fn cell_status(&self, _bounds: Aabb2) -> Result<Option<bool>, ContactError> {
        Ok(None)
    }
}

/// Build independent levels in parallel and preserve the caller's order.
pub fn build_level_stack<C: LevelChart>(
    levels: &[C],
    domain: Aabb2,
    options: &LevelOptions,
    budget: &ToleranceBudget,
) -> Vec<Result<LevelResult, ContactError>> {
    levels
        .par_iter()
        .map(|chart| build_level(chart, domain, options, budget))
        .collect()
}

/// Build independent levels with individual chart domains in parallel.
///
/// Use this for a stack of cylinders at different radii. Each domain spans
/// one period of its own chart. Results are in the input order.
pub fn build_level_stack_with_domains<C: LevelChart>(
    levels: &[(C, Aabb2)],
    options: &LevelOptions,
    budget: &ToleranceBudget,
) -> Vec<Result<LevelResult, ContactError>> {
    levels
        .par_iter()
        .map(|(chart, domain)| build_level(chart, *domain, options, budget))
        .collect()
}

fn finite_error(what: &'static str, location: Option<chipwise_geom::Point3>) -> ContactError {
    ContactError::NonFinite { what, location }
}
