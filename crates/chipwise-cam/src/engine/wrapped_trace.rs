//! A line engraved into the surface of a bar turning on the rotary.

use chipwise_camcore::{
    axis::ChartNormal,
    pattern::{Pass, Pattern, PatternCtx},
    pipeline::{CollisionResponse, MoveFeeds, OpInput, PlanError},
};
use chipwise_geom::{Point2, Point3, Polyline2, Unit3, Vec3, removal::RemovalVolumes};
use chipwise_ops_prismatic::trace::{Trace, TracePath, link_options};
use chipwise_ops_rotary::wrapped::WrapFrame;
use chipwise_toolpath::{OpId, ToolId};
use serde_json::Value;

use super::spec::params::{FEED, PLUNGE, Param, SPINDLE_RPM, STEPDOWN, TRACE_DEPTH};
use super::{NextPlanError, NextPlanInput, NextPlanner, PlanChain, PlannedOperation, environment};

/// Depth below the bar's surface when none is given, in millimetres.
const DEFAULT_DEPTH_MM: f64 = 0.2;
/// Picked edges must lie this close to the bar's surface, in millimetres.
const EDGE_TOLERANCE_MM: f64 = 0.05;
/// How far along the axis either side of an edge the part's outside is
/// looked for, in millimetres.
const NEARBY_MM: f64 = 1.0;

pub(super) struct Planner;

/// Every path traced at every level, numbered as one operation's passes.
struct Engraving(Vec<Trace>);

impl Pattern for Engraving {
    /// The groove each path cuts into the bar is the operation's to remove.
    fn authorized_removal(&self, ctx: &PatternCtx<'_>) -> Result<RemovalVolumes, PlanError> {
        let mut cells = Vec::new();
        for trace in &self.0 {
            cells.extend(super::trace::groove(ctx, trace)?);
        }
        Ok(RemovalVolumes::new(cells))
    }

    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        let mut passes = Vec::new();
        for trace in &self.0 {
            for mut pass in trace.generate(ctx)? {
                let id = u32::try_from(passes.len()).unwrap_or(u32::MAX);
                match &mut pass {
                    Pass::Chart { info, .. }
                    | Pass::Guide { info, .. }
                    | Pass::Poses { info, .. } => {
                        info.id = id;
                    }
                }
                passes.push(pass);
            }
        }
        Ok(passes)
    }
}

