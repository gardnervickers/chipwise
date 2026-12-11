//! Plan the resolved setup-local wall bands against the incoming job stock.

use std::collections::BTreeSet;

use chipwise_camcore::{
    link::{LeadShape, LeadStyle, StockLinking},
    pipeline::{
        CollisionResponse, MoveFeeds, OpInput, PlanError, PlanErrorKind, Projection, Stage,
    },
};
use chipwise_geom::{FaceId, Point3, PointIn, plane2d::Contour2};
use chipwise_ops_prismatic::{
    contour::{Boundary, Direction, Side},
    wall::{WallBand, WallFinish, WallOptions},
};
use chipwise_toolpath::{OpId, ToolId};
use serde::Deserialize;
use serde_json::{Value, json};

use super::PlanOperation;
use super::spec::params::{
    CLEARANCE, CUT_DIRECTION, FEED, FLOOR_Z, LEAVE_FLOORS, LEAVE_WALLS, PLUNGE, Param, SPINDLE_RPM,
    SPRING_PASSES, STEPDOWN, STEPOVER, STICKOUT,
};
use super::{
    NextPlanError, NextPlanInput, NextPlanner, OperationExecution, PlanChain, PlannedOperation,
    input_error, leads::Leads,
};

pub(crate) const DEFAULT_FLOOR_CLEARANCE_MM: f64 = 0.05;

