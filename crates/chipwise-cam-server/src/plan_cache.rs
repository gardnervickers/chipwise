//! Bounded workspace cache for fully checked native plans.

use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use chipwise_cam::Planned;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use sha2::{Digest, Sha256};

const DIRECTORY: &str = ".chipwise-cache/plans-v2";
const BUILD: &str = env!("CHIPWISE_CAM_BUILD_FINGERPRINT");
const DIGEST_LEN: usize = 32;
const MAX_ENTRY: usize = 64 * 1024 * 1024;
const MAX_BYTES: u64 = 256 * 1024 * 1024;
const MAX_ENTRIES: usize = 16;

mod operation_paths;
pub(crate) use operation_paths::OperationPaths;

#[derive(Clone)]
pub(crate) struct PlanCache {
    directory: PathBuf,
    max_entries: usize,
}

pub(crate) struct PlanKeys {
    pub input: String,
    pub reconciled: String,
    pub overwrite: bool,
}

/// The wire input used for geometry picks and the finite, ordered native
/// input that can identify an immutable plan.
#[derive(Clone)]
pub(crate) struct PreparedInput {
    pub value: Value,
    pub ordered: Option<[u8; 32]>,
}

impl PreparedInput {
    pub fn new(job: &chipwise_cam::Job, reuse: bool) -> serde_json::Result<Self> {
        Ok(Self {
            value: serde_json::to_value(job)?,
            ordered: reuse
                .then(|| chipwise_cam::traces::input_key(job))
                .flatten(),
        })
    }
}

/// The canonical lookup accepts both the submitted job and the reconciled
/// job. Verify the ordered source for the alias that matched before reuse.
#[derive(Clone, Copy, Serialize, Deserialize)]
pub(crate) struct OrderedInputs {
    pub input: [u8; 32],
    pub reconciled: [u8; 32],
}

#[derive(Serialize, Deserialize)]
struct CheckedPlan<T> {
    ordered: OrderedInputs,
    plan: T,
}

impl PlanCache {
    pub fn new(workspace: &Path) -> Self {
        Self {
            directory: workspace.join(DIRECTORY),
            max_entries: MAX_ENTRIES,
        }
    }

    pub fn key(step_sha: &str, job: &Value) -> String {
        let external = chipwise_cam::cutting::external_machine_fingerprint()
            .ok()
            .flatten();
        match external {
            Some(fingerprint) => key_for_build(&format!("{BUILD}/{fingerprint}"), step_sha, job),
            None => key_for_build(BUILD, step_sha, job),
        }
    }

    /// The stored plan for `key` and its ordered input, or `None` for a
    /// miss. An entry is used only when its name, checksum, ordered input
    /// and whole payload check out: every published toolpath is validated
    /// again under the limits it was stored with, so an entry with a path or
    /// limit that is missing, extra or fails is a miss, never a plan with
    /// limits made up for it. Nothing else is revalidated.
    pub fn load(&self, key: &str, ordered: [u8; 32]) -> Option<Planned> {
        self.matching(key).ok()?.into_iter().find_map(|(_, path)| {
            let (input, reconciled) = entry_keys(path.file_name()?.to_str()?)?;
            let record: CheckedPlan<Planned> = Self::read(&path)?;
            // A rotary plan needs the exact checked motion and incoming
            // stocks. Neither survives serialization. Reject old entries too.
            if record.plan.requires_motion() {
                return None;
            }
            ((input == key && record.ordered.input == ordered)
                || (reconciled == key && record.ordered.reconciled == ordered))
                .then_some(record.plan)
        })
    }

    pub fn store_plan(
        &self,
        keys: PlanKeys,
        ordered: OrderedInputs,
        plan: &Planned,
    ) -> io::Result<bool> {
        // SetupProgram.entry_stock is an in-memory snapshot. Lowering a
        // body blank needs that material even on the first setup, so a
        // resumed job must rebuild it from the saved picks and STEP.
        if plan.requires_motion() || matches!(plan.job.stock, chipwise_cam::Stock::Mesh { .. }) {
            return Ok(false);
        }
        self.store(keys, &CheckedPlan { ordered, plan })
    }

    fn matching(&self, key: &str) -> io::Result<Vec<(bool, PathBuf)>> {
        let mut matches = self
            .entries()?
            .filter_map(|entry| {
                let name = entry.file_name();
                let (input, reconciled) = name.to_str().and_then(entry_keys)?;
                (input == key || reconciled == key).then(|| (input != key, entry.path()))
            })
            .collect::<Vec<_>>();
        matches.sort_unstable();
        Ok(matches)
    }

