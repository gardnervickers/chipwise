//! Operation preferences and effective settings shared by job JSON and lowering.
use chipwise_feeds::surface_finish::{
    FinishSurface, RaRequest, RaToolGeometry, feed_per_tooth_for_ra, stepover_for_ra,
};
use serde::{Deserialize, Deserializer, Serialize, de};
use serde_json::{Map, Value, json};

use crate::spec::{
    OpKind, Setting,
    settings::{
        ENGAGEMENT, FEED, FINISH_STRATEGY, MIN_REST_VOLUME, OFFSET_PASSES, PECK, PITCH, PLUNGE,
        REFERENCE_ALLOWANCE, REFERENCE_CORNER_RADIUS, REFERENCE_DIAMETER, REST_OVERLAP, REST_SLOPE,
        REST_SOURCE, REST_TOLERANCE, ROUGHING_FEED, ROUGHING_STEPDOWN, ROUGHING_STEPOVER,
        SPINDLE_RPM, STEPDOWN, STEPOVER, STOCK_TO_LEAVE, TOOL,
    },
};

pub(crate) const DEFAULT_ROUGHING_ENGAGEMENT_PCT: f64 = 15.0;
pub(crate) const NO_STOCK_ALLOWANCE_MM: f64 = 0.0;

/// Wrapped pockets use roughing cutting data, but cut to the selected
/// floor unless the operator requests a skin. This is also the finish
/// operation for a cutter-width groove. Keep the reset value identical
/// before and after the planner has resolved the selection.
pub(crate) fn inherited_roughing_floor_stock(kind: OpKind, job_mm: f64) -> Option<f64> {
    (kind != OpKind::WrappedPocket).then_some(job_mm)
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(untagged)]
pub enum FinishAllowance {
    Both(f64),
    PerSurface { walls: f64, floors: f64 },
}

impl Default for FinishAllowance {
    fn default() -> Self {
        Self::PerSurface {
            walls: 0.3,
            floors: 0.2,
        }
    }
}

