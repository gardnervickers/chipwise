//! Adapt a native workbench operation and its stock to the part-frame oracle.

use std::collections::{BTreeMap, BTreeSet};

use camlib::motion::{Event, MoveKind, WorkFrame};
use chipwise_cam::{Bounds, Operation, Part, Planned, effective_tool_library};
use chipwise_camcheck::{
    Case, Fixture, Operation as OracleOperation, RunOptions, ToolDefinition, gate::Gate, run_case,
    sweep,
};
use chipwise_geom::{FaceId, FaceInfo, MeshBuildOptions, Point3, SurfaceHint, TriMesh};
use chipwise_sim::stock::StockShape;
use chipwise_toolpath::{Span, Toolpath, from_camlib};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;

use super::{Comparison, Figures};
use crate::{geometry, presentation};

pub(super) fn camlib_figures(planned: &Planned, op: &Operation) -> Figures {
    let Some(setup) = planned
        .programs
        .iter()
        .find(|setup| setup.setup == op.setup)
    else {
        return Figures::default();
    };
    let profile = presentation::libraries()["machines"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|profile| profile["id"] == planned.job.machine);
    let rapid = profile.and_then(|profile| profile["rapid"].as_f64());
    let mut figures = Figures::default();
    let mut points = 0;
    let mut cut = 0.0;
    let mut seconds = 0.0;
    let mut active = false;
    for event in &setup.program.events {
        match event {
            Event::Motion { motion } => {
                active = motion.operation == op.id;
                if !active {
                    continue;
                }
                points += 1;
                let Ok(curve) = motion.curve.prepare(setup.program.machine.tolerance_mm) else {
                    continue;
                };
                let length = curve.length_mm();
                if cuts(motion.kind) {
                    cut += length;
                }
                if let Some(feed) = motion.feed_mm_min.or(rapid).filter(|feed| *feed > 0.) {
                    seconds += 60. * length / feed;
                }
            }
            Event::Dwell { seconds: dwell } if active => seconds += dwell,
            _ => {}
        }
    }
    if points > 0 {
        figures.cycle_time_s = Some(seconds);
        figures.cutting_length_mm = Some(cut);
        figures.point_count = Some(points + 1);
    }
    figures
}

fn cuts(kind: MoveKind) -> bool {
    matches!(
        kind,
        MoveKind::Cut | MoveKind::Lead | MoveKind::Plunge | MoveKind::Tap | MoveKind::Thread
    )
}

pub(super) fn canonical_figures(path: &Toolpath) -> Figures {
    // Count the initial point, then the specified endpoint or hole target
    // per move. With sampled spans the shared boundary is counted once.
    let endpoints: usize = path
        .spans
        .iter()
        .map(|span| match span {
            Span::ConstantAxis { moves, .. } => moves.len(),
            Span::Simultaneous { samples, .. } => samples.len().saturating_sub(1),
            Span::Cycle { holes, .. } => holes.len(),
            Span::Reposition { .. } => 1,
            Span::Event(_) => 0,
        })
        .sum();
    Figures {
        cutting_length_mm: Some(path.cutting_length()),
        point_count: Some(endpoints + usize::from(path.start_pose().is_some())),
        ..Figures::default()
    }
}

