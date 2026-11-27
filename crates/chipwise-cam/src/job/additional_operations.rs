//! Native operation requests for STEP-selected finish, profile and hole tools.
use super::{Library, TIP_CLEARANCE, chosen, cutting, id, num, region, surface};
use crate::operation_settings::{Settings, enum_value};
use serde_json::{Value, json};
use std::collections::HashMap;

pub(super) const NO_BALL_REST_TOOL: &str =
    "No ball end mill is available for the shallow rest finish";

pub(super) struct SetupTools<'a, 'b> {
    pub library: &'b Library<'a>,
    pub top: f64,
    pub stock_bottom: f64,
    pub part_bottom: f64,
    pub side_stock_mm: f64,
    pub clearance: f64,
    pub retract: f64,
    pub vise_floor: Option<f64>,
}

impl<'a> SetupTools<'a, '_> {
    pub fn build(
        &self,
        op: &Value,
        wanted: &Value,
        settings: &mut Settings,
        open_holes: &HashMap<String, f64>,
        deferred_pilots: &HashMap<String, String>,
        scoped_fixtures: &[&Value],
        notes: &mut Vec<String>,
        details: &mut Value,
    ) -> Result<(Value, &'a Value), String> {
        let kind = op["kind"].as_str().ok_or("missing operation kind")?;
        let op_id = id(op);
        let climb = settings.values["cut_direction"] == "climb";
        let reverse = !climb;
        let clearance = self.clearance;
        let retract = self.retract;
        let tool;
        let mut built = match kind {
            "flat_finish" => {
                let floor = num(op, "floor_z")?;
                tool = end_mill(self.library, self.top, op, wanted, floor, notes)?;
                json!({
                    "kind":"flat", "id":op_id, "tool":id(tool), "surface":surface(op)?,
                    "floor_z_mm":floor, "stepover_mm":num(tool,"diameter")? * 0.6,
                    "clearance_z_mm":clearance, "retract_z_mm":retract, "feed_z_mm":retract,
                })
            }
            "parallel_finish" | "waterline_finish" | "scallop_finish" => {
                let default = match kind {
                    "waterline_finish" => "waterline",
                    "scallop_finish" => "scallop",
                    _ => "parallel",
                };
                settings.resolve("finish_strategy", wanted, &Value::Null, json!(default));
                let default_floor = op["selected_floor_z"]
                    .as_f64()
                    .unwrap_or(num(op, "floor_z")?)
                    .max(self.stock_bottom);
                let requested = crate::job_policy::floor_override(
                    wanted,
                    default_floor,
                    self.stock_bottom,
                    self.top,
                )?;
                let floor = requested.max(self.vise_floor.unwrap_or(self.stock_bottom));
                let strategy = enum_value(
                    &settings.values["finish_strategy"],
                    "finish strategy",
                    &["parallel", "waterline", "scallop"],
                )?
                .to_owned();
                let use_automatic_band = wanted.get("finish_strategy").is_none();
                let band = |key: &str, full_range: f64| {
                    op[key]
                        .as_f64()
                        .filter(|_| use_automatic_band)
                        .unwrap_or(full_range)
                };
                let from = band("slope_from_deg", 0.);
                let to = band("slope_to_deg", 90.);
                let ball_rest = op["ball_rest"] == true && strategy == "parallel";
                let mut containment: Option<camlib::planar::PlanarRegion> = op
                    .get("finish_containment")
                    .cloned()
                    .map(serde_json::from_value)
                    .transpose()
                    .map_err(|error| format!("3D finishing boundary: {error}"))?;
                let types: &[&str] =
                    if ball_rest || strategy != "parallel" || from != 0. || to != 90. {
                        &["ball_mill"]
                    } else if op["selected_finish_flat"] == true {
                        &["end_mill", "bull_mill", "ball_mill"]
                    } else if op["prefer_corner_radius_tool"] == true && use_automatic_band {
                        &["bull_mill", "ball_mill"]
                    } else {
                        &["ball_mill", "bull_mill", "end_mill"]
                    };
                let fits = |tool: &Value| {
                    if crate::job_policy::milling_floor(tool, self.top)? >= self.top {
                        return Err("tool has no usable cutting reach".into());
                    }
                    if let Some(boundary) = &containment {
                        crate::finish_scope::cutter_fits(boundary, num(tool, "diameter")? / 2.)?;
                    }
                    Ok(())
                };
                let selected = chosen(self.library, wanted, op_id, types, fits, notes)?;
                tool = if ball_rest {
                    selected
                        .or_else(|| {
                            self.library
                                .tools
                                .iter()
                                .copied()
                                .filter(|tool| tool["type"] == "ball_mill" && fits(tool).is_ok())
                                .min_by(|a, b| {
                                    a["diameter"]
                                        .as_f64()
                                        .unwrap_or(f64::INFINITY)
                                        .total_cmp(&b["diameter"].as_f64().unwrap_or(f64::INFINITY))
                                })
                        })
                        .ok_or(NO_BALL_REST_TOOL)?
                } else {
                    selected.or_else(|| self.library.finish_mill(types, |tool| {
                        fits(tool)?;
                        if crate::job_policy::milling_floor(tool, self.top)? > floor {
                            return Err("tool does not reach the finishing floor".into());
                        }
                        Ok(())
                    })).or_else(|| self.library.finish_mill(types, fits))
                        .ok_or("no finishing mill matches the strategy, depth limit, and selected faces")?
                };
                let reach_floor = crate::job_policy::milling_floor(tool, self.top)?;
                let floor = floor.max(reach_floor);
                let limited_by_reach =
                    reach_floor > requested.max(self.vise_floor.unwrap_or(self.stock_bottom));
                if limited_by_reach
                    && (!ball_rest || self.library.data["tools_restricted"] == true)
                    && containment.is_none()
                {
                    containment =
                        crate::finish_scope::automatic_boundary(op, num(tool, "diameter")? / 2.)?;
                }
                if limited_by_reach && !ball_rest {
                    details["reachLimit"] = json!({"requested":requested,"floor":floor,
                        "top":floor + num(tool, "diameter")? / 2., "region":containment,
                        "faces":op["faces"],
                        "kind":strategy});
                    notes.push(format!("{op_id}: cutter reach limits 3D finishing to Z {:.2}; add a deeper finish with a longer tool", floor));
                }
                settings.set(
                    "floor_z_mm",
                    json!(floor),
                    if floor > requested {
                        "auto"
                    } else if wanted.get("floor_z_mm").is_some() {
                        "override"
                    } else {
                        "auto"
                    },
                );
                let mut request = json!({
                    "id":op_id, "tool":id(tool), "surface":surface(op)?, "floor_z_mm":floor,
                    "stock_to_leave_mm":0., "safety_margin_mm":0.01, "clearance_z_mm":clearance,
                    "retract_z_mm":retract, "feed_z_mm":retract, "ramp_entry":true,
                });
                if let Some(boundary) = containment {
                    request["limits"] = json!({"contain": boundary});
                }
                if strategy == "waterline" {
                    request["kind"] = json!("waterline");
                    request["floor_z_mm"] = json!(self.stock_bottom);
                    request["top_z_mm"] = json!(self.top);
                    let margin = num(op, "surface_error_mm")? + 0.011;
                    request["bottom_z_mm"] = json!(floor + margin);
                    request["stepdown_mm"] = json!(num(tool, "diameter")? * 0.12);
                    request["contour_error_mm"] = json!(0.05);
                    request["reverse"] = json!(climb);
                    request["simplify"] = json!(true);
                } else {
                    request["kind"] = json!("parallel");
                    if op["cross_finish"] == true {
                        request["axis"] = json!("y");
                    }
                    if ball_rest {
                        request["rest_threshold_mm"] = json!(0.05);
                    }
                    let pitch = num(tool, "diameter")? * 0.12;
                    let tight_blends = op["prefer_corner_radius_tool"] == true;
                    request["stepover_mm"] =
                        json!(if tight_blends { pitch.min(0.35) } else { pitch });
                    request["path_error_mm"] = json!(if tight_blends { 0.015 } else { 0.03 });
                    request["entry_air_gap_mm"] = json!(1.);
                    if strategy == "scallop" {
                        request["pattern"] = json!({"kind":"scallop"});
                    }
                    request["reverse"] = json!(reverse);
                }
                for (key, angle) in [("slope_from_deg", from), ("slope_to_deg", to)] {
                    request[key] = json!(angle);
                    settings.set(key, json!(angle), "auto");
                }
                request
            }
            "wall_finish" | "outside_profile" => {
                let profile = kind == "outside_profile";
                settings.resolve("tabs", wanted, &Value::Null, Value::Null);
                let tabs = settings.values["tabs"].clone();
                if !tabs.is_null() && !profile {
                    return Err("holding tabs apply to an outside profile".into());
                }
                let at_stock_bottom = (self.part_bottom - self.stock_bottom).abs() <= 1e-6;
                let breakthrough = if profile {
                    settings.resolve("breakthrough_mm", wanted, &Value::Null, json!(0.));
                    let amount = num(&settings.values, "breakthrough_mm")?;
                    if !(0. ..=1e6).contains(&amount) || (amount > 0. && !at_stock_bottom) {
                        return Err("Breakthrough must be nonnegative and requires the part bottom to match the blank bottom.".into());
                    }
                    amount
                } else {
                    0.
                };
                let lowest_floor = if profile {
                    self.part_bottom.max(self.stock_bottom) - breakthrough
                } else {
                    self.stock_bottom
                };
                let default_floor = if profile { lowest_floor } else { num(op, "floor_z")? };
                let floor = crate::job_policy::floor_override(
                    wanted,
                    default_floor,
                    lowest_floor,
                    self.top,
                )?;
                let reachable_floor = self.vise_floor.map_or(floor, |limit| floor.max(limit));
                let (picked, floor) =
                    match end_mill(self.library, self.top, op, wanted, reachable_floor, notes) {
                    Ok(tool) => (tool, floor),
                    Err(_) if profile && tabs.is_null() && wanted.get("tool").is_none() => {
                        let tool = self
                            .library
                            .end_mills()
                            .into_iter()
                            .max_by(|a, b| {
                                a["flute_length"]
                                    .as_f64()
                                    .unwrap_or(0.)
                                    .total_cmp(&b["flute_length"].as_f64().unwrap_or(0.))
                            })
                            .ok_or("no end mill for outside profile")?;
                        let limit = crate::job_policy::milling_floor(tool, self.top)?;
                        (tool, limit.max(self.stock_bottom))
                    }
                    Err(error) => return Err(error),
                };
                tool = picked;
                if tabs.is_null() && floor > reachable_floor {
                    details["reachLimit"] = json!({"requested":reachable_floor,"floor":floor,
                        "top":floor + 0.1});
                }
                settings.set(
                    "floor_z_mm",
                    json!(floor.max(reachable_floor)),
                    if floor != reachable_floor
                        || self
                            .vise_floor
                            .is_some_and(|limit| limit >= reachable_floor)
                    {
                        "auto"
                    } else if wanted.get("floor_z_mm").is_some() {
                        "override"
                    } else {
                        "calc"
                    },
                );
                let mut request = json!({
                    "kind":"contour", "id":op_id, "tool":id(tool),
                    "region":region(op_id, &op["outer"], &op["holes"]),
                    "boundaries":op["boundaries"].as_str().unwrap_or("outer"),
                    "floor_z_mm":floor, "stepdown_mm":num(tool,"flute_length")?,
                    "radial_allowance_mm":0., "bottom_allowance_mm":0., "boundary_tolerance_mm":0.01,
                    "reverse":climb, "lead_in_mm":0., "lead_out_mm":0.,
                    "clearance_z_mm":clearance, "retract_z_mm":retract, "feed_z_mm":retract,
                });
                if profile {
                    let target = self.vise_floor.map_or(floor, |limit| floor.max(limit))
                        + wanted["bottom_allowance_mm"].as_f64().unwrap_or(0.).max(0.);
                    let breakthrough = (self.stock_bottom - target).max(0.);
                    settings.set("depth_z_mm", json!(target), "calc");
                    configure_profile(wanted, settings, &mut request, self.side_stock_mm)?;
                    request["allow_breakthrough_mm"] = json!((self.stock_bottom - floor).max(0.));
                    let limited_by_vise = self.vise_floor.is_some_and(|limit| limit > floor);
                    if !limited_by_vise && target > self.stock_bottom + 1e-6 {
                        let remaining = (target - self.stock_bottom).max(0.);
                        notes.push(format!(
                            "{op_id}: profile ends at Z {target:.2} mm with {remaining:.2} mm of stock below the cut. Face and finish the outside profile in a second setup."
                        ));
                    } else if !limited_by_vise && tabs.is_null() {
                        let below = if breakthrough > 0. {
                            format!(" and cuts {breakthrough:.2} mm below the blank")
                        } else {
                            String::new()
                        };
                        notes.push(format!(
                            "{op_id}: this profile can free the part from the clamped stock skin{below}. Secure the retained part or add holding tabs."
                        ));
                    }
                    if !tabs.is_null() {
                        if target > self.stock_bottom {
                            return Err(if self.vise_floor.is_some() {
                                "Holding tabs require a profile through the blank. Set vise grip to 0 or choose different workholding.".into()
                            } else {
                                "holding tabs require a contour through the blank outside each tab"
                                    .into()
                            });
                        }
                        let mut native_tabs = contour_tabs(&tabs)?;
                        // Native tab height is relative to the cutter floor.
                        // Reported tab height is material above the actual blank bottom.
                        native_tabs["height_mm"] =
                            json!(num(&native_tabs, "height_mm")? + breakthrough);
                        request["tabs"] = native_tabs;
                    }
                }
                if let Some(islands) = op["islands"].as_array() {
                    request["region"]["components"]
                        .as_array_mut()
                        .expect("contour region")
                        .extend(
                            islands
                                .iter()
                                .map(|outer| json!({"outer":{"vertices":outer},"holes":[]})),
                        );
                }
                request
            }
            "edge_chamfer" => {
                if op["from_job_preference"] == true {
                    settings.set("auto_chamfer", json!(true), "job");
                }
                settings.resolve("width_mm", wanted, &Value::Null, op["width"].clone());
                settings.resolve(
                    "angle_deg",
                    wanted,
                    &Value::Null,
                    op.get("angle").cloned().unwrap_or(json!(45.)),
                );
                let width = num(&settings.values, "width_mm")?;
                let angle = num(&settings.values, "angle_deg")?;
                if width <= 0. || !(0. ..90.).contains(&angle) || angle == 0. {
                    return Err("chamfer width must be positive and the angle must be between 0 and 90 degrees".into());
                }
                let top_z = num(op, "top_z")?;
                let depth = (width + TIP_CLEARANCE) / angle.to_radians().tan();
                let fits = |tool: &Value| {
                    if (num(tool, "angle")? / 2. - angle).abs() > 0.01 {
                        return Err(
                            "tool included angle must be twice the requested chamfer angle".into(),
                        );
                    }
                    if num(tool, "diameter")? / 2.
                        < num(tool, "tip_diameter")? / 2. + TIP_CLEARANCE + width
                    {
                        return Err("chamfer mill is too narrow for the requested width".into());
                    }
                    if op["max_tool_diameter"]
                        .as_f64()
                        .is_some_and(|max| tool["diameter"].as_f64().is_some_and(|d| d > max))
                    {
                        return Err("chamfer mill is too wide for the recessed edge".into());
                    }
                    if num(tool, "stickout")? <= self.top - top_z + depth
                        || num(tool, "flute_length")? <= depth
                    {
                        return Err("chamfer mill cannot reach the selected edge".into());
                    }
                    Ok(())
                };
                tool = chosen(self.library, wanted, op_id, &["chamfer_mill"], fits, notes)?
                    .or_else(|| {
                        let candidates =
                            self.library.tools.iter().copied().filter(|tool| {
                                tool["type"] == "chamfer_mill" && fits(tool).is_ok()
                            });
                        if self.top - top_z > 3. {
                            candidates.min_by(|a, b| {
                                a["diameter"]
                                    .as_f64()
                                    .unwrap_or(f64::INFINITY)
                                    .total_cmp(&b["diameter"].as_f64().unwrap_or(f64::INFINITY))
                            })
                        } else {
                            candidates.take(1).next()
                        }
                    })
                    .ok_or("no chamfer mill matches the requested width and angle")?;
                json!({
                    "kind":"chamfer", "id":op_id, "tool":id(tool), "region":region(op_id, &op["outer"], &op["holes"]),
                    "boundaries":op["boundaries"], "top_z_mm":num(op,"top_z")?, "width_mm":width,
                    "clearance_z_mm":clearance, "tip_clearance_mm":TIP_CLEARANCE, "width_step_mm":null,
                    "boundary_tolerance_mm":0.01, "reverse":climb, "lead_in_mm":0., "lead_out_mm":0.,
                    "retract_z_mm":retract, "feed_z_mm":retract,
                })
            }
            "spot" => {
                let depth = num(op, "depth_z")?;
                let request = json!({
                    "kind":"drilling", "id":op_id, "centers_mm":op["centers"],
                    "depth_z_mm":depth, "depth_reference":"tip", "peck_mode":"full_retract",
                    "peck_mm":null, "retract_z_mm":retract, "clearance_z_mm":clearance,
                    "chip_break_lift_mm":1., "reentry_clearance_mm":0.5, "allow_breakthrough_mm":0.,
                    "retract_feed_mm_min":null, "canned_cycle":true,
                });
                let fits = |tool: &Value| {
                    if num(tool, "point_angle")? > 90.01
                        || num(tool, "flute_length")? <= self.top - depth
                    {
                        return Err(
                            "spot drill must fit and reach the selected starting cone".into()
                        );
                    }
                    let top = crate::fixture_planning::hole_holder_clearance_top(
                        scoped_fixtures,
                        &request,
                        tool,
                        self.top,
                    );
                    if !crate::job_policy::reaches(tool, top - depth) {
                        return Err(
                            "spot drill does not reach with the required holder clearance".into(),
                        );
                    }
                    Ok(())
                };
                tool = chosen(self.library, wanted, op_id, &["spot_drill"], fits, notes)?
                    .or_else(|| {
                        self.library
                            .tools
                            .iter()
                            .copied()
                            .find(|tool| tool["type"] == "spot_drill" && fits(tool).is_ok())
                    })
                    .ok_or("no spot drill reaches the targeted entry")?;
                let mut request = request;
                request["tool"] = json!(id(tool));
                request
            }
            "tap" => {
                let (major, pitch, minor) = (
                    num(op, "major")?,
                    num(op, "pitch")?,
                    num(op, "start_diameter")?,
                );
                let entry = num(op, "top_z")?;
                let mut open_z = self.stock_bottom;
                for feature in op["features"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .filter(|feature| !deferred_pilots.contains_key(*feature))
                {
                    open_z = open_z.max(
                        *open_holes
                            .get(feature)
                            .ok_or("tap needs its pilot drill operation first")?,
                    );
                }
                // Leave an extra pitch below the commanded tip for synchronized
                // reversal and reject blind requests that cannot reach this depth.
                let requested = num(op, "bottom_z")?;
                let depth = if op["through"] == true {
                    requested.max(open_z + pitch)
                } else if requested + 1e-7 >= open_z + pitch {
                    requested
                } else {
                    return Err("the drilled hole is too shallow for the requested tap depth and bottom clearance".into());
                };
                let fits = |tool: &Value| {
                    if (num(tool, "diameter")? - major).abs() > 0.01
                        || (num(tool, "pitch_mm")? - pitch).abs() > 0.001
                        || (tap_minor(tool)? - minor).abs() > 0.05
                        || num(tool, "flute_length")? <= entry - depth
                        || num(tool, "stickout")? <= self.top - depth
                    {
                        return Err(
                            "tap size, pitch, pilot diameter or reach does not match".into()
                        );
                    }
                    Ok(())
                };
                tool = chosen(self.library, wanted, op_id, &["tap"], fits, notes)?
                    .or_else(|| {
                        self.library
                            .tools
                            .iter()
                            .copied()
                            .find(|tool| tool["type"] == "tap" && fits(tool).is_ok())
                    })
                    .ok_or("no tap matches the requested thread and depth")?;
                settings.set("depth_z_mm", json!(depth), "calc");
                settings.set("pitch_mm", json!(pitch), "calc");
                if depth > requested + 0.01 {
                    notes.push(format!(
                        "{op_id}: tap stops above the exit to retain reversal clearance"
                    ));
                }
                json!({
                    "kind":"tapping", "id":op_id, "tool":id(tool), "centers_mm":op["centers"],
                    "pitch_mm":pitch, "depth_z_mm":depth, "bottom_clearance_mm":pitch, "entry_z_mm":entry,
                    "clearance_z_mm":clearance, "retract_z_mm":retract, "feed_z_mm":retract,
                })
            }
            _ => return Err(format!("unknown operation kind {kind}")),
        };
        cutting(&mut built, tool, !matches!(kind, "tap" | "spot"))?;
        if kind == "tap" {
            built
                .as_object_mut()
                .expect("native operation")
                .remove("feed_mm_min");
        }
        Ok((built, tool))
    }
}

