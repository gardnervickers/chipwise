//! Resolve the app's setup-local roughing inputs for the stock-aware patterns.

use chipwise_camcore::{
    axis::Fixed,
    chart::PlaneChart,
    link::StockLinking,
    pattern::Pattern,
    pipeline::{CollisionResponse, MoveFeeds, OpInput, Projection},
};
use chipwise_geom::{Region2, Rigid, Unit3, Vec3};
use chipwise_ops_prismatic::{
    adaptive::{Adaptive, LevelFamily, PlanarFloor, PlanarLevels, RoughingParams, link_options},
    facing::CutDirection,
    pocket::Pocket,
};
use chipwise_toolpath::{CoolantMode, MachineEvent, OpId, Span, SpindleDirection, ToolId};
use serde_json::Value;

use crate::{
    Operation, operation_settings,
    operation_targets::{
        WORKBENCH_TARGETS,
        roughing::{extend_open_mouth, min_bore_diameter},
    },
};

use super::{NextPlanError, NextPlanInput, NextPlanner, PlanChain, PlannedOperation, environment};

mod bores;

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
        let number = |key: &str| {
            parameter(op, key)
                .and_then(Value::as_f64)
                .filter(|value| value.is_finite())
                .ok_or_else(|| invalid(format!("Roughing requires a finite {key}.")))
        };
        if let Some(bore) = min_bore_diameter(input.geometry)
            && let Some(diameter) = tool["diameter"].as_f64()
            && diameter + 2.0 * number("radial_allowance_mm")? >= bore
        {
            return Err(invalid(format!(
                "The selected tool cannot fit the picked Ø{bore} mm bore with the programmed radial allowance. Select a smaller tool or reduce the allowance."
            )));
        }
        let floor = number("floor_z_mm")?;
        let feed = number("feed_mm_min")?;
        let plunge = number("plunge_mm_min")?;
        let rpm = number("spindle_rpm")?;
        if feed <= 0.0 || plunge <= 0.0 || rpm <= 0.0 {
            return Err(invalid(
                "Roughing feeds and spindle speed must be positive.".into(),
            ));
        }
        let engagement_pct = operation_settings::engagement_percent(
            parameter(op, "max_engagement_pct").unwrap_or(&Value::Null),
        )
        .map_err(invalid)?;
        let cut_direction = match parameter(op, "cut_direction").and_then(Value::as_str) {
            Some("climb") => CutDirection::Climb,
            Some("conventional") => CutDirection::Conventional,
            _ => {
                return Err(invalid(
                    "Roughing cut direction must be climb or conventional.".into(),
                ));
            }
        };
        let params = RoughingParams {
            floor,
            stepdown: number("stepdown_mm")?,
            stepover: number("stepover_mm")?,
            radial_allowance: number("radial_allowance_mm")?,
            bottom_allowance: number("bottom_allowance_mm")?,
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
        if region.is_none()
            && (op.targets.as_ref().is_some_and(|targets| {
                !targets.faces.is_empty()
                    || !targets.edges.is_empty()
                    || !targets.features.is_empty()
                    || targets.filter.is_some()
            }) || op.overrides.contains_key(WORKBENCH_TARGETS))
        {
            return Err(invalid(
                "Selected roughing targets require a resolved floor footprint.".into(),
            ));
        }
        if op
            .overrides
            .get("containment")
            .is_some_and(|value| !value.is_null())
        {
            return Err(invalid(
                "Roughing containment requires selected pocket features or floor faces.".into(),
            ));
        }
        if region.is_some()
            && ["rotation", "origin_model"]
                .iter()
                .any(|key| input.operation_setup[*key] != input.resolved_setup[*key])
        {
            return Err(invalid(
                "Selected roughing floors require the setup work frame.".into(),
            ));
        }
        let pocket = match parameter(op, "strategy").and_then(Value::as_str) {
            Some("adaptive" | "automatic") => false,
            Some("offset" | "pocket") => true,
            _ => {
                return Err(invalid(
                    "Select adaptive roughing or pocket clearing.".into(),
                ));
            }
        };
        let approach_region = if !pocket
            && input.chain.stock.is_some()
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
        let setup = environment::setup_mount(input.operation_setup).map_err(invalid)?;
        let [xx, xy, xz, tx, yx, yy, yz, ty, zx, zy, zz, tz, ..] = setup.work_from_part;
        let x = Vec3::new(xx, xy, xz);
        let y = Vec3::new(yx, yy, yz);
        let z = Vec3::new(zx, zy, zz);
        let unit =
            |axis| Unit3::new(axis).ok_or_else(|| invalid("Invalid roughing setup axis.".into()));
        let origin = -(x * tx + y * ty + z * tz);
        let frame = Rigid::from_axes(origin, unit(x)?, unit(y)?, 1e-8)
            .map_err(|error| invalid(error.to_string()))?;
        let chart = PlaneChart::new(frame);
        let axis = Fixed(unit(z)?);
        let part = input.part_mesh().map_err(invalid)?;
        let planar = PlanarLevels { part };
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
        let floor_levels: Vec<PlanarFloor> =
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
        };
        let pocket_pattern = Pocket {
            params,
            levels,
            feed_mm_min: feed,
            entry_feed_mm_min: plunge,
        };
        let pattern: &dyn Pattern = if pocket { &pocket_pattern } else { &adaptive };
        let mut options = link_options();
        options.local_stock_clearance = region.is_some();
        if !floor_levels.is_empty() {
            // The prepared entries use the same incoming section as the
            // level kernel. Proving their links against that snapshot avoids
            // rebuilding stock after each batch of supplemental shelf cuts.
            options.stock_linking = StockLinking::Incoming;
        }
        if let Some(value) = parameter(op, "chip_clearance") {
            options.chip_clearance = value
                .as_bool()
                .ok_or_else(|| invalid("Roughing chip clearance must be true or false.".into()))?;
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
        )?;
        let coolant = match parameter(op, "coolant").and_then(Value::as_str) {
            Some("flood") => CoolantMode::Flood,
            Some("mist") => CoolantMode::Mist,
            Some("air") => CoolantMode::Air,
            _ => CoolantMode::Off,
        };
        let path = planned
            .path
            .as_mut()
            .ok_or_else(|| invalid("Roughing did not produce a toolpath.".into()))?;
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
        Ok(planned)
    }
}

