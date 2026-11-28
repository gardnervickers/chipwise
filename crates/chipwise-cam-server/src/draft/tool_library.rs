use chipwise_cam::{Job, effective_tool_library, job::Library};
use serde_json::{Value, json};

use super::{Draft, number, optional_text, string};

impl Draft {
    /// The editable catalog includes cutters outside the current carousel.
    pub fn tool_catalog(&self) -> Result<Value, String> {
        effective_tool_library(&Job {
            tool_library: self.engine.tool_library.clone(),
            ..Job::default()
        })
    }

    pub(super) fn save_tool(&mut self, id: &str, body: &Value) -> Result<Value, String> {
        if id.is_empty()
            || id.len() > 128
            || !id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_-.:".contains(&c))
        {
            return Err(
                "Tool ID must be 1–128 characters using letters, digits, _, -, . or :.".into(),
            );
        }
        let catalog = self.tool_catalog()?;
        let tools = catalog["tools"].as_array().expect("native tool catalog");
        let find = |id: &str| tools.iter().find(|tool| tool["id"] == id);
        let existing = find(id);
        let source = optional_text(body, "copyFrom")?
            .map(|id| find(id).ok_or_else(|| format!("Unknown source tool {id:?}.")))
            .transpose()?;
        let base = existing.or(source);
        let mut tool = base.cloned().unwrap_or_else(|| json!({}));
        if let Some(source) = source.filter(|_| existing.is_none()) {
            tool["name"] = json!(format!("{} copy", string(&source["name"], "name")?));
            tool.as_object_mut().unwrap().remove("length_register");
            tool.as_object_mut().unwrap().remove("description");
        }
        // The native catalog flattens the effective dimensions but also retains
        // the original record. Remove aliases for fields this editor updates.
        let fields: &[(&str, &[&str])] = &[
            ("name", &["description"]),
            ("type", &["kind", "family"]),
            ("diameter", &["diameter_mm"]),
            ("flutes", &["flute_count"]),
            ("flute_length", &["flute_length_mm"]),
            ("overall_length", &["overall_length_mm"]),
            ("corner_radius", &["corner_radius_mm"]),
            ("shank_diameter", &["shank_diameter_mm"]),
            ("stickout", &["stickout_mm"]),
            ("holder_diameter", &["holder_diameter_mm", "holder"]),
            ("holder_length", &["holder_length_mm", "holder"]),
            (
                "point_angle",
                &["tip_angle", "tip_angle_deg", "angle", "included_angle_deg"],
            ),
            (
                "angle",
                &[
                    "tip_angle",
                    "tip_angle_deg",
                    "point_angle",
                    "included_angle_deg",
                ],
            ),
            ("tip_diameter", &["tip_diameter_mm"]),
            ("pitch_mm", &["pitch", "thread_pitch"]),
            ("neck_diameter", &["neck_diameter_mm"]),
            ("neck_length", &["neck_length_mm"]),
        ];
        for (key, _) in body.as_object().expect("validated tool request") {
            if !matches!(key.as_str(), "copyFrom" | "number" | "swapWith")
                && !fields.iter().any(|(field, _)| *field == key)
            {
                return Err(format!("Unknown editable tool field {key:?}."));
            }
        }
        for &(field, aliases) in fields {
            if let Some(value) = body.get(field) {
                let record = tool.as_object_mut().expect("native tool object");
                for alias in aliases {
                    if !body.get(*alias).is_some_and(|value| !value.is_null()) {
                        record.remove(*alias);
                    }
                }
                if let Some(geometry) = record.get_mut("geometry").and_then(Value::as_object_mut) {
                    geometry.remove(field);
                    for alias in aliases {
                        geometry.remove(*alias);
                    }
                }
                if value.is_null() {
                    record.remove(field);
                } else {
                    record.insert(field.into(), value.clone());
                }
            }
        }
        let swap_with = optional_text(body, "swapWith")?;
        let mut reassigned = None;
        let tool_number = if let Some(value) = body.get("number").filter(|value| !value.is_null()) {
            let number = value
                .as_u64()
                .filter(|number| (1..=u64::from(u32::MAX)).contains(number))
                .ok_or("Tool number must be a positive whole number.")?;
            if let Some(occupant) = tools
                .iter()
                .find(|tool| tool["id"] != id && tool["number"] == number)
            {
                let current = existing
                    .filter(|_| swap_with == occupant["id"].as_str())
                    .ok_or_else(|| {
                        format!(
                            "T{number} already belongs to {}.",
                            occupant["name"].as_str().unwrap_or("another tool")
                        )
                    })?;
                reassigned = Some((occupant, current["number"].clone()));
            }
            json!(number)
        } else if let Some(existing) = existing {
            existing["number"].clone()
        } else {
            json!(
                (1..=99)
                    .find(|n| !tools.iter().any(|tool| tool["number"] == *n))
                    .ok_or("Every tool number from T1 to T99 is in use.")?
            )
        };
        if swap_with.is_some() && reassigned.is_none() {
            return Err(
                "The tool in the requested pocket changed. Choose the pocket again.".into(),
            );
        }
        let record = tool.as_object_mut().unwrap();
        // The catalog also accepts these keys as serde aliases.
        record.remove("kind");
        record.remove("family");
        record.remove("tool_number");
        if record.contains_key("tool_material") {
            record.remove("material");
        }
        // Copying a bundled record to change its pocket or other geometry does
        // not make the inherited stickout an authored assembly measurement.
        if body.get("stickout").is_some_and(Value::is_number) {
            record.remove("stickout_is_estimate");
            record.insert("stickout_source".into(), json!("override"));
        } else if base.is_some_and(|base| {
            !self
                .engine
                .tool_library
                .tools
                .iter()
                .any(|row| row["id"] == base["id"])
        }) {
            record.insert("stickout_is_estimate".into(), json!(true));
            record.insert("stickout_source".into(), json!("auto"));
        }
        if body.get("type").is_some() && base.is_some_and(|source| source["type"] != tool["type"]) {
            // A different cutter family cannot inherit the previous family's
            // insert-specific cutting data or runout limits.
            let record = tool.as_object_mut().unwrap();
            for field in [
                "facing_limits",
                "material_overrides",
                "cutting_data_overrides",
            ] {
                record.remove(field);
            }
        }
        tool["id"] = json!(id);
        tool["number"] = tool_number.clone();
        validate_tool(&mut tool)?;
        let records = &mut self.engine.tool_library.tools;
        if let Some((occupant, number)) = &reassigned {
            let index = records
                .iter()
                .position(|row| row["id"] == occupant["id"])
                .unwrap_or_else(|| {
                    let mut inherited = (*occupant).clone();
                    inherited["stickout_is_estimate"] = json!(true);
                    inherited["stickout_source"] = json!("auto");
                    records.push(inherited);
                    records.len() - 1
                });
            let other = &mut records[index];
            other.as_object_mut().unwrap().remove("tool_number");
            other["number"] = number.clone();
        }
        if let Some(row) = records.iter_mut().find(|row| row["id"] == id) {
            *row = tool;
        } else {
            records.push(tool);
        }
        Library::new(&self.tool_catalog()?)?;
        if let Some(allowed) = self.settings["tools"]["allowed"].as_array_mut() {
            let reassigned_tools = existing
                .filter(|tool| tool["number"] != tool_number)
                .into_iter()
                .chain(reassigned.map(|(tool, _)| tool));
            // Older saved allowlists can refer to T numbers. Preserve the
            // selected cutter when its physical pocket changes.
            for tool in reassigned_tools {
                let alias = format!("T{}", tool["number"]);
                for entry in allowed.iter_mut().filter(|entry| **entry == alias) {
                    *entry = tool["id"].clone();
                }
            }
            if existing.is_none() && !allowed.iter().any(|value| value == id) {
                allowed.push(json!(id));
            }
        }
        Ok(json!({"toolId":id}))
    }
}

