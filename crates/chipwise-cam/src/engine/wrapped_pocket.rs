//! A pocket wrapped around the rotary axis that carries the part.

use chipwise_camcore::{
    axis::SolverAxes,
    pipeline::{CollisionResponse, MoveFeeds, OpInput},
};
use chipwise_geom::{
    Point2, Point3, Unit3, Vec3,
    plane2d::{Contour2, Region2, Seg2},
};
use chipwise_ops_rotary::wrapped::{WrapFrame, WrappedFloor, WrappedPocket, pocket};
use chipwise_toolpath::{OpId, ToolId};
use serde_json::Value;

use super::spec::params::{FEED, LEAVE_WALLS, PLUNGE, Param, SPINDLE_RPM, STEPDOWN, STEPOVER};
use super::{NextPlanError, NextPlanInput, NextPlanner, PlanChain, PlannedOperation, environment};
use crate::intent::{RotaryBoundary, RotaryFrame, WrappedPocketIntent};

/// Ramp into each level no steeper than this.
const RAMP_ANGLE_DEG: f64 = 5.0;
/// Angular tolerance for holding the tool radial, in radians.
const REACH_TOLERANCE_RAD: f64 = 1e-6;
/// A picked floor face's outline must lie this close to a coaxial cylinder, in millimetres.
const FLOOR_FACE_TOLERANCE_MM: f64 = 0.01;

pub(super) struct Planner;

/// Authored chart loops: each loop is a closed list of `[axial, arc]`
/// points in millimetres, arc measured on the reference cylinder.
fn region(geometry: &Value) -> Result<Region2, String> {
    let loops: Vec<Vec<[f64; 2]>> = serde_json::from_value(geometry["region"].clone())
        .map_err(|error| format!("Wrapped pocket region: {error}"))?;
    let contours = loops
        .into_iter()
        .map(|points| {
            let points: Vec<_> = points.into_iter().map(Point2::from_array).collect();
            let segments = (0..points.len())
                .map(|i| Seg2::Line {
                    from: points[i],
                    to: points[(i + 1) % points.len()],
                })
                .filter(|segment| segment.from() != segment.to())
                .collect();
            Contour2::new(segments, true, 1e-9).map_err(|error| error.to_string())
        })
        .collect::<Result<Vec<_>, _>>()?;
    Region2::from_contours(contours, 1e-9).map_err(|error| error.to_string())
}

/// The analytic cylinder of a STEP face, from the part analysis.
fn cylinder_face(part: &crate::Part, face: u64) -> Result<(Point3, Unit3, f64), String> {
    let record = part.analysis["faces"]
        .as_array()
        .and_then(|faces| {
            faces
                .iter()
                .find(|record| record["id"].as_u64() == Some(face))
        })
        .ok_or("The picked face is no longer in the model. Re-pick it.")?;
    if record["kind"] != "cylinder" {
        return Err("The picked face is not a cylinder to wrap on".into());
    }
    let vector = |key: &str| -> Result<Vec3, String> {
        let [x, y, z]: [f64; 3] = serde_json::from_value(record[key].clone())
            .map_err(|error| format!("The picked face's {key}: {error}"))?;
        Ok(Vec3::new(x, y, z))
    };
    let axis = Unit3::new(vector("direction")?).ok_or("The picked face has no cylinder axis")?;
    let radius = record["radius"]
        .as_f64()
        .filter(|radius| radius.is_finite() && *radius > 0.0)
        .ok_or("The picked face has no cylinder radius")?;
    Ok((vector("origin")?, axis, radius))
}

impl NextPlanner for Planner {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        let operation = input.operation;
        let invalid = |message: String| super::input_error(operation, message);
        let tool = input.require_tool_id("Select a cutter for this wrapped pocket")?;
        let calculated = operation.calculated();
        let number = |param: &Param<f64>| {
            param.first_number([
                operation.overrides().get(param.key()),
                param.get_resolved(&operation.params()),
                param.get(calculated),
            ])
        };
        let required = |param: &Param<f64>| {
            number(param)
                .ok_or_else(|| invalid(format!("Wrapped pocket requires a finite {}", param.key())))
        };
        let feed = required(&FEED)?;
        let plunge = required(&PLUNGE)?;
        let rpm = required(&SPINDLE_RPM)?;
        if feed <= 0.0 || plunge <= 0.0 || rpm <= 0.0 {
            return Err(invalid(
                "Wrapped pocket feeds and spindle speed must be positive".into(),
            ));
        }
        let geometry = input.geometry;

