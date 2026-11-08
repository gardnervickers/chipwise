//! Operation intent changes profile selection independently of feed correction.
use crate::models::FeedsError;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OperationModeCapabilities {
    pub supported_modes: Vec<String>,
    pub radial_chip_thinning_supported: bool,
    pub radial_chip_thinning_choices: Vec<Option<bool>>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OperationModeInput {
    pub operation: String,
    pub cutter_family: String,
    pub default_profile: String,
    #[serde(default = "default_mode")]
    pub calculation_mode: String,
    #[serde(default)]
    pub radial_chip_thinning: Option<bool>,
}
fn default_mode() -> String {
    "default".into()
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OperationModeResolution {
    pub requested: String,
    pub profile: String,
    pub supported_modes: Vec<String>,
    pub radial_chip_thinning: Option<bool>,
    pub radial_policy: String,
    pub scope: String,
    pub objective: String,
    pub engagement_basis: String,
    pub finish_quality_validated: bool,
    pub transient_engagement_validated: bool,
}
fn eligible(operation: &str, family: &str) -> bool {
    ["adaptive", "adaptive2d", "contour2d"].contains(&operation)
        && ["flat_endmill", "single_flute_endmill", "bullnose_endmill"].contains(&family)
}
pub fn supported_modes(operation: &str, cutter_family: &str) -> Vec<String> {
    let modes = if eligible(operation, cutter_family) {
        if operation == "contour2d" {
            vec!["default", "roughing", "finishing"]
        } else {
            vec!["default", "roughing", "hsm"]
        }
    } else {
        vec!["default"]
    };
    modes.into_iter().map(String::from).collect()
}
pub fn operation_mode_capabilities(
    operation: &str,
    cutter_family: &str,
) -> OperationModeCapabilities {
    let supported = eligible(operation, cutter_family);
    OperationModeCapabilities {
        supported_modes: supported_modes(operation, cutter_family),
        radial_chip_thinning_supported: supported,
        radial_chip_thinning_choices: if supported {
            vec![None, Some(false), Some(true)]
        } else {
            vec![None]
        },
    }
}
pub fn resolve_operation_mode(
    input: &OperationModeInput,
) -> Result<OperationModeResolution, FeedsError> {
    let mode = input.calculation_mode.as_str();
    if !["default", "roughing", "finishing", "hsm"].contains(&mode) {
        return Err(FeedsError::new(
            "calculation_mode must be default, roughing, finishing, or hsm",
        ));
    }
    let choices = supported_modes(&input.operation, &input.cutter_family);
    if !choices.iter().any(|v| v == mode) {
        return Err(FeedsError::new(format!(
            "{mode} mode is unsupported for {}/{}; supported modes: {}",
            input.operation,
            input.cutter_family,
            choices.join(", ")
        )));
    }
    if input.radial_chip_thinning.is_some() && !eligible(&input.operation, &input.cutter_family) {
        return Err(FeedsError::new(
            "Explicit radial chip thinning is supported only for adaptive2d/contour2d end mills",
        ));
    }
    let profile = match mode {
        "default" => input.default_profile.clone(),
        "roughing" => "standard".into(),
        "finishing" => "profile_finishing".into(),
        _ => "adaptive_roughing".into(),
    };
    let policy = match input.radial_chip_thinning {
        None => "profile_default",
        Some(true) => "engine",
        Some(false) => "disabled_cam_or_user_owned",
    };
    Ok(OperationModeResolution {
        requested: mode.into(),
        profile,
        supported_modes: choices,
        radial_chip_thinning: input.radial_chip_thinning,
        radial_policy: policy.into(),
        scope: "steady_cut_only".into(),
        objective: "maximize_mrr".into(),
        engagement_basis: "declared_operation_bounds_not_measured_stock".into(),
        finish_quality_validated: false,
        transient_engagement_validated: false,
    })
}
