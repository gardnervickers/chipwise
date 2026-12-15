//! Bind point, thread, exit and stock offsets once, before choosing any
//! transfer, cycle or helix. All distances are measured from each mouth.

use super::{Hole, HoleKind, Holes, MAX_REAM_STOCK_MM, ThreadMill};
use chipwise_camcore::pipeline::{OpInput, PlanError};
use chipwise_cutter::CutterShape;
use chipwise_geom::Unit3;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Axial length of a cutter point at a given diameter. Flat faces have none.
pub fn point_height(diameter_mm: f64, angle_rad: Option<f64>) -> f64 {
    match angle_rad {
        Some(angle) if angle < std::f64::consts::PI => {
            diameter_mm / (2. * chipwise_trig::tan(angle / 2.))
        }
        _ => 0.,
    }
}

/// Desired removal at one site. The feature depth and the tool's travel can
/// differ at *both* ends of a drilled or threaded interval.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ResolvedHole {
    /// Selected feature in part coordinates. Its depth precedes compensation.
    pub hole: Hole,
    /// Permitted feature diameter after applying the radial allowance.
    pub allowed_diameter_mm: f64,
    /// Nominal cutting footprint. A pilot drill can be smaller than the feature.
    pub cut_diameter_mm: f64,
    /// Final inward reach of the tool tip after all offsets.
    pub tip_travel_mm: f64,
    /// Reach of the drill shoulder. Zero if only the point enters the feature.
    pub full_diameter_depth_mm: Option<f64>,
    /// Diameter that must already be open through the stroke.
    pub pilot_diameter_mm: Option<f64>,
    /// Resolved thread pitch. Absent on non-threaded cuts.
    pub pitch_mm: Option<f64>,
    /// Partial-form length on a rigid tap, zero on other tools.
    pub tap_lead_mm: f64,
}

/// Cut objectives in selection order. A site may later be skipped for axis
/// mismatch or because the incoming stock is already clear.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ResolvedHoles {
    /// Nominal outward axis in part coordinates.
    pub axis: Unit3,
    /// Selected process, including the choice for a mixed hole operation.
    pub kind: HoleKind,
    /// Effective diameter of the cutting tool.
    pub tool_diameter_mm: f64,
    /// Included point angle of the mounted tool, if pointed.
    pub point_angle_rad: Option<f64>,
    /// Requested material remaining on the feature wall.
    pub radial_stock_mm: f64,
    /// Requested reduction in tip travel.
    pub axial_stock_mm: f64,
    /// Thread hand, pass direction and cutter form for milled threads.
    pub thread_mill: Option<ThreadMill>,
    /// The ordered locations retained by selection.
    pub sites: Vec<ResolvedHole>,
}

/// A validated request bound to its cutter. Only this value can submit
/// the prepared sites. A serialized objective alone cannot replace them.
pub struct PreparedHoles {
    pub(super) target: Arc<ResolvedHoles>,
    pub(super) shape: CutterShape,
    pub(super) retract_mm: f64,
    pub(super) initial_clearance_mm: Option<f64>,
    pub(super) r_plane: Option<super::RPlane>,
    pub(super) peck_mm: Option<f64>,
    pub(super) chip_break_mm: Option<f64>,
    pub(super) dwell_s: Option<f64>,
    pub(super) bore_stop: bool,
    pub(super) helix_pitch_mm: Option<f64>,
    pub(super) bore_finish_allowance_mm: Option<f64>,
}

impl PreparedHoles {
    /// Share the exact target that generation will use.
    pub fn target(&self) -> Arc<ResolvedHoles> {
        Arc::clone(&self.target)
    }
}

