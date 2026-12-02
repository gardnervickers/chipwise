//! Shared workbench setting metadata. The engine adapters still own value parsing.

use super::{DefaultValue, Setting, Tier, Unit, ValueKind};

macro_rules! settings {
    ($($name:ident = ($client:literal, $native:literal, $label:literal, $unit:ident, $kind:expr, $default:expr, $tier:ident);)*) => {
        $(pub static $name: Setting = Setting {
            client: $client,
            native: $native,
            label: $label,
            unit: Unit::$unit,
            kind: $kind,
            default: $default,
            tier: Tier::$tier,
        };)*

        const DEFINITIONS: &[&Setting] = &[$(&$name),*];
    };
}

use DefaultValue::{Bool, Number, Text};
use ValueKind::{Choice, NonNegative, Positive, Signed};

settings! {
    SPINDLE_RPM = ("rpm", "spindle_rpm", "Spindle", Rpm, Positive, None, Standard);
    FEED = ("feed", "feed_mm_min", "Feed", MmPerMin, Positive, None, Standard);
    STICKOUT = ("stickout", "stickout_mm", "Stickout", Mm, Positive, None, Standard);
    TOOL = ("toolId", "tool", "Tool", None, ValueKind::Text, None, Standard);
    PLUNGE = ("plunge", "plunge_mm_min", "Plunge / ramp", MmPerMin, Positive, None, Standard);
    CLEARANCE = ("clearance", "clearance_z_mm", "Clearance Z", Mm, Signed, None, Standard);

    STEPDOWN = ("stepdown", "stepdown_mm", "Stepdown", Mm, Positive, None, Essential);
    STEPOVER = ("stepover", "stepover_mm", "Stepover", Mm, Positive, None, Essential);
    FLOOR_Z = ("floorZ", "floor_z_mm", "Depth limit Z", Mm, Signed, None, Standard);
    TOTAL_DEPTH = ("totalDepth", "total_depth_mm", "Total depth", Mm, Positive, None, Essential);
    LEAVE_WALLS = ("leaveWalls", "radial_allowance_mm", "Leave on walls", Mm, NonNegative, None, Essential);
    LEAVE_FLOORS = ("leaveFloors", "bottom_allowance_mm", "Leave on floors", Mm, NonNegative, None, Essential);
    RA = ("ra", "surface_finish_ra", "Surface finish Ra", Um, Positive, None, Essential);
    PATTERN = ("pattern", "pattern", "Pattern", None, Choice(&["parallel", "zigzag", "offset"]), Some(Text("parallel")), Essential);
    PASS_ANGLE = ("passAngle", "pass_angle_deg", "Pass angle", Deg, Signed, None, Standard);
    LINKING = ("linking", "linking", "Linking", None, Choice(&["oneWay", "zigzag"]), Some(Text("oneWay")), Standard);
    CUT_DIRECTION = ("cutDirection", "cut_direction", "Cut direction", None, Choice(&["climb", "conventional"]), Some(Text("climb")), Essential);
    ENGAGEMENT = ("radialEngagementPct", "max_engagement_pct", "Radial engagement", Pct, Positive, None, Standard);
    STRATEGY = ("strategy", "strategy", "Strategy", None, Choice(&["adaptive", "pocket", "offset", "zigzag", "raster", "automatic", "rest"]), None, Hidden);
    CHIP_CLEARANCE = ("chipClearance", "chip_clearance", "Clear chips in deep closed cavities", None, ValueKind::Bool, Some(Bool(true)), Standard);
    BOUNDARY_CLEANUP = ("boundaryCleanup", "boundary_cleanup", "Boundary cleanup pass", None, ValueKind::Bool, Some(Bool(false)), Standard);

    // Compound panel values are opaque in this scalar metadata.
    CONTAINMENT = ("containment", "containment", "Containment", None, ValueKind::Text, None, Standard);
    BOUNDARY = ("boundary", "boundary", "Boundary", None, ValueKind::Text, None, Standard);
    AVOID = ("avoid", "avoid", "Avoid", None, ValueKind::Text, None, Standard);
    HEIGHT = ("height", "height", "Height", None, ValueKind::Text, None, Standard);
    SLOPE_MIN = ("slopeMin", "slope_from_deg", "Slope limits minimum", Deg, NonNegative, None, Standard);
    SLOPE_MAX = ("slopeMax", "slope_to_deg", "Slope limits maximum", Deg, NonNegative, None, Standard);

    FLOOR_OFFSET = ("floorOffset", "floor_offset_mm", "Floor offset", Mm, NonNegative, None, Standard);
    MAX_SEGMENT = ("maxSegment", "max_segment_mm", "Max segment", Mm, Positive, None, Standard);
    MAX_FANNING = ("maxFanning", "max_fanning_deg_per_mm", "Max fanning", DegPerMm, Positive, None, Standard);
    MAX_TILT = ("maxTilt", "max_tilt_deg", "Max tilt", Deg, NonNegative, None, Standard);
    NEAR_RULED_TOLERANCE = ("nearRuledTolerance", "near_ruled_tolerance_mm", "Near ruled tolerance", Mm, Positive, None, Standard);

    ROUGHING_STEPDOWN = ("roughingStepdown", "roughing_stepdown_mm", "Roughing stepdown limit", Mm, Positive, None, Essential);
    ROUGHING_STEPOVER = ("roughingStepover", "roughing_stepover_mm", "Roughing stepover limit", Mm, Positive, None, Essential);
    ROUGHING_FEED = ("roughingFeed", "roughing_feed_mm_min", "Roughing feed", MmPerMin, Positive, None, Standard);
    TABS = ("holdingTabs", "tabs", "Holding tabs", None, ValueKind::Text, None, Standard);
    BREAKTHROUGH = ("breakthrough", "breakthrough_mm", "Breakthrough", Mm, NonNegative, None, Advanced);
    COMPENSATION = ("compensation", "compensation", "Compensation", None, Choice(&["computer", "wear"]), Some(Text("computer")), Advanced);
    LEAD_IN_TYPE = ("leadInType", "lead_in_type", "Lead in", None, Choice(&["line", "arc", "arc_with_line", "none"]), Some(Text("line")), Advanced);
    LEAD_IN_SIZE = ("leadInSize", "lead_in_mm", "Lead-in length or radius", Mm, Positive, None, Advanced);
    LEAD_OUT_TYPE = ("leadOutType", "lead_out_type", "Lead out", None, Choice(&["line", "arc", "arc_with_line", "none"]), Some(Text("line")), Advanced);
    LEAD_OUT_SIZE = ("leadOutSize", "lead_out_mm", "Lead-out length or radius", Mm, Positive, None, Advanced);
    START_POINT = ("profileStart", "start_point", "Start point (auto or X, Y)", Mm, ValueKind::Text, None, Advanced);

    // Native-only scalar overrides can appear in the workbench's extra fields.
    SPOT_DIAMETER = ("spot_diameter_mm", "spot_diameter_mm", "Spot diameter", Mm, Positive, None, Standard);
    // The workbench's dwell field uses a different key from the server catalog.
    DWELL = ("dwell", "dwell_s", "Dwell", Seconds, NonNegative, Some(Number(0.0)), Essential);
    DEPTH_Z = ("depthZ", "depth_z_mm", "Depth Z", Mm, Signed, None, Standard);
    TAP_MODE = ("tapMode", "tap_mode", "Mode", None, Choice(&["rigid", "floating", "threadMill", "manual"]), Some(Text("rigid")), Essential);
    TAP_DRILL = ("tap_drill_mm", "tap_drill_mm", "Tap drill diameter", Mm, Positive, None, Standard);
    PITCH = ("pitch", "pitch_mm", "Thread pitch", Mm, Positive, None, Essential);
    TAP_LEAD = ("tap_lead_mm", "tap_lead_mm", "Tap lead", Mm, NonNegative, None, Standard);
    RADIAL_PASSES = ("radialPasses", "radial_passes", "Radial passes", Passes, Positive, Some(Number(1.0)), Standard);
    SPRING_PASSES = ("springPasses", "spring_passes", "Spring passes", Passes, NonNegative, Some(Number(0.0)), Standard);
    THREAD_DIRECTION = ("threadDirection", "thread_direction", "Milling direction", None, Choice(&["bottom_up", "top_down"]), Some(Text("bottom_up")), Standard);
    THREAD_HAND = ("threadHand", "thread_hand", "Thread hand", None, Choice(&["right", "left"]), Some(Text("right")), Standard);
    CYCLE = ("cycle", "cycle", "Cycle", None, Choice(&["G81", "G83", "G73", "G82"]), Some(Text("G81")), Essential);
    PECK = ("peck", "peck_mm", "Peck", Mm, NonNegative, None, Essential);
    CHIP_BREAK = ("chip_break_mm", "chip_break_mm", "Chip break", Mm, NonNegative, None, Standard);
    PILOT_DIAMETER = ("pilot_diameter_mm", "pilot_diameter_mm", "Pilot diameter", Mm, Positive, None, Standard);
    BORE_FINISH_ALLOWANCE = ("boreFinishAllowance", "bore_finish_allowance_mm", "Radial finish allowance", Mm, NonNegative, Some(Number(0.0)), Standard);
    CHAMFER_WIDTH = ("chamferWidth", "width_mm", "Chamfer width", Mm, Positive, None, Essential);
    CHAMFER_ANGLE = ("angle", "angle_deg", "Angle", Deg, Positive, None, Essential);

    REST_SOURCE = ("restSource", "rest_source", "Rest source", None, Choice(&["in_process", "reference_tool"]), Some(Text("in_process")), Standard);
    REFERENCE_DIAMETER = ("referenceDiameter", "reference_diameter_mm", "Reference diameter", Mm, Positive, None, Standard);
    REFERENCE_CORNER_RADIUS = ("referenceCornerRadius", "reference_corner_radius_mm", "Reference corner radius", Mm, NonNegative, None, Standard);
    REFERENCE_ALLOWANCE = ("referenceAllowance", "reference_allowance_mm", "Reference allowance", Mm, NonNegative, None, Standard);
    REST_TOLERANCE = ("restTolerance", "rest_tolerance_mm", "Rest tolerance", Mm, Positive, None, Standard);
    MIN_REST_VOLUME = ("minRestVolume", "minimum_rest_volume_mm3", "Minimum residue volume", Mm3, NonNegative, None, Standard);
    REST_OVERLAP = ("restOverlap", "rest_overlap_mm", "Overlap", Mm, NonNegative, None, Standard);
    STOCK_TO_LEAVE = ("stockToLeave", "stock_to_leave_mm", "Stock to leave", Mm, NonNegative, None, Standard);
    FINISH_STRATEGY = ("finishStrategy", "finish_strategy", "Finishing pattern", None, Choice(&["automatic", "parallel", "waterline"]), Some(Text("automatic")), Standard);
    REST_SLOPE = ("restSlope", "rest_slope_deg", "Steep slope threshold", Deg, NonNegative, None, Standard);
    OFFSET_PASSES = ("offsetPasses", "offset_passes", "Offsets per side", Passes, NonNegative, None, Standard);
}

