//! Spindle and feed rates from a known surface contact diameter.
#![deny(missing_docs)]

use crate::FeedsError;
use std::f64::consts::PI;

/// Cutting data and machine limits for one line of a finish pass.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SurfaceRatesInput {
    /// Maximum cutting diameter in mm.
    pub nominal_diameter_mm: f64,
    /// Diameter at the intended contact, in mm. `None` uses the nominal diameter.
    pub contact_diameter_mm: Option<f64>,
    /// Requested surface speed in m/min.
    pub surface_speed_m_min: f64,
    /// Programmed feed per tooth in mm.
    pub chipload_mm: f64,
    /// Number of cutting teeth.
    pub flutes: u32,
    /// Minimum spindle speed in revolutions per minute, or zero for no floor.
    pub min_rpm: f64,
    /// Maximum spindle speed in revolutions per minute.
    pub max_rpm: f64,
    /// Maximum linear feed in mm/min.
    pub max_feed_mm_min: f64,
}

/// Programmed rates and the surface speed they achieve.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SurfaceRates {
    /// Spindle speed in revolutions per minute.
    pub rpm: f64,
    /// Programmed feed in mm/min.
    pub feed_mm_min: f64,
    /// Actual surface speed at the effective diameter in m/min.
    pub surface_speed_m_min: f64,
    /// Diameter in mm used to convert between RPM and surface speed.
    pub effective_diameter_mm: f64,
}

/// Resolve spindle RPM and feed while preserving the specified feed per tooth.
///
/// The contact diameter is twice the distance from the spindle axis to the
/// intended contact point. Spindle and linear feed caps can reduce the
/// requested surface speed. An incompatible spindle floor is an error.
pub fn surface_rates(input: SurfaceRatesInput) -> Result<SurfaceRates, FeedsError> {
    let diameter = input
        .contact_diameter_mm
        .unwrap_or(input.nominal_diameter_mm);
    for (name, value) in [
        ("nominal_diameter_mm", input.nominal_diameter_mm),
        ("contact_diameter_mm", diameter),
        ("surface_speed_m_min", input.surface_speed_m_min),
        ("chipload_mm", input.chipload_mm),
        ("max_rpm", input.max_rpm),
        ("max_feed_mm_min", input.max_feed_mm_min),
    ] {
        if !value.is_finite() || value <= 0.0 {
            return Err(FeedsError::new(format!(
                "{name} must be finite and positive"
            )));
        }
    }
    if diameter > input.nominal_diameter_mm {
        return Err(FeedsError::new(
            "contact_diameter_mm exceeds nominal_diameter_mm",
        ));
    }
    if input.flutes == 0 || !input.min_rpm.is_finite() || input.min_rpm < 0.0 {
        return Err(FeedsError::new(
            "flutes must be positive and min_rpm finite and nonnegative",
        ));
    }

    let travel_per_rev = input.chipload_mm * f64::from(input.flutes);
    let circumference_m = diameter * (PI / 1000.0);
    let rpm = (input.surface_speed_m_min / circumference_m)
        .min(input.max_rpm)
        .min(input.max_feed_mm_min / travel_per_rev);
    if rpm < input.min_rpm {
        return Err(FeedsError::new(
            "surface speed or machine caps require RPM below min_rpm",
        ));
    }
    let feed_mm_min = rpm * travel_per_rev;
    let surface_speed_m_min = rpm * circumference_m;
    if [rpm, feed_mm_min, surface_speed_m_min]
        .iter()
        .any(|value| !value.is_finite() || *value <= 0.0)
    {
        return Err(FeedsError::new(
            "surface rates are outside the finite numeric range",
        ));
    }
    Ok(SurfaceRates {
        rpm,
        feed_mm_min,
        surface_speed_m_min,
        effective_diameter_mm: diameter,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input() -> SurfaceRatesInput {
        SurfaceRatesInput {
            nominal_diameter_mm: 10.0,
            contact_diameter_mm: None,
            surface_speed_m_min: 80.0,
            chipload_mm: 0.025,
            flutes: 4,
            min_rpm: 1000.0,
            max_rpm: 12_000.0,
            max_feed_mm_min: 2000.0,
        }
    }

    #[test]
    fn contact_diameter_changes_rpm_and_feed_at_constant_surface_speed() {
        let nominal = surface_rates(input()).unwrap();
        let contact = surface_rates(SurfaceRatesInput {
            contact_diameter_mm: Some(5.0),
            ..input()
        })
        .unwrap();
        assert_eq!(nominal.effective_diameter_mm, 10.0);
        assert_eq!(contact.effective_diameter_mm, 5.0);
        assert_eq!(contact.rpm, 2.0 * nominal.rpm);
        assert_eq!(contact.feed_mm_min, 2.0 * nominal.feed_mm_min);
        assert!((contact.surface_speed_m_min - 80.0).abs() < 1e-12);
    }

    #[test]
    fn respects_spindle_and_feed_limits_and_rejects_invalid_contact() {
        let capped = SurfaceRatesInput {
            contact_diameter_mm: Some(2.0),
            max_rpm: 8000.0,
            ..input()
        };
        assert_eq!(surface_rates(capped).unwrap().rpm, 8000.0);
        let feed_capped = SurfaceRatesInput {
            max_feed_mm_min: 500.0,
            ..capped
        };
        let rates = surface_rates(feed_capped).unwrap();
        assert_eq!(rates.rpm, 5000.0);
        assert_eq!(rates.feed_mm_min, 500.0);
        assert!(surface_rates(SurfaceRatesInput {
            min_rpm: 6000.0,
            ..feed_capped
        })
        .is_err());
        for contact in [0.0, 11.0, f64::NAN, f64::INFINITY] {
            assert!(surface_rates(SurfaceRatesInput {
                contact_diameter_mm: Some(contact),
                ..capped
            })
            .is_err());
        }
    }
}
