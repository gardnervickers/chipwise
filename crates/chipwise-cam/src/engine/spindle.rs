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

/// The coolant event a kind declares. Each kind keeps the lookup its strategy
/// used before emission moved here. Kinds without one leave coolant to the
/// program defaults.
fn coolant(operation: &Operation) -> Option<CoolantMode> {
    let params = |key: &str| operation.params[key].get("value");
    let overrides = |key: &str| operation.overrides.get(key);
    let calculated = |key: &str| operation.calculated.as_ref()?.get(key);
    let value = match spec::spec(&operation.kind).map(|strategy| strategy.coolant) {
        // Overrides win; an explicit null reads as no coolant.
        Some(CoolantLookup::OverridesFirst) => overrides("coolant")
            .or_else(|| params("coolant"))
            .or_else(|| calculated("coolant")),
        // Roughing prefers the authored parameter over an override.
        Some(CoolantLookup::ParamsFirst) => params("coolant")
            .or_else(|| overrides("coolant"))
            .or_else(|| calculated("coolant")),
        Some(CoolantLookup::Calculated) => calculated("coolant"),
        Some(CoolantLookup::Job) | None => return None,
    };
    Some(match value.and_then(Value::as_str) {
        Some("flood") => CoolantMode::Flood,
        Some("mist") => CoolantMode::Mist,
        Some("air") => CoolantMode::Air,
        _ => CoolantMode::Off,
    })
}
