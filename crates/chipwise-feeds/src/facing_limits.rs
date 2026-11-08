//! Explicit insert limits; declarations never imply verified cutting capacity.
use crate::models::{FeedsError, Range};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FacingLimitInput {
    pub facing_limits: Value,
    pub aggressiveness: f64,
    pub requested_max_doc_mm: f64,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FacingLimitResolution {
    pub chipload_mm: Range,
    pub max_doc_mm: f64,
    pub original_chipload_mm: Range,
    pub max_axial_doc_mm: f64,
    pub requested_max_doc_mm: f64,
    pub source: String,
    pub basis: String,
    pub aggressiveness: f64,
    pub insert_load_validated: bool,
}
fn number(value: Option<&Value>, name: &str) -> Result<f64, FeedsError> {
    let message = || FeedsError::new(format!("{name} must be a finite number greater than zero"));
    let number = value.and_then(Value::as_f64).ok_or_else(message)?;
    if !number.is_finite() || number <= 0.0 {
        return Err(message());
    }
    Ok(number)
}
pub fn resolve_facing_limits(
    input: &FacingLimitInput,
) -> Result<FacingLimitResolution, FeedsError> {
    let data = input.facing_limits.as_object().ok_or_else(|| {
        FeedsError::new(
            "Needs facing limits: supply chipload bounds, maximum axial DOC and provenance",
        )
    })?;
    let chip = data
        .get("chipload_mm")
        .and_then(Value::as_object)
        .ok_or_else(|| {
            FeedsError::new("Needs facing limits: chipload_mm requires minimum and maximum")
        })?;
    let low = number(chip.get("minimum"), "facing_limits.chipload_mm.minimum")?;
    let high = number(chip.get("maximum"), "facing_limits.chipload_mm.maximum")?;
    if high < low {
        return Err(FeedsError::new(
            "facing_limits.chipload_mm.maximum must be at least minimum",
        ));
    }
    let depth = number(
        data.get("max_axial_doc_mm"),
        "facing_limits.max_axial_doc_mm",
    )?;
    let requested = number(
        Some(&Value::from(input.requested_max_doc_mm)),
        "requested_max_doc_mm",
    )?;
    if !input.aggressiveness.is_finite() {
        return Err(FeedsError::new("aggressiveness must be a finite number"));
    }
    if !(0.0..=100.0).contains(&input.aggressiveness) {
        return Err(FeedsError::new("aggressiveness must be between 0 and 100"));
    }
    let source = data
        .get("source")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            FeedsError::new("Needs facing limits: source must describe the applicable cutting data")
        })?;
    let basis = data
        .get("basis")
        .and_then(Value::as_str)
        .filter(|s| ["manufacturer", "user_assumption"].contains(s))
        .ok_or_else(|| {
            FeedsError::new("facing_limits.basis must be manufacturer or user_assumption")
        })?;
    let upper = high.min(low.max(low + (high - low) * (input.aggressiveness / 100.0)));
    Ok(FacingLimitResolution {
        chipload_mm: Range {
            minimum: low,
            maximum: upper,
        },
        max_doc_mm: requested.min(depth),
        original_chipload_mm: Range {
            minimum: low,
            maximum: high,
        },
        max_axial_doc_mm: depth,
        requested_max_doc_mm: requested,
        source: source.trim().into(),
        basis: basis.into(),
        aggressiveness: input.aggressiveness,
        insert_load_validated: false,
    })
}
