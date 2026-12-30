//! Plan a resolved slot in the active operation frame.

use chipwise_camcore::pattern::{Pass, Pattern, PatternCtx};
use chipwise_camcore::pipeline::{CollisionResponse, MoveFeeds, OpInput, PlanError, Projection};
use chipwise_geom::{FaceId, Point2, Point3, PointIn};
use chipwise_ops_prismatic::slot::{
    CornerLeftover, DEFAULT_RAMP_ANGLE_DEG, Slot, SlotEnd, SlotOptions, Slotting,
};
use chipwise_toolpath::{OpId, ToolId};
use serde::Deserialize;
use serde_json::{Value, json};

use super::PlanOperation;
use super::{
    NextPlanError, NextPlanInput, NextPlanner, OperationExecution, PlanChain, PlannedOperation,
    input_error,
    spec::params::{self, Param},
};
use crate::intent::{SlotIntent, SlotRegionIntent};

#[derive(Deserialize)]
struct ResolvedSlot {
    #[serde(default)]
    features: Vec<String>,
    #[serde(default)]
    faces: Vec<FaceId>,
    target_faces: Option<Vec<FaceId>>,
    a: [f64; 2],
    b: [f64; 2],
    width: f64,
    slot_guide: Option<chipwise_geom::plane2d::Contour2>,
    top_z: f64,
    rim_z: Option<f64>,
    floor_z: f64,
    bottom: Option<String>,
    ends: Option<[SlotEnd; 2]>,
    slot_mesh_reserve_mm: Option<f64>,
}

impl ResolvedSlot {
    fn floor(&self, limit: Option<f64>, explicit: bool) -> f64 {
        // Only an authored bottom can extend a through slot past its exit.
        // A calculated limit can be the lowest exit in a group of slots.
        match limit {
            Some(z) if explicit && self.bottom.as_deref() == Some("through") => z,
            Some(z) => self.floor_z.max(z),
            None => self.floor_z,
        }
    }
}

