//! Reuse recognition and checked setup execution when their inputs are unchanged.

use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    sync::Arc,
};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{
    Job, Part, Planned,
    cutting::{CutCalculation, CutObserver},
    engine::NextRegistry,
    execution, fixtures, job, plan, timing,
};

type Triangle = [[f64; 3]; 3];
type DigestKey = [u8; 32];

struct SetupResult {
    key: DigestKey,
    prefix: Option<PrefixKey>,
    result: Arc<execution::RunResult>,
}

struct PrefixKey {
    context: DigestKey,
    operations: Vec<DigestKey>,
}

impl PrefixKey {
    fn from_native(
        native: &job::Job,
        setup: &Value,
        offset: &str,
        evidence: execution::Evidence<'_>,
    ) -> Result<Self, String> {
        // The starting pose, stock grid, tool-change gauge, sweep and verification
        // configuration apply to the whole prefix. Match each operation's tool
        // separately so an unrelated tool entry can change in the suffix.
        let mut hash = setup_context(setup, offset)?;
        hash_evidence_context(&mut hash, evidence)?;
        hash_value(&mut hash, &native.machine)?;
        for (field, value) in native.manifest.as_object().into_iter().flatten() {
            if !matches!(field.as_str(), "operations" | "tools") {
                hash_value(&mut hash, field)?;
                hash_value(&mut hash, value)?;
            }
        }
        let mut operations = Vec::new();
        for operation in native.manifest["operations"]
            .as_array()
            .into_iter()
            .flatten()
        {
            let mut op_hash = Sha256::new();
            hash_value(&mut op_hash, operation)?;
            let id = operation["id"].as_str().ok_or("operation has no ID")?;
            let parent = native.operation_id(id);
            hash_operation_policy(&mut op_hash, setup, parent)?;
            if let Some(details) = evidence.calculated.get(id) {
                hash_value(&mut op_hash, &details["precedingFacingTop"])?;
            }
            // The exact scene can change without changing the planner's avoid areas.
            // Bind it to the operation that checks it so earlier work stays reusable.
            for fixture in fixtures::applicable(setup, parent) {
                hash_value(&mut op_hash, fixture)?;
            }
            let tool = native.manifest["tools"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|tool| tool["id"] == operation["tool"])
                .ok_or("operation tool missing from the CAM manifest")?;
            hash_value(&mut op_hash, tool)?;
            operations.push(op_hash.finalize().into());
        }
        Ok(Self {
            context: hash.finalize().into(),
            operations,
        })
    }

    fn common_length(&self, prior: &Self) -> usize {
        if self.context != prior.context {
            return 0;
        }
        self.operations
            .iter()
            .zip(&prior.operations)
            .take_while(|(a, b)| a == b)
            .count()
    }
}

const SETUP_VARIANTS: usize = 3;

/// A reusable planner for edits to one part. Final target/stock comparison
/// is evaluated on the resulting plan when it is explicitly simulated.
#[derive(Default)]
pub struct Planner {
    part_sha: String,
    triangles: Option<Result<Vec<Triangle>, String>>,
    geometry: Option<(Value, Arc<Value>)>,
    setups: HashMap<String, VecDeque<SetupResult>>,
}

impl Planner {
    pub fn plan_preview(&mut self, part: &Part, job: Job) -> Result<Planned, String> {
        self.plan_preview_inner(part, job, None, NextRegistry::production())
    }

    /// Plan a job with the supplied Next strategies. An empty registry produces
    /// camlib motion for every operation kind.
    pub fn plan_preview_with_registry(
        &mut self,
        part: &Part,
        job: Job,
        registry: &NextRegistry,
    ) -> Result<Planned, String> {
        self.plan_preview_inner(part, job, None, registry)
    }

