//! 2D Contour resolves every pick into directed guides. Wall geometry adds
//! local axial limits, model clearance and incoming-stock proofs. A through
//! profile can instead carry bridges and a blank-relative breakthrough.
use chipwise_camcore::{
    link::{EntryStyle, LeadLog, LeadShape, LeadStyle},
    pattern::{Pass, Pattern, PatternCtx},
    pipeline::{CollisionResponse, MoveFeeds, OpInput, PlanError, Projection, Stage},
};
use chipwise_geom::{
    Point2, Point3, PointIn, Vec3,
    plane2d::{Contour2, Seg2, TabPlacement, TabShape},
};
use chipwise_ops_prismatic::contour::{
    Boundary, Compensation, Contour, DEFAULT_RAMP_ANGLE_DEG, Direction, Finishing, Lead, Ordering,
    Side, StockCutting, Tabs,
};
use chipwise_toolpath::{MoveKind, OpId, Span, ToolId, Toolpath};
use serde_json::{Value, json};
use std::sync::Mutex;

use super::ramp_feed::RAMP_FEED_READOUT;
use super::spec::{
    heights::{Slot, automatic_contour_top},
    params::{self, Param, SettingSource},
};
use super::{
    NextPlanError, NextPlanInput, NextPlanner, PlanChain, PlannedOperation,
    leads::{Leads, WEAR_LEAD_LINE_MM, outcomes_except, shape_set},
};
use crate::intent::ProfileIntent;

pub(crate) mod bands;
mod stock_links;

/// An operation may carry multiple independently bounded wall runs.
pub(crate) fn has_walls(geometry: &Value) -> bool {
    let runs = regions(geometry);
    !runs.is_empty()
        && runs.iter().all(|run| {
            run["wall_bands"]
                .as_array()
                .is_some_and(|bands| !bands.is_empty())
        })
}

enum Schedule {
    Levels(ProfileProcess),
    Bands(bands::BandLimits),
}

struct PassSettings {
    direction: Direction,
    radial_stock: f64,
    spring_pass: bool,
}

fn pass_settings(input: &NextPlanInput<'_>) -> Result<PassSettings, String> {
    let operation = input.operation;
    let settings = operation.overrides();
    let direction_override = params::CUT_DIRECTION.get(&settings);
    let direction = match params::CUT_DIRECTION
        .decode(direction_override)
        .or_else(|| {
            params::CUT_DIRECTION.decode(params::CUT_DIRECTION.get_resolved(&operation.params()))
        })
        .or_else(|| params::CUT_DIRECTION.decode(params::CUT_DIRECTION.get(operation.calculated())))
        .or(input.job().prefs().cut_direction.as_deref())
    {
        None if direction_override.is_none_or(Value::is_null) => Direction::Climb,
        Some("climb") => Direction::Climb,
        Some("conventional") => Direction::Conventional,
        _ => {
            return Err("Choose climb or conventional for cut direction".into());
        }
    };
    let direction = match params::CONTOUR_BOTH_WAYS.get(&settings) {
        None => direction,
        Some(value) => match params::CONTOUR_BOTH_WAYS.decode(Some(value)) {
            Some(true) => Direction::BothWays {
                climb_first: direction == Direction::Climb,
            },
            Some(false) => direction,
            None => return Err("Both ways must be on or off.".into()),
        },
    };
    let radial_stock = optional_number(
        &params::LEAVE_WALLS,
        params::LEAVE_WALLS
            .get(&settings)
            .or_else(|| params::LEAVE.get(&settings))
            .or_else(|| params::LEAVE_WALLS.get_resolved(&operation.params()))
            .or_else(|| params::LEAVE_WALLS.get(operation.calculated()))
            .filter(|v| !v.is_null()),
        "radial stock to leave",
        0.,
    )?;

    let spring_pass = match count(
        &params::SPRING_PASSES,
        params::SPRING_PASSES
            .get(&settings)
            .or_else(|| params::SPRING_PASSES.get_client(&settings))
            .or_else(|| params::SPRING_PASSES.get_resolved(&operation.params()))
            .or_else(|| params::SPRING_PASSES.get(operation.calculated()))
            .filter(|v| !v.is_null()),
        "spring passes",
    )? {
        0 => false,
        1 => true,
        _ => {
            return Err("The contour strategy supports one spring pass".into());
        }
    };
    Ok(PassSettings {
        direction,
        radial_stock,
        spring_pass,
    })
}

pub(super) struct Planner;

impl NextPlanner for Planner {
    fn supports_group_overrides(&self) -> bool {
        true
    }
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        let operation = input.operation;
        let settings = operation.overrides();
        let bounded = has_walls(input.geometry);

        let origin: [f64; 3] = serde_json::from_value(input.resolved_setup["origin_model"].clone())
            .map_err(|error| configure_error(&input, None, format!("Setup origin: {error}")))?;
        let invalid = |message| {
            if bounded {
                super::input_error(operation, message)
            } else {
                configure_error(&input, Some(origin), message)
            }
        };
        let calculated = operation.calculated();
        let compensation_override = params::COMPENSATION.get(&settings);
        let compensation = match params::COMPENSATION.decode(compensation_override) {
            None if compensation_override.is_none_or(Value::is_null) => Compensation::Computer,
            Some("computer") => Compensation::Computer,
            Some("wear") => Compensation::Wear,
            _ => return Err(invalid("Choose computer or wear compensation".into())),
        };
        if params::CONTAINMENT
            .get(&settings)
            .is_some_and(|value| !value.is_null())
        {
            return Err(invalid(
                "Contour containment requires the shared Selection API".into(),
            ));
        }

        let finishing = finishing(&settings, calculated).map_err(invalid)?;
        let prepared = bounded
            .then(|| bands::prepare(&input, compensation, finishing))
            .transpose()?;
        let tool = input.require_tool_id("Select an end mill for this contour")?;
        let stock = crate::plan::stock_bounds(input.stock_bounds, input.operation_setup, false)
            .ok_or_else(|| configure_error(&input, None, "Missing setup stock bounds".into()))?;
        let sources = crate::intent::CurveSources::resolve(input.geometry, operation.targets())
            .map_err(|message| configure_error(&input, None, message))?;
        let profile_entry = params::PROFILE_ENTRY
            .get(&settings)
            .or_else(|| params::PROFILE_ENTRY.get(input.geometry))
            .unwrap_or(&Value::Null);

