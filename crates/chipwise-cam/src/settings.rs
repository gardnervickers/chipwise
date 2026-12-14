//! Job-wide CAM settings and their effective values.
use crate::{Bounds, Coolant, GeometryFrame, Job, Operation, Setup, cutting};
use chipwise_feeds::{CoolantMode, MachineProfile, coolant_effect};
use chipwise_post::{PostCoolant, PostOptions, tcp};
use chipwise_toolpath::CoolantMode as ToolpathCoolant;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct MachineOverrides {
    pub power_kw: Option<f64>,
    pub rpm_min: Option<f64>,
    pub rpm_max: Option<f64>,
    pub max_feed: Option<f64>,
    pub rigid_tap: Option<bool>,
    /// Which way the machine's rotary turns for a positive angle: 1 by the
    /// right hand about its axis, -1 the other way. Replaces the profile's
    /// sign, which is not measured on the machine.
    pub rotary_sign: Option<f64>,
    /// How far the controller may round a corner, in mm, where the post
    /// leaves path control to it. `None` keeps the machine profile's, which
    /// for every built-in profile is a bare G64 with no limit.
    /// An explicit `"unbounded"` overrides even a profile with a limit.
    pub corner_blend_mm: Option<chipwise_tools::ControllerBlend>,
}

impl MachineOverrides {
    pub(crate) fn validate_corner_blend(&self) -> Result<(), String> {
        if let Some(chipwise_tools::ControllerBlend::Tolerance(mm)) = self.corner_blend_mm
            && (!mm.is_finite() || mm <= 0.)
        {
            return Err("Corner blending must be a positive tolerance in mm or unbounded".into());
        }
        Ok(())
    }

    pub(crate) fn resolve(
        &self,
        machine: &chipwise_tools::Machine,
    ) -> Result<MachineProfile, String> {
        let mut p = cutting::feeds_profile(machine)?;
        if let Some(power) = self.power_kw {
            let factor = power / p.spindle_power_kw;
            p.spindle_power_kw = power;
            for range in &mut p.speed_ranges {
                if let Some(rated) = &mut range.spindle_power_kw {
                    *rated = (*rated * factor).min(power);
                }
            }
        }
        p.min_rpm = self.rpm_min.unwrap_or(p.min_rpm);
        p.max_rpm = self.rpm_max.unwrap_or(p.max_rpm);
        p.max_feed_mm_min = self.max_feed.unwrap_or(p.max_feed_mm_min);
        self.validate_corner_blend()?;
        if !p.spindle_power_kw.is_finite()
            || p.spindle_power_kw <= 0.
            || !p.min_rpm.is_finite()
            || p.min_rpm <= 0.
            || !p.max_rpm.is_finite()
            || p.max_rpm < 1.
            || p.min_rpm > p.max_rpm
            || !p.max_feed_mm_min.is_finite()
            || p.max_feed_mm_min <= 0.
        {
            return Err(
                "machine overrides need positive power and feed, and a valid running RPM range"
                    .into(),
            );
        }
        if (self.rpm_min.is_some() || self.rpm_max.is_some()) && !p.speed_ranges.is_empty() {
            for range in &mut p.speed_ranges {
                range.min_rpm = range.min_rpm.max(p.min_rpm);
                range.max_rpm = range.max_rpm.min(p.max_rpm);
            }
            p.speed_ranges
                .retain(|range| range.min_rpm <= range.max_rpm);
            if p.speed_ranges.is_empty() {
                return Err("the requested RPM span does not overlap any spindle range in the selected profile".into());
            }
        }
        Ok(p)
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct ToolSelection {
    pub restrict: bool,
    pub allowed: Vec<String>,
    /// An omitted preference defaults to shortest reach on titanium.
    pub shortest_stickout: Option<bool>,
    pub max_stickout: Option<f64>,
}

pub type JobPreferences = crate::operation_settings::OperationPreferences;

#[derive(Serialize)]
pub(crate) struct CoolantSetting {
    pub value: PostCoolant,
    source: &'static str,
    pub recommended: PostCoolant,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Why the machine or post cannot run a mode, for each such mode.
    pub unsupported: BTreeMap<&'static str, String>,
    /// Why automatic coolant is not the recommended one. Shown through
    /// `reason`; kept out of the setting's own record.
    #[serde(skip)]
    pub fallback: Option<CoolantCause>,
}

/// What does not declare a coolant.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoolantMissing {
    /// The machine profile.
    Machine,
    /// The post.
    Post,
    /// Neither the machine profile nor the post declares it.
    Both,
}

/// What asked for a coolant that was not posted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoolantRequest {
    /// Automatic coolant, from the material's recommendation.
    Automatic,
    /// A toolpath's coolant setting, its own or the job's it follows.
    Setting,
    /// The toolpath's path: its start or one of its coolant events.
    Path,
}

