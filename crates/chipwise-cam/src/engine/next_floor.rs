//! Resolve the workbench floor operation and submit it to the job stock chain.

use std::collections::BTreeSet;

use chipwise_camcore::{
    axis::Fixed,
    chart::PlaneChart,
    pipeline::{CollisionResponse, MoveFeeds, OpInput, PlanErrorKind, Projection},
    select::Target,
};
use chipwise_geom::FaceId;
use chipwise_ops_prismatic::floor::{FloorDirection, FloorFinish, FloorOptions, FloorPattern};
use chipwise_toolpath::{MachineEvent, OpId, Span, SpindleDirection, ToolId};
use serde_json::{Value, json};

use super::{
    NextPlanError, NextPlanInput, NextPlanner, OperationExecution, PlanChain, PlannedOperation,
    environment, input_error, next_surface::selection_for_target,
};

pub(super) struct Planner;

impl NextPlanner for Planner {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        let op = input.operation;
        let error = |message: String| input_error(op, message);
        let calculated = op.calculated.as_ref().unwrap_or(&Value::Null);
        let tool = input.tool.ok_or_else(|| {
            error(
                calculated["notes"][0]
                    .as_str()
                    .unwrap_or("Select a flat or bull-nose end mill for floor finishing.")
                    .into(),
            )
        })?;
        if !matches!(tool["type"].as_str(), Some("end_mill" | "bull_mill")) {
            return Err(error(
                "Floor finishing requires a flat or bull-nose end mill with a flat cutting bottom."
                    .into(),
            ));
        }
        let tool_id = tool["id"]
            .as_str()
            .ok_or_else(|| error("The floor finishing cutter has no catalog ID.".into()))?;
        if let Some(note) = calculated["notes"][0].as_str()
            && calculated["tool"].is_null()
        {
            return Err(error(note.into()));
        }
        let parameter = |key: &str| {
            op.overrides
                .get(key)
                .or_else(|| op.params[key].get("value"))
                .or_else(|| calculated.get(key))
                .filter(|value| !value.is_null())
        };
        let number = |key, default| {
            parameter(key).map_or(Ok(default), |value| {
                value
                    .as_f64()
                    .filter(|n| n.is_finite())
                    .ok_or_else(|| error(format!("{key} must be a finite number.")))
            })
        };
        let positive = |key| {
            let value = number(key, 0.0)?;
            if value <= 0.0 {
                return Err(error(format!("{key} must be positive.")));
            }
            Ok(value)
        };
        let allowance = |key| {
            let value = number(key, 0.0)?;
            if value < 0.0 {
                return Err(error(format!("{key} must be nonnegative.")));
            }
            Ok(value)
        };
        let feed = positive("feed_mm_min")?;
        let plunge = positive("plunge_mm_min")?;
        let rpm = positive("spindle_rpm")?;
        let step = positive("stepover_mm")?;
        if let Some(cap) = crate::cutting::flat_finish_max_stepover_mm(tool)
            && step > cap
        {
            return Err(error(format!(
                "The finishing stepover must be greater than zero and at most {cap} mm for the selected cutter."
            )));
        }
        let wall = allowance("radial_allowance_mm")?;
        let floor = allowance("bottom_allowance_mm")?;
        let direction = match parameter("cut_direction").and_then(Value::as_str) {
            None | Some("climb") => FloorDirection::Climb,
            Some("conventional") => FloorDirection::Conventional,
            _ => {
                return Err(error(
                    "Floor cutting direction must be climb or conventional.".into(),
                ));
            }
        };
        let pattern = match parameter("pattern").and_then(Value::as_str) {
            Some("offset") => FloorPattern::Offset { inside_out: true },
            Some("offset-outside-in") => FloorPattern::Offset { inside_out: false },
            name @ (None | Some("parallel" | "zigzag")) => {
                let zigzag = match parameter("linking").and_then(Value::as_str) {
                    None => name == Some("zigzag"),
                    Some("zigzag") => true,
                    Some("one-way" | "oneWay") => false,
                    _ => return Err(error("Floor linking must be one-way or zigzag.".into())),
                };
                FloorPattern::Parallel {
                    angle_rad: number("pass_angle_deg", 0.0)?.to_radians(),
                    zigzag,
                }
            }
            _ => {
                return Err(error(
                    "Choose parallel, zigzag or offset floor finishing.".into(),
                ));
            }
        };
        let (frame, axis) = environment::operation_frame(input.operation_setup).map_err(error)?;
        let chart = PlaneChart::new(frame);
        let faces = target_faces(input.geometry).map_err(error)?;
        let detect_z = if faces.is_empty() {
            Some(
                input.geometry["floor_z"]
                    .as_f64()
                    .filter(|z| z.is_finite())
                    .ok_or_else(|| {
                        error("Select horizontal floor faces or supply the floor Z.".into())
                    })?,
            )
        } else {
            None
        };
        let target = if detect_z.is_some() {
            Target::WholePart
        } else {
            Target::Faces(faces.iter().copied().collect())
        };
        let mut selection = selection_for_target(&input, target)?;
        if selection.slope.take().is_some_and(|(min, _)| min > 0.0) {
            return Err(error(
                "Floor finishing requires a slope range that includes horizontal faces.".into(),
            ));
        }
        let boundary_cleanup = parameter("boundary_cleanup").map_or(Ok(false), |value| {
            value
                .as_bool()
                .ok_or_else(|| error("Choose whether to include a boundary cleanup pass.".into()))
        })?;
        let pattern = FloorFinish::new(FloorOptions {
            stepover_mm: step,
            wall_allowance_mm: wall,
            floor_allowance_mm: floor,
            pattern,
            boundary_cleanup,
            direction,
            detect_z,
        });
        let nominal_skin = crate::cutting::DEFAULT_FLOOR_SKIN_MM;
        let max_depth = number("stepdown_mm", nominal_skin)?;
        let cap = crate::cutting::FLAT_FINISH_MAX_STEPDOWN_MM;
        if max_depth <= 0.0 || max_depth > cap {
            return Err(error(format!(
                "The finishing stepdown limit must be greater than zero and at most {cap:.2} mm."
            )));
        }
        let skin = calculated["floor_skin_mm"].as_f64().unwrap_or(nominal_skin);
        let links = pattern.link_options(max_depth, skin.min(max_depth));
        let job = OpInput {
            op: OpId(op.id.clone()),
            tool: ToolId(tool_id.into()),
            chart: &chart,
            region: None,
            pattern: &pattern,
            policy: &Fixed(axis),
            projection: Projection::CheckOnlyAnalytic,
            fit_located_arcs: false,
            collision_response: CollisionResponse::Fail,
            allowance: 0.0,
            depth: detect_z.unwrap_or(0.0),
            feeds: MoveFeeds {
                cut: feed,
                lead: feed,
                plunge,
                ramp: plunge,
                link: feed,
                retract: feed,
                rapid: None,
            },
            clearance_margin: links.safe_distance + links.retract_distance,
            parameters: Default::default(),
        };
        let selected = job.with_selection(&selection);
        let mut planned = chain(&selected.as_input(), links)
            .map_err(|error| floor_link_error(error, input.resolved_setup))?;
        if let Some(path) = &mut planned.path {
            path.spans.insert(
                0,
                Span::Event(MachineEvent::Spindle {
                    rpm,
                    direction: SpindleDirection::Cw,
                }),
            );
            planned.execution = Some(OperationExecution {
                readouts: json!({"floorFinish": {"faces": faces}}),
                notes: Vec::new(),
            });
        }
        Ok(planned)
    }
}