        validate_guide_anchor(
            profile_start_value(&settings, profile_entry),
            input.geometry,
        )
        .map_err(invalid)?;
        let frame = input.frame.clone().map_err(invalid)?;
        let to_chart = frame.frame.inverse();
        let profile_start = profile_start(&settings, profile_entry, input.part, |point| {
            to_chart.apply_point(PointIn::new(point)).into_inner()
        })
        .map_err(invalid)?;
        let heights = input.resolved_heights().map_err(invalid)?;
        let cut_top_z = heights
            .and_then(|levels| levels.at(Slot::Top))
            .unwrap_or(stock.max[2]);
        let (intent, schedule) = if let Some((walls, limits)) = prepared {
            let deepest = walls
                .bands
                .iter()
                .min_by(|a, b| a.cut_z.total_cmp(&b.cut_z))
                .expect("resolved wall contour");
            let intent = ProfileIntent {
                frame,
                sources,
                boundaries: walls
                    .bands
                    .iter()
                    .map(|band| band.boundary.clone())
                    .collect(),
                stock_top_z: stock.max[2],
                stock_bottom_z: stock.min[2],
                cut_top_z,
                nominal_floor_z: deepest.selected_floor_z,
                breakthrough_mm: 0.,
                floor_allowance_mm: deepest.floor_clearance_mm,
                cut_z: deepest.cut_z,
                wall_allowance_mm: walls.final_offset_mm,
                tabs: None,
                start_extension_mm: 0.,
                end_extension_mm: 0.,
                stock_exit_mm: 0.,
                start_near: profile_start,
                direction: walls.direction,
                compensation,
                spring_pass: walls.spring_pass,
                overlap_mm: limits.overlap(),
                walls: Some(walls),
            };
            (intent, Schedule::Bands(limits))
        } else {
            crate::feature_groups::resolve_wall_overrides(
                input.geometry,
                operation.group_overrides(),
            )
            .map_err(invalid)?;
            if params::STARTING_STOCK
                .get(&settings)
                .is_some_and(|v| !v.is_null())
            {
                return Err(invalid("Starting radial stock requires a contour with a known wall side and depth. Clear it to profile an independent guide.".into()));
            }
            let tab_error = |message| NextPlanError::HoldingTabs {
                operation: operation.id().to_owned(),
                message,
            };
            let top = stock.max[2];
            let nominal_floor_z = number(
                &params::FLOOR_Z,
                params::FLOOR_Z.get_resolved(&operation.params()),
                params::FLOOR_Z.label(),
            )
            .map_err(invalid)?;
            let breakthrough = optional_number(
                &params::BREAKTHROUGH,
                params::BREAKTHROUGH.get(&settings),
                "breakthrough",
                0.,
            )
            .map_err(invalid)?;
            let authored = params::FLOOR_Z
                .decode(params::FLOOR_Z.get(&settings))
                .is_some();
            if breakthrough > 0. && authored {
                return Err(invalid(
                    "Choose either Breakthrough or an explicit bottom height".into(),
                ));
            }
            let allowance = optional_number(
                &params::LEAVE_FLOORS,
                params::LEAVE_FLOORS.get(&settings),
                "floor stock to leave",
                0.,
            )
            .map_err(invalid)?;
            let floor = crate::job_policy::contour_floor(
                nominal_floor_z,
                stock.min[2],
                breakthrough,
                allowance,
            );
            let PassSettings {
                direction,
                radial_stock,
                spring_pass,
            } = pass_settings(&input).map_err(invalid)?;
            let tolerance = input.job().finish_tolerance_mm();
            let boundaries = boundaries(
                input.geometry,
                params::SIDE
                    .get(&settings)
                    .or_else(|| params::SIDE.get_resolved(&operation.params()))
                    .unwrap_or(&Value::Null),
                tolerance,
            )
            .map_err(invalid)?;
            if boundaries.is_empty() {
                return Err(invalid(
                    "The selected target has no resolved contour boundary".into(),
                ));
            }
            if !floor.is_finite() {
                return Err(invalid("Contour depth must be finite".into()));
            }
            if breakthrough > 0. || floor < stock.min[2] - SAME_MM {
                let inside = interior(&boundaries, stock);
                if breakthrough == 0. && !(authored && inside) {
                    return Err(invalid(
                        "The contour floor is below the allowed stock breakthrough".into(),
                    ));
                }
                if !inside && crate::fixtures::lowest_side_depth(input.operation_setup).is_some() {
                    return Err(invalid(
                        "The vise limits breakthrough on exterior or open contours".into(),
                    ));
                }
                let part = crate::plan::stock_bounds(input.part.bbox, input.operation_setup, false)
                    .ok_or_else(|| invalid("Missing setup part bounds".into()))?;
                if (stock.min[2] - part.min[2]).abs() > SAME_MM {
                    return Err(invalid(
                        "Contour breakthrough requires matching model and stock bottoms".into(),
                    ));
                }
            }
            // An open chain's passes run on past its ends by the tangential
            // extension, and past its end by a distance of its own when asked.
            let (extension, end_extension) = tangential_extensions(&settings).map_err(invalid)?;
            let tabs =
                tabs(params::TABS.get(&settings).unwrap_or(&Value::Null)).map_err(tab_error)?;
            if tabs.is_some() {
                let bottom = stock.min[2];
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
            }
            let wear = compensation == Compensation::Wear;
            let diameter = input
                .tool
                .and_then(|tool| tool["diameter"].as_f64())
                .filter(|diameter| diameter.is_finite() && *diameter > 0.0);
            let (lead_in, lead_out, overlap) = leads(&settings, diameter, wear).map_err(invalid)?;
            let intent = ProfileIntent {
                frame,
                boundaries,
                sources,
                walls: None,
                stock_top_z: top,
                stock_bottom_z: stock.min[2],
                cut_top_z,
                nominal_floor_z,
                breakthrough_mm: breakthrough,
                floor_allowance_mm: allowance,
                cut_z: floor,
                wall_allowance_mm: radial_stock,
                tabs,
                start_extension_mm: extension,
                end_extension_mm: end_extension,
                stock_exit_mm: stock_exit(&settings).map_err(invalid)?,
                start_near: profile_start,
                direction,
                compensation,
                spring_pass,
                overlap_mm: overlap,
            };
            let process = ProfileProcess {
                origin,
                stock,
                lead_in,
                lead_out,
                finishing,
            };
            (intent, Schedule::Levels(process))
        };
        input.plan_intent(tool, intent, chain, |target| match schedule {
            Schedule::Bands(limits) => bands::generate(
                &input,
                target,
                target.walls.as_ref().expect("bounded contour"),
                tool,
                chain,
                limits,
            ),
            Schedule::Levels(process) => process.generate(&input, target, tool, chain),
        })
    }
}

