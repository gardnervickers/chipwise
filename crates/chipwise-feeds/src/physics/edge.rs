//! Meridional geometry for fixed-axis lateral cuts. The angular contact is
//! constant over each supplied band. Integrate its varying radius and edge
//! length analytically, including bands crossing a blend or shoulder.
use super::{FeedsError, PreparedCut, ProfileSnapshot};
use chipwise_trig::{atan2, cos, tan};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MillingEdge {
    Cylinder,
    /// Geometry supplied by sampled cutting surfaces.
    Profile,
    /// Full included angle and flat tip diameter of an axial drill.
    Drill {
        point_angle_rad: f64,
        tip_diameter_mm: f64,
    },
    /// A ball when the corner radius equals the cutter radius.
    Round {
        corner_mm: f64,
    },
    /// Cone rising from the tip to the nominal diameter, then a cylinder.
    /// Half angle is measured from the spindle axis.
    Cone {
        tip_diameter_mm: f64,
        half_angle_rad: f64,
    },
}

pub(super) struct Strip {
    pub radius_integral: f64,
    pub length: f64,
    pub max_radial_normal: f64,
}

impl MillingEdge {
    pub(super) fn resolve(p: &ProfileSnapshot) -> Result<Self, FeedsError> {
        let t = &p.tool;
        let r = t.diameter_mm / 2.;
        let corner = t.corner_radius_mm.unwrap_or_default();
        let geometry = p.family.geometry.as_str();
        if t.ballnose != (geometry == "ball") || p.family.ballnose != t.ballnose {
            return Err(FeedsError::new("inconsistent ball nose geometry"));
        }
        let cone = t.tip_diameter_mm.zip(t.included_angle_deg);
        match geometry {
            "drill" if corner == 0. => {
                let angle = t
                    .included_angle_deg
                    .ok_or_else(|| FeedsError::new("missing drill point angle"))?;
                let tip = t.tip_diameter_mm.unwrap_or(0.);
                if tip >= t.diameter_mm {
                    return Err(FeedsError::new("invalid drill tip"));
                }
                Ok(Self::Drill {
                    point_angle_rad: angle.to_radians(),
                    tip_diameter_mm: tip,
                })
            }
            "ball" if corner == 0. || corner == r => Ok(Self::Round { corner_mm: r }),
            "chamfer" | "face" if corner == 0. && cone.is_some() => {
                let (tip, angle) = cone.unwrap();
                if tip >= t.diameter_mm {
                    return Err(FeedsError::new(
                        "tip must be smaller than the cone diameter",
                    ));
                }
                Ok(Self::Cone {
                    tip_diameter_mm: tip,
                    half_angle_rad: angle.to_radians() / 2.,
                })
            }
            "face"
                if t.included_angle_deg.is_some()
                    || t.tip_diameter_mm.is_some_and(|d| d != t.diameter_mm) =>
            {
                Err(FeedsError::new(
                    "conical face mill needs a tip diameter and included angle",
                ))
            }
            "bullnose" | "face" if corner > 0. => Ok(Self::Round { corner_mm: corner }),
            "face" | "flat" if corner == 0. => Ok(Self::Cylinder),
            _ => Err(FeedsError::new(
                "unsupported or incomplete lateral cutting geometry",
            )),
        }
    }
}

impl PreparedCut {
    pub fn edge(&self) -> MillingEdge {
        self.edge
    }

    /// Radius at StockView's axial ring midpoint.
    pub fn edge_radius_mm(&self, z_mm: f64) -> Result<f64, FeedsError> {
        if !z_mm.is_finite() || z_mm < 0. {
            return Err(FeedsError::new("invalid cutting height"));
        }
        let r = self.profiles.tool.diameter_mm / 2.;
        Ok(match self.edge {
            MillingEdge::Profile => {
                return Err(FeedsError::new("radius requires the supplied profile"))
            }
            MillingEdge::Drill {
                point_angle_rad: a,
                tip_diameter_mm: d,
            } => (d / 2. + z_mm * tan(a / 2.)).min(r),
            MillingEdge::Round { corner_mm: c } if z_mm < c => {
                r - c + (z_mm * (2. * c - z_mm)).sqrt()
            }
            MillingEdge::Cone {
                tip_diameter_mm: d,
                half_angle_rad: a,
            } => (d / 2. + z_mm * tan(a)).min(r),
            _ => r,
        })
    }

    pub(super) fn strip(&self, lo: f64, hi: f64) -> Strip {
        let r = self.profiles.tool.diameter_mm / 2.;
        let h = hi - lo;
        let cylinder = Strip {
            radius_integral: r * h,
            length: h,
            max_radial_normal: 1.,
        };
        match self.edge {
            MillingEdge::Cylinder => cylinder,
            MillingEdge::Round { corner_mm: c } if lo < c => {
                // z = c (1-cos u), radial component of the surface normal = sin u.
                let end = hi.min(c);
                let x = |z: f64| (z * (2. * c - z)).sqrt();
                let (a, b) = (x(lo), x(end));
                let du = atan2(b * (c - lo) - a * (c - end), a * b + (c - lo) * (c - end));
                let arc_area = 0.5 * (c * c * du + (c - lo) * a - (c - end) * b);
                Strip {
                    radius_integral: (r - c) * (end - lo) + arc_area + r * (hi - end),
                    length: c * du + (hi - end),
                    max_radial_normal: b / c,
                }
            }
            MillingEdge::Cone {
                tip_diameter_mm: d,
                half_angle_rad: a,
            } => {
                let slope = tan(a);
                let shoulder = (r - d / 2.) / slope;
                if lo >= shoulder {
                    return cylinder;
                }
                let end = hi.min(shoulder);
                Strip {
                    radius_integral: (end - lo) * (d / 2. + lo.midpoint(end) * slope)
                        + r * (hi - end),
                    length: (end - lo) / cos(a) + (hi - end),
                    max_radial_normal: if hi > shoulder { 1. } else { cos(a) },
                }
            }
            _ => cylinder,
        }
    }
}
