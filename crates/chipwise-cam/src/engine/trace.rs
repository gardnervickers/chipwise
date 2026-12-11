//! Authored tool-tip guide in the resolved operation chart.

use chipwise_camcore::{
    link::LeadStyle,
    pattern::{Pass, Pattern, PatternCtx},
    pipeline::{CollisionResponse, MoveFeeds, OpInput, PlanError, PlanErrorKind, Projection},
};
use chipwise_contact::ContactBackend;
use chipwise_geom::{
    Aabb3, Point2, Point3, PointIn, Polyline2, Unit3,
    removal::{RemovalPlane, RemovalVolume, RemovalVolumes},
};
use chipwise_ops_prismatic::trace::{Trace, TracePath, link_options};
use chipwise_toolpath::{OpId, ToolId};
use serde_json::Value;

use super::PlanOperation;
use super::spec::params::{
    FEED, FLOOR_Z, PLUNGE, Param, RAMP_ANGLE, SPINDLE_RPM, STEPDOWN, TRACE_DEPTH, TRACE_DEPTH_FROM,
    TRACE_DEPTH_TO, ramp_angle_deg,
};
use super::{NextPlanError, NextPlanInput, NextPlanner, PlanChain, PlannedOperation, leads::Leads};
use crate::chain::PlanInput;

/// Picked edges must lie this close to one level in the setup frame, in mm.
const EDGE_LEVEL_TOLERANCE_MM: f64 = 0.05;
/// Picked edges whose ends are this close continue one stroke, in mm.
const CHAIN_GAP_MM: f64 = 1e-3;
/// Depth below the stock top when none is given, in millimetres.
const DEFAULT_STOCK_TOP_DEPTH_MM: f64 = 0.2;
/// Angle a picked-edge trace ramps down each level along its stroke, in degrees.
const DEFAULT_RAMP_ANGLE_DEG: f64 = 2.0;

pub(super) struct Planner;

/// Every stroke cut at every level, numbered as one operation's passes.
struct Strokes(Vec<Trace>);

/// Sides of the prism standing in for the cutter at each stroke vertex.
const VERTEX_SIDES: usize = 16;

/// The groove a trace cuts: a slab along every segment and a prism around
/// every vertex, from below the deepest level to above the start, lifted
/// through the trace's chart (a plane, or a bar's cylinder).
pub(super) fn groove(ctx: &PatternCtx<'_>, trace: &Trace) -> Result<Vec<RemovalVolume>, PlanError> {
    let TracePath::Continuous(path) = &trace.path else {
        return Ok(Vec::new());
    };
    let tolerance = ctx.tolerance.total();
    let radius = ctx.cutter.profile().max_radius() + tolerance;
    let bottom = trace.final_level - tolerance;
    let top = trace.start_level.max(trace.final_level) + radius;
    let lift = |point: Point2, level: f64| {
        ctx.chart
            .lift(point, level)
            .map(|lifted| lifted.point)
            .map_err(|error| {
                PlanError::new(
                    ctx.op,
                    chipwise_camcore::pipeline::Stage::Pattern,
                    None,
                    PlanErrorKind::InvalidInput,
                    format!("The trace guide leaves its plane: {error}"),
                )
            })
    };
    // A convex prism over a chart polygon, its outward planes lifted.
    let prism = |corners: &[Point2]| -> Result<Option<RemovalVolume>, PlanError> {
        let mut planes = Vec::with_capacity(corners.len() + 2);
        let mut bounds: Option<Aabb3> = None;
        let mut include = |point: Point3| {
            bounds = Some(match bounds {
                None => Aabb3 {
                    min: point,
                    max: point,
                },
                Some(mut bounds) => {
                    bounds.min = bounds.min.min(point);
                    bounds.max = bounds.max.max(point);
                    bounds
                }
            });
        };
        let centre = corners.iter().fold(Point2::ZERO, |sum, p| sum + *p) / corners.len() as f64;
        for (i, &a) in corners.iter().enumerate() {
            let b = corners[(i + 1) % corners.len()];
            let (low, high, side) = (lift(a, bottom)?, lift(a, top)?, lift(b, bottom)?);
            include(low);
            include(high);
            let mut normal = (side - low).cross(high - low);
            if normal.dot(low - lift(centre, bottom)?) < 0.0 {
                normal = -normal;
            }
            let Some(normal) = Unit3::new(normal) else {
                continue;
            };
            planes.push(RemovalPlane { at: low, normal });
        }
        let (mut floor, roof) = (lift(centre, bottom)?, lift(centre, top)?);
        if let Some(up) = Unit3::new(roof - floor) {
            // On a bar's cylinder the floor curves away below the plane at
            // the centre: lower that plane to its lowest corner.
            let mut sag: f64 = 0.0;
            for &corner in corners {
                sag = sag.min(up.get().dot(lift(corner, bottom)? - floor));
            }
            floor += up.get() * sag;
            include(floor);
            planes.push(RemovalPlane {
                at: roof,
                normal: up,
            });
            planes.push(RemovalPlane {
                at: floor,
                normal: Unit3::new(-up.get()).unwrap_or(up),
            });
        }
        Ok(bounds.and_then(|bounds| RemovalVolume::new(bounds, planes)))
    };
    let points = path.points();
    let mut cells = Vec::new();
    for pair in points.windows(2) {
        let along = pair[1] - pair[0];
        let Some(along) = along.try_normalize() else {
            continue;
        };
        let across = along.perp() * radius;
        if let Some(cell) = prism(&[
            pair[0] - across,
            pair[1] - across,
            pair[1] + across,
            pair[0] + across,
        ])? {
            cells.push(cell);
        }
    }
    // Circumscribe the cutter so the prism covers every point it reaches.
    let outer = radius / chipwise_trig::cos(std::f64::consts::PI / VERTEX_SIDES as f64);
    for &point in points {
        let corners: Vec<_> = (0..VERTEX_SIDES)
            .map(|i| {
                let angle = std::f64::consts::TAU * i as f64 / VERTEX_SIDES as f64;
                let (sin, cos) = chipwise_trig::sin_cos(angle);
                point + Point2::new(cos, sin) * outer
            })
            .collect();
        if let Some(cell) = prism(&corners)? {
            cells.push(cell);
        }
    }
    Ok(cells)
}

