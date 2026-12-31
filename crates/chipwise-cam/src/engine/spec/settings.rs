//! Shared workbench setting metadata. The engine adapters still own value parsing.

use super::{
    DefaultValue, Setting, SettingChoice, SettingFamily, Tier, Unit, UnitDisplay, ValueKind,
    VisibleWhen, Widget,
    adaptive::{TRAVERSAL, Traversal},
};

macro_rules! settings {
    ($visibility:vis const $group:ident: $family:ident; $($name:ident = $definition:tt;)*) => {
        settings! { $family; $($name = $definition;)* }
        $visibility const $group: &[&Setting] = &[$(&$name),*];
    };
    ($family:ident; $(
        $name:ident = ($client:expr, $native:expr, $label:literal, $unit:ident,
            $kind:expr, $default:expr, $tier:ident $(, $field:ident = $value:expr)*);
    )*) => {
        $(pub static $name: Setting = Setting {
            $($field: $value,)*
            ..Setting {
                client: $client,
                native: $native,
                label: $label,
                unit: Unit::$unit,
                kind: $kind,
                choices: &[],
                compound: false,
                default: $default,
                tier: Tier::$tier,
                maps: true,
                server_validates: true,
                unit_display: UnitDisplay::Client,
                exact_number: false,
                choice_error: None,
                family: SettingFamily::$family,
                widget: None,
                visible_when: None,
            }
        };)*
    };
    ($($name:ident = $definition:tt;)*) => {
        settings! { Cut; $($name = $definition;)* }
    };
}

use DefaultValue::{Bool, Number, Text};

pub const MACHINE_OVER_OPENINGS_DEFAULT: bool = true;
use UnitDisplay::{ClientAndNative, Hidden};
use ValueKind::{Choice, NonNegative, Percent, Positive, Signed, Slope, Whole};

macro_rules! options {
    ($($value:expr => $label:expr),+ $(,)?) => {
        &[$(SettingChoice::new($value, $label)),+]
    };
}

// How the cutter reaches a floor through remaining stock.
const FLOOR_ENTRIES: &[SettingChoice] = options!(
    "auto" => "Automatic", "ramp" => "Ramp",
);
const PATTERNS: &[SettingChoice] =
    options!("zigzag" => "Alternating rows", "parallel" => "One-way rows");
pub(super) const FLOOR_PATTERNS: &[SettingChoice] = options!(
    "parallel" => "One-way rows", "zigzag" => "Alternating rows",
    "offset" => "Offset, inside out", "offset-outside-in" => "Offset, outside in",
);
// Only implemented processes are offered. Saved floating or manual modes
// still read, and planning refuses them.
const BAND_ENDS: &[SettingChoice] =
    options!("picked" => "Picked faces", "model" => "Part end", "stock" => "Stock end");
const TAP_MODES: &[SettingChoice] = options!("rigid" => "Rigid tapping (G33.1)");
pub(super) const REST_PATTERNS: &[SettingChoice] =
    options!("automatic" => "Automatic", "parallel" => "Parallel", "waterline" => "Waterline");
const PECK_VISIBLE: VisibleWhen = VisibleWhen::In {
    key: "cycle",
    values: &["G73", "G83"],
};
const DRILL_CYCLES: &[SettingChoice] =
    options!("G81" => "G81", "G83" => "G83 peck", "G73" => "G73 chipbreak", "G82" => "G82 dwell");
/// Spot drills use a simple plunge with optional dwell.
pub(super) const PLUNGE_CYCLES: &[SettingChoice] = options!("G81" => "G81", "G82" => "G82 dwell");
/// A reamer feeds out of the finished bore.
pub(super) const REAM_CYCLES: &[SettingChoice] =
    options!("G85" => "G85 feed out", "G89" => "G89 dwell, feed out");

const SECTOR_VISIBLE: VisibleWhen = VisibleWhen::Equals {
    key: ROTARY_EXTENT.client,
    value: "sector",
};
const CENTERLINE_VISIBLE: VisibleWhen = VisibleWhen::Equals {
    key: "slotGuideMode",
    value: "centerline",
};
const OPEN_CHAIN_VISIBLE: VisibleWhen = VisibleWhen::Truthy { key: "openChain" };
const OPEN_SLOT_GUIDE: VisibleWhen = VisibleWhen::All(&[
    OPEN_CHAIN_VISIBLE,
    VisibleWhen::In {
        key: "slotGuideMode",
        values: &["centerline", "rims"],
    },
]);
// An open chain's end takes its own extension once that is asked for.
const TANGENT_END_VISIBLE: VisibleWhen = VisibleWhen::All(&[
    OPEN_CHAIN_VISIBLE,
    VisibleWhen::Truthy {
        key: "tangentialEndDifferent",
    },
]);
// A machining boundary's containment applies once a closed loop is picked.
const CLOSED_CHAIN_VISIBLE: VisibleWhen = VisibleWhen::Truthy { key: "closedChain" };
const TABS_ENABLED: VisibleWhen = VisibleWhen::Truthy { key: TABS.client };
const TAB_COUNT_VISIBLE: VisibleWhen = VisibleWhen::All(&[
    TABS_ENABLED,
    VisibleWhen::Equals {
        key: TAB_PLACEMENT.client,
        value: "auto",
    },
]);
const TAB_SPACING_VISIBLE: VisibleWhen = VisibleWhen::All(&[
    TABS_ENABLED,
    VisibleWhen::Equals {
        key: TAB_PLACEMENT.client,
        value: "spacing",
    },
]);
const TAB_POSITIONS_VISIBLE: VisibleWhen = VisibleWhen::All(&[
    TABS_ENABLED,
    VisibleWhen::In {
        key: TAB_PLACEMENT.client,
        values: &["positions", "pick", "typed"],
    },
]);
// The workbench uses the presence of this parameter record even when unchecked.
const CHIP_CLEARANCE_VISIBLE: VisibleWhen = VisibleWhen::Truthy {
    key: "chipClearance",
};

