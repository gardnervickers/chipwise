//! Roughing in levels around the rotary axis that carries the part.

use chipwise_camcore::{
    axis::ChartNormal,
    link::LinkOptions,
    pattern::LineDirection,
    pipeline::{CollisionResponse, MoveFeeds, OpInput},
};
use chipwise_geom::{Unit3, Vec3};
use chipwise_ops_rotary::{
    finish::{self, FinishStyle, RotaryFinish, RotaryRough, Stepover},
    wrapped::WrapFrame,
};
use chipwise_toolpath::{OpId, ToolId};
use serde_json::Value;

use super::rotary_finish::PickedBand;
use super::spec::params::{FEED, LEAVE, PLUNGE, Param, SPINDLE_RPM, STEPDOWN, STEPOVER};
use super::{NextPlanError, NextPlanInput, NextPlanner, PlanChain, PlannedOperation, environment};

/// Angular tolerance for holding the tool radial, in radians.
const REACH_TOLERANCE_RAD: f64 = 1e-6;
/// Guides start this far inside the lowest point of the picked faces, in
/// millimetres, so the cutter is always dropped onto the surface.
const GUIDE_CLEARANCE_MM: f64 = 0.5;

pub(super) struct Planner;

impl NextPlanner for Planner {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        let operation = input.operation;
        let invalid = |message: String| super::input_error(operation, message);
        let tool = input
            .tool
            .and_then(|tool| tool["id"].as_str())
            .ok_or_else(|| invalid("Select a cutter for this rotary rough".into()))?;
        let calculated = operation.calculated.as_ref().unwrap_or(&Value::Null);
        let number = |param: &Param<f64>| {
            param.first_number([
                operation.overrides.get(param.key()),
                param.get_resolved(&operation.params),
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
        let machine = crate::catalogs::job_machine_model(input.job).map_err(invalid)?;
        let mount = environment::setup_mount(input.resolved_setup).map_err(invalid)?;
        // Arc zero faces the spindle at the setup's home orientation.
        let [x, y, z] = [8, 9, 10].map(|i| mount.work_from_part[i]);
        let seam = Unit3::new(Vec3::new(x, y, z))
            .ok_or_else(|| invalid("The setup has no spindle direction".into()))?;
        // Roughing turns whole turns; the picks set its band and depth.
        let picked = PickedBand::measure(&input, &machine, &mount, seam, "the rough")?;
        let (axial, radial) = (picked.axial, picked.radial);
        let stock = input.stock.bar(input.part.bbox).map_err(invalid)?;
        let envelope = stock.map_or(radial[1], |bar| bar.radius.max(radial[1]));
        let frame = WrapFrame::about_part_rotary(&machine, &mount, envelope, seam)
            .map_err(|error| invalid(error.to_string()))?;
        let (selection, arc) =
            super::rotary_finish::selection(&frame, input.geometry, &picked.faces)
                .map_err(invalid)?;
        frame
            .check_reachable(&machine, &mount, arc.clone(), REACH_TOLERANCE_RAD)
            .map_err(|error| invalid(error.to_string()))?;
        let level = radial[0] - envelope - GUIDE_CLEARANCE_MM;
        if envelope + level <= 0.0 {
            return Err(invalid(
                "The picked faces reach the rotary axis; rough them at an index instead".into(),
            ));
        }
        let pattern = RotaryRough {
            finish: RotaryFinish {
                style: FinishStyle::Rings,
                axial,
                start_arc: *arc.start(),
                sweep: None,
                level,
                envelope_radius: envelope,
                stepover: Stepover::Distance(stepover),
                direction: LineDirection::Zigzag,
            },
            // The bar's surface.
            top_level: 0.0,
            stepdown,
        };
        let job = OpInput {
            op: OpId(operation.id.clone()),
            tool: ToolId(tool.into()),
            chart: frame.chart(),
            region: None,
            pattern: &pattern,
            policy: &ChartNormal,
            projection: Default::default(),
            fit_located_arcs: false,
            collision_response: CollisionResponse::Fail,
            allowance: leave,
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
        let mut planned = chain(
            &job.with_selection(&selection).as_input(),
            LinkOptions {
                // The rings ride up onto the part where it stands above a
                // level; the tool stays down across those changes.
                join_contact_transitions: true,
                ..finish::link_options()
            },
        )?;
        planned.spindle_rpm = Some(rpm);
        Ok(picked.annotate(planned))
    }
}