pub(super) fn evaluate(
    part: &Part,
    planned: &Planned,
    operation: &Operation,
    path: &Toolpath,
    comparison: &mut Comparison,
) -> Result<Vec<Gate>, String> {
    let setup = geometry::display_setup(planned, Some(&operation.setup))?;
    let [x, y, z] = read(&setup["rotation"], "setup rotation")?;
    let frame = WorkFrame {
        origin_mm: read(&setup["origin_model"], "setup origin")?,
        x,
        y,
        z,
    };
    let stock = to_part(read(&setup["incoming_stock"], "incoming stock")?, &frame);
    let mesh = part_mesh(part)?;
    let mut case = Case::from_mesh(
        &operation.id,
        &operation.name,
        mesh,
        StockShape::Box {
            min: stock.min,
            max: stock.max,
        },
    );
    case.tolerance_mm = planned.job.finish_tolerance_mm;
    case.fixtures = fixtures(setup, &operation.id, &frame)?;
    let library = effective_tool_library(&planned.job)?;
    let library = chipwise_tools::import_default(&library.to_string(), None)
        .map_err(|error| error.to_string())?
        .library;
    case.tools = vec![tool(&library, operation, &path.tool.0)?];
    case.operations = vec![oracle_operation(
        &mut case.face_sets,
        &case.part,
        operation,
        path,
    )];
    comparison.next.cycle_time_s = sweep::motion(&case, sweep::Level::L3)
        .ok()
        .map(|motion| motion.cycle_time_s);

    // The setup envelope does not capture stock removed by earlier cuts.
    // A replay starting at that envelope would misstate deviation and collisions.
    if has_prior_cut(planned, operation) {
        return Err("Incoming cut stock is unavailable for this operation".into());
    }
    let options = RunOptions {
        run_mutations: false,
        point_count: comparison.next.point_count,
        ..RunOptions::default()
    };
    let next = run_case(&case, &options).map_err(|error| error.to_string())?;
    if let Some(metrics) = &next.metrics {
        comparison.next.add_stock_metrics(metrics);
    }
    if let Some(path) = camlib_path(planned, operation, &frame)
        && let Ok(definition) = tool(&library, operation, &path.tool.0)
    {
        case.operations[0].path = path;
        case.tools = vec![definition];
        let options = RunOptions {
            point_count: comparison.camlib.point_count,
            ..options
        };
        if let Ok(baseline) = run_case(&case, &options)
            && let Some(metrics) = &baseline.metrics
        {
            comparison.camlib.add_stock_metrics(metrics);
        }
    }
    Ok(next.gates)
}

fn oracle_operation(
    face_sets: &mut BTreeMap<String, BTreeSet<FaceId>>,
    mesh: &TriMesh,
    operation: &Operation,
    path: &Toolpath,
) -> OracleOperation {
    let allowance = |key: &str| {
        operation
            .calculated
            .as_ref()
            .and_then(|calculated| calculated[key].as_f64())
            .unwrap_or(0.0)
    };
    let wall = allowance("radial_allowance_mm");
    let floor = allowance("bottom_allowance_mm");
    // The oracle accepts one allowance per operation. Evaluate explicitly
    // selected face targets when a single allowance describes them.
    let mut face_targets = Vec::new();
    if let Some(targets) = &operation.targets
        && wall == floor
    {
        for &id in &targets.faces {
            let Ok(id) = u32::try_from(id) else {
                continue;
            };
            let id = FaceId(id);
            if mesh.face_of().contains(&id) {
                let name = format!("face-{}", id.0);
                if !face_sets.contains_key(&name) {
                    face_sets.insert(name.clone(), BTreeSet::from([id]));
                    face_targets.push(name);
                }
            }
        }
    }
    OracleOperation {
        path: path.clone(),
        allowance_mm: if wall == floor { wall } else { 0.0 },
        target_faces: face_targets,
    }
}

fn read<T: DeserializeOwned>(value: &Value, label: &str) -> Result<T, String> {
    T::deserialize(value).map_err(|error| format!("{label}: {error}"))
}

fn part_mesh(part: &Part) -> Result<TriMesh, String> {
    let positions: Vec<f64> = read(&part.mesh["positions"], "STEP mesh positions")?;
    let indices: Vec<u32> = read(&part.mesh["indices"], "STEP mesh indices")?;
    let faces: Vec<[usize; 2]> = read(&part.mesh["faces"], "STEP mesh face ranges")?;
    let (positions, trailing_positions) = positions.as_chunks::<3>();
    let (triangles, trailing_indices) = indices.as_chunks::<3>();
    if !trailing_positions.is_empty() || !trailing_indices.is_empty() {
        return Err("Invalid STEP mesh".into());
    }
    let vertices = positions.iter().copied().map(Point3::from_array).collect();
    let triangles = triangles.to_vec();
    let mut face_of = vec![None; triangles.len()];
    let mut info = Vec::new();
    for (index, [start, count]) in faces.into_iter().enumerate() {
        let id = FaceId(u32::try_from(index).map_err(|_| "Too many STEP mesh faces")?);
        let range = start
            .checked_add(count)
            .ok_or("Invalid STEP mesh face range")?;
        face_of
            .get_mut(start..range)
            .ok_or("STEP mesh face range is out of bounds")?
            .fill(Some(id));
        info.push(FaceInfo {
            id,
            hint: SurfaceHint::Freeform,
        });
    }
    let face_of = face_of
        .into_iter()
        .collect::<Option<Vec<_>>>()
        .ok_or("STEP mesh triangles are missing source faces")?;
    TriMesh::new(
        vertices,
        triangles,
        face_of,
        info,
        MeshBuildOptions {
            drop_degenerate: true,
            weld_tolerance_mm: Some(0.0),
        },
    )
    .map_err(|error| error.to_string())
}