settings! {
    const CATALOG_FIELDS: Cut;
    SPINDLE_RPM = ("rpm", "spindle_rpm", "Spindle", Rpm, Positive, None, Standard, family = SettingFamily::Feeds);
    FEED = ("feed", "feed_mm_min", "Feed", MmPerMin, Positive, None, Standard, family = SettingFamily::Feeds);
    STICKOUT = ("stickout", "stickout_mm", "Stickout", Mm, Positive, None, Standard, family = SettingFamily::Tool);
    // The deepest point the automatic stickout must reach, picked on the part (#83).
    REACH_POINT = ("stickoutReach", "reach_point", "Reach down to", None, ValueKind::PartPoint, None, Hidden, family = SettingFamily::Tool);
    TOOL = ("toolId", "tool", "Tool", None, ValueKind::Text, None, Panel, maps = false, family = SettingFamily::Tool, widget = Some(Widget::Tool));
    PLUNGE = ("plunge", "plunge_mm_min", "Plunge / ramp", MmPerMin, Positive, None, Standard, family = SettingFamily::Feeds);
    RAMP = ("ramp", "ramp_mm_min", "Ramp", MmPerMin, Positive, None, Standard, family = SettingFamily::Feeds);
    RAMP_ANGLE = ("rampAngle", "ramp_angle_deg", "Ramp angle", Deg, Positive, None, Standard, family = SettingFamily::Leads);
    ALLOW_FINISH_RAMPS = ("allowFinishRamps", "allow_finish_ramps", "Allow cutting ramps", None, ValueKind::Bool("Choose whether to allow cutting ramps."), Some(Bool(false)), Standard, family = SettingFamily::Links);
    FINISH_LEADS = ("finishLeads", "finish_leads", "Leads", None, Choice(&["auto", "custom", "none"]), Some(Text("auto")), Standard, choices = options!("auto" => "Automatic", "custom" => "Custom", "none" => "None"), family = SettingFamily::Leads);
    FINISH_START = ("finishStart", "finish_start", "Preferred start", None, ValueKind::PartPoint, None, Standard, family = SettingFamily::Links);
    FINISH_END = ("finishEnd", "finish_end", "Preferred end", None, ValueKind::PartPoint, None, Standard, family = SettingFamily::Links);
    WHEN_BLOCKED = ("whenBlocked", "when_blocked", "When blocked", None, Choice(&["auto", "refuse", "trim", "pullAway"]), Some(Text("auto")), Standard, choices = options!("auto" => "Automatic", "refuse" => "Refuse posting", "trim" => "Trim", "pullAway" => "Pull away, then trim"), family = SettingFamily::Links);
    STAY_DOWN = ("stayDown", "max_stay_down_mm", "Stay down within", Mm, NonNegative, None, Standard, family = SettingFamily::Links);
    NO_ENGAGEMENT_FEED = ("noEngagementFeed", "no_engagement_feed_mm_min", "No-engagement feed", MmPerMin, Positive, None, Standard, family = SettingFamily::Links);
    CLEARANCE = ("clearance", "clearance_z_mm", "Clearance Z", Mm, Signed, None, Standard, family = SettingFamily::Heights);
    HEIGHTS = ("heights", "heights", "Heights", None, ValueKind::Heights, None, Panel, compound = true, family = SettingFamily::Heights, widget = Some(Widget::Heights));

    MULTIPLE_DEPTHS = ("multipleDepths", "multiple_depths", "Multiple depths", None, ValueKind::Bool("Choose whether to divide the cut into depth levels."), Some(Bool(false)), Essential);
    STEPDOWN = ("stepdown", "stepdown_mm", "Stepdown", Mm, Positive, None, Essential);
    FINE_STEPDOWN = ("fineStepdown", "fine_stepdown_mm", "Fine step-up spacing", Mm, Positive, None, Standard);
    STEPOVER = ("stepover", "stepover_mm", "Stepover", Mm, Positive, None, Essential);
    SCALLOP_HEIGHT = ("scallopHeight", "scallop_height_mm", "Scallop height", Mm, Positive, None, Essential, unit_display = ClientAndNative, exact_number = true);
    FLOOR_Z = ("floorZ", "floor_z_mm", "Depth limit Z", Mm, Signed, None, Standard, unit_display = ClientAndNative, family = SettingFamily::Heights);
    TOTAL_DEPTH = ("totalDepth", "total_depth_mm", "Total depth", Mm, Positive, None, Essential, family = SettingFamily::Heights);
    STARTING_STOCK = ("startingStock", "starting_stock_mm", "Starting radial stock", Mm, NonNegative, None, Essential, family = SettingFamily::Allowances);
    LEAVE_WALLS = ("leaveWalls", "radial_allowance_mm", "Leave on walls", Mm, NonNegative, None, Essential, family = SettingFamily::Allowances);
    LEAVE_ROOF = ("leaveRoof", "roof_allowance_mm", "Leave under lip", Mm, NonNegative, Some(Number(0.0)), Essential, family = SettingFamily::Allowances);
    LEAVE_FLOORS = ("leaveFloors", "bottom_allowance_mm", "Leave on floors", Mm, NonNegative, None, Essential, family = SettingFamily::Allowances);
    RA = ("ra", "surface_finish_ra", "Surface finish Ra", Um, Positive, None, Essential);
    PATTERN = ("pattern", "pattern", "Pattern", None, Choice(&["parallel", "zigzag", "offset", "offset-outside-in"]), Some(Text("parallel")), Essential, choices = PATTERNS);
    PASS_ANGLE = ("passAngle", "pass_angle_deg", "Pass angle", Deg, Signed, None, Standard, family = SettingFamily::Orientation);
    LINKING = ("linking", "linking", "Linking", None, Choice(&["one-way", "oneWay", "zigzag"]), Some(Text("oneWay")), Standard, choices = options!("oneWay" => "One-way", "zigzag" => "Zig-zag"), family = SettingFamily::Links);
    LINK_ORDER = ("linkOrder", "link_order", "Order", None, Choice(&["nearest", "pattern"]), Some(Text("nearest")), Standard, choices = options!("nearest" => "Nearest first", "pattern" => "Pattern order"), family = SettingFamily::Links);
    CUT_DIRECTION = ("cutDirection", "cut_direction", "Cut direction", None, Choice(&["climb", "conventional"]), Some(Text("climb")), Essential, choices = options!("climb" => "Climb", "conventional" => "Conventional"));
    CONTOUR_BOTH_WAYS = ("bothWays", "both_ways", "Both ways", None, ValueKind::Bool("Choose whether to alternate the direction of passes on open contours."), Some(Bool(false)), Standard);
    ENGAGEMENT = ("radialEngagementPct", "max_engagement_pct", "Radial engagement", Pct, Percent, None, Standard);
    CHIP_CLEARANCE = ("chipClearance", "chip_clearance", "Clear chips in deep closed cavities", None, ValueKind::Bool("Choose whether to retract for chip clearance."), Some(Bool(true)), Hidden, family = SettingFamily::Links, visible_when = Some(CHIP_CLEARANCE_VISIBLE));
    FLOOR_OPENINGS = ("openingMode", "opening_mode", "Holes and pockets", None, Choice(&["overhang", "keep", "over", "overAndInto"]), Some(Text("overhang")), Standard, choices = options!("overhang" => "Finish to edges", "keep" => "Keep openings", "over" => "Bridge by width", "overAndInto" => "Bridge and cut inside"), family = SettingFamily::Geometry);
    CUT_OVER_HOLES = ("cutOverHoles", "cut_over_holes_mm", "Maximum opening width", Mm, NonNegative, None, Standard, family = SettingFamily::Geometry, visible_when = Some(VisibleWhen::In { key: "openingMode", values: &["over", "overAndInto"] }));
    FLOOR_ENTRY = ("floorEntry", "floor_entry", "Entry", None, Choice(&["auto", "ramp"]), Some(Text("auto")), Standard, choices = FLOOR_ENTRIES, family = SettingFamily::Leads);
    SLOT_GUIDE_MODE = ("slotGuideMode", "slot_guide_mode", "Slot geometry", None, Choice(&["outline","centerline","rims"]), Some(Text("outline")), Standard, choices=options!("outline"=>"Slot outline", "centerline"=>"Centerline", "rims"=>"Paired rims"), family=SettingFamily::Geometry);
    SLOT_WIDTH = ("slotWidth", "slot_width_mm", "Centerline slot width", Mm, Positive, None, Standard, family = SettingFamily::Geometry, visible_when = Some(VisibleWhen::AuthoredOr(&CENTERLINE_VISIBLE)));
    SLOT_START_END = ("slotStartEnd", "slot_start_end", "Start shape", None, Choice(&["round", "square", "open"]), None, Standard, choices = options!("round" => "Round (cap center)", "square" => "Square wall", "open" => "Open to stock"), family = SettingFamily::Geometry, visible_when = Some(VisibleWhen::AuthoredOr(&OPEN_SLOT_GUIDE)));
    // Fusion's Tangential fragment extension distance on Slot and Trace.
    TANGENTIAL_EXTENSION = ("tangentialExtension", "tangential_extension_mm", "Tangential extension", Mm, NonNegative, Some(Number(0.0)), Standard, family = SettingFamily::Links);
    SLOT_FINISH_END = ("slotFinishEnd", "slot_finish_end", "Finish shape", None, Choice(&["round", "square", "open"]), None, Standard, choices = options!("round" => "Round (cap center)", "square" => "Square wall", "open" => "Open to stock"), family = SettingFamily::Geometry, visible_when = Some(VisibleWhen::AuthoredOr(&OPEN_SLOT_GUIDE)));
    // Fusion's Tool containment and Additional offset for a machining
    // boundary; the spellings are spec::adaptive's BOUNDARY_* keys.
    BOUNDARY_CONTAINMENT = ("boundaryContainment", "boundary_containment", "Tool containment", None, Choice(&["inside", "center", "overhang", "exterior_only", "outside"]), Some(Text("inside")), Standard, choices = options!("inside" => "Tool inside boundary", "center" => "Tool center on boundary", "overhang" => "Tool outside boundary (overhang)", "exterior_only" => "Exterior only"), family = SettingFamily::Geometry, visible_when = Some(CLOSED_CHAIN_VISIBLE));
    BOUNDARY_OFFSET = ("boundaryOffset", "boundary_offset_mm", "Additional offset", Mm, Signed, Some(Number(0.0)), Standard, family = SettingFamily::Geometry, visible_when = Some(CLOSED_CHAIN_VISIBLE));
    // Adaptive Roughing's hole and entry policy; the spellings are
    // spec::adaptive's RESERVE_HOLES and OUTSIDE_ONLY keys.
    RESERVE_HOLES = ("reserveHoles", "reserve_holes", "Reserve holes", None, ValueKind::Bool("Choose whether to leave recognized holes for their hole operations."), Some(Bool(false)), Standard, family = SettingFamily::Geometry);
    MACHINE_OVER_OPENINGS = ("machineOverOpenings", "machine_over_openings", "Machine over holes and pockets", None, ValueKind::Bool("Choose whether to machine over enclosed openings on selected surfaces."), Some(Bool(MACHINE_OVER_OPENINGS_DEFAULT)), Standard, family = SettingFamily::Geometry);
    PREPARED_START = ("preparedStart", "prepared_start", "Prepared start", None, ValueKind::PartPoint, None, Standard, family = SettingFamily::Leads);
    REQUIRE_PREPARED_START = ("requirePreparedStart", "require_prepared_start", "Require this start", None, ValueKind::Bool("Choose whether Adaptive may use another entry."), Some(Bool(false)), Standard, family = SettingFamily::Leads, visible_when = Some(VisibleWhen::AuthoredOr(&VisibleWhen::Truthy { key: PREPARED_START.client })));
    OUTSIDE_ONLY = ("outsideOnly", "outside_only", "Outside entry only", None, ValueKind::Bool("Choose whether every entry approaches from outside the stock."), Some(Bool(false)), Standard, family = SettingFamily::Leads);
    ADAPTIVE_TRAVERSAL = (TRAVERSAL, TRAVERSAL, "Roughing order", None,
        Choice(&[Traversal::LevelFirst.as_str(), Traversal::DepthFirst.as_str(), Traversal::Compare.as_str()]),
        Some(Text(Traversal::LevelFirst.as_str())), Standard,
        choices = options!(Traversal::LevelFirst.as_str() => "Level first", Traversal::DepthFirst.as_str() => "Depth first", Traversal::Compare.as_str() => "Compare"),
        choice_error = Some("Choose a supported roughing order."));
    SIDE = ("side", "side", "Cutter side", None, Choice(&["outside", "inside", "on"]), None, Essential, choices = options!("outside" => "Outside / right of open guide", "inside" => "Inside / left of open guide", "on" => "On the guide"), family = SettingFamily::Geometry);
    // Fusion's Tangential Extension Distance on 2D Contour: an open chain's
    // passes run on past its ends, along the tangent there.
    STOCK_EXIT = ("stockExit", "stock_exit_mm", "Beyond stock bounds", Mm, NonNegative, Some(Number(0.0)), Standard, family = SettingFamily::Geometry, visible_when = Some(VisibleWhen::AuthoredOr(&OPEN_CHAIN_VISIBLE)));
    TANGENT_EXTENSION = ("tangentialExtension", "tangential_extension_mm", "Tangential extension", Mm, NonNegative, Some(Number(0.0)), Standard, family = SettingFamily::Geometry, visible_when = Some(VisibleWhen::AuthoredOr(&OPEN_CHAIN_VISIBLE)));
    TANGENT_END_DIFFERENT = ("tangentialEndDifferent", "tangential_end_different", "Separate end extension", None, ValueKind::Bool("Choose whether the end of the chain is extended by its own distance."), Some(Bool(false)), Standard, family = SettingFamily::Geometry, visible_when = Some(VisibleWhen::AuthoredOr(&OPEN_CHAIN_VISIBLE)));
    TANGENT_END_EXTENSION = ("tangentialEndExtension", "tangential_end_extension_mm", "End extension", Mm, NonNegative, Some(Number(0.0)), Standard, family = SettingFamily::Geometry, visible_when = Some(TANGENT_END_VISIBLE));
    TRACE_DEPTH_FROM = ("depthFrom", "depth_from", "Depth from", None, Choice(&["edge", "stock_top", "surface"]), Some(Text("edge")), Essential, choices = options!("edge" => "Picked edge", "stock_top" => "Stock top", "surface" => "Project onto faces"), family = SettingFamily::Geometry);
    TRACE_DEPTH = ("traceDepth", "trace_depth_mm", "Depth", Mm, NonNegative, None, Essential, family = SettingFamily::Heights);
    // The trace depth down to a point picked on the part, kept linked (#83).
    TRACE_DEPTH_TO = ("traceDepthTo", "trace_depth_to", "Depth down to", None, ValueKind::PartPoint, None, Hidden, family = SettingFamily::Heights);
    ROTARY_EXTENT = ("rotaryExtent", "rotary_extent", "Extent", None, Choice(&["picked", "sector", "full_turn"]), Some(Text("picked")), Essential, choices = options!("picked" => "Picked faces", "sector" => "Angular sector", "full_turn" => "Full turn"));
    SECTOR_START = ("sectorStart", "sector_start_deg", "Start angle", Deg, Signed, None, Essential, visible_when = Some(SECTOR_VISIBLE));
    SECTOR_END = ("sectorEnd", "sector_end_deg", "End angle", Deg, Signed, None, Essential, visible_when = Some(SECTOR_VISIBLE));
    SECTOR_SENSE = ("sectorSense", "sector_sense", "Sector direction", None, Choice(&["increasing", "decreasing"]), Some(Text("increasing")), Essential, choices = options!("increasing" => "Increasing angle", "decreasing" => "Decreasing angle"), visible_when = Some(SECTOR_VISIBLE));
    // Rows around the axis with the rotary turning, or lines along it with
    // the rotary still between them; never chosen for the user.
    // The tool's axis held this far beside the rotary axis, so it touches a
    // round off its own centre.
    CONTACT_OFFSET = ("contactOffset", "contact_offset_mm", "Contact offset", Mm, Signed, None, Standard);
    ROTARY_LAYOUT = ("rotaryLayout", "rotary_layout", "Passes", None, Choice(&["around", "along"]), Some(Text("around")), Essential, choices = options!("around" => "Around the axis", "along" => "Along the axis"));
    // Fusion's Front mode and Back mode for rotary toolpaths.
    BAND_START_FROM = ("bandStartFrom", "band_start_from", "Band start", None, Choice(&["picked", "model", "stock"]), Some(Text("picked")), Essential, choices = BAND_ENDS);
    BAND_END_FROM = ("bandEndFrom", "band_end_from", "Band end", None, Choice(&["picked", "model", "stock"]), Some(Text("picked")), Essential, choices = BAND_ENDS);
    BAND_START = ("bandStart", "band_start_mm", "Band start offset", Mm, Signed, None, Essential);
    BAND_END = ("bandEnd", "band_end_mm", "Band end offset", Mm, Signed, None, Essential);
    FACE_SKIM_ENABLED = ("finishSkimEnabled", "finish_skim_enabled", "Final skim", None, ValueKind::Bool("Choose whether to take a final skim."), Some(Bool(false)), Standard);
    FACE_SKIM = ("finishSkim", "finish_skim_mm", "Skim depth", Mm, NonNegative, Some(Number(0.1)), Advanced, visible_when = Some(VisibleWhen::Truthy { key: FACE_SKIM_ENABLED.client }));
    FACE_SKIM_FEED = ("finishSkimFeed", "finish_skim_feed_mm_min", "Skim feed", MmPerMin, Positive, None, Advanced, visible_when = Some(VisibleWhen::Truthy { key: FACE_SKIM_ENABLED.client }));
    FACE_RUN_PAST = ("runPast", "run_past_mm", "Pass extension", Mm, NonNegative, None, Standard, family = SettingFamily::Links);
    FACE_OVERLAP = ("edgeOverlap", "edge_overlap_mm", "Stock offset", Mm, NonNegative, None, Standard, family = SettingFamily::Links);
    BOUNDARY_CLEANUP = ("boundaryCleanup", "boundary_cleanup", "Boundary cleanup pass", None, ValueKind::Bool("Choose whether to include a boundary cleanup pass."), Some(Bool(false)), Hidden);

    // Compound panel values are opaque in this scalar metadata.
    CONTAINMENT = ("containment", "containment", "Containment", None, ValueKind::Containment, None, Panel, family = SettingFamily::FinishLimits, widget = Some(Widget::Containment));
    BOUNDARY = ("boundary", "boundary", "Boundary", None, ValueKind::Text, None, Panel, compound = true, family = SettingFamily::FinishLimits, widget = Some(Widget::Boundary));
    AVOID = ("avoid", "avoid", "Avoid", None, ValueKind::Text, None, Panel, compound = true, family = SettingFamily::FinishLimits, widget = Some(Widget::Avoid));
    HEIGHT = ("height", "height", "Height", None, ValueKind::Text, None, Panel, compound = true, family = SettingFamily::FinishLimits, widget = Some(Widget::Height));
    SLOPE_MIN = ("slopeMin", "slope_from_deg", "Slope from", Deg, Slope, None, Standard, family = SettingFamily::FinishLimits);
    SLOPE_MAX = ("slopeMax", "slope_to_deg", "Slope to", Deg, Slope, None, Standard, family = SettingFamily::FinishLimits);
    CROSSOVER = ("crossover", "crossover_mm", "Crossover", Mm, NonNegative, None, Panel, family = SettingFamily::FinishLimits, unit_display = ClientAndNative, exact_number = true);
    CROSSOVER_SLOPE = ("crossoverSlope", "crossover_slope_deg", "Steep from", Deg, Slope, Some(Number(45.0)), Essential, family = SettingFamily::FinishLimits);
    SLOPE_OVERLAP = ("slopeOverlap", "slope_overlap_deg", "Overlap", Deg, Slope, Some(Number(5.0)), Essential, family = SettingFamily::FinishLimits);

    FLOOR_OFFSET = ("floorOffset", "floor_offset_mm", "Floor offset", Mm, NonNegative, None, Standard, family = SettingFamily::Swarf);
    MAX_SEGMENT = ("maxSegment", "max_segment_mm", "Max segment", Mm, Positive, None, Standard, family = SettingFamily::Swarf);
    MAX_FANNING = ("maxFanning", "max_fanning_deg_per_mm", "Max fanning", DegPerMm, Positive, None, Standard, family = SettingFamily::Swarf);
    MAX_TILT = ("maxTilt", "max_tilt_deg", "Max tilt", Deg, NonNegative, None, Standard, family = SettingFamily::Swarf);
    NEAR_RULED_TOLERANCE = ("nearRuledTolerance", "near_ruled_tolerance_mm", "Near ruled tolerance", Mm, Positive, None, Standard, family = SettingFamily::Swarf);

    ROUGHING_PASSES = ("roughingPasses", "roughing_passes", "Roughing passes", None, ValueKind::Bool("Choose whether to add radial roughing passes."), Some(Bool(false)), Essential);
    FINISH_PASSES_ENABLED = ("finishPassesEnabled", "finish_passes_enabled", "Extra finish passes", None, ValueKind::Bool("Choose whether to add extra finish passes."), Some(Bool(false)), Essential);
    FINISH_PASSES = ("finishPasses", "finish_passes", "Number of finish passes", Passes, Whole { allows_zero: true }, Some(Number(1.0)), Standard, visible_when = Some(VisibleWhen::Truthy { key: FINISH_PASSES_ENABLED.client }));
    FINISH_STEPOVER = ("finishStepover", "finish_stepover_mm", "Finish stepover", Mm, Positive, None, Standard, visible_when = Some(VisibleWhen::Truthy { key: FINISH_PASSES_ENABLED.client }));
    ROUGHING_STEPDOWN = ("roughingStepdown", "roughing_stepdown_mm", "Roughing stepdown limit", Mm, Positive, None, Essential);
    ROUGHING_STEPOVER = ("roughingStepover", "roughing_stepover_mm", "Roughing stepover limit", Mm, Positive, None, Essential);
    ROUGHING_FEED = ("roughingFeed", "roughing_feed_mm_min", "Roughing feed", MmPerMin, Positive, None, Standard);
    BREAKTHROUGH = ("breakthrough", "breakthrough_mm", "Breakthrough", Mm, NonNegative, None, Standard, family = SettingFamily::Heights);
    COMPENSATION = ("compensation", "compensation", "Compensation", None, Choice(&["computer", "wear"]), Some(Text("computer")), Advanced, choices = options!("computer" => "Computer", "wear" => "Wear"));
    START_POINT = ("profileStart", "start_point", "Start point", Mm, ValueKind::ProfileStart, None, Advanced, family = SettingFamily::Leads, widget = Some(Widget::ProfileStart));

    // Authored hole settings also come from recipes and repair actions. They
    // need scalar mapping even when the client already uses the native name.
    SPOT_DIAMETER = ("spot_diameter_mm", "spot_diameter_mm", "Spot diameter", Mm, Positive, None, Standard, unit_display = Hidden, family = SettingFamily::Holes);
    DWELL = ("dwell", "dwell_s", "Dwell", Seconds, NonNegative, Some(Number(0.0)), Essential, family = SettingFamily::Holes);
    DEPTH_Z = ("depthZ", "depth_z_mm", "Depth Z", Mm, Signed, None, Standard, family = SettingFamily::Holes);
    TAP_MODE = ("tapMode", "tap_mode", "Mode", None, Choice(&["rigid", "floating", "floating_holder", "threadMill", "manual"]), Some(Text("rigid")), Essential, choices = TAP_MODES, family = SettingFamily::Threads);
    TAP_DRILL = ("tap_drill_mm", "tap_drill_mm", "Tap drill diameter", Mm, Positive, None, Standard, unit_display = Hidden, family = SettingFamily::Threads);
    THREAD_MAJOR = ("threadMajor", "thread_major_mm", "Major diameter", Mm, Positive, None, Essential, family = SettingFamily::Threads);
    THREAD_MINOR = ("threadMinor", "thread_minor_mm", "External root diameter", Mm, Positive, None, Essential, family = SettingFamily::Threads);
    PITCH = ("pitch", "pitch_mm", "Thread pitch", Mm, Positive, None, Essential, server_validates = false, family = SettingFamily::Threads);
    TAP_LEAD = ("tap_lead_mm", "tap_lead_mm", "Tap lead", Mm, NonNegative, None, Standard, unit_display = Hidden, family = SettingFamily::Threads);
    RADIAL_PASSES = ("radialPasses", "radial_passes", "Radial passes", Passes, Whole { allows_zero: false }, Some(Number(1.0)), Standard, family = SettingFamily::Threads);
    SPRING_PASSES = ("springPasses", "spring_passes", "Spring passes", Passes, Whole { allows_zero: true }, Some(Number(0.0)), Standard, family = SettingFamily::Threads);
    THREAD_DIRECTION = ("threadDirection", "thread_direction", "Milling direction", None, Choice(&["bottom_up", "top_down"]), Some(Text("bottom_up")), Standard, choices = options!("bottom_up" => "Bottom-up", "top_down" => "Top-down"), family = SettingFamily::Threads);
    THREAD_HAND = ("threadHand", "thread_hand", "Thread hand", None, Choice(&["right", "left"]), Some(Text("right")), Standard, choices = options!("right" => "Right-hand", "left" => "Left-hand"), family = SettingFamily::Threads);
    CYCLE = ("cycle", "cycle", "Cycle", None, ValueKind::Text, Some(Text("G81")), Essential, choices = DRILL_CYCLES, family = SettingFamily::Holes);
    PECK = ("peck", "peck_mm", "Peck", Mm, NonNegative, None, Essential, family = SettingFamily::Holes);
    PECK_REDUCTION = ("peckReduction", "peck_reduction_mm", "Peck reduction", Mm, NonNegative, None, Standard, family = SettingFamily::Holes, visible_when = Some(VisibleWhen::AuthoredOr(&PECK_VISIBLE)));
    MINIMUM_PECK = ("minimumPeck", "minimum_peck_mm", "Minimum peck", Mm, Positive, None, Standard, family = SettingFamily::Holes, visible_when = Some(VisibleWhen::AuthoredOr(&PECK_VISIBLE)));
    FULL_RETRACT_EVERY = ("fullRetractEvery", "full_retract_every", "Full retract every (pecks)", None, Whole { allows_zero: true }, None, Standard, family = SettingFamily::Holes, visible_when = Some(VisibleWhen::AuthoredOr(&PECK_VISIBLE)));
    BREAKTHROUGH_BAND = ("breakthroughBand", "breakthrough_band_mm", "Breakthrough feed length", Mm, Positive, None, Standard, family = SettingFamily::Holes);
    BREAKTHROUGH_FEED = ("breakthroughFeed", "breakthrough_feed_mm_min", "Breakthrough feed", MmPerMin, Positive, None, Standard, family = SettingFamily::Holes);
    CHIP_BREAK = ("chip_break_mm", "chip_break_mm", "Chip break", Mm, NonNegative, None, Standard, unit_display = Hidden, family = SettingFamily::Holes);
    PILOT_DIAMETER = ("pilot_diameter_mm", "pilot_diameter_mm", "Pilot diameter", Mm, Positive, None, Standard, unit_display = Hidden, family = SettingFamily::Holes);
    BORE_FINISH_ALLOWANCE = ("boreFinishAllowance", "bore_finish_allowance_mm", "Radial finish allowance", Mm, NonNegative, Some(Number(0.0)), Standard, family = SettingFamily::Allowances);
    CHAMFER_WIDTH = ("chamferWidth", "width_mm", "Chamfer width", Mm, Positive, None, Essential);
    CHAMFER_ANGLE = ("angle", "angle_deg", "Angle", Deg, Positive, None, Essential);

    REST_SOURCE = ("restSource", "rest_source", "Rest source", None, Choice(&["in_process", "reference_tool"]), Some(Text("in_process")), Standard, choices = options!("in_process" => "In-process stock", "reference_tool" => "Reference tool"), family = SettingFamily::Rest);
    REFERENCE_DIAMETER = ("referenceDiameter", "reference_diameter_mm", "Reference diameter", Mm, Positive, None, Standard, unit_display = Hidden, family = SettingFamily::Rest);
    REFERENCE_CORNER_RADIUS = ("referenceCornerRadius", "reference_corner_radius_mm", "Reference corner radius", Mm, NonNegative, None, Standard, unit_display = Hidden, family = SettingFamily::Rest);
    REFERENCE_ALLOWANCE = ("referenceAllowance", "reference_allowance_mm", "Reference allowance", Mm, NonNegative, None, Standard, unit_display = Hidden, family = SettingFamily::Rest);
    REST_TOLERANCE = ("restTolerance", "rest_tolerance_mm", "Rest tolerance", Mm, Positive, None, Standard, unit_display = Hidden, family = SettingFamily::Rest);
    MIN_REST_VOLUME = ("minRestVolume", "minimum_rest_volume_mm3", "Minimum residue volume", Mm3, NonNegative, None, Standard, unit_display = Hidden, family = SettingFamily::Rest);
    REST_OVERLAP = ("restOverlap", "rest_overlap_mm", "Overlap", Mm, NonNegative, None, Standard, unit_display = Hidden, family = SettingFamily::Rest);
    STOCK_TO_LEAVE = ("stockToLeave", "stock_to_leave_mm", "Stock to leave", Mm, NonNegative, None, Standard, unit_display = Hidden, family = SettingFamily::Rest);
    FINISH_STRATEGY = ("finishStrategy", "finish_strategy", "Finishing pattern", None, Choice(&["automatic", "parallel", "waterline"]), Some(Text("automatic")), Standard, choices = options!("automatic" => "Automatic", "parallel" => "Parallel", "waterline" => "Waterline"), family = SettingFamily::Rest);
    REST_SLOPE = ("restSlope", "rest_slope_deg", "Steep slope threshold", Deg, Slope, None, Standard, unit_display = Hidden, family = SettingFamily::Rest);
    OFFSET_PASSES = ("offsetPasses", "offset_passes", "Offsets per side", Passes, Whole { allows_zero: true }, None, Standard, unit_display = Hidden, family = SettingFamily::Rest);
}

