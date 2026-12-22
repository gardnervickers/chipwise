//! A pocket wrapped around the rotary axis that carries the part.

use chipwise_camcore::{
    axis::SolverAxes,
    pipeline::{CollisionResponse, MoveFeeds, OpInput},
};
use chipwise_geom::{
    FaceId, Point2, Point3, Unit3, Vec3,
    plane2d::{Contour2, Region2, Seg2},
};
use chipwise_ops_rotary::wrapped::{WrapFrame, WrappedFloor, WrappedPocket, pocket};
use chipwise_toolpath::{OpId, ToolId};
use serde::Deserialize;

use super::spec::params::{
    FEED, LEAVE_FLOORS, LEAVE_WALLS, PLUNGE, Param, SPINDLE_RPM, STEPDOWN, STEPOVER,
};
use super::spec::targets::FLOOR_FACE_TOLERANCE_MM;
use super::{NextPlanError, NextPlanInput, NextPlanner, PlanChain, PlannedOperation, environment};
use crate::intent::{
    RotaryBoundary, RotaryFrame, WrappedFloorIntent, WrappedPocketIntent, WrappedScope,
};
use crate::operation_targets::{ResolvedChains, picked_rotary_faces};

/// Ramp into each level no steeper than this.
const RAMP_ANGLE_DEG: f64 = 5.0;
/// Angular tolerance for holding the tool radial, in radians.
const REACH_TOLERANCE_RAD: f64 = 1e-6;

mod openings;
pub(crate) mod selection;
mod support;

pub(super) struct Planner;