#[derive(Deserialize)]
struct ResolvedBand {
    profile: Vec<[f64; 3]>,
    closed: bool,
    side: WallSide,
    top_z: f64,
    floor_z: f64,
    #[serde(default)]
    draft_mm: f64,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum WallSide {
    Inside,
    Outside,
}

pub(super) struct Planner;

impl NextPlanner for Planner {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        let operation = input.operation;
        let error = |message: String| input_error(operation, message);
        let calculated = operation.calculated();
        let tool = input.tool.ok_or_else(|| {
            error(
                calculated["notes"][0]
                    .as_str()
                    .unwrap_or("Select a flat end mill that reaches the wall band.")
                    .into(),
            )
        })?;
        if tool["type"] != "end_mill" {
            return Err(error("Wall finishing requires a flat end mill.".into()));
        }
        let tool_id = tool["id"]
            .as_str()
            .ok_or_else(|| error("The wall finishing cutter has no catalog ID.".into()))?;
        let cutter_radius =
            positive_number(tool["diameter"].as_f64(), "Cutter diameter").map_err(error)? / 2.0;
        let flute =
            positive_number(tool["flute_length"].as_f64(), "Flute length").map_err(error)?;
        let stickout = positive_number(
            STICKOUT.decode(STICKOUT.get(calculated).or_else(|| tool.get("stickout"))),
            "Mounted stickout",
        )
        .map_err(error)?;
        let positive = |param: &Param<f64>| {
            positive_number(param.decode(parameter(operation, param)), param.key()).map_err(error)
        };
        let allowance = |param: &Param<f64>, default| {
            parameter(operation, param).map_or(Ok(default), |value| {
                param
                    .decode(Some(value))
                    .filter(|n| *n >= 0.0)
                    .ok_or_else(|| {
                        error(format!("{} must be finite and nonnegative.", param.key()))
                    })
            })
        };
        let resolved = input.frame.clone().map_err(error)?;
        let frame = resolved.frame;
        let chart = resolved.chart();
        let tolerance = input.job().finish_tolerance_mm();
        let depth_override = operation
            .overrides()
            .get(FLOOR_Z.key())
            .map(|value| {
                FLOOR_Z
                    .decode(Some(value))
                    .ok_or_else(|| error("Floor depth must be finite.".into()))
            })
            .transpose()?;
        let wall_stock = input.job().prefs().finish_allowance.values().0;
        let radial_allowance_mm = allowance(&LEAVE_WALLS, wall_stock)?;
        let mut faces = BTreeSet::new();
        let mut bands = Vec::new();
        // The deepest wall floor a floor depth asked to go below. A wall
        // band ends on its floor, so finishing stops there and says so.
        let mut floor_limit: Option<f64> = None;
        let regions = input.geometry["regions"]
            .as_array()
            .map_or_else(|| std::slice::from_ref(input.geometry), Vec::as_slice);
        for region in regions {
            let resolved: Vec<ResolvedBand> = region.get("wall_bands")
                .ok_or_else(|| error("Select a complete pocket wall, island wall, or stepped shoulder with a resolved wall band.".into()))
                .and_then(|value| serde_json::from_value(value.clone())
                    .map_err(|err| error(format!("Invalid wall band. {err}"))))?;
            if let Some(ids) = region.get("target_faces").or_else(|| region.get("faces")) {
                faces.extend(
                    serde_json::from_value::<Vec<FaceId>>(ids.clone())
                        .map_err(|err| error(format!("Invalid wall face selection. {err}")))?,
                );
            }
            for band in resolved {
                let witness = band.profile.first().map(|&[x, y, _]| {
                    frame
                        .apply_point(PointIn::new(Point3::new(x, y, band.floor_z)))
                        .into_inner()
                });
                let refuse = |message: String| NextPlanError::Pipeline {
                    linear_lead_proven: false,
                    source: Box::new(PlanError::new(
                        &OpId(operation.id().to_owned()),
                        Stage::Pattern,
                        witness,
                        PlanErrorKind::RegionEmpty,
                        message.clone(),
                    )),
                    stage: "Wall geometry".into(),
                    message,
                };
                if band.draft_mm > tolerance {
                    return Err(refuse(format!(
                        "Wall draft shifts the profile {:.3} mm, beyond the {:.3} mm finishing tolerance for a fixed-axis wall. Select a surface finishing strategy.",
                        band.draft_mm, tolerance
                    )));
                }
                let floor = depth_override.map_or(band.floor_z, |z| z.max(band.floor_z));
                if depth_override.is_some_and(|z| z < band.floor_z - LIMIT_EPSILON_MM)
                    && band.floor_z < band.top_z
                {
                    floor_limit = Some(floor_limit.map_or(band.floor_z, |at| at.min(band.floor_z)));
                }
                if floor >= band.top_z {
                    continue;
                }
                let contour = Contour2::from_bulges(&band.profile, band.closed, tolerance)
                    .map_err(|err| error(format!("Invalid wall profile. {err}")))?;
                let contours = if let Some(pocket) = region.get("island_pocket")
                    && region["max_tool_diameter"]
                        .as_f64()
                        .is_some_and(|limit| 2.0 * cutter_radius > limit)
                {
                    island_runs(
                        &contour,
                        pocket,
                        2.0 * cutter_radius + radial_allowance_mm,
                        tolerance,
                    )
                    .map_err(error)?
                } else {
                    vec![contour]
                };
                for contour in contours {
                    bands.push(WallBand {
                        boundary: Boundary {
                            contour,
                            side: match band.side {
                                WallSide::Inside => Side::Inside,
                                WallSide::Outside => Side::Outside,
                            },
                        },
                        top: band.top_z,
                        floor,
                    });
                }
            }
        }
        let depth = bands
            .iter()
            .map(|band| band.floor)
            .reduce(f64::min)
            .ok_or_else(|| error("The wall depth limit leaves no wall band to finish.".into()))?;
        let direction = match CUT_DIRECTION.decode(parameter(operation, &CUT_DIRECTION)) {
            None | Some("climb") => Direction::Climb,
            Some("conventional") => Direction::Conventional,
            _ => {
                return Err(error(
                    "Choose climb or conventional for wall finishing.".into(),
                ));
            }
        };
        let spring_passes = parameter(operation, &SPRING_PASSES);
        let spring_pass = match SPRING_PASSES.decode(spring_passes) {
            Some(1.0) => true,
            Some(0.0) => false,
            None if spring_passes.is_none() => false,
            _ => {
                return Err(error(
                    "Wall finishing supports zero or one spring pass.".into(),
                ));
            }
        };
        let max_radial = positive(&STEPOVER)?
            .min(wall_stock.max(0.01))
            .min((cutter_radius - tolerance) / 2.0);
        if max_radial <= 0.0 {
            return Err(error(
                "The cutter radius must exceed the planning tolerance to check radial stock."
                    .into(),
            ));
        }
        let floor_clearance = allowance(&LEAVE_FLOORS, DEFAULT_FLOOR_CLEARANCE_MM)?;
        let stepdown = positive(&STEPDOWN)?;
        let reserve = regions
            .iter()
            .filter_map(|region| region["wall_mesh_reserve_mm"].as_f64())
            .fold(0.0_f64, f64::max);
        let default_lead = Leads::default_radius(cutter_radius);
        let leads = Leads::of(operation, default_lead).map_err(error)?;
        let options = WallOptions {
            stepdown_mm: stepdown,
            radial_allowance_mm,
            max_radial_stock_mm: max_radial,
            floor_clearance_mm: floor_clearance,
            flute_length_mm: flute.min(stickout),
            full_depth: !operation.overrides().contains_key(STEPDOWN.key())
                && input
                    .job()
                    .prefs()
                    .full_depth_finish(input.job().material()),
            spring_pass,
            direction,
            lead_radius_mm: default_lead,
            overlap_mm: leads.overlap,
            start: {
                let to_chart = frame.inverse();
                super::contour::profile_start(
                    operation.overrides(),
                    &Value::Null,
                    input.part,
                    |point| to_chart.apply_point(PointIn::new(point)).into_inner(),
                )
                .map_err(error)?
            },
            // Roughing leaves the job's floor allowance, and a floor finish
            // with a larger cutter cannot reach it beside the wall.
            floor_skin_mm: (input.job().prefs().finish_allowance.values().1 - floor_clearance)
                .max(0.0),
        };
        let (Some(lead_in), Some(lead_out)) = (leads.lead_in, leads.lead_out) else {
            return Err(error(
                "Wall finishing needs a lead-in and a lead-out arc or line, so the tool reaches depth off the wall."
                    .into(),
            ));
        };
        let pattern = WallFinish::new(bands.clone(), options).with_mesh_reserve(reserve);
        let mut links = pattern.link_options();
        // The user's lead comes first; the pattern's tangent line stays as
        // the fallback for a slot too narrow to turn an arc in.
        // Where floor stock stands under the lead, the same lead with a
        // vertical arc starts above it and cuts down to depth off the wall.
        let rise = options.lead_radius_mm.max(2.0 * options.floor_skin_mm);
        for (styles, lead) in [
            (&mut links.lead_in, lead_in),
            (&mut links.lead_out, lead_out),
        ] {
            let line = styles[1];
            *styles = vec![LeadStyle::Shape(lead)];
            if lead.vertical_radius == 0.0 {
                styles.push(LeadStyle::Shape(LeadShape {
                    vertical_radius: rise,
                    ..lead
                }));
            }
            styles.extend([
                line,
                LeadStyle::Shape(LeadShape {
                    radius: 0.0,
                    sweep: 0.0,
                    line_length: options.lead_radius_mm,
                    perpendicular: false,
                    vertical_radius: rise,
                }),
            ]);
        }
        if let Some(clearance) = operation.overrides().get(CLEARANCE.key()) {
            let z = CLEARANCE
                .decode(Some(clearance))
                .ok_or_else(|| error("Clearance Z must be finite.".into()))?;
            let top = input.operation_setup["stock"]["max"][2]
                .as_f64()
                .ok_or_else(|| error("The setup stock has no top height.".into()))?;
            links.safe_distance = links.safe_distance.max(z - top);
        }
        let feed = positive(&FEED)?;
        let plunge = positive(&PLUNGE)?;
        let rpm = positive(&SPINDLE_RPM)?;
        let clearance_margin = links.safe_distance;
        let job = OpInput {
            op: OpId(operation.id().to_owned()),
            tool: ToolId(tool_id.into()),
            chart: &chart,
            region: None,
            pattern: &pattern,
            policy: &resolved.policy(),
            projection: Projection::CheckOnlyAnalytic,
            fit_located_arcs: false,
            collision_response: CollisionResponse::Fail,
            allowance: 0.0,
            depth,
            feeds: MoveFeeds {
                cut: feed,
                lead: feed,
                plunge,
                ramp: super::ramp_feed::entry_ramp_feed(
                    calculated,
                    Some(rpm),
                    plunge,
                    feed,
                    input.machine.max_feed_mm_min,
                    3.0,
                ),
                link: feed,
                retract: feed,
                rapid: None,
            },
            clearance_margin,
            parameters: Default::default(),
        };
        let retry_pattern = WallFinish::new(bands, options)
            .with_mesh_reserve(reserve)
            .with_radial_step_limit(max_radial * 0.5);
        let safe = super::finish_excess::safe_limits(
            links.finish_stock.expect("wall finishing checks its stock"),
            2.0 * cutter_radius,
            super::finish_excess::Engagement::Side,
        );
        let mut used_pattern = &pattern;
        let plan = super::finish_excess::plan(
            links,
            safe,
            input.resolved_setup,
            |links| match chain(&job, links.clone()) {
                Err(NextPlanError::Pipeline { source, .. })
                    if source.kind == PlanErrorKind::ExcessFinishStock =>
                {
                    // An inside turn can move the cutter centre in two
                    // directions at once. Retry with smaller radial
                    // increments and certify each against the accepted
                    // cutting prefix.
                    let mut links = links;
                    links.stock_linking = StockLinking::Rolling;
                    chain(
                        &OpInput {
                            pattern: &retry_pattern,
                            ..job.clone()
                        },
                        links,
                    )
                    .map(|planned| (planned, true))
                }
                result => result.map(|planned| (planned, false)),
            },
            |failure| link_error(failure, input.resolved_setup),
        );
        let ((mut planned, retried), warning) = plan?;
        if retried {
            used_pattern = &retry_pattern;
        }
        planned.spindle_rpm = Some(rpm);
        if planned.path.is_some() {
            let report = used_pattern.report().expect("planned wall pattern");
            let bands: Vec<_> = report
                .bands
                .iter()
                .map(|band| {
                    json!({
                        "depthsMm": band.axial_depths_mm,
                        "radialPassesPerLevel": band.radial_passes_per_level,
                        "stepdownMm": band.max_stepdown_mm,
                        "passes": band.passes,
                    })
                })
                .collect();
            let to_setup = crate::plan::setup_transform(input.resolved_setup).map_err(error)?;
            let mut corner_count = vec![0; report.bands.len()];
            let leftovers: Vec<_> = report.leftovers.iter().map(|leftover| {
                let band = leftover.band + 1;
                let model = frame.apply_point(PointIn::new(leftover.at)).into_inner();
                let xyz = to_setup(model.to_array());
                let [x, y, z] = xyz;
                let location = format!("setup X{x:.3}, Y{y:.3}, Z{z:.3} mm");
                if let Some(corner) = leftover.corner {
                    corner_count[leftover.band] += 1;
                    let number = corner_count[leftover.band];
                    let name = format!("Wall band {band} corner {number}");
                    let radius = corner.radius_mm;
                    let remaining = corner.remaining_mm;
                    json!({
                        "name":name, "xyz":xyz, "radiusMm":radius, "remainingMm":remaining,
                        "text":format!("{name} at {location} leaves a {radius:.3} mm radius and {remaining:.3} mm of material at the corner."),
                    })
                } else {
                    let name = format!("Wall band {band}");
                    json!({
                        "name":name, "xyz":xyz,
                        "text":format!("{name} at {location} is beyond this cutter’s reach and was left uncut."),
                    })
                }
            }).collect();
            let mut wall_finish = json!({
                "faces": faces, "bands": bands, "floorClearanceMm": floor_clearance,
                "radialStockLimitMm": max_radial, "springPass": spring_pass, "leftovers": leftovers,
            });
            let mut notes = Vec::new();
            if let (Some(requested), Some(wall_floor)) = (depth_override, floor_limit) {
                wall_finish["floorLimit"] = json!({
                    "requestedZ": requested, "wallFloorZ": wall_floor,
                    "cutZ": wall_floor + floor_clearance,
                });
                notes.push(floor_limit_note(requested, wall_floor, floor_clearance));
            }
            let mut readouts = json!({"wallFinish": wall_finish});
            if !notes.is_empty() {
                readouts[LIMIT_NOTES] = json!(notes);
            }
            planned.execution = Some(OperationExecution { readouts, notes });
        }
        super::finish_excess::warn(&mut planned, warning);
        Ok(planned)
    }
}

