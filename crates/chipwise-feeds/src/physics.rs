//! Fixed-axis cutting at commanded center feed. Contact is fixed in
//! path coordinates and may be reused across rates for the same swept path.
//! See docs/feeds/command-evaluator.md for assumptions and exclusions.
mod assessment;
mod contact;
mod surface;
pub use surface::SurfaceBand;
mod edge;
#[cfg(test)]
mod surface_tests;
pub use edge::MillingEdge;
#[cfg(test)]
mod tests;
use crate::{
    engine::{self, Cantilever, RESULTANT_FORCE_FACTOR, TORQUE_CONSTANT},
    FeedsError, ProfileSnapshot,
};
pub use assessment::*;
use contact::Geometry;
use std::f64::consts::PI;

#[derive(Clone, Copy, Debug)]
pub struct Motion {
    pub rpm: f64,
    pub center_mm_min: f64,
}

/// Axial extent measured from the tip. Each arc is an increasing pair
/// in radians, starting in [-2π,2π], spanning at most one turn. Unwrap
/// the end across the seam. Zero is forward, positive follows rotation.
/// The helical edge lags by z*tan(helix)/radius.
#[derive(Clone, Copy, Debug)]
pub struct Band<'a> {
    pub z_from_tip_mm: [f64; 2],
    pub arcs: &'a [[f64; 2]],
}

#[derive(Clone, Copy, Debug)]
pub enum Contact<'a> {
    /// Requires affirmative clearance evidence.
    Air,
    StraightWall {
        width_mm: f64,
        depth_mm: f64,
    },
    /// Ordered, non-overlapping bands on the prepared cutting edge.
    Lateral(&'a [Band<'a>]),
    /// Positive axial fraction points toward the spindle. Contact comes from
    /// the cutting surfaces of the actual mounted tool, never its shank.
    Surface {
        axial_fraction: f64,
        bands: &'a [SurfaceBand<'a>],
    },
    /// Includes partially sampled contact with any unknown contribution.
    Unresolved,
    Unsupported,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Coverage {
    Air,
    Resolved,
    Unresolved,
    Unsupported,
}

pub struct PreparedCut {
    profiles: ProfileSnapshot,
    edge: MillingEdge,
    beam: Cantilever,
    modulus_mpa: f64,
}

/// Bound to the model that integrated it. Rebuild after stock or path changes.
pub struct Station<'a> {
    model: &'a PreparedCut,
    coverage: Coverage,
    geometry: Option<Geometry>,
}

#[derive(Clone, Copy, Debug)]
pub struct Capacity {
    pub min_rpm: f64,
    pub max_rpm: f64,
    pub max_feed_mm_min: f64,
    pub power_kw: f64,
    pub torque_nm: f64,
    pub max_thrust_n: Option<f64>,
}

#[derive(Clone, Debug)]
pub struct Prediction {
    pub motion: Motion,
    pub coverage: Coverage,
    pub capacity: Capacity,
    pub spindle_range: Option<String>,
    pub advance_per_tooth_mm: f64,
    /// Zero in air, absent if contact cannot be evaluated.
    pub loads: Option<Loads>,
}

/// Mean energy law with wear and calibration. The peak is the scalar
/// tooth sum times the engine's resultant factor. Moment, deflection and
/// stress approximate the load at the tangential-force-weighted axial centroid.
/// These are estimates, not directional force or bending envelopes.
#[derive(Default, Clone, Copy, Debug, serde::Serialize)]
pub struct Loads {
    pub area_mm2: f64,
    pub mean_chip_mm: f64,
    pub max_chip_mm: f64,
    pub mrr_cm3_min: f64,
    pub power_kw: f64,
    pub torque_nm: f64,
    pub mean_tangential_force_n: f64,
    pub peak_resultant_force_n: f64,
    /// Estimated mean axial cutting-force magnitude.
    pub thrust_force_n: f64,
    pub centroid_from_tip_mm: f64,
    pub holder_moment_n_mm: f64,
    pub deflection_mm: f64,
    pub stress_mpa: f64,
}