settings! {
    pub const HOLE_GEOMETRY: Holes;
    // The server maps and labels these geometry readouts without validating edits.
    HOLE_ENTRY_Z = ("holeEntryZ", "hole_entry_z_mm", "Hole entry Z", Mm, Signed, None, Standard, server_validates = false);
    BORE_ENTRY_Z = ("boreEntryZ", "bore_entry_z_mm", "Bore entry Z", Mm, Signed, None, Standard, server_validates = false);
    MODEL_BORE_END_Z = ("modelBoreEndZ", "model_bore_end_z_mm", "Modeled bore end Z", Mm, Signed, None, Standard, server_validates = false);
    MODEL_BORE_DEPTH = ("modelBoreDepth", "model_bore_depth_mm", "Modeled bore depth", Mm, Positive, None, Standard, server_validates = false);
    MODEL_TIP_LIMIT_Z = ("modelTipLimitZ", "model_tip_limit_z_mm", "Modeled tip limit Z", Mm, Signed, None, Standard, server_validates = false);
    DRILL_POINT_ANGLE = ("drillPointAngle", "drill_point_angle_deg", "Drill point angle", Deg, Positive, None, Standard, server_validates = false);
    DRILL_TIP_LENGTH = ("drillTipLength", "drill_tip_length_mm", "Drill tip length", Mm, Positive, None, Standard, server_validates = false);
    DRILL_TIP_Z = ("drillTipZ", "drill_tip_z_mm", "Drill tip Z", Mm, Signed, None, Standard, server_validates = false);
    DRILL_DEPTH = ("drillDepth", "drill_depth_mm", "Drill tip travel", Mm, Positive, None, Standard, server_validates = false);
    FULL_DIAMETER_DEPTH = ("fullDiameterDepth", "full_diameter_depth_mm", "Full-diameter depth", Mm, Positive, None, Standard, server_validates = false);
    DEPTH_REFERENCE = ("depthReference", "depth_reference", "Depth reference", None, ValueKind::Text, None, Standard);
}

