//! Static operation inspector metadata: field order, labels and tiers per kind.

use super::{
    DefaultValue, Setting, SettingOverride, Tier, VisibleWhen, join_settings, settings::*,
};

const ESSENTIAL: SettingOverride = SettingOverride {
    tier: Some(Tier::Essential),
    ..SettingOverride::EMPTY
};
const STANDARD: SettingOverride = SettingOverride {
    tier: Some(Tier::Standard),
    ..SettingOverride::EMPTY
};
const PANEL: SettingOverride = SettingOverride {
    tier: Some(Tier::Panel),
    ..SettingOverride::EMPTY
};

const HIDDEN: SettingOverride = SettingOverride {
    tier: Some(Tier::Hidden),
    ..SettingOverride::EMPTY
};

// Order the fixed inspector slots independently of the engine catalog.
pub(super) const COMMON: &[&Setting] = &[
    &SPINDLE_RPM,
    &FEED,
    &PLUNGE,
    &STICKOUT,
    &CLEARANCE,
    &RETRACT,
    &HEIGHTS,
    &LEAD,
    &COOLANT,
];
pub(super) const PROFILE_COMMON: &[&Setting] = &[
    &SPINDLE_RPM,
    &FEED,
    &PLUNGE,
    &STICKOUT,
    &CLEARANCE,
    &RETRACT,
    &HEIGHTS,
    &COOLANT,
];
pub(super) const FACING_FIELDS: &[&Setting] = &[
    &STEPOVER_PCT,
    &STEPOVER,
    &STEPDOWN,
    &TOTAL_DEPTH,
    &LEAVE_FLOORS,
    &FLOOR_Z,
    &PATTERN,
    &PASS_ANGLE,
    &LINKING,
    &CUT_DIRECTION,
    &FACE_SKIM,
    &FACE_SKIM_FEED,
    &FACE_RUN_PAST,
    &FACE_OVERLAP,
    &TOOL,
];
pub(super) const TRACE_FIELDS: &[&Setting] = &[
    &TRACE_DEPTH_FROM,
    &TRACE_DEPTH,
    &TRACE_DEPTH_TO,
    &STEPDOWN,
    &RAMP_ANGLE,
    &LEAD_IN_RADIUS,
    &LEAD_IN_SWEEP,
    &LEAD_IN_LINE,
    &LEAD_IN_PERPENDICULAR,
    &LEAD_IN_VERTICAL,
    &LEAD_OUT_DIFFERENT,
    &LEAD_OUT_RADIUS,
    &LEAD_OUT_SWEEP,
    &LEAD_OUT_LINE,
    &LEAD_OUT_PERPENDICULAR,
    &LEAD_OUT_VERTICAL,
    &TANGENTIAL_EXTENSION,
    &TOOL,
];
// The rotary methods: radial steps, the picked band and its offsets.
pub(super) const WRAPPED_POCKET_FIELDS: &[&Setting] = &[&STEPDOWN, &STEPOVER, &TOOL];
pub(super) const WRAPPED_TRACE_FIELDS: &[&Setting] = &[&TRACE_DEPTH, &STEPDOWN, &TOOL];
pub(super) const ROTARY_ROUGH_FIELDS: &[&Setting] = &[
    &STEPDOWN,
    &STEPOVER,
    &LEAVE,
    &BAND_START_FROM,
    &BAND_START,
    &BAND_END_FROM,
    &BAND_END,
    &TOOL,
];
// Extent stays out of the pane until a full turn plans in seconds: it still
// runs the slow ring path.
pub(super) const ROTARY_FINISH_FIELDS: &[&Setting] = &[
    &ROTARY_LAYOUT,
    &LINKING,
    &STEPOVER,
    &CONTACT_OFFSET,
    &BAND_START_FROM,
    &BAND_START,
    &BAND_END_FROM,
    &BAND_END,
    &TOOL,
];
// Adaptive Wavefront's settings. Its strategy is fixed, and it reads no ramp
// angle, entry or rest source, so those are not offered.
pub(super) const ROUGHING_FIELDS: &[&Setting] = &[
    &RAMP,
    &ENGAGEMENT,
    &STEPDOWN,
    &STEPOVER,
    &CUT_DIRECTION,
    &ADAPTIVE_TRAVERSAL,
    &LEAVE_WALLS,
    &LEAVE_FLOORS,
    &BOUNDARY,
    &CONTAINMENT,
    &AVOID,
    &RESERVE_HOLES,
    &OUTSIDE_ONLY,
    &TOOL,
];
pub(super) const SLOT_FIELDS: &[&Setting] = &[
    &SLOT_WIDTH,
    &SLOT_START_END,
    &SLOT_FINISH_END,
    &TANGENTIAL_EXTENSION,
    &RAMP,
    &STAY_DOWN,
    &STEPDOWN,
    &STEPOVER,
    &LEAVE_WALLS,
    &LEAVE_FLOORS,
    &FLOOR_Z,
    &RAMP_ANGLE,
    &TOOL,
];
pub(super) const FINISH_3D_FIELDS: &[&Setting] = &[
    &WHEN_BLOCKED,
    &STAY_DOWN,
    &STEPOVER,
    &STEPDOWN,
    &FLOOR_Z,
    &RA,
    &SLOPE_MIN,
    &SLOPE_MAX,
    &CUT_DIRECTION,
    &RAMP_ANGLE,
    &TOOL,
    &BOUNDARY,
    &CONTAINMENT,
    &AVOID,
    &HEIGHT,
];
pub(super) const WATERLINE_FIELDS: &[&Setting] = &[
    &WHEN_BLOCKED,
    &STAY_DOWN,
    &STEPOVER,
    &STEPDOWN,
    &LINK_ORDER,
    &FLOOR_Z,
    &RA,
    &SLOPE_MIN,
    &SLOPE_MAX,
    &CUT_DIRECTION,
    &RAMP_ANGLE,
    &LEAD_IN_RADIUS,
    &LEAD_IN_SWEEP,
    &LEAD_IN_LINE,
    &LEAD_IN_PERPENDICULAR,
    &LEAD_IN_VERTICAL,
    &LEAD_OUT_DIFFERENT,
    &LEAD_OUT_RADIUS,
    &LEAD_OUT_SWEEP,
    &LEAD_OUT_LINE,
    &LEAD_OUT_PERPENDICULAR,
    &LEAD_OUT_VERTICAL,
    &TOOL,
    &BOUNDARY,
    &CONTAINMENT,
    &AVOID,
    &HEIGHT,
];
pub(super) const PARALLEL_FIELDS: &[&Setting] = &[
    &WHEN_BLOCKED,
    &STAY_DOWN,
    &STEPOVER,
    &PASS_ANGLE,
    &LINKING,
    &LINK_ORDER,
    &FLOOR_Z,
    &RA,
    &SLOPE_MIN,
    &SLOPE_MAX,
    &CUT_DIRECTION,
    &RAMP_ANGLE,
    &TOOL,
    &BOUNDARY,
    &CONTAINMENT,
    &AVOID,
    &HEIGHT,
];
pub(super) const STEEP_SHALLOW_FIELDS: &[&Setting] = &[
    &WHEN_BLOCKED,
    &STAY_DOWN,
    &CROSSOVER_SLOPE,
    &SLOPE_OVERLAP,
    &STEPDOWN,
    &STEPOVER,
    &PASS_ANGLE,
    &LINKING,
    &LINK_ORDER,
    &FLOOR_Z,
    &RA,
    &SLOPE_MIN,
    &SLOPE_MAX,
    &CUT_DIRECTION,
    &TOOL,
    &BOUNDARY,
    &CONTAINMENT,
    &AVOID,
    &HEIGHT,
];
pub(super) const FLAT_FINISH_FIELDS: &[&Setting] = &[
    &STAY_DOWN,
    &FLOOR_ENTRY,
    &RA,
    &STEPOVER,
    &STEPDOWN,
    &PATTERN,
    &PASS_ANGLE,
    &LINKING,
    &CUT_DIRECTION,
    &LEAVE_WALLS,
    &LEAVE_FLOORS,
    &LEAD_IN_RADIUS,
    &LEAD_IN_SWEEP,
    &LEAD_IN_LINE,
    &LEAD_IN_PERPENDICULAR,
    &LEAD_IN_VERTICAL,
    &LEAD_OUT_DIFFERENT,
    &LEAD_OUT_RADIUS,
    &LEAD_OUT_SWEEP,
    &LEAD_OUT_LINE,
    &LEAD_OUT_PERPENDICULAR,
    &LEAD_OUT_VERTICAL,
    &TOOL,
    &CONTAINMENT,
];
pub(super) const PROFILE_FIELDS: &[&Setting] = &[
    &RAMP,
    &STAY_DOWN,
    &SIDE,
    &TANGENT_EXTENSION,
    &TANGENT_END_DIFFERENT,
    &TANGENT_END_EXTENSION,
    &CUT_DIRECTION,
    &STEPDOWN,
    &FINISH_PASSES,
    &ROUGHING_STEPDOWN,
    &ROUGHING_STEPOVER,
    &ROUGHING_FEED,
    &FINISH_STEPDOWN_MODE,
    &FINISH_STEPDOWN,
    &SPRING_PASSES,
    &LEAVE,
    &RA,
    &FLOOR_Z,
    &BREAKTHROUGH,
    &COMPENSATION,
    &LEAD_IN_RADIUS,
    &LEAD_IN_SWEEP,
    &LEAD_IN_LINE,
    &LEAD_IN_PERPENDICULAR,
    &LEAD_IN_VERTICAL,
    &LEAD_OUT_DIFFERENT,
    &LEAD_OUT_RADIUS,
    &LEAD_OUT_SWEEP,
    &LEAD_OUT_LINE,
    &LEAD_OUT_PERPENDICULAR,
    &LEAD_OUT_VERTICAL,
    &LEAD_OVERLAP,
    &START_POINT,
    &RAMP_ANGLE,
    &TOOL,
    &TABS,
    &TAB_COUNT,
    &TAB_WIDTH,
    &TAB_HEIGHT,
    &TAB_PLACEMENT,
    &TAB_SPACING,
    &TAB_SHAPE,
    &TAB_POSITIONS,
];
pub(super) const WALL_FINISH_FIELDS: &[&Setting] = &[
    &STAY_DOWN,
    &CUT_DIRECTION,
    &STEPDOWN,
    &RA,
    &LEAVE_WALLS,
    &LEAVE_FLOORS,
    &FLOOR_Z,
    &SPRING_PASSES,
    &LEAD_IN_RADIUS,
    &LEAD_IN_SWEEP,
    &LEAD_IN_LINE,
    &LEAD_IN_PERPENDICULAR,
    &LEAD_IN_VERTICAL,
    &LEAD_OUT_DIFFERENT,
    &LEAD_OUT_RADIUS,
    &LEAD_OUT_SWEEP,
    &LEAD_OUT_LINE,
    &LEAD_OUT_PERPENDICULAR,
    &LEAD_OUT_VERTICAL,
    &LEAD_OVERLAP,
    &START_POINT,
    &TOOL,
];
pub(super) const DRILL_FIELDS: &[&Setting] = &[
    &CYCLE,
    &PECK,
    &DWELL,
    &DEPTH,
    &BREAKTHROUGH,
    &RETRACT_R,
    &HOLE_ENTRY_Z,
    &BORE_ENTRY_Z,
    &MODEL_BORE_END_Z,
    &MODEL_BORE_DEPTH,
    &DRILL_TIP_Z,
    &DRILL_DEPTH,
    &FULL_DIAMETER_DEPTH,
    &TOOL,
];
// Tap taps; thread milling is its own entry in the picker.
pub(super) const TAP_FIELDS: &[&Setting] = &[&THREAD, &DEPTH, &TOOL];
pub(super) const THREAD_FIELDS: &[&Setting] = &[
    &THREAD,
    &THREAD_MAJOR,
    &PITCH,
    &DEPTH,
    &THREAD_DIRECTION,
    &RADIAL_PASSES,
    &SPRING_PASSES,
    &TOOL,
];
pub(super) const BORE_FIELDS: &[&Setting] = &[
    &DEPTH,
    &STEPDOWN,
    &STEPOVER,
    &BORE_FINISH_ALLOWANCE,
    &LEAVE_WALLS,
    &LEAVE_FLOORS,
    &TOOL,
];
pub(super) const CHAMFER_FIELDS: &[&Setting] = &[
    &CHAMFER_WIDTH,
    &CHAMFER_ANGLE,
    &TIP_OFFSET,
    &CUT_DIRECTION,
    &TOOL,
];

