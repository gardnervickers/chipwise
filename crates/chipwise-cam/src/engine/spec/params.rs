//! Typed native keys and JSON decoding for planner inputs.

use std::marker::PhantomData;

use serde_json::{Map, Value};

use super::{Setting, settings};
use crate::engine::setting_reads::SettingMap;

/// Something settings are read from by native key: a JSON object, or one
/// of a planned operation's setting maps, which records the read.
pub trait SettingSource<'a>: Copy {
    fn setting(self, key: &str) -> Option<&'a Value>;
}

impl<'a> SettingSource<'a> for &'a Value {
    fn setting(self, key: &str) -> Option<&'a Value> {
        self.get(key)
    }
}

impl<'a> SettingSource<'a> for &'a Map<String, Value> {
    fn setting(self, key: &str) -> Option<&'a Value> {
        self.get(key)
    }
}

impl<'a> SettingSource<'a> for SettingMap<'a> {
    fn setting(self, key: &str) -> Option<&'a Value> {
        self.get(key)
    }
}

impl<'a> SettingSource<'a> for &SettingMap<'a> {
    fn setting(self, key: &str) -> Option<&'a Value> {
        self.get(key)
    }
}

/// A planner input backed by setting metadata. Adapters choose which source
/// to read and supply their own domain validation and error messages.
pub struct Param<T: ?Sized> {
    setting: &'static Setting,
    value: PhantomData<fn(&T)>,
}

impl<T: ?Sized> Param<T> {
    const fn new(setting: &'static Setting) -> Self {
        Self {
            setting,
            value: PhantomData,
        }
    }

    pub const fn key(&self) -> &'static str {
        self.setting.native
    }

    pub const fn label(&self) -> &'static str {
        self.setting.label
    }

    pub const fn default_number(&self) -> Option<f64> {
        match self.setting.default {
            Some(super::DefaultValue::Number(number)) => Some(number),
            _ => None,
        }
    }

    pub fn get<'a>(&self, object: impl SettingSource<'a>) -> Option<&'a Value> {
        object.setting(self.key())
    }

    /// For adapters that also accept the client spelling in saved overrides.
    pub fn get_client<'a>(&self, object: impl SettingSource<'a>) -> Option<&'a Value> {
        object.setting(self.setting.client)
    }

    pub fn get_resolved<'a>(&self, params: impl SettingSource<'a>) -> Option<&'a Value> {
        self.get(params)?.get("value")
    }
}

impl Param<f64> {
    pub fn decode(&self, value: Option<&Value>) -> Option<f64> {
        self.first_number([value])
    }

    /// Skip absent or non-numeric sources, then check the selected number.
    pub fn first_number<'a>(
        &self,
        sources: impl IntoIterator<Item = Option<&'a Value>>,
    ) -> Option<f64> {
        sources
            .into_iter()
            .flatten()
            .find_map(Value::as_f64)
            .filter(|value| value.is_finite())
    }
}

/// The user's ramp angle in degrees, or `None` for the strategy's default.
/// Strategies keep their own defaults; they never derive the angle.
pub fn ramp_angle_deg(value: Option<&Value>) -> Result<Option<f64>, String> {
    match value.filter(|value| !value.is_null()) {
        None => Ok(None),
        Some(value) => RAMP_ANGLE
            .decode(Some(value))
            .filter(|deg| *deg > 0.0 && *deg < 90.0)
            .map(Some)
            .ok_or_else(|| "Ramp angle must be greater than 0 and less than 90 degrees.".into()),
    }
}

impl Param<str> {
    pub fn decode<'a>(&self, value: Option<&'a Value>) -> Option<&'a str> {
        value?.as_str()
    }
}

impl Param<bool> {
    pub fn decode(&self, value: Option<&Value>) -> Option<bool> {
        value?.as_bool()
    }
}

