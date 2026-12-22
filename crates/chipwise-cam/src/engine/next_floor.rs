//! Resolve the workbench floor operation and submit it to the job stock chain.

use chipwise_camcore::{
    pipeline::{
        CollisionResponse, FinishStockEvidence, FinishStockLimit, OpInput, PlanErrorKind,
        Projection,
    },
    select::{Avoid, AvoidGeometry, Target},
};
use chipwise_ops_prismatic::floor::{
    FloorDirection, FloorFinish, FloorGroupAllowance, FloorOpeningMode, FloorOptions, FloorPattern,
    FloorResolution,
};
use chipwise_toolpath::{OpId, ToolId};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::finish_selection::flat_target_faces;
use crate::intent::FloorIntent;
use crate::operation_settings::PlanarPattern;

use super::PlanOperation;
use super::spec::params::{
    BOUNDARY_CLEANUP, CUT_DIRECTION, CUT_OVER_HOLES, FEED, FLOOR_ENTRY, FLOOR_OPENINGS, FLOOR_SKIN,
    LEAVE_FLOORS, LEAVE_WALLS, PASS_ANGLE, PLUNGE, Param, SPINDLE_RPM, STEPDOWN, STEPOVER,
};
use super::{
    NextPlanError, NextPlanInput, NextPlanner, OperationExecution, PlanChain, PlannedOperation,
    input_error,
    leads::{LeadRecord, Leads},
    next_surface::selection_for_target,
};

pub(super) struct Planner;

