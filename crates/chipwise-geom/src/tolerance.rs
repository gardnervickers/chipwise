//! Planning tolerance budgets and measured deviations, all in millimetres.

use serde::{Deserialize, Serialize, de};
use std::fmt;

/// The stages that spend the planning tolerance budget.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToleranceStage {
    /// Tessellation of the design geometry.
    Tessellation,
    /// Contact sampling.
    Contact,
    /// Tool-axis interpolation, expressed as a linear deviation.
    Orientation,
    /// Arc fitting and smoothing.
    Fitting,
    /// Postprocessor rounding.
    Post,
}

impl ToleranceStage {
    /// All stages in budget and error-reporting order.
    pub const ALL: [Self; 5] = [
        Self::Tessellation,
        Self::Contact,
        Self::Orientation,
        Self::Fitting,
        Self::Post,
    ];
}

/// An invalid budget or deviation in millimetres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ToleranceInputError {
    /// The total budget is non-finite or non-positive.
    InvalidTotal(f64),
    /// A stage budget is non-finite or non-positive.
    InvalidShare(ToleranceStage, f64),
    /// The sum of the stage budgets is greater than the total budget.
    SharesExceedTotal {
        /// Sum of the shares.
        sum: f64,
        /// Total budget.
        total: f64,
    },
    /// A stage deviation is non-finite or negative.
    InvalidDeviation(ToleranceStage, f64),
}

impl fmt::Display for ToleranceInputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::InvalidTotal(total) => {
                write!(
                    f,
                    "tolerance total must be finite and positive, got {total} mm"
                )
            }
            Self::InvalidShare(stage, share) => write!(
                f,
                "{stage:?} tolerance share must be finite and positive, got {share} mm"
            ),
            Self::SharesExceedTotal { sum, total } => {
                write!(
                    f,
                    "tolerance shares sum to {sum} mm, exceeding the {total} mm total"
                )
            }
            Self::InvalidDeviation(stage, deviation) => write!(
                f,
                "{stage:?} deviation must be finite and non-negative, got {deviation} mm"
            ),
        }
    }
}

impl std::error::Error for ToleranceInputError {}

/// The allowed total deviation and the portion allocated to each stage.
///
/// On the wire, `shares` is an object with one field per stage, all required.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "BudgetData", into = "BudgetData")]
pub struct ToleranceBudget {
    total: f64,
    shares: [f64; 5],
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct BudgetData {
    total: f64,
    shares: StageValues,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StageValues {
    tessellation: f64,
    contact: f64,
    orientation: f64,
    fitting: f64,
    post: f64,
}

impl From<[f64; 5]> for StageValues {
    fn from([tessellation, contact, orientation, fitting, post]: [f64; 5]) -> Self {
        Self {
            tessellation,
            contact,
            orientation,
            fitting,
            post,
        }
    }
}

impl From<StageValues> for [f64; 5] {
    fn from(values: StageValues) -> Self {
        [
            values.tessellation,
            values.contact,
            values.orientation,
            values.fitting,
            values.post,
        ]
    }
}

impl From<ToleranceBudget> for BudgetData {
    fn from(budget: ToleranceBudget) -> Self {
        Self {
            total: budget.total,
            shares: budget.shares.into(),
        }
    }
}

impl TryFrom<BudgetData> for ToleranceBudget {
    type Error = ToleranceInputError;

    fn try_from(data: BudgetData) -> Result<Self, Self::Error> {
        Self::new(data.total, data.shares.into())
    }
}

impl ToleranceBudget {
    /// Creates a budget from a total and shares in [`ToleranceStage::ALL`] order.
    ///
    /// The total and all shares must be finite and positive. Shares may leave
    /// part of the total unallocated.
    pub fn new(total: f64, shares: [f64; 5]) -> Result<Self, ToleranceInputError> {
        if !total.is_finite() || total <= 0.0 {
            return Err(ToleranceInputError::InvalidTotal(total));
        }
        for (stage, share) in ToleranceStage::ALL.into_iter().zip(shares) {
            if !share.is_finite() || share <= 0.0 {
                return Err(ToleranceInputError::InvalidShare(stage, share));
            }
        }
        let sum = sum_stages(shares);
        if sum > total {
            return Err(ToleranceInputError::SharesExceedTotal { sum, total });
        }
        Ok(Self { total, shares })
    }

    /// Returns the standard 0.010 mm finishing budget.
    pub const fn finishing() -> Self {
        Self {
            total: 0.010,
            shares: [0.003, 0.003, 0.002, 0.001, 0.001],
        }
    }

    /// Returns the standard 0.05 mm roughing budget.
    pub const fn roughing() -> Self {
        Self {
            total: 0.05,
            shares: [0.015, 0.015, 0.010, 0.005, 0.005],
        }
    }

    /// Scales the stage shares and any unallocated portion to a new total.
    ///
    /// Returns an error for an invalid total or if the scaled shares cannot
    /// form a positive partition at floating-point precision.
    pub fn scaled_to(&self, total: f64) -> Result<Self, ToleranceInputError> {
        if !total.is_finite() || total <= 0.0 {
            return Err(ToleranceInputError::InvalidTotal(total));
        }
        let factor = total / self.total;
        let mut shares = if factor.is_normal() {
            self.shares.map(|share| share * factor)
        } else {
            self.shares.map(|share| (share / self.total) * total)
        };
        if sum_stages(shares) > total {
            // Round the largest share down to absorb any accumulated rounding.
            let largest = shares
                .iter()
                .enumerate()
                .max_by(|(_, a), (_, b)| a.total_cmp(b))
                .map_or(0, |(index, _)| index);
            let share = std::mem::replace(&mut shares[largest], 0.0);
            shares[largest] = (total - sum_stages(shares)).min(share);
            if sum_stages(shares) > total {
                shares[largest] = shares[largest].next_down();
            }
        }
        Self::new(total, shares)
    }

    /// Returns the budget for a stage in millimetres.
    pub fn share(&self, stage: ToleranceStage) -> f64 {
        self.shares[stage as usize]
    }

    /// Returns the total budget in millimetres.
    pub fn total(&self) -> f64 {
        self.total
    }
}

/// A measured deviation that exceeds a stage or total budget.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ToleranceExceeded {
    /// The first exceeded stage, or `None` for a total overrun.
    pub stage: Option<ToleranceStage>,
    /// Measured deviation in millimetres.
    pub used: f64,
    /// Allowed deviation in millimetres.
    pub allowed: f64,
}

impl fmt::Display for ToleranceExceeded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.stage {
            Some(stage) => write!(f, "{stage:?} tolerance")?,
            None => write!(f, "total tolerance")?,
        }
        write!(
            f,
            " exceeded: used {} mm, allowed {} mm",
            self.used, self.allowed
        )
    }
}