/// Floor depths this close to a wall's floor count as reaching it, in mm.
const LIMIT_EPSILON_MM: f64 = 1e-6;

/// Readout key for notes that say where a toolpath stopped short of what
/// its settings asked for, and why. Each becomes a readiness note.
pub(crate) const LIMIT_NOTES: &str = "limitNotes";

/// Why wall finishing stops above a floor depth the user entered.
fn floor_limit_note(requested: f64, wall_floor: f64, floor_clearance: f64) -> String {
    let cut = if floor_clearance > 0.0 {
        format!(
            "Z{:.3}, {floor_clearance:.3} mm above it to leave the floor clearance",
            wall_floor + floor_clearance
        )
    } else {
        format!("Z{wall_floor:.3}")
    };
    format!(
        "Finish walls stops at the wall's floor at Z{wall_floor:.3} and cuts down to {cut}. The floor depth Z{requested:.3} is below that floor; finishing deeper would cut into it."
    )
}

fn parameter<'a, T: ?Sized>(operation: PlanOperation<'a>, param: &Param<T>) -> Option<&'a Value> {
    operation
        .overrides()
        .get(param.key())
        .or_else(|| param.get_resolved(&operation.params()))
        .or_else(|| param.get(operation.calculated()))
        .filter(|value| !value.is_null())
}

