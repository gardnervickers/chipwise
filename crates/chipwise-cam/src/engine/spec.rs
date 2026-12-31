//! Native operation declarations for the registry and workbench catalog.

use chipwise_camcore::pipeline::OpInput;
use chipwise_contact::ContactBackend;

use super::{
    NextPlanError, NextPlanner, PlannedOperation, chamfer, contour, facing, groove, holes,
    next_floor, next_slot, next_surface, next_swarf, rest, rotary_finish, rotary_rough, trace,
    wrapped_pocket, wrapped_trace,
};
use crate::chain::PlanInput;

pub mod adaptive;
mod capabilities;
pub mod commands;
mod cutting;
mod display;
pub mod heights;
mod kind;
pub(crate) mod naming;
pub mod params;
pub mod picker;
pub mod settings;
pub mod targets;

pub(crate) use cutting::{CutModel, CuttingSpec};
pub use display::{
    CalculatedParams, ChipLoadUnit, ClientDisplay, DisplayName, DisplaySpec, HoleCycle,
    HoleDisplay, calculated_chip_load_unit,
};
pub use kind::{OpKind, UnknownOpKind};
pub(crate) use targets::Resolution;
pub use targets::{
    EdgeTarget, FaceTarget, FeatureKind, HoleKind, NominalHoleTargets, TargetPreset, TargetSpec,
};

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
    Tabs,
}

impl Unit {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "",
            Self::Mm => "mm",
            Self::MmPerMin => "mm/min",
            Self::Mm3 => "mm³",
            Self::Rpm => "rpm",
            Self::Deg => "°",
            Self::DegPerMm => "°/mm",
            Self::Pct => "%",
            Self::Um => "µm",
            Self::Seconds => "s",
            Self::Passes => "passes",
            Self::Tabs => "tabs",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValueKind {
    Positive,
    NonNegative,
    Signed,
    Whole {
        allows_zero: bool,
    },
    Percent,
    TabCount {
        max: u16,
    },
    Slope,
    Choice(&'static [&'static str]),
    Bool(&'static str),
    Text,
    Containment,
    ProfileStart,
    TabPositions,
    /// Fusion-style clearance, retract, feed, top and bottom heights.
    Heights,
    /// A point picked on the part: X, Y and Z in the part's frame.
    PartPoint,
}

/// A [ValueKind::PartPoint] value: X, Y and Z in the part's frame.
pub fn part_point(value: &serde_json::Value) -> Option<[f64; 3]> {
    let point: [f64; 3] = serde_json::from_value(value.clone()).ok()?;
    point.iter().all(|v| v.is_finite()).then_some(point)
}

/// Whether a value is a pick on the part that [resolve_part_pick] reads.
pub fn is_part_pick(value: &serde_json::Value) -> bool {
    let id = |key: &str| value[key].is_string() || value[key].is_u64();
    id("face")
        || id("edge")
            && value["at"]
                .as_f64()
                .is_some_and(|at| (0.0..=1.0).contains(&at))
        || part_point(&value["point"]).is_some()
        || part_point(value).is_some()
}

/// A pick of the part's face `id`, as the workbench sends one.
pub fn face_pick(id: &str) -> serde_json::Value {
    serde_json::json!({ "face": id })
}

/// A pick on the part as the workbench keeps it linked: `{point: [x, y, z]}`
/// in the part's frame, `{face}` (its point deepest along `down`), or
/// `{edge, at}` (the place `at` of the way along the edge). The point, in
/// the part's frame, or `None` when the pick names nothing on this part.
pub fn resolve_part_pick(
    part: &crate::Part,
    pick: &serde_json::Value,
    down: [f64; 3],
) -> Option<[f64; 3]> {
    let id = |value: &serde_json::Value, prefix: &str| match value {
        serde_json::Value::String(id) => {
            id.strip_prefix(prefix).unwrap_or(id).parse::<usize>().ok()
        }
        other => other.as_u64().and_then(|id| usize::try_from(id).ok()),
    };
    let coords = |values: &serde_json::Value| -> Option<Vec<[f64; 3]>> {
        let flat = values.as_array()?;
        flat.chunks_exact(3)
            .map(|p| Some([p[0].as_f64()?, p[1].as_f64()?, p[2].as_f64()?]))
            .collect()
    };
    if let Some(point) = part_point(pick).or_else(|| part_point(&pick["point"])) {
        return Some(point);
    }
    if let Some(face) = pick.get("face").and_then(|face| id(face, "face-")) {
        let range = part.mesh["faces"].get(face)?;
        let (first, count) = (range[0].as_u64()? as usize, range[1].as_u64()? as usize);
        let positions = coords(&part.mesh["positions"])?;
        let indices = part.mesh["indices"].as_array()?;
        let depth = |p: &[f64; 3]| p[0] * down[0] + p[1] * down[1] + p[2] * down[2];
        return indices
            .get(3 * first..3 * (first + count))?
            .iter()
            .filter_map(|index| positions.get(index.as_u64()? as usize).copied())
            .max_by(|a, b| depth(a).total_cmp(&depth(b)));
    }
    let edge = pick.get("edge").and_then(|edge| id(edge, "edge-"))?;
    let at = pick["at"].as_f64().filter(|at| (0.0..=1.0).contains(at))?;
    let points = coords(part.mesh["edges"].get(edge)?)?;
    let length = |a: &[f64; 3], b: &[f64; 3]| {
        ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
    };
    let total: f64 = points.windows(2).map(|w| length(&w[0], &w[1])).sum();
    let mut left = at * total;
    for w in points.windows(2) {
        let step = length(&w[0], &w[1]);
        if left <= step && step > 0.0 {
            let t = left / step;
            return Some(std::array::from_fn(|i| w[0][i] + (w[1][i] - w[0][i]) * t));
        }
        left -= step;
    }
    points.last().copied()
}

/// Spellings for which the server supplies the setting's unit as a fallback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnitDisplay {
    Client,
    ClientAndNative,
    Hidden,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingFamily {
    Cut,
    Feeds,
    Heights,
    Leads,
    Links,
    Orientation,
    Coolant,
    Tool,
    Allowances,
    Holes,
    Threads,
    Tabs,
    FinishLimits,
    Rest,
    Swarf,
    Geometry,
}

impl SettingFamily {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cut => "cut",
            Self::Feeds => "feeds",
            Self::Heights => "heights",
            Self::Leads => "leads",
            Self::Links => "links",
            Self::Orientation => "orientation",
            Self::Coolant => "coolant",
            Self::Tool => "tool",
            Self::Allowances => "allowances",
            Self::Holes => "holes",
            Self::Threads => "threads",
            Self::Tabs => "tabs",
            Self::FinishLimits => "finish-limits",
            Self::Rest => "rest",
            Self::Swarf => "swarf",
            Self::Geometry => "geometry",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Widget {
    Tool,
    Geometry,
    Orientation,
    Point,
    Tabs,
    Range,
    Containment,
    Boundary,
    Avoid,
    Height,
    ProfileStart,
    TabPositions,
    Heights,
}

impl Widget {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Tool => "tool",
            Self::Geometry => "geometry",
            Self::Orientation => "orientation",
            Self::Point => "point",
            Self::Tabs => "tabs",
            Self::Range => "range",
            Self::Containment => "containment",
            Self::Boundary => "boundary",
            Self::Avoid => "avoid",
            Self::Height => "height",
            Self::ProfileStart => "profileStart",
            Self::TabPositions => "tabPositions",
            Self::Heights => "heights",
        }
    }
}

