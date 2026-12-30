//! A recipe is data on a cutter. It has no material, machine, part or stock inputs.
//! Values seed the operation once. They are starting points for editing and preview.
use super::{CutData, CutKind, FLAT_FINISH_MAX_STEPDOWN_MM, required_number};
use chipwise_feeds::MachineProfile;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub enum RecipeName {
    Default,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CutRecipe {
    pub name: RecipeName,
    pub rpm: f64,
    /// Cutting and entry feeds in mm/min.
    pub feed: f64,
    pub plunge: f64,
    /// Milling increments in mm.
    pub stepdown: f64,
    pub stepover: f64,
}

impl CutRecipe {
    /// The tool editor, draft and planner all use the same initial values.
    pub fn for_tool(tool: &Value) -> Result<Self, String> {
        let diameter = required_number(tool, "diameter")?;
        if !(diameter > 0.0 && diameter.is_finite()) {
            return Err("A cutting recipe needs a positive tool diameter.".into());
        }
        let recipe = if let Some(value) = tool.get("recipe") {
            serde_json::from_value(value.clone())
                .map_err(|e| format!("Invalid cutting recipe. {e}"))?
        } else {
            let (rpm, feed, plunge, stepdown, stepover) = match tool["type"].as_str() {
                Some("face_mill") => (3000., 600., 150., 1., 0.65 * diameter),
                Some("ball_mill" | "barrel_mill") => {
                    (8000., 500., 150., 0.1 * diameter, 0.08 * diameter)
                }
                Some("drill" | "spot_drill") => {
                    (3000., 150., 150., 0.5 * diameter, 0.15 * diameter)
                }
                Some("reamer" | "boring_bar") => {
                    (1000., 100., 100., 0.5 * diameter, 0.15 * diameter)
                }
                Some("tap") => (500., 250., 250., 0.5 * diameter, 0.15 * diameter),
                Some("slot_mill") => (3000., 200., 75., 0.1 * diameter, 0.08 * diameter),
                Some("thread_mill" | "chamfer_mill") => {
                    (6000., 300., 100., 0.1 * diameter, 0.1 * diameter)
                }
                _ => (6000., 600., 150., 0.5 * diameter, 0.15 * diameter),
            };
            Self {
                name: RecipeName::Default,
                rpm,
                feed,
                plunge,
                stepdown,
                stepover,
            }
        };
        recipe.validate()?;
        Ok(recipe)
    }

    /// Provenance for resolved fields shared by library and workbench clients.
    /// Geometry (including tapping pitch) and machine limits also produce
    /// values, even when the operation started from a recipe.
    pub fn parameter_source(calculated: &Value, field: &str) -> &'static str {
        if calculated["recipe"].is_string()
            && Self::supplies_parameter(field, calculated["operation_kind"] == "tapping")
        {
            "recipe"
        } else {
            "calc"
        }
    }

    /// Whether this field can inherit a cutter recipe, when offered by the operation.
    pub fn supplies_parameter(field: &str, feed_from_pitch: bool) -> bool {
        match field {
            "feed_mm_min" | "plunge_mm_min" => !feed_from_pitch,
            "spindle_rpm"
            | "stepover_mm"
            | "stepdown_mm"
            | "peck_mm"
            | "roughing_stepdown_mm"
            | "roughing_stepover_mm"
            | "roughing_feed_mm_min" => true,
            _ => false,
        }
    }

    /// A flat finish limits skin thickness, independently of a mill's roughing increment.
    pub fn pass_depth(self, flat_finish: bool) -> f64 {
        if flat_finish {
            self.stepdown.min(FLAT_FINISH_MAX_STEPDOWN_MM)
        } else {
            self.stepdown
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        for (field, value) in [
            ("spindle speed", self.rpm),
            ("cutting feed", self.feed),
            ("plunge feed", self.plunge),
            ("stepdown", self.stepdown),
            ("stepover", self.stepover),
        ] {
            if !value.is_finite() || value <= 0.0 {
                return Err(format!("The recipe's {field} must be positive."));
            }
        }
        Ok(())
    }

    // A machine restricts the usable portion of a recipe. Only constrain
    // the starting values. Edited fields must stand or be refused explicitly.
    fn constrained(
        mut self,
        machine: &MachineProfile,
        pitch: Option<f64>,
        edits: &Value,
    ) -> Result<(Self, Vec<String>), String> {
        let mut changes = Vec::new();
        let maximum = machine.max_feed_mm_min;
        let rpm_cap = pitch.map_or(machine.max_rpm, |p| {
            machine.max_rpm.min((maximum / p).floor())
        });
        let nearest = |low: f64, high: f64| {
            let lo = low.max(machine.min_rpm);
            let hi = high.min(rpm_cap);
            (lo <= hi).then(|| self.rpm.clamp(lo, hi))
        };
        let allowed = std::iter::once((machine.min_rpm, machine.max_rpm))
            .filter(|_| machine.speed_ranges.is_empty())
            .chain(machine.speed_ranges.iter().map(|r| (r.min_rpm, r.max_rpm)));
        // A gap between two spindle ranges is itself unavailable. Prefer the
        // lower boundary on an exact tie, independent of catalog order.
        if let Some(pin) = edits["spindle_rpm"].as_f64()
            && !allowed
                .clone()
                .any(|(lo, hi)| pin >= lo.max(machine.min_rpm) && pin <= hi.min(rpm_cap))
        {
            return Err(format!(
                "{pin} rpm is outside the available spindle speeds for this operation on {}.",
                machine.name
            ));
        }
        let rpm = allowed
            .filter_map(|(lo, hi)| nearest(lo, hi))
            .min_by(|a, b| {
                (a - self.rpm)
                    .abs()
                    .total_cmp(&(b - self.rpm).abs())
                    .then(a.total_cmp(b))
            })
            .ok_or_else(|| {
                format!(
                    "No spindle speed on {} meets the feed limit for this operation.",
                    machine.name
                )
            })?;
        if edits.get("spindle_rpm").is_none() && rpm != self.rpm {
            changes.push(format!("spindle {} → {rpm} rpm", self.rpm));
        }
        self.rpm = rpm;
        for (key, label) in [
            ("feed_mm_min", "Cutting feed"),
            ("plunge_mm_min", "Plunge feed"),
            ("roughing_feed_mm_min", "Roughing feed"),
            ("finish_skim_feed_mm_min", "Skim feed"),
            ("slotting_feed_mm_min", "Slotting feed"),
        ] {
            if let Some(feed) = edits[key].as_f64()
                && feed > maximum
            {
                return Err(format!(
                    "{label} of {feed} mm/min exceeds the machine limit of {maximum} mm/min."
                ));
            }
        }
        if pitch.is_none() {
            for (key, label, value) in [
                ("feed_mm_min", "cutting feed", &mut self.feed),
                ("plunge_mm_min", "plunge feed", &mut self.plunge),
            ] {
                if *value > maximum {
                    if edits.get(key).is_none() {
                        changes.push(format!("{label} {value} → {maximum} mm/min"));
                    }
                    *value = maximum;
                }
            }
        }
        Ok((self, changes))
    }

    pub(crate) fn resolve(
        self,
        kind: CutKind,
        tool: &Value,
        cut: &Value,
        edits: &Value,
        machine: &MachineProfile,
    ) -> Result<CutData, String> {
        self.validate()?;
        // Rigid tapping is synchronized to the selected thread. Feed is a
        // geometric consequence of spindle speed, never a free parameter.
        let pitch = (kind == CutKind::Tapping)
            .then(|| required_number(cut, "pitch_mm"))
            .transpose()?;
        let (recipe, changes) = self.constrained(machine, pitch, edits)?;
        let rpm = edits["spindle_rpm"].as_f64().unwrap_or(recipe.rpm);
        let (feed, plunge) = pitch.map_or((recipe.feed, recipe.plunge), |p| (rpm * p, rpm * p));
        let mut values = json!({
            "recipe": recipe.name, "spindle_rpm": recipe.rpm,
            "feed_mm_min": feed, "plunge_mm_min": plunge,
            "notes": [], "readouts": {}, "explanations": [], "causes": [],
        });
        if !changes.is_empty() {
            values["readouts"]["calculationNote"] = json!(format!(
                "Machine limits adjusted the recipe’s starting values ({}).",
                changes.join(", ")
            ));
        }
        if let Some(capable) = tool["ramp_capable"].as_bool() {
            values["ramp_capable"] = json!(capable);
        }
        match kind {
            CutKind::Drilling if cut["peck_drill"] == true => {
                values["peck_mm"] = json!(self.stepdown);
            }
            CutKind::Tapping | CutKind::Drilling | CutKind::Reaming | CutKind::BoringCycle => {}
            CutKind::ThreadMill => values["radial_passes"] = json!(1),
            CutKind::Bore => values["stepdown_mm"] = json!(self.stepdown),
            _ => {
                let depth = self.pass_depth(kind == CutKind::Flat);
                if kind == CutKind::Contour {
                    // Stock profiles expose separate roughing passes. Their
                    // starting values come from the same cutter.
                    values["roughing_stepdown_mm"] = json!(self.stepdown);
                    values["roughing_stepover_mm"] = json!(self.stepover);
                    values["roughing_feed_mm_min"] = json!(recipe.feed);
                }
                values["stepdown_mm"] = json!(depth);
                values["stepover_mm"] = json!(self.stepover);
            }
        }
        Ok(CutData {
            kind,
            values,
            model: None,
            tap: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diameter_seeds_increments_and_a_stored_recipe_round_trips() {
        let mut tool = json!({"type":"end_mill","diameter":6.0});
        let original = CutRecipe::for_tool(&tool).unwrap();
        assert_eq!(original.stepdown, 3.);
        assert!((original.stepover - 0.9).abs() < 1e-12);
        tool["diameter"] = json!(11.25);
        assert_eq!(CutRecipe::for_tool(&tool).unwrap().stepdown, 5.625);
        tool["recipe"] = json!(original);
        assert_eq!(CutRecipe::for_tool(&tool).unwrap(), original);
        let mut unknown = json!(original);
        unknown["name"] = json!("Unknown");
        for bad in [json!({"name":"Default"}), unknown] {
            tool["recipe"] = bad;
            assert!(CutRecipe::for_tool(&tool).is_err());
        }
        for field in ["rpm", "feed", "plunge", "stepover", "stepdown"] {
            tool["recipe"] = json!(original);
            tool["recipe"][field] = json!(0);
            assert!(CutRecipe::for_tool(&tool).unwrap_err().contains("positive"));
        }
    }

    #[test]
    fn public_cut_parameters_distinguish_recipe_overrides_and_derived_feeds() {
        let mut values = json!({
            "operation_kind": "roughing", "recipe":"Default",
            "spindle_rpm":6000., "feed_mm_min":600., "stepdown_mm":3.,
            "plunge_mm_min":150., "sources":{"coolant":"job"}, "coolant":"flood"
        });
        let changes = json!({"stepdown_mm":2.});
        let parameters = |v: &Value| crate::settings::parameters(v, changes.as_object().unwrap());
        let mill = parameters(&values);
        assert_eq!(mill["rpm"]["source"], "recipe");
        assert_eq!(mill["feed"]["source"], "recipe");
        assert_eq!(mill["stepdown"]["source"], "override");
        assert_eq!(mill["coolant"]["source"], "job");
        values["operation_kind"] = json!("tapping");
        let tap = parameters(&values);
        assert_eq!(tap["rpm"]["source"], "recipe");
        assert_eq!(tap["feed"]["source"], "calc");
        assert_eq!(tap["plunge"]["source"], "calc");
        values["recipe"] = Value::Null;
        assert_eq!(parameters(&values)["rpm"]["source"], "calc");
    }

    #[test]
    fn only_unpinned_fields_follow_the_machine_envelope() {
        let mut machine = super::super::machine_profile("xyz").unwrap();
        machine.min_rpm = 500.;
        machine.max_rpm = 8000.;
        machine.max_feed_mm_min = 450.;
        machine.speed_ranges = vec![
            chipwise_feeds::SpindleRange {
                name: "high".into(),
                min_rpm: 7000.,
                max_rpm: 9000.,
                peak_torque_rpm: 7500.,
                spindle_power_kw: None,
            },
            chipwise_feeds::SpindleRange {
                name: "low".into(),
                min_rpm: 300.,
                max_rpm: 5000.,
                peak_torque_rpm: 3000.,
                spindle_power_kw: None,
            },
        ];
        let tool = json!({"type":"end_mill","diameter":8.});
        let recipe = CutRecipe::for_tool(&tool).unwrap();
        let cut = |overrides: &Value| {
            recipe.resolve(CutKind::Contour, &tool, &json!({}), overrides, &machine)
        };
        let result = cut(&json!({})).unwrap().values;
        assert_eq!(result["spindle_rpm"], 5000.);
        assert_eq!(result["feed_mm_min"], 450.);
        assert_eq!(result["roughing_feed_mm_min"], 450.);
        assert_eq!(result["plunge_mm_min"], 150.);
        assert!(
            result["readouts"]["calculationNote"]
                .as_str()
                .unwrap()
                .contains("5000 rpm")
        );
        assert!(cut(&json!({"spindle_rpm":5001})).is_err());
        assert!(cut(&json!({"spindle_rpm":8100})).is_err());
        assert!(cut(&json!({"spindle_rpm":7000,"feed_mm_min":450.})).is_ok());
        assert!(cut(&json!({"plunge_mm_min":451})).is_err());
        assert_eq!(recipe.rpm, 6000.);
        machine.speed_ranges.clear();
        machine.min_rpm = 200.;
        let tap = |pitch| {
            recipe.resolve(
                CutKind::Tapping,
                &tool,
                &json!({"pitch_mm":pitch}),
                &json!({}),
                &machine,
            )
        };
        let result = tap(1.5).unwrap().values;
        assert_eq!(result["spindle_rpm"], 300.);
        assert_eq!(result["feed_mm_min"], 450.);
        assert!(tap(3.).is_err());
    }

    #[test]
    fn tapping_obeys_pitch_while_milling_uses_independent_feeds() {
        let tool = json!({"type":"tap","diameter":8.0});
        let base = CutRecipe::for_tool(&tool).unwrap();
        let machine = super::super::machine_profile("xyz").unwrap();
        let edits = json!({"spindle_rpm":375.0});
        let cutting = json!({"pitch_mm":1.25});
        let tap = base
            .resolve(CutKind::Tapping, &tool, &cutting, &edits, &machine)
            .unwrap();
        assert_eq!(tap.values["feed_mm_min"], 468.75);
        let mill = base
            .resolve(CutKind::ThreadMill, &tool, &cutting, &edits, &machine)
            .unwrap();
        assert_eq!(mill.values["feed_mm_min"], base.feed);
        assert!(mill.values.get("stepover_mm").is_none());
    }
}
