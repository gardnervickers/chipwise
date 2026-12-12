//! Resolve the workbench floor operation and submit it to the job stock chain.

use chipwise_camcore::{
    pipeline::{
        CollisionResponse, FinishStockEvidence, FinishStockLimit, OpInput, PlanErrorKind,
        Projection,
    },
    select::Target,
};
use chipwise_ops_prismatic::floor::{FloorDirection, FloorFinish, FloorOptions, FloorPattern};
use chipwise_toolpath::{OpId, ToolId};
use serde_json::{Value, json};

use crate::finish_selection::flat_target_faces;

use super::PlanOperation;
use super::spec::params::{
    BOUNDARY_CLEANUP, CUT_DIRECTION, CUT_OVER_HOLES, FEED, FLOOR_ENTRY, FLOOR_SKIN, LEAVE_FLOORS,
    LEAVE_WALLS, LINKING, PASS_ANGLE, PATTERN, PLUNGE, Param, SPINDLE_RPM, STEPDOWN, STEPOVER,
};
use super::{
    NextPlanError, NextPlanInput, NextPlanner, OperationExecution, PlanChain, PlannedOperation,
    input_error,
    leads::{LeadRecord, Leads},
    next_surface::selection_for_target,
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
        let calculated = op.calculated();
        let tool =
            input.require_tool("Select a flat or bull-nose end mill for floor finishing.")?;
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
        let number = |param: &Param<f64>, default| {
            parameter(op, param).map_or(Ok(default), |value| {
                param
                    .decode(Some(value))
                    .ok_or_else(|| error(format!("{} must be a finite number.", param.key())))
            })
        };
        let positive = |param: &Param<f64>| {
            let value = number(param, 0.0)?;
            if value <= 0.0 {
                return Err(error(format!("{} must be positive.", param.key())));
            }
            Ok(value)
        };
        let allowance = |param: &Param<f64>| {
            let value = number(param, 0.0)?;
            if value < 0.0 {
                return Err(error(format!("{} must be nonnegative.", param.key())));
            }
            Ok(value)
        };
        let (feeds, rpm, timing_log) =
            super::ramp_feed::planar(op, input.machine.max_feed_mm_min, false, || {
                let feed = positive(&FEED)?;
                let plunge = positive(&PLUNGE)?;
                let rpm = positive(&SPINDLE_RPM)?;
                Ok((feed, plunge, rpm))
            })?;
        let step = positive(&STEPOVER)?;
        if let Some(cap) = crate::cutting::flat_finish_max_stepover_mm(tool)
            && step > cap
        {
            return Err(error(format!(
                "The finishing stepover must be greater than zero and at most {cap} mm for the selected cutter."
            )));
        }
        let wall = allowance(&LEAVE_WALLS)?;
        let floor = allowance(&LEAVE_FLOORS)?;
        let direction = match CUT_DIRECTION.decode(parameter(op, &CUT_DIRECTION)) {
            None | Some("climb") => FloorDirection::Climb,
            Some("conventional") => FloorDirection::Conventional,
            _ => {
                return Err(error(
                    "Floor cutting direction must be climb or conventional.".into(),
                ));
            }
        };
        let pattern = match PATTERN.decode(parameter(op, &PATTERN)) {
            Some("offset") => FloorPattern::Offset { inside_out: true },
            Some("offset-outside-in") => FloorPattern::Offset { inside_out: false },
            name @ (None | Some("parallel" | "zigzag")) => {
                let zigzag = match LINKING.decode(parameter(op, &LINKING)) {
                    None => name == Some("zigzag"),
                    Some("zigzag") => true,
                    Some("one-way" | "oneWay") => false,
                    _ => return Err(error("Floor linking must be one-way or zigzag.".into())),
                };
                FloorPattern::Parallel {
                    angle_rad: parameter(op, &PASS_ANGLE)
                        .map(|_| number(&PASS_ANGLE, 0.0).map(f64::to_radians))
                        .transpose()?,
                    zigzag,
                }
            }
            _ => {
                return Err(error(
                    "Choose parallel, zigzag or offset floor finishing.".into(),
                ));
            }
        };
        let resolved = input.frame.clone().map_err(error)?;
        let chart = resolved.chart();
        let faces = flat_target_faces(input.geometry).map_err(error)?;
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
        let boundary_cleanup = parameter(op, &BOUNDARY_CLEANUP).map_or(Ok(false), |value| {
            BOUNDARY_CLEANUP
                .decode(Some(value))
                .ok_or_else(|| error("Choose whether to include a boundary cleanup pass.".into()))
        })?;
        let cut_over_holes_mm = number(&CUT_OVER_HOLES, crate::cutting::DEFAULT_CUT_OVER_HOLES_MM)?;
        if cut_over_holes_mm < 0.0 {
            return Err(error(format!(
                "{} must be nonnegative.",
                CUT_OVER_HOLES.key()
            )));
        }
        let pattern = FloorFinish::new(FloorOptions {
            stepover_mm: step,
            wall_allowance_mm: wall,
            floor_allowance_mm: floor,
            pattern,
            boundary_cleanup,
            direction,
            detect_z,
            cut_over_holes_mm,
        });
        let nominal_skin = crate::cutting::DEFAULT_FLOOR_SKIN_MM;
        let max_depth = number(&STEPDOWN, nominal_skin)?;
        let cap = crate::cutting::FLAT_FINISH_MAX_STEPDOWN_MM;
        if max_depth <= 0.0 || max_depth > cap {
            return Err(error(format!(
                "The finishing stepdown limit must be greater than zero and at most {cap:.2} mm."
            )));
        }
        let skin = FLOOR_SKIN
            .decode(FLOOR_SKIN.get(calculated))
            .unwrap_or(nominal_skin);
        let mut links = pattern.link_options(max_depth, skin.min(max_depth));
        links.runtime.timing_log = timing_log;
        // The pattern comes in from an open side where a row starts at one.
        // Elsewhere it drops straight down beside the wall's allowance and
        // plunges through the floor skin. Asked to ramp, it ramps along the
        // row through the skin instead (#177).
        match parameter(op, &FLOOR_ENTRY).map(|value| FLOOR_ENTRY.decode(Some(value))) {
            None | Some(Some("auto")) => {}
            // The straight drop would be taken before any entry in the list.
            Some(Some("ramp")) => links.transfers.drop_beside_stock_rim = 0.0,
            Some(_) => {
                return Err(error(
                    "Choose automatic or ramp for the floor entry.".into(),
                ));
            }
        }
        // A floor pass has no lead unless one is set. A set lead comes
        // before the pass's own entry; where it does not fit, as at a row
        // that ends against a wall, the pass enters as it would without one
        // and the planning record says so. Stock may stand up to the
        // stepdown limit over the floor, so the lead is tried again on a
        // vertical arc that starts above it and comes down onto the floor.
        let leads = Leads::of(op, 0.0).map_err(error)?;
        let lead_record = (leads.lead_in.is_some() || leads.lead_out.is_some()).then(|| {
            links.leads.cutting = true;
            leads.offer(&mut links, |lead| {
                Some(lead.radius.max(lead.line_length).max(max_depth))
            })
        });
        let one_way = links.transfers.full_retract_between_pieces;
        let job = OpInput {
            op: OpId(op.id().to_owned()),
            tool: ToolId(tool_id.into()),
            chart: &chart,
            region: None,
            pattern: &pattern,
            policy: &resolved.policy(),
            projection: Projection::CheckOnlyAnalytic,
            fit_located_arcs: false,
            collision_response: CollisionResponse::Fail,
            allowance: 0.0,
            depth: detect_z.unwrap_or(0.0),
            feeds,
            clearance_margin: links.clearance.safe_distance + links.clearance.retract_distance,
            parameters: Default::default(),
        };
        let selected = job.with_selection(&selection);
        let safe = super::finish_excess::safe_limits(
            links
                .stock
                .finish
                .expect("floor finishing checks its stock"),
            tool["diameter"].as_f64().unwrap_or(0.0),
            super::finish_excess::Engagement::Floor,
        );
        let (mut planned, warning) = super::finish_excess::plan(
            links,
            safe,
            input.resolved_setup,
            |links| chain(&selected.as_input(), links),
            |error| floor_link_error(error, input.resolved_setup, one_way),
        )?;
        planned.spindle_rpm = Some(rpm);
        planned
            .record
            .leads
            .extend(lead_record.iter().flat_map(LeadRecord::outcomes));
        if planned.path.is_some() {
            planned.execution = Some(OperationExecution {
                readouts: json!({"floorFinish": {"faces": faces}}),
                notes: Vec::new(),
            });
        }
        super::finish_excess::warn(&mut planned, warning);
        Ok(planned)
    }
}

