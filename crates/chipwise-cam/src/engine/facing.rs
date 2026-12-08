//! Facing inputs in the authored setup frame and canonical spindle control.

use chipwise_camcore::{
    link::EntryStyle,
    pattern::LineDirection,
    pipeline::{CollisionResponse, MoveFeeds, OpInput},
};
use chipwise_geom::{Point3, PointIn};
use chipwise_ops_prismatic::facing::{
    CutDirection, Facing, FacingParams, KEEP_OUTS_COVER, link_options,
};
use chipwise_toolpath::{OpId, ToolId};
use serde::Deserialize;
use serde_json::Value;

use super::spec::params::{
    CUT_DIRECTION, FACE_OVERLAP, FACE_RUN_PAST, FACE_SKIM, FACE_SKIM_FEED, FEED, FLOOR_Z, LINKING,
    PASS_ANGLE, PATTERN, PLUNGE, Param, SPINDLE_RPM, STEPDOWN, STEPOVER,
};
use super::{NextPlanError, NextPlanInput, NextPlanner, PlanChain, PlannedOperation};
use crate::Operation;

const CLEARANCE_MARGIN: f64 = 2.0;

pub(super) struct Planner;

impl NextPlanner for Planner {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        let op = input.operation;
        let invalid = |message: String| super::input_error(op, message);
        let resolved = input.frame.clone().map_err(invalid)?;
        let chart = resolved.chart();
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
        let number = |param: &Param<f64>| {
            param
                .decode(parameter(op, param))
                .ok_or_else(|| invalid(format!("Facing requires a finite {}.", param.key())))
        };
        let feed = number(&FEED)?;
        let plunge = number(&PLUNGE)?;
        let rpm = number(&SPINDLE_RPM)?;
        if feed <= 0.0 || plunge <= 0.0 || rpm <= 0.0 {
            return Err(invalid(
                "Facing feeds and spindle speed must be positive.".into(),
            ));
        }
        let floor = FLOOR_Z
            .decode(FLOOR_Z.get_resolved(&op.params))
            .map_or_else(|| number(&FLOOR_Z), Ok)?;
        let pattern_direction = match PATTERN.decode(parameter(op, &PATTERN)) {
            Some("zigzag") => LineDirection::Zigzag,
            Some("parallel" | "one-way") => LineDirection::OneWay,
            _ => return Err(invalid("Facing pattern must be zigzag or one-way.".into())),
        };
        let direction = match parameter(op, &LINKING) {
            None => pattern_direction,
            value => match LINKING.decode(value) {
                Some("zigzag") => LineDirection::Zigzag,
                Some("one-way" | "oneWay") => LineDirection::OneWay,
                _ => return Err(invalid("Facing linking must be zigzag or one-way.".into())),
            },
        };
        let cut_direction = match CUT_DIRECTION.decode(parameter(op, &CUT_DIRECTION)) {
            Some("climb") => CutDirection::Climb,
            Some("conventional") => CutDirection::Conventional,
            _ => {
                return Err(invalid(
                    "Facing cut direction must be climb or conventional.".into(),
                ));
            }
        };
        // Absent extensions and skim keep the planner's own choices.
        let optional =
            |param: &Param<f64>, check: fn(f64) -> bool, rule: &str| match parameter(op, param)
                .filter(|value| !value.is_null())
            {
                None => Ok(None),
                Some(value) => param
                    .decode(Some(value))
                    .filter(|value| check(*value))
                    .map(Some)
                    .ok_or_else(|| invalid(format!("Facing {} must be {rule}.", param.key()))),
            };
        let non_negative = |value: f64| value >= 0.0;
        let stepdown = number(&STEPDOWN)?;
        let finish_depth =
            optional(&FACE_SKIM, non_negative, "zero or more")?.filter(|depth| *depth > 0.0);
        if finish_depth.is_some_and(|depth| depth > stepdown) {
            return Err(invalid(
                "The final skim must be no deeper than the stepdown.".into(),
            ));
        }
        let finish_feed_mm_min = optional(&FACE_SKIM_FEED, |feed| feed > 0.0, "positive")?
            .filter(|_| finish_depth.is_some());
        let params = FacingParams {
            floor,
            stepdown,
            stepover: number(&STEPOVER)?,
            angle: number(&PASS_ANGLE)?.to_radians(),
            direction,
            cut_direction,
            overhang: optional(&FACE_OVERLAP, non_negative, "zero or more")?
                .unwrap_or(diameter * 0.1),
            // Measured from the cutter's edge as it leaves the stock.
            lead_off: optional(&FACE_RUN_PAST, non_negative, "zero or more")?
                .map_or(diameter * 0.1, |past| diameter / 2.0 + past),
            finish_depth,
            finish_feed_mm_min,
        };
        let part = input.part_mesh().map_err(invalid)?;
        let assembly = input.assembly(tool_id).map_err(invalid)?;
        let resolved_keep_outs =
            super::environment::keep_out_meshes(input.resolved_setup, &op.id).map_err(invalid)?;
        let keep_outs: Vec<_> = resolved_keep_outs
            .iter()
            .map(|keep_out| keep_out.mesh.clone())
            .collect();
        // A picked face stands off higher part material around it.
        let stand_off: Vec<Point3> = input.geometry["stand_off_points"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|point| serde_json::from_value::<[f64; 3]>(point.clone()).ok())
            .map(Point3::from)
            .collect();
        let pattern = Facing {
            params,
            feed_mm_min: feed,
            part,
            blank: None,
            keep_outs: &keep_outs,
            assembly: Some(&assembly),
            stand_off: &stand_off,
        };
        let mut links = link_options(direction);
        let bounded = input.geometry.get("area_region").is_some();
        if bounded {
            // A row trimmed to the picked face can start inside the blank.
            // Prefer a level run in from outside the stock along the row,
            // which may need to cross the whole blank.
            let stock = crate::Bounds::deserialize(&input.operation_setup["stock"])
                .map_err(|error| invalid(format!("Facing stock bounds: {error}")))?;
            let span =
                chipwise_trig::hypot(stock.max[0] - stock.min[0], stock.max[1] - stock.min[1]);
            links.entry.push(EntryStyle::FromOutsideStock {
                max_distance: span + diameter,
            });
        }
        if bounded && tool["type"] == "end_mill" {
            // Otherwise descend along that same row so the cutter remains
            // within the selected footprint.
            links.entry.push(EntryStyle::RampFollowingPass {
                ramp_angle: 3.0_f64.to_radians(),
            });
        }
        if input.resolved_setup["automatic_flip"].is_object()
            && input
                .chain
                .stock
                .is_some_and(|stock| stock.distance_source().is_err())
        {
            // Keep using the carried stock for clearance when its full
            // boundary cannot be materialized.
            links.local_stock_clearance = true;
        }
        let job = OpInput {
            op: OpId(op.id.clone()),
            tool: ToolId(tool_id.into()),
            chart: &chart,
            region: None,
            pattern: &pattern,
            policy: &resolved.policy(),
            projection: Default::default(),
            fit_located_arcs: false,
            collision_response: CollisionResponse::Fail,
            allowance: 0.0,
            depth: floor,
            feeds: MoveFeeds {
                cut: feed,
                lead: feed,
                plunge,
                ramp: super::ramp_feed::entry_ramp_feed(
                    op.calculated.as_ref().unwrap_or(&serde_json::Value::Null),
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
            clearance_margin: CLEARANCE_MARGIN,
            parameters: Default::default(),
        };
        let planned = if bounded {
            let selection = super::next_surface::selection_for_target(
                &input,
                chipwise_camcore::select::Target::WholePart,
            )?;
            chain(&job.with_selection(&selection).as_input(), links)
        } else {
            chain(&job, links)
        };
        let names = || {
            resolved_keep_outs
                .iter()
                .map(|keep_out| keep_out.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        };
        let mut planned = planned.map_err(|mut error| {
            if let NextPlanError::Pipeline {
                source, message, ..
            } = &mut error
                && source.message == KEEP_OUTS_COVER
            {
                source.message = format!("Keep-outs {} cover the whole facing region.", names());
                *message = source.to_string();
            }
            error
        })?;
        // Rows stop short of each keep-out the cutter could reach. Report the
        // material left there, as a clipped pass would.
        let reach = assembly
            .bounding_cylinders()
            .iter()
            .map(|band| band.r_max)
            .fold(0.0, f64::max);
        let stock = crate::Bounds::deserialize(&input.operation_setup["stock"])
            .map_err(|error| invalid(format!("Facing stock bounds: {error}")))?;
        let to_chart = resolved.frame.inverse();
        for keep_out in &resolved_keep_outs {
            let mut low = Point3::splat(f64::INFINITY);
            let mut high = Point3::splat(f64::NEG_INFINITY);
            for &vertex in keep_out.mesh.vertices() {
                let local = to_chart.apply_point(PointIn::new(vertex)).into_inner();
                low = low.min(local);
                high = high.max(local);
            }
            let near = (0..2).all(|i| {
                low[i] - reach <= stock.max[i] + params.overhang
                    && high[i] + reach >= stock.min[i] - params.overhang
            });
            if near && high.z > floor && !planned.fixture_leftovers.contains(&keep_out.name) {
                planned.fixture_leftovers.push(keep_out.name.clone());
            }
        }
        planned.spindle_rpm = Some(rpm);
        Ok(planned)
    }
}

fn parameter<'a, T: ?Sized>(operation: &'a Operation, param: &Param<T>) -> Option<&'a Value> {
    operation
        .overrides
        .get(param.key())
        .or_else(|| param.get_resolved(&operation.params))
        .or_else(|| param.get(operation.calculated.as_ref()?))
}

#[cfg(test)]
mod tests;