fn to_part(bounds: Bounds, frame: &WorkFrame) -> Bounds {
    // Setup rotations are signed axis permutations.
    let a = frame.to_design(bounds.min);
    let b = frame.to_design(bounds.max);
    Bounds {
        min: std::array::from_fn(|i| a[i].min(b[i])),
        max: std::array::from_fn(|i| a[i].max(b[i])),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ResolvedFixture {
    id: String,
    min: [f64; 3],
    max: [f64; 3],
    applies_to: Value,
}

fn fixtures(setup: &Value, op: &str, frame: &WorkFrame) -> Result<Vec<Fixture>, String> {
    let fixtures: Vec<ResolvedFixture> = read(&setup["fixtures"], "setup fixtures")?;
    fixtures
        .into_iter()
        .filter(|fixture| {
            fixture.applies_to == "all"
                || fixture
                    .applies_to
                    .as_array()
                    .is_some_and(|ids| ids.iter().any(|id| id == op))
        })
        .map(|fixture| {
            let bounds = to_part(
                Bounds {
                    min: fixture.min,
                    max: fixture.max,
                },
                frame,
            );
            Fixture::box_from_bounds(
                fixture.id,
                Point3::from_array(bounds.min),
                Point3::from_array(bounds.max),
            )
            .map_err(|error| error.to_string())
        })
        .collect()
}

fn tool(
    library: &chipwise_tools::Library,
    operation: &Operation,
    id: &str,
) -> Result<ToolDefinition, String> {
    let source = library
        .tools
        .iter()
        .find(|tool| tool.id == id)
        .ok_or_else(|| format!("Tool {id} is missing from the job catalog"))?;
    let mut definition = source.clone();
    if let Some(calculated) = &operation.calculated
        && calculated["tool"] == id
    {
        definition.stickout = calculated["stickout_mm"].as_f64().or(definition.stickout);
    }
    Ok(ToolDefinition {
        tool_number: source
            .number
            .ok_or_else(|| format!("Tool {id} has no tool number"))?,
        holder: library.holder_for(source).cloned(),
        definition,
    })
}

fn has_prior_cut(planned: &Planned, operation: &Operation) -> bool {
    let setups_before: BTreeSet<_> = planned
        .job
        .setups
        .iter()
        .map(|setup| setup.id.as_str())
        .take_while(|id| *id != operation.setup)
        .collect();
    planned.programs.iter().any(|setup| {
        if setup.setup == operation.setup {
            let end = setup
                .motions
                .iter()
                .rposition(|motion| motion.operation == operation.id)
                .unwrap_or(setup.motions.len());
            setup.motions[..end]
                .iter()
                .any(|motion| motion.operation != operation.id && cuts(motion.kind))
        } else {
            setups_before.contains(setup.setup.as_str())
                && setup.motions.iter().any(|motion| cuts(motion.kind))
        }
    })
}

fn camlib_path(planned: &Planned, operation: &Operation, frame: &WorkFrame) -> Option<Toolpath> {
    let setup = planned
        .programs
        .iter()
        .find(|setup| setup.setup == operation.setup)?;
    let events = &setup.program.events;
    let last = events.iter().rposition(
        |event| matches!(event, Event::Motion { motion } if motion.operation == operation.id),
    )?;
    let mut paths = from_camlib(&events[..=last], frame)
        .ok()?
        .into_iter()
        .filter(|path| path.op.0 == operation.id);
    let path = paths.next()?;
    paths.next().is_none().then_some(path)
}