fn validate_tool(tool: &mut Value) -> Result<(), String> {
    let name = string(&tool["name"], "Tool name")?.trim();
    if name.is_empty() || name.len() > 200 || name.chars().any(char::is_control) {
        return Err("Enter a tool name between 1 and 200 characters.".into());
    }
    tool["name"] = json!(name);
    let length = |field| {
        let value = number(&tool[field], field)?;
        if !(1e-6..=1e6).contains(&value) {
            return Err(format!(
                "{field} must be a positive dimension in millimetres."
            ));
        }
        Ok(value)
    };
    let diameter = length("diameter")?;
    let flute = length("flute_length")?;
    let overall = length("overall_length")?;
    let stickout = length("stickout")?;
    let holder_length = length("holder_length")?;
    let holder_diameter = length("holder_diameter")?;
    let shank = tool["shank_diameter"].as_f64().unwrap_or(diameter);
    if !(1e-6..=holder_diameter).contains(&shank) {
        return Err("Shank diameter must be positive and fit inside the holder.".into());
    }
    if !(flute <= stickout && stickout < overall && stickout + holder_length <= 1e6) {
        return Err(
            "Stickout must expose the flutes and leave shank length inside the holder.".into(),
        );
    }
    if !tool["flutes"]
        .as_u64()
        .is_some_and(|n| (1..=1000).contains(&n))
    {
        return Err("Flute count must be a whole number from 1 to 1000.".into());
    }
    if tool["type"] != "ball_mill"
        && let Some(radius) = tool.get("corner_radius")
        && !(0.0..=diameter / 2.).contains(&number(radius, "corner radius")?)
    {
        return Err("Corner radius must be between zero and half the cutter diameter.".into());
    }
    let tip_height = match string(&tool["type"], "Tool type")? {
        "ball_mill" => {
            tool["corner_radius"] = json!(diameter / 2.);
            diameter / 2.
        }
        "bull_mill" => length("corner_radius")?,
        "drill" | "spot_drill" | "chamfer_mill" => {
            let chamfer = tool["type"] == "chamfer_mill";
            let field = if chamfer { "angle" } else { "point_angle" };
            let angle = number(&tool[field], field)?.to_radians();
            if !(0.001..std::f64::consts::PI - 0.001).contains(&angle) {
                return Err("Included angle must be between 0° and 180°.".into());
            }
            let tip = if chamfer {
                number(&tool["tip_diameter"], "tip diameter")?
            } else {
                0.
            };
            if !(0. ..diameter).contains(&tip) {
                return Err(
                    "Tip diameter must be nonnegative and smaller than the cutter diameter.".into(),
                );
            }
            (diameter - tip) / (2. * (angle / 2.).tan())
        }
        "tap" => {
            length("pitch_mm")?;
            0.
        }
        "thread_mill" => {
            let neck = length("neck_length")?;
            let neck_diameter = length("neck_diameter")?;
            if flute + neck > stickout || neck_diameter >= diameter || neck_diameter > shank {
                return Err(
                    "The thread mill's neck must fit the cutter and be exposed below the holder."
                        .into(),
                );
            }
            tool["tooth_height"] = json!(flute);
            0.
        }
        "end_mill" | "face_mill" => 0.,
        kind => return Err(format!("Unsupported tool type {kind:?}.")),
    };
    if tip_height > flute {
        return Err("The flute length must contain the complete cutter tip.".into());
    }
    Ok(())
}
