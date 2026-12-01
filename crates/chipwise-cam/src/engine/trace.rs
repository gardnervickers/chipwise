//! Authored tool-tip guide in the resolved operation chart.

use chipwise_camcore::{
    axis::Fixed,
    chart::PlaneChart,
    pipeline::{CollisionResponse, MoveFeeds, OpInput},
};
use chipwise_geom::{Point2, Polyline2};
use chipwise_ops_prismatic::trace::{Trace, TracePath, link_options};
use chipwise_toolpath::{MachineEvent, OpId, Span, SpindleDirection, ToolId};
use serde_json::Value;

use super::{NextPlanError, NextPlanInput, NextPlanner, PlanChain, PlannedOperation, environment};

pub(super) struct Planner;

impl NextPlanner for Planner {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        let operation = input.operation;
        let invalid = |message: String| super::input_error(operation, message);
        let (frame, axis) = environment::operation_frame(input.operation_setup).map_err(invalid)?;
        let tool = input
            .tool
            .and_then(|tool| tool["id"].as_str())
            .ok_or_else(|| invalid("Select a cutter for this trace".into()))?;
        let calculated = operation.calculated.as_ref().unwrap_or(&Value::Null);
        let number = |key: &str| {
            operation
                .overrides
                .get(key)
                .and_then(Value::as_f64)
                .or_else(|| operation.params[key]["value"].as_f64())
                .or_else(|| calculated[key].as_f64())
                .filter(|value| value.is_finite())
                .ok_or_else(|| invalid(format!("Trace requires a finite {key}")))
        };
        let points: Vec<[f64; 2]> = serde_json::from_value(input.geometry["points"].clone())
            .map_err(|error| invalid(format!("Trace guide points: {error}")))?;
        let guide = Polyline2::new(points.into_iter().map(Point2::from_array).collect())
            .map_err(|error| invalid(error.to_string()))?;
        let final_level = number("floor_z_mm")?;
        let feed = number("feed_mm_min")?;
        let plunge = number("plunge_mm_min")?;
        let rpm = number("spindle_rpm")?;
        if feed <= 0.0 || plunge <= 0.0 || rpm <= 0.0 {
            return Err(invalid(
                "Trace feeds and spindle speed must be positive".into(),
            ));
        }
        let pattern = Trace {
            path: TracePath::Continuous(guide),
            start_level: input.geometry["top_z"].as_f64().unwrap_or(final_level),
            final_level,
            stepdown: number("stepdown_mm")?,
            cut_feed_mm_min: feed,
        };
        let mut planned = chain(
            &OpInput {
                op: OpId(operation.id.clone()),
                tool: ToolId(tool.into()),
                chart: &PlaneChart::new(frame),
                region: None,
                pattern: &pattern,
                policy: &Fixed(axis),
                projection: Default::default(),
                fit_located_arcs: false,
                collision_response: CollisionResponse::Fail,
                allowance: 0.0,
                depth: final_level,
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
        if let Some(path) = &mut planned.path {
            path.spans.insert(
                0,
                Span::Event(MachineEvent::Spindle {
                    rpm,
                    direction: SpindleDirection::Cw,
                }),
            );
        }
        Ok(planned)
    }
}
