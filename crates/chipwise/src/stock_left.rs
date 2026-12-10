//! Whether the job leaves the part finished: the stock its last program
//! leaves on each face of the part.
//!
//! The judgement itself is [chipwise_verify::stock_on_faces]. This module
//! reads from the plan what it is judged against: the finishing toolpath
//! that owns each face and the allowance it leaves there, the sharp inside
//! corners those toolpaths' cutters leave round (found on the part, or
//! named by the toolpath that left them), and the cones drills leave at the
//! bottom of blind holes.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::atomic::AtomicBool,
};

use chipwise_cam::{
    Part, Planned, effective_tool_library,
    engine::environment::{import_library, tool_definition},
    spec::{
        OpKind,
        settings::{LEAVE_FLOORS, LEAVE_WALLS, STOCK_TO_LEAVE},
    },
    verification::threaded_holes,
};
use chipwise_finding::Finding;
use chipwise_sim::verdict::Simulation;
use chipwise_tools::ToolKind;
use chipwise_verify::{
    Context, DrillPoint, Excused, Finish, InsideCorner, ThreadedHole, inside_corners,
    stock_on_faces, threads_not_cut, unresolved_faces,
};
use serde_json::Value;

mod traces;
pub(crate) use traces::Reviews;

use crate::{
    frame::{Frame, Vec3, setup_frame},
    mesh::{face_triangles, part_indices, part_positions, position},
};

/// A drill's point angle when its tool does not say.
const DRILL_POINT_DEG: f64 = 118.0;

/// The toolpath that owns a face when the job ends.
#[derive(serde::Serialize)]
struct Owner {
    op: String,
    allowance: f64,
    /// Radius of its cutter, when the tool is known.
    radius: Option<f64>,
}

fn operations(planned: &Planned) -> impl Iterator<Item = (&Value, &Value)> {
    planned.plan["setups"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|setup| {
            setup["operations"]
                .as_array()
                .into_iter()
                .flatten()
                .map(move |op| (setup, op))
        })
}

fn numbers(value: &Value) -> impl Iterator<Item = usize> + '_ {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|id| usize::try_from(id.as_u64()?).ok())
}

/// The tool each toolpath of the plan runs, by the operation it belongs to.
fn tools(planned: &Planned) -> BTreeMap<&str, chipwise_tools::Tool> {
    let Ok(library) = effective_tool_library(&planned.job).and_then(|value| import_library(&value))
    else {
        return BTreeMap::new();
    };
    planned
        .programs
        .iter()
        .flat_map(|program| &program.toolpaths)
        .filter_map(|path| {
            let id = planned.operation_of(&path.op.0);
            let operation = planned.job.operations.iter().find(|op| op.id == id)?;
            Some((id, tool_definition(&library, operation, &path.tool.0).ok()?))
        })
        .collect()
}

/// Each face's owner, in machining order: the last toolpath that targets
/// the face to bring it to size, which roughing does not. A face a
/// toolpath that did not plan would have cut has no owner, so it may keep
/// only the tolerance.
fn owners(
    planned: &Planned,
    tools: &BTreeMap<&str, chipwise_tools::Tool>,
) -> (BTreeMap<usize, Owner>, BTreeSet<usize>) {
    let mut owners = BTreeMap::new();
    let mut undone = Vec::new();
    // Faces whose toolpath already says what it leaves and why: a fixture
    // in the way, a zone it was told to avoid, a wall it could not reach.
    let mut declared = BTreeSet::new();
    for (_, op) in operations(planned) {
        let (Some(kind), Some(id)) = (OpKind::of(&op["kind"]), op["id"].as_str()) else {
            continue;
        };
        if kind == OpKind::Roughing || op["target_faces"].as_array().is_none_or(Vec::is_empty) {
            continue;
        }
        if op["status"] != "planned" {
            undone.extend(numbers(&op["target_faces"]));
            continue;
        }
        if planned.operation_outcomes.iter().any(|outcome| {
            outcome["id"] == id
                && (outcome.fixture_leftovers().next().is_some()
                    || outcome.avoidance_leftovers().next().is_some()
                    || outcome
                        .wall_leftovers()
                        .any(|leftover| leftover["radiusMm"].is_null()))
        }) {
            declared.extend(numbers(&op["target_faces"]));
            continue;
        }
        let param = |key: &str| {
            let value = &op["params"][key];
            value["value"].as_f64().or(value.as_f64())
        };
        let allowance = [&LEAVE_WALLS, &LEAVE_FLOORS, &STOCK_TO_LEAVE]
            .into_iter()
            .filter_map(|setting| param(setting.native))
            .fold(0.0, f64::max);
        let radius = tools
            .get(id)
            .and_then(|tool| tool.geometry.diameter)
            .map(|diameter| diameter / 2.0);
        for face in numbers(&op["target_faces"]) {
            declared.remove(&face);
            owners.insert(
                face,
                Owner {
                    op: id.to_owned(),
                    allowance,
                    radius,
                },
            );
        }
    }
    for face in undone {
        owners.remove(&face);
    }
    (owners, declared)
}