    /// Preview a job and visit its resolved operation calculator inputs and
    /// nominal readouts in preparation order.
    pub fn plan_preview_with_cut_observer(
        &mut self,
        part: &Part,
        job: Job,
        mut observer: impl FnMut(CutCalculation<'_>),
    ) -> Result<Planned, String> {
        self.plan_preview_inner(part, job, Some(&mut observer), NextRegistry::production())
    }

    fn plan_preview_inner(
        &mut self,
        part: &Part,
        job: Job,
        observer: Option<&mut CutObserver<'_>>,
        registry: &NextRegistry,
    ) -> Result<Planned, String> {
        if self.part_sha != part.sha256 || self.triangles.is_none() {
            self.part_sha.clone_from(&part.sha256);
            self.triangles = Some(plan::part_triangles(&part.mesh));
            self.geometry = None;
            self.setups.clear();
        }
        crate::plan_inner(part, job, self, observer, registry)
    }

    pub(crate) fn geometry(
        &mut self,
        part: &Part,
        options: &plan::Options,
    ) -> Result<Arc<Value>, String> {
        let key = json!(options);
        if let Some((prior_key, geometry)) = &self.geometry
            && *prior_key == key
        {
            return Ok(geometry.clone());
        }
        let geometry = Arc::new(plan::plan(&part.analysis, Some(&part.mesh), options)?);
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
        evidence: execution::Evidence<'_>,
    ) -> Result<Arc<execution::RunResult>, String> {
        let id = setup["id"].as_str().ok_or("setup has no ID")?;
        // A setup's stock evolution is sequential and begins from the manifest's stock.
        // Unchanged setups are independent, including their tool-change positions and scene.
        let prefix_key = native
            .map(|job| PrefixKey::from_native(job, setup, &offset, evidence))
            .transpose()?;
        let mut hash = setup_context(setup, &offset)?;
        hash_value(&mut hash, &evidence.finish_tolerance_mm)?;
        if let Some(native) = native {
            hash_evidence_context(&mut hash, evidence)?;
            hash_value(&mut hash, &native.manifest)?;
            hash_value(&mut hash, &native.machine)?;
            hash_value(&mut hash, &native.tool_comments)?;
            hash_value(&mut hash, &native.program_notes)?;
            // These fields affect published attribution and target comparison.
            // A change can still reuse checked native motions as a prefix.
            hash_value(
                &mut hash,
                &native.parents.iter().collect::<BTreeMap<_, _>>(),
            )?;
            hash_value(
                &mut hash,
                &native.chamfer_allowances.iter().collect::<BTreeMap<_, _>>(),
            )?;
            for operation in native.manifest["operations"]
                .as_array()
                .into_iter()
                .flatten()
            {
                let id = operation["id"].as_str().ok_or("operation has no ID")?;
                hash_operation_policy(&mut hash, setup, native.operation_id(id))?;
                if let Some(values) = evidence.calculated.get(id) {
                    hash_value(
                        &mut hash,
                        &[
                            &values["tool_kind"],
                            &values["readouts"]["chipLoad"],
                            &values["cycle"],
                            &values["dwell"],
                            &values["finish_stepdown_mode"],
                            &values["passes"],
                            &values["spring_passes"],
                            &values["finishes_stock_top"],
                            &values["unreachableBlendTransitions"],
                        ],
                    )?;
                }
            }
        }
        if let Some(prefix_key) = &prefix_key {
            hash_value(&mut hash, &prefix_key.operations)?;
        }
        let key = hash.finalize().into();
        let variants = self.setups.entry(id.into()).or_default();
        if let Some(index) = variants.iter().position(|entry| entry.key == key) {
            let entry = variants.remove(index).expect("cached setup index");
            let result = entry.result.clone();
            variants.push_front(entry);
            timing::reused(id);
            return Ok(result);
        }

        let prefix = prefix_key.as_ref().and_then(|key| {
            variants
                .iter()
                .filter_map(|prior| {
                    let common = key.common_length(prior.prefix.as_ref()?);
                    let length = common.min(prior.result.clear_prefix.len());
                    (length > 0 && prior.result.program.is_some())
                        .then_some((prior.result.as_ref(), length))
                })
                .max_by_key(|(_, length)| *length)
        });
        let surface = self
            .triangles
            .as_ref()
            .expect("planner initialized")
            .as_deref()
            .map_err(String::clone)
            .and_then(|mesh| plan::setup_surface(mesh, setup));
        let result = if let Some(native) = native {
            execute_setup(native, setup, offset, surface, prefix, evidence)?
        } else {
            execution::RunResult {
                program: None,
                outcomes: Vec::new(),
                cutting_operations: Vec::new(),
                simulation: execution::uncut(setup, surface)?,
                clear_prefix: Vec::new(),
                checkpoints: VecDeque::new(),
                timeline: Arc::default(),
                #[cfg(test)]
                replayed: 0,
                #[cfg(test)]
                restored: 0,
            }
        };
        let result = Arc::new(result);
        variants.push_front(SetupResult {
            key,
            prefix: prefix_key,
            result: result.clone(),
        });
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
    prefix: Option<(&execution::RunResult, usize)>,
    evidence: execution::Evidence<'_>,
) -> Result<execution::RunResult, String> {
    if crate::timing::enabled() {
        let (result, measurements) = camlib::planning_profile::capture(|| {
            execution::run(native, setup, offset, surface, prefix, evidence)
        });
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
        execution::run(native, setup, offset, surface, prefix, evidence)
    }
}

#[cfg(not(feature = "profile-planning"))]
use execution::run as execute_setup;

fn setup_context(setup: &Value, offset: &str) -> Result<Sha256, String> {
    let mut hash = Sha256::new();
    for field in ["origin_model", "rotation", "stock"] {
        hash_value(&mut hash, &setup[field])?;
    }
    hash_value(&mut hash, &offset)?;
    Ok(hash)
}

fn hash_evidence_context(
    hash: &mut Sha256,
    evidence: execution::Evidence<'_>,
) -> Result<(), String> {
    hash_value(
        hash,
        &(evidence.material, evidence.coolant, evidence.stock_result),
    )
}

fn hash_operation_policy(hash: &mut Sha256, setup: &Value, id: &str) -> Result<(), String> {
    let design = setup["operations"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|design| design["id"] == id)
        .unwrap_or(&Value::Null);
    hash_value(
        hash,
        &[
            &design["needs_roughing"],
            &design["user_authored"],
            &design["params"]["rigidTap"],
        ],
    )
}

fn hash_value(hash: &mut Sha256, value: &impl serde::Serialize) -> Result<(), String> {
    serde_json::to_writer(DigestWriter(hash), value).map_err(|error| error.to_string())
}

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Operation, analyse_step, simulate};