/// A predicate over sibling workbench keys, including the `kind` pseudo-key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VisibleWhen {
    Equals {
        key: &'static str,
        value: &'static str,
    },
    In {
        key: &'static str,
        values: &'static [&'static str],
    },
    Truthy {
        key: &'static str,
    },
    All(&'static [Self]),
    Not(&'static Self),
    /// Keep a pinned value visible so the user can inspect or clear it.
    AuthoredOr(&'static Self),
}

pub struct Setting {
    pub client: &'static str,
    pub native: &'static str,
    pub label: &'static str,
    pub unit: Unit,
    pub kind: ValueKind,
    /// Inspector options, independent of the accepted values in `kind`.
    pub choices: &'static [SettingChoice],
    pub compound: bool,
    /// Shared workbench default, where one is defined.
    pub default: Option<DefaultValue>,
    pub tier: Tier,
    /// Participates in the server's scalar client/native key mapping.
    pub maps: bool,
    /// Whether the server checks the setting's declared value kind.
    pub server_validates: bool,
    pub unit_display: UnitDisplay,
    /// Keep the exact numeric value in the inspector snapshot and input.
    pub exact_number: bool,
    pub choice_error: Option<&'static str>,
    pub family: SettingFamily,
    pub widget: Option<Widget>,
    pub visible_when: Option<VisibleWhen>,
}

#[derive(Clone, Copy)]
pub struct SettingChoice {
    pub value: &'static str,
    pub label: &'static str,
}

impl SettingChoice {
    const fn new(value: &'static str, label: &'static str) -> Self {
        Self { value, label }
    }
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

/// A kind in the workbench namespace, separate from engine registry kinds.
pub struct ClientKind {
    pub id: &'static str,
    pub label: Option<&'static str>,
    pub choice: bool,
    /// Inspector order when this choice differs from the strategy.
    pub inspector_fields: Option<&'static [&'static Setting]>,
    /// Inspector overrides for this picker choice when it differs from the strategy.
    pub overrides: &'static [(&'static str, SettingOverride)],
    pub display: ClientDisplay,
    /// A picker entry that adds another client kind with some settings
    /// already chosen, so a choice made inside a toolpath can be found in
    /// the list of toolpaths too.
    pub creates: Option<ClientCreate>,
}

/// What a preset picker entry adds: a client kind and its chosen settings.
#[derive(Clone, Copy)]
pub struct ClientCreate {
    pub kind: &'static str,
    pub params: &'static [(&'static Setting, &'static str)],
}

impl ClientKind {
    const fn alias(id: &'static str) -> Self {
        Self {
            id,
            label: None,
            choice: false,
            inspector_fields: None,
            overrides: &[],
            display: ClientDisplay::DEFAULT,
            creates: None,
        }
    }

    const fn choice(
        id: &'static str,
        label: &'static str,
        inspector_fields: &'static [&'static Setting],
        overrides: &'static [(&'static str, SettingOverride)],
    ) -> Self {
        Self {
            id,
            label: Some(label),
            choice: true,
            inspector_fields: Some(inspector_fields),
            overrides,
            display: ClientDisplay::DEFAULT,
            creates: None,
        }
    }

    const fn with_display(mut self, display: ClientDisplay) -> Self {
        self.display = display;
        self
    }

    // No kind is a preset at present; the picker still supports them.
    #[allow(dead_code)]
    const fn creating(mut self, create: ClientCreate) -> Self {
        self.creates = Some(create);
        self
    }
}

#[derive(Clone, Copy)]
pub struct SettingOverride {
    pub label: Option<&'static str>,
    pub tier: Option<Tier>,
    pub choices: Option<&'static [SettingChoice]>,
    pub default: Option<DefaultValue>,
    /// Shows the field only when this holds, for this kind alone.
    pub visible_when: Option<VisibleWhen>,
}

impl SettingOverride {
    const EMPTY: Self = Self {
        label: None,
        tier: None,
        choices: None,
        default: None,
        visible_when: None,
    };
}

pub type CustomChain =
    fn(&OpInput<'_>, PlanInput<'_, '_>, ContactBackend) -> Result<PlannedOperation, NextPlanError>;

#[derive(Clone, Copy)]
pub enum Chain {
    Standard,
    /// Standard pass resolution with the pattern's bounded removal volumes.
    Authorized,
    Roughing,
    Finishing,
    Custom(CustomChain),
}

pub use chipwise_chain::capabilities::{AxisMode, ChartKind, Machine, Strategy};

/// The backing library strategy's name and passing cells, projected from its
/// claims in the shared capability matrix.
/// See [StrategySpec::app_supported] for the modes exposed by the application.
pub struct Capabilities {
    pub library: Option<&'static str>,
    pub supported: &'static [(ChartKind, AxisMode, Machine)],
}

#[derive(Clone, Copy)]
pub(crate) enum CoolantLookup {
    OverridesFirst,
    ParamsFirst,
    Calculated,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FinishClass {
    None,
    Surface,
    Rest,
    /// Finishing with selection limits and containment.
    LimitedSelection,
}

impl FinishClass {
    /// Classify the native kind used by the operation.
    pub(crate) fn for_native_kind(kind: OpKind) -> Self {
        kind.spec().finishing
    }
}

pub struct StrategySpec {
    pub(crate) frame_basis: super::frame::FrameBasis,
    /// The built-in strategy turns the rotary while cutting.
    pub turns_during_cut: bool,
    pub native_kind: OpKind,
    pub ui_kinds: &'static [UiKind],
    /// The first entry supplies the display id. Entries marked as choices
    /// supply the picker items.
    pub client_kinds: &'static [ClientKind],
    /// Fixed slots for cutting data, heights and linking.
    pub inspector_common: &'static [&'static Setting],
    /// Ordered strategy slots followed by dedicated controls.
    pub inspector_fields: &'static [&'static Setting],
    pub overrides: &'static [(&'static str, SettingOverride)],
    pub settings: &'static [&'static Setting],
    pub chain: Chain,
    /// The built-in planner submits its actual operation once to the
    /// standard chain. Planners searching alternatives must leave this off.
    pub(crate) direct_submission: bool,
    /// For a custom chain that resolves its passes and links them with the
    /// standard linker, the same chain keeping the cuts a collision refuses,
    /// each located. The built-in chains have their own.
    pub(crate) preview: Option<CustomChain>,
    /// Seed rolling linking from the blank when there is no incoming stock view.
    pub seeds_rolling_stock: bool,
    pub parameter_condition: &'static [(&'static str, &'static str)],
    pub listed: bool,
    pub capabilities: Capabilities,
    /// Chart and axis cells used by the application adapters. Tilted means
    /// an operation indexed away from the physical setup's tool axis.
    pub app_supported: &'static [(ChartKind, AxisMode, Machine)],
    pub planner: fn() -> Box<dyn NextPlanner>,
    pub(crate) coolant: CoolantLookup,
    pub targets: TargetSpec,
    pub(crate) cutting: CuttingSpec,
    naming: naming::NamingSpec,
    pub(crate) finishing: FinishClass,
    /// A collision trims the stretch it blocks instead of refusing the
    /// toolpath. Each pass takes only the finishing skin, so a stretch left
    /// out keeps its stock without any later pass relying on it.
    pub(crate) trims_locally: bool,
    /// The strategy cuts level by level with the standard chain, each cut
    /// relying on those before it. A collision trims the stretch it blocks
    /// only when every cut relying on that stretch is left out too.
    pub(crate) carries_trims: bool,
    pub display: DisplaySpec,
    pub(crate) template: Option<TemplateSpec>,
    /// Heights the planner honors beyond those implied by its settings.
    pub heights: heights::HeightSupport,
}

/// Surface setting groups controlled by other operator choices.
pub(crate) enum FinishLinkCondition {
    Ramps,
    Custom,
    SeparateExit,
}

impl FinishLinkCondition {
    fn visibility(self) -> VisibleWhen {
        const CUSTOM: VisibleWhen = VisibleWhen::Equals {
            key: FINISH_LEADS.client,
            value: "custom",
        };
        match self {
            Self::Ramps => VisibleWhen::Truthy {
                key: ALLOW_FINISH_RAMPS.client,
            },
            Self::Custom => CUSTOM,
            Self::SeparateExit => VisibleWhen::All(&[CUSTOM, LEAD_OUT_VISIBLE]),
        }
    }
}

