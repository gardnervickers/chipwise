//! Shared catalog data, adapted to the legacy flat CAM tool and job formats.

use crate::{Job, settings};
use chipwise_kinematics::MachineModel;
use chipwise_tools::{Library, Machine, Tool, ToolKind, import_default};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, path::Path, sync::OnceLock};

const DEFAULT_LIBRARY: &str = include_str!("../../../cam/tools/default-library.json");

fn bundled_machines() -> &'static BTreeMap<String, Machine> {
    static MACHINES: OnceLock<BTreeMap<String, Machine>> = OnceLock::new();
    MACHINES.get_or_init(|| {
        let machines = chipwise_tools::bundled_machines().expect("valid bundled machine profiles");
        let test_profiles = chipwise_kinematics::profiles::NAMES.iter().map(|name| {
            chipwise_kinematics::profiles::named(name)
                .expect("valid bundled kinematics profile")
                .machine()
                .clone()
        });
        machines
            .into_iter()
            .chain(test_profiles)
            .map(|machine| (machine.name.clone(), machine))
            .collect()
    })
}

pub(crate) fn machines() -> Vec<&'static Machine> {
    let mut machines: Vec<_> = bundled_machines()
        .values()
        .chain(
            external_machines()
                .iter()
                .flat_map(|catalog| catalog.machines.values().map(MachineModel::machine)),
        )
        .collect();
    machines.sort_unstable_by(|a, b| a.name.cmp(&b.name));
    machines
}

pub(crate) fn machine_profile(id: &str) -> Result<&'static Machine, String> {
    if let Some(machine) = bundled_machines().get(chipwise_tools::canonical_machine_id(id)) {
        return Ok(machine);
    }
    external_machines()
        .as_ref()
        .map_err(Clone::clone)?
        .machines
        .get(id)
        .map(MachineModel::machine)
        .ok_or_else(|| format!("unknown machine profile {id:?}"))
}

pub(crate) fn machine_model(id: &str) -> Result<MachineModel, String> {
    let definition = machine_profile(id)?;
    if let Ok(catalog) = external_machines()
        && let Some(model) = catalog.machines.get(&definition.name)
    {
        return Ok(model.clone());
    }
    crate::engine::environment::machine_model(definition)
}

/// Only the rotary sign changes the machine's kinematics.
fn job_profile(job: &crate::Job) -> Result<Option<Machine>, String> {
    let Some(sign) = job.machine_overrides.rotary_sign else {
        return Ok(None);
    };
    if sign != 1. && sign != -1. {
        return Err("The rotary's sign must be 1 or -1".into());
    }
    let mut record = machine_profile(&job.machine)?.clone();
    for rotary in record.rotary.iter_mut().chain(record.rotaries.iter_mut()) {
        rotary.sign = sign;
    }
    Ok(Some(record))
}

/// Apply the override to the model with its loaded collision meshes. An
/// external profile's relative mesh paths need its original directory.
fn job_controller(job: &crate::Job, mut model: MachineModel) -> Result<MachineModel, String> {
    job.machine_overrides.validate_corner_blend()?;
    if let Some(blend) = job.machine_overrides.corner_blend_mm {
        model.set_controller_blend(blend);
    }
    Ok(model)
}

/// The job's machine with the rotary's full kinematics, as
/// [`rotary_machine_model`] gives them, and the job's overrides.
pub(crate) fn job_rotary_model(job: &crate::Job) -> Result<MachineModel, String> {
    let mut model = match job_profile(job)? {
        Some(record) => rotary_model_of(&record),
        None => rotary_machine_model(&job.machine),
    }?;
    if turns_on_axis(job) {
        model.zero_on_a_axis();
    }
    job_controller(job, model)
}

fn turns_on_axis(job: &crate::Job) -> bool {
    job.setups.iter().any(|setup| {
        !setup.three_axis
            && (setup.rotary_axis.is_some() || matches!(job.stock, crate::Stock::Round { .. }))
    })
}

/// The machine a job plans, lowers and posts on. A rotary profile whose
/// controller has no TCP stays the plain XYZ model for a job that never
/// turns the rotary. Otherwise the post performs the pivot arithmetic.
pub(crate) fn job_machine_model(job: &crate::Job) -> Result<MachineModel, String> {
    if turns_on_axis(job) {
        return job_rotary_model(job);
    }
    let overridden = job_profile(job)?;
    let definition = match &overridden {
        Some(record) => record,
        None => machine_profile(&job.machine)?,
    };
    // Bar stock on a rotary is planned by turning the bar.
    let turns = matches!(job.stock, crate::Stock::Round { .. })
        || job.operations.iter().any(|operation| {
            operation.orientation.is_some() || crate::engine::spec::turns_during_cut(operation.kind)
        });
    let model = match (
        &overridden,
        definition.tcp.is_none() && !definition.rotary_axes().is_empty() && turns,
    ) {
        (None, true) => rotary_machine_model(&job.machine),
        (None, false) => machine_model(&job.machine),
        (Some(record), true) => rotary_model_of(record),
        (Some(record), false) => crate::engine::environment::machine_model(record),
    }?;
    job_controller(job, model)
}