    #[test]
    fn last_operation_edit_reuses_verified_stock() {
        let part = analyse_step(include_bytes!("../../../cam/samples/bracket.step")).unwrap();
        let mut planner = Planner::default();
        let mut job = Job::default();
        job.prefs.auto_chamfer = true;
        let initial = planner.plan_preview(&part, job).unwrap();
        let top = &initial.simulations[0];
        assert!(top.clear_prefix.len() > 3);
        assert!(initial.job.operations.iter().any(|op| op.regions.len() > 1));
        let mut edit = initial.job.clone();
        let last = edit.operations.last_mut().unwrap();
        let feed = last.calculated.as_ref().unwrap()["feed_mm_min"]
            .as_f64()
            .unwrap();
        last.overrides
            .insert("feed_mm_min".into(), json!(feed * 0.95));
        let changed = planner.plan_preview(&part, edit.clone()).unwrap();
        let new_top = &changed.simulations[0];
        assert_eq!(new_top.replayed, top.clear_prefix.len() - 1);
        assert_eq!(new_top.restored, new_top.replayed);

        let fresh = Planner::default().plan_preview(&part, edit).unwrap();
        assert_eq!(
            serde_json::to_value(&changed.programs[0].program).unwrap(),
            serde_json::to_value(&fresh.programs[0].program).unwrap()
        );
        assert_eq!(simulate(&changed), simulate(&fresh));

        let mut first = changed.job.clone();
        let Operation { overrides, .. } = first.operations.first_mut().unwrap();
        overrides.insert("feed_mm_min".into(), json!(350.));
        let changed_first = planner.plan_preview(&part, first).unwrap();
        assert_eq!(changed_first.simulations[0].replayed, 0);
    }

