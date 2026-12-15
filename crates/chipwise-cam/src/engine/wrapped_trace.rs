//! A line engraved into the surface of a bar turning on the rotary.

use chipwise_camcore::{
    axis::SolverAxes,
    pipeline::{CollisionResponse, MoveFeeds, OpInput},
};
use chipwise_geom::{Point2, Point3, Polyline2, Unit3, Vec3};
use chipwise_ops_prismatic::trace::{Engraving, Trace, TracePath, link_options};
use chipwise_ops_rotary::wrapped::WrapFrame;
use chipwise_toolpath::{OpId, ToolId};

use super::spec::params::{FEED, PLUNGE, Param, SPINDLE_RPM, STEPDOWN, TRACE_DEPTH};
use super::{NextPlanError, NextPlanInput, NextPlanner, PlanChain, PlannedOperation, environment};
use crate::intent::{RotaryFrame, WrappedStroke, WrappedStrokeSource, WrappedTraceIntent};

/// Depth below the bar's surface when none is given, in millimetres.
const DEFAULT_DEPTH_MM: f64 = 0.2;
/// Picked edges must lie this close to the bar's surface, in millimetres.
const EDGE_TOLERANCE_MM: f64 = 0.05;
/// How far along the axis either side of an edge the part's outside is
/// looked for, in millimetres.
const NEARBY_MM: f64 = 1.0;

pub(super) struct Planner;

impl NextPlanner for Planner {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        let operation = input.operation;
        let invalid = |message: String| super::input_error(operation, message);
        let tool = input.require_tool_id("Select a cutter for this wrapped engraving")?;
        let calculated = operation.calculated();
        let number = |param: &Param<f64>| {
            param
                .first_number([
                    operation.overrides().get(param.key()),
                    param.get_resolved(&operation.params()),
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
        let machine = input.job().machine_model().map_err(invalid)?;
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
            .overrides()
            .get(TRACE_DEPTH.key())
            .or_else(|| TRACE_DEPTH.get_resolved(&operation.params()))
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
        // Authored chart points are cut to a depth below the bar's surface.
        // A picked edge below the part's outside is traced where it lies, as
        // the floor of an engraving cut into the model would be, and a given
        // depth goes that much deeper. An edge on the part's outside is
        // engraved the given depth into it, or the default depth.
        let strokes: Vec<WrappedStroke> = if let Some(points) = geometry.get("points") {
            let points: Vec<[f64; 2]> = serde_json::from_value(points.clone())
                .map_err(|error| invalid(format!("Wrapped engraving points: {error}")))?;
            let path = Polyline2::new(points.into_iter().map(Point2::from_array).collect())
                .map_err(|error| invalid(error.to_string()))?;
            let depth = given.unwrap_or(DEFAULT_DEPTH_MM);
            if depth <= 0.0 {
                return Err(invalid("The engraving depth must be positive".into()));
            }
            vec![WrappedStroke {
                source: WrappedStrokeSource::Chart,
                guide: path,
                datum_radius_mm: radius,
                cut_level_mm: -depth,
            }]
        } else {
            let paths: Vec<(WrappedStrokeSource, Vec<Point3>)> = if let Some(paths) =
                geometry.get("part_chains")
            {
                let sources = super::rotary_finish::resolved_chains(geometry).map_err(invalid)?;
                let paths: Vec<Vec<Point3>> = serde_json::from_value(paths.clone())
                    .map_err(|error| invalid(format!("Wrapped engraving chains: {error}")))?;
                paths
                    .into_iter()
                    .enumerate()
                    .map(|(i, points)| {
                        (WrappedStrokeSource::Chain(sources.get(i).cloned()), points)
                    })
                    .collect()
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
                            .ok_or_else(|| invalid("Re-pick an edge to engrave along".into()))?;
                        let flat: Vec<f64> =
                            serde_json::from_value(input.part.mesh["edges"][id as usize].clone())
                                .map_err(|_| invalid("A picked edge is not in the part".into()))?;
                        let (points, tail) = flat.as_chunks::<3>();
                        if !tail.is_empty() || points.len() < 2 {
                            return Err(invalid("A picked edge has an invalid polyline".into()));
                        }
                        Ok((
                            WrappedStrokeSource::Edge(id),
                            points.iter().copied().map(Point3::from_array).collect(),
                        ))
                    })
                    .collect::<Result<_, _>>()?
            };
            if paths.is_empty() {
                return Err(invalid("Pick the edges on the bar to engrave along".into()));
            }
            paths.into_iter().enumerate().map(|(index, (source, points))| {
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
                    if !level.is_finite() || level >= 0.0 {
                        return Err(invalid(format!(
                            "Engraving path {index} is on the bar's surface; give a depth to engrave it"
                        )));
                    }
                    Ok(WrappedStroke {
                        source,
                        guide: path,
                        datum_radius_mm: at,
                        cut_level_mm: level,
                    })
                })
                .collect::<Result<_, _>>()?
        };
        let intent = WrappedTraceIntent {
            frame: RotaryFrame::resolved(&frame, seam),
            strokes,
        };
        input.plan_intent(tool, intent, chain, |target| {
            let frame = target
                .frame
                .wrap()
                .map_err(|err| invalid(err.to_string()))?;
            let depth = target
                .strokes
                .iter()
                .map(|stroke| stroke.cut_level_mm)
                .fold(0.0, f64::min);
            let pattern = Engraving(
                target
                    .strokes
                    .iter()
                    .map(|stroke| Trace {
                        path: TracePath::Continuous(stroke.guide.clone()),
                        start_level: 0.0,
                        final_level: stroke.cut_level_mm,
                        stepdown,
                        cut_feed_mm_min: feed,
                        // Each level plunges from the previous level inside the engraving.
                        plunge_entry_mm_min: Some(plunge),
                        ramp_angle_rad: None,
                    })
                    .collect(),
            );
            let mut planned = chain(
                &OpInput {
                    op: OpId(operation.id().to_owned()),
                    tool: ToolId(tool.into()),
                    chart: frame.chart(),
                    region: None,
                    pattern: &pattern,
                    policy: &SolverAxes,
                    projection: Default::default(),
                    fit_located_arcs: false,
                    collision_response: CollisionResponse::Fail,
                    allowance: 0.0,
                    depth,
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
        })
    }
}