impl StrategySpec {
    const fn new(
        ui_kinds: &'static [UiKind],
        settings: &'static [&'static Setting],
        capabilities: Capabilities,
        planner: fn() -> Box<dyn NextPlanner>,
    ) -> Self {
        Self {
            frame_basis: super::frame::FrameBasis::Operation,
            turns_during_cut: false,
            native_kind: OpKind::named(ui_kinds[0].kind),
            ui_kinds,
            client_kinds: &[],
            inspector_common: client::COMMON,
            inspector_fields: &[],
            overrides: &[],
            settings,
            chain: Chain::Standard,
            direct_submission: false,
            preview: None,
            seeds_rolling_stock: false,
            parameter_condition: &[],
            listed: true,
            capabilities,
            planner,
            coolant: CoolantLookup::ParamsFirst,
            app_supported: capabilities::PLANAR_FIXED,
            targets: targets::NONE,
            cutting: CuttingSpec::UNSUPPORTED,
            naming: naming::NamingSpec::Generic,
            finishing: FinishClass::None,
            trims_locally: matches!(ui_kinds[0].group, Group::Finishing),
            carries_trims: false,
            display: DisplaySpec::DEFAULT,
            template: None,
            heights: heights::HeightSupport::MILLING,
        }
    }

    const fn hole(ui_kinds: &'static [UiKind], settings: &'static [&'static Setting]) -> Self {
        Self {
            coolant: CoolantLookup::OverridesFirst,
            heights: heights::HeightSupport::HOLES,
            ..Self::new(ui_kinds, settings, capabilities::HOLES, || {
                Box::new(holes::Planner)
            })
        }
    }

    /// Whether this toolpath can cut at a locked angle away from the setup's
    /// tool axis. One that resolves its frame from the setup cannot.
    pub(crate) fn indexes(&self) -> bool {
        self.app_supported
            .iter()
            .any(|cell| matches!(cell, (ChartKind::Tilted, AxisMode::Fixed, _)))
    }

    /// Rest target faces are already authored contact masks.
    pub fn displays_rest_contact_faces(&self) -> bool {
        self.finishing == FinishClass::Rest
    }

    /// A pattern can share surface entry and exit rules even when
    /// its guides replace ordinary containment controls.
    pub(crate) fn uses_finish_links(&self) -> bool {
        self.settings
            .iter()
            .any(|setting| setting.native == FINISH_LEADS.native)
    }

    pub(crate) fn finish_link_condition(&self, field: &Setting) -> Option<FinishLinkCondition> {
        if !self.uses_finish_links() {
            return None;
        }
        if field.native == RAMP.native || field.native == RAMP_ANGLE.native {
            return Some(FinishLinkCondition::Ramps);
        }
        if LEAD_GEOMETRY
            .iter()
            .any(|shape| shape.native == field.native)
        {
            return Some(if field.visible_when == Some(LEAD_OUT_VISIBLE) {
                FinishLinkCondition::SeparateExit
            } else {
                FinishLinkCondition::Custom
            });
        }
        None
    }

    pub fn visibility(&self, field: &Setting) -> Option<VisibleWhen> {
        if let Some(condition) = self.finish_link_condition(field) {
            return Some(condition.visibility());
        }
        if field.client == settings::STEPDOWN.client
            && self
                .settings
                .iter()
                .any(|setting| setting.native == settings::MULTIPLE_DEPTHS.native)
        {
            return Some(VisibleWhen::Truthy {
                key: settings::MULTIPLE_DEPTHS.client,
            });
        }
        self.parameter_condition
            .iter()
            .find_map(|&(native, condition)| {
                (native == field.native).then_some(match condition {
                    // Both workbench choices use the engine's drilling method.
                    "drilling" => VisibleWhen::In {
                        key: "kind",
                        values: &["drill", "peck"],
                    },
                    choice => VisibleWhen::Equals {
                        key: "kind",
                        value: choice,
                    },
                })
            })
            .or(field.visible_when)
    }
}

/// Whether an operation turns the rotary while it cuts rather than cutting
/// at one fixed index.
pub(crate) fn turns_during_cut(kind: OpKind) -> bool {
    kind.spec().turns_during_cut
}

/// Geometry supplied directly by an authored operation.
#[derive(Clone, Copy)]
pub(crate) struct TemplateSpec {
    pub(crate) authored_fields: &'static [&'static str],
    pub(crate) seed_from_roughing: bool,
}

impl TemplateSpec {
    const FLOOR: Self = Self::new(&["floor_z"]);
    const ROUGHING_FLOOR: Self = Self {
        seed_from_roughing: true,
        ..Self::FLOOR
    };

