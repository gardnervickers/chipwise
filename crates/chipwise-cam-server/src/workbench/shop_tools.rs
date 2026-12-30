//! Only validated native projections may enter the planner.
use super::{
    TOOL_FIELDS,
    tool_schema::{self, Field, ToolType},
};
use serde_json::{Value, json};

fn value_ok(field: &Field, value: &Value) -> bool {
    match field.input {
        "text" => value.as_str().is_some_and(|s| {
            !s.trim().is_empty() && s.len() <= 1024 && !s.chars().any(char::is_control)
        }),
        "choice" => value.as_str().is_some_and(|s| field.options.contains(&s)),
        "integer" => value.as_u64().is_some_and(|n| (1..=1000).contains(&n)),
        "segments" => value.as_array().is_some_and(|rows| {
            (1..=64).contains(&rows.len())
                && rows.iter().all(|row| {
                    row.as_object().is_some_and(|values| values.len() == 3)
                        && ["height", "lower_diameter", "upper_diameter"]
                            .iter()
                            .all(|key| {
                                row[*key]
                                    .as_f64()
                                    .is_some_and(|n| (1e-6..=1e6).contains(&n))
                            })
                })
        }),
        input => value.as_f64().is_some_and(|n| match input {
            "signed" => n.abs() <= 360.,
            "angle" => n > 0. && n < 180.,
            "nonnegative" => (0.0..=1e6).contains(&n),
            _ => (1e-6..=1e6).contains(&n),
        }),
    }
}

fn validate_values(fields: &[Field], data: &Value, required: bool) -> Result<(), String> {
    let values = data
        .as_object()
        .ok_or("Expected an object with tool fields")?;
    for (key, value) in values {
        let f = fields
            .iter()
            .find(|f| f.key == key)
            .ok_or_else(|| format!("This tool cannot use {key}"))?;
        if !value_ok(f, value) {
            return Err(format!("Check {}.", f.label));
        }
    }
    if required
        && let Some(f) = fields
            .iter()
            .find(|f| f.required && !values.contains_key(f.key))
    {
        return Err(format!("Enter {}.", f.label));
    }
    Ok(())
}

fn recipe(kind: &ToolType, geometry: &Value, values: &Value) -> Result<Value, String> {
    if kind.recipe.is_empty() {
        return Err("A holder has no cutting recipe.".into());
    }
    let mut patch = values
        .as_object()
        .ok_or("Send recipe values as an object")?
        .clone();
    if kind.planner || kind.id == "barrel_mill" {
        // A partially authored default inherits only from this cutter.
        if patch.get("name").is_some_and(|v| v != "Default") {
            return Err("The default recipe is named Default.".into());
        }
        let mut full = geometry["recipe"].clone();
        full.as_object_mut()
            .ok_or("Missing native recipe")?
            .append(&mut patch);
        let checked: chipwise_cam::cutting::CutRecipe =
            serde_json::from_value(full).map_err(|err| format!("Invalid cutting recipe. {err}"))?;
        checked.validate()?;
        Ok(json!(checked))
    } else {
        if patch.is_empty() {
            return Err("Enter at least one recipe value.".into());
        }
        validate_values(&kind.recipe, values, false)?;
        Ok(values.clone())
    }
}

