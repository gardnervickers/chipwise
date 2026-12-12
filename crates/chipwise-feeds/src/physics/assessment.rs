//! Limits apply to the achieved motion and peak chip, independent of search policy.
use super::{Coverage, Prediction};
use crate::{CommandStatus, FeedsError};

/// Omit process limits that do not apply. Machine limits always apply.
#[derive(Clone, Copy, Debug, Default, serde::Serialize)]
pub struct Limits {
    pub min_chip_mm: Option<f64>,
    pub max_chip_mm: Option<f64>,
    pub max_force_n: Option<f64>,
    pub max_deflection_mm: Option<f64>,
    pub max_stress_mpa: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LimitId {
    MinRpm,
    MaxRpm,
    CenterFeedMmMin,
    PowerKw,
    TorqueNm,
    ThrustN,
    MinPeakChipMm,
    MaxPeakChipMm,
    PeakResultantForceN,
    DeflectionMm,
    StressMpa,
}

#[derive(Clone, Copy, Debug, serde::Serialize)]
pub struct Margin {
    pub id: LimitId,
    pub bound: f64,
    /// Unknown when contact cannot be evaluated.
    pub actual: Option<f64>,
}

impl Margin {
    /// Native units of the limit. A negative value violates the bound.
    pub fn slack(&self) -> Option<f64> {
        self.actual.map(|value| match self.id {
            LimitId::MinRpm | LimitId::MinPeakChipMm => value - self.bound,
            _ => self.bound - value,
        })
    }
}

#[derive(Debug)]
pub struct Assessment {
    /// Known violations take precedence over unknown loads.
    pub status: CommandStatus,
    pub margins: Vec<Margin>,
}

impl Assessment {
    /// Tightest known check by fractional slack, with ties in evaluation order.
    /// This ranks proximity to a bound, not sensitivity to a feed change.
    pub fn controlling(&self) -> Option<&Margin> {
        self.margins
            .iter()
            .filter_map(|m| Some((m, m.slack()? / m.bound)))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(margin, _)| margin)
    }
}

