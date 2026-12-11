//! Adapt a native workbench operation and its stock to the part-frame oracle.

use std::collections::{BTreeMap, BTreeSet, btree_map::Entry};

use chipwise_cam::{
    Operation, Part, Planned, effective_tool_library,
    engine::environment::{fixture_meshes, import_library, part_mesh, tool_definition},
};
use chipwise_camcheck::{
    Case, Fixture, Operation as OracleOperation, RunOptions, ToolDefinition, gate::Gate, run_case,
};
use chipwise_dexel::stock::StockShape;
use chipwise_geom::{FaceId, TriMesh};
use chipwise_toolpath::{Span, Toolpath};

use crate::geometry;

fn point_count(path: &Toolpath) -> usize {
    // Count the initial point, then the specified endpoint or hole target
    // per move. With sampled spans the shared boundary is counted once.
    let endpoints: usize = path
        .spans
        .iter()
        .map(|span| match span {
            Span::ConstantAxis { moves, .. } => moves.len(),
            Span::Simultaneous { samples, .. } => samples.len().saturating_sub(1),
            Span::Cycle { holes, .. } => holes.len(),
            Span::Spline { .. } | Span::Reposition { .. } => 1,
            Span::Event(_) => 0,
        })
        .sum();
    endpoints + usize::from(path.start_pose().is_some())
}

pub(super) fn evaluate(
    part: &Part,
    planned: &Planned,
    operation: &Operation,
    path: &Toolpath,
) -> Result<Vec<Gate>, String> {
    let case = operation_case(part, planned, operation, path)?;
    // The setup envelope does not capture stock removed by earlier cuts.
    // A replay starting at that envelope would misstate deviation and collisions.
    if has_prior_cut(planned, operation) {
        return Err("Incoming cut stock is unavailable for this operation".into());
    }
    let options = RunOptions {
        run_mutations: false,
        point_count: Some(point_count(path)),
        ..RunOptions::default()
    };
    let next = run_case(&case, &options).map_err(|error| error.to_string())?;
    Ok(next.gates)
}

pub(super) fn operation_case(
    part: &Part,
    planned: &Planned,
    operation: &Operation,
    path: &Toolpath,
) -> Result<Case, String> {
    let setup = geometry::display_setup(planned, Some(&operation.setup))?;
    let stock = planned.job.stock.bounds(part.bbox)?;
    let mesh = part_mesh(part)?;
    let mut case = Case::from_mesh(
        &operation.id,
        &operation.name,
        mesh,
        match planned.job.stock.bar(part.bbox)? {
            Some(bar) => StockShape::Cylinder {
                start: bar.start,
                end: bar.end,
                radius: bar.radius,
            },
            None => StockShape::Box {
                min: stock.min,
                max: stock.max,
            },
        },
    );
    case.tolerance_mm = planned.job.finish_tolerance_mm;
    if let Some(volumes) = planned
        .programs
        .iter()
        .find_map(|setup| setup.authorized_removal.get(&operation.id))
    {
        case.authorized_removal
            .insert(operation.id.clone(), volumes.clone());
    }
    case.fixtures = fixture_meshes(setup, &[&operation.id])?
        .into_iter()
        .map(|fixture| Fixture {
            name: fixture.name,
            mesh: fixture.mesh,
        })
        .collect();
    let library = import_library(&effective_tool_library(&planned.job)?)?;
    case.tools = vec![tool(&library, operation, &path.tool.0)?];
    case.operations = vec![oracle_operation(
        &mut case.face_sets,
        &case.part,
        operation,
        path,
        planned
            .programs
            .iter()
            .find_map(|setup| setup.allowances.get(&operation.id).copied())
            .unwrap_or(0.0),
    )];
    Ok(case)
}

fn oracle_operation(
    face_sets: &mut BTreeMap<String, BTreeSet<FaceId>>,
    mesh: &TriMesh,
    operation: &Operation,
    path: &Toolpath,
    allowance_mm: f64,
) -> OracleOperation {
    let mut face_targets = Vec::new();
    let authored = operation
        .targets
        .iter()
        .flat_map(|targets| &targets.faces)
        .copied();
    let swarf = operation.readouts["swarfDeviation"]["passes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|pass| pass["face"].as_u64());
    let prismatic = ["floorFinish", "wallFinish"].into_iter().flat_map(|kind| {
        operation.readouts[kind]["faces"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(serde_json::Value::as_u64)
    });
    for id in authored.chain(swarf).chain(prismatic) {
        let Ok(id) = u32::try_from(id) else {
            continue;
        };
        let id = FaceId(id);
        if mesh.face_of().contains(&id) {
            let name = format!("face-{}", id.0);
            if let Entry::Vacant(entry) = face_sets.entry(name.clone()) {
                entry.insert(BTreeSet::from([id]));
                face_targets.push(name);
            }
        }
    }
    OracleOperation {
        path: path.clone(),
        allowance_mm,
        target_faces: face_targets,
    }
}

fn tool(
    library: &chipwise_tools::Library,
    operation: &Operation,
    id: &str,
) -> Result<ToolDefinition, String> {
    let definition = tool_definition(library, operation, id)?;
    Ok(ToolDefinition {
        tool_number: definition
            .number
            .ok_or_else(|| format!("Tool {id} has no tool number"))?,
        holder: library.holder_for(&definition).cloned(),
        definition,
    })
}

fn has_prior_cut(planned: &Planned, operation: &Operation) -> bool {
    for setup in &planned.programs {
        for path in &setup.toolpaths {
            if planned.operation_of(&path.op.0) == operation.id {
                return false;
            }
            if path.cutting_length() > 0. {
                return true;
            }
        }
        if setup.setup == operation.setup {
            break;
        }
    }
    false
}