pub(super) fn validate(id: &str, body: &Value) -> Result<Value, String> {
    let fields = body.as_object().ok_or("Send the tool as an object")?;
    let kind = tool_schema::types()
        .iter()
        .find(|t| body["type"] == t.id && !t.disabled)
        .ok_or("Select a supported library type.")?;
    let form = body["barrel"]["form"].as_str();
    let mut active = tool_schema::about();
    active.extend(
        kind.geometry
            .iter()
            .filter(|field| match field.form {
                None => true,
                Some("!taper") => form != Some("taper"),
                Some(name) => form == Some(name),
            })
            .cloned(),
    );
    let mut values = json!({});
    let mut record = json!({"id":id,"type":kind.id});
    for (key, value) in fields {
        if matches!(
            key.as_str(),
            "id" | "type" | "mine" | "recipe" | "presets" | "version"
        ) || value.is_null()
        {
            continue;
        }
        if key == "barrel" {
            for (sub, v) in value.as_object().ok_or("Invalid barrel profile")? {
                values[format!("barrel.{sub}")] = v.clone();
            }
        } else {
            if key.contains('.') {
                return Err(format!("Unknown field {key}"));
            }
            // Old records can include implicit square and ball corners.
            if key == "corner_radius"
                && (value.as_f64() == Some(0.) && !active.iter().any(|f| f.key == key)
                    || kind.id == "ball_mill"
                        && body["diameter"]
                            .as_f64()
                            .is_some_and(|d| value.as_f64() == Some(d / 2.)))
            {
                continue;
            }
            values[key.as_str()] = value.clone();
        }
        record[key.as_str()] = value.clone();
    }
    validate_values(&active, &values, true)?;
    if let Some(flute) = record["flute_length"].as_f64() {
        let stick = record["stickout"].as_f64().unwrap_or_default();
        if flute > stick || stick >= record["overall_length"].as_f64().unwrap_or_default() {
            return Err("Expose the full cutting edge and leave shank inside the holder.".into());
        }
        if record["shank_diameter"].as_f64() > record["holder_diameter"].as_f64() {
            return Err("The shank must fit the holder.".into());
        }
    }
    if let (Some(min), Some(max)) = (
        record["min_pitch_mm"].as_f64(),
        record["max_pitch_mm"].as_f64(),
    ) && min > max
    {
        return Err("Minimum pitch cannot exceed maximum pitch.".into());
    }
    if kind.id == "thread_mill" {
        if record["thread_form"] == "single_point"
            && record["tooth_count"].as_u64().is_some_and(|n| n > 1)
        {
            return Err("A single-point cutter has one axial tooth.".into());
        }
        if record["thread_form"] == "multi_form" && record["pitch_mm"].is_null() {
            return Err("Enter the fixed pitch for a multi-form cutter.".into());
        }
    }
    if kind.planner || kind.id == "barrel_mill" {
        let mut native = projection_fields(&record);
        chipwise::config::validate_shop_tool(&mut native)?;
        record["recipe"] = native["recipe"].clone();
    }
    if !body["recipe"].is_null() {
        record["recipe"] = recipe(kind, &record, &body["recipe"])?;
    }
    if !body["presets"].is_null() {
        let mut names = std::collections::HashSet::from(["default".to_owned()]);
        let mut presets = vec![];
        for preset in body["presets"]
            .as_array()
            .ok_or("Expected a list of presets.")?
        {
            let name = preset["name"].as_str().unwrap_or_default().trim();
            if name.is_empty()
                || name.len() > 100
                || !names.insert(name.to_lowercase())
                || preset.as_object().is_none_or(|obj| obj.len() != 2)
            {
                return Err("Choose a unique preset name up to 100 characters.".into());
            }
            presets.push(json!({"name":name,"values":recipe(kind,&record,&preset["values"])?}));
        }
        record["presets"] = json!(presets);
    }
    Ok(record)
}

fn projection_fields(record: &Value) -> Value {
    let mut projection = json!({"id":record["id"]});
    for key in TOOL_FIELDS {
        if let Some(v) = record.get(*key) {
            projection[*key] = v.clone();
        }
    }
    projection
}

pub(super) fn projection(record: &Value) -> Result<Option<Value>, String> {
    let valid = validate(record["id"].as_str().ok_or("Missing record ID")?, record)?;
    if !tool_schema::types()
        .iter()
        .any(|t| valid["type"] == t.id && t.planner)
    {
        return Ok(None);
    }
    // A single tooth is the only thread geometry modeled by this
    // planner. Keep other profiles in inventory without simplifying them.
    if valid["type"] == "thread_mill"
        && (valid["thread_form"] == "multi_form"
            || valid["tooth_count"].as_u64().is_some_and(|n| n > 1)
            || valid["thread_angle"]
                .as_f64()
                .is_some_and(|angle| angle != 60.)
            || (valid["pitch_mm"].is_number() && valid["thread_form"] != "single_point"))
    {
        return Ok(None);
    }
    let mut result = projection_fields(&valid);
    chipwise::config::validate_shop_tool(&mut result)?;
    Ok(Some(result))
}

