//! Native operation declarations for the registry and workbench catalog.

use chipwise_camcore::pipeline::OpInput;
use chipwise_contact::ContactBackend;

use super::{
    NextPlanError, NextPlanner, PlannedOperation, chamfer, contour, facing, holes, next_floor,
    next_slot, next_surface, next_swarf, next_wall, rest, roughing, trace,
};
use crate::chain::{PlanInput, plan_roughing};

mod capabilities;
pub mod settings;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    None,
    Mm,
    MmPerMin,
    Mm3,
    Rpm,
    Deg,
    DegPerMm,
    Pct,
    Um,
    Seconds,
    Passes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValueKind {
    Positive,
    NonNegative,
    Signed,
    Choice(&'static [&'static str]),
    Bool,
    Text,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    Essential,
    Standard,
    Advanced,
    Panel,
    Hidden,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DefaultValue {
    Number(f64),
    Text(&'static str),
    Bool(bool),
}

pub struct Setting {
    pub client: &'static str,
    pub native: &'static str,
    pub label: &'static str,
    pub unit: Unit,
    pub kind: ValueKind,
    /// Shared workbench default, where one is defined.
    pub default: Option<DefaultValue>,
    pub tier: Tier,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Facing,
    Roughing,
    Finishing,
    Holes,
    Profile,
    Edges,
    Rest,
    Other,
}

pub struct UiKind {
    pub kind: &'static str,
    pub label: &'static str,
    pub group: Group,
}

pub type CustomChain =
    fn(&OpInput<'_>, PlanInput<'_, '_>, ContactBackend) -> Result<PlannedOperation, NextPlanError>;

#[derive(Clone, Copy)]
pub enum Chain {
    Standard,
    Finishing,
    Custom(CustomChain),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChartKind {
    Plane,
    Tilted,
    Cylinder,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AxisMode {
    Fixed,
    LeadLean,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Machine {
    Xyz,
    XyzaTable,
    XyzacTableTable,
}

/// Passing cells for the backing library strategy in the gate's coupon matrix.
/// App planners currently use the setup PlaneChart with a Fixed axis.
pub struct Capabilities {
    pub library: Option<&'static str>,
    pub supported: &'static [(ChartKind, AxisMode, Machine)],
}

#[derive(Clone, Copy)]
pub(crate) enum CoolantLookup {
    Job,
    OverridesFirst,
    ParamsFirst,
    Calculated,
}

pub struct StrategySpec {
    pub native_kind: &'static str,
    pub ui_kinds: &'static [UiKind],
    pub settings: &'static [&'static Setting],
    pub chain: Chain,
    /// Seed rolling linking from the blank when there is no incoming stock view.
    pub seeds_rolling_stock: bool,
    pub parameter_condition: &'static [(&'static str, &'static str)],
    pub listed: bool,
    pub capabilities: Capabilities,
    pub planner: fn() -> Box<dyn NextPlanner>,
    pub(crate) coolant: CoolantLookup,
}

impl StrategySpec {
    const fn new(
        ui_kinds: &'static [UiKind],
        settings: &'static [&'static Setting],
        capabilities: Capabilities,
        planner: fn() -> Box<dyn NextPlanner>,
    ) -> Self {
        Self {
            native_kind: ui_kinds[0].kind,
            ui_kinds,
            settings,
            chain: Chain::Standard,
            seeds_rolling_stock: false,
            parameter_condition: &[],
            listed: true,
            capabilities,
            planner,
            coolant: CoolantLookup::Job,
        }
    }

    const fn hole(ui_kinds: &'static [UiKind], settings: &'static [&'static Setting]) -> Self {
        Self {
            coolant: CoolantLookup::OverridesFirst,
            ..Self::new(ui_kinds, settings, capabilities::HOLES, || {
                Box::new(holes::Planner)
            })
        }
    }
}

const fn join_settings<const N: usize>(families: &[&[&'static Setting]]) -> [&'static Setting; N] {
    let mut fields = [&settings::TOOL; N];
    let mut index = 0;
    let mut family = 0;
    while family < families.len() {
        let mut member = 0;
        while member < families[family].len() {
            fields[index] = families[family][member];
            index += 1;
            member += 1;
        }
        family += 1;
    }
    fields
}

macro_rules! fields {
    ($($family:expr),+ $(,)?) => {
        &join_settings::<{ 0 $(+ ($family).len())+ }>(&[$($family),+])
    };
}

macro_rules! ui_kinds {
    ($label:literal, $group:ident, $($kind:literal),+ $(,)?) => {
        &[$(UiKind { kind: $kind, label: $label, group: Group::$group }),+]
    };
}

use settings::*;

const CLEARANCE_LAST: &[&Setting] = &[&CLEARANCE];

static SPECS: &[StrategySpec] = &[
    StrategySpec {
        coolant: CoolantLookup::OverridesFirst,
        ..StrategySpec::new(
            ui_kinds!("Face stock", Facing, "facing"),
            fields!(
                COMMON_CUT,
                TOOL_PLUNGE,
                &[
                    &STEPDOWN,
                    &STEPOVER,
                    &FLOOR_Z,
                    &TOTAL_DEPTH,
                    &LEAVE_FLOORS,
                    &RA,
                    &PATTERN,
                    &PASS_ANGLE,
                    &LINKING,
                    &CUT_DIRECTION,
                ],
                CLEARANCE_LAST,
            ),
            capabilities::FACING,
            || Box::new(facing::Planner),
        )
    },
    StrategySpec {
        chain: Chain::Custom(plan_roughing),
        coolant: CoolantLookup::ParamsFirst,
        ..StrategySpec::new(
            ui_kinds!("3D roughing", Roughing, "roughing"),
            fields!(
                COMMON_CUT,
                TOOL_PLUNGE,
                &[
                    &STEPDOWN,
                    &STEPOVER,
                    &FLOOR_Z,
                    &LEAVE_WALLS,
                    &LEAVE_FLOORS,
                    &ENGAGEMENT,
                    &STRATEGY,
                    &CUT_DIRECTION,
                    &CHIP_CLEARANCE,
                ],
                CLEARANCE_LAST,
            ),
            capabilities::ADAPTIVE,
            || Box::new(roughing::Planner::default()),
        )
    },
    StrategySpec {
        chain: Chain::Finishing,
        ..StrategySpec::new(
            ui_kinds!("3D parallel finishing", Finishing, "parallel_finish"),
            fields!(
                COMMON_CUT,
                TOOL_PLUNGE,
                &[&STEPOVER],
                FINISH_SELECTION,
                CLEARANCE_LAST
            ),
            capabilities::PARALLEL,
            || Box::new(next_surface::FinishingPlanner),
        )
    },
    StrategySpec {
        chain: Chain::Finishing,
        ..StrategySpec::new(
            ui_kinds!("3D waterline finishing", Finishing, "waterline_finish"),
            fields!(
                COMMON_CUT,
                TOOL_PLUNGE,
                &[&STEPDOWN],
                FINISH_SELECTION,
                CLEARANCE_LAST
            ),
            capabilities::WATERLINE,
            || Box::new(next_surface::FinishingPlanner),
        )
    },
    StrategySpec::new(
        ui_kinds!("Swarf flank finishing", Finishing, "swarf_finish"),
        fields!(
            COMMON_CUT,
            TOOL_PLUNGE,
            &[
                &STEPDOWN,
                &LEAVE_WALLS,
                &CUT_DIRECTION,
                &CONTAINMENT,
                &FLOOR_OFFSET,
                &MAX_SEGMENT,
                &MAX_FANNING,
                &MAX_TILT,
                &NEAR_RULED_TOLERANCE,
            ],
            CLEARANCE_LAST,
        ),
        capabilities::SWARF,
        || Box::new(next_swarf::Planner),
    ),
    StrategySpec {
        chain: Chain::Finishing,
        ..StrategySpec::new(
            ui_kinds!("3D scallop finishing", Finishing, "scallop_finish"),
            fields!(
                COMMON_CUT,
                TOOL_PLUNGE,
                &[&STEPOVER],
                FINISH_SELECTION,
                CLEARANCE_LAST
            ),
            capabilities::SCALLOP,
            || Box::new(next_surface::FinishingPlanner),
        )
    },
    StrategySpec::new(
        ui_kinds!("Finish flat faces", Finishing, "flat_finish"),
        fields!(
            COMMON_CUT,
            TOOL_PLUNGE,
            &[
                &STEPDOWN,
                &STEPOVER,
                &LEAVE_WALLS,
                &LEAVE_FLOORS,
                &RA,
                &PATTERN,
                &PASS_ANGLE,
                &LINKING,
                &BOUNDARY_CLEANUP,
                &CUT_DIRECTION,
                &CONTAINMENT,
            ],
            CLEARANCE_LAST,
        ),
        capabilities::FLOOR,
        || Box::new(next_floor::Planner),
    ),
    StrategySpec::new(
        ui_kinds!("Outside profile", Profile, "outside_profile"),
        fields!(
            COMMON_CUT,
            TOOL_PLUNGE,
            &[
                &STEPDOWN,
                &STEPOVER,
                &ROUGHING_STEPDOWN,
                &ROUGHING_STEPOVER,
                &ROUGHING_FEED,
                &FLOOR_Z,
                &LEAVE_WALLS,
                &LEAVE_FLOORS,
                &SPRING_PASSES,
                &CUT_DIRECTION,
                &TABS,
                &RA,
                &BREAKTHROUGH,
                &COMPENSATION,
                &LEAD_IN_TYPE,
                &LEAD_IN_SIZE,
                &LEAD_OUT_TYPE,
                &LEAD_OUT_SIZE,
                &START_POINT,
            ],
            CLEARANCE_LAST,
        ),
        capabilities::CONTOUR,
        || Box::new(contour::Planner),
    ),
    StrategySpec::hole(
        ui_kinds!("Spot drill", Holes, "spot", "spot_drill"),
        fields!(
            COMMON_CUT,
            &[&TOOL, &SPOT_DIAMETER, &DWELL, &DEPTH_Z],
            CLEARANCE_LAST
        ),
    ),
    StrategySpec::hole(
        ui_kinds!("Tap", Holes, "tap", "tapping"),
        fields!(
            &[
                &SPINDLE_RPM,
                &STICKOUT,
                &TOOL,
                &TAP_MODE,
                &TAP_DRILL,
                &PITCH,
                &TAP_LEAD
            ],
            THREAD_PASSES,
            CLEARANCE_LAST,
        ),
    ),
    StrategySpec::hole(
        ui_kinds!("Drill", Holes, "drilling"),
        fields!(COMMON_CUT, DRILL_CYCLE, &[&PILOT_DIAMETER], CLEARANCE_LAST),
    ),
    StrategySpec::hole(
        ui_kinds!("Ream", Holes, "reaming"),
        fields!(
            COMMON_CUT,
            &[&TOOL, &CYCLE, &DWELL, &FLOOR_Z],
            CLEARANCE_LAST
        ),
    ),
    StrategySpec {
        parameter_condition: &[
            (PECK.native, "drilling"),
            (PLUNGE.native, "bore"),
            (STEPDOWN.native, "bore"),
            (STEPOVER.native, "bore"),
        ],
        ..StrategySpec::hole(
            ui_kinds!("Drill or bore holes", Holes, "holes"),
            fields!(COMMON_CUT, DRILL_CYCLE, BORE_CUT, CLEARANCE_LAST),
        )
    },
    StrategySpec::hole(
        ui_kinds!("Counterbore", Holes, "counterbore"),
        fields!(
            COMMON_CUT,
            &[&TOOL],
            BORE_CUT,
            &[&DWELL, &FLOOR_Z],
            CLEARANCE_LAST
        ),
    ),
    StrategySpec {
        chain: Chain::Custom(plan_roughing),
        seeds_rolling_stock: true,
        coolant: CoolantLookup::Calculated,
        ..StrategySpec::new(
            ui_kinds!("Mill slot", Roughing, "slot"),
            fields!(
                COMMON_CUT,
                TOOL_PLUNGE,
                &[
                    &STEPDOWN,
                    &STEPOVER,
                    &LEAVE_WALLS,
                    &LEAVE_FLOORS,
                    &FLOOR_Z,
                    &CHIP_CLEARANCE
                ],
                CLEARANCE_LAST,
            ),
            capabilities::UNMAPPED,
            || Box::new(next_slot::Planner),
        )
    },
    StrategySpec::hole(
        ui_kinds!("Thread mill", Holes, "thread", "thread_mill"),
        fields!(COMMON_CUT, TOOL_PLUNGE, THREAD_PASSES, CLEARANCE_LAST),
    ),
    StrategySpec::new(
        ui_kinds!("Finish walls", Finishing, "wall_finish"),
        fields!(
            COMMON_CUT,
            TOOL_PLUNGE,
            &[
                &STEPDOWN,
                &FLOOR_Z,
                &LEAVE_WALLS,
                &LEAVE_FLOORS,
                &CUT_DIRECTION,
                &SPRING_PASSES,
                &RA
            ],
            CLEARANCE_LAST,
        ),
        capabilities::WALL,
        || Box::new(next_wall::Planner),
    ),
    StrategySpec {
        chain: Chain::Custom(chamfer::checked_path),
        ..StrategySpec::new(
            ui_kinds!("Chamfer edges", Edges, "edge_chamfer"),
            fields!(
                COMMON_CUT,
                TOOL_PLUNGE,
                &[&CHAMFER_WIDTH, &CHAMFER_ANGLE, &CUT_DIRECTION],
                CLEARANCE_LAST
            ),
            capabilities::CHAMFER,
            || Box::new(chamfer::Planner),
        )
    },
    StrategySpec {
        chain: Chain::Finishing,
        ..StrategySpec::new(
            ui_kinds!("Rest finishing", Rest, "rest"),
            fields!(
                COMMON_CUT,
                REST_COMMON,
                REST_FIELDS,
                &[&FINISH_STRATEGY, &REST_SLOPE, &PASS_ANGLE, &STEPDOWN]
            ),
            capabilities::REST,
            || Box::new(rest::RestPlanner),
        )
    },
    StrategySpec {
        chain: Chain::Finishing,
        seeds_rolling_stock: true,
        ..StrategySpec::new(
            ui_kinds!("Rest roughing", Rest, "rest_rough"),
            fields!(COMMON_CUT, REST_COMMON, REST_FIELDS, &[&STEPDOWN]),
            capabilities::REST_ROUGH,
            || Box::new(rest::RestPlanner),
        )
    },
    StrategySpec {
        chain: Chain::Finishing,
        ..StrategySpec::new(
            ui_kinds!("Pencil finishing", Rest, "pencil"),
            fields!(COMMON_CUT, REST_COMMON, REST_FIELDS, &[&OFFSET_PASSES]),
            capabilities::PENCIL,
            || Box::new(rest::RestPlanner),
        )
    },
    StrategySpec {
        listed: false,
        ..StrategySpec::new(
            ui_kinds!("Trace", Other, "trace"),
            fields!(COMMON_CUT, TOOL_PLUNGE, &[&FLOOR_Z, &STEPDOWN]),
            capabilities::TRACE,
            || Box::new(trace::Planner),
        )
    },
    StrategySpec {
        listed: false,
        ..StrategySpec::hole(
            ui_kinds!("Helical bore", Holes, "bore"),
            fields!(COMMON_CUT, &[&TOOL], BORE_CUT, &[&DEPTH_Z], CLEARANCE_LAST),
        )
    },
];

pub fn specs() -> &'static [StrategySpec] {
    SPECS
}

pub fn spec(kind: &str) -> Option<&'static StrategySpec> {
    specs()
        .iter()
        .find(|strategy| strategy.ui_kinds.iter().any(|ui| ui.kind == kind))
}

#[cfg(test)]
mod tests {
    use std::{any::type_name, collections::BTreeSet};

    use super::*;
    use crate::engine::NextRegistry;

    #[test]
    fn production_registry_preserves_kind_order_and_planner_families() {
        let registry = NextRegistry::production();
        assert_eq!(registry.planners.len(), 23);
        let former_registry = [
            ("bore", type_name::<holes::Planner>()),
            ("counterbore", type_name::<holes::Planner>()),
            ("drilling", type_name::<holes::Planner>()),
            ("edge_chamfer", type_name::<chamfer::Planner>()),
            ("facing", type_name::<facing::Planner>()),
            ("flat_finish", type_name::<next_floor::Planner>()),
            ("holes", type_name::<holes::Planner>()),
            ("outside_profile", type_name::<contour::Planner>()),
            (
                "parallel_finish",
                type_name::<next_surface::FinishingPlanner>(),
            ),
            ("pencil", type_name::<rest::RestPlanner>()),
            ("reaming", type_name::<holes::Planner>()),
            ("rest", type_name::<rest::RestPlanner>()),
            ("rest_rough", type_name::<rest::RestPlanner>()),
            ("roughing", type_name::<roughing::Planner>()),
            (
                "scallop_finish",
                type_name::<next_surface::FinishingPlanner>(),
            ),
            ("slot", type_name::<next_slot::Planner>()),
            ("spot", type_name::<holes::Planner>()),
            ("spot_drill", type_name::<holes::Planner>()),
            ("swarf_finish", type_name::<next_swarf::Planner>()),
            ("tap", type_name::<holes::Planner>()),
            ("tapping", type_name::<holes::Planner>()),
            ("thread", type_name::<holes::Planner>()),
            ("thread_mill", type_name::<holes::Planner>()),
            ("trace", type_name::<trace::Planner>()),
            ("wall_finish", type_name::<next_wall::Planner>()),
            (
                "waterline_finish",
                type_name::<next_surface::FinishingPlanner>(),
            ),
        ];
        assert!(registry.kinds().eq(former_registry.map(|(kind, _)| kind)));
        for (kind, planner) in former_registry {
            assert!(registry.supports(kind), "{kind}");
            assert_eq!(
                registry.planner(kind).unwrap().planner_type(),
                planner,
                "{kind}"
            );
        }
    }

    #[test]
    fn aliases_resolve_to_their_operation() {
        for (alias, primary) in [
            ("spot_drill", "spot"),
            ("tapping", "tap"),
            ("thread_mill", "thread"),
        ] {
            let strategy = spec(alias).unwrap();
            assert!(std::ptr::eq(strategy, spec(primary).unwrap()));
            assert_eq!(strategy.native_kind, primary);
        }
        for kind in ["bore", "holes", "drilling"] {
            assert_eq!(spec(kind).unwrap().native_kind, kind);
        }
    }

    #[test]
    fn native_and_ui_kinds_are_unique() {
        assert_eq!(specs().len(), 23);
        let mut native = BTreeSet::new();
        let mut ui = BTreeSet::new();
        for strategy in specs() {
            assert!(
                native.insert(strategy.native_kind),
                "{}",
                strategy.native_kind
            );
            for kind in strategy.ui_kinds {
                assert!(ui.insert(kind.kind), "{}", kind.kind);
            }
        }
    }

    #[test]
    fn custom_registry_keeps_exact_kind_names() {
        let mut registry = NextRegistry::default();
        registry.register("custom", trace::Planner);
        registry.register("spot_drill", trace::Planner);
        assert!(registry.kinds().eq(["custom", "spot_drill"]));
        assert!(registry.supports("custom"));
        assert!(registry.supports("spot_drill"));
        assert!(!registry.supports("spot"));
        assert!(spec("custom").is_none());
    }
}