pub(super) fn end_mill<'a>(
    library: &Library<'a>,
    top: f64,
    op: &Value,
    wanted: &Value,
    floor: f64,
    notes: &mut Vec<String>,
) -> Result<&'a Value, String> {
    let flat = op["kind"] == "flat_finish";
    let fits = |tool: &Value| {
        let size = num(tool, "diameter")?;
        let max = op["max_tool_diameter"].as_f64().unwrap_or(f64::INFINITY);
        if size >= max || num(tool, "flute_length")? <= top - floor + 0.001 {
            return Err("end mill does not fit or reach the selected finishing region".into());
        }
        if flat {
            crate::operation_patterns::tool_fits_flat(op, tool)?;
        }
        Ok(())
    };
    let types: &[&str] = if flat {
        &["end_mill", "bull_mill"]
    } else {
        &["end_mill"]
    };
    if let Some(name) = op["floor_rest_tool"].as_str() {
        return library
            .end_mills()
            .into_iter()
            .find(|tool| id(tool) == name)
            .ok_or_else(|| format!("no floor rest cutter {name} in the library"));
    }
    chosen(library, wanted, id(op), types, fits, notes)?
        .or_else(|| {
            let mut mills = library.end_mills().into_iter();
            if op["sharp_pocket"].is_object() {
                mills.find(|tool| fits(tool).is_ok())
            } else if !flat && let Some(radius) = op["concave_corner_radius"].as_f64() {
                mills
                    .clone()
                    .rfind(|tool| {
                        fits(tool).is_ok()
                            && num(tool, "diameter").is_ok_and(|size| size <= 2. * radius + 1e-6)
                    })
                    .or_else(|| mills.find(|tool| fits(tool).is_ok()))
            } else {
                mills.rfind(|tool| fits(tool).is_ok())
            }
        })
        .ok_or_else(|| "no end mill fits and reaches the selected finishing region".into())
}

