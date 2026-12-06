//! Resolve the app's setup-local roughing inputs for the stock-aware patterns.

use chipwise_camcore::{
    link::StockLinking,
    pattern::Pattern,
    pipeline::{CollisionResponse, MoveFeeds, OpInput, Projection},
};
use chipwise_geom::{Point3, PointIn, Region2};
use chipwise_ops_prismatic::{
    adaptive::{
        Adaptive, DEFAULT_RAMP_ANGLE, LevelFamily, PlanarFloor, PlanarLevels, RoughingParams,
        link_options,
    },
    facing::CutDirection,
    pocket::Pocket,
};
use chipwise_toolpath::{OpId, ToolId};
use serde_json::Value;

use crate::{
    Operation,
    operation_targets::{
        WORKBENCH_TARGETS,
        roughing::{extend_open_mouth, min_bore_diameter},
    },
};

use super::spec::params::{
    CLEARANCE, CONTAINMENT, CUT_DIRECTION, ENGAGEMENT, FEED, FLOOR_Z, LEAVE_FLOORS, LEAVE_WALLS,
    PLUNGE, Param, RAMP_ANGLE, SPINDLE_RPM, STEPDOWN, STEPOVER, STRATEGY, ramp_angle_deg,
};
use super::{NextPlanError, NextPlanInput, NextPlanner, PlanChain, PlannedOperation};

mod bores;

pub use bores::{PickedLevels, picked_levels};
mod keep_outs;

/// Refuse picks that did not resolve to a footprint the roughing can
/// bound itself to, so it never falls back to the whole blank.
pub fn picked_scope(input: &NextPlanInput<'_>, region: Option<&Region2>) -> Result<(), String> {
    let op = input.operation;
    if region.is_none()
        && (op.targets.as_ref().is_some_and(|targets| {
            !targets.faces.is_empty()
                || !targets.edges.is_empty()
                || !targets.features.is_empty()
                || targets.filter.is_some()
        }) || op.overrides.contains_key(WORKBENCH_TARGETS))
    {
        return Err("Selected roughing targets require a resolved floor footprint.".into());
    }
    if op
        .overrides
        .get(CONTAINMENT.key())
        .is_some_and(|value| !value.is_null())
    {
        return Err(
            "Roughing containment requires selected pocket features or floor faces.".into(),
        );
    }
    // An oriented operation's picks resolve in its own index frame.
    if region.is_some()
        && op.orientation.is_none()
        && ["rotation", "origin_model"]
            .iter()
            .any(|key| input.operation_setup[*key] != input.resolved_setup[*key])
    {
        return Err("Selected roughing floors require the setup work frame.".into());
    }
    Ok(())
}

/// The roughing planner before Adaptive Wavefront. The app no longer plans
/// with it; it is kept, with its tests, until the old kernel is removed.
#[derive(Default)]
pub(super) struct Planner {
    #[cfg(test)]
    close_stock_edges: bool,
}