const REST_INSPECTOR_FIELDS: &[&Setting] = &[
    &STAY_DOWN,
    &REST_SOURCE,
    &REFERENCE_DIAMETER,
    &REFERENCE_CORNER_RADIUS,
    &REFERENCE_ALLOWANCE,
    &REST_TOLERANCE,
    &MIN_REST_VOLUME,
    &REST_OVERLAP,
    &STOCK_TO_LEAVE,
    &TOOL,
    &FLOOR_Z,
    &SLOPE_MIN,
    &SLOPE_MAX,
    &CONTAINMENT,
    &AVOID,
    &HEIGHT,
];
pub(super) const REST_FIELDS: &[&Setting] = fields!(
    &[&STEPOVER, &STEPDOWN, &PASS_ANGLE, &REST_SLOPE],
    REST_INSPECTOR_FIELDS
);
pub(super) const REST_ROUGH_FIELDS: &[&Setting] =
    fields!(&[&STEPDOWN, &STEPOVER], REST_INSPECTOR_FIELDS);
pub(super) const PENCIL_FIELDS: &[&Setting] =
    fields!(&[&STEPOVER, &OFFSET_PASSES], REST_INSPECTOR_FIELDS);

// These kinds use the inspector's known-fields fallback and native readouts.
pub(super) const SWARF_FIELDS: &[&Setting] = &[&STEPDOWN, &CUT_DIRECTION, &LEAVE_WALLS, &TOOL];
pub(super) const DRILLING_FIELDS: &[&Setting] = &[&CYCLE, &PECK, &DWELL, &TOOL];
pub(super) const REAMING_FIELDS: &[&Setting] = &[&FLOOR_Z, &CYCLE, &DWELL, &TOOL];

