//! Read-only fixed-index coverage suggestions for a resolved job setup.

use chipwise_camcore::select::{Selection, Target};
use chipwise_contact::{ClearanceScene, ObstacleKind};
use chipwise_geom::FaceId;

pub use chipwise_ops_rotary::auto_index::{
    AutoIndexOptions, AutoIndexReport, IndexPartition, IndexVisit, PartitionOptions,
};

use crate::{Part, Planned, catalogs, engine::environment};

/// Planning inputs shared by suggestions and visit plans.
struct JobScene {
    part: chipwise_geom::TriMesh,
    fixtures: Vec<environment::ResolvedFixture>,
    assembly: chipwise_cutter::Assembly,
    machine: chipwise_kinematics::MachineModel,
    mount: chipwise_kinematics::Setup,
}

fn job_scene(
    part: &Part,
    planned: &Planned,
    setup_id: &str,
    tool_id: &str,
) -> Result<JobScene, String> {
    let job = &planned.job;
    let setup = planned.plan["setups"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|setup| setup["id"] == setup_id)
        .ok_or_else(|| format!("Unknown setup {setup_id:?}"))?;
    let machine = catalogs::rotary_machine_model(&job.machine)?;
    let mount = environment::setup_mount(setup)?;
    let library = environment::import_library(&catalogs::job_library(job)?)?;
    let tool = library
        .tools
        .iter()
        .find(|tool| tool.id == tool_id)
        .ok_or_else(|| format!("Tool {tool_id:?} is outside the effective catalog"))?;
    let assembly = environment::assembly_for_machine(&library, tool, &machine)?;
    Ok(JobScene {
        part: environment::part_mesh(part)?,
        fixtures: environment::collect_fixture_meshes(setup, |_| true)?,
        assembly,
        machine,
        mount,
    })
}

impl JobScene {
    fn scene(&self) -> Result<ClearanceScene<'_>, String> {
        let mut scene = ClearanceScene::new();
        scene
            .add_part("part", &self.part, 0.0, 0.0)
            .map_err(|error| error.to_string())?;
        for fixture in &self.fixtures {
            scene
                .add_mesh(&fixture.name, ObstacleKind::Fixture, &fixture.mesh, 0.0)
                .map_err(|error| error.to_string())?;
        }
        Ok(scene)
    }
}

fn selection(faces: Option<Vec<FaceId>>) -> Selection {
    Selection {
        target: faces.map_or(Target::WholePart, Target::Faces),
        ..Selection::default()
    }
}

/// Plan fixed-index visits for a tool: the orientations to use, the faces
/// each one is responsible for and the order with the least rotary travel.
///
/// Each visit is a proposal for one fixed-axis operation. Planning that
/// operation still certifies its toolpath.
pub fn partition_for_job(
    part: &Part,
    planned: &Planned,
    setup_id: &str,
    tool_id: &str,
    faces: Option<Vec<FaceId>>,
    options: &AutoIndexOptions,
    partition: &PartitionOptions,
) -> Result<IndexPartition, String> {
    let scene_inputs = job_scene(part, planned, setup_id, tool_id)?;
    let scene = scene_inputs.scene()?;
    chipwise_ops_rotary::auto_index::partition(
        &scene_inputs.part,
        &scene,
        &scene_inputs.assembly,
        &scene_inputs.machine,
        &scene_inputs.mount,
        &selection(faces),
        options,
        partition,
    )
    .map_err(|error| format!("Setup {setup_id}, tool {tool_id}: {error}"))
}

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
    let scene_inputs = job_scene(part, planned, setup_id, tool_id)?;
    let scene = scene_inputs.scene()?;
    chipwise_ops_rotary::auto_index::suggest(
        &scene_inputs.part,
        &scene,
        &scene_inputs.assembly,
        &scene_inputs.machine,
        &scene_inputs.mount,
        &selection(faces),
        options,
    )
    .map_err(|error| format!("Setup {setup_id}, tool {tool_id}: {error}"))
}