settings! {
    pub const HOLDING_TABS: Tabs;
    // The catalog lists the tabs object. The remaining native keys are members
    // of that object, so none participates in the scalar key mapping.
    TABS = ("holdingTabs", "tabs", "Holding tabs", None, ValueKind::Bool("Choose whether to leave holding tabs."), Some(Bool(false)), Panel, maps = false, widget = Some(Widget::Tabs));
    TAB_PLANE = ("tabPlane", "plane", "Tab plane", None, Choice(&["bottom", "center"]), Some(Text("bottom")), Panel, maps = false, visible_when = Some(TABS_ENABLED), choices = options!("bottom" => "Stock bottom", "center" => "Stock center"));
    TAB_COUNT = ("tabCount", "count", "Count", Tabs, ValueKind::TabCount { max: 256 }, Some(Number(4.0)), Panel, maps = false, visible_when = Some(TAB_COUNT_VISIBLE));
    TAB_WIDTH = ("tabWidth", "width", "Width", Mm, Positive, Some(Number(3.0)), Panel, maps = false, visible_when = Some(TABS_ENABLED));
    TAB_HEIGHT = ("tabHeight", "height", "Height", Mm, Positive, Some(Number(1.0)), Panel, maps = false, visible_when = Some(TABS_ENABLED));
    TAB_PLACEMENT = ("tabPlacement", "placement", "Placement", None, Choice(&["auto", "spacing", "positions", "pick", "typed"]), Some(Text("auto")), Panel, maps = false, visible_when = Some(TABS_ENABLED), choices = options!("auto" => "Number of tabs", "spacing" => "By distance", "positions" => "At positions"));
    TAB_SPACING = ("tabSpacing", "spacing_mm", "Distance between tabs", Mm, Positive, Some(Number(50.0)), Panel, maps = false, visible_when = Some(TAB_SPACING_VISIBLE));
    TAB_SHAPE = ("tabShape", "shape", "Shape", None, Choice(&["rectangle", "triangle", "trapezoid"]), Some(Text("rectangle")), Panel, maps = false, visible_when = Some(TABS_ENABLED), choices = options!("rectangle" => "Rectangular", "triangle" => "Triangular", "trapezoid" => "Ramped"));
    TAB_POSITIONS = ("tabPositions", "positions", "Tab positions", None, ValueKind::TabPositions, None, Panel, maps = false, visible_when = Some(TAB_POSITIONS_VISIBLE), widget = Some(Widget::TabPositions));
}