pub const COMMON_CUT: &[&Setting] = &[&SPINDLE_RPM, &FEED, &STICKOUT];
pub const REST_COMMON: &[&Setting] = &[
    &TOOL, &PLUNGE, &STEPOVER, &FLOOR_Z, &CLEARANCE, &SLOPE_MIN, &SLOPE_MAX,
];
// Derive the typed family from the native list until its ownership can move.
pub const REST_FIELDS: &[&Setting] = &{
    const KEYS: &[&str] = crate::operation_settings::REST_FIELDS;
    let mut fields = [&REST_SOURCE; KEYS.len()];
    let mut index = 0;
    while index < KEYS.len() {
        fields[index] = setting_for(KEYS[index]);
        index += 1;
    }
    fields
};

pub(super) const TOOL_PLUNGE: &[&Setting] = &[&TOOL, &PLUNGE];
pub(super) const FINISH_SELECTION: &[&Setting] = &[
    &RA,
    &FLOOR_Z,
    &CUT_DIRECTION,
    &CONTAINMENT,
    &BOUNDARY,
    &AVOID,
    &HEIGHT,
    &SLOPE_MIN,
    &SLOPE_MAX,
];
pub(super) const DRILL_CYCLE: &[&Setting] = &[&TOOL, &CYCLE, &PECK, &CHIP_BREAK, &DWELL, &DEPTH_Z];
pub(super) const BORE_CUT: &[&Setting] = &[
    &PLUNGE,
    &STEPDOWN,
    &STEPOVER,
    &BORE_FINISH_ALLOWANCE,
    &LEAVE_WALLS,
    &LEAVE_FLOORS,
];
pub(super) const THREAD_PASSES: &[&Setting] = &[
    &RADIAL_PASSES,
    &SPRING_PASSES,
    &THREAD_DIRECTION,
    &THREAD_HAND,
];

const fn setting_for(native: &str) -> &'static Setting {
    let mut index = 0;
    while index < DEFINITIONS.len() {
        let setting = DEFINITIONS[index];
        if same_key(native.as_bytes(), setting.native.as_bytes()) {
            return setting;
        }
        index += 1;
    }
    panic!("Rest field is missing a setting definition");
}

const fn same_key(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut index = 0;
    while index < left.len() {
        if left[index] != right[index] {
            return false;
        }
        index += 1;
    }
    true
}