/// Why the coolant posted is not the one asked for: the machine profile,
/// the post or both do not declare it. Hosts decide and group on these
/// fields, never on [CoolantCause::reason].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoolantCause {
    pub request: CoolantRequest,
    /// The coolant asked for.
    pub selected: ToolpathCoolant,
    /// The coolant posted instead.
    pub actual: ToolpathCoolant,
    pub missing: CoolantMissing,
    /// The machine profile's name.
    pub machine: String,
    /// The post's display name.
    pub post: String,
    /// The toolpath posted without it; none for the job's automatic coolant.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup: Option<String>,
}

impl CoolantCause {
    pub(crate) fn new(
        request: CoolantRequest,
        selected: ToolpathCoolant,
        actual: ToolpathCoolant,
        missing: CoolantMissing,
        machine: &chipwise_tools::Machine,
        dialect: &dyn tcp::Dialect,
    ) -> Self {
        Self {
            request,
            selected,
            actual,
            missing,
            machine: machine.name.clone(),
            post: dialect.display_name().into(),
            operation: None,
            setup: None,
        }
    }

    /// The plain line naming what does not declare the selected coolant.
    pub fn reason(&self) -> String {
        unavailable_text(self.selected, self.missing, &self.machine, &self.post)
    }
}

pub(crate) fn coolant_setting(
    job: &Job,
    machine: &chipwise_tools::Machine,
    dialect: &dyn tcp::Dialect,
    options: &tcp::Options,
) -> CoolantSetting {
    resolve_coolant(
        &job.material,
        &job.coolant,
        job.post_options.coolant,
        machine,
        dialect,
        options,
    )
}

impl Job {
    /// Resolve the workbench coolant setting without planning toolpaths.
    pub fn workbench_coolant_status(
        material: &str,
        machine: &str,
        post: &str,
        coolant: &Coolant,
        air_via_m7: bool,
    ) -> Result<Value, String> {
        let machine = crate::catalogs::machine_profile(machine)?;
        let dialect = tcp::lookup(post).ok_or_else(|| format!("Unknown postprocessor {post}"))?;
        let options = tcp::Options {
            air_via_m7,
            ..tcp::Options::default()
        };
        Ok(json!(resolve_coolant(
            material,
            coolant,
            None,
            machine,
            dialect.as_ref(),
            &options,
        )))
    }
}