/// The cone each planned drilling toolpath leaves in each of its blind
/// holes, in the frame `into`.
fn drill_points(
    planned: &Planned,
    tools: &BTreeMap<&str, chipwise_tools::Tool>,
    into: Frame,
) -> Vec<DrillPoint> {
    let mut points = Vec::new();
    for (setup, op) in operations(planned) {
        let Some(tool) = op["id"].as_str().and_then(|id| tools.get(id)) else {
            continue;
        };
        if op["status"] != "planned" || !matches!(tool.kind, ToolKind::Drill | ToolKind::SpotDrill)
        {
            continue;
        }
        let (Ok(frame), Some(bottom), Some(diameter)) = (
            Frame::from_setup(setup),
            op["bottom_z"].as_f64().or(op["depth_z"].as_f64()),
            tool.geometry.diameter,
        ) else {
            continue;
        };
        let axis = into.direction(frame.model_direction([0.0, 0.0, 1.0]));
        for center in op["centers"].as_array().into_iter().flatten() {
            let (Some(x), Some(y)) = (center[0].as_f64(), center[1].as_f64()) else {
                continue;
            };
            points.push(DrillPoint::new(
                into.work(frame.model([x, y, bottom])),
                axis,
                diameter / 2.0,
                tool.geometry.tip_angle.unwrap_or(DRILL_POINT_DEG),
            ));
        }
    }
    points
}

/// The inside corners a toolpath says its cutter leaves round (a slot's
/// square ends, a wall's sharp corners), in the frame `into`: each from the
/// corner's foot up along the tool, with the radius it names.
fn declared_corners(planned: &Planned, into: Frame) -> Vec<InsideCorner> {
    /// Further than any part is tall.
    const UP_MM: f64 = 1.0e4;
    let mut corners = Vec::new();
    for (setup, op) in operations(planned) {
        let (Ok(frame), Some(id)) = (Frame::from_setup(setup), op["id"].as_str()) else {
            continue;
        };
        let outcomes = planned
            .operation_outcomes
            .iter()
            .filter(|outcome| outcome["id"] == id);
        for leftover in outcomes.flat_map(|outcome| outcome.wall_leftovers()) {
            let (Some(radius), Ok(foot)) = (
                leftover["radiusMm"].as_f64(),
                serde_json::from_value::<Vec3>(leftover["xyz"].clone()),
            ) else {
                continue;
            };
            let top = [foot[0], foot[1], foot[2] + UP_MM];
            corners.push(InsideCorner {
                from: into.work(frame.model(foot)),
                to: into.work(frame.model(top)),
                radius,
            });
        }
    }
    corners
}

/// The part's edges between owned faces with their owner's cutter radius,
/// in the frame `into`.
fn finished_edges(
    part: &Part,
    owners: &BTreeMap<usize, Owner>,
    into: Frame,
) -> Vec<(Vec<Vec3>, f64)> {
    let Ok(edge_faces) = part.edge_faces() else {
        return Vec::new();
    };
    part.mesh["edges"]
        .as_array()
        .into_iter()
        .flatten()
        .zip(edge_faces)
        .filter_map(|(edge, faces)| {
            let radius = faces
                .iter()
                .filter_map(|face| owners.get(face)?.radius)
                .reduce(f64::max)?;
            let polyline = edge
                .as_array()?
                .chunks_exact(3)
                .map(|point| position(point).map(|point| into.work(point)))
                .collect::<Result<Vec<_>, _>>()
                .ok()?;
            Some((polyline, radius))
        })
        .collect()
}