fn parameter<'a, T: ?Sized>(op: PlanOperation<'a>, param: &Param<T>) -> Option<&'a Value> {
    op.overrides()
        .get(param.key())
        .or_else(|| param.get_resolved(&op.params()))
        .or_else(|| param.get(op.calculated()))
        .filter(|value| !value.is_null())
}

fn floor_link_error(mut error: NextPlanError, setup: &Value, one_way: bool) -> NextPlanError {
    if let NextPlanError::Pipeline {
        source, message, ..
    } = &mut error
    {
        if source.kind.is_finish_stock_refusal() {
            let witness = source
                .location
                .zip(crate::plan::setup_transform(setup).ok())
                .map(|(point, transform)| {
                    let [x, y, z] = transform(point.to_array());
                    format!("at setup X{x:.2}, Y{y:.2}, Z{z:.2} mm")
                });
            *message = match (source.finish_stock, witness.as_deref()) {
                (
                    Some(FinishStockEvidence {
                        dimension: FinishStockLimit::Depth,
                        observed_mm: Some(height),
                        configured_limit_mm,
                        checked_limit_mm: checked,
                        ..
                    }),
                    Some(at),
                ) => {
                    let tolerance = checked - configured_limit_mm;
                    format!(
                        "Incoming stock stands {height:.2} mm above the floor {at}. The stock check allows {checked:.2} mm including {tolerance:.2} mm of tolerance."
                    )
                }
                (_, Some(at)) => format!("{} Check {at}.", source.message),
                (_, None) => source.message.clone(),
            };
            if source.kind == PlanErrorKind::ExcessFinishStock {
                message
                    .push_str(" Rough this area first by adding or enabling a roughing operation.");
            }
            return error;
        }
        if source.kind != PlanErrorKind::NoAdmissibleEntry {
            return error;
        }
        let Some(stock) = NextPlanError::entry_detail(source.link_refusal) else {
            return error;
        };
        let advice = if one_way {
            "One-way finishing needs a cleared entry opening or room to ramp in the cutting direction before the row."
        } else {
            "Rough an entry opening or select a cutter with room to ramp within the floor."
        };
        *message = format!(
            "The cutter has no clear approach or withdrawal at this floor.{stock} {advice}"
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
