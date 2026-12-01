//! Resolve the app's setup-local roughing inputs for the stock-aware patterns.

use chipwise_camcore::{
    axis::Fixed,
    chart::PlaneChart,
    pattern::Pattern,
    pipeline::{CollisionResponse, MoveFeeds, OpInput, Projection},
};
use chipwise_geom::{OffsetOptions, Point2, Region2, Rigid, Unit3, Vec3};
use chipwise_ops_prismatic::{
    adaptive::{Adaptive, LevelFamily, PlanarLevels, RoughingParams, link_options},
    facing::CutDirection,
    pocket::Pocket,
};
use chipwise_toolpath::{CoolantMode, MachineEvent, OpId, Span, SpindleDirection, ToolId};
use serde_json::Value;

use crate::{Operation, operation_settings, operation_targets::WORKBENCH_TARGETS};

use super::{NextPlanError, NextPlanInput, NextPlanner, PlanChain, PlannedOperation, environment};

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
        // Picked faces or features resolve to the faces whose plan-view
        // footprint bounds the clearing region.
        let region_faces: Option<Vec<Vec<usize>>> = input.geometry["selected_region_faces"]
            .is_array()
            .then(|| serde_json::from_value(input.geometry["selected_region_faces"].clone()))
            .transpose()
            .map_err(|error| invalid(format!("Roughing region faces: {error}")))?;
        if region_faces.is_none()
            && op.targets.as_ref().is_some_and(|targets| {
                !targets.faces.is_empty()
                    || !targets.edges.is_empty()
                    || !targets.features.is_empty()
                    || targets.filter.is_some()
            })
            || region_faces.is_none() && op.overrides.contains_key(WORKBENCH_TARGETS)
            || op
                .overrides
                .get("containment")
                .is_some_and(|value| !value.is_null())
        {
            return Err(invalid(
                "Stock-aware roughing currently requires the whole setup region.".into(),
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
        let region = region_faces
            .map(|faces| {
                let diameter = tool["diameter"].as_f64().unwrap_or(0.0);
                selected_region(input.part, &faces, origin, x, y, diameter)
            })
            .transpose()
            .map_err(invalid)?;
        let axis = Fixed(unit(z)?);
        let part = input.part_mesh().map_err(invalid)?;
        let planar = PlanarLevels { part };
        let levels: &dyn LevelFamily = &planar;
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
        let options = link_options();
        let mut planned = chain(
            &OpInput {
                op: OpId(op.id.clone()),
                tool: ToolId(tool_id.into()),
                chart: &chart,
                region: region.as_ref(),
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

/// The plan-view footprint of the selected faces in the roughing chart,
/// grown by one cutter diameter so open sides keep an approach from air.
/// Walls project to their outline. A closed outline is filled, and an open
/// one (an open pocket or slot) is closed by its convex hull. The retained
/// part still bounds every pass, so neither step can cut the part.
fn selected_region(
    part: &crate::Part,
    groups: &[Vec<usize>],
    origin: Vec3,
    x: Vec3,
    y: Vec3,
    diameter: f64,
) -> Result<Region2, String> {
    let read = |key: &str| -> Result<Vec<f64>, String> {
        serde_json::from_value(part.mesh[key].clone())
            .map_err(|error| format!("STEP mesh {key}: {error}"))
    };
    let positions = read("positions")?;
    let indices: Vec<usize> = serde_json::from_value(part.mesh["indices"].clone())
        .map_err(|error| format!("STEP mesh indices: {error}"))?;
    let ranges: Vec<[usize; 2]> = serde_json::from_value(part.mesh["faces"].clone())
        .map_err(|error| format!("STEP mesh face ranges: {error}"))?;
    let (x, y) = (x.normalize(), y.normalize());
    let point = |vertex: usize| -> Result<Point2, String> {
        let p = positions
            .get(vertex * 3..vertex * 3 + 3)
            .ok_or("STEP mesh index outside its positions")?;
        let delta = Vec3::new(p[0], p[1], p[2]) - origin;
        Ok(Point2::new(delta.dot(x), delta.dot(y)))
    };
    const WALL: f64 = 0.05;
    let options = OffsetOptions {
        tolerance_mm: 0.005,
    };
    let error = |error: chipwise_geom::Plane2dError| {
        format!("Building the selected roughing region: {error}")
    };
    let mut filled = Vec::new();
    for group in groups {
        let mut triangles = Vec::new();
        for &face in group {
            let [start, count] = *ranges
                .get(face)
                .ok_or_else(|| format!("Face {face} is outside this part."))?;
            for triangle in start..start + count {
                let corners = indices
                    .get(triangle * 3..triangle * 3 + 3)
                    .ok_or("STEP face range outside its indices")?;
                let [a, b, c] = [point(corners[0])?, point(corners[1])?, point(corners[2])?];
                let area = (b - a).perp_dot(c - a);
                if area.abs() > 1e-4 {
                    triangles.push(if area > 0.0 { [a, b, c] } else { [a, c, b] });
                    continue;
                }
                // A wall facet projects to a segment. Give it a thin band so
                // the wall outline survives the union.
                let (from, to) = [(a, b), (b, c), (c, a)]
                    .into_iter()
                    .max_by(|l, r| l.0.distance(l.1).total_cmp(&r.0.distance(r.1)))
                    .expect("three edges");
                let along = to - from;
                if along.length() <= WALL {
                    continue;
                }
                let side = along.perp().normalize() * WALL;
                let quad = [from - side, to - side, to + side, from + side];
                triangles.push([quad[0], quad[1], quad[2]]);
                triangles.push([quad[0], quad[2], quad[3]]);
            }
        }
        let outline = Region2::union_triangles(&triangles, options).map_err(error)?;
        // Outline pieces without an enclosed interior (the walls of an open
        // pocket or slot) are closed together by their convex hull.
        let mut open = Vec::new();
        for component in outline.components() {
            let points = component
                .outer
                .segments()
                .iter()
                .map(|segment| segment.from());
            if component.holes.is_empty() {
                open.extend(points);
            } else {
                filled.extend(triangulate(&points.collect::<Vec<_>>()));
            }
        }
        filled.extend(hull_triangles(&open));
    }
    let footprint = Region2::union_triangles(&filled, options).map_err(error)?;
    if footprint.components().is_empty() {
        return Err("The selected faces have no plan-view area to rough in this setup.".into());
    }
    if diameter > 0.0 {
        footprint
            .offset(diameter, options)
            .map(|grown| grown.region)
            .map_err(|error| format!("Growing the selected roughing region: {error}"))
    } else {
        Ok(footprint)
    }
}

/// Counterclockwise triangles of the convex hull of `points`.
fn hull_triangles(points: &[Point2]) -> Vec<[Point2; 3]> {
    let mut sorted = points.to_vec();
    sorted.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    sorted.dedup();
    if sorted.len() < 3 {
        return Vec::new();
    }
    let cross = |o: Point2, a: Point2, b: Point2| (a - o).perp_dot(b - o);
    let mut hull: Vec<Point2> = Vec::new();
    for pass in [sorted.clone(), sorted.into_iter().rev().collect()] {
        let start = hull.len();
        for p in pass {
            while hull.len() >= start + 2
                && cross(hull[hull.len() - 2], hull[hull.len() - 1], p) <= 0.0
            {
                hull.pop();
            }
            hull.push(p);
        }
        hull.pop();
    }
    triangulate(&hull)
}

/// Counterclockwise ear-clipping triangulation of a simple polygon.
fn triangulate(points: &[Point2]) -> Vec<[Point2; 3]> {
    if points.len() < 3 {
        return Vec::new();
    }
    let mut ring: Vec<Point2> = points.to_vec();
    let area: f64 = ring
        .iter()
        .zip(ring.iter().cycle().skip(1))
        .map(|(a, b)| a.perp_dot(*b))
        .sum();
    if area < 0.0 {
        ring.reverse();
    }
    let mut triangles = Vec::new();
    let cross = |o: Point2, a: Point2, b: Point2| (a - o).perp_dot(b - o);
    let inside = |p: Point2, [a, b, c]: [Point2; 3]| {
        cross(a, b, p) > 0.0 && cross(b, c, p) > 0.0 && cross(c, a, p) > 0.0
    };
    let mut guard = ring.len() * ring.len();
    while ring.len() > 3 && guard > 0 {
        guard -= 1;
        let n = ring.len();
        let ear = (0..n).find(|&i| {
            let tri = [ring[(i + n - 1) % n], ring[i], ring[(i + 1) % n]];
            cross(tri[0], tri[1], tri[2]) > 0.0
                && !ring
                    .iter()
                    .any(|&p| p != tri[0] && p != tri[1] && p != tri[2] && inside(p, tri))
        });
        let Some(i) = ear else { break };
        triangles.push([ring[(i + n - 1) % n], ring[i], ring[(i + 1) % n]]);
        ring.remove(i);
    }
    if ring.len() == 3 && cross(ring[0], ring[1], ring[2]) > 0.0 {
        triangles.push([ring[0], ring[1], ring[2]]);
    }
    triangles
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