/// The full kinematic model of a profile, including a rotary that its
/// controller cannot compensate for. Use it to preview and suggest
/// orientations, which is how a job comes to turn the rotary.
pub(crate) fn rotary_machine_model(id: &str) -> Result<MachineModel, String> {
    let definition = machine_profile(id)?;
    if definition.tcp.is_some() || definition.rotary_axes().is_empty() {
        return machine_model(id);
    }
    rotary_model_of(definition)
}

fn rotary_model_of(definition: &Machine) -> Result<MachineModel, String> {
    if definition.tcp.is_some() || definition.rotary_axes().is_empty() {
        return crate::engine::environment::machine_model(definition);
    }
    let mut record = definition.clone();
    // Timing needs a rate for every moving joint. A feeds profile states
    // only its rapid or feed ceiling, which applies to each linear axis.
    let ceiling = record.max_rapid_mm_min.unwrap_or(record.max_feed_mm_min) / 60.0;
    let motion = record.linear_motion.get_or_insert_with(Default::default);
    for axis in [&mut motion.x, &mut motion.y, &mut motion.z] {
        axis.max_velocity.get_or_insert(ceiling);
    }
    MachineModel::from_machine(&record).map_err(|error| error.to_string())
}

pub(crate) fn external_machine_fingerprint() -> Result<Option<&'static str>, String> {
    external_machines()
        .as_ref()
        .map(|catalog| catalog.fingerprint.as_deref())
        .map_err(Clone::clone)
}

#[derive(Default)]
struct ExternalMachines {
    machines: BTreeMap<String, MachineModel>,
    fingerprint: Option<String>,
}

static CATALOG: OnceLock<Result<ExternalMachines, String>> = OnceLock::new();

fn external_machines() -> &'static Result<ExternalMachines, String> {
    CATALOG.get_or_init(|| {
        std::env::var_os("CHIPWISE_MACHINE_PROFILES").map_or_else(
            || Ok(ExternalMachines::default()),
            |directory| machines_in_directory(Path::new(&directory)).and_then(catalog_of),
        )
    })
}

/// Give this process its machines beside the bundled ones, in place of the
/// `CHIPWISE_MACHINE_PROFILES` directory. An empty list means the bundled
/// machines only.
///
/// The catalog is one per process and is fixed by its first use: this
/// fails once a plan has looked a machine up, or after another install.
pub fn install_machines(machines: Vec<MachineModel>) -> Result<(), String> {
    let catalog = catalog_of(machines)?;
    CATALOG
        .set(Ok(catalog))
        .map_err(|_| "The machine catalog is already in use.".to_owned())
}

/// Fix this process's machines as the bundled ones alone, unless a catalog
/// is already installed or in use. A host that links the library calls
/// this so the environment never decides what a job plans on.
pub fn bundled_machines_only() {
    let _ = CATALOG.set(Ok(ExternalMachines::default()));
}

/// The machine profiles in `directory`, in file name order: every `.json`,
/// `.yaml` and `.yml` file, with the body meshes each names.
pub fn machines_in_directory(directory: &Path) -> Result<Vec<MachineModel>, String> {
    let list_error = |error| {
        format!(
            "Cannot list machine profiles in {}: {error}",
            directory.display()
        )
    };
    let entries = fs::read_dir(directory).map_err(list_error)?;
    let mut paths = Vec::new();
    for entry in entries {
        let path = entry.map_err(list_error)?.path();
        if path.is_file()
            && matches!(
                path.extension().and_then(|s| s.to_str()),
                Some("json" | "yaml" | "yml")
            )
        {
            paths.push(path);
        }
    }
    paths.sort_unstable();
    paths
        .iter()
        .map(|path| {
            MachineModel::from_path(path)
                .map_err(|error| format!("Machine profile {}: {error}", path.display()))
        })
        .collect()
}

