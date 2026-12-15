//! Authored tool-tip guide in the resolved operation chart.

use chipwise_camcore::pipeline::{CollisionResponse, MoveFeeds, OpInput, Projection};
use chipwise_contact::ContactBackend;
use chipwise_geom::{Point2, Point3, PointIn, Polyline2};
use chipwise_ops_prismatic::trace::{Engraving, Trace, TracePath, link_options};
use chipwise_toolpath::{OpId, ToolId};
use serde_json::Value;

use super::PlanOperation;
use super::spec::params::{
    FEED, FLOOR_Z, PLUNGE, Param, RAMP_ANGLE, SPINDLE_RPM, STEPDOWN, TRACE_DEPTH, TRACE_DEPTH_FROM,
    TRACE_DEPTH_TO, ramp_angle_deg,
};
use super::{
    NextPlanError, NextPlanInput, NextPlanner, PlanChain, PlannedOperation,
    leads::{LeadRecord, Leads},
};
use crate::{
    chain::PlanInput,
    intent::{TraceDepth, TraceIntent, TraceStroke},
};

/// Picked edges must lie this close to one level in the setup frame, in mm.
const EDGE_LEVEL_TOLERANCE_MM: f64 = 0.05;
/// Picked edges whose ends are this close continue one stroke, in mm.
const CHAIN_GAP_MM: f64 = 1e-3;
/// Depth below the stock top when none is given, in millimetres.
const DEFAULT_STOCK_TOP_DEPTH_MM: f64 = 0.2;
/// Angle a picked-edge trace ramps down each level along its stroke, in degrees.
const DEFAULT_RAMP_ANGLE_DEG: f64 = 2.0;