pub const FEED: Param<f64> = Param::new(&settings::FEED);
pub const PLUNGE: Param<f64> = Param::new(&settings::PLUNGE);
/// User-specified ramp feed. The strategy chooses the unpinned rate.
pub const RAMP: Param<f64> = Param::new(&settings::RAMP);
pub(crate) const FINISH_ENTRY_RAMP_DEG: f64 = super::super::next_surface::FINISH_ENTRY_RAMP_DEG;
pub const ALLOW_FINISH_RAMPS: Param<bool> = Param::new(&settings::ALLOW_FINISH_RAMPS);
pub const FINISH_LEADS: Param<str> = Param::new(&settings::FINISH_LEADS);
pub const FINISH_START: Param<Value> = Param::new(&settings::FINISH_START);
pub const FINISH_END: Param<Value> = Param::new(&settings::FINISH_END);
pub const WHEN_BLOCKED: Param<str> = Param::new(&settings::WHEN_BLOCKED);
pub const STAY_DOWN: Param<f64> = Param::new(&settings::STAY_DOWN);
pub const NO_ENGAGEMENT_FEED: Param<f64> = Param::new(&settings::NO_ENGAGEMENT_FEED);
pub const RAMP_ANGLE: Param<f64> = Param::new(&settings::RAMP_ANGLE);
pub const SPINDLE_RPM: Param<f64> = Param::new(&settings::SPINDLE_RPM);
pub const FLOOR_Z: Param<f64> = Param::new(&settings::FLOOR_Z);
pub const CLEARANCE: Param<f64> = Param::new(&settings::CLEARANCE);
pub const MULTIPLE_DEPTHS: Param<bool> = Param::new(&settings::MULTIPLE_DEPTHS);
pub const ROUGHING_PASSES: Param<bool> = Param::new(&settings::ROUGHING_PASSES);
pub const FINISH_PASSES_ENABLED: Param<bool> = Param::new(&settings::FINISH_PASSES_ENABLED);
pub const FACE_SKIM_ENABLED: Param<bool> = Param::new(&settings::FACE_SKIM_ENABLED);

/// A checkbox is authoritative once authored. Legacy explicit options still
/// carry intent; defaults and tool recipes do not enable a mode.
fn optional_mode<'a>(
    mode: Param<bool>,
    source: impl SettingSource<'a>,
    inferred: impl FnOnce() -> bool,
) -> Result<bool, String> {
    match mode.get(source).or_else(|| mode.get_client(source)) {
        None => Ok(inferred()),
        Some(Value::Null) => Ok(false),
        Some(value) => mode
            .decode(Some(value))
            .ok_or_else(|| format!("{} must be on or off.", mode.label())),
    }
}

pub(crate) fn roughing_passes<'a>(source: impl SettingSource<'a>) -> Result<bool, String> {
    optional_mode(ROUGHING_PASSES, source, || {
        [&ROUGHING_STEPOVER, &ROUGHING_STEPDOWN, &ROUGHING_FEED]
            .iter()
            .any(|field| {
                field
                    .get(source)
                    .or_else(|| field.get_client(source))
                    .is_some_and(|v| !v.is_null())
            })
    })
}

fn explicit_increment<'a>(field: &Param<f64>, source: impl SettingSource<'a>) -> bool {
    field
        .get(source)
        .or_else(|| field.get_client(source))
        .is_some_and(|value| !value.is_null() && field.decode(Some(value)) != Some(0.0))
}

pub(crate) fn finish_passes<'a>(source: impl SettingSource<'a>) -> Result<bool, String> {
    optional_mode(FINISH_PASSES_ENABLED, source, || {
        explicit_increment(&FINISH_PASSES, source)
    })
}

pub(crate) fn face_skim<'a>(source: impl SettingSource<'a>) -> Result<bool, String> {
    optional_mode(FACE_SKIM_ENABLED, source, || {
        explicit_increment(&FACE_SKIM, source)
    })
}

/// Waterline already allowed a pinned shape before offering an explicit
/// mode. Only those operations have a shape with meaning on its own.
pub(crate) fn finish_lead_default(kind: super::OpKind, shape_set: bool) -> &'static str {
    if kind == super::OpKind::WaterlineFinish && shape_set {
        "custom"
    } else {
        "auto"
    }
}

/// Enable geometric depth levels explicitly. A stored stepdown can survive
/// toggling the mode, but is read only when depth levels are active.
pub(crate) fn multiple_depths(value: Option<&Value>) -> Result<bool, String> {
    match value.filter(|value| !value.is_null()) {
        None => Ok(false),
        Some(value) => MULTIPLE_DEPTHS
            .decode(Some(value))
            .ok_or_else(|| "Choose whether to cut at multiple depths.".into()),
    }
}