impl FinishAllowance {
    pub(crate) fn values(self) -> (f64, f64) {
        match self {
            Self::Both(mm) => (mm, mm),
            Self::PerSurface { walls, floors } => (walls, floors),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct OperationPreferences {
    /// A saved preference for another roughing strategy cannot select Adaptive.
    pub pocket_roughing: Option<String>,
    pub max_engagement_pct: Option<f64>,
    pub finish_allowance: FinishAllowance,
    pub cut_direction: Option<String>,
    pub auto_chamfer: bool,
    /// Prefer an exterior finish and omit spring passes unless requested.
    pub plastic_finish: Option<bool>,
    pub keep_operation_order: bool,
    /// Intent for explicit calculator requests: "gentle", "normal" or
    /// "push", through the feeds engine's intent presets.
    pub feeds_feel: Option<String>,
}

impl Default for OperationPreferences {
    fn default() -> Self {
        Self {
            pocket_roughing: None,
            max_engagement_pct: None,
            finish_allowance: FinishAllowance::default(),
            cut_direction: None,
            auto_chamfer: false,
            plastic_finish: None,
            keep_operation_order: false,
            feeds_feel: None,
        }
    }
}

impl OperationPreferences {
    /// The feeds engine's intent for this job's feeds feel, or `None` for Normal.
    pub(crate) fn cut_intent(&self) -> Option<&'static str> {
        match self.feeds_feel.as_deref() {
            Some("gentle") => Some("conservative"),
            Some("push") => Some("aggressive"),
            _ => None,
        }
    }

    pub(crate) fn plastic_finish(&self) -> bool {
        self.plastic_finish.unwrap_or(false)
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        let (walls, floors) = self.finish_allowance.values();
        if [walls, floors]
            .into_iter()
            .any(|mm| !mm.is_finite() || mm < 0.)
        {
            return Err("finish allowances must be finite and nonnegative".into());
        }
        if let Some(strategy) = &self.pocket_roughing {
            enum_value(&json!(strategy), "pocketRoughing", &["adaptive"])?;
        }
        if let Some(direction) = &self.cut_direction {
            enum_value(
                &json!(direction),
                "cutDirection",
                &["climb", "conventional"],
            )?;
        }
        if let Some(feel) = &self.feeds_feel {
            enum_value(&json!(feel), "feedsFeel", &["gentle", "normal", "push"])?;
        }
        if let Some(percent) = self.max_engagement_pct {
            engagement_percent(&json!(percent))?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct OperationTargets {
    /// Exact scope of an operation copied from a generated setup.
    #[serde(rename = "generatedScope", skip_serializing_if = "Option::is_none")]
    pub generated_scope: Option<String>,
    /// Explicit whole-model scope. Independent stock limits may still apply.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub whole: bool,
    /// The operator cleared the primary picks. Never infer a replacement.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub empty: bool,
    /// Ordered partition of faces for editing, independent of machining groups.
    #[serde(rename = "faceSetSizes", skip_serializing_if = "Vec::is_empty")]
    pub face_set_sizes: Vec<usize>,
    #[serde(deserialize_with = "face_ids")]
    pub faces: Vec<u64>,
    #[serde(deserialize_with = "edge_ids")]
    pub edges: Vec<String>,
    /// Importer or host identities resolved against the part at planning time.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub face_references: Vec<crate::geometry_identity::FaceReference>,
    /// STEP identities for selectable edges, independent of display ordering.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub edge_references: Vec<crate::geometry_identity::EdgeReference>,
    /// Independent, directed B-rep chains, each resolved in the operation frame.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub chains: Vec<crate::GeometryChain>,
    /// Recompute closed chains from the selected STEP faces and loop filter.
    #[serde(rename = "faceContours", skip_serializing_if = "Option::is_none")]
    pub face_contours: Option<crate::FaceContours>,
    /// One directed projected Trace guide in operation-chart XY millimetres.
    /// Repeat the first point to close. Exclusive with picked source curves.
    #[serde(rename = "traceGuide", skip_serializing_if = "Vec::is_empty")]
    pub trace_guide: Vec<[f64; 2]>,
    /// Slot centreline or pair of rims in operation XY, [x,y,bulge].
    /// A closing vertex repeats the first XY with zero outgoing bulge.
    #[serde(rename = "slotGuides", skip_serializing_if = "Vec::is_empty")]
    pub slot_guides: Vec<Vec<[f64; 3]>>,
    /// Swarf correspondence for the ordered lower and upper chains.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub swarf: Option<chipwise_ops_multiaxis::swarf::SwarfSynchronization>,
    /// Re-evaluate this operation's chain set from another operation on the same STEP part.
    #[serde(rename = "chainSource", skip_serializing_if = "Option::is_none")]
    pub chain_source: Option<String>,
    /// Receiver settings keyed by the complete source edge set. Direction is
    /// relative to the picked route, so renumbering the STEP vertices cannot
    /// flip a use twice. A changed route requires explicit repair.
    #[serde(rename = "chainUses", skip_serializing_if = "Vec::is_empty")]
    pub chain_uses: Vec<crate::ChainUse>,
    #[serde(rename = "openClosure", skip_serializing_if = "Option::is_none")]
    pub open_closure: Option<crate::OpenClosure>,
    /// Stock contours: closed loops that stand in for the setup stock outline.
    /// The area cut lies inside them and outside any closed `chains`, which
    /// then outline standing bosses.
    #[serde(rename = "stockChains", skip_serializing_if = "Vec::is_empty")]
    pub stock_chains: Vec<crate::GeometryChain>,
    pub features: Vec<String>,
    pub filter: Option<TargetFilter>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub axial: Option<crate::AxialSelection>,
}

/// Independent containment and avoidance settings cannot replace the
/// operation's typed picks after they have already been resolved.
pub(crate) fn selection_limits(
    raw: Option<&Value>,
) -> Result<chipwise_camcore::select::Selection, String> {
    let Some(raw) = raw else {
        return Ok(Default::default());
    };
    if raw.get("target").is_some() {
        return Err("Choose cutting geometry with operation targets.".into());
    }
    serde_json::from_value(raw.clone()).map_err(|error| error.to_string())
}

impl OperationTargets {
    /// Face sets are consecutive runs in authored order. No face may
    /// belong to two rows, and every authored face belongs to a row.
    pub fn validate_face_sets(&self) -> Result<(), String> {
        let sizes = &self.face_set_sizes;
        if sizes.is_empty() {
            return Ok(());
        }
        if sizes.contains(&0)
            || sizes
                .iter()
                .try_fold(0usize, |sum, size| sum.checked_add(*size))
                != Some(self.faces.len())
        {
            return Err("The face sets must partition all picked faces into nonempty rows.".into());
        }
        if self
            .faces
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            != self.faces.len()
        {
            return Err("A face can be in only one face set.".into());
        }
        Ok(())
    }

    // Exhaustive so new selections cannot silently disappear when parked or reset.
    pub(crate) fn is_empty(&self) -> bool {
        let Self {
            generated_scope,
            whole,
            empty,
            face_set_sizes,
            faces,
            edges,
            face_references,
            edge_references,
            chains,
            face_contours,
            trace_guide,
            slot_guides,
            swarf,
            chain_source,
            chain_uses,
            open_closure,
            stock_chains,
            features,
            filter,
            axial,
        } = self;
        generated_scope.is_none()
            && !whole
            && !empty
            && face_set_sizes.is_empty()
            && faces.is_empty()
            && edges.is_empty()
            && face_references.is_empty()
            && edge_references.is_empty()
            && chains.is_empty()
            && face_contours.is_none()
            && trace_guide.is_empty()
            && slot_guides.is_empty()
            && swarf.is_none()
            && chain_source.is_none()
            && chain_uses.is_empty()
            && open_closure.is_none()
            && stock_chains.is_empty()
            && features.is_empty()
            && filter.is_none()
            && axial.is_none()
    }

    pub(crate) fn has_geometry_references(&self) -> bool {
        !self.face_references.is_empty() || !self.edge_references.is_empty()
    }
}

fn face_ids<'de, D: Deserializer<'de>>(input: D) -> Result<Vec<u64>, D::Error> {
    Vec::<Value>::deserialize(input)?
        .iter()
        .map(|id| {
            id.as_u64()
                .or_else(|| {
                    id.as_str()
                        .and_then(|id| id.strip_prefix("face-").unwrap_or(id).parse().ok())
                })
                .ok_or_else(|| de::Error::custom("face IDs must be nonnegative integers"))
        })
        .collect()
}

fn edge_ids<'de, D: Deserializer<'de>>(input: D) -> Result<Vec<String>, D::Error> {
    Vec::<Value>::deserialize(input)?
        .iter()
        .map(|id| {
            id.as_str()
                .map(|id| id.strip_prefix("edge-").unwrap_or(id).to_owned())
                .or_else(|| id.as_u64().map(|number| number.to_string()))
                .filter(|id| !id.is_empty())
                .ok_or_else(|| {
                    de::Error::custom("edge IDs must be nonempty strings or nonnegative integers")
                })
        })
        .collect()
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(untagged)]
pub enum TargetFilter {
    One(String),
    Many(Vec<String>),
}

impl TargetFilter {
    pub(crate) fn contains(&self, name: &str) -> bool {
        match self {
            Self::One(filter) => filter == name,
            Self::Many(filters) => filters.iter().any(|filter| filter == name),
        }
    }
}

#[derive(Default)]
pub(crate) struct Settings {
    pub values: Value,
    tags: Map<String, Value>,
}

impl Settings {
    /// Stepover and the straight-wall equivalent of engagement are the
    /// same width until the operator supplies an independent ceiling.
    /// The calculator needs a starting cap only when it chooses the width.
    pub fn roughing_engagement(
        &mut self,
        wanted: &Value,
        job_limit: Option<f64>,
        diameter: f64,
        stepover: Option<f64>,
    ) -> Result<f64, String> {
        let automatic = roughing_engagement_for_width(diameter, stepover)?;
        self.resolve(
            ENGAGEMENT.native,
            wanted,
            &json!(job_limit),
            json!(automatic),
        );
        let percent = engagement_percent(&self.values[ENGAGEMENT.native])?;
        Ok(diameter * percent / 100.)
    }

    pub fn set(&mut self, key: &str, value: Value, source: &str) {
        self.values[key] = value.clone();
        let mut tagged = json!({"value": value, "source": source, "valid": true});
        if let Some(unit) = unit(key) {
            tagged["unit"] = json!(unit);
        }
        self.tags.insert(key.into(), tagged);
    }

    pub fn resolve(&mut self, key: &str, wanted: &Value, job: &Value, fallback: Value) {
        let default = if job.is_null() { &fallback } else { job };
        if let Some(value) = wanted.get(key) {
            self.set(key, value.clone(), "override");
            if value.is_number() {
                self.tags[key]["calc"] = default.clone();
            }
        } else if !job.is_null() {
            self.set(key, job.clone(), "job");
        } else {
            self.set(key, fallback, "auto");
        }
    }

    pub fn report(mut self, calculated: &Value, wanted: &Value) -> Value {
        for (key, value) in calculated.as_object().into_iter().flatten() {
            if !self.tags.contains_key(key)
                && !value.is_null()
                && CALCULATED.iter().any(|setting| setting.native == key)
            {
                if let Some(requested) = wanted.get(key) {
                    self.set(key, requested.clone(), "override");
                    if let Some(tag) = self.tags.get_mut(key) {
                        tag["calc"] = value.clone();
                    }
                } else {
                    let origin = crate::cutting::CutRecipe::parameter_source(calculated, key);
                    self.set(key, value.clone(), origin);
                }
            }
        }
        Value::Object(self.tags)
    }
}

/// The inherited percentage follows the requested width unless a separate
/// engagement limit is specified.
pub(crate) fn roughing_engagement_for_width(
    diameter: f64,
    stepover: Option<f64>,
) -> Result<f64, &'static str> {
    match stepover {
        Some(width) if width > 0. && width <= diameter => Ok(100. * (width / diameter)),
        Some(_) => Err("Roughing stepover must be positive and no larger than the tool diameter."),
        None => Ok(DEFAULT_ROUGHING_ENGAGEMENT_PCT),
    }
}

/// The complete traversal for facing and flat-floor finishing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PlanarPattern {
    OneWay,
    Alternating,
    Offset { inside_out: bool },
}

impl PlanarPattern {
    /// Initial traversal for a new facing or floor operation in an authored job.
    pub const JOB_DEFAULT: Self = Self::Alternating;

    pub const fn native(self) -> &'static str {
        match self {
            Self::OneWay => "parallel",
            Self::Alternating => "zigzag",
            Self::Offset { inside_out: true } => "offset",
            Self::Offset { inside_out: false } => "offset-outside-in",
        }
    }

    /// An explicit legacy linking value can select a row traversal. When
    /// both fields are present they must express the same traversal.
    pub fn resolve(
        pattern: Option<&Value>,
        linking: Option<&Value>,
        allow_offsets: bool,
    ) -> Result<Option<Self>, &'static str> {
        let pattern = match pattern.map(Value::as_str) {
            None => None,
            Some(Some("parallel" | "one-way")) => Some(Self::OneWay),
            Some(Some("zigzag")) => Some(Self::Alternating),
            Some(Some("offset")) if allow_offsets => Some(Self::Offset { inside_out: true }),
            Some(Some("offset-outside-in")) if allow_offsets => {
                Some(Self::Offset { inside_out: false })
            }
            _ if allow_offsets => {
                return Err("Choose one-way, alternating or offset floor finishing.");
            }
            _ => return Err("Facing pattern must be zigzag or one-way."),
        };
        let linking = match linking.map(Value::as_str) {
            None => None,
            Some(Some("one-way" | "oneWay")) => Some(Self::OneWay),
            Some(Some("zigzag")) => Some(Self::Alternating),
            _ if allow_offsets => return Err("Floor linking must be one-way or zigzag."),
            _ => return Err("Facing linking must be zigzag or one-way."),
        };
        if let (Some(pattern), Some(linking)) = (pattern, linking)
            && pattern != linking
        {
            return Err(
                "Pattern and linking select different traversals. Set the pattern and clear linking.",
            );
        }
        Ok(pattern.or(linking))
    }

    pub fn floor_angle(self, wanted: Option<&Value>) -> Result<Option<f64>, &'static str> {
        match (self, wanted) {
            (_, None) => Ok(None),
            (Self::Offset { .. }, Some(_)) => {
                Err("Pass angle applies only to rows. Clear it to use an offset floor pattern.")
            }
            (_, Some(value)) => value
                .as_f64()
                .filter(|angle| angle.is_finite())
                .map(Some)
                .ok_or("Floor pass angle must be a finite number."),
        }
    }
}