settings! {
    const LEGACY: Cut;
    // The server validates or labels these workbench keys without advertising
    // them as catalog settings or mapping them to engine overrides.
    RETRACT = ("retract", "retract", "Retract Z", Mm, Signed, None, Standard, maps = false, family = SettingFamily::Heights);
    RETRACT_R = ("retractR", "retractR", "Retract R", Mm, Signed, None, Standard, maps = false, family = SettingFamily::Heights);
    LEAD = ("lead", "lead", "Lead in/out", Mm, Positive, None, Standard, maps = false, family = SettingFamily::Leads);
    DEPTH = ("depth", "depth", "Depth", Mm, Positive, None, Standard, maps = false, family = SettingFamily::Heights);
    PASSES = ("passes", "passes", "Passes", Passes, Whole { allows_zero: false }, None, Standard, maps = false);
    STEPOVER_PCT = ("stepoverPct", "stepoverPct", "Stepover %", Pct, Percent, None, Standard, maps = false);
    TIP_OFFSET = ("tipOffset", "tipOffset", "Tool tip offset", Mm, Signed, None, Standard, maps = false, family = SettingFamily::Tool);
    LEAVE = ("leave", "leave", "Leave", Mm, NonNegative, None, Standard, maps = false, server_validates = false, family = SettingFamily::Allowances);
}

