use crate::cutting::CutKind;

/// Cutting calculation and automatic tool selection for a registry strategy.
#[derive(Clone, Copy)]
pub(crate) struct CuttingSpec {
    pub model: CutModel,
    /// Automatic candidates in the flat tool catalog's spelling. The model
    /// decides whether to use list order or compare candidates across shapes.
    pub tool_preferences: &'static [&'static str],
}

impl CuttingSpec {
    const fn new(model: CutModel, tool_preferences: &'static [&'static str]) -> Self {
        Self {
            model,
            tool_preferences,
        }
    }

    pub(super) const UNSUPPORTED: Self = Self::new(CutModel::Unsupported, &[]);

    pub(crate) fn for_operation(kind: super::OpKind) -> Self {
        kind.spec().cutting
    }

    /// Types a user can assign before checking a particular target, tool
    /// diameter or mount. Automatic choice keeps its own preference order.
    pub(crate) fn selectable_types(self, hole_process: Option<&str>) -> &'static [&'static str] {
        match (self.model, hole_process) {
            (CutModel::Holes, Some(super::targets::DRILL_METHOD)) => DRILLING.tool_preferences,
            (CutModel::Holes, Some("bore")) => BORE.tool_preferences,
            (CutModel::Surface(_), _) => PROFILE_MILLS,
            _ => self.tool_preferences,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum CutModel {
    Unsupported,
    Fixed(CutKind),
    Facing,
    Roughing,
    Smallest(CutKind),
    Slot,
    FlatFinish,
    OutsideProfile,
    Surface(CutKind),
    RestFinish,
    Holes,
    Drilling,
    Reaming,
    Bore,
    Spot,
    Chamfer,
    Tapping,
    ThreadMill,
    /// Contour cut data for a mill, chamfer cut data for a chamfer mill.
    Trace,
}

const END_MILL: &[&str] = &["end_mill"];
const FLAT_MILLS: &[&str] = &["end_mill", "bull_mill"];
const PROFILE_MILLS: &[&str] = &["end_mill", "bull_mill", "ball_mill"];
const SURFACE_MILLS: &[&str] = &["ball_mill", "bull_mill"];

pub(super) const FACING: CuttingSpec =
    CuttingSpec::new(CutModel::Facing, &["face_mill", "end_mill"]);
pub(super) const ROUGHING: CuttingSpec = CuttingSpec::new(CutModel::Roughing, END_MILL);
pub(super) const PARALLEL: CuttingSpec =
    CuttingSpec::new(CutModel::Surface(CutKind::Parallel), SURFACE_MILLS);
// Same ball-cut recipe and tip search as Parallel. The pattern is fixed.
pub(super) const GUIDED: CuttingSpec =
    CuttingSpec::new(CutModel::Fixed(CutKind::Parallel), &["ball_mill"]);
pub(super) const WATERLINE: CuttingSpec =
    CuttingSpec::new(CutModel::Surface(CutKind::Waterline), SURFACE_MILLS);
pub(super) const SWARF: CuttingSpec =
    CuttingSpec::new(CutModel::Fixed(CutKind::Swarf), PROFILE_MILLS);
pub(super) const SCALLOP: CuttingSpec =
    CuttingSpec::new(CutModel::Surface(CutKind::Scallop), SURFACE_MILLS);
pub(super) const FLAT: CuttingSpec = CuttingSpec::new(CutModel::FlatFinish, FLAT_MILLS);
pub(super) const PROFILE: CuttingSpec = CuttingSpec::new(CutModel::OutsideProfile, FLAT_MILLS);
pub(super) const SPOT: CuttingSpec = CuttingSpec::new(CutModel::Spot, &["spot_drill"]);
pub(super) const TAP: CuttingSpec = CuttingSpec::new(CutModel::Tapping, &["tap"]);
pub(super) const DRILLING: CuttingSpec = CuttingSpec::new(CutModel::Drilling, &["drill"]);
pub(super) const REAMING: CuttingSpec = CuttingSpec::new(CutModel::Reaming, &["reamer"]);
pub(super) const HOLES: CuttingSpec = CuttingSpec::new(CutModel::Holes, &["drill", "end_mill"]);
pub(super) const COUNTERBORE: CuttingSpec = CuttingSpec::new(CutModel::Bore, END_MILL);
pub(super) const GROOVE: CuttingSpec =
    CuttingSpec::new(CutModel::Fixed(CutKind::Slot), &["slot_mill"]);
pub(super) const SLOT: CuttingSpec = CuttingSpec::new(CutModel::Slot, END_MILL);
pub(super) const THREAD: CuttingSpec = CuttingSpec::new(CutModel::ThreadMill, &["thread_mill"]);
pub(super) const CHAMFER: CuttingSpec =
    CuttingSpec::new(CutModel::Chamfer, &["chamfer_mill", "spot_drill", "drill"]);
pub(super) const REST: CuttingSpec = CuttingSpec::new(
    CutModel::RestFinish,
    &["ball_mill", "bull_mill", "end_mill"],
);
pub(super) const REST_ROUGH: CuttingSpec =
    CuttingSpec::new(CutModel::Smallest(CutKind::Roughing), PROFILE_MILLS);
pub(super) const PENCIL: CuttingSpec =
    CuttingSpec::new(CutModel::Smallest(CutKind::Parallel), &["ball_mill"]);
/// Planar and wrapped traces use the wall-finishing profile for flat and
/// bull mills. A chamfer mill takes the separate chamfer profile.
pub(super) const TRACE: CuttingSpec =
    CuttingSpec::new(CutModel::Trace, &["end_mill", "bull_mill", "chamfer_mill"]);
pub(super) const ROTARY_ROUGH: CuttingSpec =
    CuttingSpec::new(CutModel::Fixed(CutKind::Roughing), FLAT_MILLS);
/// Rotary finishing takes any milling cutter: the contact engine drops the
/// real profile, so a flat or bull mill finishes a round as well as a ball
/// does, with far fewer rows. A ball or bull mill is still the first choice.
pub(super) const ROTARY_FINISH: CuttingSpec = CuttingSpec::new(
    CutModel::Fixed(CutKind::Parallel),
    &["ball_mill", "bull_mill", "end_mill"],
);
pub(super) const WRAPPED_POCKET: CuttingSpec =
    CuttingSpec::new(CutModel::Fixed(CutKind::Roughing), FLAT_MILLS);
pub(super) const BORE: CuttingSpec = CuttingSpec::new(CutModel::Bore, END_MILL);
