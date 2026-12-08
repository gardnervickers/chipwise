//! A posted program against the setup's fixtures, as the product replay
//! checks it (#154): each toolpath against the fixtures in place while it
//! runs, with the clearance the setup asks every tool to keep.

use chipwise_cam::engine::environment::box_mesh;
use chipwise_contact::clearance::{ClearanceScene, ObstacleKind, SweepOptions};
use chipwise_cutter::Assembly;
use chipwise_finding::Finding;
use chipwise_geom::Point3;
use chipwise_kinematics::Kinematics;
use chipwise_sim::motion::MotionProgram;
use chipwise_verify::{Context, clearance};
use serde::Deserialize;

/// Contact is judged to this distance, in mm.
const TOLERANCE_MM: f64 = 0.01;
/// Spacing of the swept chords along a move, in mm.
const CHORD_MM: f64 = 2.0;

/// A fixture box in the setup's work frame.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FixtureBox {
    pub(crate) id: String,
    pub(crate) min: [f64; 3],
    pub(crate) max: [f64; 3],
    /// The operation IDs it is in place for; absent for every one.
    pub(crate) operations: Option<Vec<String>>,
}

/// A posted tool's catalog definition and holder.
#[derive(Deserialize)]
pub(crate) struct ToolAssembly {
    pub(crate) number: u32,
    pub(crate) tool: chipwise_tools::Tool,
    pub(crate) holder: Option<chipwise_tools::Holder>,
}

pub(crate) struct FixtureCheck<'a> {
    pub(crate) fixtures: &'a [FixtureBox],
    pub(crate) clearance_mm: f64,
    pub(crate) assemblies: &'a [ToolAssembly],
}

/// Findings for every tool that comes nearer a fixture than the clearance
/// while a toolpath it applies to runs. `operation_ids` names each replay
/// operation index; without them every fixture applies.
pub(crate) fn findings(
    check: &FixtureCheck<'_>,
    machine: &dyn Kinematics,
    motion: &MotionProgram,
    context: &Context<'_>,
    operation_ids: Option<&[&str]>,
) -> Result<Vec<Finding>, String> {
    if check.fixtures.is_empty() {
        return Ok(Vec::new());
    }
    let meshes = check
        .fixtures
        .iter()
        .map(|fixture| {
            box_mesh(
                Point3::from_array(fixture.min),
                Point3::from_array(fixture.max),
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut scene = ClearanceScene::new();
    for (fixture, mesh) in check.fixtures.iter().zip(&meshes) {
        scene
            .add_mesh(&fixture.id, ObstacleKind::Fixture, mesh, 0.0)
            .map_err(|error| error.to_string())?;
    }
    let bounds: Vec<_> = meshes.iter().map(|mesh| mesh.bounds()).collect();
    let options = SweepOptions {
        tolerance: TOLERANCE_MM,
        required_margin: check.clearance_mm,
        ..SweepOptions::default()
    };
    let mut found = Vec::new();
    for (tool, number) in motion.tools.iter().enumerate() {
        let Some(entry) = check
            .assemblies
            .iter()
            .find(|entry| entry.number == *number)
        else {
            continue;
        };
        let assembly = Assembly::from_tool(&entry.tool, entry.holder.as_ref())
            .map_err(|error| format!("T{number}: {error}"))?
            .assembly;
        // The replay runs in the setup's work frame, as the fixtures are.
        let chords = clearance::chords(machine, &motion.moves, tool, CHORD_MM, &|pose| pose)?;
        let bands = assembly.bounding_cylinders();
        let mut contacts =
            clearance::sweep_scene(&scene, &assembly, &chords, options, Some((&bounds, &bands)))
                .map_err(|error| error.to_string())?;
        contacts.retain(|contact| {
            let Some((name, _)) = &contact.witness else {
                return true;
            };
            let op = chords[contact.chord]
                .op
                .zip(operation_ids)
                .and_then(|(index, ids)| ids.get(index).copied());
            check
                .fixtures
                .iter()
                .find(|fixture| &fixture.id == name)
                .and_then(|fixture| fixture.operations.as_ref())
                .zip(op)
                .is_none_or(|(ids, op)| ids.iter().any(|id| id == op))
        });
        found.extend(clearance::fixture_findings(&chords, &contacts, context));
    }
    Ok(found)
}