struct ProfileProcess {
    origin: [f64; 3],
    stock: crate::Bounds,
    lead_in: Lead,
    lead_out: Lead,
    finishing: Option<Finishing>,
}

impl ProfileProcess {
    fn generate(
        self,
        input: &NextPlanInput<'_>,
        target: &ProfileIntent,
        tool: &str,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        let Self {
            origin,
            stock,
            lead_in,
            lead_out,
            finishing,
        } = self;
        let invalid = |message| configure_error(input, Some(origin), message);
        let operation = input.operation;
        let calculated = operation.calculated();
        let settings = operation.overrides();
        let tolerance = input.job().finish_tolerance_mm();
        let sizing = |param: &Param<f64>| {
            number(
                param,
                param.get(&settings).or_else(|| param.get(calculated)),
                param.label(),
            )
            .map_err(invalid)
        };
        let chart = target.frame.chart();
        let policy = target.frame.policy();
        let to_chart = target.frame.frame.inverse();
        let compensation = target.compensation;
        let wear = compensation == Compensation::Wear;
        let top = target.cut_top_z;
        let floor = target.cut_z;
        let mut boundaries = target.boundaries.clone();
        let extension = target.start_extension_mm;
        let end_extension = target.end_extension_mm;
        if extension > 0. || end_extension > 0. {
            for boundary in &mut boundaries {
                *boundary = boundary
                    .clone()
                    .extended(extension, end_extension, tolerance / 100.)
                    .map_err(|error| invalid(format!("Tangential extension: {error}")))?;
            }
        }
        if let Some(start) = target.start_near {
            let [boundary] = boundaries.as_mut_slice() else {
                return Err(invalid(
                    "An authored start requires one contour loop".into(),
                ));
            };
            *boundary = boundary
                .clone()
                .with_start_near(start, tolerance)
                .map_err(|error| invalid(error.to_string()))?;
        } else {
            // With no authored start, a closed loop starts on its longest
            // straight edge, where the leads have the most room: half-way
            // along it, or a quarter of the way where holding tabs are on,
            // because a tab sits in the middle of that edge.
            let fraction = if target.tabs.is_some() { 0.25 } else { 0.5 };
            for boundary in &mut boundaries {
                *boundary = boundary
                    .clone()
                    .with_start_on_longest_edge(fraction, tolerance)
                    .map_err(|error| invalid(error.to_string()))?;
            }
        }
        release_order(&mut boundaries);
        let ordering = if boundaries
            .iter()
            .any(|boundary| boundary.side == Side::Outside)
        {
            Ordering::ByLoop
        } else {
            Ordering::ByDepth
        };
        let mut tabs = target.tabs.clone();
        if let Some(tabs) = &mut tabs {
            let bottom = target.stock_bottom_z;
            let below_stock = (bottom - floor).max(0.);
            if tabs.shape == TabShape::Triangle && below_stock > 0.0 {
                // Keep the selected base width at the real blank's bottom.
                tabs.width *= (tabs.height + below_stock) / tabs.height;
            }
            tabs.height += below_stock;
            // Keep the full-depth leads clear of these bridges.
            let reach = |lead: Lead| match lead {
                Lead::Shape(shape) => shape.radius + shape.line_length,
                Lead::Line(size) | Lead::Arc(size) => size,
                Lead::ArcWithLine(size) => 2.0 * size,
                Lead::None => 0.0,
            };
            tabs.seam_clearance = reach(lead_in).max(reach(lead_out));
        }
        let multiple_depths =
            params::multiple_depths(params::MULTIPLE_DEPTHS.get(&settings)).map_err(invalid)?;
        let full_depth = !multiple_depths && input.geometry["wall_stock_preparation"] != true;
        let pattern = Contour {
            boundaries,
            top,
            floor,
            stepdown: if full_depth {
                top - floor
            } else {
                sizing(&params::STEPDOWN)?
            },
            radial_stock: target.wall_allowance_mm,
            direction: target.direction,
            finishing,
            spring_pass: target.spring_pass,
            tabs,
            ordering,
            compensation,
            overlap: target.overlap_mm,
        };
        let lateral_leads = !matches!(lead_in, Lead::None);
        let mut links = pattern.link_options(lead_in, lead_out);
        // A picked start, tab placement, wear transition or repeated overlap
        // fixes the point where the profile is allowed to begin and end.
        links.schedule.allow_reseam = target.start_near.is_none()
            && pattern.tabs.is_none()
            && !wear
            && target.overlap_mm == 0.0;
        // A profile that stops short of the stock's underside, as in a vise,
        // leaves a ledge at its last level, and a lead whose outer end is
        // over that ledge would rest on it. The same lead with a vertical
        // arc starts above the ledge and comes down to depth off the wall.
        // Wear compensation changes on the lead's straight part and keeps
        // the lead it was given.
        let lifted = [&mut links.leads.inbound, &mut links.leads.outbound]
            .map(|styles| compensation != Compensation::Wear && with_vertical_arc(styles));
        // When the horizontal lead cannot start in air, feed from outside the
        // blank or ramp along a checked straight portion of the contour.
        let span = Vec3::from_array(stock.max) - Vec3::from_array(stock.min);
        let ramp_angle = params::ramp_angle_deg(params::RAMP_ANGLE.get(&settings))
            .map_err(invalid)?
            .unwrap_or(DEFAULT_RAMP_ANGLE_DEG);
        let ramp_angle_deg = ramp_angle;
        let ramp_angle = ramp_angle.to_radians();
        links.entry.styles = vec![
            EntryStyle::FromOutsideStock {
                max_distance: span.length(),
            },
            EntryStyle::RampAlongPass { ramp_angle },
            EntryStyle::RampZigzag { ramp_angle },
        ];
        let clearance = params::CLEARANCE
            .get(&settings)
            .map(|value| number(&params::CLEARANCE, Some(value), "clearance height"))
            .transpose()
            .map_err(invalid)?;
        if let Some(clearance) = clearance {
            if clearance < target.stock_top_z {
                return Err(invalid(
                    "Clearance height must be at or above the incoming stock".into(),
                ));
            }
            target.frame.raise_clearance(&mut links, clearance);
        }
        let feed = sizing(&params::FEED)?;
        let plunge = sizing(&params::PLUNGE)?;
        // A ramp feed set on the toolpath; without one it ramps as before.
        let ramp = params::RAMP
            .get(&settings)
            .map(|_| sizing(&params::RAMP))
            .transpose()?;
        let rpm = sizing(&params::SPINDLE_RPM)?;
        if rpm <= 0. {
            return Err(invalid("Spindle speed must be positive".into()));
        }
        let stock_profile = pattern
            .boundaries
            .iter()
            .all(|boundary| boundary.side == Side::Outside && boundary.contour.is_closed());
        let mut rough_rpm = rpm;
        let mut finish_feed = feed;
        let cutting = if stock_profile && calculated.get("recipe").is_some() {
            // The initial full-width cut uses the programmed roughing pass.
            // There is no load model to rescale its rates or the finish feed.
            let rough_feed = sizing(&params::ROUGHING_FEED)?;
            let rough_stepdown = sizing(&params::ROUGHING_STEPDOWN)?;
            Some(StockCutting {
                finish_stepover: finishing
                    .map_or(sizing(&params::STEPOVER)?, |finish| finish.stepover),
                rough_stepover: sizing(&params::ROUGHING_STEPOVER)?,
                rough_stepdown,
                rough_feed,
                slot_stepdown: rough_stepdown,
                slot_feed: rough_feed,
            })
        } else if stock_profile {
            let modeled = |param: &Param<f64>| {
                number(param, param.get(calculated), param.label()).map_err(invalid)
            };
            let rough_model_rpm = modeled(&params::ROUGHING_SPINDLE_RPM)?;
            let slot_model_rpm = modeled(&params::SLOTTING_SPINDLE_RPM)?;
            if params::SPINDLE_RPM.get(&settings).is_none() {
                rough_rpm = rpm.min(rough_model_rpm).min(slot_model_rpm);
            }
            let scaled = |feed: f64, model_rpm: f64| feed * (rough_rpm / model_rpm).min(1.0);
            finish_feed = if params::FEED.get(&settings).is_some() {
                feed
            } else {
                scaled(feed, rpm)
            };
            let rough_feed = sizing(&params::ROUGHING_FEED)?;
            let rough_feed = if params::ROUGHING_FEED.get(&settings).is_some() {
                rough_feed
            } else {
                scaled(rough_feed, rough_model_rpm)
            };
            Some(StockCutting {
                finish_stepover: finishing
                    .map_or(sizing(&params::STEPOVER)?, |finish| finish.stepover),
                rough_stepover: sizing(&params::ROUGHING_STEPOVER)?,
                rough_stepdown: sizing(&params::ROUGHING_STEPDOWN)?,
                rough_feed,
                slot_stepdown: modeled(&params::SLOTTING_STEPDOWN)?,
                slot_feed: scaled(modeled(&params::SLOTTING_FEED)?, slot_model_rpm),
            })
        } else {
            None
        };
        // Without a ramp feed on the toolpath, entries take the slot-based
        // ramp feed for the profile's ramp angle.
        let entry_ramp = |cap: f64| {
            super::ramp_feed::entry_ramp_feed(
                calculated,
                Some(rough_rpm),
                plunge,
                cap,
                input.machine.max_feed_mm_min,
                ramp_angle_deg,
            )
        };
        let stock_ramp = cutting
            .map(|cutting| ramp.unwrap_or_else(|| entry_ramp(cutting.rough_feed.max(finish_feed))));
        let path_ramp = ramp.unwrap_or_else(|| entry_ramp(feed));
        // The feed the posted entry ramps run at, for the Ramp row.
        let ramp_used = stock_ramp.unwrap_or(path_ramp);
        let from_stock = cutting.zip(stock_ramp).map(|(cutting, stock_ramp)| {
            pattern
                .from_stock(cutting)
                .with_feeds(finish_feed, stock_ramp)
                .with_lateral_leads(lateral_leads)
                .with_ramp_angle(ramp_angle)
        });
        let auto_top = multiple_depths
            && automatic_contour_top(settings, input.operation_setup).map_err(invalid)?;
        let local_top = if auto_top
            && compensation == Compensation::Computer
            && pattern.finishing.is_none()
            && pattern.tabs.is_none()
            && extension == 0.0
            && end_extension == 0.0
            && let [boundary] = pattern.boundaries.as_slice()
            && !boundary.contour.is_closed()
            && boundary.side != Side::On
            && let [region] = regions(input.geometry)
            && let Some(wall_top) = region["local_wall_top_z"].as_f64()
            && floor < wall_top
            && wall_top < top
        {
            Some(LocalWallLevels {
                contour: &pattern,
                wall_top,
                proven_top: Mutex::new(None),
            })
        } else {
            None
        };
        let exit;
        let strategy: &dyn Pattern = if target.stock_exit_mm > 0. {
            if pattern.boundaries.iter().all(|b| b.contour.is_closed()) {
                return Err(invalid("Beyond stock bounds needs an open contour.".into()));
            }
            exit = pattern.beyond_stock(
                chipwise_geom::Aabb2 {
                    min: Vec3::from_array(stock.min).truncate(),
                    max: Vec3::from_array(stock.max).truncate(),
                },
                target.stock_exit_mm,
            );
            &exit
        } else if let Some(profile) = &from_stock {
            profile
        } else if let Some(profile) = &local_top {
            profile
        } else {
            &pattern
        };
        let op = OpInput {
            op: OpId(operation.id().to_owned()),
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
                ramp: path_ramp,
                link: feed,
                retract: feed,
                rapid: None,
            },
            clearance_margin: links.clearance.safe_distance,
            parameters: Default::default(),
        };
        // The linker's record of which leads went in as set.
        let lead_log = LeadLog::default();
        links.runtime.lead_log = Some(lead_log.clone());
        let (mut planned, stock_report) = if let Some(from_stock) = &from_stock {
            let (planned, report) = stock_links::plan(chain, op, links, from_stock)?;
            (planned, Some(report))
        } else {
            (chain(&op, links)?, None)
        };
        // How deep the kept path cuts beside the floor it was given. A trim,
        // as by a fixture under the stock, can take away the last loops, and
        // then a note says so. Tabs and rings clipped to the stock leave
        // open passes by design, so untrimmed paths only carry the readout.
        let loops = pattern
            .boundaries
            .iter()
            .all(|boundary| boundary.contour.is_closed());
        let trimmed = !planned.fixture_leftovers.is_empty() || !planned.avoidance.is_empty();
        let depth = planned.path.as_ref().map(|path| {
            let reach = Reach::of(path, |point| {
                to_chart.apply_point(PointIn::new(point)).into_inner()
            });
            let note = reach.note(floor, loops, SAME_MM).filter(|_| trimmed);
            (reach.readout(floor), note)
        });
        let mut spindle = rpm;
        if let Some(report) = stock_report {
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
                readouts: json!({"contourPasses": readouts, "programmedSpindleRpm": spindle}),
                notes,
            });
        }
        let execution = planned
            .execution
            .get_or_insert_with(|| super::OperationExecution {
                readouts: json!({}),
                notes: Vec::new(),
            });
        execution.readouts[RAMP_FEED_READOUT] = json!(ramp_used);
        if auto_top {
            if let Some(heights) = input.resolved_heights().map_err(invalid)? {
                let top_readout = local_top.as_ref().and_then(LocalWallLevels::top_readout);
                let mut heights = heights.readout();
                heights["top"] =
                    top_readout.unwrap_or_else(|| json!({"z": top, "how": "stock top"}));
                execution.readouts["heights"] = heights;
            }
        }
        if let Some((readout, note)) = depth {
            execution.readouts[DEPTH_READOUT] = readout;
            execution.notes.extend(note);
        }
        // Leads that were shortened or replaced go on the planning record.
        // The lead with its vertical arc is the lead that was asked for.
        planned.record.leads = outcomes_except(
            &lead_log.pieces(),
            lifted.map(|lifted| 1 + usize::from(lifted)),
        );
        planned.spindle_rpm = Some(spindle);
        Ok(planned)
    }
}

