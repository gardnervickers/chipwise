//! Facing inputs in the authored setup frame and canonical spindle control.

use chipwise_camcore::{
    axis::Fixed,
    chart::PlaneChart,
    pattern::LineDirection,
    pipeline::{CollisionResponse, MoveFeeds, OpInput},
};
use chipwise_geom::{Chart, Part, Rigid, Unit3, Vec3};
use chipwise_kinematics::Setup;
use chipwise_ops_prismatic::facing::{CutDirection, Facing, FacingParams, link_options};
use chipwise_toolpath::{CoolantMode, MachineEvent, OpId, Span, SpindleDirection, ToolId};
use serde_json::Value;

use super::{NextPlanError, NextPlanInput, NextPlanner, PlanChain, PlannedOperation, environment};
use crate::Operation;

pub(super) struct Planner;

impl NextPlanner for Planner {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        let op = input.operation;
        let invalid = |message: String| super::input_error(op, message);
        let mount = environment::setup_mount(input.resolved_setup).map_err(invalid)?;
        let (frame, axis) = facing_frame(&mount).map_err(invalid)?;
        let chart = PlaneChart::new(frame);
        let tool = input.tool.ok_or_else(|| {
            invalid(
                op.calculated
                    .as_ref()
                    .and_then(|calculated| calculated["notes"][0].as_str())
                    .unwrap_or("Select a facing tool or resolve the operation's cutting data.")
                    .into(),
            )
        })?;
        let tool_id = tool["id"]
            .as_str()
            .ok_or_else(|| invalid("The facing tool has no catalog ID.".into()))?;
        let diameter = tool["diameter"]
            .as_f64()
            .filter(|diameter| diameter.is_finite() && *diameter > 0.)
            .ok_or_else(|| invalid("The facing tool needs a positive diameter.".into()))?;
        let number = |key: &str| {
            parameter(op, key)
                .and_then(Value::as_f64)
                .filter(|value| value.is_finite())
                .ok_or_else(|| invalid(format!("Facing requires a finite {key}.")))
        };
        let feed = number("feed_mm_min")?;
        let plunge = number("plunge_mm_min")?;
        let rpm = number("spindle_rpm")?;
        if feed <= 0.0 || plunge <= 0.0 || rpm <= 0.0 {
            return Err(invalid(
                "Facing feeds and spindle speed must be positive.".into(),
            ));
        }
        let floor = number("floor_z_mm")?;
        let direction = match parameter(op, "pattern").and_then(Value::as_str) {
            Some("zigzag") => LineDirection::Zigzag,
            Some("parallel" | "one-way") => LineDirection::OneWay,
            _ => return Err(invalid("Facing pattern must be zigzag or one-way.".into())),
        };
        let cut_direction = match parameter(op, "cut_direction").and_then(Value::as_str) {
            Some("climb") => CutDirection::Climb,
            Some("conventional") => CutDirection::Conventional,
            _ => {
                return Err(invalid(
                    "Facing cut direction must be climb or conventional.".into(),
                ));
            }
        };
        let params = FacingParams {
            floor,
            stepdown: number("stepdown_mm")?,
            stepover: number("stepover_mm")?,
            angle: number("pass_angle_deg")?.to_radians(),
            direction,
            cut_direction,
            overhang: diameter * 0.1,
            lead_off: diameter * 0.1,
            finish_depth: None,
        };
        let part = environment::part_mesh(input.part).map_err(invalid)?;
        let fixtures =
            environment::fixture_meshes(input.resolved_setup, &[&op.id]).map_err(invalid)?;
        let fixtures: Vec<_> = fixtures.iter().map(|fixture| &fixture.mesh).collect();
        let pattern = Facing {
            params,
            feed_mm_min: feed,
            part: &part,
            fixtures: &fixtures,
            blank: None,
        };
        let mut planned = chain(
            &OpInput {
                op: OpId(op.id.clone()),
                tool: ToolId(tool_id.into()),
                chart: &chart,
                region: None,
                pattern: &pattern,
                policy: &Fixed(axis),
                projection: Default::default(),
                fit_located_arcs: false,
                collision_response: CollisionResponse::Fail,
                allowance: 0.0,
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
                clearance_margin: 2.0,
                parameters: Default::default(),
            },
            link_options(),
        )?;
        let coolant = match parameter(op, "coolant").and_then(Value::as_str) {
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
        Ok(planned)
    }
}

fn parameter<'a>(operation: &'a Operation, key: &str) -> Option<&'a Value> {
    operation
        .overrides
        .get(key)
        .or_else(|| operation.params[key].get("value"))
        .or_else(|| operation.calculated.as_ref()?.get(key))
}

fn facing_frame(mount: &Setup) -> Result<(Rigid<Chart, Part>, Unit3), String> {
    let [xx, xy, xz, tx, yx, yy, yz, ty, zx, zy, zz, tz, ..] = mount.work_from_part;
    let x = Vec3::new(xx, xy, xz);
    let y = Vec3::new(yx, yy, yz);
    let z = Vec3::new(zx, zy, zz);
    let unit = |axis| Unit3::new(axis).ok_or("Invalid facing setup axis".to_owned());
    let origin = -(x * tx + y * ty + z * tz);
    let frame = Rigid::from_axes(origin, unit(x)?, unit(y)?, 1e-8).map_err(|e| e.to_string())?;
    Ok((frame, unit(z)?))
}

#[cfg(test)]
mod tests;