impl NextPlanner for Planner {
    fn supports_group_overrides(&self) -> bool {
        true
    }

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
        let direction = match parameter(op, &CUT_DIRECTION).map(Value::as_str) {
            None | Some(Some("climb")) => FloorDirection::Climb,
            Some(Some("conventional")) => FloorDirection::Conventional,
            _ => {
                return Err(error(
                    "Floor cutting direction must be climb or conventional.".into(),
                ));
            }
        };
        let traversal = super::planar_pattern(op, true, PlanarPattern::OneWay)?;
        let pattern = match traversal {
            PlanarPattern::Offset { inside_out } => {
                traversal
                    .floor_angle(PASS_ANGLE.get(op.overrides()))
                    .map_err(|message| error(message.into()))?;
                FloorPattern::Offset { inside_out }
            }
            PlanarPattern::OneWay | PlanarPattern::Alternating => FloorPattern::Parallel {
                angle_rad: traversal
                    .floor_angle(parameter(op, &PASS_ANGLE))
                    .map_err(|message| error(message.into()))?
                    .map(f64::to_radians),
                zigzag: traversal == PlanarPattern::Alternating,
            },
        };
        let resolved = input.frame.clone().map_err(error)?;
        let faces = flat_target_faces(input.geometry).map_err(error)?;
        // Detection by height is only a fallback for operations without picks.
        // An explicitly empty selection cannot expand to the whole flat.
        let has_selection = input.geometry.get("regions").is_some()
            || input.geometry.get("target_faces").is_some()
            || input.geometry.get("faces").is_some();
        if faces.is_empty() && has_selection {
            return Err(error("Select at least one horizontal floor face.".into()));
        }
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
        let diameter = tool["diameter"].as_f64().unwrap_or(0.0);
        let opening_width = || {
            let width = number(&CUT_OVER_HOLES, diameter)?;
            if width < 0.0 {
                return Err(error(format!(
                    "{} must be nonnegative.",
                    CUT_OVER_HOLES.key()
                )));
            }
            Ok(width)
        };
        let opening_mode = match parameter(op, &FLOOR_OPENINGS).map(Value::as_str) {
            None | Some(Some("overhang")) => FloorOpeningMode::Overhang,
            Some(Some("keep")) => FloorOpeningMode::Keep,
            Some(Some("over")) => FloorOpeningMode::Over {
                max_width_mm: opening_width()?,
            },
            Some(Some("overAndInto")) => FloorOpeningMode::OverAndInto {
                max_width_mm: opening_width()?,
            },
            _ => return Err(error("Choose how to machine floor openings.".into())),
        };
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
            .unwrap_or(nominal_skin)
            .min(max_depth);
        let ramp = match parameter(op, &FLOOR_ENTRY).map(|value| FLOOR_ENTRY.decode(Some(value))) {
            None | Some(Some("auto")) => false,
            Some(Some("ramp")) => true,
            Some(_) => {
                return Err(error(
                    "Choose automatic or ramp for the floor entry.".into(),
                ));
            }
        };
        let clearance = super::heights::clearance(op).map_err(error)?;
        let leads = Leads::of(op, 0.0).map_err(error)?;
        // Bind triangles to the chain's mesh, including any surface hints
        // present for other operations in this job.
        let env = input.planning_geometry().map_err(error)?;
        let authored =
            crate::feature_groups::resolve(op.kind(), input.geometry, op.group_overrides())
                .map_err(error)?;
        let groups = authored
            .iter()
            .map(|(faces, allowances)| {
                Ok(FloorGroupAllowance {
                    faces: faces.iter().copied().collect(),
                    floor_allowance_mm: allowances.floor_total(floor).map_err(error)?,
                    opening_width_mm: allowances.opening_width_mm,
                })
            })
            .collect::<Result<Vec<_>, NextPlanError>>()?;
        let op_id = OpId(op.id().into());
        let mut widths =
            crate::region::planar::Widths::new(input.part, resolved, input.cancellation());
        let resolve_floors = |target: &Target,
                              widths: &mut crate::region::planar::Widths<'_>|
         -> Result<_, NextPlanError> {
            let floors = FloorResolution::resolve(
                &env.part,
                resolved.frame,
                env.tolerance.total(),
                target,
                detect_z,
                floor,
                &op_id,
                input.cancellation(),
            )?
            .with_groups(&groups, &op_id)?;
            floors
                .with_opening_limits(
                    opening_mode,
                    selection.height,
                    &env.tolerance,
                    &op_id,
                    input.cancellation(),
                    |plane, hole, maximum| widths.accepts(plane, hole, maximum),
                )
                .map_err(Into::into)
        };
        let floors = resolve_floors(&selection.target, &mut widths)?;
        let opening_floor_faces =
            if let FloorOpeningMode::OverAndInto { max_width_mm } = opening_mode {
                floors.opening_floor_faces(
                    max_width_mm,
                    selection.height,
                    &env.tolerance,
                    &op_id,
                    input.cancellation(),
                    |face, z| widths.lower(face, z),
                )?
            } else {
                Default::default()
            };
        let floors = if opening_floor_faces.is_empty() {
            floors
        } else {
            let Target::Faces(target) = &mut selection.target else {
                unreachable!("only selected flat faces can supply an opening")
            };
            target.extend(opening_floor_faces.iter().copied());
            target.sort_unstable();
            resolve_floors(&selection.target, &mut widths)?
        };
        if !authored.is_empty() {
            let planes = floors.planes();
            for faces in authored.keys() {
                let plane = planes
                    .iter()
                    .find(|plane| faces.iter().all(|face| plane.faces.contains(face)))
                    .ok_or_else(|| {
                        error("A saved finish group did not resolve to a selected floor.".into())
                    })?;
                if selection
                    .height
                    .is_some_and(|(lo, hi)| !(lo..=hi).contains(&plane.cut_z))
                {
                    return Err(error(
                        "A finish group lies outside the operation's tip height limits.".into(),
                    ));
                }
            }
            if planes
                .iter()
                .any(|plane| plane.floor_allowance_mm.is_some())
            {
                for plane in planes.iter() {
                    let allowance = plane.floor_allowance_mm.unwrap_or(floor);
                    if allowance > 0.0 {
                        selection.avoid.push(Avoid {
                            name: "Stock retained on a finish group".into(),
                            geometry: AvoidGeometry::RetainedFlat {
                                faces: plane.faces.iter().copied().collect(),
                                axis: resolved.axis,
                                allowance_mm: allowance,
                            },
                            clearance: 0.0,
                        });
                    }
                }
            }
        }
        let objective = FloorIntent {
            sources: crate::intent::PlanarSources::deserialize(input.geometry)
                .map_err(|err| error(format!("Invalid planar source chains: {err}")))?,
            frame: resolved,
            selection,
            detect_z,
            planes: floors.planes(),
            incoming_skin_mm: skin,
            wall_allowance_mm: wall,
            floor_allowance_mm: floor,
            boundary_cleanup,
            direction,
            opening_mode,
            opening_floor_faces: opening_floor_faces.into_iter().collect(),
            opening_widths: widths.decisions,
        };
        input.plan_intent(tool_id, objective, chain, |goal| {
            let chart = goal.frame.chart();
            let mut pattern = FloorFinish::new(FloorOptions {
                stepover_mm: step,
                wall_allowance_mm: goal.wall_allowance_mm,
                floor_allowance_mm: goal.floor_allowance_mm,
                pattern,
                boundary_cleanup: goal.boundary_cleanup,
                direction: goal.direction,
                detect_z: goal.detect_z,
                opening_mode: goal.opening_mode,
            })
            .with_planes(&floors, &goal.planes);
            if ramp {
                pattern = pattern.with_ramp_entry(goal.incoming_skin_mm);
            }
            let mut links = pattern.link_options(max_depth, goal.incoming_skin_mm);
            if let Some(z) = clearance {
                goal.frame.raise_clearance(&mut links, z);
            }
            links.runtime.timing_log = timing_log;
            // A floor pass has no lead unless one is set. A set lead comes
            // before the pass's own entry; where it does not fit, as at a row
            // that ends against a wall, the pass enters as it would without one
            // and the planning record says so. Stock may stand up to the
            // stepdown limit over the floor, so the lead is tried again on a
            // vertical arc that starts above it and comes down onto the floor.
            let lead_record = (leads.lead_in.is_some() || leads.lead_out.is_some()).then(|| {
                links.leads.cutting = true;
                leads.offer(&mut links, |lead| {
                    Some(lead.radius.max(lead.line_length).max(max_depth))
                })
            });
            let one_way = matches!(traversal, PlanarPattern::OneWay);
            let job = OpInput {
                op: OpId(op.id().to_owned()),
                tool: ToolId(tool_id.into()),
                chart: &chart,
                region: None,
                pattern: &pattern,
                policy: &goal.frame.policy(),
                projection: Projection::CheckOnlyAnalytic,
                fit_located_arcs: false,
                collision_response: CollisionResponse::Fail,
                allowance: 0.0,
                depth: goal.detect_z.unwrap_or(0.0),
                feeds,
                clearance_margin: links.clearance.safe_distance + links.clearance.retract_distance,
                parameters: Default::default(),
            };
            let selected = job.with_selection(&goal.selection);
            let safe = super::finish_excess::safe_limits(
                links
                    .stock
                    .finish
                    .expect("floor finishing checks its stock"),
                diameter,
                super::finish_excess::Engagement::Floor,
            );
            let (mut planned, warning) = super::finish_excess::plan(
                links,
                safe,
                input.resolved_setup,
                |links, _| chain(&selected.as_input(), links),
                |error| {
                    let prep = FloorPreparation::for_goal(goal, input.operation_setup);
                    floor_link_error(error, input.resolved_setup, one_way, prep)
                },
            )?;
            planned.spindle_rpm = Some(rpm);
            planned
                .record
                .leads
                .extend(lead_record.iter().flat_map(LeadRecord::outcomes));
            if planned.path.is_some() {
                let faces = match &goal.selection.target {
                    Target::WholePart => &[][..],
                    Target::Faces(faces) => faces.as_slice(),
                };
                planned.execution = Some(OperationExecution {
                    readouts: json!({"floorFinish": {"faces": faces}}),
                    notes: Vec::new(),
                });
            }
            super::finish_excess::warn(&mut planned, warning);
            Ok(planned)
        })
    }
}