// Essential tiers follow the preferred keys. The inspector fills its three
// primary rows at runtime based on the available parameters.
pub(super) const FACING: &[(&str, SettingOverride)] = &[
    (
        "leaveFloors",
        SettingOverride {
            label: Some("Top allowance"),
            ..ESSENTIAL
        },
    ),
    ("stepoverPct", ESSENTIAL),
    ("pattern", STANDARD),
    ("cutDirection", STANDARD),
];

pub(super) const ROUGHING: &[(&str, SettingOverride)] = &[
    // Kept so earlier jobs load, but never offered.
    ("strategy", HIDDEN),
    ("rampAngle", HIDDEN),
    ("radialEngagementPct", ESSENTIAL),
    ("cutDirection", STANDARD),
    ("leaveWalls", STANDARD),
    ("leaveFloors", STANDARD),
    // Rendered outside the fixed inspector rows when the operation can edit it.
    ("chipClearance", STANDARD),
];

pub(super) const SLOT: &[(&str, SettingOverride)] = &[
    ("leaveWalls", STANDARD),
    ("leaveFloors", STANDARD),
    ("chipClearance", STANDARD),
];

pub(super) const REST_LIMITS: &[(&str, SettingOverride)] = &[
    ("floorZ", PANEL),
    (
        "slopeMin",
        SettingOverride {
            label: Some("Minimum slope"),
            default: Some(DefaultValue::Number(0.0)),
            ..PANEL
        },
    ),
    (
        "slopeMax",
        SettingOverride {
            label: Some("Maximum slope"),
            default: Some(DefaultValue::Number(90.0)),
            ..PANEL
        },
    ),
];

