//! Read-only fixed-index coverage suggestions for a resolved job setup.

use chipwise_camcore::select::{Selection, Target};
use chipwise_contact::{ClearanceScene, ObstacleKind};
use chipwise_geom::FaceId;

pub use chipwise_ops_rotary::auto_index::{AutoIndexOptions, AutoIndexReport};

use crate::{Part, Planned, catalogs, engine::environment};

/// Suggest fixed indexes for a tool from the job's effective catalog.
///
/// `setup_id` identifies the physical mount in the resolved job. All fixture
/// envelopes in that setup are included because the suggestions have no
/// assigned operation. An absent face list selects the entire part.
pub fn suggest_for_job(
    part: &Part,
    planned: &Planned,
    setup_id: &str,
    tool_id: &str,
    faces: Option<Vec<FaceId>>,
    options: &AutoIndexOptions,
) -> Result<AutoIndexReport, String> {
    let job = &planned.job;
    let setup = planned.plan["setups"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|setup| setup["id"] == setup_id)
        .ok_or_else(|| format!("Unknown setup {setup_id:?}"))?;
    let machine = environment::machine_model(catalogs::machine_profile(&job.machine)?)?;
    let mount = environment::setup_mount(setup)?;
    let library = environment::import_library(&catalogs::job_library(job)?)?;
    let tool = library
        .tools
        .iter()
        .find(|tool| tool.id == tool_id)
        .ok_or_else(|| format!("Tool {tool_id:?} is outside the effective catalog"))?;
    let assembly = environment::assembly_for_machine(&library, tool, &machine)?;
    let part = environment::part_mesh(part)?;
    let fixtures = environment::collect_fixture_meshes(setup, |_| true)?;
    let mut scene = ClearanceScene::new();
    scene
        .add_part("part", &part, 0.0, 0.0)
        .map_err(|error| error.to_string())?;
    for fixture in &fixtures {
        scene
            .add_mesh(&fixture.name, ObstacleKind::Fixture, &fixture.mesh, 0.0)
            .map_err(|error| error.to_string())?;
    }
    let selection = Selection {
        target: faces.map_or(Target::WholePart, Target::Faces),
        ..Selection::default()
    };
    chipwise_ops_rotary::auto_index::suggest(
        &part, &scene, &assembly, &machine, &mount, &selection, options,
    )
    .map_err(|error| format!("Setup {setup_id}, tool {tool_id}: {error}"))
}