    const fn new(authored_fields: &'static [&'static str]) -> Self {
        Self {
            authored_fields,
            seed_from_roughing: false,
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

mod client;

macro_rules! ui_kinds {
    ($label:expr, $group:ident, $($kind:expr),+ $(,)?) => {
        &[$(UiKind { kind: $kind, label: $label, group: Group::$group }),+]
    };
}

use settings::*;

const CLEARANCE_LAST: &[&Setting] = &[&CLEARANCE, &HEIGHTS];
const FINISH_LINKS: &[&Setting] = fields!(&[&FINISH_START, &FINISH_END], GUIDED_LINKS);
const GUIDED_LINKS: &[&Setting] = fields!(
    &[&ALLOW_FINISH_RAMPS, &RAMP_ANGLE, &RAMP, &FINISH_LEADS],
    LEAD_GEOMETRY,
);
const FINISH_SELECTION: &[&Setting] = fields!(
    &[&RA, &FLOOR_Z, &STOCK_TO_LEAVE, &MACHINE_OVER_OPENINGS],
    FINISH_LIMITS
);

macro_rules! client_aliases {
    ($id:expr => $display:expr $(, $alias:literal)* $(,)?) => {
        &[
            ClientKind::alias($id).with_display($display),
            $(ClientKind::alias($alias)),*
        ]
    };
    ($($id:literal),+ $(,)?) => {
        &[$(ClientKind::alias($id)),+]
    };
}

pub(crate) const SWARF_CLIENT: &str = "swarf";

static SPECS: &[StrategySpec] = &[
    StrategySpec {
        client_kinds: client_aliases!("facing" => ClientDisplay::named("Face stock")),
        direct_submission: true,
        inspector_fields: client::FACING_FIELDS,
        overrides: client::FACING,
        coolant: CoolantLookup::OverridesFirst,
        targets: targets::FACING_TARGETS,
        cutting: cutting::FACING,
        naming: naming::FACING,
        display: DisplaySpec::params(CalculatedParams::Facing),
        template: Some(TemplateSpec::FLOOR),
        carries_trims: true,
        ..StrategySpec::new(
            ui_kinds!("Face stock", Facing, targets::FACING.as_str()),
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
                    &CUT_DIRECTION,
                    &FACE_SKIM_ENABLED,
                    &FACE_SKIM,
                    &FACE_SKIM_FEED,
                    &FACE_RUN_PAST,
                    &FACE_OVERLAP,
                ],
                CLEARANCE_LAST,
            ),
            capabilities::FACING,
            || Box::new(facing::Planner),
        )
    },
    StrategySpec {
        client_kinds: client_aliases!(adaptive::KIND => ClientDisplay::named(adaptive::LABEL)),
        inspector_fields: client::ROUGHING_FIELDS,
        overrides: client::ROUGHING,
        chain: Chain::Roughing,
        coolant: CoolantLookup::ParamsFirst,
        targets: targets::ROUGHING_TARGETS,
        cutting: cutting::ROUGHING,
        naming: naming::ROUGHING,
        template: Some(TemplateSpec::ROUGHING_FLOOR),
        frame_basis: super::frame::FrameBasis::WorkOrigin,
        ..StrategySpec::new(
            ui_kinds!(adaptive::LABEL, Roughing, targets::ROUGHING.as_str()),
            fields!(
                COMMON_CUT,
                TOOL_PLUNGE,
                // Adaptive Roughing feeds its helix and ramp entries at it.
                &[&RAMP],
                &[
                    &STEPDOWN,
                    &FINE_STEPDOWN,
                    &STEPOVER,
                    &FLOOR_Z,
                    &LEAVE_WALLS,
                    &LEAVE_FLOORS,
                    &ENGAGEMENT,
                    &BOUNDARY,
                    &CONTAINMENT,
                    &AVOID,
                    &BOUNDARY_CONTAINMENT,
                    &BOUNDARY_OFFSET,
                    &RESERVE_HOLES,
                    &PREPARED_START,
                    &REQUIRE_PREPARED_START,
                    &OUTSIDE_ONLY,
                    &RAMP_ANGLE,
                    &ADAPTIVE_TRAVERSAL,
                    &STAY_DOWN,
                    &NO_ENGAGEMENT_FEED,
                ],
                CLEARANCE_LAST,
            ),
            // No gate coupon backs Adaptive Roughing; its cells are app_supported.
            capabilities::UNMAPPED,
            // The application registers the native adapter.
            || Box::new(adaptive::Unavailable),
        )
    },
    StrategySpec {
        client_kinds: client_aliases!("parallel" => ClientDisplay::named("Parallel finish")),
        inspector_common: client::SURFACE_COMMON,
        inspector_fields: client::PARALLEL_FIELDS,
        overrides: client::PARALLEL,
        chain: Chain::Finishing,
        targets: targets::SURFACE,
        cutting: cutting::PARALLEL,
        naming: naming::PARALLEL,
        finishing: FinishClass::Surface,
        template: Some(TemplateSpec::ROUGHING_FLOOR),
        ..StrategySpec::new(
            ui_kinds!(
                "3D parallel finishing",
                Finishing,
                targets::PARALLEL_FINISH.as_str()
            ),
            fields!(
                &[&STAY_DOWN, &WHEN_BLOCKED],
                COMMON_CUT,
                TOOL_PLUNGE,
                &[
                    &SCALLOP_HEIGHT,
                    &CROSSOVER,
                    &STEPOVER,
                    &PASS_ANGLE,
                    &LINKING,
                    &LINK_ORDER
                ],
                &[&CUT_DIRECTION],
                FINISH_LINKS,
                FINISH_SELECTION,
                CLEARANCE_LAST
            ),
            capabilities::PARALLEL,
            || Box::new(next_surface::FinishingPlanner),
        )
    },
    StrategySpec {
        client_kinds: client_aliases!("guided" => ClientDisplay::named("Guided finish")),
        inspector_common: client::GUIDED_COMMON,
        inspector_fields: client::GUIDED_FIELDS,
        overrides: client::GUIDED,
        chain: Chain::Finishing,
        targets: targets::GUIDED,
        cutting: cutting::GUIDED,
        naming: naming::NamingSpec::Fixed("Guided finish"),
        finishing: FinishClass::LimitedSelection,
        trims_locally: false,
        template: Some(TemplateSpec::new(&["part_chains", "resolved_chains"])),
        ..StrategySpec::new(
            ui_kinds!(
                "Guided ball finishing",
                Finishing,
                OpKind::GuidedFinish.as_str()
            ),
            fields!(
                COMMON_CUT,
                TOOL_PLUNGE,
                &[
                    &SCALLOP_HEIGHT,
                    &STEPOVER,
                    &LINKING,
                    &CUT_DIRECTION,
                    &STOCK_TO_LEAVE
                ],
                GUIDED_LINKS,
                CLEARANCE_LAST
            ),
            capabilities::UNMAPPED,
            || Box::new(next_surface::FinishingPlanner),
        )
    },
    StrategySpec {
        client_kinds: client_aliases!("waterline" => ClientDisplay::WATERLINE),
        inspector_common: client::SURFACE_COMMON,
        inspector_fields: client::WATERLINE_FIELDS,
        overrides: client::WATERLINE,
        chain: Chain::Finishing,
        targets: targets::SURFACE,
        cutting: cutting::WATERLINE,
        naming: naming::WATERLINE,
        finishing: FinishClass::Surface,
        template: Some(TemplateSpec::FLOOR),
        ..StrategySpec::new(
            ui_kinds!(
                "3D waterline finishing",
                Finishing,
                targets::WATERLINE_FINISH.as_str()
            ),
            fields!(
                &[&STAY_DOWN, &WHEN_BLOCKED],
                COMMON_CUT,
                TOOL_PLUNGE,
                &[&SCALLOP_HEIGHT, &STEPDOWN, &STEPOVER, &LINK_ORDER],
                FINISH_LINKS,
                FINISH_SELECTION,
                CLEARANCE_LAST
            ),
            capabilities::WATERLINE,
            || Box::new(next_surface::FinishingPlanner),
        )
    },
    StrategySpec {
        client_kinds: client_aliases!(SWARF_CLIENT => ClientDisplay::named("Swarf flank finish")),
        direct_submission: true,
        // Solver-owned axes can require a spherical clearance surface.
        // A Z level in the guide chart cannot set its radius.
        heights: heights::HeightSupport {
            clearance: false,
            ..heights::HeightSupport::MILLING
        },
        inspector_common: client::SWARF_COMMON,
        inspector_fields: client::SWARF_FIELDS,
        overrides: client::SWARF,
        app_supported: capabilities::SWARF_APP,
        targets: targets::SWARF,
        cutting: cutting::SWARF,
        naming: naming::SWARF,
        finishing: FinishClass::LimitedSelection,
        template: Some(TemplateSpec::new(&[
            "lower_guide",
            "upper_guide",
            "swarf_synchronization",
        ])),
        frame_basis: super::frame::FrameBasis::ResolvedRotation,
        ..StrategySpec::new(
            ui_kinds!(
                "Swarf flank finishing",
                Finishing,
                targets::SWARF_FINISH.as_str()
            ),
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
                    &HEIGHTS,
                ],
            ),
            capabilities::SWARF,
            || Box::new(next_swarf::Planner),
        )
    },
    StrategySpec {
        client_kinds: client_aliases!("steepShallow" => ClientDisplay::named("Steep and shallow finish")),
        inspector_common: client::SURFACE_COMMON,
        inspector_fields: client::STEEP_SHALLOW_FIELDS,
        overrides: client::STEEP_SHALLOW,
        chain: Chain::Finishing,
        // The adapter resolves its frame from the setup; the library's own
        // cells are the gate's evidence.
        app_supported: capabilities::SETUP_FIXED,
        targets: targets::SURFACE,
        cutting: cutting::PARALLEL,
        naming: naming::STEEP_SHALLOW,
        finishing: FinishClass::Surface,
        template: Some(TemplateSpec::ROUGHING_FLOOR),
        ..StrategySpec::new(
            ui_kinds!(
                "3D steep and shallow finishing",
                Finishing,
                targets::STEEP_SHALLOW_FINISH.as_str()
            ),
            fields!(
                &[&STAY_DOWN, &WHEN_BLOCKED],
                COMMON_CUT,
                TOOL_PLUNGE,
                &[
                    &CROSSOVER_SLOPE,
                    &SLOPE_OVERLAP,
                    &STEPDOWN,
                    &STEPOVER,
                    &PASS_ANGLE,
                    &LINKING,
                    &LINK_ORDER,
                    &CUT_DIRECTION,
                ],
                FINISH_LINKS,
                FINISH_SELECTION,
                CLEARANCE_LAST
            ),
            capabilities::STEEP_SHALLOW,
            || Box::new(next_surface::FinishingPlanner),
        )
    },
    StrategySpec {
        client_kinds: client_aliases!("scallop" => ClientDisplay::named("Scallop finish")),
        inspector_common: client::SURFACE_COMMON,
        inspector_fields: client::FINISH_3D_FIELDS,
        overrides: client::FINISH_3D,
        chain: Chain::Finishing,
        targets: targets::SURFACE,
        cutting: cutting::SCALLOP,
        naming: naming::SCALLOP,
        finishing: FinishClass::Surface,
        ..StrategySpec::new(
            ui_kinds!(
                "3D scallop finishing",
                Finishing,
                OpKind::ScallopFinish.as_str()
            ),
            fields!(
                &[&STAY_DOWN, &WHEN_BLOCKED],
                COMMON_CUT,
                TOOL_PLUNGE,
                &[&STEPOVER, &CUT_DIRECTION],
                FINISH_LINKS,
                FINISH_SELECTION,
                CLEARANCE_LAST
            ),
            capabilities::SCALLOP,
            || Box::new(next_surface::FinishingPlanner),
        )
    },
    StrategySpec {
        client_kinds: client_aliases!("flatFinish" => ClientDisplay::named("Flat finish")),
        inspector_fields: client::FLAT_FINISH_FIELDS,
        overrides: client::FLAT_FINISH,
        targets: targets::FLAT,
        cutting: cutting::FLAT,
        naming: naming::FLAT,
        finishing: FinishClass::LimitedSelection,
        display: DisplaySpec {
            flat_finish_stock_limits: true,
            ..DisplaySpec::DEFAULT
        },
        template: Some(TemplateSpec::FLOOR),
        ..StrategySpec::new(
            ui_kinds!(
                "Finish flat faces",
                Finishing,
                targets::FLAT_FINISH.as_str()
            ),
            fields!(
                &[&STAY_DOWN],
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
                    &BOUNDARY_CLEANUP,
                    &FLOOR_OPENINGS,
                    &CUT_OVER_HOLES,
                    &FLOOR_ENTRY,
                    &CUT_DIRECTION,
                    &BOUNDARY,
                    &CONTAINMENT,
                    // Heights' Top and Bottom set this band: floors outside it are left.
                    &HEIGHT,
                ],
                LEADS,
                CLEARANCE_LAST,
            ),
            capabilities::FLOOR,
            || Box::new(next_floor::Planner),
        )
    },
    StrategySpec {
        client_kinds: client_aliases!("contour" => ClientDisplay::named("2D Contour")),
        inspector_common: client::PROFILE_COMMON,
        inspector_fields: client::PROFILE_FIELDS,
        overrides: client::OUTSIDE_PROFILE,
        targets: targets::CONTOUR,
        cutting: cutting::PROFILE,
        naming: naming::PROFILE,
        template: Some(TemplateSpec::new(&[
            "outer",
            "holes",
            "boundaries",
            "floor_z",
            "top_z",
            "profile_entry",
        ])),
        carries_trims: true,
        ..StrategySpec::new(
            ui_kinds!("2D Contour", Profile, targets::OUTSIDE_PROFILE.as_str()),
            fields!(
                &[&STAY_DOWN],
                COMMON_CUT,
                TOOL_PLUNGE,
                &[&RAMP],
                &[
                    &SIDE,
                    &MULTIPLE_DEPTHS,
                    &STEPDOWN,
                    &STEPOVER,
                    &ROUGHING_PASSES,
                    &ROUGHING_STEPDOWN,
                    &ROUGHING_STEPOVER,
                    &ROUGHING_FEED,
                    &FINISH_PASSES_ENABLED,
                    &FINISH_PASSES,
                    &FINISH_STEPOVER,
                    &FLOOR_Z,
                    &STARTING_STOCK,
                    &LEAVE_WALLS,
                    &LEAVE_FLOORS,
                    &SPRING_PASSES,
                    &CUT_DIRECTION,
                    &CONTOUR_BOTH_WAYS,
                    &TABS,
                    &RA,
                    &BREAKTHROUGH,
                    &COMPENSATION,
                    &START_POINT,
                    &RAMP_ANGLE,
                    &TANGENT_EXTENSION,
                    &TANGENT_END_DIFFERENT,
                    &TANGENT_END_EXTENSION,
                    &STOCK_EXIT,
                ],
                LEADS,
                CLEARANCE_LAST,
            ),
            capabilities::CONTOUR,
            || Box::new(contour::Planner),
        )
    },
    StrategySpec {
        client_kinds: &[
            ClientKind::alias("spot")
                .with_display(ClientDisplay::PER_REV.with_hole_cycle(HoleCycle::Spot, true)),
            ClientKind::alias("spot_drill")
                .with_display(ClientDisplay::DEFAULT.with_hole_cycle(HoleCycle::Spot, false)),
        ],
        inspector_fields: client::SPOT_FIELDS,
        overrides: client::SPOT,
        targets: targets::SPOT_TARGETS,
        cutting: cutting::SPOT,
        naming: naming::SPOT,
        ..StrategySpec::hole(
            ui_kinds!("Spot drill", Holes, targets::SPOT.as_str(), "spot_drill"),
            fields!(
                COMMON_CUT,
                &[&TOOL, &SPOT_DIAMETER, &CYCLE, &DWELL, &DEPTH_Z],
                CLEARANCE_LAST
            ),
        )
    },
    StrategySpec {
        client_kinds: &[
            ClientKind::alias("tap")
                .with_display(ClientDisplay::TAP.with_hole_cycle(HoleCycle::Tap, true)),
            ClientKind::alias("tapping")
                .with_display(ClientDisplay::DEFAULT.with_hole_cycle(HoleCycle::Tap, false)),
        ],
        inspector_fields: client::TAP_FIELDS,
        overrides: client::TAP,
        targets: targets::TAP,
        cutting: cutting::TAP,
        naming: naming::TAP,
        display: DisplaySpec::params(CalculatedParams::Thread),
        ..StrategySpec::hole(
            ui_kinds!("Tap", Holes, targets::TAP_KIND.as_str(), "tapping"),
            fields!(
                &[
                    &SPINDLE_RPM,
                    &STICKOUT,
                    &TOOL,
                    &TAP_DRILL,
                    &PITCH,
                    &TAP_LEAD,
                    &THREAD_HAND
                ],
                CLEARANCE_LAST,
            ),
        )
    },
    StrategySpec {
        client_kinds: client_aliases!(
            targets::DRILLING_KIND.as_str() => ClientDisplay::DEFAULT.with_hole_cycle(HoleCycle::Drill, false)
        ),
        inspector_fields: client::DRILLING_FIELDS,
        overrides: client::DRILLING,
        targets: targets::DRILLING,
        cutting: cutting::DRILLING,
        ..StrategySpec::hole(
            ui_kinds!("Drill", Holes, targets::DRILLING_KIND.as_str()),
            fields!(COMMON_CUT, DRILL_CYCLE, &[&PILOT_DIAMETER], CLEARANCE_LAST),
        )
    },
    StrategySpec {
        client_kinds: client_aliases!(
            targets::REAMING_KIND.as_str() => ClientDisplay::DEFAULT.with_hole_cycle(HoleCycle::Ream, false)
        ),
        inspector_fields: client::REAMING_FIELDS,
        overrides: client::REAMING,
        targets: targets::DRILLING,
        cutting: cutting::REAMING,
        ..StrategySpec::hole(
            ui_kinds!("Ream", Holes, targets::REAMING_KIND.as_str()),
            fields!(
                COMMON_CUT,
                &[&TOOL, &CYCLE, &DWELL, &FLOOR_Z],
                CLEARANCE_LAST
            ),
        )
    },
    StrategySpec {
        client_kinds: &[
            ClientKind::alias("holes")
                .with_display(ClientDisplay::DEFAULT.with_hole_cycle(HoleCycle::Drill, true)),
            ClientKind::choice("drill", "Drill", client::DRILL_FIELDS, client::DRILL)
                .with_display(ClientDisplay::DRILL.with_hole_cycle(HoleCycle::Drill, true)),
            ClientKind::choice(
                "peck",
                "Peck drill",
                client::DRILL_FIELDS,
                client::PECK_DRILL,
            )
            .with_display(ClientDisplay::DRILL.with_hole_cycle(HoleCycle::Peck, true)),
            ClientKind::choice("bore", "Helical bore", client::BORE_FIELDS, client::BORE)
                .with_display(ClientDisplay::BORE.with_hole_cycle(HoleCycle::Bore, true)),
        ],
        parameter_condition: &[
            (PECK.native, "drilling"),
            (PLUNGE.native, "bore"),
            (STEPDOWN.native, "bore"),
        ],
        targets: targets::HOLE_TARGETS,
        cutting: cutting::HOLES,
        naming: naming::HOLES,
        display: DisplaySpec {
            calculated_params: CalculatedParams::Depth {
                top: "bore_top_z",
                bottom: "bottom_z",
            },
            hole_cycles: Some(&display::HOLE_CYCLES),
            ..DisplaySpec::DEFAULT
        },
        template: Some(TemplateSpec::new(&[
            "centers",
            "diameter",
            "top_z",
            "bore_top_z",
            "bottom_z",
            "bottom",
            "exit_clear_mm",
        ])),
        ..StrategySpec::hole(
            ui_kinds!("Drill or bore holes", Holes, targets::HOLES.as_str()),
            fields!(COMMON_CUT, DRILL_CYCLE, BORE_CUT, CLEARANCE_LAST),
        )
    },
    StrategySpec {
        client_kinds: client_aliases!(
            "counterbore" => ClientDisplay::diameter("Counterbore")
                .with_hole_cycle(HoleCycle::Counterbore, true)
        ),
        inspector_fields: client::BORE_FIELDS,
        overrides: client::BORE,
        targets: targets::COUNTERBORE,
        cutting: cutting::COUNTERBORE,
        naming: naming::COUNTERBORE,
        display: DisplaySpec::params(CalculatedParams::Depth {
            top: "top_z",
            bottom: "floor_z",
        }),
        template: Some(TemplateSpec::new(&[
            "centers", "diameter", "top_z", "floor_z",
        ])),
        ..StrategySpec::hole(
            ui_kinds!("Counterbore", Holes, targets::COUNTERBORE_KIND.as_str()),
            fields!(COMMON_CUT, &[&TOOL], BORE_CUT, &[&FLOOR_Z], CLEARANCE_LAST),
        )
    },
    StrategySpec {
        client_kinds: client_aliases!("groove"),
        inspector_fields: &[
            &STEPDOWN,
            &STEPOVER,
            &LEAVE_WALLS,
            &LEAVE_ROOF,
            &LEAVE_FLOORS,
            &TOOL,
        ],
        seeds_rolling_stock: true,
        coolant: CoolantLookup::Calculated,
        targets: targets::GROOVE,
        cutting: cutting::GROOVE,
        naming: naming::NamingSpec::Fixed("Groove"),
        ..StrategySpec::new(
            ui_kinds!("Groove", Roughing, "groove"),
            fields!(
                COMMON_CUT,
                TOOL_PLUNGE,
                &[
                    &STEPDOWN,
                    &STEPOVER,
                    &LEAVE_WALLS,
                    &LEAVE_ROOF,
                    &LEAVE_FLOORS
                ],
                CLEARANCE_LAST
            ),
            capabilities::UNMAPPED,
            || Box::new(groove::Planner),
        )
    },
    StrategySpec {
        client_kinds: client_aliases!("slot"),
        inspector_fields: client::SLOT_FIELDS,
        overrides: client::SLOT,
        chain: Chain::Roughing,
        seeds_rolling_stock: true,
        coolant: CoolantLookup::Calculated,
        targets: targets::SLOT_TARGETS,
        cutting: cutting::SLOT,
        naming: naming::SLOT,
        template: Some(TemplateSpec::new(&[
            "a", "b", "width", "top_z", "rim_z", "floor_z", "bottom", "ends",
        ])),
        carries_trims: true,
        ..StrategySpec::new(
            ui_kinds!("Mill slot", Roughing, targets::SLOT.as_str()),
            fields!(
                &[&STAY_DOWN],
                COMMON_CUT,
                TOOL_PLUNGE,
                &[&RAMP],
                &[
                    &SLOT_GUIDE_MODE,
                    &SLOT_WIDTH,
                    &SLOT_START_END,
                    &SLOT_FINISH_END,
                    &TANGENTIAL_EXTENSION,
                    &STEPDOWN,
                    &LEAVE_WALLS,
                    &LEAVE_FLOORS,
                    &FLOOR_Z,
                    &CHIP_CLEARANCE,
                    &RAMP_ANGLE,
                ],
                CLEARANCE_LAST,
            ),
            capabilities::SLOT,
            || Box::new(next_slot::Planner),
        )
    },
    StrategySpec {
        client_kinds: &[
            ClientKind::alias("threadMill").with_display(
                ClientDisplay::named("Thread mill").with_hole_cycle(HoleCycle::ThreadMill, true),
            ),
            ClientKind::alias("thread_mill")
                .with_display(ClientDisplay::DEFAULT.with_hole_cycle(HoleCycle::ThreadMill, false)),
        ],
        inspector_fields: client::THREAD_FIELDS,
        overrides: client::THREAD_MILL,
        targets: targets::THREAD_TARGETS,
        cutting: cutting::THREAD,
        naming: naming::THREAD,
        display: DisplaySpec::params(CalculatedParams::Thread),
        ..StrategySpec::hole(
            ui_kinds!(
                "Thread mill",
                Holes,
                targets::THREAD.as_str(),
                "thread_mill"
            ),
            fields!(
                COMMON_CUT,
                TOOL_PLUNGE,
                &[&THREAD_MAJOR, &THREAD_MINOR, &PITCH],
                THREAD_PASSES,
                CLEARANCE_LAST
            ),
        )
    },
    StrategySpec {
        client_kinds: client_aliases!("chamfer" => ClientDisplay::named("Chamfer / deburr")),
        inspector_fields: client::CHAMFER_FIELDS,
        overrides: client::CHAMFER,
        chain: Chain::Custom(chamfer::checked_path),
        preview: Some(chamfer::preview_path),
        targets: targets::CHAMFER,
        cutting: cutting::CHAMFER,
        naming: naming::CHAMFER,
        display: DisplaySpec::params(CalculatedParams::Chamfer),
        ..StrategySpec::new(
            ui_kinds!("Chamfer edges", Edges, targets::EDGE_CHAMFER.as_str()),
            fields!(
                COMMON_CUT,
                TOOL_PLUNGE,
                &[&CHAMFER_WIDTH, &PASSES],
                CLEARANCE_LAST
            ),
            capabilities::CHAMFER,
            || Box::new(chamfer::Planner),
        )
    },
    StrategySpec {
        client_kinds: client_aliases!("rest" => ClientDisplay::named("Rest finishing")),
        trims_locally: true,
        inspector_fields: client::REST_FIELDS,
        overrides: client::REST,
        chain: Chain::Finishing,
        targets: targets::REST,
        cutting: cutting::REST,
        finishing: FinishClass::Rest,
        template: Some(TemplateSpec::FLOOR),
        ..StrategySpec::new(
            ui_kinds!("Rest finishing", Rest, OpKind::Rest.as_str()),
            fields!(
                &[&STAY_DOWN],
                COMMON_CUT,
                REST_COMMON,
                REST_FIELDS,
                &[&REST_SLOPE, &PASS_ANGLE, &STEPDOWN]
            ),
            capabilities::REST,
            || Box::new(rest::RestPlanner),
        )
    },
    StrategySpec {
        client_kinds: client_aliases!("restRough" => ClientDisplay::named("Rest roughing")),
        inspector_fields: client::REST_ROUGH_FIELDS,
        overrides: client::REST_LIMITS,
        chain: Chain::Finishing,
        seeds_rolling_stock: true,
        app_supported: capabilities::SETUP_FIXED,
        targets: targets::REST,
        cutting: cutting::REST_ROUGH,
        finishing: FinishClass::Rest,
        template: Some(TemplateSpec::FLOOR),
        frame_basis: super::frame::FrameBasis::JobSetup,
        ..StrategySpec::new(
            ui_kinds!("Rest roughing", Rest, OpKind::RestRough.as_str()),
            fields!(
                &[&STAY_DOWN],
                COMMON_CUT,
                REST_COMMON,
                REST_FIELDS,
                &[&STEPDOWN]
            ),
            capabilities::REST_ROUGH,
            || Box::new(rest::RestPlanner),
        )
    },
    StrategySpec {
        client_kinds: client_aliases!("pencil" => ClientDisplay::named("Pencil finishing")),
        trims_locally: true,
        inspector_fields: client::PENCIL_FIELDS,
        overrides: client::REST_LIMITS,
        chain: Chain::Finishing,
        targets: targets::REST,
        cutting: cutting::PENCIL,
        finishing: FinishClass::Rest,
        template: Some(TemplateSpec::FLOOR),
        ..StrategySpec::new(
            ui_kinds!("Pencil finishing", Rest, OpKind::Pencil.as_str()),
            fields!(
                &[&STAY_DOWN],
                COMMON_CUT,
                REST_COMMON,
                REST_FIELDS,
                &[&OFFSET_PASSES]
            ),
            capabilities::PENCIL,
            || Box::new(rest::RestPlanner),
        )
    },
    StrategySpec {
        // Picked edges, or authored chart points from a template.
        targets: targets::TRACE_TARGETS,
        cutting: cutting::TRACE,
        naming: naming::NamingSpec::Fixed("Trace"),
        client_kinds: client_aliases!(targets::TRACE.as_str() => ClientDisplay::named("Trace")),
        inspector_fields: client::TRACE_FIELDS,
        chain: Chain::Custom(trace::engraved_path),
        preview: Some(crate::chain::preview_authorized_cuts),
        template: Some(TemplateSpec::new(&["points", "top_z", "floor_z"])),
        ..StrategySpec::new(
            ui_kinds!("Trace", Other, targets::TRACE.as_str()),
            fields!(
                COMMON_CUT,
                TOOL_PLUNGE,
                &[
                    &FLOOR_Z,
                    &MULTIPLE_DEPTHS,
                    &STEPDOWN,
                    &TRACE_DEPTH_FROM,
                    &TRACE_DEPTH,
                    &TRACE_DEPTH_TO,
                    &RAMP_ANGLE,
                    &TANGENTIAL_EXTENSION
                ],
                LEAD_GEOMETRY,
            ),
            capabilities::TRACE,
            || Box::new(trace::Planner),
        )
    },
    StrategySpec {
        targets: targets::WRAPPED_FLOOR,
        cutting: cutting::WRAPPED_POCKET,
        naming: naming::NamingSpec::Fixed("Wrapped pocket"),
        client_kinds: client_aliases!(targets::WRAPPED_POCKET.as_str() => ClientDisplay::named("Wrapped pocket")),
        direct_submission: true,
        inspector_fields: client::WRAPPED_POCKET_FIELDS,
        // Heights are radii about the rotary axis.
        heights: heights::HeightSupport::TURNING,
        app_supported: capabilities::WRAPPED_SOLVER,
        turns_during_cut: true,
        template: Some(TemplateSpec::new(&[
            "region",
            "wrap_face",
            "wrap_radius_mm",
            "top_level_mm",
            "floor_level_mm",
            "around",
        ])),
        ..StrategySpec::new(
            ui_kinds!("Wrapped pocket", Other, targets::WRAPPED_POCKET.as_str()),
            fields!(
                COMMON_CUT,
                TOOL_PLUNGE,
                &[&STEPDOWN, &STEPOVER, &LEAVE_WALLS, &LEAVE_FLOORS, &HEIGHTS]
            ),
            capabilities::WRAPPED_POCKET,
            || Box::new(wrapped_pocket::Planner),
        )
    },
    StrategySpec {
        targets: targets::WRAPPED_LINES,
        cutting: cutting::TRACE,
        naming: naming::NamingSpec::Fixed("Wrapped engraving"),
        client_kinds: client_aliases!(targets::WRAPPED_TRACE.as_str() => ClientDisplay::named("Wrapped engraving")),
        inspector_fields: client::WRAPPED_TRACE_FIELDS,
        // The groove cut into the bar is authorized, as for a planar trace.
        chain: Chain::Custom(trace::engraved_path),
        preview: Some(crate::chain::preview_authorized_cuts),
        // Heights are radii about the rotary axis.
        heights: heights::HeightSupport::TURNING,
        app_supported: capabilities::WRAPPED_SOLVER,
        turns_during_cut: true,
        template: Some(TemplateSpec::new(&["points", "depth_mm", "wrap_radius_mm"])),
        ..StrategySpec::new(
            ui_kinds!("Wrapped engraving", Other, targets::WRAPPED_TRACE.as_str()),
            fields!(
                COMMON_CUT,
                TOOL_PLUNGE,
                &[&MULTIPLE_DEPTHS, &STEPDOWN, &HEIGHTS, &TRACE_DEPTH]
            ),
            capabilities::WRAPPED_TRACE,
            || Box::new(wrapped_trace::Planner),
        )
    },
    StrategySpec {
        targets: targets::ROTARY_SURFACE,
        cutting: cutting::ROTARY_ROUGH,
        naming: naming::NamingSpec::Fixed("Rotary rough"),
        client_kinds: client_aliases!(targets::ROTARY_ROUGH.as_str() => ClientDisplay::named("Rotary rough")),
        inspector_fields: client::ROTARY_ROUGH_FIELDS,
        chain: Chain::Custom(crate::chain::plan_rotary_rough),
        // The preview links the passes as resolved, before collinear
        // samples are merged within the fitting tolerance.
        preview: Some(crate::chain::preview_linked_cuts),
        // Heights are radii about the rotary axis.
        heights: heights::HeightSupport::TURNING,
        app_supported: capabilities::WRAPPED_SOLVER,
        turns_during_cut: true,
        ..StrategySpec::new(
            ui_kinds!("Rotary rough", Other, targets::ROTARY_ROUGH.as_str()),
            fields!(
                COMMON_CUT,
                TOOL_PLUNGE,
                &[
                    &STEPDOWN,
                    &STEPOVER,
                    &LEAVE,
                    &BAND_START_FROM,
                    &BAND_START,
                    &BAND_END_FROM,
                    &BAND_END,
                    &HEIGHTS
                ]
            ),
            capabilities::ROTARY_ROUGH,
            || Box::new(rotary_rough::Planner),
        )
    },
    StrategySpec {
        targets: targets::ROTARY_SURFACE,
        cutting: cutting::ROTARY_FINISH,
        naming: naming::NamingSpec::Fixed("Rotary finish"),
        trims_locally: true,
        client_kinds: client_aliases!(targets::ROTARY_FINISH.as_str() => ClientDisplay::named("Rotary finish")),
        inspector_fields: client::ROTARY_FINISH_FIELDS,
        // Heights are radii about the rotary axis.
        heights: heights::HeightSupport::TURNING,
        app_supported: capabilities::ROTARY_FINISH_APP,
        turns_during_cut: true,
        ..StrategySpec::new(
            ui_kinds!("Rotary finish", Other, targets::ROTARY_FINISH.as_str()),
            fields!(
                COMMON_CUT,
                TOOL_PLUNGE,
                &[
                    &ROTARY_EXTENT,
                    &SECTOR_START,
                    &SECTOR_END,
                    &SECTOR_SENSE,
                    &ROTARY_LAYOUT,
                    &LINKING,
                    &STEPOVER,
                    &CONTACT_OFFSET,
                    &BAND_START_FROM,
                    &BAND_START,
                    &BAND_END_FROM,
                    &BAND_END,
                    &HEIGHTS
                ]
            ),
            capabilities::ROTARY_FINISH,
            || Box::new(rotary_finish::Planner),
        )
    },
    StrategySpec {
        listed: false,
        targets: targets::HOLE_TARGETS,
        cutting: cutting::BORE,
        ..StrategySpec::hole(
            ui_kinds!("Helical bore", Holes, OpKind::Bore.as_str()),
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

/// Find the strategy declared for an exact native kind spelling.
pub fn native_spec(kind: &str) -> Option<&'static StrategySpec> {
    kind.parse::<OpKind>().ok().map(OpKind::spec)
}

pub fn client_display(kind: &str) -> ClientDisplay {
    client_kind(kind).map_or(ClientDisplay::DEFAULT, |(_, client)| client.display)
}

/// Rules for exact native template kinds. Stored and client aliases can have
/// different behavior in the create and edit paths.
pub(crate) fn native_targets(kind: OpKind) -> &'static TargetSpec {
    &kind.spec().targets
}