// Inspector-only controls and readouts stay outside the lookup tables used
// by the catalog and draft validation.
settings! {
    COOLANT = ("coolant", "", "Coolant", None, ValueKind::Text, Some(Text("job")), Standard, maps = false, server_validates = false, choices = options!(
        "job" => "Job setting", "auto" => "Auto", "flood" => "Flood (M8)", "mist" => "Mist (M7)", "air" => "Air blast (M7)", "off" => "Off",
    ), family = SettingFamily::Coolant);
    ENTRY = ("entry", "", "Entry", None, ValueKind::Text, Some(Text("helix")), Standard, maps = false, server_validates = false, choices = options!("helix" => "Helix", "ramp" => "Ramp", "plunge" => "Plunge"), family = SettingFamily::Leads);
    REST_FROM = ("restFrom", "", "Rest from", None, ValueKind::Text, None, Standard, maps = false, server_validates = false, family = SettingFamily::Rest);
    THREAD = ("thread", "", "Thread", None, ValueKind::Text, None, Standard, maps = false, server_validates = false, family = SettingFamily::Threads);
    MODE = ("mode", "", "Mode", None, ValueKind::Text, Some(Text("rigid")), Essential, maps = false, server_validates = false, choices = TAP_MODES, family = SettingFamily::Threads);
}