    fn read<T: DeserializeOwned>(path: &Path) -> Option<T> {
        if !fs::symlink_metadata(path).ok()?.file_type().is_file() {
            return None;
        }
        let file = fs::File::open(path).ok()?;
        let size = file.metadata().ok()?.len();
        if !(DIGEST_LEN as u64..=MAX_ENTRY as u64).contains(&size) {
            return None;
        }
        let mut bytes = Vec::with_capacity(size as usize);
        (&file)
            .take(MAX_ENTRY as u64 + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        if bytes.len() as u64 != size {
            return None;
        }
        let (digest, payload) = bytes.split_at(DIGEST_LEN);
        if digest != checksum(path.file_name()?.to_str()?, payload) {
            return None;
        }
        let plan = serde_json::from_slice(payload).ok()?;
        let _ = file.set_modified(SystemTime::now());
        Some(plan)
    }

    pub fn store(&self, keys: PlanKeys, payload: &impl Serialize) -> io::Result<bool> {
        // Concurrent same-process imports may share an unchecked plan. Let any
        // of them fill the disk cache if it is the first to finish verification.
        if !keys.overwrite
            && let Ok(entries) = self.matching(&keys.input)
            && let Some(file) = entries
                .into_iter()
                .find_map(|(_, path)| fs::File::open(path).ok())
        {
            let _ = file.set_modified(SystemTime::now());
            return Ok(false);
        }
        let name = format!("{}-{}.plan", keys.input, keys.reconciled);
        let mut encoded = BoundedPayload::default();
        if let Err(error) = serde_json::to_writer(&mut encoded, payload) {
            if encoded.full {
                return Ok(false);
            }
            return Err(io::Error::other(error));
        }
        fs::create_dir_all(&self.directory)?;
        // Serialize writes and pruning across server processes sharing the workspace.
        // Readers can use fully published files while the next entry is written.
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.directory.join("write.lock"))?;
        if lock.try_lock().is_err() {
            return Ok(false);
        }
        for entry in fs::read_dir(&self.directory)?.filter_map(Result::ok) {
            if entry.file_name().to_string_lossy().starts_with(".pending-")
                && entry.file_type().is_ok_and(|kind| kind.is_file())
            {
                fs::remove_file(entry.path())?;
            }
        }
        let mut file = tempfile::Builder::new()
            .prefix(".pending-")
            .tempfile_in(&self.directory)?;
        file.write_all(&checksum(&name, &encoded.bytes))?;
        file.write_all(&encoded.bytes)?;
        file.as_file().sync_all()?;
        file.persist(self.directory.join(name))
            .map_err(|error| error.error)?;
        self.prune()?;
        Ok(true)
    }

    fn entries(&self) -> io::Result<impl Iterator<Item = fs::DirEntry>> {
        Ok(fs::read_dir(&self.directory)?
            .filter_map(Result::ok)
            .filter(|entry| {
                entry.file_name().to_str().and_then(entry_keys).is_some()
                    && entry.file_type().is_ok_and(|kind| kind.is_file())
            }))
    }

    fn prune(&self) -> io::Result<()> {
        let mut entries = self
            .entries()?
            .filter_map(|entry| {
                let meta = entry.metadata().ok()?;
                Some((
                    meta.modified().unwrap_or(UNIX_EPOCH),
                    meta.len(),
                    entry.path(),
                ))
            })
            .collect::<Vec<_>>();
        entries.sort_unstable_by(|a, b| b.cmp(a));
        let mut total = 0_u64;
        let mut kept = 0;
        for (_, size, path) in entries {
            if kept < self.max_entries && size <= MAX_ENTRY as u64 && size <= MAX_BYTES - total {
                total += size;
                kept += 1;
            } else {
                match fs::remove_file(path) {
                    Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
                    _ => {}
                }
            }
        }
        Ok(())
    }
}

