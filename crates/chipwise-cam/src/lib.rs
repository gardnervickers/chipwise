//! Native STEP recognition, operation planning and stock verification.

pub mod cutting;
mod execution;
pub mod job;
mod model;
pub mod plan;
pub mod strategy;

pub use model::{
    Bounds, Coolant, Fixture, FixtureKind, Job, Operation, Origin, OriginXY, OriginZ, Reference,
    Setup, StepReference, Stock, ToolLibrary,
};

use camlib::motion::{Motion, WorkFrame};
use chipwise_post::{OperationRange, PostCoolant, PostOptions, Program};
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use specify_core::{api, mesh, part};
use std::collections::{BTreeMap, HashMap};
use uuid::Uuid;

pub struct Part {
    pub sha256: String,
    pub bbox: Bounds,
    pub analysis: Value,
    pub mesh: Value,
}

impl Part {
    pub fn summary(&self) -> Value {
        let mut features = BTreeMap::<&str, usize>::new();
        for family in self.analysis["features"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|feature| feature["family"].as_str())
        {
            *features.entry(family).or_default() += 1;
        }
        json!({
            "sha256": self.sha256,
            "bbox": self.bbox,
            "features": features,
            "mesh": self.mesh,
            "faces": self.analysis["faces"],
        })
    }
}

pub fn analyse_step(bytes: &[u8]) -> Result<Part, String> {
    let sha256 = format!("{:x}", Sha256::digest(bytes));
    let loaded =
        part::load_bytes("uploaded STEP", bytes.to_vec()).map_err(|error| error.to_string())?;
    let analysis = api::analyse(&loaded).map_err(|error| error.to_string())?;
    // Camlib admits at most 0.1 mm of surface error. Bound the generator's nominal
    // deflection well inside this limit, with room for measurement and coordinate rounding.
    let deflection = mesh::deflection(&loaded).min(0.04);
    let mut mesh = if deflection < mesh::deflection(&loaded) {
        mesh::mesh_with(&loaded, |face, _| {
            mesh::face_mesh(&loaded, face, deflection)
        })
    } else {
        api::mesh(&loaded)
    };
    mesh["deflection_mm"] = json!(deflection);
    let [min, max] = serde_json::from_value(mesh["bbox"].clone())
        .map_err(|error| format!("part bounds: {error}"))?;
    let bbox = Bounds { min, max }.validate("part")?;
    Ok(Part {
        sha256,
        bbox,
        analysis,
        mesh,
    })
}

#[derive(Serialize)]
pub struct SetupProgram {
    pub setup: String,
    pub work_offset: String,
    pub motions: Vec<Motion>,
    pub operations: Vec<OperationRange>,
    #[serde(skip)]
    pub program: Program,
}

#[derive(Serialize)]
pub struct ExportEligibility {
    pub eligible: bool,
    pub blocking_reasons: Vec<String>,
}

#[derive(Serialize)]
pub struct Planned {
    pub job: Job,
    pub plan: Value,
    pub programs: Vec<SetupProgram>,
    pub operation_outcomes: Vec<Value>,
    pub warnings: Vec<String>,
    pub export: ExportEligibility,
    #[serde(skip)]
    pub effective_post_options: PostOptions,
    #[serde(skip)]
    simulations: Vec<Value>,
}

pub fn simulate(planned: &Planned) -> Value {
    json!({ "setups": planned.simulations, "export": planned.export })
}