fn parameter<'a, T: ?Sized>(op: PlanOperation<'a>, param: &Param<T>) -> Option<&'a Value> {
    op.overrides()
        .get(param.key())
        .or_else(|| param.get_resolved(&op.params()))
        .or_else(|| param.get(op.calculated()))
        .filter(|value| !value.is_null())
}

struct FloorPreparation {
    skin_mm: f64,
    at_model_top: bool,
}

impl FloorPreparation {
    fn for_goal(goal: &FloorIntent, operation_setup: &Value) -> Self {
        // Compare modeled levels at plan precision in the operation chart.
        // The reported location uses the parent setup, which can have a different tool axis.
        let top = operation_setup["part_bounds"]["max"][2]
            .as_f64()
            .map(crate::plan::r);
        let at_model_top = top.is_some_and(|top| {
            !goal.planes.is_empty()
                && goal
                    .planes
                    .iter()
                    .all(|p| crate::plan::r(p.nominal_floor_z) == top)
        });
        Self {
            skin_mm: goal.incoming_skin_mm,
            at_model_top,
        }
    }
}

fn floor_link_error(
    mut error: NextPlanError,
    setup: &Value,
    one_way: bool,
    prep: FloorPreparation,
) -> NextPlanError {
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
            if source.kind == PlanErrorKind::ExcessFinishStock
                && let Some(FinishStockEvidence {
                    dimension: FinishStockLimit::Depth,
                    observed_mm: Some(height),
                    configured_limit_mm,
                    checked_limit_mm: checked,
                    ..
                }) = source.finish_stock
            {
                // A group or operation allowance may already lift the cut above the model.
                let tolerance = checked - configured_limit_mm;
                let at = witness.map_or_else(String::new, |at| format!(" {at}"));
                *message = format!(
                    "Incoming stock stands {height:.2} mm above the floor{at}. The stock check allows {checked:.2} mm including {tolerance:.2} mm of tolerance. Rough this area first with Adaptive Roughing in the same orientation. Aim to leave {} mm above the programmed cut.",
                    prep.skin_mm
                );
                if prep.at_model_top {
                    message.push_str(" At open edges, clear the stock under the cutter overhang.");
                }
            } else {
                *message = match witness {
                    Some(at) => format!("{} Check {at}.", source.message),
                    None => source.message.clone(),
                };
                message.push_str(super::finish_excess::stock_advice(source, setup));
            }
            return error;
        }
        if source.kind != PlanErrorKind::NoAdmissibleEntry {
            return error;
        }
        let Some((stock, known_blocker)) = NextPlanError::entry_detail(source.link_refusal) else {
            return error;
        };
        *message = format!("The cutter has no clear approach or withdrawal at this floor.{stock}");
        if !known_blocker {
            message.push_str(if one_way {
                " Clear an entry opening or leave room for the approach along the row or inside the selected floor."
            } else {
                " Rough an entry opening or select a cutter with room to ramp within the floor."
            });
        }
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
