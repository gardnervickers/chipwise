//! Build-scoped canonical paths in the workspace. Replay snapshots stay in memory.

use std::path::Path;

use chipwise_cam::engine::OperationPathStore;
use chipwise_geom::RemovalCylinder;
use chipwise_toolpath::Toolpath;
use sha2::{Digest, Sha256};

use super::{BUILD, PlanCache, PlanKeys};

pub(crate) struct OperationPaths(PlanCache);

impl OperationPaths {
    pub(crate) fn new(workspace: &Path) -> Self {
        Self(PlanCache {
            directory: workspace.join(".chipwise-cache/operation-paths-v1"),
            max_entries: 256,
        })
    }

    fn key(key: [u8; 32]) -> String {
        let mut hash = Sha256::new();
        hash.update(BUILD);
        hash.update(key);
        format!("{:x}", hash.finalize())
    }
}

impl OperationPathStore for OperationPaths {
    fn load(&self, key: [u8; 32]) -> Option<(Toolpath, f64, Vec<RemovalCylinder>)> {
        let key = Self::key(key);
        PlanCache::read(&self.0.directory.join(format!("{key}-{key}.plan")))
    }

    fn store(&self, key: [u8; 32], path: &Toolpath, allowance: f64, removal: &[RemovalCylinder]) {
        let key = Self::key(key);
        let _ = self.0.store(
            PlanKeys {
                input: key.clone(),
                reconciled: key,
                overwrite: true,
            },
            &(path, allowance, removal),
        );
    }
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
    };

    use chipwise_cam::{Job, Planner, analyse_step};

    use super::*;

    struct CountWrites {
        files: OperationPaths,
        writes: AtomicUsize,
    }

    impl OperationPathStore for CountWrites {
        fn load(&self, key: [u8; 32]) -> Option<(Toolpath, f64, Vec<RemovalCylinder>)> {
            self.files.load(key)
        }

        fn store(
            &self,
            key: [u8; 32],
            path: &Toolpath,
            allowance: f64,
            removal: &[RemovalCylinder],
        ) {
            self.writes.fetch_add(1, Ordering::Relaxed);
            self.files.store(key, path, allowance, removal);
        }
    }

    #[test]
    fn manifold_paths_survive_restart_and_corruption_is_a_miss() {
        // The default manifold produces both facing and hole toolpaths.
        let workspace = tempfile::tempdir().unwrap();
        let part = analyse_step(include_bytes!("../../../../cam/samples/manifold.step")).unwrap();
        let store = || {
            Arc::new(CountWrites {
                files: OperationPaths::new(workspace.path()),
                writes: AtomicUsize::new(0),
            })
        };
        let run = |store: Arc<CountWrites>| {
            let plan = Planner::with_operation_paths(store)
                .plan_preview(&part, Job::default())
                .unwrap();
            let paths: usize = plan
                .programs
                .iter()
                .map(|setup| setup.toolpaths.len())
                .sum();
            assert!(
                paths >= 7,
                "Manifold should plan its hole cycles and thread mill"
            );
            let threaded = plan
                .programs
                .iter()
                .map(|setup| setup.permitted_removal.len())
                .sum::<usize>();
            assert_eq!(threaded, 1);
            (paths, serde_json::to_vec(&plan).unwrap())
        };
        let cold = store();
        let expected = run(cold.clone());
        assert_eq!(cold.writes.load(Ordering::Relaxed), expected.0);

        let restart = store();
        assert_eq!(run(restart.clone()), expected);
        assert_eq!(restart.writes.load(Ordering::Relaxed), 0);

        let file = restart.files.0.entries().unwrap().next().unwrap().path();
        fs::write(file, b"truncated").unwrap();
        let repaired = store();
        assert_eq!(run(repaired.clone()), expected);
        assert_eq!(repaired.writes.load(Ordering::Relaxed), 1);
    }
}