fn configure_profile(
    wanted: &Value,
    settings: &mut Settings,
    operation: &mut Value,
    side_stock_mm: f64,
) -> Result<(), String> {
    let mut entry = json!({});
    for (direction, kind_key, distance_key) in [
        ("lead_in", "lead_in_type", "lead_in_mm"),
        ("lead_out", "lead_out_type", "lead_out_mm"),
    ] {
        settings.resolve(kind_key, wanted, &Value::Null, json!("line"));
        settings.resolve(distance_key, wanted, &Value::Null, json!((side_stock_mm + 1.).max(2.)));
        let kind = enum_value(&settings.values[kind_key], kind_key, &["arc", "line", "none"])?;
        let distance = num(&settings.values, distance_key)?;
        if kind != "none" && !(0.001..=1e6).contains(&distance) {
            return Err(format!("{distance_key} must be positive for a line or arc lead"));
        }
        entry[direction] = json!({"kind":kind, "size_mm":distance});
    }
    settings.resolve("start_point", wanted, &Value::Null, json!("auto"));
    if settings.values["start_point"] != "auto" {
        let point: [f64; 2] = serde_json::from_value(settings.values["start_point"].clone())
            .map_err(|_| "Profile start point must be auto or an [X, Y] pair in setup coordinates.")?;
        entry["start_xy_mm"] = json!(point);
    }
    operation["profile_entry"] = entry;
    settings.resolve("containment", wanted, &Value::Null, Value::Null);
    if !settings.values["containment"].is_null() {
        let bounds = &settings.values["containment"];
        let (x0, x1) = (num(bounds, "minX")?, num(bounds, "maxX")?);
        let (y0, y1) = (num(bounds, "minY")?, num(bounds, "maxY")?);
        if x0 >= x1 || y0 >= y1 {
            return Err("Containment needs ordered X and Y bounds.".into());
        }
        operation["limits"]["contain"] = region(
            "profile-containment",
            &json!([[x0,y0,0.],[x1,y0,0.],[x1,y1,0.],[x0,y1,0.]]),
            &json!([]),
        );
    }
    Ok(())
}