impl Prediction {
    pub fn assess(&self, limits: &Limits) -> Result<Assessment, FeedsError> {
        use LimitId::*;
        if matches!((limits.min_chip_mm, limits.max_chip_mm), (Some(lo), Some(hi)) if lo > hi) {
            return Err(FeedsError::new("minimum chip exceeds maximum chip"));
        }

        let mut margins = Vec::with_capacity(10);
        let mut check = |id, bound: f64, actual: Option<f64>| {
            if !bound.is_finite() || bound <= 0.0 {
                return Err(FeedsError::new(format!(
                    "{id:?} bound must be finite and positive"
                )));
            }
            if actual.is_some_and(|a| !a.is_finite() || a < 0.0) {
                return Err(FeedsError::new(format!("{id:?} invalid prediction")));
            }
            margins.push(Margin { id, bound, actual });
            Ok(())
        };

        let cap = &self.capacity;
        check(MinRpm, cap.min_rpm, Some(self.motion.rpm))?;
        check(MaxRpm, cap.max_rpm, Some(self.motion.rpm))?;
        check(
            CenterFeedMmMin,
            cap.max_feed_mm_min,
            Some(self.motion.center_mm_min),
        )?;
        let load = self
            .loads
            .as_ref()
            .filter(|_| matches!(self.coverage, Coverage::Resolved | Coverage::Air));
        check(PowerKw, cap.power_kw, load.map(|l| l.power_kw))?;
        check(TorqueNm, cap.torque_nm, load.map(|l| l.torque_nm))?;
        if let Some(limit) = cap.max_thrust_n {
            check(ThrustN, limit, load.map(|l| l.thrust_force_n))?;
        }
        for (id, bound, actual) in [
            (
                MinPeakChipMm,
                limits.min_chip_mm,
                load.map(|l| l.max_chip_mm),
            ),
            (
                MaxPeakChipMm,
                limits.max_chip_mm,
                load.map(|l| l.max_chip_mm),
            ),
            (
                PeakResultantForceN,
                limits.max_force_n,
                load.map(|l| l.peak_resultant_force_n),
            ),
            (
                DeflectionMm,
                limits.max_deflection_mm,
                load.map(|l| l.deflection_mm),
            ),
            (StressMpa, limits.max_stress_mpa, load.map(|l| l.stress_mpa)),
        ] {
            if let Some(value) = bound {
                check(id, value, actual)?;
            }
        }
        // A chip floor has no meaning while the tool is clear of stock.
        if matches!(self.coverage, Coverage::Air) {
            margins.retain(|m| m.id != MinPeakChipMm);
        }
        let status = if margins.iter().any(|m| m.slack().is_some_and(|s| s < 0.0)) {
            CommandStatus::ExceedsLimits
        } else if load.is_none() {
            CommandStatus::Unmodeled
        } else {
            CommandStatus::WithinLimits
        };
        Ok(Assessment { status, margins })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::physics::{tests::profiles, Contact, Motion, PreparedCut};

    fn predict(contact: Contact<'_>, feed: f64) -> Prediction {
        let mut profile = profiles();
        profile.machine.max_feed_mm_min = 500.0;
        PreparedCut::new(&profile, None)
            .unwrap()
            .evaluate(
                Motion {
                    rpm: 2000.0,
                    center_mm_min: feed,
                },
                contact,
            )
            .unwrap()
    }

    #[test]
    fn unknown_contact_keeps_known_violations_and_marks_missing_checks() {
        for contact in [Contact::Unresolved, Contact::Unsupported] {
            let result = predict(contact, 120.0).assess(&Limits::default()).unwrap();
            assert_eq!(result.status, CommandStatus::Unmodeled);
            assert_eq!(
                result
                    .margins
                    .iter()
                    .filter(|m| m.slack().is_none())
                    .count(),
                2
            );
        }
        let result = predict(Contact::Unresolved, 550.0)
            .assess(&Limits::default())
            .unwrap();
        assert_eq!(result.status, CommandStatus::ExceedsLimits);
        let control = result.controlling().unwrap();
        assert_eq!(control.id, LimitId::CenterFeedMmMin);
        assert_eq!(control.slack(), Some(-50.0));
    }

    #[test]
    fn spindle_and_power_margins_have_physical_units() {
        let mut cut = predict(
            Contact::StraightWall {
                width_mm: 1.0,
                depth_mm: 1.0,
            },
            120.0,
        );
        let load = cut.loads.as_ref().unwrap();
        cut.capacity.min_rpm = 2100.0;
        cut.capacity.power_kw = load.power_kw / 2.0;
        cut.capacity.torque_nm = load.torque_nm / 4.0;
        let result = cut.assess(&Limits::default()).unwrap();
        let slack = |id| {
            result
                .margins
                .iter()
                .find(|m| m.id == id)
                .unwrap()
                .slack()
                .unwrap()
        };
        assert_eq!(result.status, CommandStatus::ExceedsLimits);
        assert_eq!(slack(LimitId::MinRpm), -100.0);
        assert_eq!(slack(LimitId::PowerKw), -cut.capacity.power_kw);
        assert_eq!(
            slack(LimitId::TorqueNm),
            cut.capacity.torque_nm - load.torque_nm
        );
        assert_eq!(result.controlling().unwrap().id, LimitId::TorqueNm);
    }

    #[test]
    fn chip_floor_applies_only_while_cutting_and_all_overloads_are_visible() {
        let prediction = predict(
            Contact::StraightWall {
                width_mm: 1.0,
                depth_mm: 1.0,
            },
            120.0,
        );
        let load = prediction.loads.as_ref().unwrap();
        let mut limits = Limits {
            min_chip_mm: Some(load.max_chip_mm),
            max_chip_mm: Some(load.max_chip_mm),
            ..Limits::default()
        };
        assert_eq!(
            prediction.assess(&limits).unwrap().status,
            CommandStatus::WithinLimits
        );
        limits.max_chip_mm = None;
        limits.min_chip_mm = Some(2.0 * load.max_chip_mm);
        limits.max_force_n = Some(load.peak_resultant_force_n / 2.0);
        limits.max_deflection_mm = Some(load.deflection_mm / 2.0);
        limits.max_stress_mpa = Some(load.stress_mpa / 2.0);
        let result = prediction.assess(&limits).unwrap();
        assert_eq!(result.status, CommandStatus::ExceedsLimits);
        assert_eq!(
            result.controlling().unwrap().id,
            LimitId::PeakResultantForceN
        );
        assert_eq!(
            result
                .margins
                .iter()
                .filter(|m| m.slack().unwrap() < 0.0)
                .count(),
            4
        );
        let air = predict(Contact::Air, 500.0);
        assert_eq!(
            air.assess(&limits).unwrap().status,
            CommandStatus::WithinLimits
        );
        for invalid in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            limits.min_chip_mm = Some(invalid);
            assert!(air.assess(&limits).is_err());
        }
        limits.min_chip_mm = Some(0.1);
        limits.max_chip_mm = Some(0.01);
        assert!(air.assess(&limits).is_err());
    }
}
