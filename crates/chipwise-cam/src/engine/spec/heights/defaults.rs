//! Heights proposed by a strategy are not user pins. A single-plane proposal
//! can be edited as a reference plus offset. A path-dependent choice describes
//! its rule and can be replaced by a plane, never inferred from the last cut.
use super::*;
use crate::Operation;

/// The lower limit for bulk stock outside explicitly selected floors.
/// Jobs without this field retain their feature and setup web policy.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RoughingDepth {
    #[default]
    FeatureFloor,
    ModelBottom,
}

impl RoughingDepth {
    pub fn for_kind(kind: OpKind) -> Self {
        if kind == OpKind::Roughing {
            Self::ModelBottom
        } else {
            Self::FeatureFloor
        }
    }

    pub(crate) fn is_feature(&self) -> bool {
        *self == Self::FeatureFloor
    }
}

#[derive(Clone, Copy)]
enum Proposal {
    Relative(Reference, f64),
    Varies(&'static str),
    FeatureFloor,
}

use Proposal::*;

impl Proposal {
    fn describe(self, row: &mut Value) {
        match self {
            Relative(reference, offset) => {
                row["defaultFrom"] = json!(reference);
                row["defaultOffset"] = json!(offset);
            }
            Varies(label) => row["defaultLabel"] = json!(label),
            FeatureFloor => {
                row["defaultLabel"] = json!("Feature floor");
                row["basisDetail"] = json!("Follows recognized features and the setup web.");
                row["canReset"] = json!(true);
            }
        }
    }
}

impl HeightSupport {
    /// Describe defaults in the same order and units as the editable slots.
    pub fn describe_for(self, kind: OpKind) -> Value {
        let mut schema = self.describe();
        for slot in Slot::ALL {
            if self.allows(slot) {
                self.proposal(kind, slot)
                    .describe(&mut schema["heights"][slot.index()]);
            }
        }
        schema
    }

    fn proposal(self, kind: OpKind, slot: Slot) -> Proposal {
        use OpKind::{
            Bore, Counterbore, Drilling, Facing, FlatFinish, GuidedFinish, Holes, ParallelFinish,
            Pencil, Reaming, Rest, RestRough, Roughing, ScallopFinish, Spot, SteepShallowFinish,
            Tap, Thread, WaterlineFinish,
        };
        if let Some((from, offset)) = self.contour_default(slot) {
            return Relative(from, offset);
        }
        match slot {
            Slot::Clearance if self == Self::TURNING => {
                Varies("Stock and fixture clearance radius")
            }
            Slot::Clearance => Varies("Stock and fixture clearance"),
            Slot::Retract if self.holes => Varies("Clearance above each hole’s stock"),
            Slot::Retract => Varies("Lowest clear transfer between cuts"),
            Slot::Feed if self.holes => Varies("Cycle R plane at each hole"),
            Slot::Feed => Varies("End of each clear rapid approach"),
            Slot::Top if kind == FlatFinish => Varies("Highest selected flat"),
            Slot::Top => Varies("Top of selected surfaces"),
            Slot::Bottom => match kind {
                Facing => Relative(Reference::ModelTop, 0.),
                Roughing => Relative(Reference::ModelBottom, 0.),
                FlatFinish => Varies("Lowest selected flat"),
                Spot => Varies("Spot diameter and point angle"),
                Tap | Thread => Varies("Thread length at each hole"),
                Drilling | Reaming | Holes | Counterbore | Bore => {
                    Relative(Reference::HoleBottom, 0.)
                }
                OpKind::Slot => Varies("Floor of each slot"),
                Rest | RestRough | Pencil => Varies("Remaining stock on selected surfaces"),
                ParallelFinish | GuidedFinish | WaterlineFinish | ScallopFinish
                | SteepShallowFinish => Varies("Tool tip at lowest surface contact"),
                _ => unreachable!("unsupported bottom for {kind}"),
            },
        }
    }
}

pub(super) fn selected_floor(kind: OpKind, target: &Value) -> Option<f64> {
    match kind {
        OpKind::Roughing => target["selected_floor_z"].as_f64(),
        OpKind::Facing if target["stand_off_points"].is_array() => target["floor_z"].as_f64(),
        _ => None,
    }
}

impl Operation {
    /// Picks supply a machining level only when they resolve a floor. A
    /// containment boundary on its own restricts XY, not the depth basis.
    fn bottom_proposal(&self, target: &Value) -> Proposal {
        let picks = self.targets.as_ref();
        let face_pick = picks.is_some_and(|p| {
            !p.faces.is_empty() || !p.features.is_empty() || !p.face_references.is_empty()
        });
        if selected_floor(self.kind, target).is_some() || (target.is_null() && face_pick) {
            return Relative(Reference::SelectedFloor, 0.);
        }
        if self.geometry.is_some() && picks.is_none() {
            return Varies("Authored machining floor");
        }
        if self.kind == OpKind::Roughing {
            if target["rotary_floor_z"].is_number() {
                return Varies("Rotary axis or model bottom, whichever is higher");
            }
            if self.roughing_depth == RoughingDepth::FeatureFloor {
                return FeatureFloor;
            }
        }
        HeightSupport::for_spec(self.kind.spec()).proposal(self.kind, Slot::Bottom)
    }