pub(super) fn tap_minor(tool: &Value) -> Result<f64, String> {
    if let Some(minor) = tool["minor_diameter"].as_f64() {
        return Ok(minor);
    }
    // The bundled cut taps declare the standard metric nominal diameter and pitch.
    let nominal = num(tool, "diameter")?;
    let pitch = num(tool, "pitch_mm")?;
    Ok((10. * (nominal - pitch)).round() / 10.)
}

fn contour_tabs(tabs: &Value) -> Result<Value, String> {
    let width = tabs["width"]
        .as_f64()
        .or_else(|| tabs["width_mm"].as_f64())
        .ok_or("tab width is required")?;
    let height = tabs["height"]
        .as_f64()
        .or_else(|| tabs["height_mm"].as_f64())
        .ok_or("tab height is required")?;
    if !width.is_finite() || !height.is_finite() || width <= 0. || height <= 0. {
        return Err("tab width and height must be finite and positive".into());
    }
    let mut contour = json!({"width_mm":width, "height_mm":height, "shape":"rectangle"});
    let count = tabs
        .get("count")
        .map(|value| {
            value
                .as_u64()
                .filter(|count| (1..=256).contains(count))
                .ok_or("tab count must be an integer between 1 and 256")
        })
        .transpose()?;
    let placement = tabs.get("placement").map_or(Ok("auto"), |value| {
        value.as_str().ok_or("tab placement must be a string")
    })?;
    match placement {
        "auto" | "evenly" | "auto evenly" => {
            if tabs.get("positions").is_some_and(|value| !value.is_null()) {
                return Err("use explicit placement to apply tab positions".into());
            }
            contour["count"] = json!(count.ok_or("tab count is required for automatic placement")?);
        }
        "positions" | "pick" | "typed" => {
            let positions: Vec<[f64; 2]> = serde_json::from_value(tabs["positions"].clone())
                .map_err(|_| "explicit tabs need XY positions in setup coordinates")?;
            if !(1..=256).contains(&positions.len())
                || positions.iter().flatten().any(|v| !v.is_finite())
            {
                return Err("explicit tabs need 1 to 256 finite XY positions".into());
            }
            if count.is_some_and(|count| count as usize != positions.len()) {
                return Err("tab count must match the number of explicit positions".into());
            }
            contour["positions_mm"] = json!(positions);
        }
        _ => return Err("tab placement must be auto or positions".into()),
    }
    Ok(contour)
}
