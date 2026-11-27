//! Reuse recognition and checked setup execution when their inputs are unchanged.

use std::{
    collections::{HashMap, VecDeque},
    sync::Arc,
};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{Job, Part, Planned, execution, job, plan};

type Triangle = [[f64; 3]; 3];
type SetupResult = ([u8; 32], Arc<execution::RunResult>);
const SETUP_VARIANTS: usize = 3;

/// A reusable planner for edits to one part. Final target/stock comparison
/// is evaluated on the resulting plan when it is explicitly simulated.
#[derive(Default)]
pub struct Planner {
    part_sha: String,
    triangles: Option<Result<Vec<Triangle>, String>>,
    geometry: Option<(Value, Value)>,
    setups: HashMap<String, VecDeque<SetupResult>>,
}

impl Planner {
    pub fn plan_preview(&mut self, part: &Part, job: Job) -> Result<Planned, String> {
        if self.part_sha != part.sha256 || self.triangles.is_none() {
            self.part_sha.clone_from(&part.sha256);
            self.triangles = Some(plan::part_triangles(&part.mesh));
            self.geometry = None;
            self.setups.clear();
        }
        crate::plan_inner(part, job, self)
    }

    pub(crate) fn geometry(
        &mut self,
        part: &Part,
        options: &plan::Options,
    ) -> Result<Value, String> {
        let key = json!([
            options.stock,
            options.rough_from,
            options.second_side,
            options.setups
        ]);
        if let Some((prior_key, geometry)) = &self.geometry
            && *prior_key == key
        {
            return Ok(geometry.clone());
        }
        let geometry = plan::plan(&part.analysis, Some(&part.mesh), options)?;
        self.geometry = Some((key, geometry.clone()));
        Ok(geometry)
    }

    pub(crate) fn retain_setups(&mut self, geometry: &Value) {
        self.setups.retain(|id, _| {
            geometry["setups"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|setup| setup["id"] == *id)
        });
    }

    pub(crate) fn execute(
        &mut self,
        native: Option<&job::Job>,
        setup: &Value,
        offset: String,
    ) -> Result<Arc<execution::RunResult>, String> {
        let id = setup["id"].as_str().ok_or("setup has no ID")?;
        // A setup's stock evolution is sequential and begins from the manifest's stock.
        // Unchanged setups are independent, including their tool-change positions and scene.
        let mut hash = Sha256::new();
        if let Some(native) = native {
            // Stream the key into the digest to avoid a second serialized mesh allocation.
            serde_json::to_writer(DigestWriter(&mut hash), &native.manifest)
                .map_err(|error| error.to_string())?;
            serde_json::to_writer(DigestWriter(&mut hash), &native.machine)
                .map_err(|error| error.to_string())?;
        }
        for field in ["origin_model", "rotation", "stock", "fixture_labels"] {
            serde_json::to_writer(DigestWriter(&mut hash), &setup[field])
                .map_err(|error| error.to_string())?;
        }
        hash.update(offset.as_bytes());
        let key = hash.finalize().into();
        let variants = self.setups.entry(id.into()).or_default();
        if let Some(index) = variants.iter().position(|(last, _)| *last == key) {
            let entry = variants.remove(index).expect("cached setup index");
            let result = entry.1.clone();
            variants.push_front(entry);
            return Ok(result);
        }

        let surface = self
            .triangles
            .as_ref()
            .expect("planner initialized")
            .as_deref()
            .map_err(String::clone)
            .and_then(|mesh| plan::setup_surface(mesh, setup));
        let result = if let Some(native) = native {
            execute_setup(native, setup, offset, surface)?
        } else {
            execution::RunResult {
                program: None,
                outcomes: Vec::new(),
                simulation: execution::uncut(setup, surface)?,
            }
        };
        let result = Arc::new(result);
        variants.push_front((key, result.clone()));
        variants.truncate(SETUP_VARIANTS);
        Ok(result)
    }
}

#[cfg(feature = "profile-planning")]
fn execute_setup(
    native: &job::Job,
    setup: &Value,
    offset: String,
    surface: Result<camlib::surface::SurfaceMesh, String>,
) -> Result<execution::RunResult, String> {
    if crate::timing::enabled() {
        let (result, measurements) =
            camlib::planning_profile::capture(|| execution::run(native, setup, offset, surface));
        for (stage, measurement) in measurements {
            eprintln!(
                "chipwise-cam timing: {stage} {:.3} ms self ({:.3} ms inclusive, {} calls)",
                measurement.self_ns as f64 / 1e6,
                measurement.inclusive_ns as f64 / 1e6,
                measurement.calls
            );
        }
        result
    } else {
        execution::run(native, setup, offset, surface)
    }
}

#[cfg(not(feature = "profile-planning"))]
use execution::run as execute_setup;

struct DigestWriter<'a>(&'a mut Sha256);

impl std::io::Write for DigestWriter<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