pub const STEPDOWN: Param<f64> = Param::new(&settings::STEPDOWN);
pub const STEPOVER: Param<f64> = Param::new(&settings::STEPOVER);
pub const PATTERN: Param<str> = Param::new(&settings::PATTERN);
pub const LINKING: Param<str> = Param::new(&settings::LINKING);
pub const LINK_ORDER: Param<str> = Param::new(&settings::LINK_ORDER);
pub const CUT_DIRECTION: Param<str> = Param::new(&settings::CUT_DIRECTION);
pub const CONTOUR_BOTH_WAYS: Param<bool> = Param::new(&settings::CONTOUR_BOTH_WAYS);
pub const PASS_ANGLE: Param<f64> = Param::new(&settings::PASS_ANGLE);
pub const CROSSOVER: Param<f64> = Param::new(&settings::CROSSOVER);
pub const CROSSOVER_SLOPE: Param<f64> = Param::new(&settings::CROSSOVER_SLOPE);
pub const SLOPE_OVERLAP: Param<f64> = Param::new(&settings::SLOPE_OVERLAP);

pub const BREAKTHROUGH: Param<f64> = Param::new(&settings::BREAKTHROUGH);
pub const LEAVE_FLOORS: Param<f64> = Param::new(&settings::LEAVE_FLOORS);
pub const STARTING_STOCK: Param<f64> = Param::new(&settings::STARTING_STOCK);
pub const LEAVE_ROOF: Param<f64> = Param::new(&settings::LEAVE_ROOF);
pub const LEAVE_WALLS: Param<f64> = Param::new(&settings::LEAVE_WALLS);
pub const LEAVE: Param<f64> = Param::new(&settings::LEAVE);
pub const COMPENSATION: Param<str> = Param::new(&settings::COMPENSATION);
pub const CONTAINMENT: Param<Value> = Param::new(&settings::CONTAINMENT);
pub const SIDE: Param<str> = Param::new(&settings::SIDE);
pub const SPRING_PASSES: Param<f64> = Param::new(&settings::SPRING_PASSES);
pub const FINISH_PASSES: Param<f64> = Param::new(&settings::FINISH_PASSES);
pub const FINISH_STEPDOWN_MODE: Param<str> = Param::new(&settings::CONTOUR_FINISH_STEPDOWN_MODE);
pub const FINISH_STEPOVER: Param<f64> = Param::new(&settings::FINISH_STEPOVER);
pub const ROUGHING_SPINDLE_RPM: Param<f64> = Param::new(&settings::ROUGHING_SPINDLE_RPM);
pub const ROUGHING_FEED: Param<f64> = Param::new(&settings::ROUGHING_FEED);
pub const ROUGHING_STEPDOWN: Param<f64> = Param::new(&settings::ROUGHING_STEPDOWN);
pub const ROUGHING_STEPOVER: Param<f64> = Param::new(&settings::ROUGHING_STEPOVER);
pub const SLOTTING_SPINDLE_RPM: Param<f64> = Param::new(&settings::SLOTTING_SPINDLE_RPM);
pub const SLOTTING_STEPDOWN: Param<f64> = Param::new(&settings::SLOTTING_STEPDOWN);
pub const RAMP_CAPABLE: Param<bool> = Param::new(&settings::RAMP_CAPABLE);
pub const SLOTTING_FEED: Param<f64> = Param::new(&settings::SLOTTING_FEED);