fn entry_keys(name: &str) -> Option<(&str, &str)> {
    let (input, reconciled) = name.strip_suffix(".plan")?.split_once('-')?;
    [input, reconciled]
        .iter()
        .all(|key| key.len() == DIGEST_LEN * 2 && key.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then_some((input, reconciled))
}

fn key_for_build(build: &str, step_sha: &str, job: &Value) -> String {
    let mut canonical = job.clone();
    canonical.sort_all_objects();
    let job_sha = Sha256::digest(canonical.to_string());
    let mut digest = Sha256::new();
    update_build_key(&mut digest, build);
    digest.update(step_sha);
    digest.update(job_sha);
    format!("{:x}", digest.finalize())
}

fn update_build_key(digest: &mut Sha256, build: &str) {
    digest.update(build);
}

fn checksum(name: &str, payload: &[u8]) -> [u8; DIGEST_LEN] {
    let mut digest = Sha256::new();
    digest.update(name);
    digest.update(payload);
    digest.finalize().into()
}

#[derive(Default)]
struct BoundedPayload {
    bytes: Vec<u8>,
    full: bool,
}

impl Write for BoundedPayload {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > MAX_ENTRY - DIGEST_LEN - self.bytes.len() {
            self.full = true;
            return Err(io::Error::other("plan exceeds workspace cache entry limit"));
        }
        self.bytes.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
#[path = "build_fingerprint.rs"]
mod build_fingerprint;

#[cfg(test)]
mod tests {
    use chipwise_cam::{Job, Planner, analyse_step};
    use serde_json::json;

    use super::*;

    #[test]
    fn a_material_profile_edit_invalidates_a_checked_entry() {
        let workspace = tempfile::tempdir().unwrap();
        let source = workspace.path().join("source");
        for directory in [
            "crates",
            "cam/vendor/unbuilt-port-source/src",
            "cam/tools",
            "mymill_feeds/data",
            "mymill_feeds/profiles/machines",
            "mymill_feeds/profiles/materials",
        ] {
            fs::create_dir_all(source.join(directory)).unwrap();
        }
        for file in [
            "Cargo.toml",
            "Cargo.lock",
            "cam/tools/default-library.json",
            "cam/vendor/unbuilt-port-source/Cargo.toml",
        ] {
            fs::write(source.join(file), "").unwrap();
        }
        let material = source.join("mymill_feeds/profiles/materials/aluminum.yaml");
        fs::write(&material, "name: aluminum\n").unwrap();
        let build = || {
            let mut profile_watched = false;
            let hash = build_fingerprint::source_fingerprint(&source, |path| {
                profile_watched |= material.starts_with(path);
            })
            .unwrap();
            assert!(profile_watched, "Cargo must watch material profiles");
            format!("{:x}", hash.finalize())
        };
        let part = analyse_step(include_bytes!(
            "../../../cam/fixtures/step-units/cube-mm.step"
        ))
        .unwrap();
        let job = Job::default();
        let input = serde_json::to_value(&job).unwrap();
        let plan = Planner::default().plan_preview(&part, job).unwrap();
        let cache = PlanCache::new(workspace.path());
        let key = key_for_build(&build(), &part.sha256, &input);
        fs::write(
            source.join("cam/vendor/unbuilt-port-source/src/lib.rs"),
            "// An optional checkout is not a build input.",
        )
        .unwrap();
        assert_eq!(key, key_for_build(&build(), &part.sha256, &input));
        cache
            .store_plan(
                PlanKeys {
                    input: key.clone(),
                    reconciled: key.clone(),
                    overwrite: true,
                },
                OrderedInputs {
                    input: [1; 32],
                    reconciled: [2; 32],
                },
                &plan,
            )
            .unwrap();
        assert!(
            PlanCache::new(workspace.path())
                .load(&key, [1; 32])
                .is_some()
        );
        assert!(cache.load(&key, [2; 32]).is_some());
        assert!(cache.load(&key, [3; 32]).is_none());
        fs::write(&material, "name: aluminum\ndescription: changed profile\n").unwrap();
        let foreign = key_for_build(&build(), &part.sha256, &input);
        assert_ne!(key, foreign);
        assert!(cache.load(&foreign, [1; 32]).is_none());
        // The fingerprint cannot be bypassed by renaming the entry.
        fs::rename(
            cache.directory.join(format!("{key}-{key}.plan")),
            cache.directory.join(format!("{foreign}-{foreign}.plan")),
        )
        .unwrap();
        assert!(cache.load(&foreign, [1; 32]).is_none());
    }

    #[test]
    fn a_body_blank_rebuilds_its_entry_stock_after_restart() {
        use chipwise_cam::{Setup, bodies, engine::NextRegistry};

        let part =
            analyse_step(include_bytes!("../../../cam/fixtures/coupons/bodies.step")).unwrap();
        let mut job = Job {
            setups: vec![Setup::default()],
            ..Job::default()
        };
        for body in bodies::bodies(&part) {
            match body.bounds.unwrap().min[2] {
                -1.0 => job.bodies.stock = Some(body.id),
                -6.0 => job.bodies.fixture = Some(body.id),
                _ => {}
            }
        }
        let target = bodies::machined(&part, &job.bodies).unwrap().unwrap();
        let plan = Planner::default()
            .outline(&target, job, &NextRegistry::default())
            .unwrap();
        let workspace = tempfile::tempdir().unwrap();
        let cache = PlanCache::new(workspace.path());
        let key = PlanCache::key(&part.sha256, &serde_json::to_value(&plan.job).unwrap());
        let stored = cache
            .store_plan(
                PlanKeys {
                    input: key.clone(),
                    reconciled: key.clone(),
                    overwrite: true,
                },
                OrderedInputs {
                    input: [1; 32],
                    reconciled: [1; 32],
                },
                &plan,
            )
            .unwrap();
        assert!(!stored);
        assert!(cache.load(&key, [1; 32]).is_none());
    }

    #[test]
    fn reordered_tool_fields_miss_the_checked_plan_with_other_wire_bytes() {
        let part = analyse_step(include_bytes!(
            "../../../cam/fixtures/step-units/cube-mm.step"
        ))
        .unwrap();
        let job = |tool| {
            let mut job = Job::default();
            job.tool_library.tools.push(tool);
            job
        };
        let library: Value =
            serde_json::from_str(include_str!("../../../cam/tools/default-library.json")).unwrap();
        let tool = library["tools"][0].clone();
        let mut reordered = tool.clone();
        let fields = reordered.as_object_mut().unwrap();
        let id = fields.shift_remove("id").unwrap();
        fields.insert("id".into(), id);
        let a = job(tool);
        let b = job(reordered);
        let ordered = |job: &Job| chipwise_cam::traces::input_key(job).unwrap();
        let canonical =
            |job: &Job| PlanCache::key(&part.sha256, &serde_json::to_value(job).unwrap());
        assert_eq!(canonical(&a), canonical(&b));
        assert_ne!(ordered(&a), ordered(&b));
        let workspace = tempfile::tempdir().unwrap();
        let cache = PlanCache::new(workspace.path());
        let a_plan = Planner::default().plan_preview(&part, a.clone()).unwrap();
        let b_plan = Planner::default().plan_preview(&part, b.clone()).unwrap();
        let bytes = |plan: &Planned| serde_json::to_vec(plan).unwrap();
        assert_ne!(bytes(&a_plan), bytes(&b_plan));
        let keys = PlanKeys {
            input: canonical(&a),
            reconciled: canonical(&a),
            overwrite: true,
        };
        cache
            .store_plan(
                keys,
                OrderedInputs {
                    input: ordered(&a),
                    reconciled: ordered(&a),
                },
                &a_plan,
            )
            .unwrap();
        assert_eq!(
            bytes(&a_plan),
            bytes(&cache.load(&canonical(&a), ordered(&a)).unwrap())
        );
        assert!(cache.load(&canonical(&b), ordered(&b)).is_none());
    }

    /// A stored plan restores each published toolpath under exactly the
    /// limits it was validated with. An entry whose checksum matches but
    /// whose paths or limits do not hold, on the first or the last path of
    /// the setup, is a miss.
    #[test]
    fn a_checksum_valid_entry_with_unchecked_paths_or_limits_is_a_miss() {
        use chipwise_geom::{Curve3, Point3};
        use chipwise_toolpath::{Feed, Move, MoveKind, Span, Toolpath};

        let part = analyse_step(include_bytes!(
            "../../../cam/fixtures/step-units/cube-mm.step"
        ))
        .unwrap();
        let job = Planner::default()
            .with_suggested_setups(&part, Job::default())
            .unwrap();
        let plan = Planner::default()
            .plan_preview_with_registry(&part, job, crate::sessions::application_registry())
            .unwrap();
        let (setup, program) = plan
            .programs
            .iter()
            .enumerate()
            .find(|(_, program)| program.toolpaths.len() > 1)
            .expect("the cube has several toolpaths");
        let last = program.toolpaths.len() - 1;
        let workspace = tempfile::tempdir().unwrap();
        let cache = PlanCache::new(workspace.path());
        let key = format!("{:064x}", 7);
        let keys = PlanKeys {
            input: key.clone(),
            reconciled: key.clone(),
            overwrite: true,
        };
        let ordered = OrderedInputs {
            input: [1; 32],
            reconciled: [1; 32],
        };
        assert!(cache.store_plan(keys, ordered, &plan).unwrap());
        let loaded = cache.load(&key, [1; 32]).unwrap();
        assert_eq!(loaded.programs.len(), plan.programs.len());
        for (loaded, stored) in loaded.programs.iter().zip(&plan.programs) {
            assert_eq!(loaded.toolpaths, stored.toolpaths);
            assert_eq!(loaded.toolpaths.options(), stored.toolpaths.options());
        }

        let file = cache.directory.join(format!("{key}-{key}.plan"));
        let name = format!("{key}-{key}.plan");
        let stored: Value =
            serde_json::from_slice(&fs::read(&file).unwrap()[DIGEST_LEN..]).unwrap();
        // The entry rewritten with `edit` applied to the setup's program and
        // a checksum that matches the new bytes.
        let rewrite = |edit: &dyn Fn(&mut Value)| {
            let mut payload = stored.clone();
            edit(&mut payload["plan"]["programs"][setup]);
            let bytes = serde_json::to_vec(&payload).unwrap();
            fs::write(&file, [&checksum(&name, &bytes)[..], &bytes].concat()).unwrap();
            cache.load(&key, [1; 32])
        };
        assert!(
            rewrite(&|_| {}).is_some(),
            "rewritten unchanged, still a hit"
        );
        let path = |program: &Value, index: usize| -> Toolpath {
            serde_json::from_value(program["toolpaths"][index].clone()).unwrap()
        };
        for index in [0, last] {
            let miss = |what: &str, edit: &dyn Fn(&mut Value)| {
                assert!(rewrite(edit).is_none(), "path {index}: {what}");
            };
            miss("no spans", &|program| {
                program["toolpaths"][index]["spans"] = json!([]);
            });
            miss("a gap after its motion", &|program| {
                let mut moved = path(program, index);
                let end = moved.end_pose().unwrap();
                let from = end.tip + Point3::new(5.0, 0.0, 0.0);
                moved.spans.push(Span::ConstantAxis {
                    axis: end.axis,
                    moves: vec![Move {
                        curve: Curve3::Line {
                            from,
                            to: from + Point3::X,
                        },
                        kind: MoveKind::Rapid,
                        feed: Feed::Rapid,
                        tag: Default::default(),
                    }],
                });
                program["toolpaths"][index] = serde_json::to_value(moved).unwrap();
            });
            for (field, value) in [
                ("continuity", json!(-1.0)),
                ("axis_lever", json!(-1.0)),
                // A limit it is no longer within: no move is a metre long.
                ("continuity", json!(1000.0)),
                ("continuity", Value::Null),
            ] {
                miss(&format!("{field} {value}"), &|program| {
                    program["toolpath_limits"][index][field] = value.clone();
                });
            }
            miss("its limits removed", &|program| {
                program["toolpath_limits"]
                    .as_array_mut()
                    .unwrap()
                    .remove(index);
            });
        }
        assert!(
            rewrite(&|program| {
                program
                    .as_object_mut()
                    .unwrap()
                    .shift_remove("toolpath_limits");
            })
            .is_none()
        );
        assert!(rewrite(&|_| {}).is_some());
    }

    #[test]
    fn key_sorts_nested_objects_and_preserves_array_order() {
        let a: Value = serde_json::from_str(r#"{"ops":[{"a":1,"b":2},3],"name":"part"}"#).unwrap();
        let b: Value = serde_json::from_str(r#"{"name":"part","ops":[{"b":2,"a":1},3]}"#).unwrap();
        assert_eq!(PlanCache::key("step", &a), PlanCache::key("step", &b));
        assert_ne!(
            PlanCache::key("step", &a),
            PlanCache::key("step", &json!({"ops":[3,{"a":1,"b":2}],"name":"part"}))
        );
    }

    #[test]
    fn pruning_keeps_the_newest_entries_within_both_limits() {
        let workspace = tempfile::tempdir().unwrap();
        let cache = PlanCache::new(workspace.path());
        fs::create_dir(&workspace.path().join(".chipwise-cache")).unwrap();
        fs::create_dir(&cache.directory).unwrap();
        let create = |index: usize, size| {
            let path = cache
                .directory
                .join(format!("{index:064x}-{index:064x}.plan"));
            let file = fs::File::create(&path).unwrap();
            file.set_len(size).unwrap();
            file.set_modified(
                UNIX_EPOCH + std::time::Duration::from_secs(1_000_000 + index as u64),
            )
            .unwrap();
            path
        };
        let oldest = create(0, 1);
        for index in 1..=MAX_ENTRIES {
            create(index, 1);
        }
        cache.prune().unwrap();
        assert!(!oldest.exists());
        assert_eq!(cache.entries().unwrap().count(), MAX_ENTRIES);

        let max_size = MAX_ENTRY as u64;
        let oldest_large = create(MAX_ENTRIES + 1, max_size);
        for offset in 0..(MAX_BYTES / max_size) as usize {
            create(MAX_ENTRIES + 2 + offset, max_size);
        }
        cache.prune().unwrap();
        assert!(!oldest_large.exists());
        assert_eq!(
            cache
                .entries()
                .unwrap()
                .map(|entry| entry.metadata().unwrap().len())
                .sum::<u64>(),
            MAX_BYTES
        );
    }
}
