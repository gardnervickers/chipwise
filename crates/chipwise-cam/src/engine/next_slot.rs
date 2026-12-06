//! Plan a resolved straight slot in the active operation frame.

use chipwise_camcore::pipeline::{CollisionResponse, MoveFeeds, OpInput, Projection};
use chipwise_geom::{Point2, PointIn};
use chipwise_ops_prismatic::slot::{DEFAULT_RAMP_ANGLE_DEG, Slot, SlotEnd, SlotOptions, Slotting};
use chipwise_toolpath::{OpId, ToolId};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    NextPlanError, NextPlanInput, NextPlanner, OperationExecution, PlanChain, PlannedOperation,
    input_error,
    spec::params::{self, Param},
};
use crate::Operation;

#[derive(Deserialize)]
struct ResolvedSlot {
    a: [f64; 2],
    b: [f64; 2],
    width: f64,
    top_z: f64,
    rim_z: Option<f64>,
    floor_z: f64,
    ends: Option<[SlotEnd; 2]>,
    slot_mesh_reserve_mm: Option<f64>,
}

pub(super) struct Planner;

impl NextPlanner for Planner {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        let op = input.operation;
        let invalid = |message: String| input_error(op, message);
        let calculated = op.calculated.as_ref().unwrap_or(&Value::Null);
        let tool = input.tool.ok_or_else(|| {
            invalid(
                calculated["notes"][0]
                    .as_str()
                    .unwrap_or("Select a flat end mill that fits the slot.")
                    .into(),
            )
        })?;
        let tool_id = tool["id"]
            .as_str()
            .ok_or_else(|| invalid("The slot cutter has no catalog ID.".into()))?;
        let diameter = tool["diameter"]
            .as_f64()
            .filter(|n| n.is_finite() && *n > 0.0)
            .ok_or_else(|| invalid("The slot cutter needs a positive diameter.".into()))?;
        let geometry: ResolvedSlot = serde_json::from_value(input.geometry.clone())
            .map_err(|err| invalid(format!("Select a resolved straight slot. {err}")))?;
        let optional_number = |param: &Param<f64>| {
            parameter(op, param)
                .map(|value| {
                    param
                        .decode(Some(value))
                        .ok_or_else(|| invalid(format!("{} must be finite.", param.key())))
                })
                .transpose()
        };
        let positive = |param: &Param<f64>| {
            optional_number(param)?
                .filter(|n| *n > 0.0)
                .ok_or_else(|| invalid(format!("{} must be positive.", param.key())))
        };
        let stock_top = input.operation_setup["stock"]["max"][2]
            .as_f64()
            .ok_or_else(|| invalid("The setup stock has no top height.".into()))?;
        let slot = Slot {
            a: Point2::from_array(geometry.a),
            b: Point2::from_array(geometry.b),
            width: geometry.width,
            top: geometry.rim_z.unwrap_or(geometry.top_z),
            floor: geometry
                .floor_z
                .max(optional_number(&params::FLOOR_Z)?.unwrap_or(geometry.floor_z)),
            ends: geometry.ends.unwrap_or([SlotEnd::Round; 2]),
        };
        let chip_clearance = parameter(op, &params::CHIP_CLEARANCE).map_or(Ok(true), |value| {
            params::CHIP_CLEARANCE
                .decode(Some(value))
                .ok_or_else(|| invalid("Slot chip clearance must be true or false.".into()))
        })?;
        let options = SlotOptions {
            stepdown_mm: positive(&params::STEPDOWN)?,
            stepover_mm: positive(&params::STEPOVER)?,
            rough_wall_allowance_mm: input.job.prefs.finish_allowance.values().0,
            radial_allowance_mm: optional_number(&params::LEAVE_WALLS)?.unwrap_or(0.0),
            bottom_allowance_mm: optional_number(&params::LEAVE_FLOORS)?.unwrap_or(0.0),
            extra_clearance_mm: optional_number(&params::CLEARANCE)?
                .map_or(0.0, |z| (z - stock_top).max(0.0)),
            chip_clearance,
            ramp_angle_deg: params::ramp_angle_deg(parameter(op, &params::RAMP_ANGLE))
                .map_err(invalid)?
                .unwrap_or(DEFAULT_RAMP_ANGLE_DEG),
        };
        let pattern = Slotting::new(slot, options)
            .with_mesh_reserve(geometry.slot_mesh_reserve_mm.unwrap_or(0.0));
        let links = pattern.link_options(diameter);
        let resolved = input.frame.clone().map_err(invalid)?;
        let frame = resolved.frame;
        let chart = resolved.chart();
        let feed = positive(&params::FEED)?;
        let plunge = positive(&params::PLUNGE)?;
        let ramp = match optional_number(&params::RAMP)? {
            Some(_) => positive(&params::RAMP)?,
            None => plunge,
        };
        let rpm = positive(&params::SPINDLE_RPM)?;
        let mut planned = chain(
            &OpInput {
                op: OpId(op.id.clone()),
                tool: ToolId(tool_id.into()),
                chart: &chart,
                region: None,
                pattern: &pattern,
                policy: &resolved.policy(),
                projection: Projection::CheckOnlyAnalytic,
                fit_located_arcs: false,
                collision_response: CollisionResponse::Fail,
                allowance: 0.0,
                depth: slot.floor + options.bottom_allowance_mm,
                feeds: MoveFeeds {
                    cut: feed,
                    lead: feed,
                    plunge,
                    ramp,
                    link: feed,
                    retract: feed,
                    rapid: None,
                },
                clearance_margin: links.safe_distance,
                parameters: Default::default(),
            },
            links,
        )
        .map_err(|failure| super::next_wall::link_error(failure, input.resolved_setup))?;
        planned.spindle_rpm = Some(rpm);
        let report = pattern.report().expect("planned slot pattern");
        let to_setup = crate::plan::setup_transform(input.resolved_setup).map_err(invalid)?;
        let leftovers: Vec<_> = report.leftovers.iter().enumerate().map(|(index, corner)| {
            let name = format!("Slot corner {}", index + 1);
            let model = frame.apply_point(PointIn::new(corner.at)).into_inner();
            let xyz = to_setup(model.to_array());
            let [x, y, z] = xyz;
            let radius = corner.radius_mm;
            let remaining = corner.remaining_mm;
            json!({
                "name": name, "xyz": xyz, "radiusMm": radius, "remainingMm": remaining,
                "text": format!("{name} at setup X{x:.3}, Y{y:.3}, Z{z:.3} mm leaves a {radius:.3} mm radius and {remaining:.3} mm of material at the corner."),
            })
        }).collect();
        let execution = planned.execution.get_or_insert_with(|| OperationExecution {
            readouts: json!({}),
            notes: Vec::new(),
        });
        execution.readouts["slot"] = json!({
            "depthsMm": report.depths_mm,
            "fullWidth": report.full_width,
            "stepdownMm": options.stepdown_mm,
            "wallAllowanceMm": options.radial_allowance_mm,
            "floorAllowanceMm": options.bottom_allowance_mm,
            "leftovers": leftovers,
        });
        Ok(planned)
    }
}

fn parameter<'a, T: ?Sized>(operation: &'a Operation, param: &Param<T>) -> Option<&'a Value> {
    operation
        .overrides
        .get(param.key())
        .or_else(|| param.get_resolved(&operation.params))
        .or_else(|| param.get(operation.calculated.as_ref()?))
        .filter(|value| !value.is_null())
}

#[cfg(test)]
mod params_tests;