pub fn spec_for_client(kind: &str) -> Option<&'static StrategySpec> {
    client_kind(kind).map(|(strategy, _)| strategy)
}

fn client_kind(kind: &str) -> Option<(&'static StrategySpec, &'static ClientKind)> {
    specs().iter().find_map(|strategy| {
        strategy
            .client_kinds
            .iter()
            .find(|client| client.id == kind)
            .map(|client| (strategy, client))
    })
}

#[derive(Debug, Default)]
pub struct OperationReport {
    pub hole_cycle: HoleCycle,
    pub depth_is_length: bool,
    pub profiles_contour: bool,
}

/// The steepest slope, in degrees from flat, at which an operation of this
/// native kind finishes the faces it targets to their allowance; stock left
/// beyond it there is a skipped finish. None for a kind that does not
/// finish its faces. Rows laid down the tool axis cannot finish an upright
/// wall; waterline levels and swarf flanks can.
pub fn finished_slope_reach_deg(native_kind: OpKind) -> Option<f64> {
    match FinishClass::for_native_kind(native_kind) {
        FinishClass::Surface | FinishClass::LimitedSelection => Some(
            if [targets::WATERLINE_FINISH, targets::SWARF_FINISH].contains(&native_kind) {
                90.0
            } else {
                80.0
            },
        ),
        FinishClass::None | FinishClass::Rest => None,
    }
}