fn resolve_coolant(
    material: &str,
    coolant: &Coolant,
    post_override: Option<PostCoolant>,
    machine: &chipwise_tools::Machine,
    dialect: &dyn tcp::Dialect,
    options: &tcp::Options,
) -> CoolantSetting {
    let recommended = match coolant_effect(material, "carbide", CoolantMode::Flood).recommended {
        CoolantMode::Flood => PostCoolant::Flood,
        CoolantMode::Mist => PostCoolant::Mist,
        CoolantMode::Air => PostCoolant::Air,
        CoolantMode::Off => PostCoolant::Off,
    };
    let explicit = match coolant {
        Coolant::Auto => None,
        Coolant::Off => Some(PostCoolant::Off),
        Coolant::Flood => Some(PostCoolant::Flood),
        Coolant::Mist => Some(PostCoolant::Mist),
        Coolant::Air => Some(PostCoolant::Air),
    };
    let unsupported = [
        ("flood", ToolpathCoolant::Flood),
        ("mist", ToolpathCoolant::Mist),
        ("air", ToolpathCoolant::Air),
        ("off", ToolpathCoolant::Off),
    ]
    .into_iter()
    .filter_map(|(id, mode)| {
        let missing = coolant_unavailable(mode, machine, dialect, options)?;
        Some((
            id,
            unavailable_text(mode, missing, &machine.name, dialect.display_name()),
        ))
    })
    .collect();
    if let Some(value) = post_override.or(explicit) {
        let source = if post_override.is_some() {
            "override"
        } else {
            "job"
        };
        return CoolantSetting {
            value,
            source,
            recommended,
            reason: None,
            unsupported,
            fallback: None,
        };
    }

    let unavailable = coolant_unavailable(toolpath_coolant(recommended), machine, dialect, options);
    let value = match (unavailable.is_some(), recommended) {
        (false, _) => recommended,
        // For an air recommendation, keep the cut dry when air is unavailable.
        (true, PostCoolant::Air) => PostCoolant::Off,
        (true, _) => [PostCoolant::Mist, PostCoolant::Air, PostCoolant::Flood]
            .into_iter()
            .find(|&mode| {
                coolant_unavailable(toolpath_coolant(mode), machine, dialect, options).is_none()
            })
            .unwrap_or(PostCoolant::Off),
    };
    let mut reason = format!(
        "The {material} material profile recommends {}.",
        coolant_name(toolpath_coolant(recommended))
    );
    let fallback = unavailable.map(|missing| {
        CoolantCause::new(
            CoolantRequest::Automatic,
            toolpath_coolant(recommended),
            toolpath_coolant(value),
            missing,
            machine,
            dialect,
        )
    });
    if let Some(cause) = &fallback {
        reason.push_str(&format!(
            " {}. Automatic coolant uses {}.",
            cause.reason(),
            coolant_name(cause.actual)
        ));
    }
    CoolantSetting {
        value,
        source: "auto",
        recommended,
        reason: Some(reason),
        unsupported,
        fallback,
    }
}

pub(crate) fn toolpath_coolant(mode: PostCoolant) -> ToolpathCoolant {
    match mode {
        PostCoolant::Flood => ToolpathCoolant::Flood,
        PostCoolant::Mist => ToolpathCoolant::Mist,
        PostCoolant::Air => ToolpathCoolant::Air,
        PostCoolant::Off => ToolpathCoolant::Off,
    }
}

/// A coolant's plain name.
pub fn coolant_name(mode: ToolpathCoolant) -> &'static str {
    match mode {
        ToolpathCoolant::Flood => "flood",
        ToolpathCoolant::Mist => "mist",
        ToolpathCoolant::Air => "air blast",
        ToolpathCoolant::Off => "off",
        ToolpathCoolant::ThroughTool => "through-tool coolant",
    }
}

/// What does not declare a coolant, `None` when the machine and the post
/// both can give it.
pub(crate) fn coolant_unavailable(
    mode: ToolpathCoolant,
    machine: &chipwise_tools::Machine,
    dialect: &dyn tcp::Dialect,
    options: &tcp::Options,
) -> Option<CoolantMissing> {
    use chipwise_tools::Coolant as Capability;

    let capability = match mode {
        ToolpathCoolant::Flood => Some(Capability::Flood),
        ToolpathCoolant::Mist => Some(Capability::Mist),
        ToolpathCoolant::Air => Some(Capability::Air),
        ToolpathCoolant::Off => None,
        ToolpathCoolant::ThroughTool => Some(Capability::ThroughSpindle),
    };
    let machine_missing =
        capability.is_some_and(|capability| !machine.coolant.contains(&capability));
    let post_missing = dialect.coolant_code(mode, options).is_none();
    match (machine_missing, post_missing) {
        (true, true) => Some(CoolantMissing::Both),
        (true, false) => Some(CoolantMissing::Machine),
        (false, true) => Some(CoolantMissing::Post),
        (false, false) => None,
    }
}

fn unavailable_text(
    mode: ToolpathCoolant,
    missing: CoolantMissing,
    machine: &str,
    post: &str,
) -> String {
    let name = coolant_name(mode);
    match missing {
        CoolantMissing::Both => {
            format!("Neither the {machine} machine profile nor the {post} post declares {name}")
        }
        CoolantMissing::Machine => format!("The {machine} machine profile does not declare {name}"),
        CoolantMissing::Post => format!("The {post} post does not declare {name}"),
    }
}

pub(crate) fn post_options(job: &Job, coolant: PostCoolant) -> Result<PostOptions, String> {
    let mut options = job.post_options.clone();
    options.coolant = Some(coolant);
    options.validate()?;
    Ok(options)
}

pub(crate) fn setup_offset_override(job: &Job, _first: bool) -> Option<chipwise_post::WorkOffset> {
    job.post_options.work_offset
}

