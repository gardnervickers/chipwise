//! Maps the workbench's Contour operation (stored as `outside_profile`) onto
//! the chart-space profiler. The existing resolved STEP targets supply bulged
//! boundary loops in setup coordinates.
//!
//! The strategy supports full-depth radial finishing and one optional spring
//! pass. A separate finish stepdown and repeated spring passes are refused. An
//! authored start applies to a single resolved loop. Containment needs the
//! shared Selection API.

use chipwise_camcore::{
    link::{EntryStyle, OrderingMode, StockLinking},
    pattern::Pattern,
    pipeline::{CollisionResponse, MoveFeeds, OpInput, Projection, Stage},
};
use chipwise_geom::{
    Point2, PointIn, Unit3, UnitIn, Vec3,
    plane2d::{Contour2, OffsetOptions, Region2, TabPlacement, TabShape},
};
use chipwise_ops_prismatic::contour::{
    Boundary, Compensation, Contour, Direction, Finishing, Lead, Ordering, Side, StockCutting, Tabs,
};
use chipwise_stockview::{DexelStock, PlaneFrame};
use chipwise_toolpath::{OpId, ToolId};
use serde_json::{Value, json};

use super::{NextPlanError, NextPlanInput, NextPlanner, PlanChain, PlannedOperation};

pub(super) struct Planner;

impl NextPlanner for Planner {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        let origin: [f64; 3] = serde_json::from_value(input.resolved_setup["origin_model"].clone())
            .map_err(|error| configure_error(&input, None, format!("Setup origin: {error}")))?;
        let invalid = |message| configure_error(&input, Some(origin), message);
        let frame = input.frame.clone().map_err(invalid)?;
        let chart = frame.chart();
        let policy = frame.policy();
        let operation = input.operation;
        let tab_error = |message| NextPlanError::HoldingTabs {
            operation: operation.id.clone(),
            message,
        };
        let calculated = operation.calculated.as_ref().unwrap_or(&Value::Null);
        let tool = input
            .tool
            .and_then(|tool| tool["id"].as_str())
            .ok_or_else(|| {
                invalid(
                    calculated["notes"][0]
                        .as_str()
                        .unwrap_or("Select an end mill for this contour")
                        .into(),
                )
            })?;
        let settings = Value::Object(operation.overrides.clone());
        let sizing = |field: &str| number(settings.get(field).unwrap_or(&calculated[field]), field);
        let resolved = |field: &str| number(&operation.params[field]["value"], field);
        let stock = crate::plan::stock_bounds(input.stock_bounds, input.operation_setup, false)
            .ok_or_else(|| invalid("Missing setup stock bounds".into()))?;
        let top = stock.max[2];
        let floor = resolved("floor_z_mm").map_err(invalid)?;
        let breakthrough = optional_number(settings.get("breakthrough_mm"), "breakthrough", 0.)
            .map_err(invalid)?;
        if breakthrough > 0. {
            let part = crate::plan::stock_bounds(input.part.bbox, input.operation_setup, false)
                .ok_or_else(|| invalid("Missing setup part bounds".into()))?;
            if (stock.min[2] - part.min[2]).abs() > 1e-6
                || crate::fixtures::lowest_side_depth(input.operation_setup).is_some()
                || settings.get("floor_z_mm").is_some()
            {
                return Err(invalid(
                    "Breakthrough requires the part and stock bottoms to match, without a vise depth limit or an explicit floor".into(),
                ));
            }
        }
        let allowance = optional_number(
            settings.get("bottom_allowance_mm"),
            "floor stock to leave",
            0.,
        )
        .map_err(invalid)?;
        let floor = crate::job_policy::contour_floor(floor, stock.min[2], breakthrough, allowance);
        if floor < stock.min[2] - breakthrough - 1e-6 {
            return Err(invalid(
                "The contour floor is below the allowed stock breakthrough".into(),
            ));
        }
        let direction = match settings["cut_direction"]
            .as_str()
            .or_else(|| operation.params["cut_direction"]["value"].as_str())
            .or(input.job.prefs.cut_direction.as_deref())
        {
            None if settings["cut_direction"].is_null() => Direction::Climb,
            Some("climb") => Direction::Climb,
            Some("conventional") => Direction::Conventional,
            _ => {
                return Err(invalid(
                    "Choose climb or conventional for cut direction".into(),
                ));
            }
        };
        let compensation = match settings["compensation"].as_str() {
            None if settings["compensation"].is_null() => Compensation::Computer,
            Some("computer") => Compensation::Computer,
            Some("wear") => Compensation::Wear,
            _ => return Err(invalid("Choose computer or wear compensation".into())),
        };
        if !settings["containment"].is_null() {
            return Err(invalid(
                "Contour containment requires the shared Selection API".into(),
            ));
        }