/// Classify the final client kind, including a draft edit's choice. Some
/// historical client aliases use different depth or grip-limit conventions.
pub fn operation_report(kind: &str) -> OperationReport {
    let Some((strategy, client)) = client_kind(kind) else {
        return OperationReport::default();
    };
    OperationReport {
        hole_cycle: client.display.hole_cycle,
        depth_is_length: client.display.depth_is_length,
        profiles_contour: strategy
            .client_kinds
            .first()
            .is_some_and(|primary| primary.id == kind)
            && strategy
                .ui_kinds
                .iter()
                .any(|ui| ui.group == Group::Profile),
    }
}

/// Whether coverage notes of this client kind mark edges left sharp for hand
/// work: the primary client kind of a strategy offered in the Edges group.
pub fn leaves_edges_for_hand_work(kind: &str) -> bool {
    spec_for_client(kind).is_some_and(|strategy| {
        strategy
            .client_kinds
            .first()
            .is_some_and(|client| client.id == kind)
            && strategy.ui_kinds.iter().any(|ui| ui.group == Group::Edges)
    })
}

pub fn spec_for_display(kind: &str) -> Option<&'static StrategySpec> {
    specs()
        .iter()
        .find(|strategy| strategy.native_kind.as_str() == kind)
}

#[cfg(test)]
mod tests {
    use std::{any::type_name, collections::BTreeSet};