impl PreparedCut {
    /// Pin a named range, or require a unique range (including a machine
    /// with only its default spindle curve). Never shift ranges per sample.
    pub fn new(profiles: &ProfileSnapshot, range: Option<&str>) -> Result<Self, FeedsError> {
        profiles.validate()?;
        Self::prepare(profiles, range, MillingEdge::resolve(profiles)?)
    }

    /// Use measured meridian bands as the geometry authority. The snapshot
    /// supplies material, nominal dimensions, tooth count and spindle data.
    /// This route cannot accept a rectangular wall or radius-free bands.
    pub fn from_profile(
        profiles: &ProfileSnapshot,
        range: Option<&str>,
    ) -> Result<Self, FeedsError> {
        profiles.validate()?;
        Self::prepare(profiles, range, MillingEdge::Profile)
    }

    fn prepare(
        profiles: &ProfileSnapshot,
        range: Option<&str>,
        edge: MillingEdge,
    ) -> Result<Self, FeedsError> {
        let tool = &profiles.tool;
        if tool.modulus_gpa.is_none()
            && !["hss", "carbide"].contains(&tool.tool_material.to_lowercase().as_str())
        {
            return Err(FeedsError::new("unknown tool material requires a modulus"));
        }
        let mut snapshot = profiles.clone();
        let m = &mut snapshot.machine;
        if let Some(name) = range {
            m.speed_ranges.retain(|r| r.name == name);
            if m.speed_ranges.is_empty() {
                return Err(FeedsError::new("unknown spindle range"));
            }
        }
        if m.speed_ranges.len() > 1 {
            return Err(FeedsError::new("select one unambiguous spindle range"));
        }
        if let Some(r) = m.speed_ranges.first() {
            m.min_rpm = m.min_rpm.max(r.min_rpm);
            m.max_rpm = m.max_rpm.min(r.max_rpm);
            if m.min_rpm > m.max_rpm {
                return Err(FeedsError::new("range outside machine RPM limits"));
            }
        }
        Ok(Self {
            profiles: snapshot,
            edge,
            beam: Cantilever::new(tool),
            modulus_mpa: engine::tool_modulus_gpa(tool) * 1000.0,
        })
    }

    pub fn station(&self, contact: Contact<'_>) -> Result<Station<'_>, FeedsError> {
        let (coverage, geometry) = match contact {
            Contact::Air => (Coverage::Air, None),
            Contact::Unresolved => (Coverage::Unresolved, None),
            Contact::Unsupported => (Coverage::Unsupported, None),
            Contact::StraightWall { width_mm, depth_mm } => {
                (Coverage::Resolved, Some(self.wall(width_mm, depth_mm)?))
            }
            Contact::Surface {
                axial_fraction,
                bands,
            } => (
                Coverage::Resolved,
                Some(self.surface(axial_fraction, bands)?),
            ),
            Contact::Lateral(bands) => (Coverage::Resolved, Some(self.bands(bands)?)),
        };
        if geometry.is_some_and(|g| {
            !positive(&[g.area, g.mean, g.max, g.effective_radius, g.peak_ratio])
                || !g.centroid.is_finite()
                || g.centroid < 0.
        }) {
            return Err(FeedsError::new("contact outside numerical range"));
        }
        Ok(Station {
            model: self,
            coverage,
            geometry,
        })
    }

    pub fn evaluate(&self, motion: Motion, contact: Contact<'_>) -> Result<Prediction, FeedsError> {
        self.station(contact)?.evaluate(motion)
    }
}

impl Station<'_> {
    pub fn evaluate(&self, motion: Motion) -> Result<Prediction, FeedsError> {
        let Motion { rpm, center_mm_min } = motion;
        let p = &self.model.profiles;
        let machine = &p.machine;
        let tool = &p.tool;
        let advance = center_mm_min / rpm / f64::from(tool.flutes);
        if !positive(&[rpm, center_mm_min, advance]) {
            return Err(FeedsError::new("expected finite positive cutting motion"));
        }
        let (torque_nm, power, spindle_range, _) = engine::spindle_capability(machine, rpm);
        let power_kw = power * machine.power_scale;
        if !positive(&[torque_nm, power_kw]) {
            return Err(FeedsError::new("invalid spindle capacity"));
        }
        let capacity = Capacity {
            min_rpm: machine.min_rpm,
            max_rpm: machine.max_rpm,
            max_feed_mm_min: machine.max_feed_mm_min,
            power_kw,
            torque_nm,
            max_thrust_n: machine.max_thrust_n,
        };
        let loads = match self.geometry {
            Some(g) => Some(self.loads(g, motion, advance)?),
            None if self.coverage == Coverage::Air => Some(Loads::default()),
            None => None,
        };
        Ok(Prediction {
            motion,
            coverage: self.coverage,
            capacity,
            spindle_range,
            advance_per_tooth_mm: advance,
            loads,
        })
    }

