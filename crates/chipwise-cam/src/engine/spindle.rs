//! Spindle start and coolant events at the head of each operation's path,
//! emitted once by dispatch at the speed its strategy chose.

use chipwise_toolpath::{CoolantMode, MachineEvent, Span, SpindleDirection};
use serde_json::Value;

use super::{
    PlannedOperation,
    spec::{self, CoolantLookup},
};
use crate::Operation;

/// Prepend the spindle start, then any coolant event, to a planned path.
pub(crate) fn emit(operation: &Operation, planned: &mut PlannedOperation) {
    let (Some(rpm), Some(path)) = (planned.spindle_rpm, &mut planned.path) else {
        return;
    };
    let spindle = Span::Event(MachineEvent::Spindle {
        rpm,
        direction: SpindleDirection::Cw,
    });
    let coolant = coolant(operation).map(|mode| Span::Event(MachineEvent::Coolant(mode)));
    let prefix = 1 + usize::from(coolant.is_some());
    for collision in &mut planned.collisions {
        collision.span += prefix;
    }
    path.spans
        .splice(..0, std::iter::once(spindle).chain(coolant));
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
    let authored = match spec::spec(&operation.kind)?.coolant {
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
            kind: kind.into(),
            params,
            overrides: overrides.as_object().cloned().unwrap_or_else(Map::new),
            calculated: job.map(|coolant| json!({"coolant": coolant})),
            ..Operation::default()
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