impl std::error::Error for ToleranceExceeded {}

/// Measured tolerance use, as the maximum deviation of each stage.
///
/// The default has zero deviation in every stage. On the wire, omitted stages
/// in the `used` object also default to zero.
#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToleranceUse {
    #[serde(
        serialize_with = "serialize_stages",
        deserialize_with = "deserialize_deviations"
    )]
    used: [f64; 5],
}

impl ToleranceUse {
    /// Records the maximum deviation observed for a stage in millimetres.
    ///
    /// Returns an error for a negative or non-finite deviation.
    pub fn record(
        &mut self,
        stage: ToleranceStage,
        deviation: f64,
    ) -> Result<(), ToleranceInputError> {
        if !deviation.is_finite() || deviation < 0.0 {
            return Err(ToleranceInputError::InvalidDeviation(stage, deviation));
        }
        let used = &mut self.used[stage as usize];
        if deviation > *used {
            *used = deviation;
        }
        Ok(())
    }

    /// Returns the maximum deviation observed for a stage in millimetres.
    pub fn used(&self, stage: ToleranceStage) -> f64 {
        self.used[stage as usize]
    }

    /// Returns the sum of the maximum deviations across stages, in millimetres.
    pub fn total(&self) -> f64 {
        sum_stages(self.used)
    }

    /// Combines measurements by taking the larger deviation in each stage.
    pub fn merge(&mut self, other: &Self) {
        for (used, other) in self.used.iter_mut().zip(other.used) {
            *used = used.max(other);
        }
    }

    /// Checks stage limits in budget order, then checks the total limit.
    pub fn check(&self, budget: &ToleranceBudget) -> Result<(), ToleranceExceeded> {
        for stage in ToleranceStage::ALL {
            let used = self.used(stage);
            let allowed = budget.share(stage);
            if used > allowed {
                return Err(ToleranceExceeded {
                    stage: Some(stage),
                    used,
                    allowed,
                });
            }
        }
        let used = self.total();
        let allowed = budget.total();
        if used > allowed {
            return Err(ToleranceExceeded {
                stage: None,
                used,
                allowed,
            });
        }
        Ok(())
    }
}

fn serialize_stages<S: serde::Serializer>(
    stages: &[f64; 5],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    StageValues::from(*stages).serialize(serializer)
}

