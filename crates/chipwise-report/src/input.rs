//! Wire types and compatibility rules for the CAM server's JSON snapshots.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ReportInput {
    pub job: Job,
    pub post: Option<PostResult>,
    pub skipped_setups: BTreeMap<String, String>,
    pub verify: Option<Verification>,
    pub tools: Library<Tool>,
    pub machines: Library<Machine>,
    pub materials: Library<Material>,
    pub programs: BTreeMap<String, String>,
    pub generated_at: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(untagged)]
pub enum Library<T> {
    List(Vec<T>),
    Map(BTreeMap<String, T>),
    #[default]
    Empty,
}

impl<T> Library<T> {
    pub(crate) fn find(&self, id: &str, key: impl Fn(&T) -> &str) -> Option<&T> {
        if id.is_empty() {
            return None;
        }
        match self {
            Self::List(items) => items.iter().find(|item| key(item) == id),
            Self::Map(items) => items
                .get(id)
                .or_else(|| items.values().find(|item| key(item) == id)),
            Self::Empty => None,
        }
    }

    pub(crate) fn values(&self) -> Box<dyn Iterator<Item = &T> + '_> {
        match self {
            Self::List(items) => Box::new(items.iter()),
            Self::Map(items) => Box::new(items.values()),
            Self::Empty => Box::new(std::iter::empty()),
        }
    }
}

fn identifier<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    Ok(match Value::deserialize(deserializer)? {
        Value::String(value) => value,
        Value::Number(value) => value.to_string(),
        _ => String::new(),
    })
}

fn null_to_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

/// A typed field that reads as absent when it does not parse, so one odd
/// value never loses the rest of the snapshot.
fn lenient<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    Ok(serde_json::from_value(Value::deserialize(deserializer)?).ok())
}

