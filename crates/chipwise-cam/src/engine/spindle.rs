//! How each operation starts: the spindle at the speed its strategy chose,
//! and its coolant. The chain finalizes the path with it once, on publish.

use chipwise_chain::{OperationStart, ValidatedToolpath};
use chipwise_toolpath::{CoolantMode, MachineEvent, Span, SpindleDirection, Toolpath};
use serde_json::Value;

use super::{
    PlannedOperation,
    spec::{self, CoolantLookup},
};
use crate::{CoolantMissing, Operation};

/// The start a planned path asks for. `None` when its strategy chose no
/// speed; a path that cuts is refused for that, see [`unstarted`].
pub(crate) fn start(operation: &Operation, planned: &PlannedOperation) -> Option<OperationStart> {
    Some(OperationStart {
        rpm: planned.spindle_rpm?,
        direction: SpindleDirection::Cw,
        coolant: coolant(operation),
    })
}

/// What of the machine and the post cannot give a coolant, `None` when
/// both can. Read only as a plan is published, after reuse, so it keys no
/// plan.
pub(crate) type Unavailable<'a> = &'a dyn Fn(CoolantMode) -> Option<CoolantMissing>;

/// A coolant posted off, and what does not declare it.
pub(crate) type Missing = (CoolantMode, CoolantMissing);

/// Why a start's coolant and the path's first own coolant event were
/// posted off, the event by its input span.
pub(crate) struct PostedOff {
    start: Option<Missing>,
    path: Option<(usize, Missing)>,
}

/// A coolant the machine or the post cannot give is posted off (Gardner,
/// 2026-12-09), the start's and the path's own alike. Done before the
/// chain finalizes the path, so the path shown as it is planned is the
/// path posted. Each coolant is asked about once.
pub(crate) fn post_available(
    start: &mut Option<OperationStart>,
    path: &mut Toolpath,
    unavailable: Unavailable<'_>,
) -> PostedOff {
    let off = |mode: &mut CoolantMode| {
        let missing = unavailable(*mode)?;
        let asked = std::mem::replace(mode, CoolantMode::Off);
        Some((asked, missing))
    };
    let start = start
        .as_mut()
        .and_then(|start| start.coolant.as_mut())
        .and_then(off);
    let mut first = None;
    for (at, span) in path.spans.iter_mut().enumerate() {
        if let Span::Event(MachineEvent::Coolant(mode)) = span
            && let Some(reason) = off(mode)
        {
            first.get_or_insert((at, reason));
        }
    }
    PostedOff { start, path: first }
}

impl PostedOff {
    /// Why the first coolant posted off was, in the order the published
    /// path gives them: a path event the chain kept ahead of the start
    /// comes first.
    pub(crate) fn reason(self, published: &ValidatedToolpath) -> Option<Missing> {
        match (self.path, self.start) {
            (Some((at, path)), Some(start)) => Some(if published.published_span(at) == Some(at) {
                path
            } else {
                start
            }),
            (path, start) => path.map(|(_, reason)| reason).or(start),
        }
    }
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