/// Settings the cutting calculation suggests a value for.
const CALCULATED: &[&Setting] = &[
    &SPINDLE_RPM,
    &FEED,
    &PLUNGE,
    &STEPDOWN,
    &STEPOVER,
    &ROUGHING_STEPDOWN,
    &ROUGHING_STEPOVER,
    &ROUGHING_FEED,
    &PECK,
    &TOOL,
    &PITCH,
];

fn unit(key: &str) -> Option<&'static str> {
    if key.ends_with("_mm_min") {
        Some("mm/min")
    } else if key.ends_with("_mm") {
        Some("mm")
    } else if key.ends_with("_mm3") {
        Some("mm³")
    } else if key.ends_with("_deg") {
        Some("°")
    } else if key.ends_with("_pct") {
        Some("%")
    } else {
        match key {
            "spindle_rpm" => Some("rpm"),
            "surface_finish_ra" => Some("µm"),
            _ => None,
        }
    }
}

pub(crate) fn resolve_rest(
    settings: &mut Settings,
    wanted: &Value,
    kind: OpKind,
    previous_finish: Option<chipwise_ops_surface::rest::ReferenceTool>,
) {
    let previous =
        previous_finish.filter(|_| kind == OpKind::Rest && wanted[REST_SOURCE.native].is_null());
    for (setting, default) in [
        (
            &REST_SOURCE,
            json!(if previous.is_some() {
                "reference_tool"
            } else {
                "in_process"
            }),
        ),
        (
            &REFERENCE_DIAMETER,
            json!(previous.map(|tool| tool.diameter_mm)),
        ),
        (
            &REFERENCE_CORNER_RADIUS,
            json!(previous.map_or(0.0, |tool| tool.corner_radius_mm)),
        ),
        (
            &REFERENCE_ALLOWANCE,
            json!(previous.map_or(0.0, |tool| tool.allowance_mm)),
        ),
        (&REST_TOLERANCE, Value::Null),
        (&MIN_REST_VOLUME, json!(0.0)),
        (&REST_OVERLAP, json!(0.0)),
        (&STOCK_TO_LEAVE, json!(0.0)),
    ] {
        settings.resolve(setting.native, wanted, &Value::Null, default);
    }
    if kind == OpKind::Rest {
        settings.resolve(
            FINISH_STRATEGY.native,
            wanted,
            &Value::Null,
            json!("automatic"),
        );
        settings.resolve(REST_SLOPE.native, wanted, &Value::Null, json!(45.0));
    }
    if kind == OpKind::Pencil {
        settings.resolve(OFFSET_PASSES.native, wanted, &Value::Null, json!(0));
    }
}