pub(crate) fn tool_number(id: &str) -> Option<u32> {
    id.strip_prefix(['T', 't']).unwrap_or(id).parse().ok()
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Job {
    pub rev: Option<u64>,
    pub planning: Option<bool>,
    pub plan_revision: Option<u64>,
    pub program_empty: bool,
    pub verification: VerificationStatus,
    pub file: PartFile,
    pub settings: Settings,
    pub fixtures: Fixtures,
    pub readiness: Readiness,
    pub setups: Vec<Setup>,
    pub features: Vec<Feature>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct VerificationStatus {
    pub current: Option<bool>,
    pub error: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct PartFile {
    pub name: String,
    pub sha256: String,
    pub size: Option<[f64; 3]>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub material: Selection<Material>,
    pub machine: Selection<Machine>,
    pub post: Selection<PostSettings>,
    pub coolant: String,
    pub wcs: String,
    pub origin: Origin,
    pub stock: Stock,
}

#[derive(Debug, Default, Deserialize)]
#[serde(untagged)]
pub enum Selection<T> {
    Id(String),
    Details(T),
    #[default]
    Empty,
}

impl<T> Selection<T> {
    pub(crate) fn details(&self) -> Option<&T> {
        if let Self::Details(details) = self {
            Some(details)
        } else {
            None
        }
    }
    pub(crate) fn id<'a>(&'a self, key: impl FnOnce(&'a T) -> &'a str) -> &'a str {
        match self {
            Self::Id(id) => id,
            Self::Details(details) => key(details),
            Self::Empty => "",
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Machine {
    #[serde(alias = "profileId")]
    pub id: String,
    pub name: String,
    pub power_kw: Option<f64>,
    pub rpm_min: Option<f64>,
    pub rpm_max: Option<f64>,
    #[serde(alias = "toolChangeSeconds")]
    pub tool_change_time: Option<f64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Material {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PostSettings {
    pub id: String,
    pub name: String,
    pub ext: String,
    pub split: String,
    pub program_number: String,
    pub file_name: String,
    pub options: Value,
}

impl Job {
    /// Build the §8 POST body from settings. The caller controls whether to post.
    pub fn post_request(&self) -> Value {
        let selected = &self.settings.post;
        let mut request = serde_json::Map::new();
        let id = selected.id(|post| &post.id);
        if !id.is_empty() {
            request.insert("post".into(), id.into());
        }
        if let Some(post) = selected.details() {
            for (key, value) in [
                ("programNumber", &post.program_number),
                ("fileName", &post.file_name),
                ("split", &post.split),
            ] {
                if !value.is_empty() {
                    request.insert(key.into(), value.as_str().into());
                }
            }
            if !post.options.is_null() {
                request.insert("options".into(), post.options.clone());
            }
        }
        Value::Object(request)
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Origin {
    pub reference: String,
    #[serde(deserialize_with = "null_to_default")]
    pub x: String,
    #[serde(deserialize_with = "null_to_default")]
    pub y: String,
    #[serde(deserialize_with = "null_to_default")]
    pub z: String,
    pub custom: Option<[f64; 3]>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Stock {
    pub mode: String,
    pub size: Option<[f64; 3]>,
    pub diameter: Option<f64>,
    pub height: Option<f64>,
    pub sides: Option<f64>,
    pub top: Option<f64>,
    pub bottom: Option<f64>,
    pub per_side: SideOffsets,
    pub blank: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct SideOffsets {
    #[serde(alias = "xMin")]
    pub left: Option<f64>,
    #[serde(alias = "xMax")]
    pub right: Option<f64>,
    #[serde(alias = "yMin")]
    pub front: Option<f64>,
    #[serde(alias = "yMax")]
    pub back: Option<f64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Fixtures {
    pub vise: Option<Vise>,
    pub items: Vec<Fixture>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Chuck {
    pub tailstock: bool,
    pub grip: Option<f64>,
    pub grip_on: String,
    pub sleeve: Option<SupportSleeve>,
}

#[derive(Debug, Deserialize)]
pub struct SupportSleeve {
    pub grip: f64,
    pub diameter: f64,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Vise {
    pub axis: String,
    pub jaw_width: Option<f64>,
    pub grip_depth: Option<f64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Fixture {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub center: Option<[f64; 2]>,
    pub size: Option<[f64; 2]>,
    pub height: Option<f64>,
    pub z_min: Option<f64>,
    pub z_max: Option<f64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Readiness {
    pub state: String,
    pub blockers: Vec<Note>,
    pub notes: Vec<Note>,
    /// What the program leaves undone, counted. Absent for a snapshot that
    /// has no machining coverage for its revision.
    pub coverage: Option<Coverage>,
    /// How many warnings stand: the workbench's "Worth a look" rows.
    pub warnings: u64,
}

/// The counts that leave a job unfinished: toolpaths not in the program and
/// switched off. Any other count, such as places with material left, is not
/// read: stock left is not reported.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Coverage {
    pub left_out: u64,
    pub switched_off: u64,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub enum Note {
    Text(String),
    Details(Box<NoteDetails>),
}

impl Note {
    pub(crate) fn text(&self) -> &str {
        match self {
            Self::Text(text) => text,
            Self::Details(note) => &note.text,
        }
    }
    pub(crate) fn status(&self) -> &str {
        match self {
            Self::Text(_) => "",
            Self::Details(note) => &note.status,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct NoteDetails {
    pub text: String,
    pub detail: Option<String>,
    pub status: String,
    #[serde(deserialize_with = "null_to_default")]
    pub severity: String,
    pub kind: String,
    pub target: Option<NoteTarget>,
    pub count: Option<usize>,
    #[serde(deserialize_with = "null_to_default")]
    pub targets: Vec<NoteTarget>,
}

impl NoteDetails {
    pub(crate) fn targets(&self) -> &[NoteTarget] {
        if self.targets.is_empty() {
            self.target.as_slice()
        } else {
            &self.targets
        }
    }
}

/// Tool responsible for a measured warning. A region can use a
/// different cutter from its parent operation.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct WarningTool {
    #[serde(
        deserialize_with = "identifier",
        skip_serializing_if = "String::is_empty"
    )]
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub number: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct NoteTarget {
    #[serde(deserialize_with = "lenient")]
    pub tool: Option<WarningTool>,
    #[serde(deserialize_with = "lenient")]
    pub cause: Option<chipwise_feeds::Cause>,
    #[serde(deserialize_with = "identifier")]
    pub op: String,
    #[serde(deserialize_with = "identifier")]
    pub setup: String,
    pub field: String,
    #[serde(deserialize_with = "identifier")]
    pub problem: String,
    #[serde(deserialize_with = "identifier")]
    pub feature: String,
    #[serde(deserialize_with = "identifier")]
    pub fixture: String,
    /// The planner's code for what it says of the target's feature, such as
    /// [NoteTarget::FEATURE_SKIPPED].
    #[serde(rename = "warningCode", deserialize_with = "null_to_default")]
    pub warning_code: String,
    /// The replay finding referred to when only the snapshot is available.
    #[serde(rename = "findingCode", deserialize_with = "lenient")]
    pub finding_code: Option<chipwise_finding::Code>,
    /// Measurement and location carried by a structured planning note.
    #[serde(deserialize_with = "lenient")]
    pub diagnostic: Option<NoteDiagnostic>,
    pub text: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteDiagnostic {
    pub finding_evidence: Option<chipwise_finding::FindingEvidence>,
}

impl NoteTarget {
    /// The planner reports missing dedicated machining intent for the feature.
    pub const FEATURE_SKIPPED: &str = "feature_skipped";
    /// The planner reports a default roughing limitation for the feature.
    pub const FEATURE_ROUGHING_LIMIT: &str = "feature_roughing_limit";

    pub(crate) fn finding_evidence(&self) -> Option<&chipwise_finding::FindingEvidence> {
        self.diagnostic.as_ref()?.finding_evidence.as_ref()
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Setup {
    #[serde(deserialize_with = "identifier")]
    pub id: String,
    pub name: String,
    pub side: String,
    #[serde(deserialize_with = "null_to_default")]
    pub fixture: String,
    pub wcs: String,
    pub origin: Option<Origin>,
    pub fixtures: Option<Fixtures>,
    pub chuck: Option<Chuck>,
    pub chuck_centreline: Option<String>,
    pub workholding_adequacy: Option<WorkholdingAdequacy>,
    pub remaining_stock: Option<[f64; 3]>,
    /// Native stock envelope size in this setup's work axes, when available.
    pub stock_size: Option<[f64; 3]>,
    pub(crate) stock_bounds: Option<crate::diagram::Bounds>,
    pub(crate) part_bounds: Option<crate::diagram::Bounds>,
    pub(crate) entry_jaw_top: Option<f64>,
    pub touch_off: String,
    pub operator_note: String,
    pub finished_faces: Option<bool>,
    pub parallels: Option<bool>,
    /// Native cycle estimate, including tool change and dwell time.
    pub time: Option<f64>,
    pub tool_change_time: Option<f64>,
    pub features: Vec<Feature>,
    pub ops: Vec<Op>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct WorkholdingAdequacy {
    pub classification: WorkholdingClassification,
    pub summary: String,
    /// Preserve the planner's numeric evidence in the JSON sheet.
    #[serde(flatten)]
    pub evidence: BTreeMap<String, Value>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum WorkholdingClassification {
    Ok,
    Unrated,
    Warn,
    Refuse,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Feature {
    pub kind: String,
    pub center: Option<[f64; 2]>,
    pub size: Option<[f64; 2]>,
    pub dia: Option<f64>,
    #[serde(deserialize_with = "identifier")]
    pub setup: String,
    pub hidden: bool,
}

#[derive(Debug, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Op {
    #[serde(deserialize_with = "identifier")]
    pub id: String,
    pub n: Option<u32>,
    pub kind: String,
    pub name: String,
    pub enabled: bool,
    pub status: String,
    #[serde(deserialize_with = "null_to_default")]
    pub reason: String,
    #[serde(deserialize_with = "null_to_default")]
    pub calculation_notes: Vec<Note>,
    #[serde(deserialize_with = "identifier")]
    pub tool_id: String,
    pub tool_number: Option<u32>,
    #[serde(deserialize_with = "null_to_default")]
    pub tool_description: String,
    #[serde(flatten)]
    pub z: ZValues,
    pub time: Option<f64>,
    pub params: Params,
    pub readouts: Readouts,
    pub hole_cycle: Option<HoleCycle>,
    pub depth_is_length: Option<bool>,
    pub profiles_contour: Option<bool>,
}

impl Default for Op {
    fn default() -> Self {
        Self {
            id: String::new(),
            n: None,
            kind: String::new(),
            name: String::new(),
            enabled: true,
            status: String::new(),
            reason: String::new(),
            calculation_notes: Vec::new(),
            tool_id: String::new(),
            tool_number: None,
            tool_description: String::new(),
            z: ZValues::default(),
            time: None,
            params: Params::default(),
            readouts: Readouts::default(),
            hole_cycle: None,
            depth_is_length: None,
            profiles_contour: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HoleCycle {
    None,
    Drill,
    Peck,
    Spot,
    Tap,
    Bore,
    Counterbore,
    Ream,
    ThreadMill,
    #[serde(other)]
    Other,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Readouts {
    pub power_pct: Option<f64>,
    pub feed_reduction_pct: Option<f64>,
    pub rotary_index: BTreeMap<String, f64>,
    pub notes: Vec<Note>,
    pub z_bottom: Option<f64>,
    #[serde(flatten)]
    pub z: ZValues,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ZValues {
    z_bottom: Option<f64>,
    z_min: Option<f64>,
    bottom_z: Option<f64>,
    bottom: Option<f64>,
    depth: Option<f64>,
}

impl ZValues {
    fn bottom(&self) -> Option<f64> {
        self.z_bottom
            .or(self.z_min)
            .or(self.bottom_z)
            .or(self.bottom)
            .or(self.depth)
    }
}

impl Op {
    pub(crate) fn snapshot_z_bottom(&self) -> Option<f64> {
        self.readouts
            .z_bottom
            .or_else(|| self.readouts.z.bottom())
            .or_else(|| self.z.bottom())
    }

    pub(crate) fn z_bottom_param(&self) -> Option<&Param> {
        self.params.get(ProgramParam::ZBottom).or_else(|| {
            let depth = self.params.get(ProgramParam::Depth)?;
            // Section 8 also uses positive depth for the length of a hole or
            // bore. It does not identify a position in the work coordinates.
            (!self.depth_is_length() || number(depth.value()).is_none_or(|z| z <= 0.0))
                .then_some(depth)
        })
    }

    // Older snapshots can still be opened by the CLI's --job option. Use
    // the historical client kind rules only for missing classification fields.
    fn depth_is_length(&self) -> bool {
        if let Some(depth_is_length) = self.depth_is_length {
            return depth_is_length;
        }
        matches!(
            self.kind.as_str(),
            "drill" | "peck" | "spot" | "bore" | "counterbore" | "tap" | "threadMill" | "holes"
        )
    }

    pub(crate) fn checks_hole_breakthrough(&self) -> bool {
        self.hole_cycle.map_or_else(
            || {
                matches!(
                    self.kind.as_str(),
                    "drill" | "drilling" | "peck" | "holes" | "tap" | "tapping"
                )
            },
            |cycle| matches!(cycle, HoleCycle::Drill | HoleCycle::Peck | HoleCycle::Tap),
        )
    }

    pub(crate) fn profiles_contour(&self) -> bool {
        self.profiles_contour
            .unwrap_or_else(|| self.kind == "contour")
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(transparent)]
pub struct Params(BTreeMap<String, Param>);

#[derive(Clone, Copy)]
pub(crate) enum ProgramParam {
    Rpm,
    Feed,
    Plunge,
    Ap,
    Ae,
    LeaveFloors,
    LeaveWalls,
    ZBottom,
    Depth,
    Stickout,
    Pattern,
    Strategy,
    Angle,
    Linking,
    Direction,
    Engagement,
    Ra,
    Cycle,
    Peck,
    GripLimit,
    Passes,
    Tabs,
    HoldingTabs,
    TabCount,
    TabWidth,
    TabHeight,
    TabPlacement,
    Through,
    ParallelsClearX,
    LeadInRadius,
    LeadInSweep,
    LeadInLine,
    LeadInPerpendicular,
    LeadInVertical,
    LeadOutDifferent,
    LeadOutRadius,
    LeadOutSweep,
    LeadOutLine,
    LeadOutPerpendicular,
    LeadOutVertical,
    LeadOverlap,
}

impl ProgramParam {
    fn keys(self) -> &'static [&'static str] {
        match self {
            Self::Rpm => &["rpm", "spindleRpm"],
            Self::Feed => &["feed", "feedRate"],
            Self::Plunge => &["plunge"],
            Self::Ap => &["ap", "stepdown"],
            Self::Ae => &["ae", "stepover"],
            Self::LeaveFloors => &["leaveFloors"],
            Self::LeaveWalls => &["leaveWalls"],
            Self::ZBottom => &["zBottom", "bottomZ", "zMin", "bottom"],
            Self::Depth => &["depth"],
            Self::Stickout => &["stickout"],
            Self::Pattern => &["pattern"],
            Self::Strategy => &["strategy"],
            Self::Angle => &["angle", "passAngle"],
            Self::Linking => &["linking"],
            Self::Direction => &["direction"],
            Self::Engagement => &["engagementPct", "maxEngagementPct", "radialEngagementPct"],
            Self::Ra => &["ra"],
            Self::Cycle => &["cycle"],
            Self::Peck => &["peck"],
            Self::GripLimit => &["toGripLimit"],
            Self::Passes => &["passes"],
            Self::Tabs => &["tabs"],
            Self::HoldingTabs => &["holdingTabs"],
            Self::TabCount => &["tabCount"],
            Self::TabWidth => &["tabWidth"],
            Self::TabHeight => &["tabHeight"],
            Self::TabPlacement => &["tabPlacement"],
            Self::Through => &["through"],
            Self::ParallelsClearX => &["parallelsClearX"],
            Self::LeadInRadius => &["leadInRadius"],
            Self::LeadInSweep => &["leadInSweep"],
            Self::LeadInLine => &["leadInLine"],
            Self::LeadInPerpendicular => &["leadInPerpendicular"],
            Self::LeadInVertical => &["leadInVertical"],
            Self::LeadOutDifferent => &["leadOutDifferent"],
            Self::LeadOutRadius => &["leadOutRadius"],
            Self::LeadOutSweep => &["leadOutSweep"],
            Self::LeadOutLine => &["leadOutLine"],
            Self::LeadOutPerpendicular => &["leadOutPerpendicular"],
            Self::LeadOutVertical => &["leadOutVertical"],
            Self::LeadOverlap => &["leadOverlap"],
        }
    }
}

pub(crate) enum NumberStyle {
    Integer,
    Length,
    Compact,
}

pub(crate) fn parameter_display(key: &str) -> (&str, NumberStyle) {
    use NumberStyle::*;
    match key {
        "rpm" | "spindleRpm" => ("spindle speed", Integer),
        "feed" | "feedRate" => ("feed", Integer),
        "plunge" => ("plunge feed", Integer),
        "ap" | "stepdown" => ("axial depth", Length),
        "ae" | "stepover" => ("radial engagement", Length),
        "leaveFloors" => ("floor allowance", Length),
        "leaveWalls" => ("wall allowance", Length),
        "zBottom" | "bottomZ" | "zMin" | "bottom" => ("Z bottom", Length),
        "depth" => ("depth", Length),
        "stickout" => ("stickout", Length),
        "clearance" | "clearanceHeight" => ("planned clearance", Length),
        "retract" | "retractHeight" => ("planned retract", Length),
        "leadInRadius" => ("lead-in radius", Length),
        "leadInSweep" => ("lead-in sweep angle", Compact),
        "leadInLine" => ("lead-in line length", Length),
        "leadInPerpendicular" => ("perpendicular lead-in line", Compact),
        "leadInVertical" => ("vertical lead-in radius", Length),
        "leadOutDifferent" => ("different lead out", Compact),
        "leadOutRadius" => ("lead-out radius", Length),
        "leadOutSweep" => ("lead-out sweep angle", Compact),
        "leadOutLine" => ("lead-out line length", Length),
        "leadOutPerpendicular" => ("perpendicular lead-out line", Compact),
        "leadOutVertical" => ("vertical lead-out radius", Length),
        "leadOverlap" => ("finishing overlap", Length),
        "profileStart" => ("start point", Compact),
        _ => (key, Compact),
    }
}

impl Params {
    pub(crate) fn entries(&self) -> impl Iterator<Item = (&str, &Param)> {
        self.0.iter().map(|(key, param)| (key.as_str(), param))
    }

    pub(crate) fn get(&self, key: ProgramParam) -> Option<&Param> {
        key.keys().iter().find_map(|name| self.0.get(*name))
    }

    pub(crate) fn number(&self, key: ProgramParam) -> Option<f64> {
        self.get(key)
            .filter(|p| p.valid())
            .and_then(|p| number(p.value()))
    }

    pub(crate) fn text(&self, key: ProgramParam) -> Option<&str> {
        self.get(key)
            .filter(|p| p.valid())
            .and_then(|p| p.value().as_str())
    }

    pub(crate) fn flag(&self, key: ProgramParam) -> bool {
        self.get(key)
            .filter(|p| p.valid())
            .and_then(|p| p.value().as_bool())
            .unwrap_or(false)
    }

    pub(crate) fn detail<T: serde::de::DeserializeOwned>(&self, key: ProgramParam) -> Option<T> {
        let param = self.get(key).filter(|p| p.valid())?;
        serde_json::from_value(param.value().clone()).ok()
    }

    pub(crate) fn tabs(&self) -> Option<Tabs> {
        use ProgramParam as P;
        if self.get(P::HoldingTabs).is_none() {
            return self.detail(P::Tabs);
        }
        self.flag(P::HoldingTabs).then(|| Tabs {
            count: self.detail(P::TabCount),
            width: self.number(P::TabWidth),
            height: self.number(P::TabHeight),
            placement: self.text(P::TabPlacement).unwrap_or_default().into(),
        })
    }
}

pub(crate) fn number(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str()?.parse::<f64>().ok())
        .filter(|v| v.is_finite())
}

#[derive(Debug, Deserialize)]
#[serde(transparent)]
pub struct Param(Value);

impl Param {
    pub(crate) fn value(&self) -> &Value {
        self.0.get("value").unwrap_or(&self.0)
    }
    pub(crate) fn calc(&self) -> &Value {
        self.0.get("calc").unwrap_or(&Value::Null)
    }
    pub(crate) fn valid(&self) -> bool {
        self.0.get("valid").and_then(Value::as_bool).unwrap_or(true)
    }
    pub(crate) fn overridden(&self) -> bool {
        self.0.get("source").and_then(Value::as_str) == Some("override")
    }
    pub(crate) fn message(&self) -> &str {
        self.0.get("message").and_then(Value::as_str).unwrap_or("")
    }
    pub(crate) fn unit(&self) -> &str {
        self.0.get("unit").and_then(Value::as_str).unwrap_or("")
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Tabs {
    pub count: Option<u32>,
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub placement: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Tool {
    #[serde(deserialize_with = "identifier")]
    pub id: String,
    pub number: Option<u32>,
    pub description: String,
    pub kind: String,
    pub dia: Option<f64>,
    pub flutes: Option<u32>,
    pub flute_len: Option<f64>,
    pub oal: Option<f64>,
    pub holder: String,
    pub stickout: Option<f64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct PostResult {
    pub rev: Option<u64>,
    pub files: Vec<ProgramFile>,
    pub sections: Vec<Section>,
    #[serde(rename = "skippedSetups")]
    pub skipped_setups: BTreeMap<String, String>,
    #[serde(rename = "setupTools")]
    pub setup_tools: Option<Vec<SetupTools>>,
    #[serde(rename = "cutterWear")]
    pub cutter_wear: Option<CutterWear>,
    pub checks: Vec<Check>,
    pub export: Export,
    pub summary: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CutterWear {
    pub registers: Vec<u32>,
    pub max_diameter_mm: f64,
}

#[derive(Debug, Deserialize)]
pub struct SetupTools {
    #[serde(deserialize_with = "identifier")]
    pub setup: String,
    pub assignments: Vec<ToolAssignment>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolAssignment {
    pub number: u32,
    pub length_register: u32,
    pub changes_tool: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct ProgramFile {
    pub name: String,
    pub lines: Option<u64>,
    #[serde(alias = "sizeBytes")]
    pub bytes: Option<u64>,
    #[serde(deserialize_with = "identifier")]
    pub setup: String,
    #[serde(alias = "programNumber")]
    pub program: String,
    #[serde(rename = "approachZMm")]
    pub approach_z_mm: Option<f64>,
    #[serde(rename = "toolNumbers")]
    pub tool_numbers: Option<Vec<u32>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Section {
    #[serde(deserialize_with = "identifier")]
    pub op: String,
    #[serde(deserialize_with = "identifier")]
    pub setup: String,
    pub file: String,
    pub start_line: Option<u64>,
    pub end_line: Option<u64>,
    pub tool_numbers: Option<Vec<u32>>,
    pub spindle_speeds_rpm: Option<Vec<f64>>,
    /// Programmed feeds of the operation's cutting moves.
    pub cut_feeds: Option<CutFeeds>,
    pub bottom_z_mm: Option<f64>,
    /// Checked work-coordinate heights from the post for this operation.
    pub heights: OperationHeights,
    pub path_control: Option<PathControl>,
}

/// The programmed feeds of an operation's cutting moves, in mm/min: the
/// first few distinct feeds in program order, whether there are more, and
/// the range of them all.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct CutFeeds {
    pub listed: Vec<f64>,
    pub more: bool,
    pub range: Option<[f64; 2]>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PathControl {
    pub mode: String,
    pub tolerance_mm: Option<f64>,
}

#[derive(Debug, Clone, Copy, Default, Deserialize, serde::Serialize)]
#[serde(default)]
pub struct OperationHeights {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub safe_z_after_tool_change_mm: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clearance_z_mm: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retract_z_mm: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub highest_rapid_z_mm: Option<f64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Check {
    #[serde(deserialize_with = "identifier")]
    pub id: String,
    #[serde(deserialize_with = "identifier")]
    pub setup: String,
    pub status: String,
    pub text: String,
    /// The post's refusal, for a check that failed because the post refused.
    #[serde(deserialize_with = "lenient")]
    pub finding: Option<chipwise_finding::FindingEvidence>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Export {
    pub state: String,
    pub eligible: Option<bool>,
    /// One line for each entry of `held_by`, for showing.
    pub blocked_reasons: Vec<Note>,
    pub limitations: Vec<Note>,
    /// Each hold of each setup, by its own cause.
    pub held_by: Vec<HeldBy>,
    /// Each program held back, with its setup's holds.
    pub held: Vec<HeldFile>,
}

/// One thing that holds a setup's program, as the export names it.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct HeldBy {
    /// `finding` or `blocker`.
    #[serde(rename = "type")]
    pub cause: String,
    /// A blocker's kind.
    pub kind: String,
    /// A finding's evidence, with its identity.
    #[serde(deserialize_with = "lenient")]
    pub finding: Option<chipwise_finding::FindingEvidence>,
    /// Its line in `blockedReasons`.
    pub text: String,
    #[serde(deserialize_with = "lenient")]
    pub setup: Option<HeldSetup>,
    /// What it is about within its setup.
    #[serde(deserialize_with = "lenient")]
    pub target: Option<NoteTarget>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct HeldSetup {
    #[serde(deserialize_with = "identifier")]
    pub id: String,
    pub name: String,
}

/// A program held back, and what holds it.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct HeldFile {
    pub name: String,
    #[serde(deserialize_with = "identifier")]
    pub setup: String,
    #[serde(deserialize_with = "lenient")]
    pub held_by: Option<HeldBy>,
    pub holds: Vec<HeldBy>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Verification {
    pub rev: Option<u64>,
    pub current: Option<bool>,
    pub summary: String,
    pub problems: Vec<Problem>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Problem {
    pub finding_evidence: Option<chipwise_finding::FindingEvidence>,
    /// Stable code of the finding the row reports, when it carries no evidence.
    #[serde(deserialize_with = "lenient")]
    pub code: Option<chipwise_finding::Code>,
    /// Identity of the finding the row reports, or of the group it stands for.
    #[serde(deserialize_with = "identifier")]
    pub finding: String,
    #[serde(deserialize_with = "identifier")]
    pub id: String,
    pub kind: String,
    pub severity: String,
    #[serde(deserialize_with = "identifier")]
    pub op: String,
    #[serde(deserialize_with = "identifier")]
    pub setup: String,
    #[serde(deserialize_with = "identifier")]
    pub fixture: String,
    pub line: Option<u64>,
    pub xyz: Option<[f64; 3]>,
    pub what: String,
    pub with: String,
    pub depth: Option<f64>,
    pub accepted: bool,
    pub text: String,
    pub acceptance_note: String,
    pub nearest_op: Option<ProblemOperation>,
}

impl Problem {
    pub(crate) fn code(&self) -> Option<&chipwise_finding::Code> {
        self.finding_evidence
            .as_ref()
            .map(|evidence| &evidence.finding.code)
            .or(self.code.as_ref())
    }

    /// Identity of the finding the row reports, if it has one.
    pub(crate) fn finding_id(&self) -> &str {
        match &self.finding_evidence {
            Some(evidence) if self.finding.is_empty() => &evidence.id,
            _ => &self.finding,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct ProblemOperation {
    #[serde(deserialize_with = "identifier")]
    pub id: String,
    pub name: String,
}

/// Encode an identifier as one URL path segment.
pub fn encode_segment(value: &str) -> String {
    use std::fmt::Write;

    let mut encoded = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(byte.into());
        } else {
            write!(encoded, "%{byte:02X}").unwrap();
        }
    }
    encoded
}