pub fn operation_catalog() -> Value {
    let cut = ["spindle_rpm", "feed_mm_min"];
    let kinds = [
        (
            "facing",
            "Face stock",
            &["tool", "plunge_mm_min", "stepdown_mm", "stepover_mm"][..],
        ),
        (
            "roughing",
            "3D roughing",
            &[
                "tool",
                "plunge_mm_min",
                "stepdown_mm",
                "stepover_mm",
                "radial_allowance_mm",
                "bottom_allowance_mm",
                "strategy",
            ],
        ),
        (
            "parallel_finish",
            "3D parallel finishing",
            &["tool", "plunge_mm_min", "stepover_mm"],
        ),
        (
            "holes",
            "Drill or bore holes",
            &[
                "tool",
                "peck_mm",
                "plunge_mm_min",
                "stepdown_mm",
                "stepover_mm",
            ],
        ),
        (
            "counterbore",
            "Counterbore",
            &["tool", "plunge_mm_min", "stepdown_mm", "stepover_mm"],
        ),
        (
            "slot",
            "Mill slot",
            &["tool", "plunge_mm_min", "stepdown_mm", "stepover_mm"],
        ),
        (
            "thread",
            "Thread mill",
            &["plunge_mm_min", "radial_passes", "spring_passes"],
        ),
        (
            "wall_finish",
            "Finish walls",
            &["tool", "plunge_mm_min", "stepdown_mm"],
        ),
        ("edge_chamfer", "Chamfer edges", &["plunge_mm_min"]),
    ];
    Value::Array(kinds.into_iter().map(|(kind, name, extras)| {
        let mut result = json!({"id":kind, "display_name":name, "editable_params": cut.iter().chain(extras).collect::<Vec<_>>()});
        if kind == "holes" {
            result["parameter_condition"] = json!({"peck_mm":"drilling", "plunge_mm_min":"bore", "stepdown_mm":"bore", "stepover_mm":"bore"});
        }
        if kind == "roughing" {
            result["strategies"] = strategy::capabilities()["operations"]["roughing"]["choices"].clone();
        }
        result
    }).collect())
}