pub(super) const LEAD_OUT_VISIBLE: VisibleWhen = VisibleWhen::Truthy {
    key: "leadOutDifferent",
};

// One lead block for every toolpath that enters and leaves along the cut:
// a horizontal arc, a straight segment on its outer end and a vertical arc.
// A zero size leaves that part out.
settings! {
    pub(super) const LEAD_GEOMETRY: Leads;
    LEAD_IN_RADIUS = ("leadInRadius", "lead_in_radius_mm", "Lead-in radius", Mm, NonNegative, None, Advanced);
    LEAD_IN_SWEEP = ("leadInSweep", "lead_in_sweep_deg", "Lead-in sweep angle", Deg, Positive, Some(Number(90.0)), Advanced);
    LEAD_IN_LINE = ("leadInLine", "lead_in_line_mm", "Lead-in line length", Mm, NonNegative, Some(Number(0.0)), Advanced);
    LEAD_IN_PERPENDICULAR = ("leadInPerpendicular", "lead_in_perpendicular", "Perpendicular lead-in line", None, ValueKind::Bool("Choose whether the lead-in line is perpendicular."), Some(Bool(false)), Advanced);
    LEAD_IN_VERTICAL = ("leadInVertical", "lead_in_vertical_radius_mm", "Vertical lead-in radius", Mm, NonNegative, Some(Number(0.0)), Advanced);
    LEAD_OUT_DIFFERENT = ("leadOutDifferent", "lead_out_different", "Different lead out", None, ValueKind::Bool("Choose whether the lead out differs from the lead in."), Some(Bool(false)), Advanced);
    LEAD_OUT_RADIUS = ("leadOutRadius", "lead_out_radius_mm", "Lead-out radius", Mm, NonNegative, None, Advanced, visible_when = Some(LEAD_OUT_VISIBLE));
    LEAD_OUT_SWEEP = ("leadOutSweep", "lead_out_sweep_deg", "Lead-out sweep angle", Deg, Positive, Some(Number(90.0)), Advanced, visible_when = Some(LEAD_OUT_VISIBLE));
    LEAD_OUT_LINE = ("leadOutLine", "lead_out_line_mm", "Lead-out line length", Mm, NonNegative, Some(Number(0.0)), Advanced, visible_when = Some(LEAD_OUT_VISIBLE));
    LEAD_OUT_PERPENDICULAR = ("leadOutPerpendicular", "lead_out_perpendicular", "Perpendicular lead-out line", None, ValueKind::Bool("Choose whether the lead-out line is perpendicular."), Some(Bool(false)), Advanced, visible_when = Some(LEAD_OUT_VISIBLE));
    LEAD_OUT_VERTICAL = ("leadOutVertical", "lead_out_vertical_radius_mm", "Vertical lead-out radius", Mm, NonNegative, Some(Number(0.0)), Advanced, visible_when = Some(LEAD_OUT_VISIBLE));
}

settings! {
    Leads;
    LEAD_OVERLAP = ("leadOverlap", "lead_overlap_mm", "Finishing overlap", Mm, NonNegative, Some(Number(0.0)), Advanced);
}

pub const LEADS: &[&Setting] =
    &super::join_settings::<{ LEAD_GEOMETRY.len() + 1 }>(&[LEAD_GEOMETRY, &[&LEAD_OVERLAP]]);

const DEFINITIONS: &[&[&Setting]] = &[CATALOG_FIELDS, HOLE_GEOMETRY, HOLDING_TABS, LEADS, LEGACY];

/// Never drop a taper or start-count request when binding a saved job.
/// Both the native API and workbench use the cylindrical single-start cycle.
pub fn unsupported_thread_setting(key: &str) -> bool {
    matches!(
        key,
        "thread_starts"
            | "threadStarts"
            | "starts"
            | "start_count"
            | "startCount"
            | "thread_start_count"
            | "threadStartCount"
            | "thread_taper"
            | "threadTaper"
            | "thread_taper_deg"
            | "threadTaperDeg"
            | "taper"
            | "taper_deg"
            | "taperDeg"
    )
}

fn definitions() -> impl Iterator<Item = &'static Setting> {
    DEFINITIONS.iter().flat_map(|family| family.iter().copied())
}

pub fn by_client(key: &str) -> Option<&'static Setting> {
    definitions().find(|setting| setting.client == key)
}

pub fn mapped() -> impl Iterator<Item = &'static Setting> {
    definitions().filter(|setting| setting.maps)
}

pub fn display_unit(key: &str) -> Unit {
    by_client(key)
        .filter(|setting| setting.unit_display != Hidden)
        .or_else(|| {
            definitions()
                .find(|setting| setting.unit_display == ClientAndNative && setting.native == key)
        })
        .map_or(Unit::None, |setting| setting.unit)
}

/// A number and its linked measurement are alternate inputs to one field.
/// A draft keeps the pick until the part and the setup are available.
pub const LINKED_MEASUREMENTS: [(&Setting, &Setting); 2] =
    [(&STICKOUT, &REACH_POINT), (&TRACE_DEPTH, &TRACE_DEPTH_TO)];

/// Part references kept linked until the draft is prepared for planning.
/// Only the measurement picks also constrain the tool's required reach.
pub const PART_POINTS: &[&Setting] = &[
    &REACH_POINT,
    &TRACE_DEPTH_TO,
    &FINISH_START,
    &FINISH_END,
    &PREPARED_START,
];