    use super::*;
    use crate::engine::NextRegistry;

    /// The Geometry tab's boundary settings are the keys Adaptive reads.
    #[test]
    fn boundary_settings_are_the_keys_adaptive_reads() {
        assert_eq!(BOUNDARY_CONTAINMENT.native, adaptive::BOUNDARY_CONTAINMENT);
        assert_eq!(BOUNDARY_OFFSET.native, adaptive::BOUNDARY_OFFSET);
        assert_eq!(RESERVE_HOLES.native, adaptive::RESERVE_HOLES);
        assert_eq!(OUTSIDE_ONLY.native, adaptive::OUTSIDE_ONLY);
    }

    // A lead field the inspector offers is a setting its strategy takes. The
    // server keeps only edits to settings a strategy takes, so an edit to
    // any other lead field would show and never be planned.
    #[test]
    fn every_lead_field_offered_is_a_setting_its_strategy_takes() {
        let missing: Vec<_> = specs()
            .iter()
            .flat_map(|strategy| {
                let fields = strategy
                    .client_kinds
                    .iter()
                    .filter_map(|client| client.inspector_fields)
                    .chain([strategy.inspector_fields]);
                fields
                    .flatten()
                    .filter(|field| LEADS.iter().any(|lead| lead.native == field.native))
                    .filter(|field| {
                        !strategy
                            .settings
                            .iter()
                            .any(|setting| setting.native == field.native)
                    })
                    .map(|field| format!("{} {}", strategy.native_kind.as_str(), field.client))
            })
            .collect();
        assert!(missing.is_empty(), "{missing:#?}");
    }