struct LocalWallLevels<'a> {
    contour: &'a Contour,
    wall_top: f64,
    proven_top: Mutex<Option<f64>>,
}

impl LocalWallLevels<'_> {
    fn top_readout(&self) -> Option<Value> {
        let top = (*self.proven_top.lock().expect("local contour top"))?;
        let source = if top > self.wall_top {
            "stock clearance above selected wall"
        } else {
            "selected wall top"
        };
        Some(json!({"z": top, "how": source}))
    }

    fn clear_top(
        &self,
        resolution: f64,
        clear: impl Fn(f64) -> Result<bool, PlanError>,
    ) -> Result<Option<f64>, PlanError> {
        if clear(self.wall_top)? {
            return Ok(Some(self.wall_top));
        }
        let mut low = self.wall_top;
        let mut high = (low + self.contour.stepdown).min(self.contour.top);
        if high < self.contour.top && !clear(high)? {
            return Ok(None);
        }
        // Only move the upper endpoint on a new certificate. Material
        // contact and an unknown answer both retain the previous proof.
        for _ in 0..12 {
            if high - low <= resolution {
                break;
            }
            let mid = low.midpoint(high);
            if clear(mid)? {
                high = mid;
            } else {
                low = mid;
            }
        }
        Ok((high < self.contour.top).then_some(high))
    }
}

