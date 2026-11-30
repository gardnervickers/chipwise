//! Native operation requests for STEP-selected finish, profile and hole tools.
use super::{Library, chosen, cutting, id, num, region, surface};
use crate::operation_chamfer::TIP_CLEARANCE;
use crate::operation_settings::{Settings, enum_value};
use serde_json::{Value, json};
use std::collections::HashMap;

pub(super) const NO_BALL_REST_TOOL: &str =
    "No ball end mill is available for the shallow rest finish";

fn parallel_ramp_angle(tool: &Value) -> Result<f64, String> {
    if let Some(center_cutting) = tool.get("center_cutting").filter(|v| !v.is_null())
        && center_cutting.as_bool() != Some(true)
    {
        return Err("parallel finishing requires a center-cutting end mill".into());
    }
    let shallow = chipwise_feeds::ramp_feed::SHALLOW_RAMP_MAX_ANGLE_DEG;
    match tool.get("max_ramp_angle_deg").filter(|v| !v.is_null()) {
        None => Ok(shallow),
        Some(value) => value
            .as_f64()
            .filter(|a| (0.0..90.0).contains(a))
            .map(|limit| shallow.min(limit))
            .ok_or_else(|| {
                "tool max_ramp_angle_deg must be at least 0 and below 90 degrees".into()
            }),
    }
}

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
                    if strategy != "waterline" {
                        parallel_ramp_angle(tool)?;
                    }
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
                let vise_floor = self.vise_floor.unwrap_or(self.stock_bottom);
                let limited_by_reach = reach_floor > requested.max(vise_floor);
                if wanted.get("floor_z_mm").is_some() && floor > requested + 1e-6 {
                    crate::job_policy::limit(
                        details,
                        Some("floorZ"),
                        "Use a shallower finish depth or change the tool or workholding",
                        json!(floor),
                    );
                    if reach_floor > vise_floor {
                        return Err(format!(
                            "floor_z_mm requests Z {requested:.2}. {} can reach Z {reach_floor:.2}; choose a cutter with at least {:.2} mm of usable reach and holder clearance to finish deeper.",
                            id(tool), self.top - requested + 0.01,
                        ));
                    }
                    return Err(format!(
                        "floor_z_mm requests Z {requested:.2}, below the vise clearance at Z {vise_floor:.2}. Raise the finish depth or finish deeper in another setup."
                    ));
                }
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
                    "retract_z_mm":retract, "feed_z_mm":retract,
                });
                if let Some(boundary) = containment {
                    request["limits"] = json!({"contain": boundary});
                }
                if strategy != "waterline"
                    && let Some(faces) = op["target_faces"]
                        .as_array()
                        .filter(|faces| !faces.is_empty())
                {
                    let faces = faces
                        .iter()
                        .map(|v| v.as_u64().ok_or("invalid 3D finishing face"))
                        .collect::<Result<Vec<_>, _>>()?;
                    request["contact_surface"] = crate::finish_scope::face_surface(op, &faces)?;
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
                    // Camlib first checks an air or side entry against remaining stock.
                    // If a ramp is needed, follow the selected pass at its plunge feed.
                    let angle = parallel_ramp_angle(tool)?;
                    if angle > 0. {
                        // A single ramp needs only an angle. Reversing through
                        // stock also needs a tool-supported minimum travel span.
                        let mut entry = json!({"kind":"ramp","angle_rad":angle.to_radians()});
                        if let Some(value) = tool.get("min_ramp_length_mm").filter(|v| !v.is_null())
                        {
                            let span = value
                                .as_f64()
                                .filter(|n| *n > 0.)
                                .ok_or("tool min_ramp_length_mm must be positive")?;
                            entry["min_length_mm"] = json!(span);
                        }
                        request["entry"] = entry;
                        request["limit_actual_ramp_angle"] = json!(true);
                    }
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
                    Err(_)
                        if profile
                            && tabs.is_null()
                            && wanted.get("tool").is_none()
                            && wanted.get("floor_z_mm").is_none() =>
                    {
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
                        let mut native_tabs =
                            contour_tabs(&tabs, num(&request, "boundary_tolerance_mm")?)?;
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
                let edge_ids = crate::operation_chamfer::edge_ids(op);
                let fits = |tool: &Value| {
                    crate::operation_chamfer::tool_fits(op, tool, self.top, top_z, depth, width, angle)
                        .map_err(|reason| {
                            if edge_ids.is_empty() {
                                reason
                            } else {
                                format!("Chamfer edge IDs {edge_ids}: {reason}")
                            }
                        })
                };
                tool = if let Some(selected) =
                    chosen(self.library, wanted, op_id, &["chamfer_mill"], fits, notes)?
                {
                    selected
                } else {
                    let candidates = self
                        .library
                        .tools
                        .iter()
                        .copied()
                        .filter(|tool| tool["type"] == "chamfer_mill");
                    let qualified = candidates.clone().filter(|tool| fits(tool).is_ok());
                    let selected = if self.top - top_z > 3. {
                        qualified.min_by(|a, b| {
                            a["diameter"]
                                .as_f64()
                                .unwrap_or(f64::INFINITY)
                                .total_cmp(&b["diameter"].as_f64().unwrap_or(f64::INFINITY))
                        })
                    } else {
                        qualified.take(1).next()
                    };
                    selected.ok_or_else(|| {
                        candidates
                            .filter_map(|tool| fits(tool).err())
                            .next()
                            .unwrap_or_else(|| {
                                format!(
                                    "Chamfer edge IDs {edge_ids} need a {}° included-angle chamfer mill. Add one to the job's tool library.",
                                    2. * angle
                                )
                            })
                    })?
                };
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
                    if num(tool, "point_angle")? > 90.01 {
                        return Err(
                            "the point does not fit the starting cone. Use a spot drill with a point angle of 90° or less".into()
                        );
                    }
                    let cutting_reach = self.top - depth;
                    if num(tool, "flute_length")? <= cutting_reach {
                        return Err(format!(
                            "the spot drill cannot reach the starting cone. Use more than {cutting_reach:.2} mm of flute length"
                        ));
                    }
                    let top = crate::fixture_planning::hole_holder_clearance_top(
                        scoped_fixtures,
                        &request,
                        tool,
                        self.top,
                    );
                    if !crate::job_policy::reaches(tool, top - depth) {
                        let stickout = crate::job_policy::required_stickout(tool, top - depth);
                        return Err(format!(
                            "the spot drill holder cannot clear the workholding. Use at least {stickout:.2} mm of stickout or change the workholding"
                        ));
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

/// A residual fix can offer a concrete operation only when the configured
/// library has a tool that fits the blend, reaches its floor and clears the holder.
pub(super) fn blend_repair(
    library: &Library<'_>,
    operation: &Value,
    corner: &Value,
    stock_top: f64,
    stock_bottom: f64,
    vise_floor: Option<f64>,
) -> Value {
    let repair = || -> Option<Value> {
        let max_diameter = 2. * corner["radius"].as_f64()?;
        let targets = serde_json::from_value::<Vec<u64>>(corner["targets"].clone()).ok()?;
        let geometry = crate::finish_scope::selected_surface(operation, &targets).ok()?;
        let floor = geometry["selected_floor_z"].as_f64()?.max(stock_bottom);
        if vise_floor.is_some_and(|limit| floor < limit) {
            return None;
        }
        let region = serde_json::from_value(geometry["finish_containment"].clone()).ok()?;
        let cap = library.data["max_stickout_mm"].as_f64();
        let tool = library.finish_mill(&["ball_mill", "bull_mill"], |tool| {
            let diameter = num(tool, "diameter")?;
            if diameter > max_diameter + 1e-6 {
                return Err("cutter is too large for the blend".into());
            }
            let reach = stock_top - floor;
            if crate::job_policy::milling_floor(tool, stock_top)? > floor
                || !crate::job_policy::reaches(tool, reach)
                || cap.is_some_and(|cap| cap < crate::job_policy::required_stickout(tool, reach))
            {
                return Err("cutter does not reach the blend floor with holder clearance".into());
            }
            crate::finish_scope::cutter_fits(&region, diameter / 2.)
        })?;
        Some(json!({"kind":"parallel", "targets":{"faces":targets},
            "toolId":id(tool), "params":{"floorZ":floor}}))
    };
    repair().unwrap_or(Value::Null)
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
    let depth = (top - floor).max(0.);
    let opening = op["max_tool_diameter"].as_f64();
    let corner = op["concave_corner_radius"].as_f64();
    let cap = library.data["max_stickout_mm"].as_f64();
    let fit_description = match (corner, opening) {
        (Some(radius), _) if opening.is_none_or(|opening| opening > 2. * radius) => {
            format!("R{radius:.3} inside corner needs Ø{:.3} mm or smaller", 2. * radius)
        }
        (_, Some(opening)) => format!("opening needs a cutter smaller than Ø{opening:.3} mm"),
        _ => "finishing region needs an end mill".into(),
    };
    let fits = |tool: &Value| {
        let size = num(tool, "diameter")?;
        if opening.is_some_and(|max| size >= max)
            || corner.is_some_and(|radius| size > 2. * radius + 1e-6)
        {
            return Err(format!("Ø{size:.3} mm does not fit. The {fit_description}."));
        }
        let flute = num(tool, "flute_length")?;
        if flute + 1e-6 < depth {
            return Err(format!(
                "the {fit_description} with at least {depth:.3} mm of cutting reach. This cutter has {flute:.3} mm of flute length."
            ));
        }
        let stickout = num(tool, "stickout")?;
        let available = stickout.min(cap.unwrap_or(stickout));
        let required = crate::job_policy::required_stickout(tool, depth);
        if available + 1e-7 < required {
            return Err(format!(
                "{available:.3} mm stickout does not clear the holder. Use at least {required:.3} mm stickout for {depth:.3} mm cutting reach."
            ));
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
        let tool = library
            .end_mills()
            .into_iter()
            .find(|tool| id(tool) == name)
            .ok_or_else(|| format!("no floor rest cutter {name} in the library"))?;
        fits(tool)?;
        return Ok(tool);
    }
    chosen(library, wanted, id(op), types, fits, notes)?
        .or_else(|| {
            let mut mills = library.end_mills().into_iter();
            if op["sharp_pocket"].is_object() {
                mills.find(|tool| fits(tool).is_ok())
            } else {
                mills.rfind(|tool| fits(tool).is_ok())
            }
        })
        .ok_or_else(|| format!(
            "No available end mill can finish this region. The {fit_description} with at least {depth:.3} mm cutting reach and {minimum_stickout:.3} mm stickout to clear the holder.",
            minimum_stickout = depth + 1.,
        ))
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
        if kind == "none" && wanted.get(distance_key).is_some() {
            return Err(format!(
                "{distance_key} requires a line or arc lead. Choose a lead type or clear its size."
            ));
        }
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

fn contour_tabs(tabs: &Value, boundary_tolerance_mm: f64) -> Result<Value, String> {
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
            contour["position_tolerance_mm"] = json!((width / 2.).max(boundary_tolerance_mm));
            contour["relocate_seam"] = json!(true);
        }
        _ => return Err("tab placement must be auto or positions".into()),
    }
    Ok(contour)
}

#[cfg(test)]
mod tab_placement_tests {
    use super::*;

    #[test]
    fn picked_tabs_from_saved_jobs_set_native_projection_tolerance_and_seam() {
        let positions = json!([[0.0, 10.0], [20.0, 10.0]]);
        for (width, expected) in [(0.01, 0.02), (3., 1.5)] {
            let saved = json!({"placement":"positions", "positions":positions, "width":width, "height":1.0});
            let native = contour_tabs(&saved, 0.02).unwrap();
            assert_eq!(native["positions_mm"], positions);
            assert_eq!(native["position_tolerance_mm"], expected);
            assert_eq!(native["relocate_seam"], true);
        }
        let even = contour_tabs(&json!({"count":2, "width":3., "height":1.}), 0.02).unwrap();
        assert!(even.get("position_tolerance_mm").is_none());
        assert!(even.get("relocate_seam").is_none());
    }
}