pub const LEAD_IN_RADIUS: Param<f64> = Param::new(&settings::LEAD_IN_RADIUS);
pub const LEAD_IN_SWEEP: Param<f64> = Param::new(&settings::LEAD_IN_SWEEP);
pub const LEAD_IN_LINE: Param<f64> = Param::new(&settings::LEAD_IN_LINE);
pub const LEAD_IN_PERPENDICULAR: Param<bool> = Param::new(&settings::LEAD_IN_PERPENDICULAR);
pub const LEAD_IN_VERTICAL: Param<f64> = Param::new(&settings::LEAD_IN_VERTICAL);
pub const LEAD_OUT_DIFFERENT: Param<bool> = Param::new(&settings::LEAD_OUT_DIFFERENT);
pub const LEAD_OUT_RADIUS: Param<f64> = Param::new(&settings::LEAD_OUT_RADIUS);
pub const LEAD_OUT_SWEEP: Param<f64> = Param::new(&settings::LEAD_OUT_SWEEP);
pub const LEAD_OUT_LINE: Param<f64> = Param::new(&settings::LEAD_OUT_LINE);
pub const LEAD_OUT_PERPENDICULAR: Param<bool> = Param::new(&settings::LEAD_OUT_PERPENDICULAR);
pub const LEAD_OUT_VERTICAL: Param<f64> = Param::new(&settings::LEAD_OUT_VERTICAL);
pub const LEAD_OVERLAP: Param<f64> = Param::new(&settings::LEAD_OVERLAP);
pub const START_POINT: Param<Value> = Param::new(&settings::START_POINT);
pub const STOCK_EXIT: Param<f64> = Param::new(&settings::STOCK_EXIT);
pub const TANGENT_EXTENSION: Param<f64> = Param::new(&settings::TANGENT_EXTENSION);
pub const TANGENT_END_DIFFERENT: Param<bool> = Param::new(&settings::TANGENT_END_DIFFERENT);
pub const TANGENT_END_EXTENSION: Param<f64> = Param::new(&settings::TANGENT_END_EXTENSION);
pub const PROFILE_ENTRY: Param<Value> = Param::new(&settings::PROFILE_ENTRY);
pub const PROFILE_ENTRY_START: Param<Value> = Param::new(&settings::PROFILE_ENTRY_START);

pub const TABS: Param<bool> = Param::new(&settings::TABS);
pub const TAB_PLANE: Param<str> = Param::new(&settings::TAB_PLANE);

/// A holding-tab request changes the default profile bottom. Explicit
/// depth, stock allowance and fixture limits are still applied separately.
pub(crate) fn tab_plane(value: &Value) -> Result<Option<crate::intent::TabPlane>, &'static str> {
    use crate::intent::TabPlane;
    if !value.is_object() {
        return Ok(None);
    }
    match TAB_PLANE.get(value) {
        None => Ok(Some(TabPlane::StockBottom)),
        Some(v) if v == "bottom" => Ok(Some(TabPlane::StockBottom)),
        Some(v) if v == "center" => Ok(Some(TabPlane::StockCenter)),
        Some(_) => Err("Choose Stock bottom or Stock center for the tab plane."),
    }
}

pub const TAB_COUNT: Param<f64> = Param::new(&settings::TAB_COUNT);
pub const TAB_PLACEMENT: Param<str> = Param::new(&settings::TAB_PLACEMENT);
pub const TAB_SPACING: Param<f64> = Param::new(&settings::TAB_SPACING);
pub const TAB_POSITIONS: Param<Value> = Param::new(&settings::TAB_POSITIONS);
pub const TAB_WIDTH: Param<f64> = Param::new(&settings::TAB_WIDTH);
pub const TAB_HEIGHT: Param<f64> = Param::new(&settings::TAB_HEIGHT);
pub const TAB_WIDTH_MM: Param<f64> = Param::new(&settings::TAB_WIDTH_MM);
pub const TAB_HEIGHT_MM: Param<f64> = Param::new(&settings::TAB_HEIGHT_MM);
pub const TAB_SHAPE: Param<str> = Param::new(&settings::TAB_SHAPE);
pub const TAB_RISE: Param<f64> = Param::new(&settings::TAB_RISE);
pub const TAB_CORNER_CLEARANCE: Param<f64> = Param::new(&settings::TAB_CORNER_CLEARANCE);
pub const TAB_ON_FINISHING: Param<bool> = Param::new(&settings::TAB_ON_FINISHING);

pub const CHAMFER_WIDTH: Param<f64> = Param::new(&settings::CHAMFER_WIDTH);
pub const PASSES: Param<f64> = Param::new(&settings::PASSES);
pub const CHAMFER_WIDTH_STEP: Param<f64> = Param::new(&settings::CHAMFER_WIDTH_STEP);
pub const CHAMFER_MAX_PASS_WIDTH: Param<f64> = Param::new(&settings::CHAMFER_MAX_PASS_WIDTH);
pub const STOCK_TO_LEAVE: Param<f64> = Param::new(&settings::STOCK_TO_LEAVE);
pub const CHAMFER_LEAD_RADIUS: Param<f64> = Param::new(&settings::CHAMFER_LEAD_RADIUS);
pub const SELECTION: Param<Value> = Param::new(&settings::SELECTION);

impl Param<usize> {
    /// Decode a JSON unsigned integer that fits in a native pass count.
    pub fn decode(&self, value: Option<&Value>) -> Option<usize> {
        usize::try_from(value?.as_u64()?).ok()
    }
}