/// One finding for each face of the part that keeps stock when `setup`, the
/// job's last, has run, and one note for each face too small to judge. `stock` is that setup's replayed stock, carried
/// through every setup before it, and `context` the replay's.
pub(crate) fn findings(
    part: &Part,
    planned: &Planned,
    setup: &str,
    stock: &Simulation,
    context: &Context<'_>,
    memo: Option<&Reviews>,
    canceled: &AtomicBool,
) -> Result<Vec<Finding>, String> {
    let into = setup_frame(planned, Some(setup))?;
    let tools = tools(planned);
    let (owners, declared) = owners(planned, &tools);
    // A cutter leaves its radius in a corner that runs along its axis, in
    // whichever setup it cut.
    let axes: Vec<Vec3> = planned.plan["setups"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|setup| Frame::from_setup(setup).ok())
        .map(|frame| into.direction(frame.model_direction([0.0, 0.0, 1.0])))
        .collect();
    let Some(mesh) = stock.part() else {
        return Ok(Vec::new());
    };
    let mut corners = inside_corners(mesh, finished_edges(part, &owners, into), &axes);
    corners.extend(declared_corners(planned, into));
    let drill_points = drill_points(planned, &tools, into);
    let input = FaceInputs {
        owners,
        declared,
        corners,
        drill_points,
        areas: face_areas(part),
        threads: threaded_holes(part)
            .into_iter()
            .filter_map(|hole| {
                Some(ThreadedHole {
                    face: *hole.faces.first()?,
                    designation: hole.designation,
                    mouth: into.work(hole.mouth),
                    axis: into.direction(hole.axis),
                    radius: hole.diameter / 2.0,
                    major_radius: hole.major / 2.0,
                    depth: hole.depth,
                })
            })
            .collect(),
        context: *context,
    };
    match memo {
        Some(memo) => memo.findings(stock, &input, canceled),
        None => input.evaluate(stock, canceled),
    }
}

#[derive(serde::Serialize)]
struct FaceInputs<'a> {
    owners: BTreeMap<usize, Owner>,
    declared: BTreeSet<usize>,
    corners: Vec<chipwise_verify::InsideCorner>,
    drill_points: Vec<DrillPoint>,
    areas: Vec<(usize, f64)>,
    /// The holes the part means to be threaded, whatever the job cuts.
    threads: Vec<ThreadedHole>,
    context: Context<'a>,
}

impl FaceInputs<'_> {
    fn evaluate(&self, stock: &Simulation, canceled: &AtomicBool) -> Result<Vec<Finding>, String> {
        let finish = |face: usize| {
            if self.declared.contains(&face) {
                return Some(Finish {
                    op: "",
                    allowance: f64::INFINITY,
                });
            }
            self.owners.get(&face).map(|owner| Finish {
                op: &owner.op,
                allowance: owner.allowance,
            })
        };
        let mut findings = stock_on_faces(
            stock,
            &self.context,
            &finish,
            Excused {
                corners: &self.corners,
                drill_points: &self.drill_points,
            },
            canceled,
        )?;
        // A face too small to judge is said to be, not passed as finished.
        let unresolved =
            unresolved_faces(stock, &self.context, self.areas.iter().copied(), &findings);
        findings.extend(unresolved);
        // A thread is not in the part's faces: it is read from the stock
        // around each hole the part means to be threaded.
        let unthreaded = threads_not_cut(stock, &self.context, &self.threads, &findings);
        findings.extend(unthreaded);
        Ok(findings)
    }
}

/// The area of each face of the part, in mm², from its mesh.
fn face_areas(part: &Part) -> Vec<(usize, f64)> {
    let (Ok(positions), Ok(indices), Ok(faces)) = (
        part_positions(part),
        part_indices(part),
        face_triangles(part),
    ) else {
        return Vec::new();
    };
    faces
        .into_iter()
        .enumerate()
        .map(|(face, [start, count])| {
            let area = indices
                .chunks_exact(3)
                .skip(start)
                .take(count)
                .filter_map(|triangle| {
                    let [a, b, c] = [0, 1, 2].map(|i| positions.get(triangle[i] as usize).copied());
                    let (a, b, c) = (a?, b?, c?);
                    let (u, v): (Vec3, Vec3) = (
                        std::array::from_fn(|i| b[i] - a[i]),
                        std::array::from_fn(|i| c[i] - a[i]),
                    );
                    let cross = [
                        u[1] * v[2] - u[2] * v[1],
                        u[2] * v[0] - u[0] * v[2],
                        u[0] * v[1] - u[1] * v[0],
                    ];
                    Some(crate::frame::dot(cross, cross).sqrt() / 2.0)
                })
                .sum();
            (face, area)
        })
        .collect()
}