impl Holes {
    /// Resolve against the actual cutter before generation. The assembly
    /// supplies a point angle when the catalog entry does not specify it.
    pub fn resolve(
        &self,
        job: &OpInput<'_>,
        shape: &CutterShape,
    ) -> Result<PreparedHoles, PlanError> {
        if !self.holes.is_empty() {
            self.validate(job)?;
        }
        let point_angle_rad = self.point_angle_rad.or(match shape {
            CutterShape::Drill { point_angle, .. } => Some(*point_angle),
            CutterShape::Chamfer { half_angle, .. } => Some(2. * half_angle),
            _ => None,
        });
        let mut sites = Vec::with_capacity(self.holes.len());
        for &hole in &self.holes {
            self.validate_hole(job, &hole)?;
            let pitch_mm = matches!(self.kind, HoleKind::ThreadMill | HoleKind::Tapping)
                .then(|| self.pitch(job, &hole))
                .transpose()?;
            let tap_lead_mm = if self.kind == HoleKind::Tapping {
                self.tap_lead_mm.or(pitch_mm).unwrap_or_default()
            } else {
                0.
            };
            let allowed_diameter_mm = hole.diameter_mm - 2. * self.radial_stock_mm;
            let cut_diameter_mm = match self.kind {
                HoleKind::Bore => allowed_diameter_mm,
                HoleKind::SpotDrill => self.spot_diameter(job, &hole)?,
                HoleKind::ThreadMill => hole.thread.map_or(allowed_diameter_mm, |thread| {
                    thread.major_diameter_mm - 2. * self.radial_stock_mm
                }),
                _ => self.tool_diameter_mm,
            };
            let tip_travel_mm =
                self.tip_depth(job, &hole, point_angle_rad, tap_lead_mm, cut_diameter_mm)?;
            let full_diameter_depth_mm = (self.kind == HoleKind::Drilling).then(|| {
                (tip_travel_mm - point_height(self.tool_diameter_mm, point_angle_rad)).max(0.)
            });
            let pilot_diameter_mm = match self.kind {
                HoleKind::Tapping => hole
                    .thread
                    .map_or(self.tap_pilot_diameter_mm, |_| Some(hole.diameter_mm)),
                HoleKind::ThreadMill => Some(hole.diameter_mm),
                HoleKind::Reaming => Some(hole.diameter_mm - 2. * MAX_REAM_STOCK_MM),
                _ => None,
            };
            sites.push(ResolvedHole {
                hole,
                allowed_diameter_mm,
                cut_diameter_mm,
                tip_travel_mm,
                full_diameter_depth_mm,
                pilot_diameter_mm,
                pitch_mm,
                tap_lead_mm,
            });
        }
        let target = Arc::new(ResolvedHoles {
            axis: self.axis,
            kind: self.kind,
            tool_diameter_mm: self.tool_diameter_mm,
            point_angle_rad,
            radial_stock_mm: self.radial_stock_mm,
            axial_stock_mm: self.axial_stock_mm,
            thread_mill: self.thread_mill,
            sites,
        });
        Ok(PreparedHoles {
            target,
            shape: shape.clone(),
            retract_mm: self.retract_mm,
            initial_clearance_mm: self.initial_clearance_mm,
            r_plane: self.r_plane,
            peck_mm: self.peck_mm,
            chip_break_mm: self.chip_break_mm,
            dwell_s: self.dwell_s,
            bore_stop: self.bore_stop,
            helix_pitch_mm: self.helix_pitch_mm,
            bore_finish_allowance_mm: self.bore_finish_allowance_mm,
        })
    }
}

impl ResolvedHoles {
    /// Deepest programmed drill stroke and the corresponding shoulder.
    pub fn drill_depths(&self) -> Option<(f64, f64)> {
        self.sites
            .iter()
            .filter_map(|site| Some((site.tip_travel_mm, site.full_diameter_depth_mm?)))
            .max_by(|a, b| a.0.total_cmp(&b.0))
    }

    /// Requested through holes whose full-diameter stroke stops above the exit.
    pub fn short_through_holes(&self, tolerance_mm: f64) -> Vec<(Hole, f64)> {
        self.sites
            .iter()
            .filter_map(|site| {
                let full = site.full_diameter_depth_mm?;
                (site.hole.through && full < site.hole.depth_mm - tolerance_mm)
                    .then_some((site.hole, full))
            })
            .collect()
    }
}
