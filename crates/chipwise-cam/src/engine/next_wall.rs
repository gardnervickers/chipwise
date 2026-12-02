//! Plan the resolved setup-local wall bands against the incoming job stock.

use std::collections::BTreeSet;

use chipwise_camcore::{
    axis::Fixed,
    chart::PlaneChart,
    link::StockLinking,
    pipeline::{
        CollisionResponse, MoveFeeds, OpInput, PlanError, PlanErrorKind, Projection, Stage,
    },
};
use chipwise_geom::{FaceId, Point3, PointIn, plane2d::Contour2};
use chipwise_ops_prismatic::{
    contour::{Boundary, Direction, Side},
    wall::{WallBand, WallFinish, WallOptions},
};
use chipwise_toolpath::{MachineEvent, OpId, Span, SpindleDirection, ToolId};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    NextPlanError, NextPlanInput, NextPlanner, OperationExecution, PlanChain, PlannedOperation,
    environment, input_error,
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
        let calculated = operation.calculated.as_ref().unwrap_or(&Value::Null);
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
            positive_number(&tool["diameter"], "Cutter diameter").map_err(error)? / 2.0;
        let flute = positive_number(&tool["flute_length"], "Flute length").map_err(error)?;
        let stickout = positive_number(
            calculated.get("stickout_mm").unwrap_or(&tool["stickout"]),
            "Mounted stickout",
        )
        .map_err(error)?;
        let parameter = |key: &str| {
            operation
                .overrides
                .get(key)
                .or_else(|| operation.params[key].get("value"))
                .or_else(|| calculated.get(key))
                .filter(|value| !value.is_null())
        };
        let positive =
            |key| positive_number(parameter(key).unwrap_or(&Value::Null), key).map_err(error);
        let allowance = |key, default| {
            parameter(key).map_or(Ok(default), |value| {
                value
                    .as_f64()
                    .filter(|n| n.is_finite() && *n >= 0.0)
                    .ok_or_else(|| error(format!("{key} must be finite and nonnegative.")))
            })
        };
        let (frame, axis) = environment::operation_frame(input.operation_setup).map_err(error)?;
        let chart = PlaneChart::new(frame);
        let tolerance = input.job.finish_tolerance_mm;
        let depth_override = operation
            .overrides
            .get("floor_z_mm")
            .map(|value| {
                value
                    .as_f64()
                    .filter(|z| z.is_finite())
                    .ok_or_else(|| error("Floor depth must be finite.".into()))
            })
            .transpose()?;
        let mut faces = BTreeSet::new();
        let mut bands = Vec::new();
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
                        &OpId(operation.id.clone()),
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
                if floor >= band.top_z {
                    continue;
                }
                let contour = Contour2::from_bulges(&band.profile, band.closed, tolerance)
                    .map_err(|err| error(format!("Invalid wall profile. {err}")))?;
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
        let depth = bands
            .iter()
            .map(|band| band.floor)
            .reduce(f64::min)
            .ok_or_else(|| error("The wall depth limit leaves no wall band to finish.".into()))?;
        let direction = match parameter("cut_direction").and_then(Value::as_str) {
            None | Some("climb") => Direction::Climb,
            Some("conventional") => Direction::Conventional,
            _ => {
                return Err(error(
                    "Choose climb or conventional for wall finishing.".into(),
                ));
            }
        };
        let spring_pass = match parameter("spring_passes") {
            Some(value) if value.as_f64() == Some(1.0) => true,
            None => false,
            Some(value) if value.as_f64() == Some(0.0) => false,
            _ => {
                return Err(error(
                    "Wall finishing supports zero or one spring pass.".into(),
                ));
            }
        };
        let wall_stock = input.job.prefs.finish_allowance.values().0;
        let max_radial = positive("stepover_mm")?
            .min(wall_stock.max(0.01))
            .min((cutter_radius - tolerance) / 2.0);
        if max_radial <= 0.0 {
            return Err(error(
                "The cutter radius must exceed the planning tolerance to check radial stock."
                    .into(),
            ));
        }
        let floor_clearance = allowance("bottom_allowance_mm", DEFAULT_FLOOR_CLEARANCE_MM)?;
        let stepdown = positive("stepdown_mm")?;
        let reserve = regions
            .iter()
            .filter_map(|region| region["wall_mesh_reserve_mm"].as_f64())
            .fold(0.0_f64, f64::max);
        let options = WallOptions {
            stepdown_mm: stepdown,
            radial_allowance_mm: allowance("radial_allowance_mm", wall_stock)?,
            max_radial_stock_mm: max_radial,
            floor_clearance_mm: floor_clearance,
            flute_length_mm: flute.min(stickout),
            full_depth: operation.overrides.get("stepdown_mm").is_none()
                && input.job.prefs.full_depth_finish(&input.job.material),
            spring_pass,
            direction,
            lead_radius_mm: (cutter_radius * 0.5).clamp(0.25, 2.0),
        };
        let pattern = WallFinish::new(bands.clone(), options).with_mesh_reserve(reserve);
        let mut links = pattern.link_options();
        if let Some(clearance) = operation.overrides.get("clearance_z_mm") {
            let z = clearance
                .as_f64()
                .filter(|z| z.is_finite())
                .ok_or_else(|| error("Clearance Z must be finite.".into()))?;
            let top = input.operation_setup["stock"]["max"][2]
                .as_f64()
                .ok_or_else(|| error("The setup stock has no top height.".into()))?;
            links.safe_distance = links.safe_distance.max(z - top);
        }
        let feed = positive("feed_mm_min")?;
        let plunge = positive("plunge_mm_min")?;
        let rpm = positive("spindle_rpm")?;
        let clearance_margin = links.safe_distance;
        let job = OpInput {
            op: OpId(operation.id.clone()),
            tool: ToolId(tool_id.into()),
            chart: &chart,
            region: None,
            pattern: &pattern,
            policy: &Fixed(axis),
            projection: Projection::CheckOnlyAnalytic,
            fit_located_arcs: false,
            collision_response: CollisionResponse::Fail,
            allowance: 0.0,
            depth,
            feeds: MoveFeeds {
                cut: feed,
                lead: feed,
                plunge,
                ramp: plunge,
                link: feed,
                retract: feed,
                rapid: None,
            },
            clearance_margin,
            parameters: Default::default(),
        };
        let mut incoming = links.clone();
        incoming.stock_linking = StockLinking::Incoming;
        let retry_pattern;
        let mut used_pattern = &pattern;
        let plan = match chain(&job, incoming) {
            Err(NextPlanError::Pipeline { source, .. })
                if source.kind == PlanErrorKind::ExcessFinishStock =>
            {
                // An inside turn can move the cutter centre in two directions
                // at once. Retry with smaller radial increments and certify
                // each against the accepted cutting prefix.
                retry_pattern = WallFinish::new(bands, options)
                    .with_mesh_reserve(reserve)
                    .with_radial_step_limit(max_radial * 0.5);
                used_pattern = &retry_pattern;
                chain(
                    &OpInput {
                        pattern: used_pattern,
                        ..job
                    },
                    links,
                )
            }
            result => result,
        };
        let mut planned = plan.map_err(|failure| link_error(failure, input.resolved_setup))?;
        if let Some(path) = &mut planned.path {
            path.spans.insert(
                0,
                Span::Event(MachineEvent::Spindle {
                    rpm,
                    direction: SpindleDirection::Cw,
                }),
            );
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
            planned.execution = Some(OperationExecution {
                readouts: json!({"wallFinish": {
                    "faces": faces, "bands": bands, "floorClearanceMm": floor_clearance,
                    "radialStockLimitMm": max_radial, "springPass": spring_pass, "leftovers": leftovers,
                }}),
                notes: Vec::new(),
            });
        }
        Ok(planned)
    }
}

fn positive_number(value: &Value, key: &str) -> Result<f64, String> {
    value
        .as_f64()
        .filter(|n| n.is_finite() && *n > 0.0)
        .ok_or_else(|| format!("{key} must be positive."))
}

fn link_error(mut error: NextPlanError, setup: &Value) -> NextPlanError {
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

#[cfg(test)]
mod tests;