/// Plans a trace with its grooves authorized: the tip runs where it is
/// told, into the part where the engraving is not modeled.
pub(super) fn engraved_path(
    op: &OpInput<'_>,
    input: PlanInput<'_, '_>,
    backend: ContactBackend,
) -> Result<PlannedOperation, NextPlanError> {
    let (path, fixture_leftovers, removal) =
        crate::chain::plan_with_authorized_removal(op, input, backend)?;
    Ok(PlannedOperation {
        fixture_leftovers,
        authorized_removal: removal,
        ..PlannedOperation::with_path(path, op.allowance)
    })
}

impl Pattern for Strokes {
    fn authorized_removal(&self, ctx: &PatternCtx<'_>) -> Result<RemovalVolumes, PlanError> {
        let mut cells = Vec::new();
        for trace in &self.0 {
            cells.extend(groove(ctx, trace)?);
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
        let resolved = input.frame.clone().map_err(invalid)?;
        let tool = input
            .tool
            .and_then(|tool| tool["id"].as_str())
            .ok_or_else(|| invalid("Select a cutter for this trace".into()))?;
        let calculated = operation.calculated();
        let number = |param: &Param<f64>| {
            param
                .first_number([
                    operation.overrides().get(param.key()),
                    param.get_resolved(&operation.params()),
                    param.get(calculated),
                ])
                .ok_or_else(|| invalid(format!("Trace requires a finite {}", param.key())))
        };
        // A missing feed usually means the cut data could not be calculated;
        // its note says why.
        let feed = number(&FEED).map_err(|_| {
            invalid(match calculated["notes"][0].as_str() {
                Some(note) => format!("No cut data for this tool: {note}"),
                None => {
                    "No feed is set for this toolpath. Set a feed or choose a tool with cut data."
                        .into()
                }
            })
        })?;
        let plunge = number(&PLUNGE)?;
        // The spindle speed is only written out: a valid one is a placeholder.
        let rpm = match operation.stamp_spindle_speed(std::sync::Arc::new(|op| {
            SPINDLE_RPM
                .first_number([
                    op.overrides().get(SPINDLE_RPM.key()),
                    SPINDLE_RPM.get_resolved(op.params()),
                    SPINDLE_RPM.get(op.calculated()),
                ])
                .filter(|rpm| *rpm > 0.0)
        })) {
            Some(rpm) => rpm,
            None => number(&SPINDLE_RPM)?,
        };
        if feed <= 0.0 || plunge <= 0.0 || rpm <= 0.0 {
            return Err(invalid(
                "Trace feeds and spindle speed must be positive".into(),
            ));
        }
        let stepdown = number(&STEPDOWN)?;
        let ramp_angle = ramp_angle_deg(parameter(operation, &RAMP_ANGLE))
            .map_err(invalid)?
            .unwrap_or(DEFAULT_RAMP_ANGLE_DEG)
            .to_radians();
        // A trace has no lead unless one is set. With leads the linker
        // brings the tool to depth off the guide, so the stroke prepares no
        // plunge or ramp of its own, and a lead that does not fit refuses
        // the toolpath.
        let leads = Leads::of(operation, 0.0).map_err(invalid)?;
        let lead_styles = match (leads.lead_in, leads.lead_out) {
            (Some(lead_in), Some(lead_out)) => {
                Some((LeadStyle::Shape(lead_in), LeadStyle::Shape(lead_out)))
            }
            (None, None) => None,
            _ => {
                return Err(invalid(
                    "A trace leads in and out together. Set both leads or neither.".into(),
                ));
            }
        };
        let stroke = |path: Polyline2,
                      start_level: f64,
                      final_level: f64,
                      plunge_entry: Option<f64>| Trace {
            path: TracePath::Continuous(path),
            start_level,
            final_level,
            stepdown,
            cut_feed_mm_min: feed,
            plunge_entry_mm_min: plunge_entry.filter(|_| lead_styles.is_none()),
            // Picked edges enter along their stroke on the setup plane.
            ramp_angle_rad: plunge_entry
                .filter(|_| lead_styles.is_none())
                .map(|_| ramp_angle),
        };
        let strokes = if input.geometry.get("points").is_some() {
            // Authored chart points from a template.
            let points: Vec<[f64; 2]> = serde_json::from_value(input.geometry["points"].clone())
                .map_err(|error| invalid(format!("Trace guide points: {error}")))?;
            let guide = Polyline2::new(points.into_iter().map(Point2::from_array).collect())
                .map_err(|error| invalid(error.to_string()))?;
            let final_level = number(&FLOOR_Z)?;
            let start_level = input.geometry["top_z"].as_f64().unwrap_or(final_level);
            vec![stroke(guide, start_level, final_level, None)]
        } else {
            let from = match parameter(operation, &TRACE_DEPTH_FROM) {
                None => "edge",
                value => TRACE_DEPTH_FROM.decode(value).ok_or_else(|| {
                    invalid("Trace depth must be from the picked edge or the stock top".into())
                })?,
            };
            let depth = match parameter(operation, &TRACE_DEPTH) {
                None => match from {
                    "stock_top" => DEFAULT_STOCK_TOP_DEPTH_MM,
                    _ => 0.0,
                },
                value => TRACE_DEPTH
                    .decode(value)
                    .filter(|depth| *depth >= 0.0)
                    .ok_or_else(|| invalid("Trace depth must not be negative".into()))?,
            };
            let stock_top = input.operation_setup["stock"]["max"][2]
                .as_f64()
                .ok_or_else(|| invalid("The setup stock has no top height".into()))?;
            let depth_to = match parameter(operation, &TRACE_DEPTH_TO) {
                None => None,
                Some(value) => Some(
                    super::spec::part_point(value)
                        .map(Point3::from_array)
                        .ok_or_else(|| invalid("The picked trace depth needs X, Y and Z".into()))?,
                ),
            };
            let to_chart = resolved.frame.inverse();
            let chains = edge_chains(input.geometry, input.part, |point| {
                to_chart.apply_point(PointIn::new(point)).into_inner()
            })
            .map_err(invalid)?;
            let mut strokes = Vec::with_capacity(chains.len());
            for (edges, points) in chains {
                let low = points.iter().map(|p| p.z).fold(f64::INFINITY, f64::min);
                let high = points.iter().map(|p| p.z).fold(f64::NEG_INFINITY, f64::max);
                let reference = match from {
                    "stock_top" => stock_top,
                    "edge" => {
                        if high - low > EDGE_LEVEL_TOLERANCE_MM {
                            return Err(invalid(format!(
                                "Edge {edges} rises {:.3} mm along its length; trace it from the stock top",
                                high - low
                            )));
                        }
                        (low + high) / 2.0
                    }
                    _ => {
                        return Err(invalid(
                            "Trace depth must be from the picked edge or the stock top".into(),
                        ));
                    }
                };
                // A depth picked as a point on the part reaches its height.
                let final_level = match depth_to {
                    Some(point) => to_chart.apply_point(PointIn::new(point)).into_inner().z,
                    None => reference - depth,
                };
                let guide = Polyline2::new(points.iter().map(|p| p.truncate()).collect())
                    .map_err(|error| invalid(format!("Edge {edges}: {error}")))?;
                // Picked edges start inside the part's authorized groove.
                strokes.push(stroke(
                    guide,
                    stock_top.max(final_level),
                    final_level,
                    Some(plunge),
                ));
            }
            strokes
        };
        let final_level = strokes
            .iter()
            .map(|stroke| stroke.final_level)
            .fold(f64::INFINITY, f64::min);
        let pattern = Strokes(strokes);
        let mut planned = chain(
            &OpInput {
                op: OpId(operation.id().to_owned()),
                tool: ToolId(tool.into()),
                chart: &resolved.chart(),
                region: None,
                pattern: &pattern,
                policy: &resolved.policy(),
                // The tip runs the guide exactly; the groove is authorized.
                projection: Projection::CheckOnly,
                fit_located_arcs: false,
                collision_response: CollisionResponse::Fail,
                allowance: 0.0,
                depth: final_level,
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
            {
                let mut links = chipwise_camcore::link::LinkOptions {
                    full_retract_between_pieces: input.geometry["trace_chains"]
                        .as_array()
                        .is_some_and(|v| v.len() > 1),
                    ..link_options()
                };
                if let Some((lead_in, lead_out)) = lead_styles {
                    links.lead_in = vec![lead_in];
                    links.lead_out = vec![lead_out];
                    links.require_lateral_leads = true;
                }
                links
            },
        )?;
        planned.spindle_rpm = Some(rpm);
        Ok(planned)
    }
}

fn parameter<'a, T: ?Sized>(operation: PlanOperation<'a>, param: &Param<T>) -> Option<&'a Value> {
    operation
        .overrides()
        .get(param.key())
        .or_else(|| param.get_resolved(&operation.params()))
        .filter(|value| !value.is_null())
}