pub(super) struct Planner;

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
        ..PlannedOperation::linked(path, op.allowance)
    })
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
        let tool = input.require_tool_id("Select a cutter for this trace")?;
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
        // The spindle speed is stamped at publication.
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
        let leads_set = match (leads.lead_in, leads.lead_out) {
            (Some(_), Some(_)) => true,
            (None, None) => false,
            _ => {
                return Err(invalid(
                    "A trace leads in and out together. Set both leads or neither.".into(),
                ));
            }
        };
        let strokes = if input.geometry.get("points").is_some() {
            // Authored chart points from a template.
            let points: Vec<[f64; 2]> = serde_json::from_value(input.geometry["points"].clone())
                .map_err(|error| invalid(format!("Trace guide points: {error}")))?;
            let guide = Polyline2::new(points.into_iter().map(Point2::from_array).collect())
                .map_err(|error| invalid(error.to_string()))?;
            let final_level = number(&FLOOR_Z)?;
            let start_level = input.geometry["top_z"].as_f64().unwrap_or(final_level);
            vec![TraceStroke {
                edges: Vec::new(),
                guide,
                depth: TraceDepth::Floor,
                start_z: start_level,
                cut_z: final_level,
            }]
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
                if points.len() < 2 || points.iter().any(|p| !p.is_finite()) {
                    return Err(invalid("A picked edge has no usable geometry".into()));
                }
                let low = points.iter().map(|p| p.z).fold(f64::INFINITY, f64::min);
                let high = points.iter().map(|p| p.z).fold(f64::NEG_INFINITY, f64::max);
                let reference = match from {
                    "stock_top" => stock_top,
                    "edge" => {
                        if high - low > EDGE_LEVEL_TOLERANCE_MM {
                            return Err(invalid(format!(
                                "A traced edge rises {:.3} mm along its length; trace it from the stock top",
                                high - low
                            )));
                        }
                        low.midpoint(high)
                    }
                    _ => {
                        return Err(invalid(
                            "Trace depth must be from the picked edge or the stock top".into(),
                        ));
                    }
                };
                // A depth picked as a point on the part reaches its height.
                let (cut_z, depth) = match depth_to {
                    Some(part_point) => (
                        to_chart
                            .apply_point(PointIn::new(part_point))
                            .into_inner()
                            .z,
                        TraceDepth::Point { part_point },
                    ),
                    None if from == "stock_top" => (
                        reference - depth,
                        TraceDepth::StockTop {
                            stock_top_z: reference,
                            depth_mm: depth,
                        },
                    ),
                    None => (
                        reference - depth,
                        TraceDepth::Edge {
                            edge_z: reference,
                            depth_mm: depth,
                        },
                    ),
                };
                let guide = Polyline2::new(points.iter().map(|p| p.truncate()).collect())
                    .map_err(|error| invalid(format!("A traced edge: {error}")))?;
                strokes.push(TraceStroke {
                    edges,
                    guide,
                    depth,
                    start_z: stock_top.max(cut_z),
                    cut_z,
                });
            }
            strokes
        };
        if strokes.is_empty() {
            return Err(invalid("Pick the edges to trace".into()));
        }
        if strokes
            .iter()
            .any(|stroke| !stroke.cut_z.is_finite() || stroke.cut_z > stroke.start_z)
        {
            return Err(invalid(
                "Supply finite trace levels with the final level at or below the start.".into(),
            ));
        }
        let intent = TraceIntent {
            frame: resolved,
            sources: crate::intent::CurveSources::resolve(input.geometry, operation.targets())
                .map_err(invalid)?,
            separate_chains: input.geometry["trace_chains"]
                .as_array()
                .is_some_and(|v| v.len() > 1),
            strokes,
        };
        input.plan_intent(tool, intent, chain, |target| {
            let final_level = target
                .strokes
                .iter()
                .map(|stroke| stroke.cut_z)
                .reduce(f64::min)
                .expect("nonempty trace");
            let pattern = Engraving(
                target
                    .strokes
                    .iter()
                    .map(|stroke| {
                        // Picked edges prepare their own entry inside the authorized groove unless leads are specified.
                        let enter = !leads_set && !matches!(stroke.depth, TraceDepth::Floor);
                        Trace {
                            path: TracePath::Continuous(stroke.guide.clone()),
                            start_level: stroke.start_z,
                            final_level: stroke.cut_z,
                            stepdown,
                            cut_feed_mm_min: feed,
                            plunge_entry_mm_min: enter.then_some(plunge),
                            ramp_angle_rad: enter.then_some(ramp_angle),
                        }
                    })
                    .collect(),
            );
            let mut links = link_options();
            links.transfers.full_retract_between_pieces = target.separate_chains;
            let lead_record = leads_set.then(|| {
                links.leads.inbound.clear();
                links.leads.outbound.clear();
                links.leads.require_lateral = true;
                leads.offer(&mut links, |_| None)
            });
            let mut planned = chain(
                &OpInput {
                    op: OpId(operation.id().to_owned()),
                    tool: ToolId(tool.into()),
                    chart: &target.frame.chart(),
                    region: None,
                    pattern: &pattern,
                    policy: &target.frame.policy(),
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
                links,
            )?;
            planned.spindle_rpm = Some(rpm);
            planned
                .record
                .leads
                .extend(lead_record.iter().flat_map(LeadRecord::outcomes));
            Ok(planned)
        })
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
) -> Result<Vec<(Vec<String>, Vec<Point3>)>, String> {
    if let Some(chains) = geometry["trace_chains"].as_array() {
        return chains
            .iter()
            .map(|chain| {
                let points: Vec<[f64; 3]> = serde_json::from_value(chain["model_points"].clone())
                    .map_err(|err| format!("Trace guide: {err}"))?;
                let edges: Vec<String> = serde_json::from_value(chain["edges"].clone())
                    .map_err(|err| err.to_string())?;
                Ok((
                    edges,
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
        .map(|edge| {
            match edge {
                Value::String(id) => id.strip_prefix("edge-").unwrap_or(id).parse().ok(),
                other => other.as_u64(),
            }
            .ok_or("Invalid trace edge ID")
        })
        .collect::<Result<_, _>>()?;
    if edges.is_empty() {
        return Err("Pick the edges to trace".into());
    }
    let mut chains: Vec<(Vec<String>, Vec<Point3>)> = Vec::new();
    for edge in edges {
        let points: Vec<Point3> = part.mesh["edges"]
            .get(edge as usize)
            .and_then(Value::as_array)
            .ok_or("A picked edge is not in the part")?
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
            return Err("A picked edge has no usable geometry".into());
        }
        let near = |a: Point3, b: Point3| a.distance(b) <= CHAIN_GAP_MM;
        if let Some((names, chain)) = chains.last_mut() {
            // A lone first edge may have been drawn the other way.
            let (first, last) = (points[0], points[points.len() - 1]);
            if names.len() == 1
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
                names.push(edge.to_string());
                continue;
            }
        }
        chains.push((vec![edge.to_string()], points));
    }
    Ok(chains)
}

#[cfg(test)]
pub(super) mod params_tests;

#[cfg(test)]
mod tests;