impl NextPlanner for Planner {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        let operation = input.operation;
        let invalid = |message: String| super::input_error(operation, message);
        let tool = input
            .tool
            .and_then(|tool| tool["id"].as_str())
            .ok_or_else(|| invalid("Select a cutter for this wrapped engraving".into()))?;
        let calculated = operation.calculated.as_ref().unwrap_or(&Value::Null);
        let number = |param: &Param<f64>| {
            param
                .first_number([
                    operation.overrides.get(param.key()),
                    param.get_resolved(&operation.params),
                    param.get(calculated),
                ])
                .ok_or_else(|| {
                    invalid(format!(
                        "Wrapped engraving requires a finite {}",
                        param.key()
                    ))
                })
        };
        let feed = number(&FEED)?;
        let plunge = number(&PLUNGE)?;
        let rpm = number(&SPINDLE_RPM)?;
        if feed <= 0.0 || plunge <= 0.0 || rpm <= 0.0 {
            return Err(invalid(
                "Wrapped engraving feeds and spindle speed must be positive".into(),
            ));
        }
        let geometry = input.geometry;
        // The engraving turns about the rotary that carries the part, at the
        // bar's surface unless a radius is given.
        let machine = crate::catalogs::job_machine_model(input.job).map_err(invalid)?;
        let mount = environment::setup_mount(input.resolved_setup).map_err(invalid)?;
        let [x, y, z] = [8, 9, 10].map(|i| mount.work_from_part[i]);
        let seam = Unit3::new(Vec3::new(x, y, z))
            .ok_or_else(|| invalid("The setup has no spindle direction".into()))?;
        let radius = match geometry["wrap_radius_mm"].as_f64() {
            Some(radius) => radius,
            None => input
                .stock
                .bar(input.part.bbox)
                .map_err(invalid)?
                .map(|bar| bar.radius)
                .ok_or_else(|| invalid("Give a wrap_radius_mm or use bar stock".into()))?,
        };
        let frame = WrapFrame::about_part_rotary(&machine, &mount, radius, seam)
            .map_err(|error| invalid(error.to_string()))?;
        let mesh = input.part_mesh().map_err(invalid)?;
        // Authored chart points, or picked edges on the bar's surface unrolled.
        let stepdown = number(&STEPDOWN)?;
        let given = operation
            .overrides
            .get(TRACE_DEPTH.key())
            .or_else(|| TRACE_DEPTH.get_resolved(&operation.params))
            .or_else(|| geometry.get("depth_mm"))
            .filter(|value| !value.is_null())
            .map(|value| {
                value
                    .as_f64()
                    .ok_or_else(|| invalid("Wrapped engraving depth must be a number".into()))
            })
            .transpose()?;
        if given.is_some_and(|depth| !(depth.is_finite() && depth >= 0.0)) {
            return Err(invalid("The engraving depth must not be negative".into()));
        }
        let trace = |path: Polyline2, final_level: f64| Trace {
            path: TracePath::Continuous(path),
            start_level: 0.0,
            final_level,
            stepdown,
            cut_feed_mm_min: feed,
            // Each level plunges in at the bar's surface, part of the pass,
            // rather than spiralling down through air from clearance.
            plunge_entry_mm_min: Some(plunge),
            ramp_angle_rad: None,
        };
        // Authored chart points are cut to a depth below the bar's surface.
        // A picked edge below the part's outside is traced where it lies, as
        // the floor of an engraving cut into the model would be, and a given
        // depth goes that much deeper. An edge on the part's outside is
        // engraved the given depth into it, or the default depth.
        let traces: Vec<Trace> = if let Some(points) = geometry.get("points") {
            let points: Vec<[f64; 2]> = serde_json::from_value(points.clone())
                .map_err(|error| invalid(format!("Wrapped engraving points: {error}")))?;
            let path = Polyline2::new(points.into_iter().map(Point2::from_array).collect())
                .map_err(|error| invalid(error.to_string()))?;
            let depth = given.unwrap_or(DEFAULT_DEPTH_MM);
            if depth <= 0.0 {
                return Err(invalid("The engraving depth must be positive".into()));
            }
            vec![trace(path, -depth)]
        } else {
            let paths: Vec<Vec<Point3>> = if let Some(paths) = geometry.get("part_chains") {
                serde_json::from_value(paths.clone())
                    .map_err(|error| invalid(format!("Wrapped engraving chains: {error}")))?
            } else {
                let edges = geometry["edges"]
                    .as_array()
                    .ok_or_else(|| invalid("Pick the edges on the bar to engrave along".into()))?;
                edges
                    .iter()
                    .map(|edge| {
                        let id = edge
                            .as_u64()
                            .or_else(|| {
                                edge.as_str()
                                    .and_then(|s| s.strip_prefix("edge-").unwrap_or(s).parse().ok())
                            })
                            .ok_or_else(|| invalid(format!("Invalid engraving edge {edge}")))?;
                        let flat: Vec<f64> =
                            serde_json::from_value(input.part.mesh["edges"][id as usize].clone())
                                .map_err(|_| invalid(format!("Edge {id} is not in the part")))?;
                        let (points, tail) = flat.as_chunks::<3>();
                        if !tail.is_empty() || points.len() < 2 {
                            return Err(invalid(format!("Edge {id} has an invalid polyline")));
                        }
                        Ok(points.iter().copied().map(Point3::from_array).collect())
                    })
                    .collect::<Result<_, _>>()?
            };
            if paths.is_empty() {
                return Err(invalid("Pick the edges on the bar to engrave along".into()));
            }
            paths.into_iter().enumerate().map(|(index, points)| {
                    let at = points
                        .iter()
                        .map(|&point| frame.cylindrical(point).1)
                        .sum::<f64>()
                        / points.len().max(1) as f64;
                    let own = WrapFrame::about_part_rotary(&machine, &mount, at, seam)
                        .map_err(|error| invalid(error.to_string()))?;
                    let unrolled = own.unroll(&points, EDGE_TOLERANCE_MM).map_err(|error| {
                        invalid(format!(
                            "Engraving path {index} does not lie at one distance from the rotary axis: {error}"
                        ))
                    })?;
                    // Arc length at the reference radius.
                    let scale = radius / at;
                    let path = Polyline2::new(
                        unrolled
                            .points()
                            .iter()
                            .map(|q| Point2::new(q.x, q.y * scale))
                            .collect(),
                    )
                    .map_err(|error| invalid(error.to_string()))?;
                    // The part's outside next to the edge: an edge on it is
                    // engraved into it, one below it is a groove's floor.
                    let along: Vec<f64> = points.iter().map(|&p| frame.cylindrical(p).0).collect();
                    let [first, last] = along.iter().fold([f64::INFINITY, f64::NEG_INFINITY], |[a, b], &x| [a.min(x), b.max(x)]);
                    let outside = mesh
                        .vertices()
                        .iter()
                        .map(|&vertex| frame.cylindrical(vertex))
                        .filter(|(x, _)| (first - NEARBY_MM..=last + NEARBY_MM).contains(x))
                        .map(|(_, distance)| distance)
                        .fold(at, f64::max);
                    let below = outside - at;
                    let level = at - radius - if below < EDGE_TOLERANCE_MM {
                        given.unwrap_or(DEFAULT_DEPTH_MM)
                    } else {
                        given.unwrap_or(0.0)
                    };
                    if level >= 0.0 {
                        return Err(invalid(format!(
                            "Engraving path {index} is on the bar's surface; give a depth to engrave it"
                        )));
                    }
                    Ok(trace(path, level))
                })
                .collect::<Result<_, _>>()?
        };
        let depth = traces
            .iter()
            .map(|trace| -trace.final_level)
            .fold(0.0, f64::max);
        let pattern = Engraving(traces);
        let mut planned = chain(
            &OpInput {
                op: OpId(operation.id.clone()),
                tool: ToolId(tool.into()),
                chart: frame.chart(),
                region: None,
                pattern: &pattern,
                policy: &ChartNormal,
                projection: Default::default(),
                fit_located_arcs: false,
                collision_response: CollisionResponse::Fail,
                allowance: 0.0,
                depth: -depth,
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
        planned.spindle_rpm = Some(rpm);
        Ok(planned)
    }
}