pub const SLOT_GUIDE_MODE: Param<str> = Param::new(&settings::SLOT_GUIDE_MODE);
pub const SLOT_WIDTH: Param<f64> = Param::new(&settings::SLOT_WIDTH);
pub const SLOT_START_END: Param<str> = Param::new(&settings::SLOT_START_END);
pub const SLOT_FINISH_END: Param<str> = Param::new(&settings::SLOT_FINISH_END);
pub const TANGENTIAL_EXTENSION: Param<f64> = Param::new(&settings::TANGENTIAL_EXTENSION);
pub const CHIP_CLEARANCE: Param<bool> = Param::new(&settings::CHIP_CLEARANCE);
pub const DWELL: Param<f64> = Param::new(&settings::DWELL);
pub const LEGACY_DWELL: Param<f64> = Param::new(&settings::LEGACY_DWELL);
pub const PECK: Param<f64> = Param::new(&settings::PECK);
pub const PECK_REDUCTION: Param<f64> = Param::new(&settings::PECK_REDUCTION);
pub const MINIMUM_PECK: Param<f64> = Param::new(&settings::MINIMUM_PECK);
pub const FULL_RETRACT_EVERY: Param<usize> = Param::new(&settings::FULL_RETRACT_EVERY);
pub const BREAKTHROUGH_BAND: Param<f64> = Param::new(&settings::BREAKTHROUGH_BAND);
pub const BREAKTHROUGH_FEED: Param<f64> = Param::new(&settings::BREAKTHROUGH_FEED);
pub const CHIP_BREAK: Param<f64> = Param::new(&settings::CHIP_BREAK);
pub const CYCLE: Param<str> = Param::new(&settings::CYCLE);
pub const HELIX_PITCH: Param<f64> = Param::new(&settings::HELIX_PITCH);
pub const SPOT_DIAMETER: Param<f64> = Param::new(&settings::SPOT_DIAMETER);
pub const TAP_LEAD: Param<f64> = Param::new(&settings::TAP_LEAD);
pub const BORE_FINISH_ALLOWANCE: Param<f64> = Param::new(&settings::BORE_FINISH_ALLOWANCE);
pub const RETRACT_DISTANCE: Param<f64> = Param::new(&settings::RETRACT_DISTANCE);
pub const TAP_MODE: Param<str> = Param::new(&settings::TAP_MODE);
pub const RADIAL_PASSES: Param<usize> = Param::new(&settings::RADIAL_PASSES);
pub const THREAD_SPRING_PASSES: Param<usize> = Param::new(&settings::SPRING_PASSES);
pub const THREAD_DIRECTION: Param<str> = Param::new(&settings::THREAD_DIRECTION);
pub const THREAD_HAND: Param<str> = Param::new(&settings::THREAD_HAND);
pub const PITCH: Param<f64> = Param::new(&settings::PITCH);
pub const DEPTH_Z: Param<f64> = Param::new(&settings::DEPTH_Z);
pub const PILOT_DIAMETER: Param<f64> = Param::new(&settings::PILOT_DIAMETER);

pub const TRACE_DEPTH_FROM: Param<str> = Param::new(&settings::TRACE_DEPTH_FROM);
pub const TRACE_DEPTH: Param<f64> = Param::new(&settings::TRACE_DEPTH);
pub const TRACE_DEPTH_TO: Param<Value> = Param::new(&settings::TRACE_DEPTH_TO);
pub const ROTARY_EXTENT: Param<str> = Param::new(&settings::ROTARY_EXTENT);
pub const SECTOR_START: Param<f64> = Param::new(&settings::SECTOR_START);
pub const SECTOR_END: Param<f64> = Param::new(&settings::SECTOR_END);
pub const SECTOR_SENSE: Param<str> = Param::new(&settings::SECTOR_SENSE);
pub const ROTARY_LAYOUT: Param<str> = Param::new(&settings::ROTARY_LAYOUT);
pub const CONTACT_OFFSET: Param<f64> = Param::new(&settings::CONTACT_OFFSET);
pub const BAND_START_FROM: Param<str> = Param::new(&settings::BAND_START_FROM);
pub const BAND_END_FROM: Param<str> = Param::new(&settings::BAND_END_FROM);
pub const BAND_START: Param<f64> = Param::new(&settings::BAND_START);
pub const BAND_END: Param<f64> = Param::new(&settings::BAND_END);
pub const FACE_SKIM: Param<f64> = Param::new(&settings::FACE_SKIM);
pub const FACE_SKIM_FEED: Param<f64> = Param::new(&settings::FACE_SKIM_FEED);
pub const FACE_RUN_PAST: Param<f64> = Param::new(&settings::FACE_RUN_PAST);
pub const FACE_OVERLAP: Param<f64> = Param::new(&settings::FACE_OVERLAP);
pub const BOUNDARY_CLEANUP: Param<bool> = Param::new(&settings::BOUNDARY_CLEANUP);
pub const FLOOR_OPENINGS: Param<str> = Param::new(&settings::FLOOR_OPENINGS);
pub const MACHINE_OVER_OPENINGS: Param<bool> = Param::new(&settings::MACHINE_OVER_OPENINGS);
pub const CUT_OVER_HOLES: Param<f64> = Param::new(&settings::CUT_OVER_HOLES);
pub const FLOOR_ENTRY: Param<str> = Param::new(&settings::FLOOR_ENTRY);
pub const FLOOR_SKIN: Param<f64> = Param::new(&settings::FLOOR_SKIN);