impl Pattern for LocalWallLevels<'_> {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        *self.proven_top.lock().expect("local contour top") = None;
        let mut candidate = Contour {
            top: self.wall_top,
            ..self.contour.clone()
        };
        if let Some(stock) = ctx.stock
            && matches!(
                ctx.chart.standard(),
                Some(chipwise_camcore::chart::StandardChart::Plane(_))
            )
            && candidate.stepdown <= ctx.cutter.flute_length()
            && let Some(passes) = candidate.generate(ctx).ok()
            && let Some(Pass::Chart { path, .. }) = passes.first()
            && let [Seg2::Line { from, to }] = path.segments.as_slice()
            && let (Ok(a), Ok(b)) = (
                ctx.chart.lift(*from, self.wall_top),
                ctx.chart.lift(*to, self.wall_top),
            )
        {
            // This track has the same footprint at every level. Certify the
            // whole skipped height over it, including stock near its ends.
            // A residual skin can raise the effective top by at most one
            // stepdown before the ordinary stock-top schedule takes over.
            let tolerance = ctx.tolerance.total();
            let clear = |top| {
                ctx.cancellation.check(ctx.op, Stage::Pattern)?;
                // The stock probe may ignore penetration within its
                // tolerance. Pad both caps and the radius so that allowed
                // penetration cannot mask stock in the skipped volume.
                let raise = a.normal.get() * (top - self.wall_top - tolerance);
                let sweep = chipwise_stockview::Region::FlatCutterSweep {
                    from: a.point + raise,
                    to: b.point + raise,
                    axis: a.normal,
                    radius: ctx.cutter.profile().max_radius() + tolerance,
                    flute: self.contour.top - top + 2.0 * tolerance,
                };
                Ok(stock.proves_clear(&sweep, tolerance))
            };
            if let Some(top) = self.clear_top(tolerance, clear)? {
                let passes = if top == self.wall_top {
                    passes
                } else {
                    candidate.top = top;
                    candidate.generate(ctx)?
                };
                *self.proven_top.lock().expect("local contour top") = Some(top);
                return Ok(passes);
            }
        }
        self.contour.generate(ctx)
    }
}

/// Readout of the floor and the depths the kept path reaches, in chart Z.
const DEPTH_READOUT: &str = "contourDepth";

/// How close, in mm, one move's end and the next's start, a run's end and
/// its start, or two heights must be to count as the same. Fixed rather
/// than the finish tolerance, so a real gap never joins or closes a run.
const SAME_MM: f64 = 1e-6;

/// The depths a planned contour reaches, in chart Z. A run is consecutive
/// cuts of one pass at one level through adjacent constant-axis spans, each
/// starting where the last ended; any other move or span, a change of level
/// or pass, or a gap ends it. A run that comes back to its start is a
/// complete loop. Which runs rough and which finish is not on the moves, so
/// none is called a finish.
#[derive(Default)]
struct Reach {
    /// The deepest complete level loop.
    closed: Option<f64>,
    /// The deepest level run, complete or not.
    level: Option<f64>,
    /// The deepest point of any cutting move: cuts, ramps, plunges, leads.
    cutting: Option<f64>,
}