pub(crate) fn configure_setup(job: &Job, first: bool, setup: &mut Setup) {
    if let Some(offset) = setup_offset_override(job, first) {
        setup.work_offset = offset.code().into();
    }
}

pub(crate) fn effective_setups(job: &Job) -> Vec<Setup> {
    job.setups
        .iter()
        .cloned()
        .enumerate()
        .map(|(index, mut setup)| {
            configure_setup(job, index == 0, &mut setup);
            setup
        })
        .collect()
}

pub(crate) fn matches_tool(tool: &Value, allowed: &[String]) -> bool {
    allowed.iter().any(|key| {
        tool["id"].as_str() == Some(key)
            || key
                .strip_prefix('T')
                .and_then(|n| n.parse::<u64>().ok())
                .is_some_and(|number| tool["number"].as_u64() == Some(number))
    })
}

/// The standard 2 mm job uses the legacy recognition policy. Wider margins
/// also suggest an outside finish where the mesh qualifies.
pub(crate) fn has_side_stock(part: Bounds, stock: Bounds, up: [f64; 3]) -> bool {
    let (normal, _) = model_axis(up);
    (0..3).filter(|axis| *axis != normal).any(|axis| {
        part.min[axis] - stock.min[axis] > 2.0001 || stock.max[axis] - part.max[axis] > 2.0001
    })
}

/// The model axis an axis-aligned setup direction runs along, and whether
/// it points down that axis.
fn model_axis(up: [f64; 3]) -> (usize, bool) {
    let axis = (0..3)
        .max_by(|&a, &b| up[a].abs().total_cmp(&up[b].abs()))
        .unwrap_or(2);
    (axis, up[axis] < 0.)
}

pub(crate) fn stock_result(part: Bounds, stock: Bounds, up: [f64; 3]) -> String {
    let (normal, negative) = model_axis(up);
    let lo: [f64; 3] = std::array::from_fn(|i| (part.min[i] - stock.min[i]).max(0.));
    let hi: [f64; 3] = std::array::from_fn(|i| (stock.max[i] - part.max[i]).max(0.));
    let top = if negative { lo[normal] } else { hi[normal] };
    let mut sides = (0..3).filter(|i| *i != normal).flat_map(|i| [lo[i], hi[i]]);
    let first = sides.next().expect("stock has two transverse axes");
    let (min, max) = sides.fold((first, first), |(min, max), v| (min.min(v), max.max(v)));
    let side_text = if max - min < 1e-6 {
        crate::plan::r(max).to_string()
    } else {
        format!(
            "{}–{}",
            crate::plan::r(min).to_string(),
            crate::plan::r(max).to_string()
        )
    };
    format!(
        "Facing removes {} mm top; contour clears {side_text} mm sides",
        crate::plan::r(top).to_string()
    )
}

pub(crate) fn parameters(values: &Value, overrides: &serde_json::Map<String, Value>) -> Value {
    let mut params = serde_json::Map::new();
    let mappings = [
        ("spindle_rpm", "rpm", "rpm"),
        ("feed_mm_min", "feed", "mm/min"),
        ("plunge_mm_min", "plunge", "mm/min"),
        ("stepdown_mm", "stepdown", "mm"),
        ("stepover_mm", "stepover", "mm"),
        ("total_depth_mm", "totalDepth", "mm"),
        ("peck_mm", "peck", "mm"),
        ("stickout_mm", "stickout", "mm"),
        ("spring_passes", "springPasses", ""),
        ("passes", "passes", ""),
        ("finish_passes", "finishPasses", ""),
        ("finish_stepdown_mode", "finishStepdownMode", ""),
        ("finish_stepdown", "finishStepdown", "mm"),
        ("cycle", "cycle", ""),
        ("dwell", "dwell", "s"),
        ("rotary_extent", "rotaryExtent", ""),
        ("coolant", "coolant", ""),
        ("material", "material", ""),
        ("work_offset", "wcs", ""),
        ("tool", "tool", ""),
    ];
    for (key, name, unit) in mappings {
        if let Some(value) = values.get(key) {
            let source = values["sources"][key]
                .as_str()
                .unwrap_or_else(|| crate::cutting::CutRecipe::parameter_source(values, key));
            let mut field = json!({"value":value,"source":source,"unit":unit,"valid":true});
            if key == "coolant"
                && let Some(reason) = values["coolant_reason"].as_str()
            {
                field["reason"] = json!(reason);
            }
            if let Some(requested) = overrides.get(key) {
                field["calc"] = value.clone();
                field["value"] = requested.clone();
                field["source"] = json!("override");
            }
            if let Some(hints) = values["explanations"].as_array() {
                let hint_field = match key {
                    "spindle_rpm" => "rpm",
                    "stepdown_mm" => "doc_mm",
                    "stepover_mm" => "woc_mm",
                    _ => key,
                };
                let hints: Vec<_> = hints
                    .iter()
                    .filter(|hint| hint["field"] == hint_field)
                    .collect();
                if !hints.is_empty() {
                    field["explanations"] = json!(hints);
                }
            }
            params.insert(name.into(), field);
        }
    }
    for (key, value) in overrides {
        if key == crate::operation_targets::WORKBENCH_TARGETS {
            continue;
        }
        let name = mappings
            .iter()
            .find(|(raw, _, _)| raw == key)
            .map_or(key.as_str(), |(_, name, _)| *name);
        params
            .entry(name)
            .or_insert_with(|| json!({"value":value,"source":"override","valid":true}));
    }
    json!(params)
}

