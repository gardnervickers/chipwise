//! Map setup-local finishing parameters onto the shared strategy chain.

use chipwise_camcore::{
    axis::Fixed,
    chart::PlaneChart,
    link::{EntryStyle, LinkOptions, OrderingMode},
    pattern::Pattern,
    pipeline::{CollisionResponse, MoveFeeds, OpInput, Projection},
};
use chipwise_geom::{Aabb2, Aabb3, Bvh, Point3, PointIn, Rigid, Unit3};
use chipwise_ops_surface::{
    parallel::{CuttingDirection, ParallelFinish, SlopeRange},
    waterline::Waterline,
};
use chipwise_toolpath::{OpId, ToolId};
use serde_json::Value;

use crate::{operation_targets::WORKBENCH_TARGETS, plan::setup_coordinates};

use super::{
    NextPlanError, NextPlanInput, NextPlanner, PlanChain, PlannedOperation, environment::part_mesh,
    input_error,
};

pub(super) struct FinishingPlanner;

impl NextPlanner for FinishingPlanner {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        let operation = input.operation;
        let geometry = input.geometry;
        let error = |message: String| input_error(operation, message);
        let cut = operation.calculated.as_ref().unwrap_or(&Value::Null);
        let tool = input
            .tool
            .and_then(|tool| tool["id"].as_str())
            .ok_or_else(|| error("No compatible finishing tool was resolved".into()))?;

        // TODO(WP-14d): Apply authored face and containment selections in the
        // shared pipeline, with the full part still available for protection.
        if operation.targets.as_ref().is_some_and(|targets| {
            !targets.faces.is_empty()
                || !targets.edges.is_empty()
                || !targets.features.is_empty()
                || targets.filter.is_some()
        }) || operation.overrides.contains_key(WORKBENCH_TARGETS)
            || operation
                .overrides
                .get("containment")
                .is_some_and(|value| !value.is_null())
        {
            return Err(error(
                "3D finishing currently requires the whole setup surface".into(),
            ));
        }

        let waterline = match cut["operation_kind"].as_str() {
            Some("parallel") => false,
            Some("waterline") => true,
            _ => return Err(error("Select parallel or waterline finishing".into())),
        };
        let wanted = |key: &str| {
            operation
                .overrides
                .get(key)
                .map(|value| {
                    value
                        .as_f64()
                        .ok_or_else(|| error(format!("{key} must be a number")))
                })
                .transpose()
        };
        let positive = |key: &str| {
            wanted(key)?
                .or_else(|| cut[key].as_f64())
                .filter(|&value| value.is_finite() && value > 0.0)
                .ok_or_else(|| error(format!("{key} must be positive")))
        };
        let feed = positive("feed_mm_min")?;
        let plunge = positive("plunge_mm_min")?;
        let allowance = wanted("stock_to_leave_mm")?
            .or_else(|| geometry["stock_to_leave_mm"].as_f64())
            .unwrap_or(0.0);
        let slope = slope_range(&input)?;

        let mut setup = input.setup.clone();
        setup.origin = input.job.origin.unwrap_or(setup.origin);
        let setup = setup_coordinates(input.part.bbox, input.stock, &setup).map_err(error)?;
        let axes = setup
            .rotation
            .map(|row| Unit3::new(Point3::from_array(row)));
        let [Some(x), Some(y), Some(z)] = axes else {
            return Err(error("Invalid setup tool frame".into()));
        };
        let frame = Rigid::from_axes(Point3::from_array(setup.origin_model), x, y, 1e-9)
            .map_err(|err| error(err.to_string()))?;
        let bounds = bounds_in_chart(input.part.bbox, frame);
        let chart = PlaneChart::new(frame)
            .with_domain(Aabb2 {
                min: bounds.min.truncate(),
                max: bounds.max.truncate(),
            })
            .map_err(|err| error(err.to_string()))?;
        let axis = Fixed(z);
        let depth = cut["params"]["floor_z_mm"]["value"]
            .as_f64()
            .or(wanted("floor_z_mm")?)
            .or_else(|| geometry["floor_z"].as_f64())
            .or_else(|| geometry["bottom_z"].as_f64())
            .unwrap_or(bounds.min.z);
        let feeds = MoveFeeds {
            cut: feed,
            lead: feed,
            plunge,
            ramp: plunge,
            link: feed,
            retract: feed,
            rapid: None,
        };
        let submit = |pattern: &dyn Pattern, options: LinkOptions| {
            chain(
                &OpInput {
                    op: OpId(operation.id.clone()),
                    tool: ToolId(tool.into()),
                    chart: &chart,
                    region: None,
                    pattern,
                    policy: &axis,
                    projection: Projection::ToolAxis,
                    fit_located_arcs: false,
                    collision_response: CollisionResponse::Fail,
                    allowance,
                    depth,
                    feeds,
                    clearance_margin: options.safe_distance + options.retract_distance,
                    parameters: Default::default(),
                },
                options,
            )
        };