fn positive_number(value: Option<f64>, key: &str) -> Result<f64, String> {
    value
        .filter(|n| n.is_finite() && *n > 0.0)
        .ok_or_else(|| format!("{key} must be positive."))
}

pub(super) fn link_error(mut error: NextPlanError, setup: &Value) -> NextPlanError {
    if let NextPlanError::Pipeline {
        source, message, ..
    } = &mut error
        && source.kind == PlanErrorKind::ExcessFinishStock
    {
        *message = source.message.clone();
        if let Some(point) = source.location
            && let Ok(transform) = crate::plan::setup_transform(setup)
        {
            let [x, y, z] = transform(point.to_array());
            message.push_str(&format!(" Check setup X{x:.2}, Y{y:.2}, Z{z:.2} mm."));
        }
    }
    error
}

/// Where the gap closes, keep the part of the island with room for the
/// cutter and its first radial pass. The linker still checks the actual
/// stock on each resulting pass and its approach.
fn island_runs(
    island: &Contour2,
    pocket: &Value,
    width: f64,
    tolerance: f64,
) -> Result<Vec<Contour2>, String> {
    use chipwise_geom::plane2d::{EdgeKind, Region2, classify_open_contour};
    let profile: Vec<[f64; 3]> =
        serde_json::from_value(pocket.clone()).map_err(|err| err.to_string())?;
    let tol = tolerance.min(0.0002);
    let boundary = Contour2::from_bulges(&profile, true, tol).map_err(|e| e.to_string())?;
    let pocket = Region2::from_contours(vec![boundary], tol).map_err(|e| e.to_string())?;
    let mut edges = classify_open_contour(island, &pocket, width).map_err(|e| e.to_string())?;
    let Some(gap) = edges.iter().position(|edge| edge.kind == EdgeKind::Open) else {
        return Ok(vec![island.clone()]);
    };
    edges.rotate_left(gap);
    let mut runs = Vec::new();
    for run in edges
        .split(|edge| edge.kind == EdgeKind::Open)
        .filter(|run| !run.is_empty())
    {
        let segments = run
            .iter()
            .map(|edge| edge.subsegment(tol))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        runs.push(Contour2::new(segments, false, tol).map_err(|e| e.to_string())?);
    }
    if runs.is_empty() {
        return Err(
            "No room between the island and the pocket wall. Select a smaller cutter.".into(),
        );
    }
    Ok(runs)
}

#[cfg(test)]
mod tests;