pub const FINISH_OPERATION_KIND: Param<str> = Param::new(&settings::FINISH_OPERATION_KIND);
pub const SPLINE_STAY_DOWN: Param<bool> = Param::new(&settings::SPLINE_STAY_DOWN);
pub const SCALLOP_HEIGHT: Param<f64> = Param::new(&settings::SCALLOP_HEIGHT);
pub const MAX_CUSP_HEIGHT: Param<f64> = Param::new(&settings::MAX_CUSP_HEIGHT);
pub const SCALLOP_SEEDS: Param<Value> = Param::new(&settings::SCALLOP_SEEDS);
pub const SCALLOP_SPIRAL: Param<bool> = Param::new(&settings::SCALLOP_SPIRAL);
pub const BOUNDARY: Param<Value> = Param::new(&settings::BOUNDARY);
pub const AVOID: Param<Value> = Param::new(&settings::AVOID);
pub const HEIGHT: Param<Value> = Param::new(&settings::HEIGHT);
pub const SLOPE_MIN: Param<f64> = Param::new(&settings::SLOPE_MIN);
pub const SLOPE_MAX: Param<f64> = Param::new(&settings::SLOPE_MAX);

pub const FLOOR_OFFSET: Param<f64> = Param::new(&settings::FLOOR_OFFSET);
pub const MAX_SEGMENT: Param<f64> = Param::new(&settings::MAX_SEGMENT);
pub const MAX_FANNING: Param<f64> = Param::new(&settings::MAX_FANNING);
pub const MAX_TILT: Param<f64> = Param::new(&settings::MAX_TILT);
pub const NEAR_RULED_TOLERANCE: Param<f64> = Param::new(&settings::NEAR_RULED_TOLERANCE);

pub const REST_SOURCE: Param<str> = Param::new(&settings::REST_SOURCE);
pub const REFERENCE_DIAMETER: Param<f64> = Param::new(&settings::REFERENCE_DIAMETER);
pub const REFERENCE_CORNER_RADIUS: Param<f64> = Param::new(&settings::REFERENCE_CORNER_RADIUS);
pub const REFERENCE_ALLOWANCE: Param<f64> = Param::new(&settings::REFERENCE_ALLOWANCE);
pub const REST_TOLERANCE: Param<f64> = Param::new(&settings::REST_TOLERANCE);
pub const MIN_REST_VOLUME: Param<f64> = Param::new(&settings::MIN_REST_VOLUME);
pub const REST_OVERLAP: Param<f64> = Param::new(&settings::REST_OVERLAP);
pub const FINISH_STRATEGY: Param<str> = Param::new(&settings::FINISH_STRATEGY);
pub const REST_SLOPE: Param<f64> = Param::new(&settings::REST_SLOPE);
pub const OFFSET_PASSES: Param<usize> = Param::new(&settings::OFFSET_PASSES);

pub const ENGAGEMENT: Param<f64> = Param::new(&settings::ENGAGEMENT);
pub const STICKOUT: Param<f64> = Param::new(&settings::STICKOUT);
pub const REACH_POINT: Param<Value> = Param::new(&settings::REACH_POINT);