fn parameter<'a>(operation: &'a Operation, key: &str) -> Option<&'a Value> {
    operation.params[key]
        .get("value")
        .or_else(|| operation.overrides.get(key))
        .or_else(|| operation.calculated.as_ref()?.get(key))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod parameter_tests {
    use serde_json::json;

    use crate::{Job, OperationTargets, Planner, analyse_step, engine::NextRegistry};

    use super::parameter;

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
        let requested = [
            ("floor_z_mm", json!(-6.0)),
            ("stepdown_mm", json!(5.0)),
            ("stepover_mm", json!(1.7)),
            ("radial_allowance_mm", json!(0.42)),
            ("bottom_allowance_mm", json!(0.16)),
            ("max_engagement_pct", json!(16.0)),
            ("cut_direction", json!("conventional")),
        ];
        let pocket = job
            .add_operation(
                "pocket",
                &setup,
                OperationTargets::default(),
                None,
                requested
                    .iter()
                    .map(|(key, value)| (key.to_string(), value.clone()))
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
        assert_eq!(operation.params["strategy"]["value"], "pocket");
        assert!(
            parameter(operation, "spindle_rpm").is_some_and(serde_json::Value::is_number),
            "{:?}",
            operation.calculated
        );
        for (key, expected) in requested {
            assert_eq!(parameter(operation, key), Some(&expected), "{key}");
        }
    }
}