    #[test]
    fn only_the_primary_chamfer_kind_leaves_edges_for_hand_work() {
        let kinds = specs()
            .iter()
            .flat_map(|strategy| strategy.client_kinds)
            .map(|client| client.id)
            .filter(|kind| leaves_edges_for_hand_work(kind))
            .collect::<Vec<_>>();
        assert_eq!(kinds, ["chamfer"]);
        assert!(!leaves_edges_for_hand_work("left"));
    }

    #[test]
    fn production_registry_preserves_kind_order_and_planner_families() {
        let registry = NextRegistry::production();
        assert_eq!(registry.planners.len(), OpKind::ALL.len());
        let former_registry = [
            ("bore", type_name::<holes::Planner>()),
            ("counterbore", type_name::<holes::Planner>()),
            ("drilling", type_name::<holes::Planner>()),
            ("edge_chamfer", type_name::<chamfer::Planner>()),
            ("facing", type_name::<facing::Planner>()),
            ("flat_finish", type_name::<next_floor::Planner>()),
            ("groove", type_name::<groove::Planner>()),
            (
                "guided_finish",
                type_name::<next_surface::FinishingPlanner>(),
            ),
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
            ("rotary_finish", type_name::<rotary_finish::Planner>()),
            ("rotary_rough", type_name::<rotary_rough::Planner>()),
            ("roughing", type_name::<adaptive::Unavailable>()),
            (
                "scallop_finish",
                type_name::<next_surface::FinishingPlanner>(),
            ),
            ("slot", type_name::<next_slot::Planner>()),
            ("spot", type_name::<holes::Planner>()),
            ("spot_drill", type_name::<holes::Planner>()),
            (
                "steep_shallow_finish",
                type_name::<next_surface::FinishingPlanner>(),
            ),
            ("swarf_finish", type_name::<next_swarf::Planner>()),
            ("tap", type_name::<holes::Planner>()),
            ("tapping", type_name::<holes::Planner>()),
            ("thread", type_name::<holes::Planner>()),
            ("thread_mill", type_name::<holes::Planner>()),
            ("trace", type_name::<trace::Planner>()),
            (
                "waterline_finish",
                type_name::<next_surface::FinishingPlanner>(),
            ),
            ("wrapped_pocket", type_name::<wrapped_pocket::Planner>()),
            ("wrapped_trace", type_name::<wrapped_trace::Planner>()),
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
            assert_eq!(strategy.native_kind.as_str(), primary);
        }
        for kind in ["bore", "holes", "drilling"] {
            assert_eq!(spec(kind).unwrap().native_kind.as_str(), kind);
        }
    }

    #[test]
    fn native_and_ui_kinds_are_unique() {
        assert_eq!(specs().len(), OpKind::ALL.len());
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
