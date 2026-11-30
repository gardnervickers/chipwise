//! Operation preferences and effective settings shared by job JSON and lowering.
use chipwise_feeds::surface_finish::{FinishSurface, RaRequest, RaToolGeometry, stepover_for_ra};
use serde::{Deserialize, Deserializer, Serialize, de};
use serde_json::{Map, Value, json};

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

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct OperationPreferences {
    pub pocket_roughing: Option<String>,
    pub max_engagement_pct: Option<f64>,
    pub finish_allowance: FinishAllowance,
    pub cut_direction: Option<String>,
    pub auto_chamfer: bool,
    pub plastic_finish: Option<bool>,
}

impl OperationPreferences {
    pub(crate) fn validate(&self) -> Result<(), String> {
        let (walls, floors) = self.finish_allowance.values();
        if [walls, floors]
            .into_iter()
            .any(|mm| !mm.is_finite() || mm < 0.)
        {
            return Err("finish allowances must be finite and nonnegative".into());
        }
        if let Some(strategy) = &self.pocket_roughing {
            enum_value(
                &json!(strategy),
                "pocketRoughing",
                &["adaptive", "offset", "zigzag"],
            )?;
        }
        if let Some(direction) = &self.cut_direction {
            enum_value(
                &json!(direction),
                "cutDirection",
                &["climb", "conventional"],
            )?;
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
    #[serde(deserialize_with = "face_ids")]
    pub faces: Vec<u64>,
    #[serde(deserialize_with = "edge_ids")]
    pub edges: Vec<String>,
    pub features: Vec<String>,
    pub filter: Option<TargetFilter>,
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
    pub fn set(&mut self, key: &str, value: Value, source: &str) {
        self.values[key] = value.clone();
        let mut tagged = json!({"value": value, "source": source, "valid": true});
        if let Some(unit) = unit(key) {
            tagged["unit"] = json!(unit);
        }
        self.tags.insert(key.into(), tagged);
    }

    pub fn resolve(&mut self, key: &str, wanted: &Value, job: &Value, fallback: Value) {
        if let Some(value) = wanted.get(key) {
            self.set(key, value.clone(), "override");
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
                && matches!(
                    key.as_str(),
                    "spindle_rpm"
                        | "feed_mm_min"
                        | "plunge_mm_min"
                        | "stepdown_mm"
                        | "stepover_mm"
                        | "peck_mm"
                        | "tool"
                        | "pitch_mm"
                )
            {
                if let Some(requested) = wanted.get(key) {
                    self.set(key, requested.clone(), "override");
                    if let Some(tag) = self.tags.get_mut(key) {
                        tag["calc"] = value.clone();
                    }
                } else {
                    self.set(key, value.clone(), "calc");
                }
            }
        }
        Value::Object(self.tags)
    }
}

fn unit(key: &str) -> Option<&'static str> {
    if key.ends_with("_mm_min") {
        Some("mm/min")
    } else if key.ends_with("_mm") {
        Some("mm")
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

pub(crate) fn specialized(key: &str) -> bool {
    matches!(
        key,
        "strategy"
            | "max_engagement_pct"
            | "cut_direction"
            | "pattern"
            | "pass_angle_deg"
            | "linking"
            | "surface_finish_ra"
            | "finish_strategy"
            | "floor_z_mm"
            | "tabs"
            | "width_mm"
            | "angle_deg"
    )
}

/// Configure strategy before sizing feeds so path and cutting data use the same engagement.
pub(crate) fn roughing(
    built: &mut Value,
    kind: &str,
    tool: &Value,
    settings: &mut Settings,
    wanted: &Value,
    prefs: &Value,
) -> Result<Option<f64>, String> {
    settings.resolve(
        "strategy",
        wanted,
        &prefs["pocketRoughing"],
        json!("automatic"),
    );
    settings.resolve(
        "max_engagement_pct",
        wanted,
        &prefs["maxEngagementPct"],
        json!(50.),
    );
    let strategy = enum_value(
        &settings.values["strategy"],
        "strategy",
        &["automatic", "raster", "adaptive", "offset", "zigzag"],
    )?;
    let diameter = tool["diameter"].as_f64().ok_or("tool needs a diameter")?;
    let cap = diameter * engagement_percent(&settings.values["max_engagement_pct"])? / 100.;
    let climb = settings.values["cut_direction"] == "climb";
    if kind == "roughing" {
        // Preserve the target mesh shadow at each depth. Simplifying it by a
        // fraction of wall allowance can hide entire narrow, deep stock features.
        built["contour_tolerance_mm"] = json!(0.0);
        built["clockwise"] = json!(climb);
        let supported = cap.min(diameter / 2.);
        let width = match wanted.get("stepover_mm") {
            Some(value) => value
                .as_f64()
                .filter(|w| w.is_finite() && *w > 0.)
                .ok_or("stepover_mm must be a finite positive number")?,
            None => supported,
        };
        if width > supported {
            return Err(format!("stepover exceeds max engagement ({supported} mm)"));
        }
        crate::strategy::configure(built, strategy, width, climb);
        return Ok(Some(supported));
    } else if strategy == "adaptive" {
        let angle = (1. - cap.min(diameter / 2.) / (diameter / 2.))
            .acos()
            .to_degrees();
        built["kind"] = json!("adaptive_pocket");
        built["path_strategy"] = json!(crate::strategy::ENGAGEMENT_FRONT);
        built["max_engagement_deg"] = json!(angle);
        built["cutting_sense"] = json!(if climb { "climb" } else { "conventional" });
    } else {
        built["boundary_clockwise"] = json!(climb);
        if strategy == "offset" {
            built["offset_coverage_margin_mm"] = json!(0.01);
        }
    }
    Ok(Some(cap))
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
    let result = stepover_for_ra(&RaRequest {
        target_ra_um,
        tool: RaToolGeometry {
            diameter_mm,
            flutes,
            corner_radius_mm: tool["corner_radius"].as_f64(),
            ballnose: tool["type"] == "ball_mill",
        },
        surface,
        real_world_factor: None,
    })
    .map_err(|error| error.to_string())?;
    settings.set("surface_finish_ra", target.clone(), "override");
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
        calculated["spindle_rpm"].as_f64(),
    ) {
        calculated["feed_mm_min"] =
            json!(feed.min(result.max_feed_per_tooth_mm * rpm * f64::from(flutes)));
    }
    calculated["surface_finish"] = json!(result);
    Ok(())
}