fn catalog_of(models: Vec<MachineModel>) -> Result<ExternalMachines, String> {
    let mut machines = BTreeMap::new();
    for model in models {
        let name = &model.machine().name;
        if name.trim().is_empty()
            || bundled_machines().contains_key(chipwise_tools::canonical_machine_id(name))
            || machines.contains_key(name)
        {
            return Err(format!(
                "Invalid or duplicate machine profile name {name:?}"
            ));
        }
        machines.insert(name.clone(), model);
    }
    // Cache keys include exactly the validated profile and mesh snapshot used
    // in this process. Restarting after an STL-only edit invalidates old plans.
    let mut hash = Sha256::new();
    for model in machines.values() {
        let record = serde_json::to_vec(model.machine()).map_err(|error| {
            format!("Invalid machine profile {}: {error}", model.machine().name)
        })?;
        hash.update((record.len() as u64).to_le_bytes());
        hash.update(record);
        for body in model.bodies() {
            let vertices = body.mesh.vertices();
            let triangles = body.mesh.triangles();
            hash.update((vertices.len() as u64).to_le_bytes());
            for point in vertices {
                for coordinate in point.to_array() {
                    hash.update(coordinate.to_le_bytes());
                }
            }
            hash.update((triangles.len() as u64).to_le_bytes());
            for triangle in triangles {
                for index in triangle {
                    hash.update(index.to_le_bytes());
                }
            }
        }
    }
    let fingerprint = (!machines.is_empty()).then(|| format!("{:x}", hash.finalize()));
    Ok(ExternalMachines {
        machines,
        fingerprint,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_job_sets_how_far_the_controller_rounds_corners() {
        let mut job = crate::Job::default();
        // Built-in profiles leave the controller's G64 without a limit.
        let model = job_machine_model(&job).unwrap();
        assert_eq!(model.machine().controller_blend_mm(), None);
        job.machine_overrides.corner_blend_mm =
            Some(chipwise_tools::ControllerBlend::Tolerance(0.05));
        let model = job_machine_model(&job).unwrap();
        assert_eq!(model.machine().controller_blend_mm(), Some(0.05));
        job.machine_overrides = serde_json::from_str(r#"{"cornerBlendMm":"unbounded"}"#).unwrap();
        let model = job_machine_model(&job).unwrap();
        assert_eq!(model.machine().controller_blend_mm(), None);
        assert!(matches!(
            model.machine().controller_blend,
            Some(chipwise_tools::ControllerBlend::Unbounded(_))
        ));
        job.machine_overrides.corner_blend_mm =
            Some(chipwise_tools::ControllerBlend::Tolerance(0.));
        assert!(job_machine_model(&job).is_err());
    }

    #[test]
    fn corner_blend_override_replaces_a_profile_limit_and_keeps_mesh_bodies() {
        let directory =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../chipwise-kinematics/tests/fixtures");
        let mut profile = machines_in_directory(&directory).unwrap().pop().unwrap();
        profile.set_controller_blend(chipwise_tools::ControllerBlend::Tolerance(0.05));
        let mut job = crate::Job::default();
        let inherited = job_controller(&job, profile.clone()).unwrap();
        assert_eq!(inherited.machine().controller_blend_mm(), Some(0.05));
        job.machine_overrides = serde_json::from_str(r#"{"cornerBlendMm":"unbounded"}"#).unwrap();
        let unbounded = job_controller(&job, profile).unwrap();
        assert_eq!(unbounded.machine().controller_blend_mm(), None);
        assert_eq!(unbounded.bodies()[0].mesh.triangles().len(), 4);
    }

    #[test]
    fn local_catalog_loads_mesh_profiles_by_name() {
        let directory =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../chipwise-kinematics/tests/fixtures");
        let catalog = machines_in_directory(&directory)
            .and_then(catalog_of)
            .unwrap();
        let machine = &catalog.machines["stl-test-profile"];
        assert_eq!(machine.bodies()[0].mesh.triangles().len(), 4);
        assert_eq!(catalog.machines.len(), 1);
        assert_eq!(catalog.fingerprint.as_ref().unwrap().len(), 64);
        assert_eq!(
            catalog.fingerprint,
            machines_in_directory(&directory)
                .and_then(catalog_of)
                .unwrap()
                .fingerprint
        );
    }
}

pub fn default_library() -> Value {
    static LIBRARY: OnceLock<Value> = OnceLock::new();
    LIBRARY
        .get_or_init(|| {
            let raw = serde_json::from_str(DEFAULT_LIBRARY).expect("valid CAM library settings");
            let catalog = import_default(DEFAULT_LIBRARY, Some("cam/tools/default-library.json"))
                .expect("valid bundled tool catalog")
                .library;
            cam_library(raw, &catalog)
        })
        .clone()
}

pub fn job_library(job: &Job) -> Result<Value, String> {
    let mut library = default_library();
    let raw = json!({"tools":job.tool_library.tools});
    let user = import_default(&raw.to_string(), None)
        .map_err(|e| e.to_string())?
        .library;
    let mut tools = cam_library(raw, &user)["tools"].as_array().unwrap().clone();
    if !job.tool_library.only_use_these {
        for tool in library["tools"].as_array().expect("bundled tools") {
            if !tools.iter().any(|user_tool| {
                user_tool["id"] == tool["id"] || user_tool["number"] == tool["number"]
            }) {
                tools.push(tool.clone());
            }
        }
    }
    if job.tools.restrict {
        tools.retain(|tool| settings::matches_tool(tool, &job.tools.allowed));
    }
    library["tools"] = json!(tools);
    Ok(library)
}

fn cam_library(mut document: Value, library: &Library) -> Value {
    let rows = document["tools"].as_array().expect("imported tool rows");
    document["tools"] = Value::Array(
        library
            .tools
            .iter()
            .zip(rows)
            .map(|(tool, row)| flat_tool(tool, library, row))
            .collect(),
    );
    document
}

fn flat_tool(tool: &Tool, library: &Library, row: &Value) -> Value {
    // Preserve native CAM settings such as H overrides and peck, along with
    // the fields owned by the shared catalog importer.
    let mut flat = row.as_object().expect("imported tool object").clone();
    let g = &tool.geometry;
    let kind = match tool.kind {
        ToolKind::FlatEndmill | ToolKind::SingleFluteEndmill => "end_mill",
        ToolKind::BallEndmill => "ball_mill",
        ToolKind::BullnoseEndmill => "bull_mill",
        ToolKind::BarrelEndmill => "barrel_mill",
        ToolKind::FaceMill => "face_mill",
        ToolKind::ChamferMill => "chamfer_mill",
        ToolKind::Drill => "drill",
        ToolKind::SpotDrill => "spot_drill",
        ToolKind::Tap => "tap",
        ToolKind::ThreadMill => "thread_mill",
        ToolKind::Reamer => "reamer",
        _ => tool.source.original_type.as_deref().unwrap_or("other"),
    };
    flat.insert("type".into(), json!(kind));
    flat.insert("name".into(), json!(tool.name));
    if tool.material != "unknown" {
        flat.insert("tool_material".into(), json!(tool.material));
    }
    let numeric_fields = [
        ("number", json!(tool.number)),
        ("diameter", json!(g.diameter)),
        ("flute_length", json!(g.flute_length)),
        ("overall_length", json!(g.overall_length)),
        ("shank_diameter", json!(g.shank_diameter)),
        ("corner_radius", json!(g.corner_radius)),
        ("tip_diameter", json!(g.tip_diameter)),
        ("neck_length", json!(g.neck_length)),
        ("neck_diameter", json!(g.neck_diameter)),
        ("flutes", json!(g.flutes)),
        ("helix_angle_deg", json!(g.helix_angle)),
        ("pitch_mm", json!(g.pitch)),
        ("min_pitch_mm", json!(g.min_pitch)),
        ("max_pitch_mm", json!(g.max_pitch)),
        ("lead_mm", json!(g.lead)),
        ("stickout", json!(tool.stickout)),
    ];
    flat.extend(
        numeric_fields
            .into_iter()
            .filter(|(_, value)| !value.is_null())
            .map(|(key, value)| (key.into(), value)),
    );
    if let Some(barrel) = g.barrel.filter(|_| tool.kind == ToolKind::BarrelEndmill) {
        flat.insert("barrel".into(), json!(barrel));
        if let Some(angle) = g.taper_angle {
            flat.insert("taper_angle".into(), json!(angle));
        }
    }
    if let Some(angle) = g.tip_angle {
        match tool.kind {
            ToolKind::Drill | ToolKind::SpotDrill => {
                flat.insert("point_angle".into(), json!(angle));
            }
            ToolKind::ChamferMill => {
                flat.insert("angle".into(), json!(angle));
            }
            _ => {}
        }
    }
    if let Some(holder) = library.holder_for(tool) {
        // The legacy CAM adapter models a cylinder enclosing the catalog holder.
        let length: f64 = holder.segments.iter().map(|s| s.height).sum();
        let diameter = holder
            .segments
            .iter()
            .flat_map(|s| [s.lower_diameter, s.upper_diameter])
            .reduce(f64::max);
        if let Some(diameter) = diameter {
            flat.insert("holder_length".into(), json!(length));
            flat.insert("holder_diameter".into(), json!(diameter));
        }
    }
    if let Some(overrides) = tool
        .cutting_data_overrides
        .as_ref()
        .and_then(Value::as_object)
    {
        for key in [
            "material_overrides",
            "facing_limits",
            "tooth_height",
            "ramp_capable",
        ] {
            if let Some(value) = overrides.get(key) {
                flat.insert(key.into(), value.clone());
            }
        }
    }
    Value::Object(flat)
}