pub(super) fn view(record: &Value) -> Value {
    let mut shown = record.clone();
    // Never trust a stale, manually inserted projection from the workspace.
    if let Some(fields) = shown.as_object_mut() {
        fields.remove("projection");
        fields.remove("issue");
    }
    match projection(record) {
        Ok(Some(projection)) => {
            shown["recipe"] = projection["recipe"].clone();
            shown["projection"] = projection;
        }
        Ok(None) => {}
        Err(issue) => shown["issue"] = json!(issue),
    }
    shown["mine"] = json!(true);
    shown
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cutter(kind: &str) -> Value {
        json!({"name":"Cutter","type":kind,"diameter":8,"flute_length":12,"flutes":3,
            "shank_diameter":8,"holder_length":30,"holder_diameter":20,"stickout":22,
            "overall_length":55,"folder":"Shelf 3","vendor":"Maker","product_id":"1234"})
    }

    #[test]
    fn planning_projections_preserve_native_fields_and_exclude_shop_metadata() {
        for (kind, extras) in [
            ("end_mill", json!({})),
            ("ball_mill", json!({})),
            ("bull_mill", json!({"corner_radius":1})),
            ("face_mill", json!({})),
            ("chamfer_mill", json!({"angle":90,"tip_diameter":0.75})),
            ("slot_mill", json!({"neck_diameter":4,"neck_length":8})),
            ("thread_mill", json!({"neck_diameter":4,"neck_length":8})),
            ("drill", json!({"point_angle":118})),
            ("spot_drill", json!({"point_angle":90})),
            ("reamer", json!({})),
            ("tap", json!({"pitch_mm":1.25,"lead_mm":2.5})),
        ] {
            let mut body = cutter(kind);
            body.as_object_mut()
                .unwrap()
                .extend(extras.as_object().unwrap().clone());
            body["recipe"] = json!({"rpm":4750});
            body["presets"] = json!([{"name":"Alternate","values":{"rpm":4200}}]);
            let record = validate("original", &body).unwrap_or_else(|err| panic!("{kind}: {err}"));
            let copy = validate("duplicate", &record).unwrap();
            assert_eq!(copy["presets"][0]["values"]["rpm"], 4200.);
            let projected = projection(&copy).unwrap().unwrap();
            assert_eq!(projected["id"], "duplicate");
            assert_eq!(projected["type"], kind);
            assert_eq!(projected["recipe"]["rpm"], 4750.);
            for (key, value) in extras.as_object().unwrap() {
                assert_eq!(&projected[key.as_str()], value);
            }
            for key in [
                "presets",
                "folder",
                "product_id",
                "vendor",
                "version",
                "mine",
            ] {
                assert!(projected.get(key).is_none(), "{kind}: {key}");
            }
        }
    }

    #[test]
    fn every_catalog_family_round_trips_without_a_job_projection() {
        let mut ids = std::collections::HashSet::new();
        for kind in tool_schema::types() {
            assert!(ids.insert(kind.id));
            if kind.planner {
                continue;
            }
            let mut body = json!({"name":"Sample","type":kind.id});
            if kind.disabled {
                assert!(validate("form", &body).is_err());
                continue;
            }
            for f in &kind.geometry {
                if !f.required || f.key.contains('.') || f.form == Some("taper") {
                    continue;
                }
                body[f.key] = match f.input {
                    "text" => json!("Name"),
                    "choice" => json!(f.options[0]),
                    "segments" => json!([{"lower_diameter":12,"upper_diameter":16,"height":10},
                        {"lower_diameter":18,"upper_diameter":20,"height":12}]),
                    _ => match f.key {
                        "overall_length" => json!(60),
                        "stickout" => json!(25),
                        "diameter" | "flute_length" => json!(8),
                        "angle" | "point_angle" => json!(90),
                        "flutes" => json!(3),
                        "holder_diameter" => json!(20),
                        _ => json!(2),
                    },
                };
            }
            if kind.id == "barrel_mill" {
                body["barrel"] = json!({"form":"tangent","profile_radius":50,"contact_zone_length":2,"crown_height":4});
            }
            if let Some(f) = kind.recipe.first() {
                body["recipe"] = json!({f.key:22});
            }
            let record = validate("a", &body).unwrap_or_else(|e| panic!("{}: {e}", kind.id));
            let copy = validate("b", &record).unwrap();
            assert_eq!(copy["type"], kind.id);
            for f in &kind.geometry {
                assert_eq!(copy[f.key], record[f.key]);
            }
            assert_eq!(copy["recipe"], record["recipe"]);
            assert!(projection(&copy).unwrap().is_none());
            assert!(view(&copy).get("projection").is_none());
        }
    }

    #[test]
    fn preserve_pitch_range_and_hand_without_substituting_multi_form_cutters() {
        let mut tool = cutter("thread_mill");
        tool.as_object_mut().unwrap().extend(
            json!({"neck_length":6,"neck_diameter":4,
            "thread_hand":"left","min_pitch_mm":0.5,"max_pitch_mm":1.25,
            "tool_material":"carbide"})
            .as_object()
            .unwrap()
            .clone(),
        );
        let saved = validate("single", &tool).unwrap();
        let copy = projection(&saved).unwrap().unwrap();
        for key in [
            "thread_hand",
            "min_pitch_mm",
            "max_pitch_mm",
            "tool_material",
        ] {
            assert_eq!(copy[key], tool[key]);
        }
        tool["thread_form"] = json!("multi_form");
        assert!(validate("multi", &tool).is_err());
        tool["pitch_mm"] = json!(1.);
        let saved = validate("multi", &tool).unwrap();
        assert!(projection(&saved).unwrap().is_none());
        tool["max_pitch_mm"] = json!(0.25);
        assert!(validate("invalid", &tool).is_err());
    }

    #[test]
    fn disabled_unknown_mismatched_and_incomplete_records_cannot_enter_planning() {
        for kind in [
            "form_mill",
            "mystery",
            "turning_custom",
            "tap_left",
            "chamfer_mill",
        ] {
            assert!(validate("unknown", &cutter(kind)).is_err());
        }
        let mut tool = cutter("end_mill");
        for bad in [
            json!({"angle":118}),
            json!({"corner_radius":1}),
            json!({"flutes":2.5}),
            json!({"recipe":{"feed":-1}}),
            json!({"holder_diameter":4}),
            json!({"diameter":0}),
        ] {
            let mut copy = tool.clone();
            copy.as_object_mut()
                .unwrap()
                .extend(bad.as_object().unwrap().clone());
            assert!(validate("bad", &copy).is_err(), "{copy}");
        }
        tool["id"] = json!("incomplete");
        tool["flute_length"] = Value::Null;
        let shown = view(&tool);
        assert!(shown["issue"].is_string());
        assert!(shown.get("projection").is_none());
    }
}
