//! Roughing in levels around the rotary axis that carries the part.

use chipwise_camcore::{
    axis::SolverAxes,
    pipeline::{CollisionResponse, MoveFeeds, OpInput},
};
use chipwise_geom::{Unit3, Vec3};
use chipwise_ops_rotary::{
    rough::{self, Passes, RotaryLevels},
    wrapped::WrapFrame,
};
use chipwise_toolpath::{OpId, ToolId};
use serde_json::Value;

use super::rotary_finish::PickedBand;
use super::spec::params::{FEED, LEAVE, PLUNGE, Param, SPINDLE_RPM, STEPDOWN, STEPOVER};
use super::{NextPlanError, NextPlanInput, NextPlanner, PlanChain, PlannedOperation, environment};
use crate::intent::{RotaryFrame, RotaryRoughIntent};

/// Angular tolerance for holding the tool radial, in radians.
const REACH_TOLERANCE_RAD: f64 = 1e-6;
/// The override that chooses which way a level's cuts run, and its value
/// for rings around the axis.
const PASSES: &str = "rotaryPasses";
const AROUND: &str = "around";
/// Steepest descent of the ramp into each level, in degrees.
const RAMP_ANGLE_DEG: f64 = 5.0;

pub(super) struct Planner;

impl NextPlanner for Planner {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        let operation = input.operation;
        let invalid = |message: String| super::input_error(operation, message);
        let tool = input.require_tool_id("Select a cutter for this rotary rough")?;
        let calculated = operation.calculated();
        let number = |param: &Param<f64>| {
            param.first_number([
                operation.overrides().get(param.key()),
                param.get_resolved(&operation.params()),
                param.get(calculated),
            ])
        };
        let required = |param: &Param<f64>| {
            number(param)
                .ok_or_else(|| invalid(format!("Rotary rough requires a finite {}", param.key())))
        };
        let feed = required(&FEED)?;
        let plunge = required(&PLUNGE)?;
        let rpm = required(&SPINDLE_RPM)?;
        let stepover = required(&STEPOVER)?;
        let stepdown = required(&STEPDOWN)?;
        let leave = number(&LEAVE).unwrap_or(0.0).max(0.0);
        if feed <= 0.0 || plunge <= 0.0 || rpm <= 0.0 || stepover <= 0.0 || stepdown <= 0.0 {
            return Err(invalid(
                "Rotary rough feeds, spindle speed, stepdown and stepover must be positive".into(),
            ));
        }
        // The finish turns about the rotary that carries the part, so the
        // machine model includes it even on a controller without TCP.
        let machine = input.job().machine_model().map_err(invalid)?;
        let mount = environment::setup_mount(input.resolved_setup).map_err(invalid)?;
        // Arc zero faces the spindle at the setup's home orientation.
        let [x, y, z] = [8, 9, 10].map(|i| mount.work_from_part[i]);
        let seam = Unit3::new(Vec3::new(x, y, z))
            .ok_or_else(|| invalid("The setup has no spindle direction".into()))?;
        // Roughing turns whole turns; the picks set its band and depth.
        let picked = PickedBand::measure(&input, &machine, &mount, seam, "the rough")?;
        let requested_axial = picked.axial;
        let picked = picked.clear_of_chuck(
            &input,
            &machine,
            &mount,
            seam,
            &input.assembly(tool).map_err(invalid)?,
            "the rough",
        )?;
        let radial = picked.radial;
        let stock = input.stock.bar(input.part.bbox).map_err(invalid)?;
        let envelope = stock.map_or(radial[1], |bar| bar.radius.max(radial[1]));
        let frame = WrapFrame::about_part_rotary(&machine, &mount, envelope, seam)
            .map_err(|error| invalid(error.to_string()))?;
        // The strokes go all the way round, whatever part of a turn the
        // picked faces cover.
        let turn = std::f64::consts::TAU * envelope;
        frame
            .check_reachable(&machine, &mount, 0.0..=turn, REACH_TOLERANCE_RAD)
            .map_err(|error| invalid(error.to_string()))?;
        // Down to the lowest point of the picked faces, where the cutter
        // stops on the part and what the rough leaves.
        let level = radial[0] - envelope;
        if envelope + level <= 0.0 {
            return Err(invalid(
                "The picked faces reach the rotary axis; rough them at an index instead".into(),
            ));
        }
        if level >= 0.0 {
            return Err(invalid(
                "The picked faces are at the bar's surface, so there is nothing to rough. Pick faces that lie inside the bar".into(),
            ));
        }
        let intent = RotaryRoughIntent {
            frame: RotaryFrame::resolved(&frame, seam),
            band: picked
                .intent(requested_axial, &frame, input.geometry)
                .map_err(invalid)?,
            allowance_mm: leave,
        };
        input.plan_intent(tool, intent, chain, |target| {
            if target.band.boundary.is_some() {
                return Err(invalid(
                "Rotary roughing supports full turns only and cannot follow a machining boundary."
                    .into(),
            ));
            }
            let frame = target
                .frame
                .wrap()
                .map_err(|err| invalid(err.to_string()))?;
            let level = target.band.radial_mm[0] - frame.radius();
            // Strokes along the bar unless the operation asks for rings around
            // it. Rings are not offered in the workbench until they plan in
            // seconds on every part.
            let passes = match operation.overrides().get(PASSES).and_then(Value::as_str) {
                Some(AROUND) => Passes::Around,
                _ => Passes::Along,
            };
            let pattern = RotaryLevels {
                axial: target.band.axial_mm,
                start_arc: 0.0,
                // The bar's surface.
                top_level: 0.0,
                bottom_level: level,
                stepdown,
                stepover,
                ramp_angle: RAMP_ANGLE_DEG.to_radians(),
                passes,
            };
            let job = OpInput {
                op: OpId(operation.id().to_owned()),
                tool: ToolId(tool.into()),
                chart: frame.chart(),
                region: None,
                pattern: &pattern,
                policy: &SolverAxes,
                projection: Default::default(),
                fit_located_arcs: false,
                collision_response: CollisionResponse::Fail,
                allowance: target.allowance_mm,
                depth: level,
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
            };
            let mut planned = chain(&job, rough::link_options())?;
            planned.spindle_rpm = Some(rpm);
            Ok(picked.annotate(planned))
        })
    }
}