        // The wrap turns about the rotary that carries the part, so the
        // machine model includes it even on a controller without TCP.
        let machine = input.job().machine_model().map_err(invalid)?;
        let mount = environment::setup_mount(input.resolved_setup).map_err(invalid)?;
        // Arc zero faces the spindle at the setup's home orientation.
        let [x, y, z] = [8, 9, 10].map(|i| mount.work_from_part[i]);
        let seam = Unit3::new(Vec3::new(x, y, z))
            .ok_or_else(|| invalid("The setup has no spindle direction".into()))?;
        let frame = match (
            geometry["wrap_face"].as_u64(),
            geometry["wrap_radius_mm"].as_f64(),
        ) {
            (Some(face), _) => {
                let (origin, axis, radius) = cylinder_face(input.part, face).map_err(invalid)?;
                WrapFrame::on_cylinder(origin, axis, radius, seam)
            }
            (None, Some(radius)) => WrapFrame::about_part_rotary(&machine, &mount, radius, seam),
            // Bar stock gives the reference cylinder its radius.
            (None, None) => match input.stock.bar(input.part.bbox).map_err(invalid)? {
                Some(bar) => WrapFrame::about_part_rotary(&machine, &mount, bar.radius, seam),
                None => {
                    return Err(invalid(
                        "Give a cylindrical wrap_face, a wrap_radius_mm or bar stock".into(),
                    ));
                }
            },
        }
        .map_err(|error| invalid(error.to_string()))?;
        // The region and floor come from a picked cylindrical floor face, or
        // are given in chart coordinates.
        // A groove with separate half-disc ends can be selected as three
        // whole faces. Never extend a single floor pick beyond its trims.
        let picked = geometry["faces"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let single = match picked {
            [] | [_, _, _] => None,
            [face] => face.as_u64(),
            _ => {
                return Err(invalid(
                    "Pick one groove floor, optionally with its two semicircular end floors."
                        .into(),
                ));
            }
        };
        let chains = geometry
            .get("part_chains")
            .map(|paths| {
                serde_json::from_value::<Vec<Vec<Point3>>>(paths.clone())
                    .map_err(|err| invalid(format!("Invalid wrapped pocket chains: {err}")))
            })
            .transpose()?;
        let mut slot_ends = None;
        let mut floor_faces = Vec::new();
        let WrappedFloor {
            region,
            level: floor,
            around,
        } = match (
            geometry["floor_face"].as_u64().or(single),
            chains.as_deref(),
        ) {
            (None, None) if picked.len() == 3 => {
                let mut loops = vec![];
                for face in picked {
                    let id = face
                        .as_u64()
                        .ok_or_else(|| invalid("Invalid wrapped floor face".into()))?;
                    floor_faces
                        .push(chipwise_geom::FaceId(u32::try_from(id).map_err(|_| {
                            invalid("The picked face is not in the part".into())
                        })?));
                    let wires = input.part.face_chains(id as usize).map_err(invalid)?;
                    let [wire] = wires.as_slice() else {
                        return Err(invalid("Each slot floor must have one boundary.".into()));
                    };
                    loops.push(
                        input
                            .part
                            .resolve_chain(wire)
                            .map_err(invalid)?
                            .into_iter()
                            .map(Point3::from_array)
                            .collect(),
                    );
                }
                let (floor, ends) = frame
                    .rounded_slot(&loops, FLOOR_FACE_TOLERANCE_MM)
                    .map_err(|e| invalid(e.to_string()))?;
                slot_ends = Some(ends);
                floor
            }
            _ if picked.len() == 3 => {
                return Err(invalid(
                    "Pick the three whole slot floors without a separate boundary.".into(),
                ));
            }
            (Some(face), bound) => {
                let face = u32::try_from(face)
                    .map_err(|_| invalid("The picked face is not in the part".into()))?;
                floor_faces.push(chipwise_geom::FaceId(face));
                let wires = input
                    .part
                    .wrapped_floor_chains(face as usize, bound.is_none())
                    .map_err(invalid)?;
                let mut floor = if let Some(wires) = wires {
                    let paths = wires
                        .iter()
                        .map(|wire| {
                            input
                                .part
                                .resolve_chain(wire)
                                .map(|points| points.into_iter().map(Point3::from_array).collect())
                        })
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(invalid)?;
                    frame.floor_loops(&paths, FLOOR_FACE_TOLERANCE_MM)
                } else {
                    frame.floor_face(
                        input.part_mesh().map_err(invalid)?,
                        chipwise_geom::FaceId(face),
                        FLOOR_FACE_TOLERANCE_MM,
                    )
                }
                .map_err(|error| invalid(error.to_string()))?;
                if let Some(paths) = bound {
                    let (boundary, around) = frame
                        .project_loops(paths)
                        .map_err(|error| invalid(error.to_string()))?;
                    // The user boundary sets the chart branch so a seam crossing
                    // stays one local pocket even when the target is a full band.
                    if boundary != floor.region {
                        floor.region = chipwise_camcore::select::intersect_chart_regions(
                            frame.chart(),
                            &boundary,
                            &floor.region,
                            Default::default(),
                        )
                        .map_err(|error| invalid(error.to_string()))?;
                    }
                    if floor.region.components().is_empty() {
                        return Err(invalid(
                            "The selected chains miss the wrapped pocket floor.".into(),
                        ));
                    }
                    floor.around &= around;
                }
                floor
            }
            (None, Some(paths)) => frame
                .floor_loops(paths, FLOOR_FACE_TOLERANCE_MM)
                .map_err(|error| invalid(error.to_string()))?,
            (None, None) => WrappedFloor {
                region: region(geometry).map_err(invalid)?,
                level: geometry["floor_level_mm"]
                    .as_f64()
                    .ok_or_else(|| invalid("Give the pocket floor as floor_level_mm".into()))?,
                around: geometry["around"].as_bool().unwrap_or(false),
            },
        };
        let bounds = region.bounds();
        frame
            .check_reachable(
                &machine,
                &mount,
                bounds.min.y..=bounds.max.y,
                REACH_TOLERANCE_RAD,
            )
            .map_err(|error| invalid(error.to_string()))?;
        // A face-defined wrap must also run about the part's rotary.
        if !machine.rotaries().is_empty() {
            let about = WrapFrame::about_part_rotary(&machine, &mount, frame.radius(), seam);
            if let Ok(about) = about
                && about.axis().angle_to(&frame.axis()) > REACH_TOLERANCE_RAD
                && about.axis().angle_to(&-frame.axis()) > REACH_TOLERANCE_RAD
            {
                return Err(invalid(
                    "The wrap cylinder is not coaxial with the rotary that carries the part".into(),
                ));
            }
        }
        let stepdown = required(&STEPDOWN)?;
        let stepover = required(&STEPOVER)?;
        let intent = WrappedPocketIntent {
            frame: RotaryFrame::resolved(&frame, seam),
            wrap_face: geometry
                .get("wrap_face")
                .filter(|v| !v.is_null())
                .map(|v| {
                    serde_json::from_value(v.clone())
                        .map_err(|_| invalid("Invalid wrap face".into()))
                })
                .transpose()?,
            floor_faces,
            boundary: RotaryBoundary {
                region,
                around,
                chains: super::rotary_finish::resolved_chains(geometry).map_err(invalid)?,
            },
            top_level_mm: geometry["top_level_mm"].as_f64().unwrap_or(0.0),
            floor_level_mm: floor,
            wall_allowance_mm: number(&LEAVE_WALLS).unwrap_or(0.0),
            slot_ends,
        };
        input.plan_intent(tool, intent, chain, |target| {
            let frame = target
                .frame
                .wrap()
                .map_err(|err| invalid(err.to_string()))?;
            let pattern = WrappedPocket {
                region: target.boundary.region.clone(),
                start_level: target.top_level_mm,
                final_level: target.floor_level_mm,
                stepdown,
                stepover,
                wall_allowance: target.wall_allowance_mm,
                ramp_angle: RAMP_ANGLE_DEG.to_radians(),
                wall_pass: true,
                cut_feed_mm_min: feed,
                around: target.boundary.around,
                slot_ends: target.slot_ends,
            };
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
                    depth: target.floor_level_mm,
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
                pocket::link_options(),
            )?;
            planned.spindle_rpm = Some(rpm);
            Ok(planned)
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::trace::params_tests::assert_param_errors;

    #[test]
    fn wrapped_pocket_input_errors() {
        let geometry = json!({
            "region": [[[2., -3.], [10., -3.], [10., 3.], [2., 3.]]],
            "wrap_radius_mm": 10.,
            "floor_level_mm": -1.,
        });
        assert_param_errors(
            &super::Planner,
            &geometry,
            &json!({"calculated": {
                "feed_mm_min": 100., "plunge_mm_min": 50., "spindle_rpm": 1000.,
                "stepdown_mm": 0.5, "stepover_mm": 1.
            }}),
            &[
                (
                    json!({"calculated": {"feed_mm_min": "bad"}}),
                    "test-op: Wrapped pocket requires a finite feed_mm_min",
                ),
                (
                    json!({"calculated": {"spindle_rpm": 0.}}),
                    "test-op: Wrapped pocket feeds and spindle speed must be positive",
                ),
                // The default three-axis machine has no rotary to wrap about.
                (
                    json!({}),
                    "test-op: The machine has no rotary table carrying the part",
                ),
            ],
        );
    }
}