fn target_faces(geometry: &Value) -> Result<BTreeSet<FaceId>, String> {
    let regions = geometry["regions"]
        .as_array()
        .map_or_else(|| std::slice::from_ref(geometry), Vec::as_slice);
    let mut faces = BTreeSet::new();
    for region in regions {
        if let Some(ids) = region.get("target_faces").or_else(|| region.get("faces")) {
            faces.extend(
                serde_json::from_value::<Vec<FaceId>>(ids.clone())
                    .map_err(|error| format!("Invalid floor face selection. {error}"))?,
            );
        }
    }
    Ok(faces)
}

fn floor_link_error(mut error: NextPlanError, setup: &Value) -> NextPlanError {
    if let NextPlanError::Pipeline {
        source, message, ..
    } = &mut error
    {
        if source.kind == PlanErrorKind::ExcessFinishStock {
            *message = if let Some(point) = source.location
                && let Ok(transform) = crate::plan::setup_transform(setup)
            {
                let [x, y, z] = transform(point.to_array());
                let at = format!("at setup X{x:.2}, Y{y:.2}, Z{z:.2} mm");
                if source.message.starts_with("Incoming stock stands ") {
                    source.message.replacen(
                        "above the programmed tip.",
                        &format!("above the floor {at}."),
                        1,
                    )
                } else {
                    format!("{} Check {at}.", source.message)
                }
            } else {
                source.message.clone()
            };
            message.push_str(" Rough this area first by adding or enabling a roughing operation.");
            return error;
        }
        if source.kind != PlanErrorKind::NoAdmissibleEntry {
            return error;
        }
        let stock = source
            .message
            .split_once(" Incoming stock stands ")
            .map_or_else(String::new, |(_, height)| {
                format!(" Incoming stock stands {height}")
            });
        *message = format!(
            "The cutter has no clear approach or withdrawal at this floor.{stock} Rough an entry opening or select a cutter with room to ramp within the floor."
        );
        if let Some(point) = source.location
            && let Ok(transform) = crate::plan::setup_transform(setup)
        {
            let [x, y, z] = transform(point.to_array());
            message.push_str(&format!(" Check near setup X{x:.2}, Y{y:.2}, Z{z:.2} mm."));
        }
    }
    error
}

#[cfg(test)]
pub(super) mod tests;
