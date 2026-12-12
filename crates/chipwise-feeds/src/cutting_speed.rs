//! Operation-specific automatic speed resolution from frozen technical tables.
use crate::drill_feeds::python_g;
use crate::models::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{f64::consts::PI, sync::OnceLock};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AutomaticSpeedResolution {
    pub surface_speed_m_min: Range,
    pub source_range_m_min: Range,
    pub source: String,
    pub strategy_scale: f64,
    pub min_rpm: f64,
    pub max_rpm: f64,
    pub rpm_cap: Option<f64>,
    pub machine_limited: bool,
    pub basis: String,
    pub reference_urls: Vec<String>,
    pub machine_surface_speed_scale: f64,
    pub below_source_minimum: bool,
    pub warnings: Vec<String>,
}
impl AutomaticSpeedResolution {
    pub(crate) fn messages(&self) -> (Vec<String>, Vec<Cause>) {
        let mut warnings = self.warnings.clone();
        let mut causes = Vec::new();
        if let Some(cause) = Cause::spindle_limit(
            self.max_rpm,
            self.surface_speed_m_min.maximum,
            self.source_range_m_min.minimum,
        ) {
            cause.emit(&mut warnings, &mut causes);
        }
        (warnings, causes)
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AutomaticSpeedOptions {
    pub surface_speed: Option<Range>,
    pub rpm_cap: Option<f64>,
}
fn data() -> &'static Value {
    static TABLE: OnceLock<Value> = OnceLock::new();
    TABLE.get_or_init(|| {
        serde_json::from_str(include_str!("tables/generic_drilling_speeds.json"))
            .expect("bundled drill speed table")
    })
}
/// The drill table's lowest surface speed, in m/min before any process or
/// coolant derate, for a material that work-hardens when a drill rubs:
/// austenitic stainless steel.
pub(crate) fn drill_table_minimum(profiles: &ProfileSnapshot) -> Option<f64> {
    let material = profiles.material.name.to_lowercase();
    if !material.starts_with("stainless") {
        return None;
    }
    let pair = &data()["materials"][material][profiles.tool.tool_material.to_lowercase()];
    let scale = profiles
        .strategy
        .as_ref()
        .map_or(1.0, |strategy| strategy.surface_speed_scale);
    pair[0].as_f64().map(|minimum| minimum * scale)
}

pub fn resolve_automatic_surface_speed(
    profiles: &ProfileSnapshot,
    options: &AutomaticSpeedOptions,
) -> Result<AutomaticSpeedResolution, FeedsError> {
    resolve_adjusted_automatic_surface_speed(profiles, options, |range| range)
}

pub(crate) fn resolve_adjusted_automatic_surface_speed(
    profiles: &ProfileSnapshot,
    options: &AutomaticSpeedOptions,
    adjust_source: impl FnOnce(Range) -> Range,
) -> Result<AutomaticSpeedResolution, FeedsError> {
    profiles.validate()?;
    let machine = &profiles.machine;
    let tool = &profiles.tool;
    let material = &profiles.material;
    let strategy = profiles
        .strategy
        .as_ref()
        .ok_or_else(|| FeedsError::new("automatic speed requires an explicit strategy"))?;
    let facing_endmill = strategy.name == "facing"
        && ["flat_endmill", "single_flute_endmill", "bullnose_endmill"]
            .contains(&tool.family.as_str());
    if !["drill", "spot_drill", "face_mill"].contains(&tool.family.as_str()) && !facing_endmill {
        return Err(FeedsError::new(
            "automatic speed resolver supports drills, face mills and end mills used for facing",
        ));
    }
    for (name, value) in [
        ("diameter_mm", Some(tool.diameter_mm)),
        ("min_rpm", Some(machine.min_rpm)),
        ("max_rpm", Some(machine.max_rpm)),
        ("rpm_cap", options.rpm_cap),
        (
            "strategy.surface_speed_scale",
            Some(strategy.surface_speed_scale),
        ),
    ] {
        if value.is_some_and(|v| !v.is_finite() || v <= 0.0) {
            return Err(FeedsError::new(format!(
                "{name} must be finite and positive"
            )));
        }
    }
    let high_rpm = options
        .rpm_cap
        .map_or(machine.max_rpm, |cap| machine.max_rpm.min(cap));
    if high_rpm < machine.min_rpm {
        return Err(FeedsError::new(
            "RPM cap/machine maximum is below the machine minimum",
        ));
    }
    let stored = tool
        .material_overrides
        .get(&material.name.to_lowercase())
        .and_then(|entry| entry.surface_speed_m_min);
    let selected = options.surface_speed.or(stored);
    let generic = selected.is_none();
    let mut basis = "supplied_cutting_data".to_string();
    let mut references = Vec::new();
    let mut warnings = Vec::new();
    let (selected, source) = if let Some(value) = selected {
        (
            value,
            if options.surface_speed.is_some() {
                "explicit"
            } else {
                "tool_material_override"
            },
        )
    } else if ["drill", "spot_drill"].contains(&tool.family.as_str()) {
        let table = data();
        let mn = material.name.to_lowercase();
        let tm = tool.tool_material.to_lowercase();
        let pair = &table["materials"][&mn][&tm];
        if pair.is_null() {
            return Err(FeedsError::new(format!(
                "no generic drilling speed data for {mn} with {tm} drills"
            ))
            .with_kind("MissingDrillingSpeed"));
        }
        basis = "generic_drill_technical_table".into();
        references.push(
            table["row_references"][&mn][&tm]
                .as_str()
                .or_else(|| table["references"][&tm].as_str())
                .unwrap()
                .to_string(),
        );
        if let Some(note) = table["row_notes"][&mn].as_str() {
            warnings.push(note.into());
        }
        if tool.family == "spot_drill" {
            warnings.push("Spot drilling uses a generic drill-speed baseline; engaged tip diameter is not modeled.".into());
        }
        if ["acetal", "machinable_wax"].contains(&mn.as_str()) {
            basis = "generic_plastics_proxy".into();
            warnings.push("Drilling speed uses a broad plastics baseline; grade and heat removal are not modeled.".into());
        }
        if mn == "cast_iron" && tm == "carbide" {
            basis = "generic_cast_iron_proxy".into();
            warnings.push("Generic carbide cast-iron speed uses the malleable-cast table group; actual grade is not resolved.".into());
        }
        (
            Range {
                minimum: pair[0].as_f64().unwrap(),
                maximum: pair[1].as_f64().unwrap(),
            },
            "generic_drilling",
        )
    } else {
        let tooling = material
            .tooling
            .get(&tool.tool_material.to_lowercase())
            .ok_or_else(|| {
                FeedsError::new("no generic facing speed data for this material/tool material")
            })?;
        basis = "material_milling_speed_profile".into();
        warnings.push("Facing speed uses generic material/tool-material milling data; insert grade and geometry are not modeled.".into());
        (tooling.surface_speed_m_min, "generic_facing")
    };
    if generic {
        warnings.push("Generic cutting-speed starting values; tool-specific data or an optional override takes precedence.".into());
    }
    if [selected.minimum, selected.maximum]
        .iter()
        .any(|v| !v.is_finite() || *v <= 0.0)
    {
        return Err(FeedsError::new(
            "surface-speed bounds must be finite and positive",
        ));
    }
    let scale = if options.surface_speed.is_some() {
        1.0
    } else {
        strategy.surface_speed_scale
    };
    let machine_scale = if generic {
        machine.surface_speed_scale
    } else {
        1.0
    };
    if !machine_scale.is_finite() || machine_scale <= 0.0 {
        return Err(FeedsError::new(
            "machine.surface_speed_scale must be finite and positive",
        ));
    }
    let source_range = adjust_source(Range {
        minimum: selected.minimum * scale,
        maximum: selected.minimum.max(selected.maximum * machine_scale) * scale,
    });
    let factor = PI * tool.diameter_mm / 1000.0;
    let mut low = source_range.minimum.max(machine.min_rpm * factor);
    let high = source_range.maximum.min(high_rpm * factor);
    if [
        factor,
        source_range.minimum,
        source_range.maximum,
        low,
        high,
    ]
    .iter()
    .any(|v| !v.is_finite() || *v <= 0.0)
    {
        return Err(FeedsError::new(
            "automatic speed bounds are outside the finite numeric range",
        ));
    }
    let below = generic && high >= machine.min_rpm * factor && high < source_range.minimum;
    if below {
        low = high;
        warnings.push("Spindle/RPM cap limits speed below the generic starting range; using the reachable maximum.".into());
    }
    let floor_speed = machine.min_rpm * factor;
    if low > high
        && generic
        && ["drill", "spot_drill"].contains(&tool.family.as_str())
        && floor_speed > source_range.maximum
    {
        let mut steps = Vec::new();
        if tool.tool_material.to_lowercase() == "hss" {
            steps.push("use a carbide drill");
        }
        steps.extend([
            "mill the hole with an end mill",
            "or enter a cutting speed to run it at the spindle's minimum anyway",
        ]);
        return Err(FeedsError::new(format!("A {} mm {} drill in {} should turn at most {:.0} rpm ({:.1} m/min), but the spindle's minimum is {:.0} rpm, {:.0}% faster. Cutting-speed range does not overlap the machine's RPM limits: {}.",python_g(tool.diameter_mm),tool.tool_material.to_uppercase(),material.name,source_range.maximum/factor,source_range.maximum,machine.min_rpm,floor_speed/source_range.maximum*100.0-100.0,steps.join(", "))).with_kind("DrillBelowSpindleMinimum"));
    }
    if low > high {
        return Err(FeedsError::new(
            "cutting-speed range does not overlap machine RPM limits and optional RPM cap",
        ));
    }
    Ok(AutomaticSpeedResolution {
        surface_speed_m_min: Range {
            minimum: low,
            maximum: high,
        },
        source_range_m_min: source_range,
        source: source.into(),
        strategy_scale: scale,
        min_rpm: machine.min_rpm,
        max_rpm: high_rpm,
        rpm_cap: options.rpm_cap,
        machine_limited: low != source_range.minimum || high != source_range.maximum,
        basis,
        reference_urls: references,
        machine_surface_speed_scale: machine_scale,
        below_source_minimum: below,
        warnings,
    })
}