pub(super) const REST: &[(&str, SettingOverride)] = &[
    REST_LIMITS[0],
    REST_LIMITS[1],
    REST_LIMITS[2],
    (
        "finishStrategy",
        SettingOverride {
            choices: Some(REST_PATTERNS),
            ..SettingOverride::EMPTY
        },
    ),
];

// The catalog describes the roughing feed label and the baseline contour tiers.
// Roughing and slotting readouts also change the stepdown label and primary keys.
pub(super) const OUTSIDE_PROFILE: &[(&str, SettingOverride)] = &[
    (
        "feed",
        SettingOverride {
            label: Some("Finish feed"),
            ..SettingOverride::EMPTY
        },
    ),
    ("finishPasses", ESSENTIAL),
    ("roughingStepdown", STANDARD),
    ("roughingStepover", STANDARD),
    ("cutDirection", STANDARD),
    ("ra", STANDARD),
    ("floorZ", PANEL),
    ("breakthrough", PANEL),
    ("compensation", PANEL),
];

pub(super) const WALL_FINISH: &[(&str, SettingOverride)] = &[
    (
        "leaveWalls",
        SettingOverride {
            label: Some("Starting radial allowance"),
            ..ESSENTIAL
        },
    ),
    (
        "leaveFloors",
        SettingOverride {
            label: Some("Floor clearance"),
            ..STANDARD
        },
    ),
    ("ra", STANDARD),
];

pub(super) const FLAT_FINISH: &[(&str, SettingOverride)] = &[
    // Rendered for parallel or zig-zag fills with one-way linking.
    ("boundaryCleanup", STANDARD),
    ("cutOverHoles", STANDARD),
    (
        "pattern",
        SettingOverride {
            choices: Some(FLOOR_PATTERNS),
            ..ESSENTIAL
        },
    ),
    (
        "stepdown",
        SettingOverride {
            label: Some("Finishing stepdown limit"),
            ..STANDARD
        },
    ),
    ("cutDirection", STANDARD),
    ("leaveWalls", STANDARD),
    ("leaveFloors", STANDARD),
];

