//! A removal domain with independent floor stops. Stock sampling decides
//! what is still present, and the generator decides how and when to reach it.

pub use crate::engine::roughing_picks::{PickedLayer, PickedLevels};
use crate::{engine::OperationFrame, intent::PlanarSources, spec::adaptive::Traversal};
use chipwise_geom::{FaceId, OffsetOptions, Plane2dError, Point2, Region2};
pub use chipwise_ops_prismatic::adaptive::{PlanarBore, PlanarFloor, RoughingParams};
use serde::{Deserialize, Serialize};

/// All heights and projections are in the operation chart.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RoughingIntent {
    pub frame: OperationFrame,
    pub sources: PlanarSources,
    pub faces: Vec<FaceId>,
    /// Programmed bottom before accounting for vise access.
    pub requested_floor: f64,
    /// Includes effective floor, wall and floor leave and a separate shelf guard.
    pub params: RoughingParams,
    /// Every upward flat needing protection, including unselected islands.
    pub floors: Vec<PlanarFloor>,
    /// Nominal shelf levels for whole-part clearing.
    pub shelf_depths: Vec<f64>,
    /// Stops local to openings, separate from whole-part shelves.
    pub hole_depths: Vec<f64>,
    pub reserve_holes: bool,
    /// Only these spans are protected. Stock above a mouth is still removable.
    pub bores: Vec<PlanarBore>,
    /// Active cuts and open approaches indexed by tip elevation. When present,
    /// these take precedence over the combined footprint at every height.
    pub picks: Option<PickedLevels>,
    /// Overall footprint. Unbounded by this constraint for whole-stock clearing.
    pub region: Option<Region2>,
    /// Combined limit on the position of the cutter centre.
    pub centre_limit: Option<Region2>,
    /// Include stock standing above the level's plane within its limits.
    /// The legacy setup rectangle uses only the scheduled plane.
    pub include_slab_stock: bool,
    pub vise: Option<RoughingVise>,
    /// Height of the rotary line in this setup.
    pub axis_height: Option<f64>,
    pub keep_outs: Vec<RoughingKeepOut>,
    /// Restrict generated rest work to residual regions.
    pub rest: bool,
    /// A column for the first descent. Its depth is the first cutting level.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prepared_start: Option<PreparedStart>,
    /// Use only outside entries.
    pub outside_only: bool,
    /// Maximum helix descent from the cutting plane, in radians.
    pub ramp_angle: f64,
    pub traversal: Traversal,
    pub fine_stepdown: Option<f64>,
}

/// The picked part point projected along the axis into the operation chart.
/// Only a checked approach followed by a cut satisfies this request.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PreparedStart {
    pub xy: [f64; 2],
    pub required: bool,
}

/// Programmed exterior stop in the operation chart, in millimetres. This
/// identifies a scheduling limit, even if an interior level goes deeper.
/// A stop alone says nothing about the presence of stock or delivery.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExteriorStop {
    /// Whole-stock floor before the vise constraint.
    pub requested_floor: f64,
    /// Exterior floor before bottom allowance.
    pub floor: f64,
    /// Intentional stock above the floor, independent of vise access.
    pub bottom_allowance: f64,
}

impl ExteriorStop {
    pub fn vise_limited(self) -> bool {
        self.floor > self.requested_floor
    }

    /// Target tip elevation, including the programmed allowance once.
    pub fn tip_z(self) -> f64 {
        self.floor + self.bottom_allowance
    }
}

impl RoughingIntent {
    /// Whole-stock clearing includes the outside of the part. A selected
    /// floor, bounded region or rest area need not include that objective.
    /// Keep the vise's side limit independent of deeper interior stops.
    pub fn exterior_stop(&self) -> Option<ExteriorStop> {
        if self.picks.is_some() || self.region.is_some() || self.centre_limit.is_some() || self.rest
        {
            return None;
        }
        let requested = self.requested_floor;
        Some(ExteriorStop {
            requested_floor: requested,
            floor: self
                .side_floor()
                .map_or(requested, |side| requested.max(side)),
            bottom_allowance: self.params.bottom_allowance,
        })
    }

