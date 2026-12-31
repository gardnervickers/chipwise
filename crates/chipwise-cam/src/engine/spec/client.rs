//! Static operation inspector metadata: field order, labels and tiers per kind.

use super::{
    DefaultValue, Setting, SettingOverride, Tier, VisibleWhen, join_settings, settings::*,
};
use crate::operation_settings::PlanarPattern;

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
pub(super) const SURFACE_COMMON: &[&Setting] = fields!(
    PROFILE_COMMON,
    &[&MACHINE_OVER_OPENINGS, &STOCK_TO_LEAVE],
    super::FINISH_LINKS
);
pub(super) const GUIDED_COMMON: &[&Setting] =
    fields!(PROFILE_COMMON, &[&STOCK_TO_LEAVE], super::GUIDED_LINKS);
pub(super) const GUIDED_FIELDS: &[&Setting] =
    &[&SCALLOP_HEIGHT, &STEPOVER, &LINKING, &CUT_DIRECTION, &TOOL];
pub(super) const SWARF_COMMON: &[&Setting] = &[
    &SPINDLE_RPM,
    &FEED,
    &PLUNGE,
    &STICKOUT,
    &RETRACT,
    &HEIGHTS,
    &LEAD,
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
    &CUT_DIRECTION,
    &FACE_SKIM_ENABLED,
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
    &MULTIPLE_DEPTHS,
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
pub(super) const WRAPPED_POCKET_FIELDS: &[&Setting] =
    &[&STEPDOWN, &STEPOVER, &LEAVE_WALLS, &LEAVE_FLOORS, &TOOL];
pub(super) const WRAPPED_TRACE_FIELDS: &[&Setting] =
    &[&TRACE_DEPTH, &MULTIPLE_DEPTHS, &STEPDOWN, &TOOL];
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
pub(super) const ROTARY_FINISH_FIELDS: &[&Setting] = &[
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
    &TOOL,
];
// Adaptive Roughing uses fixed climb cuts and chooses the entry geometry.
pub(super) const ROUGHING_FIELDS: &[&Setting] = &[
    &RAMP,
    &ENGAGEMENT,
    &STEPDOWN,
    &FINE_STEPDOWN,
    &STEPOVER,
    &ADAPTIVE_TRAVERSAL,
    &STAY_DOWN,
    &NO_ENGAGEMENT_FEED,
    &LEAVE_WALLS,
    &LEAVE_FLOORS,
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
    &TOOL,
];
pub(super) const SLOT_FIELDS: &[&Setting] = &[
    &SLOT_GUIDE_MODE,
    &SLOT_WIDTH,
    &SLOT_START_END,
    &SLOT_FINISH_END,
    &TANGENTIAL_EXTENSION,
    &RAMP,
    &STAY_DOWN,
    &STEPDOWN,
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
    &TOOL,
    &BOUNDARY,
    &CONTAINMENT,
    &AVOID,
    &HEIGHT,
];
pub(super) const WATERLINE_FIELDS: &[&Setting] = &[
    &WHEN_BLOCKED,
    &STAY_DOWN,
    &SCALLOP_HEIGHT,
    &STEPOVER,
    &STEPDOWN,
    &LINK_ORDER,
    &FLOOR_Z,
    &RA,
    &SLOPE_MIN,
    &SLOPE_MAX,
    &TOOL,
    &BOUNDARY,
    &CONTAINMENT,
    &AVOID,
    &HEIGHT,
];
pub(super) const PARALLEL_FIELDS: &[&Setting] = &[
    &WHEN_BLOCKED,
    &STAY_DOWN,
    &SCALLOP_HEIGHT,
    &STEPOVER,
    &PASS_ANGLE,
    &LINKING,
    &LINK_ORDER,
    &FLOOR_Z,
    &RA,
    &SLOPE_MIN,
    &SLOPE_MAX,
    &CROSSOVER,
    &CUT_DIRECTION,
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
    &FLOOR_OPENINGS,
    &CUT_OVER_HOLES,
    &STAY_DOWN,
    &FLOOR_ENTRY,
    &RA,
    &STEPOVER,
    &PATTERN,
    &PASS_ANGLE,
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
    &BOUNDARY,
    &CONTAINMENT,
];
pub(super) const PROFILE_FIELDS: &[&Setting] = &[
    &RAMP,
    &STAY_DOWN,
    &SIDE,
    &TANGENT_EXTENSION,
    &TANGENT_END_DIFFERENT,
    &TANGENT_END_EXTENSION,
    &STOCK_EXIT,
    &CUT_DIRECTION,
    &CONTOUR_BOTH_WAYS,
    &MULTIPLE_DEPTHS,
    &STEPDOWN,
    &ROUGHING_PASSES,
    &ROUGHING_STEPDOWN,
    &ROUGHING_STEPOVER,
    &ROUGHING_FEED,
    &FINISH_PASSES_ENABLED,
    &FINISH_PASSES,
    &FINISH_STEPOVER,
    &SPRING_PASSES,
    &STARTING_STOCK,
    &LEAVE_WALLS,
    &LEAVE_FLOORS,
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
    &TAB_PLANE,
    &TAB_WIDTH,
    &TAB_HEIGHT,
    &TAB_SHAPE,
    &TAB_PLACEMENT,
    &TAB_COUNT,
    &TAB_SPACING,
    &TAB_POSITIONS,
];
const DRILL_STROKE_FIELDS: &[&Setting] = &[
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
pub(super) const DRILL_FIELDS: &[&Setting] = fields!(DRILL_SCHEDULE, DRILL_STROKE_FIELDS);
pub(super) const SPOT_FIELDS: &[&Setting] = fields!(&[&CYCLE], DRILL_STROKE_FIELDS);
// Tap taps; thread milling is its own entry in the picker.
pub(super) const TAP_FIELDS: &[&Setting] = &[&THREAD, &DEPTH, &TOOL];
pub(super) const THREAD_FIELDS: &[&Setting] = &[
    &THREAD,
    &THREAD_MAJOR,
    &THREAD_MINOR,
    &PITCH,
    &THREAD_HAND,
    &DEPTH,
    &THREAD_DIRECTION,
    &RADIAL_PASSES,
    &SPRING_PASSES,
    &TOOL,
];
pub(super) const BORE_FIELDS: &[&Setting] = &[
    &DEPTH,
    &STEPDOWN,
    &BORE_FINISH_ALLOWANCE,
    &LEAVE_WALLS,
    &LEAVE_FLOORS,
    &TOOL,
];
pub(super) const CHAMFER_FIELDS: &[&Setting] = &[&CHAMFER_WIDTH, &PASSES, &TIP_OFFSET, &TOOL];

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
pub(super) const DRILLING_FIELDS: &[&Setting] = fields!(DRILL_SCHEDULE, &[&DWELL, &TOOL]);
pub(super) const REAMING_FIELDS: &[&Setting] = &[&FLOOR_Z, &CYCLE, &DWELL, &TOOL];

// Essential tiers follow the preferred keys. The inspector fills its three
// primary rows at runtime based on the available parameters.
pub(super) const FACING: &[(&str, SettingOverride)] = &[
    (
        "totalDepth",
        SettingOverride {
            label: Some("Maximum stock removal"),
            ..STANDARD
        },
    ),
    (
        "leaveFloors",
        SettingOverride {
            label: Some("Top allowance"),
            ..ESSENTIAL
        },
    ),
    ("stepoverPct", ESSENTIAL),
    (
        "pattern",
        SettingOverride {
            default: Some(DefaultValue::Text(PlanarPattern::JOB_DEFAULT.native())),
            ..STANDARD
        },
    ),
    (
        "cutDirection",
        SettingOverride {
            label: Some("One-way row or guard boundary direction"),
            ..STANDARD
        },
    ),
];

pub(super) const ROUGHING: &[(&str, SettingOverride)] = &[
    ("radialEngagementPct", ESSENTIAL),
    (
        "rampAngle",
        SettingOverride {
            default: Some(DefaultValue::Number(
                chipwise_ops_prismatic::adaptive::DEFAULT_RAMP_ANGLE.to_degrees(),
            )),
            ..STANDARD
        },
    ),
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
const CONTOUR_BLANK: VisibleWhen = VisibleWhen::Equals {
    key: "contourMode",
    value: "profile",
};
const CONTOUR_WALL_ONLY: VisibleWhen = VisibleWhen::AuthoredOr(&VisibleWhen::Equals {
    key: "contourMode",
    value: "wall",
});
const CONTOUR_BLANK_FIELD: SettingOverride = SettingOverride {
    visible_when: Some(VisibleWhen::AuthoredOr(&CONTOUR_BLANK)),
    ..SettingOverride::EMPTY
};
const CONTOUR_ROUGHING_SUPPORTED: VisibleWhen = VisibleWhen::Truthy {
    key: "contourRoughing",
};
const CONTOUR_ROUGHING: VisibleWhen = VisibleWhen::Truthy {
    key: ROUGHING_PASSES.client,
};
const CONTOUR_ROUGHING_FIELD: SettingOverride = SettingOverride {
    visible_when: Some(VisibleWhen::All(&[
        CONTOUR_ROUGHING,
        CONTOUR_ROUGHING_SUPPORTED,
        CONTOUR_BLANK,
    ])),
    ..SettingOverride::EMPTY
};
const CENTERED_TABS: VisibleWhen = VisibleWhen::All(&[
    VisibleWhen::Truthy { key: TABS.client },
    VisibleWhen::Equals {
        key: TAB_PLANE.client,
        value: "center",
    },
]);

pub(super) const OUTSIDE_PROFILE: &[(&str, SettingOverride)] = &[
    (
        "feed",
        SettingOverride {
            label: Some("Finish feed"),
            ..SettingOverride::EMPTY
        },
    ),
    (
        "roughingPasses",
        SettingOverride {
            visible_when: Some(CONTOUR_ROUGHING_SUPPORTED),
            ..SettingOverride::EMPTY
        },
    ),
    (
        "roughingStepdown",
        SettingOverride {
            tier: Some(Tier::Standard),
            visible_when: Some(VisibleWhen::All(&[
                CONTOUR_ROUGHING,
                CONTOUR_ROUGHING_SUPPORTED,
                CONTOUR_BLANK,
                VisibleWhen::Truthy {
                    key: MULTIPLE_DEPTHS.client,
                },
            ])),
            ..SettingOverride::EMPTY
        },
    ),
    (
        "roughingStepover",
        SettingOverride {
            tier: Some(Tier::Standard),
            ..CONTOUR_ROUGHING_FIELD
        },
    ),
    ("roughingFeed", CONTOUR_ROUGHING_FIELD),
    ("rampAngle", CONTOUR_BLANK_FIELD),
    ("holdingTabs", CONTOUR_BLANK_FIELD),
    (
        "startingStock",
        SettingOverride {
            visible_when: Some(CONTOUR_WALL_ONLY),
            ..SettingOverride::EMPTY
        },
    ),
    ("cutDirection", STANDARD),
    ("ra", STANDARD),
    ("floorZ", PANEL),
    (
        "breakthrough",
        SettingOverride {
            tier: Some(Tier::Panel),
            visible_when: Some(VisibleWhen::AuthoredOr(&VisibleWhen::All(&[
                CONTOUR_BLANK,
                VisibleWhen::Not(&CENTERED_TABS),
            ]))),
            ..SettingOverride::EMPTY
        },
    ),
    ("compensation", PANEL),
    (
        "leaveWalls",
        SettingOverride {
            label: Some("Radial stock to leave"),
            ..STANDARD
        },
    ),
    (
        "leaveFloors",
        SettingOverride {
            label: Some("Floor clearance"),
            ..STANDARD
        },
    ),
];

pub(super) const FLAT_FINISH: &[(&str, SettingOverride)] = &[
    (
        "boundaryCleanup",
        SettingOverride {
            visible_when: Some(VisibleWhen::Equals {
                key: "pattern",
                value: "parallel",
            }),
            ..STANDARD
        },
    ),
    (
        "pattern",
        SettingOverride {
            default: Some(DefaultValue::Text(PlanarPattern::JOB_DEFAULT.native())),
            choices: Some(FLOOR_PATTERNS),
            ..ESSENTIAL
        },
    ),
    (
        "passAngle",
        SettingOverride {
            visible_when: Some(VisibleWhen::In {
                key: "pattern",
                values: &["parallel", "zigzag"],
            }),
            ..STANDARD
        },
    ),
    (
        "cutDirection",
        SettingOverride {
            label: Some("First cut and cleanup direction"),
            ..STANDARD
        },
    ),
    ("leaveWalls", STANDARD),
    ("leaveFloors", STANDARD),
];

const SURFACE_PLUNGE: (&str, SettingOverride) = (
    "plunge",
    SettingOverride {
        label: Some("Plunge"),
        ..STANDARD
    },
);
const SURFACE_RAMP: (&str, SettingOverride) = (
    "ramp",
    SettingOverride {
        label: Some("Ramp feed"),
        ..STANDARD
    },
);
const SURFACE_RAMP_ANGLE: (&str, SettingOverride) = (
    "rampAngle",
    SettingOverride {
        default: Some(DefaultValue::Number(super::params::FINISH_ENTRY_RAMP_DEG)),
        ..STANDARD
    },
);

const SURFACE_FLOOR_Z: (&str, SettingOverride) = (
    "floorZ",
    SettingOverride {
        label: Some("Finish depth limit Z"),
        ..PANEL
    },
);

pub(super) const FINISH_3D: &[(&str, SettingOverride)] = &[
    SURFACE_PLUNGE,
    SURFACE_RAMP,
    SURFACE_RAMP_ANGLE,
    SURFACE_FLOOR_Z,
    ("slopeMin", PANEL),
    ("slopeMax", PANEL),
    ("stepdown", STANDARD),
    ("ra", STANDARD),
    ("cutDirection", STANDARD),
];

pub(super) const WATERLINE: &[(&str, SettingOverride)] = &[
    SURFACE_PLUNGE,
    SURFACE_RAMP,
    SURFACE_RAMP_ANGLE,
    SURFACE_FLOOR_Z,
    ("slopeMin", PANEL),
    ("slopeMax", PANEL),
    ("stepdown", STANDARD),
    ("ra", STANDARD),
    (
        "stepover",
        SettingOverride {
            label: Some("Flat-area stepover"),
            ..STANDARD
        },
    ),
];

// Zig-zag rows cut both ways, so only one-way rows take a direction.
const ROW_DIRECTION: (&str, SettingOverride) = (
    "cutDirection",
    SettingOverride {
        visible_when: Some(VisibleWhen::In {
            key: "linking",
            values: &["oneWay", "one-way"],
        }),
        ..STANDARD
    },
);
const ROW_LINKING: (&str, SettingOverride) = (
    "linking",
    SettingOverride {
        label: Some("Rows"),
        default: Some(DefaultValue::Text("zigzag")),
        ..STANDARD
    },
);
pub(super) const GUIDED: &[(&str, SettingOverride)] = &[
    SURFACE_PLUNGE,
    SURFACE_RAMP,
    SURFACE_RAMP_ANGLE,
    ROW_DIRECTION,
    ROW_LINKING,
];
pub(super) const PARALLEL: &[(&str, SettingOverride)] = &[
    SURFACE_PLUNGE,
    SURFACE_RAMP,
    SURFACE_RAMP_ANGLE,
    SURFACE_FLOOR_Z,
    ("slopeMin", PANEL),
    ("slopeMax", PANEL),
    ("ra", STANDARD),
    ROW_DIRECTION,
    ROW_LINKING,
];

pub(super) const STEEP_SHALLOW: &[(&str, SettingOverride)] = &[
    SURFACE_PLUNGE,
    SURFACE_RAMP,
    SURFACE_RAMP_ANGLE,
    SURFACE_FLOOR_Z,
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

pub(super) const CHAMFER: &[(&str, SettingOverride)] = &[("tipOffset", ESSENTIAL)];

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