pub const COMMON_CUT: &[&Setting] = &[&SPINDLE_RPM, &FEED, &STICKOUT, &REACH_POINT];
pub const REST_COMMON: &[&Setting] = &[
    &TOOL, &PLUNGE, &STEPOVER, &FLOOR_Z, &CLEARANCE, &HEIGHTS, &SLOPE_MIN, &SLOPE_MAX,
];
/// Rest settings every rest kind resolves, with the selection limits.
pub const REST_FIELDS: &[&Setting] = &[
    &REST_SOURCE,
    &REFERENCE_DIAMETER,
    &REFERENCE_CORNER_RADIUS,
    &REFERENCE_ALLOWANCE,
    &REST_TOLERANCE,
    &MIN_REST_VOLUME,
    &REST_OVERLAP,
    &STOCK_TO_LEAVE,
    &CONTAINMENT,
    &AVOID,
    &HEIGHT,
];

pub(super) const TOOL_PLUNGE: &[&Setting] = &[&TOOL, &PLUNGE];
pub const FINISH_LIMITS: &[&Setting] = &[
    &CONTAINMENT,
    &BOUNDARY,
    &AVOID,
    &HEIGHT,
    &SLOPE_MIN,
    &SLOPE_MAX,
];
pub(super) const DRILL_SCHEDULE: &[&Setting] = &[
    &CYCLE,
    &PECK,
    &PECK_REDUCTION,
    &MINIMUM_PECK,
    &FULL_RETRACT_EVERY,
    &BREAKTHROUGH_BAND,
    &BREAKTHROUGH_FEED,
];
pub(super) const DRILL_CYCLE: &[&Setting] =
    &super::join_settings::<{ DRILL_SCHEDULE.len() + 4 }>(&[
        &[&TOOL],
        DRILL_SCHEDULE,
        &[&CHIP_BREAK, &DWELL, &DEPTH_Z],
    ]);
pub(super) const BORE_CUT: &[&Setting] = &[
    &PLUNGE,
    &STEPDOWN,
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

// Adapter fields and legacy spellings outside the catalog and client mappings.
settings! {
    CONTOUR_FINISH_STEPDOWN_MODE = ("finishStepdownMode", "finish_stepdown_mode", "Finish stepdown mode", None, ValueKind::Text, None, Hidden);
    FULL_DEPTH_FINISH = ("full_depth_finish", "full_depth_finish", "Full depth finish", None, ValueKind::Bool("Choose whether to finish at full depth."), None, Hidden);
    ROUGHING_SPINDLE_RPM = ("roughing_spindle_rpm", "roughing_spindle_rpm", "Roughing spindle speed", Rpm, Positive, None, Hidden, family = SettingFamily::Feeds);
    SLOTTING_SPINDLE_RPM = ("slotting_spindle_rpm", "slotting_spindle_rpm", "Slotting spindle speed", Rpm, Positive, None, Hidden, family = SettingFamily::Feeds);
    SLOTTING_STEPDOWN = ("slotting_stepdown_mm", "slotting_stepdown_mm", "Slotting stepdown", Mm, Positive, None, Hidden);
    RAMP_CAPABLE = ("ramp_capable", "ramp_capable", "Tool supports ramping", None, ValueKind::Bool("Specify whether the tool supports ramping."), None, Hidden, family = SettingFamily::Feeds);
    SLOTTING_FEED = ("slotting_feed_mm_min", "slotting_feed_mm_min", "Slotting feed", MmPerMin, Positive, None, Hidden, family = SettingFamily::Feeds);
    PROFILE_ENTRY = ("profile_entry", "profile_entry", "Profile entry", None, ValueKind::Text, None, Hidden, compound = true, family = SettingFamily::Leads, widget = Some(Widget::ProfileStart));
    PROFILE_ENTRY_START = ("start_xy_mm", "start_xy_mm", "Profile start coordinates", Mm, ValueKind::ProfileStart, None, Hidden, family = SettingFamily::Leads, widget = Some(Widget::Point));
    TAB_WIDTH_MM = ("width_mm", "width_mm", "Tab width", Mm, Positive, None, Hidden, family = SettingFamily::Tabs);
    TAB_HEIGHT_MM = ("height_mm", "height_mm", "Tab height", Mm, Positive, None, Hidden, family = SettingFamily::Tabs);
    TAB_RISE = ("rise_per_mm", "rise_per_mm", "Tab ramp rise", None, NonNegative, None, Hidden, family = SettingFamily::Tabs);
    TAB_CORNER_CLEARANCE = ("corner_clearance_mm", "corner_clearance_mm", "Tab corner clearance", Mm, NonNegative, None, Hidden, family = SettingFamily::Tabs);
    TAB_ON_FINISHING = ("on_finishing", "on_finishing", "Tabs on finishing passes", None, ValueKind::Bool("Choose whether to keep tabs on finishing passes."), None, Hidden, family = SettingFamily::Tabs);
    CHAMFER_WIDTH_STEP = ("width_step_mm", "width_step_mm", "Chamfer pass width", Mm, Positive, None, Hidden);
    CHAMFER_MAX_PASS_WIDTH = ("max_pass_width_mm", "max_pass_width_mm", "Maximum chamfer pass width", Mm, Positive, None, Hidden);
    CHAMFER_LEAD_RADIUS = ("lead_radius_mm", "lead_radius_mm", "Chamfer lead radius", Mm, NonNegative, None, Hidden, family = SettingFamily::Leads);
    SELECTION = ("selection", "selection", "Geometry selection", None, ValueKind::Text, None, Hidden, compound = true, family = SettingFamily::Geometry, widget = Some(Widget::Geometry));
}

settings! {
    LEGACY_DWELL = ("dwell", "dwell", "Dwell", Seconds, NonNegative, None, Hidden, family = SettingFamily::Holes);
    HELIX_PITCH = ("helix_pitch_mm", "helix_pitch_mm", "Helix pitch", Mm, Positive, None, Hidden, family = SettingFamily::Holes);
    RETRACT_DISTANCE = ("retract_mm", "retract_mm", "Retract distance", Mm, Positive, None, Hidden, family = SettingFamily::Heights);
}

settings! {
    FLOOR_SKIN = ("floor_skin_mm", "floor_skin_mm", "Floor skin", Mm, NonNegative, None, Hidden, family = SettingFamily::Allowances);
    FINISH_OPERATION_KIND = ("operation_kind", "operation_kind", "Finishing operation kind", None, Choice(&["parallel", "scallop", "waterline"]), None, Hidden);
    SPLINE_STAY_DOWN = ("spline_stay_down", "spline_stay_down", "Spline stay-down linking", None, ValueKind::Bool("Spline stay-down linking must be true or false."), None, Hidden, family = SettingFamily::Links);
    MAX_CUSP_HEIGHT = ("max_cusp_height_mm", "max_cusp_height_mm", "Max cusp height", Mm, Positive, None, Hidden);
    SCALLOP_SEEDS = ("scallop_seeds", "scallop_seeds", "Scallop seed points", None, ValueKind::Text, None, Hidden, compound = true, widget = Some(Widget::Point));
    SCALLOP_SPIRAL = ("scallop_spiral", "scallop_spiral", "Scallop spiral", None, ValueKind::Bool("Scallop spiral must be true or false."), None, Hidden);
}