impl NextPlanner for Planner {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        let op = input.operation;
        let invalid = |message: String| super::input_error(op, message);
        let tool = input.tool.ok_or_else(|| {
            invalid(
                op.calculated
                    .as_ref()
                    .and_then(|cut| cut["notes"][0].as_str())
                    .unwrap_or("Select a roughing tool or resolve the operation's cutting data.")
                    .into(),
            )
        })?;
        let tool_id = tool["id"]
            .as_str()
            .ok_or_else(|| invalid("The roughing tool has no catalog ID.".into()))?;
        let number = |param: &Param<f64>| {
            param
                .decode(parameter(op, param))
                .ok_or_else(|| invalid(format!("Roughing requires a finite {}.", param.key())))
        };
        if let Some(bore) = min_bore_diameter(input.geometry)
            && let Some(diameter) = tool["diameter"].as_f64()
            && diameter + 2.0 * number(&LEAVE_WALLS)? >= bore
        {
            return Err(invalid(format!(
                "The selected tool cannot fit the picked Ø{bore} mm bore with the programmed radial allowance. Select a smaller tool or reduce the allowance."
            )));
        }
        let floor = number(&FLOOR_Z)?;
        let feed = number(&FEED)?;
        let plunge = number(&PLUNGE)?;
        let rpm = number(&SPINDLE_RPM)?;
        if feed <= 0.0 || plunge <= 0.0 || rpm <= 0.0 {
            return Err(invalid(
                "Roughing feeds and spindle speed must be positive.".into(),
            ));
        }
        let engagement_pct = ENGAGEMENT
            .decode(parameter(op, &ENGAGEMENT))
            .filter(|pct| *pct > 0.0 && *pct <= 100.0)
            .ok_or_else(|| {
                invalid("max engagement must be greater than zero and at most 100 percent".into())
            })?;
        let cut_direction = match CUT_DIRECTION.decode(parameter(op, &CUT_DIRECTION)) {
            Some("climb") => CutDirection::Climb,
            Some("conventional") => CutDirection::Conventional,
            _ => {
                return Err(invalid(
                    "Roughing cut direction must be climb or conventional.".into(),
                ));
            }
        };
        let ramp_angle = ramp_angle_deg(parameter(op, &RAMP_ANGLE))
            .map_err(invalid)?
            .map_or(DEFAULT_RAMP_ANGLE, f64::to_radians);
        let params = RoughingParams {
            floor,
            stepdown: number(&STEPDOWN)?,
            stepover: number(&STEPOVER)?,
            radial_allowance: number(&LEAVE_WALLS)?,
            bottom_allowance: number(&LEAVE_FLOORS)?,
            // For a straight wall, radial width a is R * (1 - cos(theta)).
            // The catalog percentage is of diameter (2R).
            max_engagement: 2.0 * (engagement_pct / 100.0).sqrt().asin(),
            cut_direction,
        };
        let region: Option<Region2> = input
            .geometry
            .get("roughing_region")
            .map(|region| {
                serde_json::from_value(region.clone())
                    .map_err(|error| invalid(format!("Invalid roughing footprint: {error}")))
            })
            .transpose()?;
        picked_scope(&input, region.as_ref()).map_err(invalid)?;
        let pocket = match STRATEGY.decode(parameter(op, &STRATEGY)) {
            Some("adaptive" | "automatic") => false,
            Some("offset" | "pocket") => true,
            _ => {
                return Err(invalid(
                    "Select adaptive roughing or pocket clearing.".into(),
                ));
            }
        };
        let approach_region = if !pocket
            && input.has_prior_cuts()
            && input.geometry["generated_rest"] != true
            && input.geometry["roughing_bores"].is_null()
        {
            // With prior cuts, a selected floor can approach through its
            // open end. On the blank, keep the picked footprint so a narrow
            // pocket uses a ramp inside the material it needs to remove.
            region
                .clone()
                .map(|region| extend_open_mouth(region, input.operation_setup))
                .transpose()
                .map_err(|error| invalid(format!("Extending the open floor approach: {error}")))?
        } else {
            None
        };
        let clearing_region = approach_region.as_ref().or(region.as_ref());
        let resolved = input.frame.clone().map_err(invalid)?;
        let frame = resolved.frame;
        let chart = resolved.chart();
        let axis = resolved.policy();
        let part = input.part_mesh().map_err(invalid)?;
        // Level sections treat the part as geometry to plan around. Add the
        // setup's authored keep-outs so the clearing kernel routes around
        // them, with its own entries and links, instead of having its passes
        // clipped into pieces afterwards.
        let guarded = keep_outs::retained_geometry(
            part,
            input.resolved_setup,
            &op.id,
            resolved.axis,
            params.radial_allowance,
        )
        .map_err(invalid)?;
        let planar = PlanarLevels {
            part: guarded.as_ref().unwrap_or(part),
        };
        let picked = bores::picked_levels(
            &planar,
            input.geometry,
            &params,
            crate::fixtures::lowest_side_depth(input.operation_setup),
        )
        .map_err(invalid)?;
        let reservations = if region.is_none() {
            bores::model_bores(input.part, frame.inverse())
        } else {
            Vec::new()
        };
        let mut floor_levels: Vec<PlanarFloor> =
            if region.is_none() && !pocket && op.orientation.is_none() {
                input
                    .geometry
                    .get("flat_floor_levels")
                    .map(|floors| serde_json::from_value(floors.clone()))
                    .transpose()
                    .map_err(|error| invalid(format!("Invalid roughing floor targets: {error}")))?
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
        // Facing owns the skin over the part's top face, but it cannot reach
        // as close to a keep-out as this tool can. Clear what it leaves there
        // as rest stock over the top face, like any other shelf.
        if guarded.is_some()
            && region.is_none()
            && !pocket
            && op.orientation.is_none()
            && let Some(top) = keep_outs::top_floor(part, frame.inverse())
            && floor_levels.iter().all(|floor| floor.z < top.z)
        {
            floor_levels.push(top);
        }
        let picked_floor = approach_region.as_ref().and(region.as_ref());
        let reserved = planar.with_features(&reservations, &floor_levels, picked_floor);
        let levels: &dyn LevelFamily = match &picked {
            Some(picked) => picked,
            None => &reserved,
        };
        #[cfg(test)]
        let closed = tests::ClosedEdges(levels);
        #[cfg(test)]
        let levels: &dyn LevelFamily = if self.close_stock_edges {
            &closed
        } else {
            levels
        };
        let adaptive = Adaptive {
            params,
            levels,
            feed_mm_min: feed,
            entry_feed_mm_min: plunge,
            ramp_angle,
        };
        let pocket_pattern = Pocket {
            params,
            levels,
            feed_mm_min: feed,
            entry_feed_mm_min: plunge,
            ramp_angle,
        };
        let pattern: &dyn Pattern = if pocket { &pocket_pattern } else { &adaptive };
        let mut options = link_options();
        if let Some(clearance) = parameter(op, &CLEARANCE).filter(|v| !v.is_null()) {
            let z = clearance
                .as_f64()
                .filter(|z| z.is_finite())
                .ok_or_else(|| invalid("Roughing requires a finite clearance height.".into()))?;
            options.minimum_transfer_plane_point = Some(
                frame
                    .apply_point(PointIn::new(Point3::new(0.0, 0.0, z)))
                    .into_inner(),
            );
        }
        options.local_stock_clearance = region.is_some();
        if !floor_levels.is_empty() {
            // The prepared entries use the same incoming section as the
            // level kernel. Proving their links against that snapshot avoids
            // rebuilding stock after each batch of supplemental shelf cuts.
            options.stock_linking = StockLinking::Incoming;
        }
        let mut planned = chain(
            &OpInput {
                op: OpId(op.id.clone()),
                tool: ToolId(tool_id.into()),
                chart: &chart,
                region: clearing_region,
                pattern,
                policy: &axis,
                projection: Projection::CheckOnly,
                fit_located_arcs: false,
                collision_response: CollisionResponse::Fail,
                // The level family applies radial and axial allowances separately.
                // The shared isotropic clearance protects the as-designed part.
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
                clearance_margin: options.safe_distance + options.retract_distance,
                parameters: Default::default(),
            },
            options,
        )
        .map_err(|error| {
            keep_outs::blocked(error, input.resolved_setup, input.operation_setup, &op.id)
        })?;
        if planned.path.is_none() {
            return Err(invalid("Roughing did not produce a toolpath.".into()));
        }
        planned.spindle_rpm = Some(rpm);
        Ok(planned)
    }
}