        let profile_entry = settings
            .get("profile_entry")
            .unwrap_or(&input.geometry["profile_entry"]);
        let profile_start = profile_start(&settings, profile_entry).map_err(invalid)?;
        let radial_stock = optional_number(
            settings
                .get("radial_allowance_mm")
                .or_else(|| settings.get("leave"))
                .or_else(|| operation.params["radial_allowance_mm"].get("value")),
            "radial stock to leave",
            0.,
        )
        .map_err(invalid)?;
        let finishing = finishing(&settings, calculated).map_err(invalid)?;
        let spring_pass = match count(
            settings
                .get("spring_passes")
                .or_else(|| settings.get("springPasses"))
                .or_else(|| operation.params["spring_passes"].get("value")),
            "spring passes",
        )
        .map_err(invalid)?
        {
            0 => false,
            1 => true,
            _ => {
                return Err(invalid(
                    "The contour strategy supports one spring pass".into(),
                ));
            }
        };
        let tolerance = input.job.finish_tolerance_mm;
        let mut boundaries =
            boundaries(input.geometry, &settings["side"], tolerance).map_err(invalid)?;
        if let Some(start) = profile_start {
            let [boundary] = boundaries.as_mut_slice() else {
                return Err(invalid(
                    "An authored start requires one contour loop".into(),
                ));
            };
            *boundary = boundary
                .clone()
                .with_start_near(start, tolerance)
                .map_err(|error| invalid(error.to_string()))?;
        }
        let ordering = if boundaries
            .iter()
            .any(|boundary| boundary.side == Side::Outside)
        {
            Ordering::ByLoop
        } else {
            Ordering::ByDepth
        };
        let mut tabs = tabs(&settings["tabs"]).map_err(tab_error)?;
        if let Some(tabs) = &mut tabs {
            let flip = input.resolved_setup["automatic_flip"].is_object()
                && input.geometry["required_flip_cut"] == true
                && boundaries
                    .iter()
                    .all(|boundary| boundary.side == Side::Outside && boundary.contour.is_closed());
            let bottom = if flip {
                let incoming = input.chain.job_stock.query_view().ok_or_else(|| {
                    tab_error("Holding tabs on a flip need a carried stock snapshot.".into())
                })?;
                flip_web_bottom(&incoming, frame.frame, &boundaries, radial_stock, tolerance)
                    .map_err(tab_error)?
            } else {
                stock.min[2]
            };
            if floor > bottom + 1e-6 {
                let adjustment = if crate::fixtures::lowest_side_depth(input.operation_setup)
                    .is_some_and(|limit| limit > bottom + 1e-6)
                {
                    "The vise depth limit prevents cutting through this blank. Review workholding or turn off holding tabs."
                } else if allowance > 0.0 {
                    "Clear the floor stock allowance and set the floor to the stock bottom, or turn off holding tabs."
                } else {
                    "Set the floor to the stock bottom or turn off holding tabs."
                };
                return Err(tab_error(format!(
                    "The contour floor at Z {floor:.3} mm leaves a continuous web above the stock bottom at Z {bottom:.3} mm. {adjustment}"
                )));
            }
            tabs.height += (bottom - floor).max(0.);
        }
        let pattern = Contour {
            boundaries,
            top,
            floor,
            stepdown: if calculated["full_depth_finish"] == true {
                top - floor
            } else {
                sizing("stepdown_mm").map_err(invalid)?
            },
            radial_stock,
            direction,
            finishing,
            spring_pass,
            tabs,
            ordering,
            compensation,
        };
        let wear = compensation == Compensation::Wear;
        let mut links = pattern.link_options(
            lead(&settings, profile_entry, "lead_in", wear).map_err(invalid)?,
            lead(&settings, profile_entry, "lead_out", wear).map_err(invalid)?,
        );
        // When the horizontal lead cannot start in air, feed from outside the
        // blank or ramp along a checked straight portion of the contour.
        let span = Vec3::from_array(stock.max) - Vec3::from_array(stock.min);
        let ramp_angle = 8.0_f64.to_radians();
        links.entry = vec![
            EntryStyle::FromOutsideStock {
                max_distance: span.length(),
            },
            EntryStyle::RampAlongPass { ramp_angle },
            EntryStyle::RampZigzag { ramp_angle },
        ];
        let clearance = settings
            .get("clearance_z_mm")
            .map(|value| number(value, "clearance height"))
            .transpose()
            .map_err(invalid)?;
        if let Some(clearance) = clearance {
            if clearance < top {
                return Err(invalid(
                    "Clearance height must be at or above the incoming stock".into(),
                ));
            }
            links.safe_distance = clearance - top;
        }
        let feed = sizing("feed_mm_min").map_err(invalid)?;
        let plunge = sizing("plunge_mm_min").map_err(invalid)?;
        let rpm = sizing("spindle_rpm").map_err(invalid)?;
        if rpm <= 0. {
            return Err(invalid("Spindle speed must be positive".into()));
        }
        let stock_profile = pattern
            .boundaries
            .iter()
            .all(|boundary| boundary.side == Side::Outside);
        let mut rough_rpm = rpm;
        let mut finish_feed = feed;
        let cutting = if stock_profile {
            let modeled = |field: &str| number(&calculated[field], field).map_err(invalid);
            let rough_model_rpm = modeled("roughing_spindle_rpm")?;
            let slot_model_rpm = modeled("slotting_spindle_rpm")?;
            if settings.get("spindle_rpm").is_none() {
                rough_rpm = rpm.min(rough_model_rpm).min(slot_model_rpm);
            }
            let scaled = |feed: f64, model_rpm: f64| feed * (rough_rpm / model_rpm).min(1.0);
            finish_feed = if settings.get("feed_mm_min").is_some() {
                feed
            } else {
                scaled(feed, rpm)
            };
            let rough_feed = sizing("roughing_feed_mm_min").map_err(invalid)?;
            let rough_feed = if settings.get("roughing_feed_mm_min").is_some() {
                rough_feed
            } else {
                scaled(rough_feed, rough_model_rpm)
            };
            Some(StockCutting {
                finish_stepover: finishing
                    .map_or(sizing("stepover_mm").map_err(invalid)?, |finish| {
                        finish.stepover
                    }),
                rough_stepover: sizing("roughing_stepover_mm").map_err(invalid)?,
                rough_stepdown: sizing("roughing_stepdown_mm").map_err(invalid)?,
                rough_feed,
                slot_stepdown: modeled("slotting_stepdown_mm")?,
                slot_feed: scaled(modeled("slotting_feed_mm_min")?, slot_model_rpm),
            })
        } else {
            None
        };
        let from_stock = cutting.map(|cutting| {
            pattern
                .from_stock(cutting)
                .with_feeds(finish_feed, plunge.min(cutting.slot_feed))
        });
        let strategy = from_stock
            .as_ref()
            .map_or(&pattern as &dyn Pattern, |pattern| pattern);
        let op = OpInput {
            op: OpId(operation.id.clone()),
            tool: ToolId(tool.into()),
            chart: &chart,
            region: None,
            pattern: strategy,
            policy: &policy,
            projection: Projection::CheckOnly,
            fit_located_arcs: false,
            collision_response: CollisionResponse::Fail,
            allowance: 0.,
            depth: floor,
            feeds: MoveFeeds {
                cut: feed,
                lead: feed,
                plunge,
                ramp: plunge,
                link: feed,
                retract: feed,
                rapid: None,
            },
            clearance_margin: links.safe_distance,
            parameters: Default::default(),
        };
        let mut planned = if from_stock.is_some() {
            // Generated rough paths enter from proven air or start with a ramp
            // on their own ring. An independent tangent entry can open a new slot.
            links.ordering = OrderingMode::AsPrepared;
            // Check prepared exterior links against the larger incoming
            // snapshot first. If a link needs material removed by an earlier
            // pass, retry with rolling stock as the clearance source.
            let mut incoming = links.clone();
            incoming.stock_linking = StockLinking::Incoming;
            incoming.local_stock_clearance = true;
            match chain(&op, incoming) {
                Err(NextPlanError::Pipeline { source, .. }) if source.stage == Stage::Linking => {
                    chain(&op, links)
                }
                result => result,
            }
        } else {
            chain(&op, links)
        }?;
        let mut spindle = rpm;
        if let Some(stock_pattern) = from_stock {
            let report = stock_pattern.report();
            let mut readouts = json!({
                "finishing": {
                    "stepdownMm": report.finish_stepdown,
                    "feedMmMin": if report.rough_rings > 0 { finish_feed } else { feed },
                },
            });
            let mut notes = Vec::new();
            if let Some(cutting) = cutting.filter(|_| report.rough_rings > 0) {
                spindle = rough_rpm;
                if report.rough_stepdown > 0.0 {
                    readouts["roughing"] = json!({
                        "stepdownMm": report.rough_stepdown,
                        "feedMmMin": cutting.rough_feed,
                    });
                }
                if report.slot_stepdown > 0.0 {
                    readouts["slotting"] = json!({
                        "stepdownMm": report.slot_stepdown,
                        "feedMmMin": cutting.slot_feed,
                    });
                }
                if report.rough_rings > 12 {
                    notes.push(format!(
                        "This contour needs {} roughing rings. Consider an adaptive or dedicated roughing operation.",
                        report.rough_rings
                    ));
                }
            }
            planned.execution = Some(super::OperationExecution {
                readouts: json!({"contourPasses": readouts}),
                notes,
            });
        }
        planned.spindle_rpm = Some(spindle);
        Ok(planned)
    }
}

