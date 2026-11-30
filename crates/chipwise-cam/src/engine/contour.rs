//! Maps the workbench's Contour operation (stored as `outside_profile`) onto
//! the chart-space profiler. The existing resolved STEP targets supply bulged
//! boundary loops in setup coordinates.
//!
//! The strategy supports full-depth radial finishing and one optional spring
//! pass. A separate finish stepdown and repeated spring passes are refused. An
//! authored start applies to a single resolved loop. Containment needs the
//! shared Selection API. Wear compensation needs support in the TCP post.

use chipwise_camcore::{
    axis::Fixed,
    chart::PlaneChart,
    link::EntryStyle,
    pipeline::{CollisionResponse, MoveFeeds, OpInput, Projection},
};
use chipwise_geom::{
    Point2, Point3, Rigid, Unit3, Vec3,
    plane2d::{Contour2, TabPlacement, TabShape},
};
use chipwise_ops_prismatic::contour::{
    Boundary, Compensation, Contour, Direction, Finishing, Lead, Ordering, Side, Tabs,
};
use chipwise_toolpath::{MachineEvent, OpId, Span, SpindleDirection, ToolId};
use serde_json::Value;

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
        let mount = super::environment::setup_mount(input.resolved_setup).map_err(invalid)?;
        let [x, y, z] = [0, 4, 8].map(|i| {
            let rows = &mount.work_from_part;
            Unit3::new(Vec3::new(rows[i], rows[i + 1], rows[i + 2]))
                .ok_or_else(|| invalid("Invalid setup axes".into()))
        });
        let chart = PlaneChart::new(
            Rigid::from_axes(Point3::from_array(origin), x?, y?, 1e-9)
                .map_err(|error| invalid(error.to_string()))?,
        );
        let policy = Fixed(z?);
        let operation = input.operation;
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
        let stock = crate::plan::stock_bounds(input.stock_bounds, input.resolved_setup, false)
            .ok_or_else(|| invalid("Missing setup stock bounds".into()))?;
        let top = stock.max[2];
        let mut floor = resolved("floor_z_mm").map_err(invalid)?;
        let breakthrough = optional_number(settings.get("breakthrough_mm"), "breakthrough", 0.)
            .map_err(invalid)?;
        if breakthrough > 0. {
            let part = crate::plan::stock_bounds(input.part.bbox, input.resolved_setup, false)
                .ok_or_else(|| invalid("Missing setup part bounds".into()))?;
            if (stock.min[2] - part.min[2]).abs() > 1e-6
                || crate::fixtures::lowest_side_depth(input.resolved_setup).is_some()
                || settings.get("floor_z_mm").is_some()
            {
                return Err(invalid(
                    "Breakthrough requires the part and stock bottoms to match, without a vise depth limit or an explicit floor".into(),
                ));
            }
            floor = stock.min[2] - breakthrough;
        }
        floor += optional_number(
            settings.get("bottom_allowance_mm"),
            "floor stock to leave",
            0.,
        )
        .map_err(invalid)?;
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
        match settings["compensation"].as_str() {
            None if settings["compensation"].is_null() => {}
            Some("computer") => {}
            Some("wear") => {
                return Err(invalid(
                    "Wear compensation is unavailable in the TCP post".into(),
                ));
            }
            _ => return Err(invalid("Choose computer or wear compensation".into())),
        }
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
                .or_else(|| settings.get("leave")),
            "radial stock to leave",
            0.,
        )
        .map_err(invalid)?;
        let finishing = finishing(&settings, calculated).map_err(invalid)?;
        let spring_pass = match count(
            settings
                .get("spring_passes")
                .or_else(|| settings.get("springPasses")),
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
        let tabs = tabs(&settings["tabs"], (stock.min[2] - floor).max(0.)).map_err(invalid)?;
        if tabs.is_some() && floor > stock.min[2] + 1e-6 {
            return Err(invalid(
                "Holding tabs require a contour through the blank outside each tab".into(),
            ));
        }
        let pattern = Contour {
            boundaries,
            top,
            floor,
            stepdown: sizing("stepdown_mm").map_err(invalid)?,
            radial_stock,
            direction,
            finishing,
            spring_pass,
            tabs,
            ordering,
            compensation: Compensation::Computer,
        };
        let mut links = pattern.link_options(
            lead(&settings, profile_entry, "lead_in").map_err(invalid)?,
            lead(&settings, profile_entry, "lead_out").map_err(invalid)?,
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
        let mut planned = chain(
            &OpInput {
                op: OpId(operation.id.clone()),
                tool: ToolId(tool.into()),
                chart: &chart,
                region: None,
                pattern: &pattern,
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
            },
            links,
        )?;
        if let Some(path) = &mut planned.path {
            path.spans.insert(
                0,
                Span::Event(MachineEvent::Spindle {
                    rpm,
                    direction: SpindleDirection::Cw,
                }),
            );
        }
        Ok(planned)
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

fn lead(settings: &Value, entry: &Value, name: &str) -> Result<Lead, String> {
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
    let default = if size.is_none_or(|size| size == 0.) {
        "none"
    } else {
        "line"
    };
    let size = size.unwrap_or(2.);
    match kind.unwrap_or(default) {
        "arc" if size > 0. => Ok(Lead::Arc(size)),
        "line" if size > 0. => Ok(Lead::Line(size)),
        "arc" | "line" => Err("Arc and line leads need a positive size".into()),
        "none" => Ok(Lead::None),
        _ => Err("Choose arc, line, or none for the contour lead".into()),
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

fn tabs(value: &Value, breakthrough: f64) -> Result<Option<Tabs>, String> {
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
        height: height + breakthrough,
        corner_clearance: optional_number(
            value.get("corner_clearance_mm"),
            "tab corner clearance",
            0.,
        )?,
        on_finishing: value["on_finishing"] == true,
    }))
}

#[cfg(test)]
mod tests;