    #[test]
    fn origin_and_coolant_evidence_invalidate_the_cached_setup() {
        let part = analyse_step(include_bytes!(
            "../../../cam/fixtures/step-units/cube-mm.step"
        ))
        .unwrap();
        let mut planner = Planner::default();
        let air: Job = serde_json::from_value(json!({
            "material":"acetal","coolant":"air","prefs":{"plasticFinish":false}
        }))
        .unwrap();
        let original = planner.plan_preview(&part, air.clone()).unwrap();
        assert!(
            original.programs[0]
                .program
                .header_comments
                .contains(&"Planned coolant - air".into())
        );

        let mut mist = air;
        mist.coolant = crate::Coolant::Mist;
        let changed = planner.plan_preview(&part, mist.clone()).unwrap();
        assert!(!Arc::ptr_eq(
            &original.simulations[0],
            &changed.simulations[0]
        ));
        assert!(
            changed.programs[0]
                .program
                .header_comments
                .contains(&"Planned coolant - mist".into())
        );

        mist.origin = Some(crate::Origin {
            x: Some(crate::OriginAxis::Center),
            ..Default::default()
        });
        let rezeroed = planner.plan_preview(&part, mist).unwrap();
        assert_ne!(
            changed.plan["setups"][0]["origin_model"],
            rezeroed.plan["setups"][0]["origin_model"]
        );
    }

    #[test]
    fn all_recognition_options_participate_in_the_geometry_cache_key() {
        let part = analyse_step(include_bytes!(
            "../../../cam/fixtures/step-units/cube-mm.step"
        ))
        .unwrap();
        let mut planner = Planner::default();
        let mut options = plan::Options::default();
        let initial = planner.geometry(&part, &options).unwrap();
        options.skin = 0.25;
        let changed = planner.geometry(&part, &options).unwrap();
        let roughing_floor = |geometry: &Value| {
            geometry["setups"][0]["operations"]
                .as_array()
                .unwrap()
                .iter()
                .find(|op| op["kind"] == "roughing")
                .unwrap()["floor_z"]
                .as_f64()
                .unwrap()
        };
        assert_eq!(roughing_floor(&initial) - roughing_floor(&changed), 0.25);
        let prior_key = planner.geometry.as_ref().unwrap().0.clone();
        options.tap_threads = true;
        planner.geometry(&part, &options).unwrap();
        assert_ne!(prior_key, planner.geometry.as_ref().unwrap().0);
    }