fn parameter<'a, T: ?Sized>(operation: &'a Operation, param: &Param<T>) -> Option<&'a Value> {
    param
        .get_resolved(&operation.params)
        .or_else(|| operation.overrides.get(param.key()))
        .or_else(|| param.get(operation.calculated.as_ref()?))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod parameter_tests {
    use serde_json::json;

    use crate::{Job, OperationTargets, Planner, analyse_step, engine::NextRegistry};

    use super::{
        CUT_DIRECTION, ENGAGEMENT, FLOOR_Z, LEAVE_FLOORS, LEAVE_WALLS, SPINDLE_RPM, STEPDOWN,
        STEPOVER, parameter,
    };

    #[test]
    fn pocket_alias_preserves_programmed_cutting_parameters() {
        let part = analyse_step(include_bytes!(
            "../../../../cam/fixtures/step-units/cube-mm.step"
        ))
        .unwrap();
        let registry = NextRegistry::default();
        let mut planner = Planner::default();
        let mut job = planner
            .plan_preview_with_registry(&part, Job::default(), &registry)
            .unwrap()
            .job;
        let setup = job.setups[0].id.clone();
        let requested_numbers = [
            (&FLOOR_Z, json!(-6.0)),
            (&STEPDOWN, json!(5.0)),
            (&STEPOVER, json!(1.7)),
            (&LEAVE_WALLS, json!(0.42)),
            (&LEAVE_FLOORS, json!(0.16)),
            (&ENGAGEMENT, json!(16.0)),
        ];
        let cut_direction = json!("conventional");
        let pocket = job
            .add_operation(
                "pocket",
                &setup,
                OperationTargets::default(),
                None,
                requested_numbers
                    .iter()
                    .map(|(param, value)| (param.key().to_string(), value.clone()))
                    .chain([(CUT_DIRECTION.key().to_string(), cut_direction.clone())])
                    .collect(),
            )
            .unwrap();
        let planned = planner
            .plan_preview_with_registry(&part, job, &registry)
            .unwrap();
        let operation = planned
            .job
            .operations
            .iter()
            .find(|op| op.id == pocket)
            .unwrap();
        assert_eq!(operation.kind, "roughing");
        assert!(
            SPINDLE_RPM
                .decode(parameter(operation, &SPINDLE_RPM))
                .is_some(),
            "{:?}",
            operation.calculated
        );
        for (param, expected) in requested_numbers {
            assert_eq!(
                parameter(operation, param),
                Some(&expected),
                "{}",
                param.key()
            );
        }
        assert_eq!(parameter(operation, &CUT_DIRECTION), Some(&cut_direction));
    }
}