        // The current PatternCtx doesn't borrow the chain's part BVH.
        let mesh = (waterline || slope.is_some())
            .then(|| part_mesh(input.part).map_err(error))
            .transpose()?;
        let part = mesh.as_ref().map(Bvh::new);
        if !waterline {
            let direction = if matches!(
                operation.overrides.get("linking").and_then(Value::as_str),
                Some("zigzag")
            ) || operation.overrides.get("pattern").and_then(Value::as_str)
                == Some("zigzag")
            {
                CuttingDirection::Zigzag
            } else if cut["params"]["cut_direction"]["value"] == "conventional" {
                CuttingDirection::Conventional
            } else {
                CuttingDirection::Climb
            };
            let angle = wanted("pass_angle_deg")?.unwrap_or(if geometry["cross_finish"] == true {
                90.0
            } else {
                0.0
            });
            let mut options = LinkOptions::default();
            // A straight raster can usually enter across the blank edge.
            options.entry.sort_by_key(|style| match style {
                EntryStyle::FromOutsideStock { .. } => 0,
                EntryStyle::RampAlongPass { .. } => 1,
                _ => 2,
            });
            submit(
                &ParallelFinish {
                    angle: angle.to_radians(),
                    stepover: positive("stepover_mm")?,
                    direction,
                    slope,
                    part: part.as_ref(),
                    allowance,
                },
                options,
            )
        } else {
            let Some(part) = &part else {
                return Err(error("Waterline needs a part mesh".into()));
            };
            let pattern = Waterline {
                part,
                allowance,
                stepdown: positive("stepdown_mm")?,
                detect_flats: true,
                flat_angle_tolerance: 0.1_f64.to_radians(),
                stepover: positive("stepover_mm")?,
                max_scallop: None,
                slope: slope.map(|range| range.min..=range.max),
            };
            submit(
                &pattern.fixed(z, feed),
                LinkOptions {
                    ordering: OrderingMode::ByRegion,
                    ..LinkOptions::default()
                },
            )
        }
    }
}

fn slope_range(input: &NextPlanInput<'_>) -> Result<Option<SlopeRange>, NextPlanError> {
    let read = |key: &str| {
        input
            .operation
            .overrides
            .get(key)
            .or_else(|| input.geometry.get(key))
            .filter(|value| !value.is_null())
            .map(|value| {
                value
                    .as_f64()
                    .filter(|angle| (0.0..=90.0).contains(angle))
                    .ok_or_else(|| {
                        input_error(input.operation, format!("{key} must be in [0, 90] degrees"))
                    })
            })
            .transpose()
    };
    let (min, max) = (read("slope_from_deg")?, read("slope_to_deg")?);
    if min.is_none() && max.is_none() {
        return Ok(None);
    }
    let (min, max) = (min.unwrap_or(0.0), max.unwrap_or(90.0));
    if min > max {
        return Err(input_error(
            input.operation,
            "The minimum finishing slope exceeds the maximum",
        ));
    }
    Ok(Some(SlopeRange {
        min: min.to_radians(),
        max: max.to_radians(),
    }))
}

fn bounds_in_chart(
    bounds: crate::Bounds,
    frame: Rigid<chipwise_geom::Chart, chipwise_geom::Part>,
) -> Aabb3 {
    let inverse = frame.inverse();
    let mut result = Aabb3::empty();
    for x in [bounds.min[0], bounds.max[0]] {
        for y in [bounds.min[1], bounds.max[1]] {
            for z in [bounds.min[2], bounds.max[2]] {
                result.include_point(
                    inverse
                        .apply_point(PointIn::new(Point3::new(x, y, z)))
                        .into_inner(),
                );
            }
        }
    }
    result
}