/// Keep authored targets anchored when the setup's work-zero translation changes.
pub(crate) fn reframe_geometry(
    operation: &Operation,
    current: &GeometryFrame,
    transform: &impl Fn([f64; 3]) -> [f64; 3],
) -> Result<Value, String> {
    let mut geometry = operation
        .geometry
        .clone()
        .ok_or("missing operation geometry")?;
    let Some(previous) = &operation.geometry_frame else {
        return Ok(geometry);
    };
    if previous.rotation != current.rotation {
        return Err(
            "the authored target was made with the setup turned another way; author it again in the current setup"
                .into(),
        );
    }
    if previous.origin_model == current.origin_model {
        return Ok(geometry);
    }
    let [dx, dy, dz] = transform(previous.origin_model);
    for name in ["floor_z", "top_z", "rim_z", "bore_top_z", "bottom_z"] {
        if let Some(value) = geometry[name].as_f64() {
            geometry[name] = json!(value + dz);
        }
    }
    let translate_xy = |point: &mut Value| {
        if let Some(values) = point.as_array_mut()
            && let [x, y] = values.as_mut_slice()
            && let Some((old_x, old_y)) = x.as_f64().zip(y.as_f64())
        {
            *x = json!(old_x + dx);
            *y = json!(old_y + dy);
        }
    };
    for key in ["a", "b"] {
        if let Some(point) = geometry.get_mut(key) {
            translate_xy(point);
        }
    }
    for center in geometry
        .get_mut("centers")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        translate_xy(center);
    }
    for point in geometry
        .get_mut("points")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        translate_xy(point);
    }
    let translate_loop = |contour: &mut Value| {
        for vertex in contour.as_array_mut().into_iter().flatten() {
            if let Some([x, y, _]) = vertex.as_array_mut().map(Vec::as_mut_slice)
                && let Some((old_x, old_y)) = x.as_f64().zip(y.as_f64())
            {
                *x = json!(old_x + dx);
                *y = json!(old_y + dy);
            }
        }
    };
    if let Some(outer) = geometry.get_mut("outer") {
        translate_loop(outer);
    }
    for hole in geometry
        .get_mut("holes")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        translate_loop(hole);
    }
    Ok(geometry)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Stock;

    #[test]
    fn automatic_flood_falls_back_to_mist_when_mist_and_air_are_available() {
        let mut machine = crate::catalogs::machine_profile(cutting::DEFAULT_MACHINE)
            .unwrap()
            .clone();
        machine.coolant = vec![chipwise_tools::Coolant::Air, chipwise_tools::Coolant::Mist];
        let dialect = tcp::lookup("linuxcnc").unwrap();
        let setting = coolant_setting(
            &Job::default(),
            &machine,
            dialect.as_ref(),
            &tcp::Options::default(),
        );
        assert_eq!(setting.value, PostCoolant::Mist);
        assert_eq!(
            setting.unsupported.keys().copied().collect::<Vec<_>>(),
            ["air", "flood"],
            "M7 is mist for this post, and the machine has no flood"
        );
        assert_eq!(setting.recommended, PostCoolant::Flood);
        assert_eq!(setting.source, "auto");
    }

    /// Automatic coolant that falls back says, typed, what does not declare
    /// the recommended coolant: the machine profile, the post or both, with
    /// the coolant asked for and the one used. Its line is the setting's
    /// reason. A recommendation that can be given, or a chosen coolant, has
    /// no fallback.
    #[test]
    fn automatic_coolant_fallback_types_what_is_missing() {
        use ToolpathCoolant as Mode;
        use chipwise_tools::Coolant::{Air, Flood, Mist};
        let generic = crate::catalogs::machine_profile(cutting::DEFAULT_MACHINE).unwrap();
        let name = generic.name.clone();
        let linuxcnc = tcp::lookup("linuxcnc").unwrap();
        let air_via_m7 = tcp::Options {
            air_via_m7: true,
            ..tcp::Options::default()
        };
        let resolve = |material: &str,
                       coolant: Coolant,
                       declared: &[chipwise_tools::Coolant],
                       options: &tcp::Options| {
            let mut machine = generic.clone();
            machine.coolant = declared.to_vec();
            resolve_coolant(
                material,
                &coolant,
                None,
                &machine,
                linuxcnc.as_ref(),
                options,
            )
        };
        let default = Job::default().material;
        let defaults = tcp::Options::default();
        for (material, declared, selected, actual, missing, reason) in [
            (
                default.as_str(),
                &[Air, Mist][..],
                Mode::Flood,
                Mode::Mist,
                CoolantMissing::Machine,
                format!(
                    "The {default} material profile recommends flood. The {name} machine profile does not declare flood. Automatic coolant uses mist."
                ),
            ),
            (
                "acetal",
                &[Flood, Mist, Air][..],
                Mode::Air,
                Mode::Off,
                CoolantMissing::Post,
                "The acetal material profile recommends air blast. The LinuxCNC post does not declare air blast. Automatic coolant uses off."
                    .into(),
            ),
            (
                "acetal",
                &[Flood, Mist][..],
                Mode::Air,
                Mode::Off,
                CoolantMissing::Both,
                format!(
                    "The acetal material profile recommends air blast. Neither the {name} machine profile nor the LinuxCNC post declares air blast. Automatic coolant uses off."
                ),
            ),
        ] {
            let setting = resolve(material, Coolant::Auto, declared, &defaults);
            let cause = setting.fallback.expect(&reason);
            assert_eq!(
                (cause.selected, cause.actual, cause.missing),
                (selected, actual, missing),
                "{reason}"
            );
            assert_eq!(cause.request, CoolantRequest::Automatic, "{reason}");
            assert_eq!(toolpath_coolant(setting.value), actual, "{reason}");
            assert_eq!(setting.reason.as_deref(), Some(reason.as_str()));
            assert_eq!((cause.operation, cause.setup), (None, None), "{reason}");
        }
        // What hosts read: the cause's own fields, not the reason.
        let cause = resolve(&default, Coolant::Auto, &[Air, Mist], &defaults)
            .fallback
            .unwrap();
        assert_eq!(
            serde_json::to_value(&cause).unwrap(),
            json!({"request":"automatic", "selected":"flood", "actual":"mist",
                "missing":"machine", "machine":name, "post":"LinuxCNC"})
        );
        let air = resolve("acetal", Coolant::Auto, &[Air], &air_via_m7);
        assert!(air.fallback.is_none());
        assert_eq!(air.value, PostCoolant::Air);
        // A chosen coolant the post lacks is posted off, and said so, as
        // each toolpath is published.
        let chosen = resolve("acetal", Coolant::Air, &[Air], &defaults);
        assert!(chosen.fallback.is_none() && chosen.reason.is_none());
    }

    #[test]
    fn stock_kinds_produce_checked_physical_bounds() {
        let part = Bounds {
            min: [-5., -6., 0.],
            max: [5., 6., 8.],
        };
        let relative: Stock = serde_json::from_value(json!({"kind":"relative",
            "xMin":2.,"xMax":5.,"yMin":5.,"yMax":0.,"zMin":0.,"zMax":3.}))
        .unwrap();
        assert_eq!(
            relative.bounds(part).unwrap(),
            Bounds {
                min: [-7., -11., 0.],
                max: [10., 6., 11.]
            }
        );
        let centered: Stock =
            serde_json::from_value(json!({"kind":"fixed","size":[12.,14.,10.]})).unwrap();
        let at: Stock = serde_json::from_value(json!({"kind":"bounds",
            "min":[-6.,-7.,-1.],"max":[6.,7.,9.]}))
        .unwrap();
        assert_eq!(centered.bounds(part).unwrap(), at.bounds(part).unwrap());
        // A fixed box placed 1 mm above the part's top and flush with its
        // left side.
        let placed: Stock = serde_json::from_value(json!({"kind":"fixed","size":[12.,14.,10.],
            "place":[{"fromMin":0.},"center",{"fromMax":1.}]}))
        .unwrap();
        assert_eq!(
            placed.bounds(part).unwrap(),
            Bounds {
                min: [-5., -7., -1.],
                max: [7., 7., 9.]
            }
        );
        let saved: Stock =
            serde_json::from_value(serde_json::to_value(&relative).unwrap()).unwrap();
        assert_eq!(saved, relative);
        // Too small, or a negative offset, is refused.
        let small: Stock =
            serde_json::from_value(json!({"kind":"fixed","size":[8.,14.,10.]})).unwrap();
        assert!(small.bounds(part).is_err());
        assert!(Stock::grown([-1., 0., 0.], [0.; 3]).bounds(part).is_err());
        assert!(serde_json::from_value::<Stock>(json!({"mode":"offset","sides":2.})).is_err());
    }

    #[test]
    fn round_stock_is_fixed_or_grown_around_the_part() {
        let part = Bounds {
            min: [0., -3., -4.],
            max: [20., 3., 4.],
        };
        let grown: Stock = serde_json::from_value(json!({"kind":"round","axis":"x",
            "diameter":{"grow":1.},"length":{"grow":2.}}))
        .unwrap();
        let bar = grown.bar(part).unwrap().unwrap();
        assert_eq!(bar.start, [-2., 0., 0.]);
        assert_eq!(bar.end, [22., 0., 0.]);
        // The circle round the 6 x 8 section, plus 1 mm all round.
        assert!((bar.radius - 6.).abs() < 1e-12);
        let fixed: Stock = serde_json::from_value(json!({"kind":"round","axis":"x",
            "diameter":{"fixed":10.},"length":{"fixed":30.}}))
        .unwrap();
        let bar = fixed.bar(part).unwrap().unwrap();
        assert_eq!((bar.start[0], bar.end[0], bar.radius), (-5., 25., 5.));
        let thin: Stock = serde_json::from_value(json!({"kind":"round","axis":"x",
            "diameter":{"fixed":7.},"length":{"grow":0.}}))
        .unwrap();
        assert!(thin.bar(part).unwrap_err().contains("narrower"));
        let short: Stock = serde_json::from_value(json!({"kind":"round","axis":"x",
            "diameter":{"fixed":10.},"length":{"fixed":19.}}))
        .unwrap();
        assert!(short.bar(part).unwrap_err().contains("shorter"));
    }

    #[test]
    fn authoring_frame_preserves_cuts_after_rezeroing() {
        let operation = Operation {
            geometry: Some(json!({"centers":[[1.,2.]],"top_z":0.,"bottom_z":-8.,"diameter":4.})),
            geometry_frame: Some(GeometryFrame {
                rotation: crate::SetupAxes::default().rows().unwrap(),
                origin_model: [4., 5., 6.],
            }),
            ..Operation::new(crate::spec::OpKind::Holes)
        };
        let current = GeometryFrame {
            rotation: crate::SetupAxes::default().rows().unwrap(),
            origin_model: [1., 2., 3.],
        };
        let transform =
            |p: [f64; 3]| std::array::from_fn(|axis| p[axis] - current.origin_model[axis]);
        assert_eq!(
            reframe_geometry(&operation, &current, &transform).unwrap(),
            json!({"centers":[[4.,5.]],"top_z":3.,"bottom_z":-5.,"diameter":4.})
        );
        let facing = Operation {
            geometry: Some(json!({"floor_z":-1.})),
            ..operation
        };
        assert_eq!(
            reframe_geometry(&facing, &current, &transform).unwrap(),
            json!({"floor_z":2.})
        );
    }
}

pub(crate) fn rigid_tap_param(enabled: bool) -> Value {
    json!({"value":enabled,"source":"job","valid":true})
}