/// Picked part edges in pick order, joined end to end into strokes. Each
/// stroke names its edges and lists its points in the chart frame.
fn edge_chains(
    geometry: &Value,
    part: &crate::Part,
    to_chart: impl Fn(Point3) -> Point3,
) -> Result<Vec<(String, Vec<Point3>)>, String> {
    if let Some(chains) = geometry["trace_chains"].as_array() {
        return chains
            .iter()
            .map(|chain| {
                let points: Vec<[f64; 3]> = serde_json::from_value(chain["model_points"].clone())
                    .map_err(|err| format!("Trace guide: {err}"))?;
                let edges: Vec<String> = serde_json::from_value(chain["edges"].clone())
                    .map_err(|err| err.to_string())?;
                Ok((
                    edges.join(", "),
                    points
                        .into_iter()
                        .map(|p| to_chart(Point3::from_array(p)))
                        .collect(),
                ))
            })
            .collect();
    }
    let edges: Vec<u64> = geometry["edges"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|edge| match edge {
            Value::String(id) => id.strip_prefix("edge-").unwrap_or(id).parse().ok(),
            other => other.as_u64(),
        })
        .collect();
    if edges.is_empty() {
        return Err("Pick the edges to trace".into());
    }
    let mut chains: Vec<(String, Vec<Point3>)> = Vec::new();
    for edge in edges {
        let points: Vec<Point3> = part.mesh["edges"]
            .get(edge as usize)
            .and_then(Value::as_array)
            .ok_or_else(|| format!("Edge {edge} is not in the part"))?
            .chunks_exact(3)
            .map(|p| {
                to_chart(Point3::new(
                    p[0].as_f64().unwrap_or(f64::NAN),
                    p[1].as_f64().unwrap_or(f64::NAN),
                    p[2].as_f64().unwrap_or(f64::NAN),
                ))
            })
            .collect();
        if points.len() < 2 || points.iter().any(|p| !p.is_finite()) {
            return Err(format!("Edge {edge} has no usable geometry"));
        }
        let near = |a: Point3, b: Point3| a.distance(b) <= CHAIN_GAP_MM;
        if let Some((names, chain)) = chains.last_mut() {
            // A lone first edge may have been drawn the other way.
            let (first, last) = (points[0], points[points.len() - 1]);
            if !names.contains(',')
                && !chain
                    .last()
                    .is_some_and(|&end| near(end, first) || near(end, last))
                && chain
                    .first()
                    .is_some_and(|&start| near(start, first) || near(start, last))
            {
                chain.reverse();
            }
        }
        if let Some((names, chain)) = chains.last_mut()
            && let Some(&end) = chain.last()
        {
            let (first, last) = (points[0], points[points.len() - 1]);
            if near(end, first) || near(end, last) {
                let forward = near(end, first);
                let rest: Vec<_> = if forward {
                    points[1..].to_vec()
                } else {
                    points[..points.len() - 1].iter().rev().copied().collect()
                };
                chain.extend(rest);
                *names = format!("{names}, {edge}");
                continue;
            }
        }
        chains.push((edge.to_string(), points));
    }
    Ok(chains)
}

#[cfg(test)]
pub(super) mod params_tests;

#[cfg(test)]
mod tests;