/// Authored chart loops: each loop is a closed list of `[axial, arc]`
/// points in millimetres, arc measured on the reference cylinder.
fn region(loops: Vec<Vec<[f64; 2]>>) -> Result<Region2, String> {
    if loops.is_empty() {
        return Err("The wrapped pocket region has no boundary loops.".into());
    }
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
fn cylinder_face(part: &crate::Part, face: FaceId) -> Result<(Point3, Unit3, f64), String> {
    let record = part.analysis["faces"]
        .as_array()
        .and_then(|faces| {
            faces
                .iter()
                .find(|record| record["id"].as_u64() == Some(u64::from(face.0)))
        })
        .ok_or("The picked face is no longer in the model. Re-pick it.")?;
    cylinder(record)
}

fn cylinder(record: &serde_json::Value) -> Result<(Point3, Unit3, f64), String> {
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

#[derive(Deserialize)]
struct PocketGeometry {
    wrap_face: Option<FaceId>,
    wrap_radius_mm: Option<f64>,
    top_level_mm: Option<f64>,
    floor_level_mm: Option<f64>,
    around: Option<bool>,
    region: Option<Vec<Vec<[f64; 2]>>>,
    #[serde(default)]
    trim_defined: bool,
    floor_paths: Option<Vec<Vec<Point3>>>,
    floor_support: Option<Vec<crate::GeometryChain>>,
    floor_trims: Option<Vec<Option<ResolvedChains>>>,
}

fn resolve_floors(
    input: &NextPlanInput<'_>,
    frame: &WrapFrame,
    mut authored: PocketGeometry,
) -> Result<Vec<WrappedFloorIntent>, NextPlanError> {
    let invalid = |message: String| super::input_error(input.operation, message);
    let geometry = input.geometry;
    let faces: Vec<_> = picked_rotary_faces(geometry)
        .map_err(invalid)?
        .into_iter()
        .map(FaceId)
        .collect();
    let mut resolved = ResolvedChains::read(geometry).map_err(invalid)?;
    let project = |trim: &mut ResolvedChains| {
        trim.project(input.part, frame, input.job().finish_tolerance_mm())
            .map_err(invalid)
    };
    if let Some(trim) = &mut resolved {
        project(trim)?;
    }
    if let ([face], Some(paths)) = (
        faces.as_slice(),
        authored.floor_paths.take_if(|_| faces.len() == 1),
    ) {
        let chains = input.part.face_chains(face.0 as usize).map_err(invalid)?;
        let mut trim = ResolvedChains { chains, paths };
        project(&mut trim)?;
        authored.floor_paths = Some(trim.paths);
    }
    let paths = resolved.as_ref().map(|resolved| resolved.paths.as_slice());
    let floor_paths = authored.floor_paths.as_deref();
    let floor_loops = |paths: &[Vec<Point3>]| {
        frame
            .floor_loops(paths, FLOOR_FACE_TOLERANCE_MM)
            .map_err(|error| match error {
                chipwise_ops_rotary::wrapped::WrapError::OffCylinder { deviation_mm, .. } => {
                    invalid(format!(
                        "Floor edges need one radius (off by {:.3} mm). Pick a rim or floor face.",
                        deviation_mm.abs()
                    ))
                }
                _ => invalid(error.to_string()),
            })
    };
    let selected_trims = authored.trim_defined
        || input
            .operation
            .targets()
            .is_some_and(|t| !t.chains.is_empty() || t.chain_source.is_some());
    let whole_floor = |face, paths: &[Vec<Point3>]| {
        let floor = floor_loops(paths)?;
        if selected_trims {
            return Ok(floor);
        }
        openings::span(input, frame, face, paths, floor).map_err(invalid)
    };
    let to_floor = |floor: WrappedFloor, faces, chains, slot_ends| WrappedFloorIntent {
        scope: WrappedScope::Faces,
        faces,
        boundary: RotaryBoundary {
            region: floor.region,
            around: floor.around,
            chains,
        },
        floor_level_mm: floor.level,
        slot_ends,
    };
    if authored.trim_defined
        && (paths.is_none() || authored.floor_support.is_some() || faces.len() != 1)
    {
        return Err(invalid(
            "Expected complete wrapped trims naming one floor.".into(),
        ));
    }
    if authored.floor_support.is_some()
        && (faces.len() != 1 || paths.is_none() || floor_paths.is_none())
    {
        return Err(invalid("Missing wrapped limit or floor trims.".into()));
    }
    if let Some(mut trims) = authored.floor_trims {
        if faces.len() < 2
            || trims.len() != faces.len()
            || resolved.is_some()
            || floor_paths.is_some()
            || authored.region.is_some()
            || authored.floor_level_mm.is_some()
            || authored.around.is_some()
        {
            return Err(invalid(
                "Each picked wrapped pocket must keep its own floor trims.".into(),
            ));
        }
        for trim in trims.iter_mut().flatten() {
            project(trim)?;
        }
        // A rounded slot has exactly one cylindrical floor and two
        // geometrically matched half-discs. Three independent cylinders
        // cannot satisfy this test. Never group picks by count alone.
        if let [Some(a), Some(b), Some(c)] = trims.as_slice()
            && let Ok((mut floor, ends)) = frame.rounded_slot(
                &[a.paths[0].clone(), b.paths[0].clone(), c.paths[0].clone()],
                FLOOR_FACE_TOLERANCE_MM,
            )
        {
            // The pads must remain complete. A gap in the cylinder may
            // change where we can cut, never where either end is.
            for (face, trim) in faces.iter().zip([a, b, c]) {
                if trim.paths.len() > 1 {
                    let actual = whole_floor(*face, &trim.paths)?;
                    if actual.around
                        || actual.region.components().len() != 1
                        || actual.region.components()[0].outer != floor.region.components()[0].outer
                    {
                        return Err(invalid("Only the cylindrical floor can contain inner trims between rounded ends.".into()));
                    }
                    floor.region = actual.region;
                }
            }
            let chains = trims.into_iter().flatten().flat_map(|t| t.chains).collect();
            return Ok(vec![to_floor(floor, faces, chains, Some(ends))]);
        }
        // A list of sampled tracks by itself carries no authority to
        // join surfaces. Require the current, complete placed face picks.
        let complete = faces.iter().zip(&trims).all(|(face, trim)| {
            trim.as_ref().is_some_and(|trim| {
                input
                    .part
                    .face_chains(face.0 as usize)
                    .is_ok_and(|actual| actual == trim.chains)
            })
        });
        let source = input
            .part
            .model
            .as_ref()
            .filter(|_| complete && !selected_trims)
            .map(|_| crate::region::Source::new(input.part))
            .transpose()
            .map_err(invalid)?;
        let groups = support::patches(source.as_ref(), &faces, frame).map_err(invalid)?;
        let mut by_face: std::collections::BTreeMap<_, _> =
            faces.iter().copied().zip(trims).collect();
        let floors = groups
            .into_iter()
            .map(|group| {
                if group.len() > 1 {
                    let floor = support::joined(input, source.as_ref().unwrap(), &group, frame)
                        .map_err(invalid)?;
                    let chains = group
                        .iter()
                        .filter_map(|face| by_face.remove(face).flatten())
                        .flat_map(|trim| trim.chains)
                        .collect();
                    return Ok(to_floor(floor, group, chains, None));
                }
                let face = group[0];
                let trims = by_face.remove(&face).flatten();
                let (floor, chains) = match trims {
                    None => (
                        frame
                            .floor_face(
                                input.part_mesh().map_err(invalid)?,
                                face,
                                FLOOR_FACE_TOLERANCE_MM,
                            )
                            .map_err(|error| invalid(error.to_string()))?,
                        Vec::new(),
                    ),
                    Some(trims) => (whole_floor(face, &trims.paths)?, trims.chains),
                };
                Ok(to_floor(floor, vec![face], chains, None))
            })
            .collect::<Result<Vec<_>, _>>();
        if floors.is_err()
            && let [a, b] = faces.as_slice()
        {
            let slots = selection::wrapped_ends(input.part);
            for (floor, end) in [(a, b), (b, a)] {
                if let Some(slot) = slots.get(&(floor.0 as usize))
                    && slot.faces.contains(&(end.0 as usize))
                {
                    return Err(invalid(format!(
                        "One rounded end is missing. Select both tangent ends with a Ø{:.3} mm flat end mill, or the cylindrical floor alone.",
                        slot.diameter_mm
                    )));
                }
            }
        }
        return floors;
    }
    let mut scope = if authored.region.is_some() {
        WrappedScope::Chart
    } else if faces.is_empty() || selected_trims {
        WrappedScope::Trims
    } else {
        WrappedScope::Faces
    };
    let floor = if let Some(loops) = authored.region {
        if !faces.is_empty() || paths.is_some() || floor_paths.is_some() {
            return Err(invalid(
                "Choose either picked STEP geometry or an authored pocket region.".into(),
            ));
        }
        WrappedFloor {
            region: region(loops).map_err(invalid)?,
            level: authored
                .floor_level_mm
                .ok_or_else(|| invalid("Give the pocket floor as floor_level_mm".into()))?,
            around: authored.around.unwrap_or(false),
        }
    } else {
        if authored.floor_level_mm.is_some() || authored.around.is_some() {
            return Err(invalid(
                "A chart floor level and full turn flag require an authored pocket region.".into(),
            ));
        }
        match (faces.as_slice(), paths, floor_paths) {
            ([], Some(paths), None) => floor_loops(paths)?,
            ([face], Some(paths), None) => whole_floor(*face, paths)?,
            ([face], None, None) => frame
                .floor_face(
                    input.part_mesh().map_err(invalid)?,
                    *face,
                    FLOOR_FACE_TOLERANCE_MM,
                )
                .map_err(|error| invalid(error.to_string()))?,
            ([face], Some(boundary), Some(trims)) => {
                let mut floor = floor_loops(trims)?;
                let (boundary, around) = frame
                    .project_loops(boundary)
                    .map_err(|error| invalid(error.to_string()))?;
                if let Some(chains) = authored.floor_support {
                    if chains.len() != trims.len()
                        || input.part.face_chains(face.0 as usize).map_err(invalid)? != chains
                    {
                        return Err(invalid(
                            "The support no longer matches the selected floor.".into(),
                        ));
                    }
                    scope = WrappedScope::Limited {
                        support: RotaryBoundary {
                            chains,
                            region: floor.region.clone(),
                            around: floor.around,
                        },
                        limit: RotaryBoundary {
                            chains: resolved.as_ref().unwrap().chains.clone(),
                            region: boundary.clone(),
                            around,
                        },
                    };
                    floor = openings::span(input, frame, *face, trims, floor).map_err(invalid)?;
                } else {
                    scope = if selected_trims {
                        WrappedScope::Trims
                    } else {
                        WrappedScope::UnresolvedTrimRole
                    };
                }
                // Use the authored branch to keep a seam crossing local,
                // including when the selected floor runs a full turn.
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
                floor
            }
            _ => {
                return Err(invalid(
                    "Wrapped pocket needs a floor or a closed region.".into(),
                ));
            }
        }
    };
    let mut target = to_floor(
        floor,
        faces,
        resolved.map_or_else(Vec::new, |resolved| resolved.chains),
        None,
    );
    target.scope = scope;
    Ok(vec![target])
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
        let authored = PocketGeometry::deserialize(geometry)
            .map_err(|error| invalid(format!("Invalid wrapped pocket geometry: {error}")))?;
        let frame = match (authored.wrap_face, authored.wrap_radius_mm) {
            (Some(_), Some(_)) => {
                return Err(invalid("Choose one wrap cylinder reference.".into()));
            }
            (Some(face), None) => {
                let (origin, axis, radius) = cylinder_face(input.part, face).map_err(invalid)?;
                WrapFrame::on_cylinder(origin, axis, radius, seam)
            }
            (None, Some(radius)) => WrapFrame::about_part_rotary(&machine, &mount, radius, seam),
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
        // A face-defined wrap follows the same physical rotary line, even
        // when the cylinder's parametrization gives its axis the other sense.
        if authored.wrap_face.is_some() {
            let about = WrapFrame::about_part_rotary(&machine, &mount, frame.radius(), seam)
                .map_err(|error| invalid(error.to_string()))?;
            if (about.axis().angle_to(&frame.axis()) > REACH_TOLERANCE_RAD
                && about.axis().angle_to(&-frame.axis()) > REACH_TOLERANCE_RAD)
                || about.cylindrical(frame.origin()).1 > FLOOR_FACE_TOLERANCE_MM
            {
                return Err(invalid(
                    "The wrap cylinder is not coaxial with the rotary that carries the part".into(),
                ));
            }
        }
        let wrap_face = authored.wrap_face;
        let top_level_mm = authored.top_level_mm.unwrap_or(0.0);
        let floors = resolve_floors(&input, &frame, authored)?;
        for floor in &floors {
            let bounds = floor.boundary.region.bounds();
            frame
                .check_reachable(
                    &machine,
                    &mount,
                    bounds.min.y..=bounds.max.y,
                    REACH_TOLERANCE_RAD,
                )
                .map_err(|error| invalid(error.to_string()))?;
        }
        let stepdown = required(&STEPDOWN)?;
        let stepover = required(&STEPOVER)?;
        let allowance = |param: &Param<f64>| {
            let requested = param
                .get(operation.overrides())
                .or_else(|| param.get_resolved(operation.params()))
                .or_else(|| param.get(calculated));
            match requested {
                None => Ok(crate::operation_settings::NO_STOCK_ALLOWANCE_MM),
                Some(value) => param
                    .decode(Some(value))
                    .filter(|mm| *mm >= 0.0)
                    .ok_or_else(|| {
                        invalid(format!("{} must be finite and nonnegative.", param.label()))
                    }),
            }
        };
        let intent = WrappedPocketIntent {
            frame: RotaryFrame::resolved(&frame, seam),
            wrap_face,
            floors,
            top_level_mm,
            wall_allowance_mm: allowance(&LEAVE_WALLS)?,
            floor_allowance_mm: allowance(&LEAVE_FLOORS)?,
        };
        input.plan_intent(tool, intent, chain, |target| {
            let frame = target
                .frame
                .wrap()
                .map_err(|err| invalid(err.to_string()))?;
            // Apply the stock once to the actual cutting levels. On a
            // cylinder this raises the radius, on a tangent pad it raises
            // the plane along its own normal. Preserve any step between
            // them and let the pattern resolve the cutter fit at each level.
            let mut pockets = Vec::with_capacity(target.floors.len());
            for floor in &target.floors {
                let final_level = floor.floor_level_mm + target.floor_allowance_mm;
                let slot_ends = floor.slot_ends.map(|mut ends| {
                    ends.level += target.floor_allowance_mm;
                    ends
                });
                if final_level >= target.top_level_mm
                    || slot_ends.is_some_and(|ends| ends.level >= target.top_level_mm)
                {
                    return Err(invalid(
                        "Leave on floors must be smaller than the depth of every selected floor and rounded end.".into(),
                    ));
                }
                pockets.push(WrappedPocket {
                    region: floor.boundary.region.clone(),
                    start_level: target.top_level_mm,
                    final_level,
                    stepdown,
                    stepover,
                    wall_allowance: target.wall_allowance_mm,
                    ramp_angle: RAMP_ANGLE_DEG.to_radians(),
                    wall_pass: true,
                    cut_feed_mm_min: feed,
                    around: floor.boundary.around,
                    slot_ends,
                });
            }
            let depth = pockets.iter().map(|p| p.final_level).reduce(f64::min)
                .ok_or_else(|| invalid("No wrapped floors selected.".into()))?;
            let pattern = pocket::WrappedPockets(pockets);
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