struct Slots(Vec<Slotting>);
impl Pattern for Slots {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        let mut passes = Vec::new();
        for slot in &self.0 {
            for mut pass in slot.generate(ctx)? {
                match &mut pass {
                    Pass::Chart { info, .. }
                    | Pass::Guide { info, .. }
                    | Pass::Poses { info, .. } => info.id = passes.len() as u32,
                }
                passes.push(pass);
            }
        }
        Ok(passes)
    }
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
        if let Some(reason) = input.geometry["slot_draft"].as_str() {
            return Err(invalid(reason.to_owned()));
        }
        let tool = input.require_tool("Select a flat end mill that fits the slot.")?;
        let tool_id = tool["id"]
            .as_str()
            .ok_or_else(|| invalid("The slot cutter has no catalog ID.".into()))?;
        let diameter = tool["diameter"]
            .as_f64()
            .filter(|n| n.is_finite() && *n > 0.0)
            .ok_or_else(|| invalid("The slot cutter needs a positive diameter.".into()))?;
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
        let stock_top_z = input.operation_setup["stock"]["max"][2]
            .as_f64()
            .ok_or_else(|| invalid("The setup stock has no top height.".into()))?;
        let floor_limit = optional_number(&params::FLOOR_Z)?;
        let explicit_bottom = op.overrides().contains_key(params::FLOOR_Z.key());
        let chip_clearance = parameter(op, &params::CHIP_CLEARANCE).map_or(Ok(true), |value| {
            params::CHIP_CLEARANCE
                .decode(Some(value))
                .ok_or_else(|| invalid("Slot chip clearance must be true or false.".into()))
        })?;
        let stepdown_mm = positive(&params::STEPDOWN)?;
        let stepover_mm = positive(&params::STEPOVER)?;
        let wall_allowance_mm = optional_number(&params::LEAVE_WALLS)?.unwrap_or(0.0);
        let floor_allowance_mm = optional_number(&params::LEAVE_FLOORS)?.unwrap_or(0.0);
        let ramp_angle_deg = params::ramp_angle_deg(parameter(op, &params::RAMP_ANGLE))
            .map_err(invalid)?
            .unwrap_or(DEFAULT_RAMP_ANGLE_DEG);
        let regions = input.geometry["regions"]
            .as_array()
            .map_or(std::slice::from_ref(input.geometry), Vec::as_slice);
        let mut slots = Vec::with_capacity(regions.len());
        for region in regions {
            let geometry: ResolvedSlot = serde_json::from_value(region.clone())
                .map_err(|err| invalid(format!("Select a resolved slot. {err}")))?;
            let slot = Slot {
                a: Point2::from_array(geometry.a),
                b: Point2::from_array(geometry.b),
                width: geometry.width,
                top: geometry.rim_z.unwrap_or(geometry.top_z),
                floor: geometry.floor(floor_limit, explicit_bottom),
                ends: geometry.ends.unwrap_or([SlotEnd::Round; 2]),
            };
            slots.push(SlotRegionIntent {
                slot,
                guide: geometry.slot_guide,
                features: geometry.features,
                faces: geometry.target_faces.unwrap_or(geometry.faces),
                through: geometry.bottom.as_deref() == Some("through"),
                nominal_floor_z: geometry.floor_z,
                mesh_reserve_mm: geometry.slot_mesh_reserve_mm.unwrap_or(0.),
            });
        }
        if slots.is_empty() {
            return Err(invalid("Select at least one resolved slot.".into()));
        }
        let objective = SlotIntent {
            sources: crate::intent::PlanarSources::deserialize(input.geometry)
                .map_err(|err| invalid(format!("Invalid planar source chains: {err}")))?,
            frame: input.frame.clone().map_err(invalid)?,
            stock_top_z,
            requested_floor_z: floor_limit,
            explicit_bottom,
            rough_wall_allowance_mm: input.job().prefs().finish_allowance.values().0,
            wall_allowance_mm,
            floor_allowance_mm,
            slots,
        };
        let clearance = optional_number(&params::CLEARANCE)?;
        let feed = positive(&params::FEED)?;
        let plunge = positive(&params::PLUNGE)?;
        let ramp = match optional_number(&params::RAMP)? {
            Some(_) => positive(&params::RAMP)?,
            None => plunge,
        };
        // The spindle speed is stamped at publication.
        let rpm = match op.stamp_spindle_speed(std::sync::Arc::new(|op| {
            parameter(op, &params::SPINDLE_RPM)
                .and_then(|value| params::SPINDLE_RPM.decode(Some(value)))
                .filter(|rpm| *rpm > 0.0)
        })) {
            Some(rpm) => rpm,
            None => positive(&params::SPINDLE_RPM)?,
        };
        let to_setup = crate::plan::setup_transform(input.resolved_setup).map_err(invalid)?;
        input.plan_intent(tool_id, objective, chain, |goal| {
            let options = SlotOptions {
                stepdown_mm,
                stepover_mm,
                rough_wall_allowance_mm: goal.rough_wall_allowance_mm,
                radial_allowance_mm: goal.wall_allowance_mm,
                bottom_allowance_mm: goal.floor_allowance_mm,
                extra_clearance_mm: 0.0,
                chip_clearance,
                ramp_angle_deg,
            };
            let pattern = Slots(
                goal.slots
                    .iter()
                    .map(|region| {
                        Slotting::new(region.slot, options)
                            .with_guide(region.guide.clone())
                            .with_mesh_reserve(region.mesh_reserve_mm)
                    })
                    .collect(),
            );
            let depth = goal
                .slots
                .iter()
                .map(|region| goal.cut_z(region))
                .fold(f64::INFINITY, f64::min);
            let mut links = pattern.0[0].link_options(diameter);
            if let Some(z) = clearance {
                goal.frame.raise_clearance(&mut links, z);
            }
            let chart = goal.frame.chart();
            let mut planned = chain(
                &OpInput {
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
                    depth,
                    feeds: MoveFeeds {
                        cut: feed,
                        lead: feed,
                        plunge,
                        ramp,
                        link: feed,
                        retract: feed,
                        rapid: None,
                    },
                    clearance_margin: links.clearance.safe_distance,
                    parameters: Default::default(),
                },
                links,
            )
            .map_err(|failure| super::contour::bands::link_error(failure, input.resolved_setup))?;
            planned.spindle_rpm = Some(rpm);
            let reports: Vec<_> = pattern.0.iter().filter_map(Slotting::report).collect();
            let leftovers = corner_readouts(
                reports.iter().flat_map(|report| report.leftovers.iter()),
                |at| {
                    to_setup(
                        goal.frame
                            .frame
                            .apply_point(PointIn::new(at))
                            .into_inner()
                            .to_array(),
                    )
                },
            );
            let execution = planned.execution.get_or_insert_with(|| OperationExecution {
                readouts: json!({}),
                notes: Vec::new(),
            });
            execution.readouts["slot"] = json!({
                "depthsMm": reports.iter().flat_map(|r|r.depths_mm.iter()).collect::<Vec<_>>(),
                "fullWidth": reports.iter().all(|r|r.full_width),
                "stepdownMm": options.stepdown_mm,
                "widthsMm":goal.slots.iter().map(|s|s.slot.width).collect::<Vec<_>>(),
                "wallAllowanceMm": options.radial_allowance_mm,
                "floorAllowanceMm": options.bottom_allowance_mm,
                "leftovers": leftovers,
            });
            Ok(planned)
        })
    }
}

/// One readout per corner the cutter could not reach, numbered in cut
/// order and placed in setup coordinates by `to_setup`.
fn corner_readouts<'a>(
    corners: impl Iterator<Item = &'a CornerLeftover>,
    to_setup: impl Fn(Point3) -> [f64; 3],
) -> Vec<Value> {
    corners
        .enumerate()
        .map(|(index, corner)| {
            let name = format!("Slot corner {}", index + 1);
            let xyz = to_setup(corner.at);
            let [x, y, z] = xyz;
            let radius = corner.radius_mm;
            let remaining = corner.remaining_mm;
            json!({
                "name": name, "xyz": xyz, "radiusMm": radius, "remainingMm": remaining,
                "text": format!("{name} at setup X{x:.3}, Y{y:.3}, Z{z:.3} mm leaves a {radius:.3} mm radius and {remaining:.3} mm of material at the corner."),
            })
        })
        .collect()
}

fn parameter<'a, T: ?Sized>(operation: PlanOperation<'a>, param: &Param<T>) -> Option<&'a Value> {
    operation
        .overrides()
        .get(param.key())
        .or_else(|| param.get_resolved(&operation.params()))
        .or_else(|| param.get(operation.calculated()))
        .filter(|value| !value.is_null())
}

#[cfg(test)]
mod params_tests;