impl Reach {
    fn of(path: &Toolpath, to_chart: impl Fn(Point3) -> Point3) -> Self {
        struct Run {
            pass: Option<u32>,
            start: Point3,
            end: Point3,
            length: f64,
        }
        fn deepest(slot: &mut Option<f64>, z: f64) {
            *slot = Some(slot.map_or(z, |deepest| deepest.min(z)));
        }
        let mut reach = Self::default();
        let mut current: Option<Run> = None;
        for span in &path.spans {
            let Span::ConstantAxis { moves, .. } = span else {
                current = None;
                continue;
            };
            for motion in moves {
                let [a, b] = [motion.curve.start(), motion.curve.end()].map(&to_chart);
                if motion.kind.is_cutting() {
                    deepest(&mut reach.cutting, a.z.min(b.z));
                }
                let level = motion.kind == MoveKind::Cut && (a.z - b.z).abs() <= SAME_MM;
                let joins = current.as_ref().is_some_and(|run| {
                    level
                        && run.pass == motion.tag.pass
                        && (run.start.z - a.z).abs() <= SAME_MM
                        && run.end.distance(a) <= SAME_MM
                });
                if !joins {
                    current = level.then(|| {
                        deepest(&mut reach.level, a.z);
                        Run {
                            pass: motion.tag.pass,
                            start: a,
                            end: a,
                            length: 0.0,
                        }
                    });
                }
                if let Some(run) = &mut current {
                    run.end = b;
                    run.length += motion.curve.length();
                    // A loop may run on past its start, as with an overlap.
                    if run.length > SAME_MM && b.distance(run.start) <= SAME_MM {
                        deepest(&mut reach.closed, run.start.z);
                    }
                }
            }
        }
        reach
    }

    fn readout(&self, floor: f64) -> Value {
        json!({
            "floorZ": floor,
            "deepestLoopZ": self.closed,
            "deepestLevelZ": self.level,
            "deepestCuttingZ": self.cutting,
        })
    }

    /// Where the deepest level cut stands above the floor: a complete loop
    /// when every boundary is closed, otherwise any level run, since an open
    /// chain never closes and its runs are not known to be whole passes.
    /// The deepest cutting motion is given apart when it reaches lower.
    fn note(&self, floor: f64, loops: bool, tol: f64) -> Option<String> {
        let (reached, what) = if loops {
            (self.closed, "complete level loop")
        } else {
            (self.level, "level cut")
        };
        if reached.is_some_and(|z| z <= floor + tol) {
            return None;
        }
        let mut note = match reached {
            Some(z) => {
                format!("The deepest {what} is at Z {z:.3} mm, above the floor at Z {floor:.3} mm.")
            }
            None => format!("The path has no {what}. The floor is at Z {floor:.3} mm."),
        };
        if let Some(z) = self
            .cutting
            .filter(|&z| reached.is_none_or(|reached| z < reached - tol))
        {
            note.push_str(&format!(" Deepest cutting motion reaches Z {z:.3} mm."));
        }
        Some(note)
    }
}

fn configure_error(
    input: &NextPlanInput<'_>,
    location: Option<[f64; 3]>,
    message: String,
) -> NextPlanError {
    NextPlanError::Strategy {
        operation: input.operation.id().to_owned(),
        stage: "Contour setup".into(),
        location,
        message,
    }
}

fn number(param: &Param<f64>, value: Option<&Value>, label: &str) -> Result<f64, String> {
    param
        .decode(value)
        .ok_or_else(|| format!("{label} must be a finite number"))
}

/// After a composed lead with no vertical arc, offer the same lead with one
/// as high as the lead is long. Returns whether it was added.
fn with_vertical_arc(styles: &mut Vec<LeadStyle>) -> bool {
    let Some(&LeadStyle::Shape(shape)) = styles.first() else {
        return false;
    };
    if shape.vertical_radius > 0.0 {
        return false;
    }
    styles.insert(
        1,
        LeadStyle::Shape(LeadShape {
            vertical_radius: shape.radius.max(shape.line_length),
            ..shape
        }),
    );
    true
}

/// How far an open chain is extended before its start and past its end.
fn stock_exit<'a>(settings: impl SettingSource<'a>) -> Result<f64, String> {
    optional_number(
        &params::STOCK_EXIT,
        params::STOCK_EXIT.get(settings),
        "distance beyond stock bounds",
        0.,
    )
}

fn tangential_extensions<'a>(settings: impl SettingSource<'a>) -> Result<(f64, f64), String> {
    let start = optional_number(
        &params::TANGENT_EXTENSION,
        params::TANGENT_EXTENSION.get(settings),
        "tangential extension",
        0.,
    )?;
    let end_differs = match params::TANGENT_END_DIFFERENT.get(settings) {
        None => false,
        Some(value) => params::TANGENT_END_DIFFERENT
            .decode(Some(value))
            .ok_or("separate end extension must be on or off")?,
    };
    let end = if end_differs {
        optional_number(
            &params::TANGENT_END_EXTENSION,
            params::TANGENT_END_EXTENSION.get(settings),
            "end extension",
            0.,
        )?
    } else {
        start
    };
    Ok((start, end))
}

fn optional_number(
    param: &Param<f64>,
    value: Option<&Value>,
    label: &str,
    default: f64,
) -> Result<f64, String> {
    value.map_or(Ok(default), |value| {
        let value = number(param, Some(value), label)?;
        if value < 0. {
            return Err(format!("{label} must be nonnegative"));
        }
        Ok(value)
    })
}

fn count(param: &Param<f64>, value: Option<&Value>, label: &str) -> Result<usize, String> {
    value.map_or(Ok(0), |value| {
        let n = number(param, Some(value), label)?;
        if n.fract() != 0. || !(0. ..=256.).contains(&n) {
            return Err(format!("{label} must be a whole number between 0 and 256"));
        }
        Ok(n as usize)
    })
}