fn flip_web_bottom(
    stock: &DexelStock,
    frame: PlaneFrame,
    boundaries: &[Boundary],
    radial_stock: f64,
    tolerance: f64,
) -> Result<f64, String> {
    // Look beneath the flipped part, alongside the retained wall. The clamped
    // part extends farther down than this web. Allow for transverse dexel error
    // so the finished wall itself does not count as stock outside the profile.
    let down = frame.apply_unit(UnitIn::new(Unit3::NEG_Z)).into_inner();
    let wall = Region2::from_contours(
        boundaries
            .iter()
            .map(|boundary| boundary.contour.clone())
            .collect(),
        tolerance,
    )
    .map_err(|error| error.to_string())?;
    let probes = wall
        .offset(
            radial_stock + 2.0 * tolerance,
            OffsetOptions {
                tolerance_mm: (tolerance / 8.0).clamp(1e-7, 0.01),
            },
        )
        .map_err(|error| error.to_string())?;
    let mut remaining_samples = 100_000_usize;
    let mut bottom = f64::INFINITY;
    for component in probes.region.components() {
        for segment in component.outer.segments() {
            let count = (segment.length() / tolerance).ceil() as usize;
            remaining_samples = remaining_samples.checked_sub(count).ok_or_else(|| {
                "The flip contour exceeds the carried stock sampling limit.".to_owned()
            })?;
            for sample in 0..count {
                let xy = segment.point_at((sample as f64 + 0.5) / count as f64);
                let origin = frame.apply_point(PointIn::new(xy.extend(0.0))).into_inner();
                if let Some(height) = stock
                    .height_at(origin, down)
                    .map_err(|error| error.to_string())?
                {
                    bottom = bottom.min(-height);
                }
            }
        }
    }
    if bottom.is_finite() {
        Ok(bottom)
    } else {
        Err("No carried web was found alongside the flip contour.".into())
    }
}

