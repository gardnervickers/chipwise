//! How each operation starts: the spindle at the speed its strategy chose,
//! and its coolant. The chain finalizes the path with it once, on publish.

use chipwise_chain::OperationStart;
use chipwise_toolpath::{CoolantMode, SpindleDirection};
use serde_json::Value;

use super::{
    PlannedOperation,
    spec::{self, CoolantLookup},
};
use crate::Operation;

/// The start a planned path asks for. `None` when its strategy chose no
/// speed; a path that cuts is refused for that, see [`unstarted`].
pub(crate) fn start(operation: &Operation, planned: &PlannedOperation) -> Option<OperationStart> {
    Some(OperationStart {
        rpm: planned.spindle_rpm?,
        direction: SpindleDirection::Cw,
        coolant: coolant(operation),
    })
}

/// Why a plan is refused when [`unstarted`].
pub(crate) const NO_SPEED: &str =
    "This toolpath has no spindle speed. Set the spindle speed or recalculate its cutting data.";

/// Whether a plan's path cuts with no speed to start the spindle at. A
/// path that never cuts needs none.
pub(crate) fn unstarted(planned: &PlannedOperation) -> bool {
    planned.spindle_rpm.is_none()
        && planned
            .path
            .as_ref()
            .is_some_and(|path| path.cutting_length() > 0.0)
}

/// The coolant event for an operation: its own choice, read in the order
/// its kind declares, or else the job coolant its cutting data recorded.
/// "Job setting" and "Auto" follow the job.
fn coolant(operation: &Operation) -> Option<CoolantMode> {
    let params = operation.params["coolant"]
        .get("value")
        .filter(|value| !value.is_null());
    let overrides = operation.overrides.get("coolant");
    let calculated = operation
        .calculated
        .as_ref()
        .and_then(|calculated| calculated.get("coolant"));
    let authored = match spec::spec(operation.kind.as_str())?.coolant {
        // Overrides win; an explicit null reads as no coolant.
        CoolantLookup::OverridesFirst => [overrides, params],
        CoolantLookup::ParamsFirst => [params, overrides],
        CoolantLookup::Calculated => [None, None],
    };
    let follows_job = |value: &&Value| matches!(value.as_str(), Some("job" | "auto"));
    let value = authored
        .into_iter()
        .flatten()
        .find(|value| !follows_job(value))
        .or(calculated)?;
    Some(match value.as_str() {
        Some("flood") => CoolantMode::Flood,
        Some("mist") => CoolantMode::Mist,
        Some("air") => CoolantMode::Air,
        _ => CoolantMode::Off,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::{Map, json};

    use super::*;

    fn operation(kind: &str, params: Value, overrides: Value, job: Option<&str>) -> Operation {
        Operation {
            params,
            overrides: overrides.as_object().cloned().unwrap_or_else(Map::new),
            calculated: job.map(|coolant| json!({"coolant": coolant})),
            ..Operation::new(kind.parse().unwrap())
        }
    }

    #[test]
    fn every_kind_posts_the_job_coolant_unless_it_chooses_its_own() {
        // Kinds that read the operation's choice first, then the job's:
        // every kind without a lookup of its own.
        let kinds = |lookup: fn(&CoolantLookup) -> bool| {
            spec::specs()
                .iter()
                .filter(move |strategy| lookup(&strategy.coolant))
                .map(|strategy| strategy.native_kind.as_str())
        };
        let params_first = kinds(|lookup| matches!(lookup, CoolantLookup::ParamsFirst));
        assert!(params_first.clone().count() > 10);
        for kind in params_first {
            let case = |params: Value, job: Option<&str>| {
                coolant(&operation(kind, params, json!({}), job))
            };
            assert_eq!(
                case(json!({}), Some("flood")),
                Some(CoolantMode::Flood),
                "{kind}"
            );
            for follows in ["job", "auto"] {
                let chosen = json!({"coolant": {"value": follows}});
                assert_eq!(
                    case(chosen, Some("mist")),
                    Some(CoolantMode::Mist),
                    "{kind}"
                );
            }
            let mist = json!({"coolant": {"value": "mist"}});
            assert_eq!(
                case(mist.clone(), Some("flood")),
                Some(CoolantMode::Mist),
                "{kind}"
            );
            assert_eq!(case(mist, None), Some(CoolantMode::Mist), "{kind}");
            assert_eq!(
                case(json!({}), Some("off")),
                Some(CoolantMode::Off),
                "{kind}"
            );
            assert_eq!(case(json!({}), None), None, "{kind}");
        }
        // A hole's explicit null override still means no coolant.
        for kind in kinds(|lookup| matches!(lookup, CoolantLookup::OverridesFirst)) {
            let hole = operation(kind, json!({}), json!({"coolant": null}), Some("flood"));
            assert_eq!(coolant(&hole), Some(CoolantMode::Off), "{kind}");
        }
    }
}
