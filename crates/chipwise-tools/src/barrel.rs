//! Validation and derived dimensions for native circle-segment geometry.
#![deny(missing_docs)]

use std::fmt;

use crate::{BarrelKind, Geometry};

/// Diameters of a validated circle-segment catalog profile, in millimetres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BarrelDiameters {
    /// Largest diameter of the cutting body.
    pub maximum: f64,
    /// Diameter at the programmed tool tip.
    pub tip: f64,
}

/// A missing or incompatible dimension in a circle-segment catalog entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BarrelGeometryError {
    /// Qualified catalog field with the missing or invalid input.
    pub field: &'static str,
    /// Reason the input cannot describe the circle segment.
    pub message: &'static str,
}

impl fmt::Display for BarrelGeometryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.field, self.message)
    }
}

impl std::error::Error for BarrelGeometryError {}

impl Geometry {
    /// Validate the circle-segment dimensions and derive its tip and maximum diameter.
    ///
    /// A taper derives its maximum diameter, a lens has zero tip diameter,
    /// and a tangent needs either diameter to derive the other. Redundant
    /// dimensions must agree within floating-point geometry tolerance.
    pub fn barrel_diameters(&self) -> Result<BarrelDiameters, BarrelGeometryError> {
        let barrel = self.barrel.ok_or_else(|| {
            invalid(
                "geometry.barrel",
                "Enter the form and dimensions of the barrel.",
            )
        })?;
        let flute = positive(self.flute_length, "geometry.flute_length")?;
        let radius = positive(
            Some(barrel.profile_radius),
            "geometry.barrel.profile_radius",
        )?;
        let zone = positive(
            Some(barrel.contact_zone_length),
            "geometry.barrel.contact_zone_length",
        )?;
        let corner = self.corner_radius.unwrap_or(0.0);
        if !corner.is_finite() || corner < 0.0 || corner >= radius {
            return Err(invalid(
                "geometry.corner_radius",
                "The blend radius must be nonnegative and smaller than the barrel radius.",
            ));
        }
        if self
            .tip_diameter
            .is_some_and(|tip| !tip.is_finite() || tip < 0.0)
        {
            return Err(invalid(
                "geometry.tip_diameter",
                "The tip diameter must be finite and nonnegative.",
            ));
        }
        if self.diameter.is_some() {
            positive(self.diameter, "geometry.diameter")?;
        }
        if barrel.form != BarrelKind::Tangent && barrel.crown_height.is_some() {
            return Err(invalid(
                "geometry.barrel.crown_height",
                "Only the tangent form has a crown height.",
            ));
        }
        if barrel.form != BarrelKind::Taper && self.taper_angle.is_some_and(|angle| angle != 0.0) {
            return Err(invalid(
                "geometry.taper_angle",
                "Only the taper form has a taper angle.",
            ));
        }

        let (tip, maximum, arc_length) = match barrel.form {
            BarrelKind::Tangent => {
                let crown = barrel.crown_height.filter(|crown| {
                    crown.is_finite() && (corner..=flute).contains(crown) && *crown < radius
                }).ok_or_else(|| invalid(
                    "geometry.barrel.crown_height",
                    "The crown must be above the bottom blend, within the flutes, and below the barrel radius.",
                ))?;
                let distance = radius - corner;
                let rise = crown - corner;
                if rise >= distance {
                    return Err(invalid(
                        "geometry.barrel.crown_height",
                        "The flank radius and crown height cannot meet the bottom blend.",
                    ));
                }
                let upper = flute - crown;
                let lower_sine = rise / distance;
                let upper_sine = upper / radius;
                let radial_run =
                    corner + sagitta(distance, lower_sine, chord_cosine(distance, rise));
                let maximum = self
                    .diameter
                    .or_else(|| self.tip_diameter.map(|tip| tip + 2.0 * radial_run))
                    .ok_or_else(|| {
                        invalid(
                            "geometry.diameter",
                            "Enter the maximum diameter or tip diameter.",
                        )
                    })?;
                let tip = maximum - 2.0 * radial_run;
                if !tip.is_finite() || tip < 0.0 {
                    return Err(invalid(
                        "geometry.diameter",
                        "The cutting diameter is too small for the blend and crown.",
                    ));
                }
                if upper > radius
                    || maximum / 2.0 < sagitta(radius, upper_sine, chord_cosine(radius, upper))
                {
                    return Err(invalid(
                        "geometry.flute_length",
                        "The tangent profile reaches past the usable flank or crosses the axis.",
                    ));
                }
                (
                    tip,
                    maximum,
                    radius * (lower_sine.asin() + upper_sine.asin()),
                )
            }
            BarrelKind::Taper => {
                let tip = self.tip_diameter.ok_or_else(|| {
                    invalid(
                        "geometry.tip_diameter",
                        "Enter the taper barrel's tip diameter.",
                    )
                })?;
                let angle = self
                    .taper_angle
                    .filter(|angle| angle.is_finite() && *angle > 0.0 && *angle < 90.0)
                    .ok_or_else(|| {
                        invalid(
                            "geometry.taper_angle",
                            "Enter an angle to the axis between zero and 90 degrees.",
                        )
                    })?
                    .to_radians();
                let (sine, cosine) = angle.sin_cos();
                let distance = radius - corner;
                let rise = flute + radius * sine - corner;
                if rise >= distance || rise <= distance * sine {
                    return Err(invalid(
                        "geometry.flute_length",
                        "The flute end must lie between the bottom blend and the virtual cone crown.",
                    ));
                }
                let lower_sine = rise / distance;
                let lower_cosine = chord_cosine(distance, rise);
                let radial_run = corner * lower_cosine
                    + radius * (lower_sine - sine) * (lower_sine + sine) / (cosine + lower_cosine);
                (
                    tip,
                    tip + 2.0 * radial_run,
                    radius * (lower_sine.asin() - angle),
                )
            }
            BarrelKind::Lens => {
                let maximum = positive(self.diameter, "geometry.diameter")?;
                let flank = maximum / 2.0;
                if radius < flank {
                    return Err(invalid(
                        "geometry.barrel.profile_radius",
                        "The lens radius must be at least half the cutter diameter.",
                    ));
                }
                if corner >= flank {
                    return Err(invalid(
                        "geometry.corner_radius",
                        "The lens blend must be smaller than half the cutter diameter.",
                    ));
                }
                let distance = radius - corner;
                let radial = flank - corner;
                let ratio = radial / distance;
                let shoulder = corner + sagitta(distance, ratio, chord_cosine(distance, radial));
                if shoulder - flute > 8.0 * f64::EPSILON * flute {
                    return Err(invalid(
                        "geometry.flute_length",
                        "The flute length must contain the lens and its blend.",
                    ));
                }
                (0.0, maximum, radius * ratio.asin())
            }
        };
        positive(Some(maximum), "geometry.diameter")?;
        agrees(self.diameter, maximum, "geometry.diameter")?;
        agrees(self.tip_diameter, tip, "geometry.tip_diameter")?;
        if !arc_length.is_finite() || arc_length <= 0.0 || zone > arc_length + tolerance(arc_length)
        {
            return Err(invalid(
                "geometry.barrel.contact_zone_length",
                "The contact zone must fit within the main barrel arc.",
            ));
        }
        Ok(BarrelDiameters { maximum, tip })
    }
}

fn invalid(field: &'static str, message: &'static str) -> BarrelGeometryError {
    BarrelGeometryError { field, message }
}

fn positive(value: Option<f64>, field: &'static str) -> Result<f64, BarrelGeometryError> {
    value
        .filter(|value| value.is_finite() && *value > 0.0)
        .ok_or_else(|| invalid(field, "Enter a finite dimension greater than zero."))
}

fn agrees(given: Option<f64>, actual: f64, field: &'static str) -> Result<(), BarrelGeometryError> {
    if given.is_some_and(|value| (value - actual).abs() > tolerance(actual)) {
        Err(invalid(
            field,
            "The diameter disagrees with the barrel profile dimensions.",
        ))
    } else {
        Ok(())
    }
}

fn tolerance(length: f64) -> f64 {
    1e-9 * length.max(1.0)
}

fn chord_cosine(radius: f64, offset: f64) -> f64 {
    (radius - offset).sqrt() * (radius + offset).sqrt() / radius
}

fn sagitta(radius: f64, ratio: f64, conjugate: f64) -> f64 {
    radius * ratio * ratio / (1.0 + conjugate)
}