fn configure_error(
    input: &NextPlanInput<'_>,
    location: Option<[f64; 3]>,
    message: String,
) -> NextPlanError {
    NextPlanError::Strategy {
        operation: input.operation.id.clone(),
        stage: "Contour setup".into(),
        location,
        message,
    }
}

fn number(value: &Value, label: &str) -> Result<f64, String> {
    value
        .as_f64()
        .filter(|number| number.is_finite())
        .ok_or_else(|| format!("{label} must be a finite number"))
}

fn optional_number(value: Option<&Value>, label: &str, default: f64) -> Result<f64, String> {
    value.map_or(Ok(default), |value| {
        let value = number(value, label)?;
        if value < 0. {
            return Err(format!("{label} must be nonnegative"));
        }
        Ok(value)
    })
}

fn count(value: Option<&Value>, label: &str) -> Result<usize, String> {
    value.map_or(Ok(0), |value| {
        let n = number(value, label)?;
        if n.fract() != 0. || !(0. ..=256.).contains(&n) {
            return Err(format!("{label} must be a whole number between 0 and 256"));
        }
        Ok(n as usize)
    })
}

fn boundaries(target: &Value, side: &Value, tolerance: f64) -> Result<Vec<Boundary>, String> {
    let side = match side.as_str() {
        None if side.is_null() => None,
        Some("outside") => Some(Side::Outside),
        Some("inside") => Some(Side::Inside),
        Some("on") => Some(Side::On),
        _ => return Err("Choose outside, inside, or on for contour side".into()),
    };
    let regions = target["regions"]
        .as_array()
        .map_or(std::slice::from_ref(target), Vec::as_slice);
    let mut result = Vec::new();
    for region in regions {
        let start = result.len();
        let mut add = |value: &Value, default_side| {
            let vertices: Vec<[f64; 3]> = serde_json::from_value(value.clone())
                .map_err(|error| format!("Contour boundary: {error}"))?;
            let contour = Contour2::from_bulges(&vertices, true, tolerance)
                .map_err(|error| format!("Contour boundary: {error}"))?;
            result.push(Boundary {
                contour,
                side: side.unwrap_or(default_side),
            });
            Ok::<(), String>(())
        };
        let which = region["boundaries"].as_str().unwrap_or("outer");
        if matches!(which, "outer" | "all") && !region["outer"].is_null() {
            add(&region["outer"], Side::Outside)?;
        }
        if matches!(which, "holes" | "all") {
            for hole in region["holes"].as_array().into_iter().flatten() {
                add(hole, Side::Inside)?;
            }
        }
        if result.len() == start {
            return Err("The selected target has no resolved contour boundary".into());
        }
    }
    Ok(result)
}

