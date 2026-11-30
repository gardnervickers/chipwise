//! Stable report schema for CI, baseline diffs, and the Lab.

use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{
    Error,
    gate::Gate,
    metrics::{Metrics, ValidationFinding},
    mutation::MutationResult,
    run::Tier,
    sweep::Level,
};

/// Report and display schema version for the initial harness.
pub const REPORT_VERSION: u32 = 1;
/// Report quantization in the unit of each floating-point field.
pub const REPORT_RESOLUTION: f64 = 0.000_001;

/// Wall-clock performance, optionally collected outside baseline data.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Timing {
    /// Strategy-supplied planning time, in seconds.
    pub plan_time_s: Option<f64>,
    /// Reference stock and fixture replay, in seconds.
    pub sim_time_s: Option<f64>,
    /// Elapsed for the complete run including metrics, mutations and transforms.
    pub elapsed_s: f64,
}

/// Report for one additional setup in the full tier.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TransformReport {
    /// Name of the rigid change of setup.
    pub name: String,
    /// Metrics after applying the transform.
    pub metrics: Option<Metrics>,
    /// Ordinary gates followed by gates comparing to the reference setup.
    pub gates: Vec<Gate>,
    /// Whether the gate and metric comparisons for this setup passed.
    pub passed: bool,
}

/// Deterministic per-case acceptance result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CaseReport {
    /// Schema version.
    pub schema_version: u32,
    /// Case registry ID.
    pub case_id: String,
    /// Spacing/coverage tier.
    pub tier: Tier,
    /// Motion verification layer.
    pub level: Level,
    /// Requested grid spacing in mm.
    pub spacing_mm: f64,
    /// Stock evidence, absent when canonical validation prevented replay.
    pub metrics: Option<Metrics>,
    /// Canonical diagnostics, including those that prevented replay.
    pub validation: Vec<ValidationFinding>,
    /// Reference acceptance decisions in stable order.
    pub gates: Vec<Gate>,
    /// Checks that deliberate breaks fail inside their declared windows.
    pub mutations: Vec<MutationResult>,
    /// Additional rigid replay evidence in the full tier.
    pub transforms: Vec<TransformReport>,
    /// True when all reference, rigid and mutation checks passed.
    pub passed: bool,
    /// Optional wall-clock values, excluded from baseline comparison.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timing: Option<Timing>,
}

impl CaseReport {
    /// Serialize deterministic, quantized data suitable for a baseline diff.
    pub fn baseline_json(&self) -> Result<Vec<u8>, serde_json::Error> {
        let mut report = self.clone();
        report.timing = None;
        serde_json::to_vec_pretty(&report)
    }
}

pub(crate) fn quantize<T: Serialize + DeserializeOwned>(data: &T) -> Result<T, Error> {
    fn round(value: &mut serde_json::Value) {
        match value {
            serde_json::Value::Array(elements) => elements.iter_mut().for_each(round),
            serde_json::Value::Object(elements) => elements.values_mut().for_each(round),
            serde_json::Value::Number(number) if number.is_f64() => {
                if let Some(raw) = number.as_f64() {
                    let scaled = raw / REPORT_RESOLUTION;
                    if scaled.abs() <= (1u64 << 52) as f64 {
                        let rounded = scaled.round() / REPORT_RESOLUTION.recip() + 0.0;
                        if let Some(result) = serde_json::Number::from_f64(rounded) {
                            *number = result;
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let json_error = |err: serde_json::Error| Error::Oracle(format!("Report encoding: {err}"));
    let mut wire = serde_json::to_value(data).map_err(json_error)?;
    round(&mut wire);
    serde_json::from_value(wire).map_err(json_error)
}