/// Cut loops nested inside others first, so an interior cut-out is made
/// while the surrounding material still holds the part and the exterior
/// release comes last. Loops at the same nesting keep their order.
fn release_order(boundaries: &mut [Boundary]) {
    let depth = |boundary: &Boundary, all: &[Boundary]| {
        let at = boundary.contour.point_at(0.0);
        all.iter()
            .filter(|other| {
                !std::ptr::eq(*other, boundary)
                    && other.contour.is_closed()
                    && other.contour.winding_number(at) != 0
            })
            .count()
    };
    let depths: Vec<_> = boundaries
        .iter()
        .map(|boundary| depth(boundary, boundaries))
        .collect();
    let mut order: Vec<_> = (0..boundaries.len()).collect();
    order.sort_by_key(|&index| std::cmp::Reverse(depths[index]));
    let sorted: Vec<_> = order
        .iter()
        .map(|&index| boundaries[index].clone())
        .collect();
    boundaries.clone_from_slice(&sorted);
}

/// A closed inside offset keeps the cutter inside the guide. An open guide's
/// "inside" means left, and a mixed operation shares one depth across all
/// loops. Neither proves this property. The chain still checks the entire
/// assembly and all motion against the model, jaws and supports.
fn interior(boundaries: &[Boundary], stock: crate::Bounds) -> bool {
    !boundaries.is_empty()
        && boundaries.iter().all(|boundary| {
            let b = boundary.contour.bounds();
            boundary.side == Side::Inside
                && boundary.contour.is_closed()
                && b.min.x > stock.min[0]
                && b.max.x < stock.max[0]
                && b.min.y > stock.min[1]
                && b.max.y < stock.max[1]
        })
}

pub(crate) fn interior_targets(
    target: &Value,
    side: &Value,
    tolerance: f64,
    stock: &Value,
) -> bool {
    serde_json::from_value(stock.clone()).is_ok_and(|stock| {
        boundaries(target, side, tolerance).is_ok_and(|loops| interior(&loops, stock))
    })
}

fn boundaries(target: &Value, side: &Value, tolerance: f64) -> Result<Vec<Boundary>, String> {
    let read = |side: &Value| match params::SIDE.decode(Some(side)) {
        None if side.is_null() => Ok(None),
        Some("outside") => Ok(Some(Side::Outside)),
        Some("inside") => Ok(Some(Side::Inside)),
        Some("on") => Ok(Some(Side::On)),
        _ => Err("Choose outside, inside, or on for contour side".to_owned()),
    };
    let side = read(side)?;
    let mut result = Vec::new();
    for region in regions(target) {
        if let Some(guide) = region.get("guide_profile") {
            let profile: Vec<[f64; 3]> = serde_json::from_value(guide.clone())
                .map_err(|err| format!("Profile guide: {err}"))?;
            let contour = Contour2::from_bulges(&profile, region["closed"] == true, tolerance)
                .map_err(|err| err.to_string())?;
            // A side authored on the chain outranks the operation's side,
            // which outranks the side inherited from the picked wall.
            let material_side = read(&region["chain_side"])?.or(side).or_else(|| match region["guide_side"].as_str() {
                Some("inside") => Some(Side::Inside),
                Some("outside") => Some(Side::Outside),
                _ => None,
            }).ok_or("Choose a cutter side for this profile. On an open chain, inside is left and outside is right along the picked direction.")?;
            let material_side = match (region["flip_side"] == true, material_side) {
                (true, Side::Inside) => Side::Outside,
                (true, Side::Outside) => Side::Inside,
                (_, side) => side,
            };
            result.push(Boundary {
                contour,
                side: material_side,
            });
            continue;
        }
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

fn finishing<'a>(
    settings: impl SettingSource<'a>,
    calculated: impl SettingSource<'a>,
) -> Result<Option<Finishing>, String> {
    let passes = count(
        &params::FINISH_PASSES,
        params::FINISH_PASSES
            .get(settings)
            .or_else(|| params::FINISH_PASSES.get_client(settings)),
        "finish passes",
    )?;
    if passes == 0 {
        return Ok(None);
    }
    let mode = &params::FINISH_STEPDOWN_MODE;
    if mode.decode(mode.get(settings)) == Some("value")
        || mode.decode(mode.get_client(settings)) == Some("value")
    {
        return Err("Radial finishing uses full depth; remove the separate finish stepdown".into());
    }
    let stepover = params::FINISH_STEPOVER
        .get(settings)
        .or_else(|| params::STEPOVER.get(settings))
        .or_else(|| params::STEPOVER.get(calculated));
    Ok(Some(Finishing {
        count: passes,
        stepover: number(&params::FINISH_STEPOVER, stepover, "finish stepover")?,
    }))
}

/// The profile's leads from the shared lead block. With nothing set, wear
/// compensation takes the straight 2 mm lead its control needs and every
/// other profile a quarter arc sized to the cutter.
fn leads<'a>(
    settings: impl SettingSource<'a>,
    diameter: Option<f64>,
    wear: bool,
) -> Result<(Lead, Lead, f64), String> {
    let get = |key: &'static str| settings.setting(key).filter(|value| !value.is_null());
    // A catalog cutter always has a diameter; 1 mm stands in without one.
    let radius = diameter.map_or(1.0, |diameter| Leads::default_radius(diameter / 2.0));
    let leads =
        Leads::read(get, radius).map_err(|message| message.trim_end_matches('.').to_owned())?;
    if wear && !shape_set(get) {
        return Ok((
            Lead::Line(WEAR_LEAD_LINE_MM),
            Lead::Line(WEAR_LEAD_LINE_MM),
            leads.overlap,
        ));
    }
    let lead = |shape: Option<_>| shape.map_or(Lead::None, Lead::Shape);
    Ok((lead(leads.lead_in), lead(leads.lead_out), leads.overlap))
}

/// Where a closed pass starts: nothing for automatic, a setup XY point, or a
/// pick on a part edge (`{"edge": 12, "at": 0.4}`, the edge and how far
/// along it). A pick is read off the part each time, through `to_chart`
/// from the part frame to the setup chart, so the start follows the model.
pub(super) fn profile_start<'a>(
    settings: impl SettingSource<'a>,
    entry: &'a Value,
    part: &crate::Part,
    to_chart: impl Fn(Point3) -> Point3,
) -> Result<Option<Point2>, String> {
    let value = profile_start_value(settings, entry);
    if value.is_null() || value == "auto" {
        return Ok(None);
    }
    if value.is_object() {
        return picked_start(value, part, to_chart).map(Some);
    }
    let point: [f64; 2] = serde_json::from_value(value.clone())
        .map_err(|_| "Profile start must be auto or a setup XY point")?;
    let point = Point2::from_array(point);
    if !point.is_finite() {
        return Err("Profile start must be finite".into());
    }
    Ok(Some(point))
}