fn finishing(settings: &Value, calculated: &Value) -> Result<Option<Finishing>, String> {
    let passes = count(
        settings
            .get("finish_passes")
            .or_else(|| settings.get("finishPasses")),
        "finish passes",
    )?;
    if passes == 0 {
        return Ok(None);
    }
    if settings["finish_stepdown_mode"] == "value" || settings["finishStepdownMode"] == "value" {
        return Err("Radial finishing uses full depth; remove the separate finish stepdown".into());
    }
    let stepover = settings
        .get("finish_stepover_mm")
        .or_else(|| settings.get("stepover_mm"))
        .unwrap_or(&calculated["stepover_mm"]);
    Ok(Some(Finishing {
        count: passes,
        stepover: number(stepover, "finish stepover")?,
    }))
}

fn lead(settings: &Value, entry: &Value, name: &str, wear: bool) -> Result<Lead, String> {
    let kind = settings
        .get(format!("{name}_type"))
        .or_else(|| entry[name].get("kind"))
        .map(|value| value.as_str().ok_or("Contour lead type must be a string"))
        .transpose()?;
    let size = settings
        .get(format!("{name}_mm"))
        .or_else(|| entry[name].get("size_mm"))
        .map(|value| number(value, "lead size"))
        .transpose()?;
    let default = if (!wear && size.is_none()) || size == Some(0.) {
        "none"
    } else {
        "line"
    };
    let size = size.unwrap_or(2.);
    match kind.unwrap_or(default) {
        "arc" if size > 0. => Ok(Lead::Arc(size)),
        "arc_with_line" if size > 0. => Ok(Lead::ArcWithLine(size)),
        "line" if size > 0. => Ok(Lead::Line(size)),
        "arc" | "arc_with_line" | "line" => Err("Arc and line leads need a positive size".into()),
        "none" => Ok(Lead::None),
        _ => Err("Choose line, arc, arc with line, or none for the contour lead".into()),
    }
}