// Surface finishes enter the skin roughing leaves at a steeper default
// than the linker's solid-stock ramp.
const SURFACE_RAMP_ANGLE: (&str, SettingOverride) = (
    "rampAngle",
    SettingOverride {
        default: Some(DefaultValue::Number(
            super::super::next_surface::FINISH_ENTRY_RAMP_DEG,
        )),
        ..STANDARD
    },
);

pub(super) const FINISH_3D: &[(&str, SettingOverride)] = &[
    (
        "floorZ",
        SettingOverride {
            label: Some("Finish depth limit Z"),
            ..PANEL
        },
    ),
    ("slopeMin", PANEL),
    ("slopeMax", PANEL),
    ("stepdown", STANDARD),
    ("ra", STANDARD),
    ("cutDirection", STANDARD),
    SURFACE_RAMP_ANGLE,
];

pub(super) const PARALLEL: &[(&str, SettingOverride)] = &[
    (
        "floorZ",
        SettingOverride {
            label: Some("Finish depth limit Z"),
            ..PANEL
        },
    ),
    ("slopeMin", PANEL),
    ("slopeMax", PANEL),
    ("ra", STANDARD),
    // Zig-zag rows cut both ways, so only one-way rows take a direction.
    (
        "cutDirection",
        SettingOverride {
            visible_when: Some(VisibleWhen::In {
                key: "linking",
                values: &["oneWay", "one-way"],
            }),
            ..STANDARD
        },
    ),
    (
        "linking",
        SettingOverride {
            label: Some("Rows"),
            default: Some(DefaultValue::Text("zigzag")),
            ..STANDARD
        },
    ),
    SURFACE_RAMP_ANGLE,
];

pub(super) const STEEP_SHALLOW: &[(&str, SettingOverride)] = &[
    (
        "floorZ",
        SettingOverride {
            label: Some("Finish depth limit Z"),
            ..PANEL
        },
    ),
    ("slopeMin", PANEL),
    ("slopeMax", PANEL),
    ("ra", STANDARD),
    ("cutDirection", STANDARD),
    (
        "linking",
        SettingOverride {
            label: Some("Rows"),
            default: Some(DefaultValue::Text("zigzag")),
            ..STANDARD
        },
    ),
];

pub(super) const DRILL: &[(&str, SettingOverride)] = &[
    ("depth", ESSENTIAL),
    ("drillDepth", ESSENTIAL),
    ("peck", STANDARD),
    ("dwell", STANDARD),
];

pub(super) const PECK_DRILL: &[(&str, SettingOverride)] = &[
    ("depth", ESSENTIAL),
    ("dwell", STANDARD),
    (
        "cycle",
        SettingOverride {
            default: Some(DefaultValue::Text("G83")),
            ..ESSENTIAL
        },
    ),
];

pub(super) const SPOT: &[(&str, SettingOverride)] = &[
    ("depth", ESSENTIAL),
    ("peck", STANDARD),
    (
        "cycle",
        SettingOverride {
            choices: Some(PLUNGE_CYCLES),
            ..ESSENTIAL
        },
    ),
];

pub(super) const TAP: &[(&str, SettingOverride)] = &[("thread", ESSENTIAL), ("depth", ESSENTIAL)];

pub(super) const THREAD_MILL: &[(&str, SettingOverride)] = &[
    ("thread", ESSENTIAL),
    ("depth", ESSENTIAL),
    ("tapMode", STANDARD),
];

pub(super) const BORE: &[(&str, SettingOverride)] = &[
    ("depth", ESSENTIAL),
    ("leaveWalls", STANDARD),
    ("leaveFloors", STANDARD),
];

pub(super) const CHAMFER: &[(&str, SettingOverride)] =
    &[("tipOffset", ESSENTIAL), ("cutDirection", STANDARD)];

pub(super) const SWARF: &[(&str, SettingOverride)] =
    &[("leaveWalls", STANDARD), ("cutDirection", STANDARD)];

pub(super) const DRILLING: &[(&str, SettingOverride)] =
    &[("cycle", STANDARD), ("peck", STANDARD), ("dwell", STANDARD)];

pub(super) const REAMING: &[(&str, SettingOverride)] = &[
    (
        "floorZ",
        SettingOverride {
            label: Some("Finish depth limit Z"),
            ..STANDARD
        },
    ),
    (
        "cycle",
        SettingOverride {
            choices: Some(REAM_CYCLES),
            default: Some(DefaultValue::Text("G85")),
            ..STANDARD
        },
    ),
    ("dwell", STANDARD),
];
