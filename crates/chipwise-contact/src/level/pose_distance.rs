//! A reusable, full-envelope query on the WP-12 narrow phase.

use chipwise_cutter::Profile;

use super::narrow::{self, Precision};
use super::pose_query::validate_pose;
use super::solid::{PlacedTool, Solid};
use super::{DistanceSource, MeshSource};
use crate::{ContactError, ToolPose};

pub(crate) struct PreparedLevelDistance(Solid);

pub(crate) struct LevelDistance {
    pub(crate) free_radius: f64,
    pub(crate) blocked_radius: f64,
}

impl PreparedLevelDistance {
    pub(crate) fn new(profile: &Profile) -> Result<Self, ContactError> {
        Solid::full_profile(profile).map(Self)
    }

    pub(crate) fn at(
        &self,
        source: &MeshSource<'_>,
        pose: ToolPose,
        tolerance: f64,
        penetration: f64,
    ) -> Result<LevelDistance, ContactError> {
        validate_pose(pose, tolerance)?;
        let closed = source.signed_distance_is_lipschitz();
        let distance = narrow::distance(
            source,
            &PlacedTool::new(pose),
            &self.0,
            None,
            Precision {
                tolerance,
                cutoff: -penetration,
                motion: true,
            },
        )?;
        let witness = distance.witness.map(|(witness, _)| witness);
        let upper = witness.map_or(f64::INFINITY, |witness| witness.distance);
        let free_radius = if let Some(probe) = distance.open_probe {
            (distance.continuous_lower + penetration).min(probe.outside_radius)
        } else {
            distance.continuous_lower + penetration
        };
        let blocked_radius = if closed {
            -upper - penetration
        } else if let Some(hit) = witness {
            let margin = -upper - penetration;
            if hit.buried {
                let pad = 64.0 * f64::EPSILON * (1.0 + hit.tool.abs().max_element() - upper);
                margin.min(source.inside_radius(hit.tool, (-upper - pad).max(0.0)) - pad)
            } else {
                margin
            }
        } else {
            0.0
        };
        Ok(LevelDistance {
            free_radius,
            blocked_radius,
        })
    }
}

// With a nonclosed shell, no triangle crossing is insufficient to prove
// constant winding. Bound the solid-angle change over the probe's orbit
// with the oriented boundary edge ribbons used by WP-12.
pub(crate) fn level_probe_span(
    source: &MeshSource<'_>,
    probe: chipwise_geom::Point3,
    reach: f64,
) -> Option<bool> {
    let distance = probe.distance(source.nearest_boundary(probe)?.point);
    let pad = 64.0 * f64::EPSILON * (1.0 + probe.abs().max_element() + distance);
    let distance = (distance - pad).max(0.0);
    let inside = source.contains(probe);
    let radius = if inside {
        source.inside_radius(probe, distance)
    } else {
        source.outside_radius(probe, distance)
    };
    (reach + pad < radius).then_some(inside)
}