fn profile_start(settings: &Value, entry: &Value) -> Result<Option<Point2>, String> {
    let value = settings.get("start_point").unwrap_or(&entry["start_xy_mm"]);
    if value.is_null() || value == "auto" {
        return Ok(None);
    }
    let point: [f64; 2] = serde_json::from_value(value.clone())
        .map_err(|_| "Profile start must be auto or a setup XY point")?;
    let point = Point2::from_array(point);
    if !point.is_finite() {
        return Err("Profile start must be finite".into());
    }
    Ok(Some(point))
}

fn tabs(value: &Value) -> Result<Option<Tabs>, String> {
    if value.is_null() || value == false {
        return Ok(None);
    }
    let placement = match value["placement"].as_str().unwrap_or("auto") {
        "auto" | "evenly" | "auto evenly" => {
            if let Some(spacing) = value.get("spacing_mm") {
                TabPlacement::Spacing(number(spacing, "tab spacing")?)
            } else {
                TabPlacement::Count(count(value.get("count"), "tab count")?)
            }
        }
        "positions" | "pick" | "typed" => {
            let points: Vec<[f64; 2]> = serde_json::from_value(value["positions"].clone())
                .map_err(|error| format!("Tab positions must be setup XY coordinates: {error}"))?;
            TabPlacement::Positions(points.into_iter().map(Point2::from_array).collect())
        }
        _ => return Err("Choose automatic spacing or setup XY positions for tabs".into()),
    };
    let width = number(
        value.get("width").unwrap_or(&value["width_mm"]),
        "tab width",
    )?;
    let height = number(
        value.get("height").unwrap_or(&value["height_mm"]),
        "tab height",
    )?;
    let shape = match value["shape"].as_str() {
        None | Some("rectangle") => TabShape::Rectangle,
        Some("trapezoid") => TabShape::Trapezoid {
            rise_per_mm: optional_number(value.get("rise_per_mm"), "tab ramp rise", 1.)?,
        },
        _ => return Err("Choose rectangle or trapezoid for tab shape".into()),
    };
    Ok(Some(Tabs {
        placement,
        shape,
        width,
        height,
        corner_clearance: optional_number(
            value.get("corner_clearance_mm"),
            "tab corner clearance",
            0.,
        )?,
        on_finishing: value["on_finishing"].as_bool().unwrap_or(true),
    }))
}

#[cfg(test)]
mod tests;
