//! Shared catalog data, adapted to the legacy flat CAM tool and job formats.

use crate::{Job, settings};
use chipwise_kinematics::MachineModel;
use chipwise_tools::{Library, Machine, Tool, ToolKind, import_default};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    path::Path,
    sync::{Arc, OnceLock},
};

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

/// Immutable, shared snapshot of a host's machines, including their meshes.
/// A default catalog resolves bundled machines only.
#[derive(Clone, Debug, Default)]
pub struct MachineCatalog(Arc<ExternalMachines>);

impl MachineCatalog {
    pub fn new(machines: Vec<MachineModel>) -> Result<Self, String> {
        catalog_of(machines).map(|extra| Self(Arc::new(extra)))
    }
}

fn selected(catalog: Option<&MachineCatalog>) -> Result<&ExternalMachines, String> {
    match catalog {
        Some(host) => Ok(&host.0),
        None => external_machines().as_ref().map_err(Clone::clone),
    }
}

enum Definition<'a> {
    Bundled(&'static Machine),
    Loaded(&'a MachineModel),
}

impl<'a> Definition<'a> {
    fn machine(&self) -> &'a Machine {
        match self {
            Self::Bundled(record) => record,
            Self::Loaded(model) => model.machine(),
        }
    }
}

fn definition<'a>(id: &str, catalog: Option<&'a MachineCatalog>) -> Result<Definition<'a>, String> {
    if let Some(machine) = bundled_machines().get(chipwise_tools::canonical_machine_id(id)) {
        return Ok(Definition::Bundled(machine));
    }
    selected(catalog)?
        .machines
        .get(id)
        .map(Definition::Loaded)
        .ok_or_else(|| format!("unknown machine profile {id:?}"))
}

pub(crate) fn machine_profile(id: &str) -> Result<&'static Machine, String> {
    Ok(definition(id, None)?.machine())
}

impl Job {
    /// Resolve the selected machine in the same catalog used for planning.
    pub fn machine_definition(&self) -> Result<&Machine, String> {
        Ok(definition(&self.machine, self.machine_catalog.as_ref())?.machine())
    }

    pub(crate) fn machine_fingerprint(&self) -> Result<Option<&str>, String> {
        Ok(selected(self.machine_catalog.as_ref())?
            .fingerprint
            .as_deref())
    }
}

fn model(job: &Job, rotary: bool) -> Result<MachineModel, String> {
    let sign = job.machine_overrides.rotary_sign;
    if sign.is_some_and(|value| value != 1. && value != -1.) {
        return Err("The rotary's sign must be 1 or -1".into());
    }
    let choice = definition(&job.machine, job.machine_catalog.as_ref())?;
    let machine = choice.machine();
    let pivot = rotary && machine.tcp.is_none() && !machine.rotary_axes().is_empty();
    // A host profile may have relative mesh paths. Never open them again.
    let model = match choice {
        Definition::Loaded(model) => model.clone(),
        Definition::Bundled(record) if pivot => {
            MachineModel::from_machine(record).map_err(|error| error.to_string())?
        }
        Definition::Bundled(record) => crate::engine::environment::machine_model(record)?,
    };
    model
        .with_rotary_motion(sign, pivot)
        .map_err(|error| error.to_string())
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

/// Full rotary kinematics including the job's overrides, even for a
/// profile without controller TCP.
pub(crate) fn job_rotary_model(job: &crate::Job) -> Result<MachineModel, String> {
    let mut model = model(job, true)?;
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
    // Bar stock on a rotary is planned by turning the bar.
    let turns = matches!(job.stock, crate::Stock::Round { .. })
        || job.operations.iter().any(|operation| {
            operation.orientation.is_some() || crate::engine::spec::turns_during_cut(operation.kind)
        });
    job_controller(job, model(job, turns)?)
}

pub(crate) fn external_machine_fingerprint() -> Result<Option<&'static str>, String> {
    external_machines()
        .as_ref()
        .map(|catalog| catalog.fingerprint.as_deref())
        .map_err(Clone::clone)
}

#[derive(Debug, Default)]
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
    // for this job, so an STL-only change invalidates old plans.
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
    fn a_rotary_override_keeps_the_host_collision_mesh() {
        let directory =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../chipwise-kinematics/tests/fixtures");
        let mesh = machines_in_directory(&directory).unwrap().pop().unwrap();
        let mut record = mesh.machine().clone();
        let table = chipwise_kinematics::profiles::named("xyza-table").unwrap();
        record.axes.clone_from(&table.machine().axes);
        record.rotaries.clone_from(&table.machine().rotaries);
        let model = MachineModel::from_machine_in(&record, directory).unwrap();
        let sign = -model.rotaries()[0].sign;
        let mut job = Job {
            machine: record.name,
            machine_catalog: Some(MachineCatalog::new(vec![model]).unwrap()),
            ..Job::default()
        };
        job.machine_overrides.rotary_sign = Some(sign);
        let resolved = job_rotary_model(&job).unwrap();
        assert_eq!(resolved.rotaries()[0].sign, sign);
        assert_eq!(resolved.bodies()[0].mesh.triangles().len(), 4);
        job.machine_overrides.rotary_sign = None;
        assert_eq!(job_rotary_model(&job).unwrap().rotaries()[0].sign, -sign);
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
        ToolKind::SlotMill => "slot_mill",
        ToolKind::Reamer => "reamer",
        _ => tool.source.original_type.as_deref().unwrap_or("other"),
    };
    flat.insert("type".into(), json!(kind));
    if matches!(tool.kind, ToolKind::Tap | ToolKind::ThreadMill) {
        let source = tool
            .source
            .original_type
            .as_deref()
            .map(|source| source.trim().to_ascii_lowercase().replace([' ', '-'], "_"));
        let hand = match source.as_deref() {
            Some("tap_left_hand") => Some("left"),
            Some("tap_right_hand") => Some("right"),
            _ => None,
        };
        let declared = row
            .get("thread_hand")
            .or_else(|| row["geometry"].get("thread_hand"));
        if let Some(hand) = hand {
            let hand = if declared.is_some_and(|value| !value.is_null() && value != hand) {
                "conflicting"
            } else {
                hand
            };
            flat.insert("thread_hand".into(), json!(hand));
        } else if let Some(declared) = declared {
            flat.insert("thread_hand".into(), declared.clone());
        }
    }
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
    if tool.kind == ToolKind::SlotMill {
        if let Some(taper) = g.taper_angle {
            flat.insert("taper_angle".into(), json!(taper));
        }
        if let Some(tip) = g.tip_angle {
            flat.insert("tip_angle".into(), json!(tip));
        }
    }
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