    /// Per-operation suggestions for the editor, also available while waiting
    /// for the first plan. Never infer a selected level from an old tooltip.
    pub fn describe_height_defaults(&self, target: &Value, readout: &mut Value) {
        let support = HeightSupport::for_spec(self.kind.spec());
        if !support.bottom {
            return;
        }
        let bottom = match self.kind {
            OpKind::Facing | OpKind::Roughing => self.bottom_proposal(target),
            OpKind::OutsideProfile => {
                let Some(plane) = self
                    .overrides
                    .get(settings::TABS.native)
                    .and_then(|tabs| super::super::params::tab_plane(tabs).ok().flatten())
                else {
                    return;
                };
                Relative(
                    match plane {
                        crate::intent::TabPlane::StockBottom => Reference::StockBottom,
                        crate::intent::TabPlane::StockCenter => Reference::StockCenter,
                    },
                    0.,
                )
            }
            OpKind::Slot
                if self
                    .targets
                    .as_ref()
                    .is_some_and(|t| !t.slot_guides.is_empty()) =>
            {
                Varies("Choose a bottom for the drawn slot")
            }
            _ if support.holes
                && self
                    .targets
                    .as_ref()
                    .and_then(|t| t.axial.as_ref())
                    .is_some_and(|a| a.mode == crate::AxialMode::Points) =>
            {
                Varies("Tip depth at each point")
            }
            _ => return,
        };
        bottom.describe(&mut readout["bottom"]);
    }
}

/// Merge proposed planes only into the planning copy, before tool sizing,
/// workholding and motion generation. The document retains its sparse pins.
pub(crate) fn apply_operation(
    operation: &mut Operation,
    setup: &Value,
    target: &Value,
) -> Result<Option<Value>, String> {
    let kind = operation.kind;
    let authored = Heights::from_overrides(&operation.overrides)?.unwrap_or_default();
    let floor = operation
        .overrides
        .get(settings::FLOOR_Z.native)
        .filter(|v| !v.is_null());
    let clearance = operation
        .overrides
        .get(settings::CLEARANCE.native)
        .filter(|v| !v.is_null());
    if floor.is_some() && authored.get(Slot::Bottom).is_some() {
        return Err("Set the bottom once, in Heights or as a separate depth.".into());
    }
    if clearance.is_some() && authored.get(Slot::Clearance).is_some() {
        return Err("Set clearance once, in Heights or as a separate level.".into());
    }
    let mut temporary = None;
    if matches!(kind, OpKind::Facing | OpKind::Roughing)
        && floor.is_none()
        && authored.get(Slot::Bottom).is_none()
        && let Relative(from, offset) = operation.bottom_proposal(target)
    {
        let mut heights = authored;
        heights.bottom = Some(Height {
            from: Some(from),
            offset,
            ..Height::default()
        });
        temporary = Some(operation.overrides.insert(KEY.into(), json!(heights)));
    }
    let resolved = apply_target(kind, &mut operation.overrides, setup, target);
    // Resolved floor_z_mm is the planning input. Keep the Heights field
    // sparse for the editor, including when the proposal is refused.
    match temporary {
        Some(Some(pins)) => {
            operation.overrides.insert(KEY.into(), pins);
        }
        Some(None) => {
            operation.overrides.remove(KEY);
        }
        None => {}
    }
    let mut report = resolved?.unwrap_or(Value::Null);
    operation.describe_height_defaults(target, &mut report);
    Ok((!report.is_null()).then_some(report))
}