    /// Each coolant the machine or the post cannot give is posted off and
    /// asked about once. The reason given is the first posted off in the
    /// published path: a path event ahead of the start, which goes after a
    /// leading tool change, comes before the start's; one after it, or with
    /// no leading tool change, comes after.
    #[test]
    fn the_first_coolant_posted_off_in_published_order_gives_the_reason() {
        use CoolantMode::{Air, Flood, Mist, Off, ThroughTool};
        use chipwise_chain::finalize_operation;
        use chipwise_geom::{Curve3, Point3, Unit3};
        use chipwise_toolpath::{Feed, Move, MoveKind, MoveTag, OpId, ToolId, ValidateOptions};

        let change = || {
            Span::Event(MachineEvent::ToolChange {
                tool: ToolId("tool".into()),
                number: 1,
                length_register: 1,
            })
        };
        let event = |mode: CoolantMode| Span::Event(MachineEvent::Coolant(mode));
        let cut = || Span::ConstantAxis {
            axis: Unit3::Z,
            moves: vec![Move {
                curve: Curve3::Line {
                    from: Point3::ZERO,
                    to: Point3::X,
                },
                kind: MoveKind::Cut,
                feed: Feed::PerMinute(500.0),
                tag: MoveTag::default(),
            }],
        };
        // Each mode lacks something different, so the cause names which.
        let lacks = |mode: CoolantMode| match mode {
            Mist => Some(CoolantMissing::Machine),
            Air => Some(CoolantMissing::Post),
            ThroughTool => Some(CoolantMissing::Both),
            _ => None,
        };
        let reason = |mode: CoolantMode| (mode, lacks(mode).unwrap());
        let missing = |mode: CoolantMode| lacks(mode).is_some();
        let posted = |mode: CoolantMode| if missing(mode) { Off } else { mode };
        let asked = std::cell::RefCell::new(Vec::new());
        let unavailable = |mode: CoolantMode| {
            asked.borrow_mut().push(mode);
            lacks(mode)
        };
        let started = |coolant| OperationStart {
            rpm: 10_000.0,
            direction: SpindleDirection::Cw,
            coolant,
        };
        for (spans, start, expected) in [
            // Before a leading tool change, so ahead of the start.
            (
                vec![event(Air), change(), cut(), event(ThroughTool)],
                Some(started(Some(Mist))),
                Some(Air),
            ),
            // After it, so behind the start.
            (
                vec![change(), event(Air), cut(), event(ThroughTool)],
                Some(started(Some(Mist))),
                Some(Mist),
            ),
            // No leading tool change: the start goes first.
            (
                vec![event(ThroughTool), cut()],
                Some(started(Some(Air))),
                Some(Air),
            ),
            // A start that can be given names the path's first.
            (
                vec![
                    change(),
                    event(Flood),
                    cut(),
                    event(Air),
                    event(ThroughTool),
                ],
                Some(started(Some(Flood))),
                Some(Air),
            ),
            (
                vec![event(Off), cut()],
                Some(started(Some(Mist))),
                Some(Mist),
            ),
            (
                vec![cut(), event(ThroughTool)],
                Some(started(None)),
                Some(ThroughTool),
            ),
            (vec![event(Mist), change(), cut()], None, Some(Mist)),
            (vec![event(Flood), cut()], Some(started(Some(Flood))), None),
        ] {
            let case = format!("{spans:?} {start:?}");
            let mut path = Toolpath {
                op: OpId("op".into()),
                tool: ToolId("tool".into()),
                spans,
                tolerance: Default::default(),
            };
            let mut start = start;
            let input = path.clone();
            let input_start = start;
            let posted_off = post_available(&mut start, &mut path, &unavailable);
            let input_events: Vec<_> = input_start
                .and_then(|start| start.coolant)
                .into_iter()
                .chain(input.spans.iter().filter_map(|span| match span {
                    Span::Event(MachineEvent::Coolant(mode)) => Some(*mode),
                    _ => None,
                }))
                .collect();
            assert_eq!(*asked.borrow(), input_events, "{case}");
            asked.borrow_mut().clear();
            assert_eq!(
                start.map(|start| start.coolant),
                input_start.map(|start| start.coolant.map(posted)),
                "{case}"
            );
            assert_eq!(path.spans.len(), input.spans.len(), "{case}");
            for (span, wanted) in path.spans.iter().zip(&input.spans) {
                match (span, wanted) {
                    (
                        Span::Event(MachineEvent::Coolant(mode)),
                        Span::Event(MachineEvent::Coolant(wanted)),
                    ) => assert_eq!(*mode, posted(*wanted), "{case}"),
                    _ => assert_eq!(span, wanted, "{case}"),
                }
            }
            let published = finalize_operation(path, start, &ValidateOptions::default()).unwrap();
            assert_eq!(
                posted_off.reason(&published),
                expected.map(reason),
                "{case}"
            );
            assert!(asked.borrow().is_empty(), "{case}");
        }
    }
}