    #[test]
    fn finishing_parameters_and_tool_comments_invalidate_the_right_cached_results() {
        let part = analyse_step(include_bytes!(
            "../../../cam/fixtures/step-units/cube-mm.step"
        ))
        .unwrap();
        let mut planner = Planner::default();
        let initial = planner.plan_preview(&part, Job::default()).unwrap();
        let mut edited = initial.job.clone();
        let flat = edited
            .operations
            .iter_mut()
            .find(|op| op.kind == "flat_finish")
            .unwrap();
        flat.overrides.insert("pass_angle_deg".into(), json!(90.));
        let flat_id = flat.id.clone();
        let tool_id = flat.calculated.as_ref().unwrap()["tool"]
            .as_str()
            .unwrap()
            .to_owned();
        let changed = planner.plan_preview(&part, edited).unwrap();
        let tool = initial.programs[0].program.tool_comments.clone();
        let cuts = |planned: &Planned| {
            planned.programs[0]
                .motions
                .iter()
                .filter(|motion| motion.operation == flat_id)
                .map(|motion| motion.curve.end())
                .collect::<Vec<_>>()
        };
        assert!(!cuts(&initial).is_empty());
        assert_ne!(cuts(&initial), cuts(&changed));
        assert!(changed.simulations[0].replayed > 0);

        let mut edited = changed.job.clone();
        let mut renamed = crate::cutting::default_library()["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["id"] == tool_id)
            .unwrap()
            .clone();
        renamed["name"] = json!("Shop finishing mill");
        edited.tool_library.tools.push(renamed);
        let renamed = planner.plan_preview(&part, edited).unwrap();
        assert_eq!(cuts(&renamed), cuts(&changed));
        assert_eq!(
            renamed.simulations[0].replayed,
            changed.simulations[0].clear_prefix.len()
        );
        let comments = &renamed.programs[0].program.tool_comments;
        assert_ne!(comments, &tool);
        assert!(
            comments
                .values()
                .any(|name| name.contains("Shop finishing mill"))
        );
    }

    #[test]
    fn editing_the_bottom_setup_reuses_the_top_program() {
        let part = analyse_step(include_bytes!("../../../cam/samples/manifold.step")).unwrap();
        let mut planner = Planner::default();
        let initial = planner.plan_preview(&part, Job::default()).unwrap();
        assert_eq!(initial.programs[0].setup, "top");
        assert_eq!(initial.programs[1].setup, "bottom");

        let mut edited = initial.job.clone();
        let op = edited
            .operations
            .iter_mut()
            .rev()
            .find(|op| op.setup == "bottom" && op.calculated.is_some())
            .unwrap();
        let feed = op.calculated.as_ref().unwrap()["feed_mm_min"]
            .as_f64()
            .unwrap();
        op.overrides
            .insert("feed_mm_min".into(), json!(feed * 0.95));
        let changed = planner.plan_preview(&part, edited).unwrap();
        assert!(Arc::ptr_eq(
            &initial.simulations[0],
            &changed.simulations[0]
        ));
        assert!(!Arc::ptr_eq(
            &initial.simulations[1],
            &changed.simulations[1]
        ));
    }

    #[test]
    fn editing_a_fixture_body_replans_its_operation_and_reuses_unaffected_work() {
        let part = analyse_step(include_bytes!("../../../cam/samples/manifold.step")).unwrap();
        let mut planner = Planner::default();
        let initial = planner.plan_preview(&part, Job::default()).unwrap();
        let top = &initial.programs[0];
        assert_eq!(top.setup, "top");
        assert_eq!(initial.programs[1].setup, "bottom");
        let op = &top.operations.last().unwrap().id;
        let mut job = initial.job.clone();
        let workholding = |bottom| {
            serde_json::from_value(json!({"items":[{
                "id":"clamp", "kind":"clamp", "min":[100.,100.,bottom], "max":[102.,102.,-5.],
                "appliesTo":[op],
            }]}))
            .unwrap()
        };
        job.fixtures = workholding(-7.);
        let bound = planner.plan_preview(&part, job).unwrap();
        let mut job = bound.job.clone();
        // Changing only the base of the box leaves top clearance and the native
        // manifest's XY avoid area unchanged. The exact fixture scene must still be refreshed.
        job.fixtures = workholding(-9.);
        let edited = planner.plan_preview(&part, job).unwrap();
        let old_top = &bound.simulations[0];
        let new_top = &edited.simulations[0];
        assert!(old_top.clear_prefix.len() > 1);
        assert!(!Arc::ptr_eq(old_top, new_top));
        assert_eq!(new_top.replayed, old_top.clear_prefix.len() - 1);
        assert!(Arc::ptr_eq(&bound.simulations[1], &edited.simulations[1]));
        assert_eq!(
            serde_json::to_value(&bound.programs[0].program).unwrap(),
            serde_json::to_value(&edited.programs[0].program).unwrap(),
        );
    }
}