fn deserialize_deviations<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<[f64; 5], D::Error> {
    #[derive(Default, Deserialize)]
    #[serde(default, deny_unknown_fields)]
    struct MeasuredStages {
        tessellation: f64,
        contact: f64,
        orientation: f64,
        fitting: f64,
        post: f64,
    }
    let MeasuredStages {
        tessellation,
        contact,
        orientation,
        fitting,
        post,
    } = MeasuredStages::deserialize(deserializer)?;
    let deviations = [tessellation, contact, orientation, fitting, post];
    let mut usage = ToleranceUse::default();
    for (stage, deviation) in ToleranceStage::ALL.into_iter().zip(deviations) {
        usage.record(stage, deviation).map_err(de::Error::custom)?;
    }
    Ok(usage.used)
}

// Compensated sum in stage order so decimal splits aren't rejected because of
// intermediate rounding (for example, the standard finishing split).
fn sum_stages(values: [f64; 5]) -> f64 {
    let mut sum: f64 = 0.0;
    let mut correction = 0.0;
    for value in values {
        let next = sum + value;
        if !next.is_finite() {
            return next;
        }
        correction += if sum >= value {
            (sum - next) + value
        } else {
            (value - next) + sum
        };
        sum = next;
    }
    sum + correction
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_allocate_the_full_budget() {
        for budget in [ToleranceBudget::finishing(), ToleranceBudget::roughing()] {
            let shares = ToleranceStage::ALL.map(|stage| budget.share(stage));
            assert_eq!(sum_stages(shares), budget.total());
            assert_eq!(ToleranceBudget::new(budget.total(), shares), Ok(budget));
        }
    }

    #[test]
    fn scaling_keeps_stage_proportions_and_unallocated_headroom() {
        let finishing = ToleranceBudget::finishing();
        assert_eq!(finishing.scaled_to(0.05), Ok(ToleranceBudget::roughing()));
        let scaled = finishing.scaled_to(0.015).unwrap();
        let shares = ToleranceStage::ALL.map(|stage| scaled.share(stage));
        assert_eq!(sum_stages(shares), scaled.total());
        for (share, expected) in shares
            .into_iter()
            .zip([0.0045, 0.0045, 0.003, 0.0015, 0.0015])
        {
            assert!((share - expected).abs() <= scaled.total() * f64::EPSILON);
        }

        let budget = ToleranceBudget::new(16.0, [1.0, 2.0, 3.0, 4.0, 5.0]).unwrap();
        let scaled = budget.scaled_to(8.0).unwrap();
        assert_eq!(scaled.total(), 8.0);
        assert_eq!(
            ToleranceStage::ALL.map(|stage| scaled.share(stage)),
            [0.5, 1.0, 1.5, 2.0, 2.5]
        );
    }

    #[test]
    fn use_is_maximum_within_each_stage_and_additive_across_stages() {
        let mut usage = ToleranceUse::default();
        usage.record(ToleranceStage::Contact, 0.002).unwrap();
        usage.record(ToleranceStage::Contact, 0.001).unwrap();

        let mut other = ToleranceUse::default();
        other.record(ToleranceStage::Contact, 0.001).unwrap();
        other.record(ToleranceStage::Post, 0.001).unwrap();
        usage.merge(&other);
        assert_eq!(usage.used(ToleranceStage::Contact), 0.002);
        assert_eq!(usage.used(ToleranceStage::Post), 0.001);
        assert_eq!(usage.total(), 0.003);
    }

    #[test]
    fn check_accepts_limits_and_reports_the_first_exceeded_stage() {
        let budget = ToleranceBudget::finishing();
        let mut usage = ToleranceUse::default();
        for stage in ToleranceStage::ALL {
            usage.record(stage, budget.share(stage)).unwrap();
        }
        assert_eq!(usage.check(&budget), Ok(()));

        for stage in ToleranceStage::ALL.into_iter().rev() {
            usage.record(stage, 0.004).unwrap();
            assert_eq!(
                usage.check(&budget),
                Err(ToleranceExceeded {
                    stage: Some(stage),
                    used: 0.004,
                    allowed: budget.share(stage),
                })
            );
        }
    }

    #[test]
    fn check_reports_a_total_overrun() {
        // Public construction prevents shares from summing above the total.
        // Use an inconsistent budget here to exercise the defensive total check.
        let budget = ToleranceBudget {
            total: 4.0,
            shares: [1.0; 5],
        };
        let usage = ToleranceUse { used: [1.0; 5] };
        assert_eq!(
            usage.check(&budget),
            Err(ToleranceExceeded {
                stage: None,
                used: 5.0,
                allowed: 4.0
            })
        );
    }

    #[test]
    fn serde_round_trips_and_uses_lowercase_stage_names() {
        let budget = ToleranceBudget::finishing();
        let mut usage = ToleranceUse::default();
        usage.record(ToleranceStage::Orientation, 0.0015).unwrap();
        let value = (budget, usage, ToleranceStage::ALL);
        let json = serde_json::to_string(&value).unwrap();
        let decoded: (ToleranceBudget, ToleranceUse, [ToleranceStage; 5]) =
            serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, value);
        assert!(json.contains(r#""shares":{"tessellation":0.003"#));
        assert!(json.contains(r#""used":{"tessellation":0.0"#));
        assert!(json.ends_with(r#"["tessellation","contact","orientation","fitting","post"]]"#));

        let exceeded = ToleranceExceeded {
            stage: Some(ToleranceStage::Post),
            used: 0.002,
            allowed: 0.001,
        };
        let json = serde_json::to_string(&exceeded).unwrap();
        assert_eq!(
            serde_json::from_str::<ToleranceExceeded>(&json).unwrap(),
            exceeded
        );
    }

    #[test]
    fn serde_freezes_the_ordered_budget_and_usage_objects() {
        let budget = r#"{"total":0.01,"shares":{"tessellation":0.003,"contact":0.003,"orientation":0.002,"fitting":0.001,"post":0.001}}"#;
        let used = r#"{"used":{"tessellation":0.0,"contact":0.0,"orientation":0.0,"fitting":0.0,"post":0.0}}"#;
        assert_eq!(
            serde_json::to_string(&ToleranceBudget::finishing()).unwrap(),
            budget
        );
        assert_eq!(
            serde_json::to_string(&ToleranceUse::default()).unwrap(),
            used
        );
        assert_eq!(
            serde_json::from_str::<ToleranceBudget>(budget).unwrap(),
            ToleranceBudget::finishing()
        );
        assert_eq!(
            serde_json::from_str::<ToleranceUse>(r#"{"used":{}}"#).unwrap(),
            ToleranceUse::default()
        );
    }

    #[test]
    fn serde_checks_outer_and_inner_fields_and_stage_values() {
        for budget in [
            r#"{"total":0.01,"shares":{"tessellation":0.003,"contact":0.003,"orientation":0.002,"fitting":0.001}}"#,
            r#"{"total":0.01,"shares":{"tessellation":0.003,"contact":0.003,"orientation":0.002,"fitting":0.001,"post":0.001,"wrong":0.0}}"#,
            r#"{"total":0.01,"shares":{"tessellation":0.003,"contact":0.003,"orientation":0.002,"fitting":0.001,"post":0.001},"wrong":0.0}"#,
        ] {
            assert!(serde_json::from_str::<ToleranceBudget>(budget).is_err());
        }
        for usage in [
            r#"{"used":{"wrong":0.0}}"#,
            r#"{"used":{},"wrong":0.0}"#,
            r#"{"used":{"contact":-0.001}}"#,
        ] {
            assert!(serde_json::from_str::<ToleranceUse>(usage).is_err());
        }
    }

    #[test]
    fn invalid_inputs_are_rejected() {
        let budget = ToleranceBudget::roughing();
        for invalid in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(matches!(
                ToleranceBudget::new(invalid, [1.0; 5]),
                Err(ToleranceInputError::InvalidTotal(_))
            ));
            assert!(matches!(
                budget.scaled_to(invalid),
                Err(ToleranceInputError::InvalidTotal(_))
            ));
            assert!(matches!(
                ToleranceBudget::new(5.0, [1.0, invalid, 1.0, 1.0, 1.0]),
                Err(ToleranceInputError::InvalidShare(
                    ToleranceStage::Contact,
                    _
                ))
            ));
        }
        assert!(matches!(
            ToleranceBudget::new(4.0, [1.0; 5]),
            Err(ToleranceInputError::SharesExceedTotal { .. })
        ));
        let mut usage = ToleranceUse::default();
        for invalid in [-1.0, f64::NAN, f64::INFINITY] {
            assert!(matches!(
                usage.record(ToleranceStage::Fitting, invalid),
                Err(ToleranceInputError::InvalidDeviation(
                    ToleranceStage::Fitting,
                    _
                ))
            ));
        }
        assert_eq!(usage, ToleranceUse::default());
        assert!(
            serde_json::from_str::<ToleranceBudget>(
                r#"{"total":4,"shares":{"tessellation":1,"contact":1,"orientation":1,"fitting":1,"post":1}}"#,
            )
            .is_err()
        );
        assert!(serde_json::from_str::<ToleranceUse>(r#"{"used":{"contact":-1}}"#).is_err());
    }
}