fn regions(geometry: &Value) -> &[Value] {
    geometry["regions"]
        .as_array()
        .map_or(std::slice::from_ref(geometry), Vec::as_slice)
}

fn profile_start_value<'a>(settings: impl SettingSource<'a>, entry: &'a Value) -> &'a Value {
    params::START_POINT
        .get(settings)
        .or_else(|| params::PROFILE_ENTRY_START.get(entry))
        .unwrap_or(&Value::Null)
}

fn anchor_edge(pick: &Value) -> Option<u64> {
    match &pick["edge"] {
        Value::String(id) => id.strip_prefix("edge-").unwrap_or(id).parse().ok(),
        other => other.as_u64(),
    }
}

fn validate_guide_anchor(pick: &Value, geometry: &Value) -> Result<(), String> {
    let Some(edge) = anchor_edge(pick) else {
        return Ok(());
    };
    let edge = format!("edge-{edge}");
    let mut guides = regions(geometry)
        .iter()
        .filter_map(|region| region["guide_edges"].as_array())
        .peekable();
    let on_guide = |ids: &[Value]| ids.iter().any(|id| id == &edge);
    let matches = if guides.peek().is_some() {
        Some(guides.filter(|ids| on_guide(ids)).count())
    } else {
        geometry["resolved_chains"]
            .as_array()
            .filter(|chains| !chains.is_empty())
            .map(|chains| {
                chains
                    .iter()
                    .filter_map(|chain| chain["edges"].as_array())
                    .filter(|ids| on_guide(ids))
                    .count()
            })
    };
    if matches.is_some_and(|count| count != 1) {
        return Err("The picked anchor's edge is no longer on one contour. Pick it again.".into());
    }
    Ok(())
}

/// The setup XY of a start picked on a part edge: the point `at` of the way
/// along the edge, from 0 at its first end to 1 at its last.
fn picked_start(
    pick: &Value,
    part: &crate::Part,
    to_chart: impl Fn(Point3) -> Point3,
) -> Result<Point2, String> {
    let edge = anchor_edge(pick).ok_or("The picked start point names no edge")?;
    let at = pick["at"]
        .as_f64()
        .filter(|at| (0.0..=1.0).contains(at))
        .ok_or("The picked start point must be between the ends of its edge")?;
    let points: Vec<Point3> = part.mesh["edges"]
        .get(edge as usize)
        .and_then(Value::as_array)
        .ok_or("The start point's edge is no longer in the part. Pick it again.")?
        .chunks_exact(3)
        .filter_map(|p| Some(Point3::new(p[0].as_f64()?, p[1].as_f64()?, p[2].as_f64()?)))
        .map(to_chart)
        .collect();
    let length: f64 = points
        .windows(2)
        .map(|pair| pair[0].distance(pair[1]))
        .sum();
    if points.len() < 2 || !length.is_finite() || length <= 0.0 {
        return Err("The start point's edge has no usable geometry".into());
    }
    let mut left = at * length;
    for pair in points.windows(2) {
        let step = pair[0].distance(pair[1]);
        if left <= step {
            let point = pair[0] + (pair[1] - pair[0]) * if step > 0.0 { left / step } else { 0.0 };
            return Ok(Point2::new(point.x, point.y));
        }
        left -= step;
    }
    let last = points[points.len() - 1];
    Ok(Point2::new(last.x, last.y))
}

fn tabs(value: &Value) -> Result<Option<Tabs>, String> {
    if value.is_null() || params::TABS.decode(Some(value)) == Some(false) {
        return Ok(None);
    }
    let placement = match params::TAB_PLACEMENT
        .decode(params::TAB_PLACEMENT.get(value))
        .unwrap_or("auto")
    {
        "spacing" => TabPlacement::Spacing(number(
            &params::TAB_SPACING,
            params::TAB_SPACING.get(value),
            "tab spacing",
        )?),
        "auto" | "evenly" | "auto evenly" => {
            if let Some(spacing) = params::TAB_SPACING.get(value) {
                TabPlacement::Spacing(number(&params::TAB_SPACING, Some(spacing), "tab spacing")?)
            } else {
                TabPlacement::Count(count(
                    &params::TAB_COUNT,
                    params::TAB_COUNT.get(value),
                    "tab count",
                )?)
            }
        }
        "positions" | "pick" | "typed" => {
            let positions = params::TAB_POSITIONS
                .get(value)
                .cloned()
                .unwrap_or(Value::Null);
            let points: Vec<[f64; 2]> = serde_json::from_value(positions)
                .map_err(|error| format!("Tab positions must be setup XY coordinates: {error}"))?;
            TabPlacement::Positions(points.into_iter().map(Point2::from_array).collect())
        }
        _ => return Err("Choose automatic spacing or setup XY positions for tabs".into()),
    };
    let width = number(
        &params::TAB_WIDTH,
        params::TAB_WIDTH
            .get(value)
            .or_else(|| params::TAB_WIDTH_MM.get(value)),
        "tab width",
    )?;
    let height = number(
        &params::TAB_HEIGHT,
        params::TAB_HEIGHT
            .get(value)
            .or_else(|| params::TAB_HEIGHT_MM.get(value)),
        "tab height",
    )?;
    let shape = match params::TAB_SHAPE.decode(params::TAB_SHAPE.get(value)) {
        None | Some("rectangle") => TabShape::Rectangle,
        Some("triangle") => TabShape::Triangle,
        Some("trapezoid") => TabShape::Trapezoid {
            rise_per_mm: optional_number(
                &params::TAB_RISE,
                params::TAB_RISE.get(value),
                "tab ramp rise",
                1.,
            )?,
        },
        _ => return Err("Choose rectangular, triangular or ramped tabs".into()),
    };
    Ok(Some(Tabs {
        placement,
        shape,
        width,
        height,
        corner_clearance: optional_number(
            &params::TAB_CORNER_CLEARANCE,
            params::TAB_CORNER_CLEARANCE.get(value),
            "tab corner clearance",
            0.,
        )?,
        seam_clearance: 0.,
        on_finishing: params::TAB_ON_FINISHING
            .decode(params::TAB_ON_FINISHING.get(value))
            .unwrap_or(true),
    }))
}

#[cfg(test)]
mod tests;
