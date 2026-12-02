//! Plan a resolved straight slot in the active operation frame.

use chipwise_camcore::{
    axis::Fixed,
    chart::PlaneChart,
    pipeline::{CollisionResponse, MoveFeeds, OpInput, Projection},
};
use chipwise_geom::{Point2, PointIn};
use chipwise_ops_prismatic::slot::{Slot, SlotEnd, SlotOptions, Slotting};
use chipwise_toolpath::{CoolantMode, MachineEvent, OpId, Span, SpindleDirection, ToolId};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    NextPlanError, NextPlanInput, NextPlanner, OperationExecution, PlanChain, PlannedOperation,
    environment, input_error,
};

#[derive(Deserialize)]
struct ResolvedSlot {
    a: [f64; 2],
    b: [f64; 2],
    width: f64,
    top_z: f64,
    rim_z: Option<f64>,
    floor_z: f64,
    ends: Option<[SlotEnd; 2]>,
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
        let parameter = |key: &str| {
            op.overrides
                .get(key)
                .or_else(|| op.params[key].get("value"))
                .or_else(|| calculated.get(key))
                .filter(|value| !value.is_null())
        };
        let optional_number = |key: &str| {
            parameter(key)
                .map(|value| {
                    value
                        .as_f64()
                        .filter(|n| n.is_finite())
                        .ok_or_else(|| invalid(format!("{key} must be finite.")))
                })
                .transpose()
        };
        let positive = |key: &str| {
            optional_number(key)?
                .filter(|n| *n > 0.0)
                .ok_or_else(|| invalid(format!("{key} must be positive.")))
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
                .max(optional_number("floor_z_mm")?.unwrap_or(geometry.floor_z)),
            ends: geometry.ends.unwrap_or([SlotEnd::Round; 2]),
        };
        let chip_clearance = parameter("chip_clearance").map_or(Ok(true), |value| {
            value
                .as_bool()
                .ok_or_else(|| invalid("Slot chip clearance must be true or false.".into()))
        })?;
        let options = SlotOptions {
            stepdown_mm: positive("stepdown_mm")?,
            stepover_mm: positive("stepover_mm")?,
            rough_wall_allowance_mm: input.job.prefs.finish_allowance.values().0,
            radial_allowance_mm: optional_number("radial_allowance_mm")?.unwrap_or(0.0),
            bottom_allowance_mm: optional_number("bottom_allowance_mm")?.unwrap_or(0.0),
            extra_clearance_mm: optional_number("clearance_z_mm")?
                .map_or(0.0, |z| (z - stock_top).max(0.0)),
            chip_clearance,
        };
        let pattern = Slotting::new(slot, options);
        let links = pattern.link_options(diameter);
        let (frame, axis) = environment::operation_frame(input.operation_setup).map_err(invalid)?;
        let chart = PlaneChart::new(frame);
        let feed = positive("feed_mm_min")?;
        let plunge = positive("plunge_mm_min")?;
        let rpm = positive("spindle_rpm")?;
        let mut planned = chain(
            &OpInput {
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
                depth: slot.floor + options.bottom_allowance_mm,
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
        )
        .map_err(|failure| super::next_wall::link_error(failure, input.resolved_setup))?;
        let coolant = match calculated["coolant"].as_str() {
            Some("flood") => CoolantMode::Flood,
            Some("mist") => CoolantMode::Mist,
            Some("air") => CoolantMode::Air,
            _ => CoolantMode::Off,
        };
        if let Some(path) = &mut planned.path {
            path.spans.splice(
                ..0,
                [
                    Span::Event(MachineEvent::Spindle {
                        rpm,
                        direction: SpindleDirection::Cw,
                    }),
                    Span::Event(MachineEvent::Coolant(coolant)),
                ],
            );
        }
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
