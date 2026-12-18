//! Adapt an authored swarf operation to the standard job chain.

use chipwise_camcore::{
    axis::SolverAxes,
    link::{EntryStyle, LeadStyle, LinkOptions},
    pipeline::{CollisionResponse, MoveFeeds, OpInput, Projection},
    select::Target,
};
use chipwise_geom::Point3;
use chipwise_ops_multiaxis::swarf::{Swarf, SwarfDirection, SwarfInput, SwarfOptions};
use chipwise_toolpath::{OpId, Span, ToolId};
use serde_json::{Value, json};

use super::spec::params::{
    CUT_DIRECTION, FEED, FLOOR_OFFSET, LEAVE_WALLS, MAX_FANNING, MAX_SEGMENT, MAX_TILT,
    NEAR_RULED_TOLERANCE, PLUNGE, Param, SPINDLE_RPM, STEPDOWN,
};
use super::{
    NextPlanError, NextPlanInput, NextPlanner, OperationExecution, PlanChain, PlannedOperation,
    input_error, next_surface::selection_for_target,
};
use crate::intent::SwarfIntent;

pub(super) struct Planner;

impl NextPlanner for Planner {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        let operation = input.operation;
        let error = |message| input_error(operation, message);
        let cut = operation.calculated();
        let cutter =
            input.require_tool("Select a swarf cutter from the effective tool catalog.")?;
        let tool = cutter["id"]
            .as_str()
            .ok_or_else(|| error("Swarf cutter has no ID".into()))?;
        let number = |param: &Param<f64>| {
            operation
                .overrides()
                .get(param.key())
                .filter(|value| !value.is_null())
                .map(|value| {
                    param
                        .decode(Some(value))
                        .ok_or_else(|| error(format!("{} must be a finite number", param.key())))
                })
                .transpose()
        };
        let positive_feed = |param: &Param<f64>| {
            number(param)?
                .or_else(|| param.decode(param.get(cut)))
                .filter(|&number| number > 0.0)
                .ok_or_else(|| error(format!("{} must be positive", param.key())))
        };
        let feed = positive_feed(&FEED)?;
        let plunge = positive_feed(&PLUNGE)?;
        let allowance =
            number(&LEAVE_WALLS)?.unwrap_or(crate::operation_settings::NO_STOCK_ALLOWANCE_MM);
        if allowance < 0.0 {
            return Err(error("Radial stock to leave must be nonnegative".into()));
        }
        let resolved = input.frame.clone().map_err(error)?;
        let z = resolved.axis;
        let geometry = input.geometry;
        let target = if let Some(faces) = geometry.get("target_faces") {
            Target::Faces(
                serde_json::from_value(faces.clone())
                    .map_err(|err| error(format!("Swarf target faces: {err}")))?,
            )
        } else {
            Target::WholePart
        };
        let source = if geometry.get("lower_guide").is_some()
            || geometry.get("upper_guide").is_some()
            || target == Target::WholePart
        {
            if geometry.get("lower_guide").is_none() || geometry.get("upper_guide").is_none() {
                return Err(error(
                    "Select a lower guide and an upper guide for the swarf wall.".into(),
                ));
            }
            let guide = |key: &str| {
                serde_json::from_value::<Vec<[f64; 3]>>(geometry[key].clone())
                    .map(|points| points.into_iter().map(Point3::from_array).collect())
                    .map_err(|err| {
                        error(format!("Swarf {key} must contain part-frame points: {err}"))
                    })
            };
            let lower = guide("lower_guide")?;
            let upper = guide("upper_guide")?;
            if let Some(value) = geometry.get("swarf_synchronization") {
                let synchronization = serde_json::from_value(value.clone())
                    .map_err(|err| error(format!("Swarf guide synchronization: {err}")))?;
                SwarfInput::PairedGuides {
                    lower,
                    upper,
                    synchronization,
                }
            } else {
                SwarfInput::Guides { lower, upper }
            }
        } else {
            SwarfInput::Faces { toward_spindle: z }
        };
        let selection = selection_for_target(&input, target)?;
        let defaults = SwarfOptions::default();
        let cut_direction = operation
            .overrides()
            .get(CUT_DIRECTION.key())
            .filter(|value| !value.is_null())
            .or_else(|| CUT_DIRECTION.get_resolved(operation.calculated_params()));
        let direction = match CUT_DIRECTION.decode(cut_direction) {
            None if cut_direction.is_none_or(Value::is_null) => SwarfDirection::Climb,
            Some("climb") => SwarfDirection::Climb,
            Some("conventional") => SwarfDirection::Conventional,
            _ => {
                return Err(error(
                    "Swarf cutting direction must be climb or conventional".into(),
                ));
            }
        };
        let options = SwarfOptions {
            axial_step_mm: number(&STEPDOWN)?,
            floor_offset_mm: number(&FLOOR_OFFSET)?.unwrap_or(defaults.floor_offset_mm),
            max_segment_mm: number(&MAX_SEGMENT)?.unwrap_or(defaults.max_segment_mm),
            max_fanning_deg_per_mm: number(&MAX_FANNING)?
                .unwrap_or(defaults.max_fanning_deg_per_mm),
            max_tilt_deg: number(&MAX_TILT)?.unwrap_or(defaults.max_tilt_deg),
            near_ruled_tolerance_mm: number(&NEAR_RULED_TOLERANCE)?
                .unwrap_or(defaults.near_ruled_tolerance_mm),
            direction,
        };
        let intent = SwarfIntent {
            frame: resolved,
            source,
            selection,
            options,
            radial_offset_mm: allowance,
        };
        let lateral_lead = LeadStyle::PerpendicularLine {
            length: cutter["diameter"].as_f64().unwrap_or(0.0).max(5.0),
        };
        let mut links = LinkOptions {
            leads: chipwise_camcore::link::LeadOptions {
                inbound: vec![lateral_lead, LeadStyle::None],
                outbound: vec![lateral_lead, LeadStyle::None],
                ..Default::default()
            },
            ..Default::default()
        };
        // An exposed flank can enter from outside the blank and clear the
        // wall laterally before lifting.
        links
            .entry
            .styles
            .sort_by_key(|style| !matches!(style, EntryStyle::FromOutsideStock { .. }));
        // Read last, so a bad setting is reported before a missing speed.
        let rpm = positive_feed(&SPINDLE_RPM)?;
        let feeds = MoveFeeds {
            cut: feed,
            lead: feed,
            plunge,
            ramp: super::ramp_feed::entry_ramp_feed(
                cut,
                None,
                plunge,
                feed,
                input.machine.max_feed_mm_min,
                3.0,
            ),
            link: feed,
            retract: feed,
            rapid: None,
        };
        input.plan_intent(tool, intent, chain, |goal| {
            let chart = goal.frame.chart();
            let pattern = Swarf::new(goal.source.clone(), goal.options);
            let job = OpInput {
                op: OpId(operation.id().to_owned()),
                tool: ToolId(tool.to_owned()),
                chart: &chart,
                region: None,
                pattern: &pattern,
                policy: &SolverAxes,
                projection: Projection::CheckOnly,
                fit_located_arcs: false,
                collision_response: CollisionResponse::Fail,
                allowance: goal.radial_offset_mm,
                depth: 0.0,
                feeds,
                clearance_margin: links.clearance.safe_distance + links.clearance.retract_distance,
                parameters: Default::default(),
            };
            let selected = job.with_selection(&goal.selection);
            let mut planned = chain(&selected.as_input(), links)?;
            planned.spindle_rpm = Some(rpm);
            let report = pattern
                .report()
                .ok_or_else(|| error("The swarf planner returned no deviation report".into()))?;
            let (overcut, undercut) = report
                .passes
                .iter()
                .fold((0.0_f64, 0.0_f64), |worst, pass| {
                    (
                        worst.0.max(pass.refined.max_overcut.mm),
                        worst.1.max(pass.refined.max_undercut.mm),
                    )
                });
            // How far the tool leans from the setup axis while it cuts, and on
            // how many faces its flank runs.
            let tilt = planned.path.as_ref().map_or(0.0, |path| {
                path.spans
                    .iter()
                    .flat_map(|span| match span {
                        Span::ConstantAxis { axis, .. } | Span::Spline { axis, .. } => vec![*axis],
                        Span::Simultaneous { samples, .. } => {
                            samples.iter().map(|sample| sample.axis).collect()
                        }
                        _ => Vec::new(),
                    })
                    .map(|axis| axis.angle_to(&goal.frame.axis).to_degrees())
                    .fold(0.0, f64::max)
            });
            let faces = report
                .passes
                .iter()
                .filter_map(|pass| pass.face)
                .collect::<std::collections::BTreeSet<_>>()
                .len();
            planned.execution = Some(OperationExecution {
                readouts: json!({
                    "swarfDeviation": report,
                    "swarfMaxTiltDeg": tilt,
                    "swarfFlankFaces": (faces > 0).then_some(faces)
                }),
                notes: vec![format!(
                    "Predicted swarf deviation is {overcut:.4} mm overcut and {undercut:.4} mm undercut."
                )],
            });
            Ok(planned)
        })
    }
}

#[cfg(test)]
mod params_tests;
