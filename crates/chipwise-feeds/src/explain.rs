//! Numeric readouts and their provenance for CAM inspectors.
use crate::calculator::{
    resolve_defaults, CalculationOptions, CalculationOutcome, DefaultOptions, DefaultResolution,
};
use crate::coolant::{coolant_effect, CoolantMode};
use crate::engine::{deflection_limit, spindle_capability, stress_limit};
use crate::intent::CutIntent;
use crate::models::*;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, f64::consts::PI};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LimitKind {
    MaterialSpeed,
    MachineMaxRpm,
    MachineMinRpm,
    MachineSpindleRange,
    MachineMaxFeed,
    MachineAcceleration,
    SpindlePower,
    SpindleTorque,
    ToolDeflection,
    BendingStress,
    ChiploadRange,
    ChipThinning,
    RaTarget,
    SurfaceCusp,
    ToolLife,
    Coolant,
    IntentPreset,
    UserOverride,
    StockOrGeometry,
    CuttingForce,
    Thrust,
    CycleTime,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Explanation {
    pub field: String,
    pub value: f64,
    pub unit: String,
    pub limited_by: LimitKind,
    pub text: String,
    pub source: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExplainRequest {
    pub outcome: Option<CalculationOutcome>,
    pub result: Option<CutResult>,
    pub profiles: ProfileSnapshot,
    pub options: CalculationOptions,
    pub intent: Option<CutIntent>,
    pub coolant: Option<CoolantMode>,
}

/// Explain a calculated cut, or its best modeled attempt when it was refused.
/// Supplying the outcome preserves the effective machine, limits and defaults.
pub fn explain_cut(input: &ExplainRequest) -> Result<Vec<Explanation>, FeedsError> {
    match (&input.outcome, &input.result) {
        (Some(outcome), None) => explain_outcome(
            outcome,
            &input.profiles,
            &input.options,
            input.intent,
            input.coolant,
        ),
        (None, Some(result)) => {
            let profiles = &input.profiles;
            let options = &input.options;
            let defaults = resolve_defaults(
                profiles,
                &DefaultOptions {
                    surface_speed: options.surface_speed,
                    chipload: options.chipload,
                },
            )?;
            Ok(ExplainContext {
                result,
                profiles,
                options,
                request: None,
                defaults: &defaults,
                intent: input.intent,
                coolant: input.coolant,
                warnings: &result.warnings,
            }
            .explain())
        }
        _ => Err(FeedsError::new("supply exactly one of outcome and result")),
    }
}

pub(crate) fn explain_outcome(
    outcome: &CalculationOutcome,
    profiles: &ProfileSnapshot,
    options: &CalculationOptions,
    intent: Option<CutIntent>,
    coolant: Option<CoolantMode>,
) -> Result<Vec<Explanation>, FeedsError> {
    let Some(result) = outcome.result.as_ref().or(outcome.best_attempt.as_ref()) else {
        return Ok(Vec::new());
    };
    Ok(ExplainContext {
        result,
        profiles,
        options,
        request: Some(&outcome.request),
        defaults: &outcome.defaults,
        intent,
        coolant,
        warnings: &outcome.warnings,
    }
    .explain())
}

pub(crate) fn explain_evaluated_cut(
    result: &CutResult,
    request: &RecommendationRequest,
) -> Vec<Explanation> {
    ExplainContext {
        result,
        profiles: &request.profiles,
        options: &CalculationOptions {
            doc_mm: request.constraints.doc_mm,
            woc_mm: request.constraints.woc_mm,
            ..CalculationOptions::default()
        },
        request: Some(request),
        defaults: &BTreeMap::new(),
        intent: None,
        coolant: None,
        warnings: &result.warnings,
    }
    .explain()
}

struct ExplainContext<'a> {
    result: &'a CutResult,
    profiles: &'a ProfileSnapshot,
    options: &'a CalculationOptions,
    request: Option<&'a RecommendationRequest>,
    defaults: &'a BTreeMap<String, DefaultResolution>,
    intent: Option<CutIntent>,
    coolant: Option<CoolantMode>,
    warnings: &'a [String],
}

#[derive(Clone)]
struct Reason {
    kind: LimitKind,
    source: &'static str,
    text: String,
}

impl Reason {
    fn new(kind: LimitKind, source: &'static str, text: impl Into<String>) -> Self {
        Self {
            kind,
            source,
            text: text.into(),
        }
    }

    fn readout(&self, field: &str, value: f64, unit: &str, detail: impl AsRef<str>) -> Explanation {
        let detail = detail.as_ref();
        let text = if detail.is_empty() {
            format!("{} {unit}. {}", readable(value), self.text)
        } else {
            format!("{} {unit}. {} {detail}", readable(value), self.text)
        };
        Explanation {
            field: field.into(),
            value,
            unit: unit.into(),
            limited_by: self.kind,
            text,
            source: self.source.into(),
        }
    }
}

fn readable(value: f64) -> String {
    if value != 0.0 && value.abs() < 0.00005 {
        return format!("{value:.2e}");
    }
    format!("{value:.4}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_owned()
}

impl ExplainContext<'_> {
    fn effective_profiles(&self) -> &ProfileSnapshot {
        self.request
            .map_or(self.profiles, |request| &request.profiles)
    }

    fn dfn_limit(&self) -> Option<f64> {
        if let Some(request) = self.request {
            return deflection_limit(&request.constraints, &request.profiles.tool);
        }
        let tool = &self.profiles.tool;
        Some(self.options.max_deflection_mm.unwrap_or_else(|| {
            tool.max_deflection_mm
                * self
                    .profiles
                    .strategy
                    .as_ref()
                    .map_or(1.0, StrategyProfile::resolved_deflection_scale)
        }))
    }

    fn cap_period(&self, label: &str, actual: f64, limit: Option<f64>, unit: &str) -> String {
        match limit {
            Some(limit) if actual > limit => {
                format!("{label} exceeds the {} {unit} limit.", readable(limit),)
            }
            Some(limit) => format!(
                "{label} uses {}% of the {} {unit} limit.",
                readable(100.0 * actual / limit),
                readable(limit)
            ),
            None => format!("{label} is estimated from the modeled cut."),
        }
    }

    fn physics_reason(&self, key: &str) -> Option<Reason> {
        use LimitKind::*;
        let result = self.result;
        let profiles = self.effective_profiles();
        let machine = &profiles.machine;
        let constraints = self.request.map(|request| &request.constraints);
        let reason = match key {
            "feed" => Reason::new(
                MachineMaxFeed,
                "constraint_utilization.feed",
                format!(
                    "The machine's feed limit is {} mm/min.",
                    readable(machine.max_feed_mm_min)
                ),
            ),
            "power" => Reason::new(
                SpindlePower,
                "constraint_utilization.power",
                self.cap_period(
                    "Spindle power",
                    result.power_kw,
                    Some(self.power_limit()),
                    "kW",
                ),
            ),
            "torque" => Reason::new(
                SpindleTorque,
                "constraint_utilization.torque",
                self.cap_period(
                    "Spindle torque",
                    result.torque_nm,
                    Some(result.available_torque_nm),
                    "N m",
                ),
            ),
            "deflection" => Reason::new(
                ToolDeflection,
                "constraint_utilization.deflection",
                format!(
                    "The {} mm tool bends {} mm at this cut. The allowed deflection is {} mm.",
                    readable(profiles.tool.diameter_mm),
                    readable(result.deflection_mm),
                    readable(self.dfn_limit()?)
                ),
            ),
            "bending_stress" => Reason::new(
                BendingStress,
                "constraint_utilization.bending_stress",
                self.cap_period(
                    "Tool bending stress",
                    result.bending_stress_mpa,
                    self.request
                        .and_then(stress_limit)
                        .or(self.options.max_bending_stress_mpa)
                        .or_else(|| limit_from_utilization(result, key, result.bending_stress_mpa)),
                    "MPa",
                ),
            ),
            "cutting_force" => Reason::new(
                CuttingForce,
                "constraint_utilization.cutting_force",
                self.cap_period(
                    "Cutting force",
                    result.cutting_force_n,
                    constraints
                        .and_then(|c| c.max_cutting_force_n)
                        .or_else(|| limit_from_utilization(result, key, result.cutting_force_n)),
                    "N",
                ),
            ),
            "thrust" => Reason::new(
                Thrust,
                "constraint_utilization.thrust",
                self.cap_period(
                    "Axial thrust",
                    result.thrust_force_n?,
                    machine.max_thrust_n,
                    "N",
                ),
            ),
            "cusp" => {
                let cusp = result.surface_diagnostics.as_ref()?;
                Reason::new(
                    SurfaceCusp,
                    "constraint_utilization.cusp",
                    self.cap_period(
                        "Predicted cusp height",
                        cusp["max_cusp_height_mm"].as_f64()?,
                        constraints
                            .and_then(|c| c.max_cusp_height_mm)
                            .or(self.options.max_cusp_height_mm),
                        "mm",
                    ),
                )
            }
            "tool_life" => {
                let life = result.surface_diagnostics.as_ref()?["relative_tool_life"].as_f64()?;
                let minimum = constraints
                    .and_then(|c| c.min_relative_tool_life)
                    .or(self.options.min_relative_tool_life)?;
                Reason::new(
                    ToolLife,
                    "constraint_utilization.tool_life",
                    format!(
                        "The modeled relative tool life is {}, with a requested minimum of {}.",
                        readable(life),
                        readable(minimum),
                    ),
                )
            }
            _ => return None,
        };
        Some(reason)
    }

    fn power_limit(&self) -> f64 {
        let machine = &self.effective_profiles().machine;
        spindle_capability(machine, self.result.rpm).1 * machine.power_scale
    }

    fn physical_bound(&self, relevant: &[&str]) -> Option<Reason> {
        // The engine reports the three closest limits, which may all have
        // ample headroom. Use them for ordering and check utilization before
        // claiming a cut is near a limit.
        self.result
            .limiting_constraints
            .iter()
            .map(String::as_str)
            .chain(relevant.iter().copied())
            .filter(|key| relevant.contains(key))
            .filter(|key| {
                self.result
                    .constraint_utilization
                    .get(*key)
                    .is_some_and(|v| *v >= 0.98)
            })
            .find_map(|key| self.physics_reason(key))
    }

    fn range_reason(&self, speed: bool, unit: &str) -> Reason {
        use LimitKind::*;
        let (key, explicit, field, default_kind) = if speed {
            (
                "surface_speed",
                self.options.surface_speed,
                "Surface speed",
                MaterialSpeed,
            )
        } else {
            ("chipload", self.options.chipload, "Chipload", ChiploadRange)
        };
        let default = self.defaults.get(key);
        let effective = self
            .request
            .map(|request| {
                if speed {
                    request.constraints.surface_speed_m_min
                } else {
                    request.constraints.chipload_mm
                }
            })
            .or(explicit)
            .or(default.map(|d| d.final_range));
        let (kind, source, why) = if let Some(mode) = self.coolant {
            let profiles = self.effective_profiles();
            let effect =
                coolant_effect(&profiles.material.name, &profiles.tool.tool_material, mode);
            let scale = if speed {
                effect.speed_scale
            } else {
                effect.chipload_scale
            };
            if scale != 1.0 {
                (
                    Coolant,
                    "coolant_effect",
                    format!(
                        "the coolant adjustment scales the range by {}",
                        readable(scale)
                    ),
                )
            } else {
                self.range_source(key, explicit, default_kind)
            }
        } else {
            self.range_source(key, explicit, default_kind)
        };
        let mut text = match effective {
            Some(range) => format!(
                "{field} comes from the {}–{} {unit} range. {}.",
                readable(range.minimum),
                readable(range.maximum),
                start_sentence(&why),
            ),
            None => format!("{field} comes from the modeled cut."),
        };
        if let Some(note) = default.and_then(|d| d.note.as_deref()) {
            text.push(' ');
            text.push_str(note);
        }
        Reason::new(kind, source, text)
    }

    fn range_source(
        &self,
        key: &str,
        explicit: Option<Range>,
        kind: LimitKind,
    ) -> (LimitKind, &'static str, String) {
        if explicit.is_some() {
            return (
                LimitKind::UserOverride,
                "options",
                "the range was entered for this operation".into(),
            );
        }
        if let Some(intent) = self.intent.filter(|intent| *intent != CutIntent::Normal) {
            return (
                LimitKind::IntentPreset,
                "intent_preset",
                format!("the {intent:?} preset adjusts the resolved range"),
            );
        }
        match self.defaults.get(key) {
            Some(default) => {
                let (source, origin) = if default.exact_override.is_some() {
                    (
                        "defaults.tool_material_override",
                        format!(
                            "the tool has a cutting-data profile for {}",
                            default.material_name
                        ),
                    )
                } else if default.input_source == "drill_feed_table" {
                    (
                        "defaults.drill_feed_table",
                        format!(
                            "the drill feed table supplies data for {}",
                            default.material_name
                        ),
                    )
                } else {
                    (
                        "defaults.material",
                        format!(
                            "the range comes from {} cutting data for {}",
                            default.material_name, default.tool_material
                        ),
                    )
                };
                (kind, source, origin)
            }
            None => (
                kind,
                "request.constraints",
                "the solver used the resolved request".into(),
            ),
        }
    }

    fn rpm_reason(&self, surface: &Reason) -> Reason {
        let result = self.result;
        let machine = &self.effective_profiles().machine;
        let override_cap = self
            .options
            .rpm_cap
            .filter(|cap| *cap < self.profiles.machine.max_rpm);
        let max = override_cap.map_or(machine.max_rpm, |cap| machine.max_rpm.min(cap));
        let max_hit = result.violations.contains_key("rpm_max") || result.rpm >= max * (1.0 - 1e-8);
        let min_hit = result.violations.contains_key("rpm_min")
            || result.rpm <= machine.min_rpm * (1.0 + 1e-8);
        if result.violations.contains_key("rpm_range_gap") {
            return Reason::new(LimitKind::MachineSpindleRange, "violations.rpm_range_gap", format!(
                "The spindle cannot run at this speed in any configured range. The nearest range is {}.",
                result.spindle_range.as_deref().unwrap_or("unavailable"),
            ));
        }
        if max_hit || min_hit {
            let (kind, source, label, limit) = match (max_hit, override_cap) {
                (true, Some(cap)) if max == cap => (
                    LimitKind::UserOverride,
                    "options.rpm_cap",
                    "operation's spindle cap",
                    cap,
                ),
                (true, _) => (
                    LimitKind::MachineMaxRpm,
                    "machine.max_rpm",
                    "machine's top spindle speed",
                    max,
                ),
                (false, _) => (
                    LimitKind::MachineMinRpm,
                    "machine.min_rpm",
                    "machine's minimum spindle speed",
                    machine.min_rpm,
                ),
            };
            let mut text = format!("The {label} is {} rpm.", readable(limit));
            let adjusted = self.coolant.is_some_and(|mode| mode != CoolantMode::Flood);
            let explicit_speed = self.options.surface_speed.filter(|_| !adjusted);
            if let Some(range) =
                explicit_speed.or_else(|| self.defaults.get("surface_speed").map(|d| d.final_range))
            {
                let original_max_rpm = range.maximum * 1000.0 / (PI * result.effective_diameter_mm);
                if original_max_rpm.is_finite() {
                    let (_, _, origin) = self.range_source(
                        "surface_speed",
                        self.options.surface_speed,
                        LimitKind::MaterialSpeed,
                    );
                    text.push_str(&format!(" With an engaged diameter of {} mm the top of the source range, {} m/min, corresponds to {} rpm. {}.",
                        readable(result.effective_diameter_mm), readable(range.maximum), readable(original_max_rpm), start_sentence(&origin)));
                }
            }
            return Reason::new(kind, source, text);
        }
        if let Some(warning) = self
            .warnings
            .iter()
            .find(|text| text.starts_with("No cut fits at the spindle's top speed"))
        {
            return Reason::new(LimitKind::SpindleTorque, "warnings", warning.clone());
        }
        Reason::new(surface.kind, surface.source, format!(
            "The selected {} m/min cutting speed is translated to rpm using the {} mm engaged diameter. {}",
            readable(result.surface_speed_m_min), readable(result.effective_diameter_mm), surface.text,
        ))
    }

    fn geometry_reason(&self, axial: bool, physical: Option<&Reason>) -> Reason {
        let result = self.result;
        let tool = &self.effective_profiles().tool;
        let (label, value, original, bounds, source) = if axial {
            (
                "Stepdown",
                result.doc_mm,
                self.options.doc_mm,
                self.request.map(|r| r.constraints.doc_mm),
                "options.doc_mm",
            )
        } else {
            (
                "Radial engagement",
                result.woc_mm,
                self.options.woc_mm,
                self.request.map(|r| r.constraints.woc_mm),
                "options.woc_mm",
            )
        };
        let bounds = bounds.unwrap_or(original);
        let geometry = if axial {
            [
                ("doc_vs_stickout", "tool stickout", Some(tool.stickout_mm)),
                ("doc_vs_flute_length", "flute length", tool.flute_length_mm),
            ]
        } else {
            [
                ("woc_vs_tool", "cutter diameter", Some(tool.diameter_mm)),
                ("", "", None),
            ]
        };
        for (key, name, limit) in geometry {
            if let Some(limit) = limit.filter(|limit| {
                result.violations.contains_key(key) || value >= *limit * (1.0 - 1e-8)
            }) {
                return Reason::new(
                    LimitKind::StockOrGeometry,
                    "tool.geometry",
                    format!(
                        "{label} is bounded by the cutter's {} mm {name}.",
                        readable(limit)
                    ),
                );
            }
        }
        if bounds.is_fixed() {
            return Reason::new(
                LimitKind::StockOrGeometry,
                source,
                format!(
                    "{label} was fixed at {} mm for this cut.",
                    readable(bounds.maximum)
                ),
            );
        }
        let adjusted_bound = bounds.maximum < original.maximum
            && self
                .intent
                .is_some_and(|intent| intent != CutIntent::Normal);
        let mut why = if adjusted_bound {
            Reason::new(
                LimitKind::IntentPreset,
                "intent_preset",
                format!(
                    "The preset narrowed the {label} range to {}–{} mm.",
                    readable(bounds.minimum),
                    readable(bounds.maximum)
                ),
            )
        } else {
            Reason::new(
                LimitKind::StockOrGeometry,
                source,
                format!(
                    "{label} was selected within the requested {}–{} mm range.",
                    readable(bounds.minimum),
                    readable(bounds.maximum)
                ),
            )
        };
        if value < bounds.maximum * (1.0 - 1e-8) {
            if let Some(physical) = physical {
                why.kind = physical.kind;
                why.source = physical.source;
                why.text.push_str(" The cut is near a modeled limit. ");
                why.text.push_str(&physical.text);
            }
        }
        why
    }

    fn explain(&self) -> Vec<Explanation> {
        use LimitKind::*;
        // An early model rejection has only the input point, with zero
        // placeholders for RPM, forces and other computed values.
        let r = self.result;
        if r.rpm <= 0.0 || !r.rpm.is_finite() || r.effective_diameter_mm <= 0.0 {
            return Vec::new();
        }
        let profiles = self.effective_profiles();
        let drill = profiles.family.geometry == "drill";
        let chip_unit = if drill { "mm/rev" } else { "mm/tooth" };
        let speed = self.range_reason(true, "m/min");
        let chip = self.range_reason(false, chip_unit);
        let rpm = self.rpm_reason(&speed);
        let direct_speed = match rpm.kind {
            MachineMaxRpm | MachineMinRpm | MachineSpindleRange | SpindleTorque => &rpm,
            UserOverride if rpm.source == "options.rpm_cap" => &rpm,
            _ => &speed,
        };
        let near_load = self.physical_bound(&[
            "power",
            "torque",
            "deflection",
            "bending_stress",
            "cutting_force",
            "thrust",
            "cusp",
            "tool_life",
        ]);
        let near_feed = self.physical_bound(&["feed"]);
        let chip_ceiling = self
            .request
            .map(|request| request.constraints.chipload_mm)
            .or(self.options.chipload)
            .or_else(|| {
                self.defaults
                    .get("chipload")
                    .map(|default| default.final_range)
            });
        let chip_limit = if chip_ceiling.is_some_and(|range| {
            !range.is_fixed() && r.chipload_mm < range.maximum - range.span() * 0.02
        }) {
            near_feed.as_ref().or(near_load.as_ref()).unwrap_or(&chip)
        } else {
            &chip
        };
        let chip_detail = format!(
            "The selected chipload is {} {chip_unit} at {} rpm{}.",
            readable(r.chipload_mm),
            readable(r.rpm),
            if drill {
                String::new()
            } else {
                format!(" with {} flutes", profiles.tool.flutes)
            },
        );
        let thinning = (r.feed_correction_factor < 1.0 - 1e-8 && r.feed_correction_factor > 0.0)
            .then(|| Reason::new(ChipThinning, "feed_diagnostics", format!(
                "Chip-thinning compensation raises programmed feed by {}× because engagement reduces chip thickness.",
                readable(1.0 / r.feed_correction_factor)
            )));
        let feed = near_feed
            .as_ref()
            .or(near_load.as_ref())
            .or(thinning.as_ref())
            .unwrap_or(&chip);
        let plunge = self
            .request
            .map(|req| req.constraints.plunge_rate_scale)
            .or_else(|| profiles.strategy.as_ref().map(|s| s.plunge_rate_scale))
            .unwrap_or(1.0);
        let plunge_detail = if drill {
            format!("Plunge uses {}× the drilling feed.", readable(plunge))
        } else {
            format!(
                "Plunge uses rpm times selected chipload times the strategy's {}× plunge factor.",
                readable(plunge)
            )
        };
        let doc = self.geometry_reason(true, near_load.as_ref().or(near_feed.as_ref()));
        let woc = self.geometry_reason(false, near_load.as_ref().or(near_feed.as_ref()));
        let deflection = if let Some(reason) = self.physics_reason("deflection").filter(|_| !drill)
        {
            reason
        } else {
            Reason::new(
                ToolDeflection,
                "cut_result.deflection_mm",
                if drill {
                    "The axial drilling model reports thrust and omits radial bending."
                } else {
                    "Tool bending is estimated from the peak radial force and tool stiffness."
                },
            )
        };
        let mut output = vec![
            rpm.readout("rpm", r.rpm, "rpm", ""),
            feed.readout("feed_mm_min", r.feed_mm_min, "mm/min", &chip_detail),
            if drill { feed } else { chip_limit }.readout(
                "plunge_mm_min",
                r.plunge_mm_min,
                "mm/min",
                plunge_detail,
            ),
            direct_speed.readout("surface_speed_m_min", r.surface_speed_m_min, "m/min", ""),
            chip_limit.readout("chipload_mm", r.chipload_mm, chip_unit, ""),
            thinning.as_ref().unwrap_or(chip_limit).readout(
                "adjusted_chipload_mm",
                r.adjusted_chipload_mm,
                chip_unit,
                "",
            ),
            doc.readout("doc_mm", r.doc_mm, "mm", ""),
            woc.readout("woc_mm", r.woc_mm, "mm", ""),
            self.physics_reason("power")
                .unwrap()
                .readout("power_kw", r.power_kw, "kW", ""),
            self.physics_reason("torque")
                .unwrap()
                .readout("torque_nm", r.torque_nm, "N m", ""),
            deflection.readout("deflection_mm", r.deflection_mm, "mm", ""),
            Reason::new(
                StockOrGeometry,
                "cut_result.mrr_cm3_min",
                if drill {
                    "Material removal is the feed times the area opened by the drill."
                } else {
                    "Material removal is the feed times stepdown times radial engagement."
                },
            )
            .readout("mrr_cm3_min", r.mrr_cm3_min, "cm³/min", ""),
        ];
        if drill {
            if let Some(thrust) = r.thrust_force_n {
                output.push(self.physics_reason("thrust").unwrap().readout(
                    "thrust_force_n",
                    thrust,
                    "N",
                    "",
                ));
            }
        } else {
            output.push(woc.readout("stepover_mm", r.woc_mm, "mm", ""));
            if let Some(fz) = r
                .feed_diagnostics
                .as_ref()
                .and_then(|d| d.feed_per_tooth_mm)
            {
                output.push(feed.readout(
                    "feed_per_tooth_mm",
                    fz,
                    "mm/tooth",
                    "Programmed feed per tooth is feed divided by rpm and flute count.",
                ));
            }
        }
        output.push(self.physics_reason("cutting_force").unwrap().readout(
            "cutting_force_n",
            r.cutting_force_n,
            "N",
            "",
        ));
        if !drill {
            output.push(self.physics_reason("bending_stress").unwrap().readout(
                "bending_stress_mpa",
                r.bending_stress_mpa,
                "MPa",
                "",
            ));
        }
        output
    }
}

fn limit_from_utilization(result: &CutResult, key: &str, actual: f64) -> Option<f64> {
    result
        .constraint_utilization
        .get(key)
        .filter(|v| **v > 0.0)
        .map(|utilization| actual / utilization)
        .filter(|limit| *limit > 0.0 && limit.is_finite())
}

fn start_sentence(text: &str) -> String {
    let mut letters = text.chars();
    letters
        .next()
        .map(|letter| letter.to_uppercase().to_string() + letters.as_str())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{calculate, dispatch_result, evaluate_cut};
    use serde_json::{json, Value};

    fn fixture() -> (ProfileSnapshot, CalculationOptions) {
        let data: Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/rust-feeds/calculator.json"
        ))
        .unwrap();
        let input = data["cases"]
            .as_array()
            .unwrap()
            .iter()
            .find(|case| case["id"] == "calculate-profile")
            .unwrap()["input"]
            .clone();
        (
            serde_json::from_value(input["profiles"].clone()).unwrap(),
            serde_json::from_value(input["options"].clone()).unwrap(),
        )
    }

    fn readout<'a>(explanations: &'a [Explanation], field: &str) -> &'a Explanation {
        explanations
            .iter()
            .find(|hint| hint.field == field)
            .unwrap()
    }

    #[test]
    fn reports_spindle_cap_and_material_range_with_the_actual_numbers() {
        let (profiles, options) = fixture();
        let outcome = calculate(&profiles, &options).unwrap();
        let result = outcome.result.as_ref().unwrap();
        assert_eq!(result.rpm, 4000.0);

        let explanations = explain_outcome(&outcome, &profiles, &options, None, None).unwrap();
        let rpm = readout(&explanations, "rpm");
        assert_eq!(rpm.value, 4000.0);
        assert_eq!(rpm.limited_by, LimitKind::MachineMaxRpm);
        assert!(rpm.text.contains("4000 rpm"));
        assert!(rpm.text.contains("685.8 m/min"));
        assert!(rpm.text.contains("6.35 mm"));
        assert_eq!(readout(&explanations, "stepover_mm").value, result.woc_mm);
        assert_eq!(readout(&explanations, "power_kw").value, result.power_kw);
        assert!(readout(&explanations, "torque_nm").text.contains("limit"));
        assert!(readout(&explanations, "deflection_mm")
            .text
            .contains("0.1016 mm"));
    }

    #[test]
    fn feed_uses_deflection_only_when_it_is_near_the_limit() {
        let (profiles, options) = fixture();
        let outcome = calculate(&profiles, &options).unwrap();
        let result = outcome.result.as_ref().unwrap();
        let point = CutPoint {
            surface_speed_m_min: result.surface_speed_m_min,
            chipload_mm: result.chipload_mm,
            doc_mm: result.doc_mm,
            woc_mm: result.woc_mm,
        };
        let mut limited = outcome.request.clone();
        limited.constraints.max_deflection_mm = Some(result.deflection_mm * 0.999);
        let attempt = evaluate_cut(&limited, &point);
        assert!(attempt.violations.contains_key("deflection_max"));
        let original_hints = explain_outcome(&outcome, &profiles, &options, None, None).unwrap();
        assert_ne!(
            readout(&original_hints, "feed_mm_min").limited_by,
            LimitKind::ToolDeflection
        );

        let effective = CalculationOutcome {
            result: None,
            best_attempt: Some(attempt),
            request: limited,
            ..outcome
        };
        let limited_hints = explain_outcome(&effective, &profiles, &options, None, None).unwrap();
        let feed = readout(&limited_hints, "feed_mm_min");
        assert_eq!(feed.limited_by, LimitKind::ToolDeflection);
        assert!(feed.text.contains("tool bends"));
        assert!(feed.text.contains("selected chipload"));
    }

    #[test]
    fn both_explanation_inputs_round_trip_through_dispatch() {
        let (profiles, options) = fixture();
        let outcome = calculate(&profiles, &options).unwrap();
        for request in [
            ExplainRequest {
                outcome: Some(outcome.clone()),
                result: None,
                profiles: profiles.clone(),
                options: options.clone(),
                intent: None,
                coolant: None,
            },
            ExplainRequest {
                outcome: None,
                result: outcome.result,
                profiles,
                options,
                intent: Some(CutIntent::Normal),
                coolant: Some(CoolantMode::Flood),
            },
        ] {
            let wire = serde_json::to_value(&request).unwrap();
            let returned: Vec<Explanation> =
                serde_json::from_value(dispatch_result("explain_cut", &wire).unwrap()).unwrap();
            assert_eq!(returned, explain_cut(&request).unwrap());
        }
        assert!(dispatch_result("explain_cut", &json!({})).is_err());
    }
}