    /// Outer bound for level generation. Use the picked levels to narrow
    /// this bound at each elevation, including their individual stops.
    pub fn clearing_region(&self) -> Option<&Region2> {
        match &self.picks {
            Some(picks) => picks.region_at(f64::INFINITY),
            None => self.region.as_ref(),
        }
    }

    /// The lowest allowed tip level alongside the part.
    pub fn side_floor(&self) -> Option<f64> {
        self.vise.as_ref().map(|vise| vise.limit)
    }

    /// Does the vise set the overall floor? Interior pockets can make this
    /// false even while the outside is limited. See [Self::exterior_stop].
    pub fn vise_limited(&self) -> bool {
        self.params.floor > self.requested_floor && Some(self.params.floor) == self.side_floor()
    }
}

/// Inside the silhouette a pocket can continue below the external side limit.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RoughingVise {
    pub limit: f64,
    pub silhouette: Region2,
    /// Jaw projections already include the requested clearance.
    pub jaws: Region2,
}

/// What limits the operation and where that limit applies in its chart.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoughingExclusion {
    /// The selected footprint is off limits at every cutting level.
    SelectedFaces(Vec<[Point2; 3]>),
    /// Each projected fixture triangle has a top along the tool axis.
    Fixtures(Vec<([Point2; 3], f64)>),
}

/// Growth of an exclusion for tool centres and for the stock left under it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RoughingKeepOut {
    pub exclusion: RoughingExclusion,
    pub centres: f64,
    pub material: f64,
    /// Room kept above a keep-out, mm.
    pub clearance: f64,
}

impl RoughingKeepOut {
    /// Where tool centres may not go at a tip depth, and the stock left
    /// standing there: the footprint of the keep-outs a tip at `depth`
    /// comes down to. A keep-out wholly below the tip is out of its way.
    pub fn at(&self, depth: f64) -> Result<Option<(Region2, Region2)>, Plane2dError> {
        let active: Vec<_>;
        let footprint = match &self.exclusion {
            RoughingExclusion::SelectedFaces(faces) => faces,
            RoughingExclusion::Fixtures(triangles) => {
                active = triangles
                    .iter()
                    .filter(|(_, top)| *top > depth - self.clearance)
                    .map(|(triangle, _)| *triangle)
                    .collect();
                &active
            }
        };
        if footprint.is_empty() {
            return Ok(None);
        }
        let options = OffsetOptions {
            tolerance_mm: 0.005,
        };
        let shadow = Region2::union_triangles(footprint, options)?;
        let grow = |by: f64| shadow.offset(by, options).map(|grown| grown.region);
        Ok(Some((grow(self.centres)?, grow(self.material)?)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restored_fixture_only_protects_levels_that_reach_each_triangle() {
        let triangle = |x| {
            [
                Point2::new(x, 0.),
                Point2::new(x + 2., 0.),
                Point2::new(x, 2.),
            ]
        };
        let fixture = RoughingKeepOut {
            exclusion: RoughingExclusion::Fixtures(vec![
                (triangle(-10.), -3.),
                (triangle(10.), 1.),
            ]),
            centres: 1.5,
            material: 0.5,
            clearance: 0.5,
        };
        let bytes = serde_json::to_vec(&fixture).unwrap();
        let restored: RoughingKeepOut = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(fixture, restored);
        assert!(restored.at(1.5).unwrap().is_none());
        for (height, expected) in [(1.499, 1), (-2.5, 1), (-2.501, 2)] {
            let (centres, material) = restored.at(height).unwrap().unwrap();
            assert_eq!(centres.components().len(), expected);
            assert_eq!(material.components().len(), expected);
        }
    }
}