    fn loads(&self, g: Geometry, motion: Motion, advance: f64) -> Result<Loads, FeedsError> {
        let p = &self.model.profiles;
        let tool = &p.tool;
        let mean_chip_mm = advance * g.mean;
        let max_chip_mm = advance * g.max;
        let mrr_cm3_min = g.area * motion.center_mm_min / 1000.0;
        let power_kw = mrr_cm3_min
            * engine::specific_energy(
                &p.material,
                &p.machine,
                mean_chip_mm,
                (p.family.geometry != "drill").then_some(tool.helix_angle_deg),
            );
        let torque_nm = power_kw * TORQUE_CONSTANT / motion.rpm;
        let surface = motion.rpm * PI * (2.0 * g.effective_radius) / 1000.0;
        let mean_tangential_force_n = 60000.0 * power_kw / surface;
        let tangential_peak = mean_tangential_force_n * g.peak_ratio;
        let thrust_force_n = mean_tangential_force_n * g.thrust_ratio;
        // The scalar cutting effort remains nonzero when opposing lips
        // cancel the transverse beam load on a symmetric axial cut.
        let transverse = if g.balanced {
            0.
        } else {
            tangential_peak * RESULTANT_FORCE_FACTOR
        };
        let peak = chipwise_trig::hypot(transverse.max(tangential_peak), thrust_force_n);
        let holder_moment_n_mm = transverse * (tool.stickout_mm - g.centroid);
        let deflection_mm = transverse / self.model.modulus_mpa
            * self.model.beam.compliance(g.centroid)
            + transverse * p.machine.holder_compliance_um_per_n / 1000.0;
        let stress_mpa = self.model.beam.stress(transverse, g.centroid);
        if !positive(&[
            g.area,
            mean_chip_mm,
            max_chip_mm,
            mrr_cm3_min,
            power_kw,
            torque_nm,
            mean_tangential_force_n,
            peak,
        ]) || [
            g.centroid,
            holder_moment_n_mm,
            deflection_mm,
            stress_mpa,
            thrust_force_n,
        ]
        .iter()
        .any(|v| !v.is_finite() || *v < 0.)
        {
            return Err(FeedsError::new("load outside numerical range"));
        }
        Ok(Loads {
            area_mm2: g.area,
            mean_chip_mm,
            max_chip_mm,
            mrr_cm3_min,
            power_kw,
            torque_nm,
            mean_tangential_force_n,
            peak_resultant_force_n: peak,
            thrust_force_n,
            centroid_from_tip_mm: g.centroid,
            holder_moment_n_mm,
            deflection_mm,
            stress_mpa,
        })
    }
}
fn positive(values: &[f64]) -> bool {
    values.iter().all(|x| x.is_finite() && *x > 0.0)
}