pub fn plan(part: &Part, mut job: Job) -> Result<Planned, String> {
    job.validate(&part.sha256)?;
    job.step.sha256.clone_from(&part.sha256);
    let mut effective_post_options = job.post_options.clone();
    if effective_post_options.coolant.is_none() {
        effective_post_options.coolant = Some(match job.coolant {
            Coolant::Off => PostCoolant::Off,
            Coolant::Flood => PostCoolant::Flood,
            Coolant::Mist => PostCoolant::Mist,
            Coolant::Air => PostCoolant::Air,
        });
    }
    effective_post_options.validate()?;
    let effective_coolant = effective_post_options.coolant.unwrap_or(PostCoolant::Off);
    let rough_from = job
        .setups
        .first()
        .map_or("top", |setup| setup.side.as_str());
    let options = plan::Options {
        stock: Some(job.stock.bounds(part.bbox)?),
        rough_from: rough_from.into(),
        second_side: job.setups.is_empty()
            || job.setups.iter().any(|setup| setup.secondary_roughing),
        setups: job.setups.clone(),
        ..plan::Options::default()
    };
    let mut geometry = plan::plan(&part.analysis, Some(&part.mesh), &options)?;
    let mut warnings = geometry["warnings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(String::from)
        .collect::<Vec<_>>();
    warnings.extend(
        geometry["skipped"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|feature| {
                format!(
                    "{}: {}",
                    feature["feature"].as_str().unwrap_or("feature"),
                    feature["reason"].as_str().unwrap_or("skipped")
                )
            }),
    );
    let mut operations = normalize_operations(&mut geometry, &mut job)?;
    let mut library = tool_library(&job);
    library["material"] = json!(job.material);
    library["machine_id"] = json!(job.machine);
    library["machine"] = cutting::machine(&job.machine)?;
    library["overrides"] = json!(
        job.operations
            .iter()
            .map(|operation| (&operation.id, &operation.overrides))
            .collect::<BTreeMap<_, _>>()
    );
    library["coolant"] = json!(match effective_coolant {
        PostCoolant::Off => "off",
        PostCoolant::Flood | PostCoolant::Air => "flood",
        PostCoolant::Mist => "mist",
    });
    library["retract_mm"] = json!(job.post_options.retract_mm);
    library["safe_z_mm"] = json!(job.post_options.safe_z_mm);
    let (native_jobs, notes, mut calculated) = job::jobs(&geometry, &library)?;
    warnings.extend(notes);
    let mut programs = Vec::new();
    let mut simulations = Vec::new();
    for setup in geometry["setups"]
        .as_array_mut()
        .ok_or("invalid setup geometry")?
    {
        let setup_id = setup["id"].as_str().ok_or("setup has no id")?.to_owned();
        let offset = setup["work_offset"].as_str().unwrap_or("G54").to_owned();
        if let Some(native) = native_jobs.iter().find(|native| native.setup == setup_id) {
            for operation in native.manifest["operations"]
                .as_array()
                .into_iter()
                .flatten()
            {
                if let Some(id) = operation["id"].as_str() {
                    operations.get_mut(id).expect("known operation")["status"] = json!("pending");
                }
            }
            warnings.extend(native.notes.iter().cloned());
            let result = execution::run(native, setup, offset)?;
            for (id, (status, reason)) in result.outcomes {
                let outcome = operations.get_mut(&id).expect("known operation");
                outcome["status"] = json!(status);
                outcome["reason"] = json!(reason);
            }
            if let Some(program) = result.program {
                programs.push(program);
            }
            simulations.push(result.simulation);
        } else {
            simulations.push(execution::uncut(setup)?);
        }
        setup.as_object_mut().expect("setup object").remove("avoid");
        setup.as_object_mut().expect("setup object").remove("scene");
        for op in setup["operations"].as_array_mut().into_iter().flatten() {
            let op = op.as_object_mut().expect("operation object");
            op.remove("positions");
            op.remove("indices");
        }
    }
    let mut operation_outcomes = Vec::with_capacity(job.operations.len());
    let mut blocking_reasons = Vec::new();
    for operation in &mut job.operations {
        operation.calculated = calculated.remove(&operation.id);
        let mut outcome = operations.remove(&operation.id).expect("known operation");
        if outcome["status"] == "requested" {
            outcome["status"] = json!("refused");
            let prefix = format!("{}: ", operation.id);
            let messages: Vec<&str> = warnings
                .iter()
                .filter_map(|note| note.strip_prefix(&prefix))
                .collect();
            outcome["reason"] = json!(if messages.is_empty() {
                "no supported toolpath could be prepared".into()
            } else {
                messages.join(". ")
            });
        }
        if matches!(
            outcome["status"].as_str(),
            Some("refused" | "uncertain" | "pending")
        ) {
            blocking_reasons.push(format!(
                "{}: {}",
                operation.id,
                outcome["reason"]
                    .as_str()
                    .unwrap_or("operation was not verified")
            ));
        }
        operation_outcomes.push(outcome);
    }
    for report in &simulations {
        if report["leftover"]["gouge"]["definite_cells"]
            .as_u64()
            .unwrap_or(0)
            > 0
        {
            blocking_reasons.push(format!(
                "setup {}: target comparison found definite gouging",
                report["setup"].as_str().unwrap_or("")
            ));
        }
    }
    if programs.is_empty() {
        blocking_reasons.push("no checked program contains motions".into());
    }
    let export = ExportEligibility {
        eligible: blocking_reasons.is_empty(),
        blocking_reasons,
    };
    Ok(Planned {
        job,
        plan: geometry,
        programs,
        operation_outcomes,
        warnings,
        export,
        effective_post_options,
        simulations,
    })
}

fn tool_library(job: &Job) -> Value {
    let mut library = cutting::default_library();
    let mut tools = job.tool_library.tools.clone();
    if !job.tool_library.only_use_these {
        tools.extend(
            library["tools"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|default| {
                    !job.tool_library.tools.iter().any(|tool| {
                        tool["id"] == default["id"] || tool["number"] == default["number"]
                    })
                })
                .cloned(),
        );
    }
    library["tools"] = json!(tools);
    library
}

fn normalize_operations(plan: &mut Value, job: &mut Job) -> Result<HashMap<String, Value>, String> {
    let mut authored = HashMap::new();
    for mut operation in std::mem::take(&mut job.operations) {
        if operation.geometry.is_some() {
            if operation.id.is_empty() {
                operation.id = Uuid::new_v4().to_string();
            }
            if Uuid::parse_str(&operation.id).is_err() {
                return Err(format!("user operation {} needs a UUID", operation.id));
            }
        }
        let key = operation.id.clone();
        if key.is_empty() || authored.insert(key, operation).is_some() {
            return Err("operation IDs must be nonempty and unique".into());
        }
    }
    let mut outcomes = HashMap::new();
    let setups = plan["setups"].as_array_mut().ok_or("plan has no setups")?;
    let auto = job.setups.is_empty();
    let mut normalized_setups = Vec::new();
    for (setup_index, document) in setups.iter_mut().enumerate() {
        let id = document["id"]
            .as_str()
            .ok_or("missing setup ID")?
            .to_owned();
        let side = document["side"]
            .as_str()
            .ok_or("missing setup side")?
            .to_owned();
        let setup = if auto {
            Setup {
                id: id.clone(),
                side,
                origin: Origin {
                    reference: if setup_index == 0 {
                        Reference::Stock
                    } else {
                        Reference::Part
                    },
                    ..Origin::default()
                },
                secondary_roughing: setup_index > 0
                    && document["operations"]
                        .as_array()
                        .is_some_and(|ops| ops.iter().any(|op| op["kind"] == "roughing")),
                ..Setup::default()
            }
        } else {
            job.setups
                .iter()
                .find(|setup| setup.id == id)
                .ok_or("invalid setup ID")?
                .clone()
        };
        document["work_offset"] = json!(setup.work_offset);
        document["work_offset_number"] = json!(setup.offset_number()?);
        add_fixtures(document, &job.fixtures)?;
        normalized_setups.push(setup);

        let ops = document["operations"]
            .as_array_mut()
            .ok_or("setup has no operations")?;
        let roughing = ops.iter().find(|op| op["kind"] == "roughing").cloned();
        let mut entries = Vec::new();
        for (index, mut geometry) in std::mem::take(ops).into_iter().enumerate() {
            let kind = geometry["kind"]
                .as_str()
                .ok_or("missing operation kind")?
                .to_owned();
            let operation_id = operation_id(&id, &kind, &geometry);
            let mut operation = authored.remove(&operation_id).unwrap_or_default();
            operation.id = operation_id;
            operation.setup = id.clone();
            operation.kind = kind;
            operation.order.get_or_insert(index as u32);
            bind_operation(&mut geometry, &operation);
            entries.push((operation, geometry));
        }
        let mut user_ids = authored
            .values()
            .filter(|op| op.setup == id && op.geometry.is_some())
            .map(|op| op.id.clone())
            .collect::<Vec<_>>();
        user_ids.sort();
        for operation_id in user_ids {
            let mut operation = authored
                .remove(&operation_id)
                .expect("known user operation");
            operation.order.get_or_insert(entries.len() as u32);
            let mut geometry = match user_geometry(&operation, roughing.as_ref()) {
                Ok(geometry) => geometry,
                Err(error) => json!({"refusal": error}),
            };
            bind_operation(&mut geometry, &operation);
            entries.push((operation, geometry));
        }
        entries.sort_by(|(a, _), (b, _)| a.order.cmp(&b.order).then_with(|| a.id.cmp(&b.id)));
        for (operation, geometry) in entries {
            let status = if operation.enabled {
                "requested"
            } else {
                "disabled"
            };
            let outcome = json!({"id":operation.id, "setup":operation.setup, "kind":operation.kind, "status":status});
            if outcomes.insert(operation.id.clone(), outcome).is_some() {
                return Err("generated operation identities are ambiguous".into());
            }
            ops.push(geometry);
            job.operations.push(operation);
        }
    }
    let mut stale: Vec<_> = authored.into_values().collect();
    stale.sort_by(|a, b| a.id.cmp(&b.id));
    for operation in stale {
        let status = if operation.enabled {
            "refused"
        } else {
            "disabled"
        };
        outcomes.insert(operation.id.clone(), json!({"id":operation.id, "setup":operation.setup, "kind":operation.kind, "status":status,
            "reason":"saved operation no longer matches the STEP geometry or a configured setup"}));
        job.operations.push(operation);
    }
    job.setups = normalized_setups;
    Ok(outcomes)
}

fn operation_id(setup: &str, kind: &str, geometry: &Value) -> String {
    let mut features: Vec<_> = geometry["features"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    features.sort_unstable();
    let fingerprint = json!([features, geometry["diameter"], geometry["spec"]]);
    let hash = format!("{:x}", Sha256::digest(fingerprint.to_string()));
    format!("{setup}-{kind}-{}", &hash[..16])
}

fn bind_operation(geometry: &mut Value, operation: &Operation) {
    geometry["id"] = json!(operation.id);
    geometry["kind"] = json!(operation.kind);
    geometry["enabled"] = json!(operation.enabled);
    if operation.geometry.is_some() {
        geometry["user_authored"] = json!(true);
    }
}

fn user_geometry(operation: &Operation, roughing: Option<&Value>) -> Result<Value, String> {
    let object = operation
        .geometry
        .as_ref()
        .and_then(Value::as_object)
        .ok_or("user operation geometry must be an object")?;
    let mut geometry = json!({});
    let keys: &[&str] = match operation.kind.as_str() {
        "facing" => &["floor_z"],
        "holes" => &[
            "centers",
            "diameter",
            "top_z",
            "bore_top_z",
            "bottom_z",
            "bottom",
            "exit_clear_mm",
        ],
        "counterbore" => &["centers", "diameter", "top_z", "floor_z"],
        "slot" => &["a", "b", "width", "top_z", "floor_z", "bottom"],
        "roughing" | "parallel_finish" => {
            geometry = roughing
                .filter(|target| target.get("refusal").is_none())
                .ok_or("no qualified setup surface is available")?
                .clone();
            &["floor_z"]
        }
        _ => return Err("this operation kind cannot be authored directly".into()),
    };
    for (key, value) in object {
        if !keys.contains(&key.as_str()) {
            return Err(format!("unknown geometry field {key}"));
        }
        geometry[key] = value.clone();
    }
    if operation.kind == "holes" && geometry["bore_top_z"].is_null() {
        geometry["bore_top_z"] = geometry["top_z"].clone();
    }
    Ok(geometry)
}

fn add_fixtures(setup: &mut Value, fixtures: &[Fixture]) -> Result<(), String> {
    if fixtures.is_empty() {
        return Ok(());
    }
    let origin: [f64; 3] =
        serde_json::from_value(setup["origin_model"].clone()).map_err(|e| e.to_string())?;
    let rotation: [[f64; 3]; 3] =
        serde_json::from_value(setup["rotation"].clone()).map_err(|e| e.to_string())?;
    let transform = |point: [f64; 3]| {
        rotation.map(|row| {
            row.iter()
                .enumerate()
                .map(|(axis, cos)| cos * (point[axis] - origin[axis]))
                .sum::<f64>()
        })
    };
    let mut avoid = Vec::with_capacity(fixtures.len());
    let mut bodies = Vec::with_capacity(fixtures.len());
    let mut fixture_ids = BTreeMap::new();
    for (index, fixture) in fixtures.iter().enumerate() {
        let a = transform(fixture.min);
        let b = transform(fixture.max);
        let [x0, y0, z0] = std::array::from_fn(|i| a[i].min(b[i]));
        let [x1, y1, z1] = std::array::from_fn(|i| a[i].max(b[i]));
        let id = format!("fixture-{index}");
        let footprint = json!({
            "version":1, "units":"mm", "name":id, "boundary_error_mm":0.,
            "components":[{"outer":{"vertices":[[x0,y0,0.],[x1,y0,0.],[x1,y1,0.],[x0,y1,0.]]},"holes":[]}],
            "source":{"label":fixture.label, "kind":fixture.kind},
        });
        avoid.push(json!({"region":footprint, "top_z_mm":z1}));
        bodies.push(json!({"id":id, "role":"fixture", "footprint":footprint, "z_min_mm":z0, "z_max_mm":z1, "z_error_mm":0.}));
        fixture_ids.insert(id, fixture.label.clone());
    }
    setup["avoid"] = json!(avoid);
    setup["fixture_labels"] = json!(fixture_ids);
    setup["scene"] = json!({"scene":{
        "version":1, "units":"mm", "id":"fixtures", "revision":"1",
        "work_to_machine":WorkFrame::identity(), "bodies":bodies, "machine":null,
    }});
    Ok(())
}