pub(crate) fn enum_value<'a>(
    value: &'a Value,
    key: &str,
    choices: &[&str],
) -> Result<&'a str, String> {
    value
        .as_str()
        .filter(|choice| choices.contains(choice))
        .ok_or_else(|| format!("{key} must be one of {}", choices.join(", ")))
}

pub(crate) fn engagement_percent(value: &Value) -> Result<f64, String> {
    value
        .as_f64()
        .filter(|pct| pct.is_finite() && *pct > 0. && *pct <= 100.)
        .ok_or_else(|| "max engagement must be greater than zero and at most 100 percent".into())
}

pub(crate) fn apply_ra(
    settings: &mut Settings,
    wanted: &Value,
    tool: &Value,
    surface: FinishSurface,
    calculated: &mut Value,
) -> Result<(), String> {
    let Some(target) = wanted.get("surface_finish_ra") else {
        return Ok(());
    };
    let target_ra_um = target
        .as_f64()
        .ok_or("surface_finish_ra must be a number in micrometres")?;
    let diameter_mm = tool["diameter"].as_f64().ok_or("tool needs a diameter")?;
    let flutes = tool["flutes"].as_u64().unwrap_or(3) as i32;
    let request = RaRequest {
        target_ra_um,
        tool: RaToolGeometry {
            diameter_mm,
            flutes,
            corner_radius_mm: tool["corner_radius"].as_f64(),
            ballnose: tool["type"] == "ball_mill",
        },
        surface,
        real_world_factor: None,
    };
    let result = if request.surface == FinishSurface::Freeform {
        stepover_for_ra(&request)
    } else {
        feed_per_tooth_for_ra(&request)
    }
    .map_err(|error| error.to_string())?;
    settings.set("surface_finish_ra", target.clone(), "override");
    if let Some(limit) = result.stepover_mm {
        let key = if calculated["operation_kind"] == "waterline" {
            "stepdown_mm"
        } else {
            "stepover_mm"
        };
        if wanted[key].as_f64().is_some_and(|width| width > limit) {
            return Err(format!(
                "{key} exceeds the Ra-limited spacing of {limit:.3} mm"
            ));
        }
    }
    if let Some(default) = calculated["stepover_mm"].as_f64() {
        // Flat-tip tools have no predicted transverse scallop. Keep the
        // calculator's finish stepover and cap feed marks independently.
        calculated["stepover_mm"] = json!(
            result
                .stepover_mm
                .map_or(default, |limit| limit.min(default))
        );
    }
    if let (Some(feed), Some(rpm)) = (
        calculated["feed_mm_min"].as_f64(),
        wanted["spindle_rpm"]
            .as_f64()
            .or_else(|| calculated["spindle_rpm"].as_f64()),
    ) {
        let limit = result.max_feed_per_tooth_mm * rpm * f64::from(flutes);
        if wanted["feed_mm_min"]
            .as_f64()
            .is_some_and(|feed| feed > limit)
        {
            return Err(format!(
                "feed_mm_min exceeds the Ra-limited feed of {limit:.2} mm/min"
            ));
        }
        calculated["feed_mm_min"] = json!(feed.min(limit));
    }
    calculated["surface_finish"] = json!(result);
    let tool_id = tool["id"].as_str().unwrap_or("the selected cutter");
    let explanation = format!(
        "Kept {tool_id} for the Ra target. Cutter selection follows the geometry and finish strategy."
    );
    calculated["surface_finish"]["tool_selection"] = json!(explanation);
    if let Some(notes) = calculated["notes"].as_array_mut() {
        notes.push(json!(explanation));
    }
    if let Some(explanations) = calculated["explanations"].as_array_mut() {
        explanations.push(json!({
            "field":"tool", "value":diameter_mm, "unit":"mm",
            "limited_by":"ra_target", "text":explanation, "source":"calc"
        }));
    }
    Ok(())
}
