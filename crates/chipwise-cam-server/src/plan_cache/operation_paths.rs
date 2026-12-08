//! Build-scoped canonical paths in the workspace. Replay snapshots stay in memory.

use std::path::Path;

use chipwise_cam::engine::{OperationPathStore, PlannedOperation};
use sha2::{Digest, Sha256};

use super::{BUILD, PlanCache, PlanKeys, update_build_key};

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
        update_build_key(&mut hash, BUILD);
        hash.update(key);
        format!("{:x}", hash.finalize())
    }
}

impl OperationPathStore for OperationPaths {
    fn load(&self, key: [u8; 32]) -> Option<PlannedOperation> {
        let key = Self::key(key);
        PlanCache::read(&self.0.directory.join(format!("{key}-{key}.plan")))
    }

    fn store(&self, key: [u8; 32], operation: &PlannedOperation) {
        let key = Self::key(key);
        let _ = self.0.store(
            PlanKeys {
                input: key.clone(),
                reconciled: key,
                overwrite: true,
            },
            operation,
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

    use chipwise_cam::{Job, OperationPlanningSource, Planner, analyse_step};
    use chipwise_geom::{Curve3, Point3, RemovalCylinder, Unit3, removal::RemovalVolumes};
    use chipwise_toolpath::{Feed, Move, MoveKind, OpId, Span, ToolId, Toolpath};
    use serde_json::json;

    use super::*;

    struct CountWrites {
        files: OperationPaths,
        writes: AtomicUsize,
    }

    impl OperationPathStore for CountWrites {
        fn load(&self, key: [u8; 32]) -> Option<PlannedOperation> {
            self.files.load(key)
        }

        fn store(&self, key: [u8; 32], operation: &PlannedOperation) {
            self.writes.fetch_add(1, Ordering::Relaxed);
            self.files.store(key, operation);
        }
    }

    #[test]
    fn operation_path_store_round_trips_optional_metadata() {
        let workspace = tempfile::tempdir().unwrap();
        let store = OperationPaths::new(workspace.path());
        let path = Toolpath {
            op: OpId("hole".into()),
            tool: ToolId("drill".into()),
            spans: vec![Span::ConstantAxis {
                axis: Unit3::Z,
                moves: vec![Move {
                    curve: Curve3::line(Point3::Z, Point3::ZERO).unwrap(),
                    kind: MoveKind::Cut,
                    feed: Feed::PerMinute(120.),
                    tag: Default::default(),
                }],
            }],
            tolerance: Default::default(),
        };
        let without_metadata = json!({"path": path, "allowance": 0.0});
        let mut with_metadata = without_metadata.clone();
        with_metadata["hole_notes"] = json!([{"AlreadyCleared": {"mouth": [1., 2., 3.]}}]);
        with_metadata["authorized_removal"] = json!(RemovalVolumes::from_cylinders(vec![
            RemovalCylinder::new(Point3::Z, Unit3::Z, 3., 2.).unwrap(),
        ]));
        with_metadata["execution"] = json!({
            "readouts": {"depthMm": 1.0},
            "notes": ["Stock permits a shorter drill move."]
        });
        for (key, expected) in [([0; 32], without_metadata), ([1; 32], with_metadata)] {
            let operation = serde_json::from_value(expected.clone()).unwrap();
            store.store(key, &operation);
            let restart = OperationPaths::new(workspace.path());
            let actual = serde_json::to_value(restart.load(key).unwrap()).unwrap();
            assert_eq!(actual, expected);
        }
    }

    /// Plan `part`'s default job three times against one workspace: cold,
    /// after a restart, and after one stored path is truncated. `check` sees
    /// every plan.
    fn paths_survive_restart_and_corruption_is_a_miss(
        part: &chipwise_cam::Part,
        check: impl Fn(&chipwise_cam::Planned),
    ) {
        let workspace = tempfile::tempdir().unwrap();
        let saved_inputs = serde_json::to_vec(&Job::default()).unwrap();
        let store = || {
            Arc::new(CountWrites {
                files: OperationPaths::new(workspace.path()),
                writes: AtomicUsize::new(0),
            })
        };
        let run = |store: Arc<CountWrites>| {
            let plan = Planner::with_operation_paths(store)
                .plan_preview_with_registry(
                    part,
                    serde_json::from_slice(&saved_inputs).unwrap(),
                    crate::sessions::application_registry(),
                )
                .unwrap();
            check(&plan);
            let paths: usize = plan
                .programs
                .iter()
                .map(|setup| setup.toolpaths.len())
                .sum();
            let misses = plan
                .operation_outcomes
                .iter()
                .filter(|outcome| {
                    outcome
                        .planning
                        .is_some_and(|planning| planning.source == OperationPlanningSource::Planned)
                })
                .count();
            ((paths, serde_json::to_vec(&plan).unwrap()), misses)
        };
        let cold = store();
        let (expected, cold_misses) = run(cold.clone());
        // One miss would not tell a truncated file from an empty store.
        assert!(expected.0 > 1, "{} paths", expected.0);
        assert_eq!(cold_misses, expected.0);
        assert_eq!(cold.writes.load(Ordering::Relaxed), expected.0);

        let restart = store();
        let (restored, misses) = run(restart.clone());
        assert_eq!(misses, 0);
        assert!(restored == expected, "restored plan bytes changed");
        assert_eq!(restart.writes.load(Ordering::Relaxed), 0);

        let file = restart.files.0.entries().unwrap().next().unwrap().path();
        fs::write(file, b"truncated").unwrap();
        let repaired = store();
        let (restored, misses) = run(repaired.clone());
        assert_eq!(misses, 1);
        assert!(restored == expected, "repaired plan bytes changed");
        assert_eq!(repaired.writes.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn cube_paths_survive_restart_and_corruption_is_a_miss() {
        let part = analyse_step(include_bytes!(
            "../../../../cam/fixtures/step-units/cube-mm.step"
        ))
        .unwrap();
        paths_survive_restart_and_corruption_is_a_miss(&part, |_| {});
    }

    #[test]
    fn manifold_paths_survive_restart_and_corruption_is_a_miss() {
        // Both setups include the floor and wall finishes and their stock
        // preparation, in addition to the facing, roughing and hole paths.
        // The top setup has a floor rest for its narrow pocket at Z-7.
        const EXPECTED_PATHS: usize = 29;
        let part = analyse_step(include_bytes!("../../../../cam/samples/manifold.step")).unwrap();
        paths_survive_restart_and_corruption_is_a_miss(&part, |plan| {
            let paths: usize = plan
                .programs
                .iter()
                .map(|setup| setup.toolpaths.len())
                .sum();
            assert_eq!(paths, EXPECTED_PATHS, "{:?}", plan.operation_outcomes);
            let floor = plan
                .operation_outcomes
                .iter()
                .find(|outcome| {
                    outcome["setup"] == "bottom" && outcome["name"] == "Finish floor Z-9"
                })
                .expect("bottom floor finish");
            assert_eq!(floor["status"], "planned", "{floor:?}");
            assert!(floor["diagnostic"].is_null(), "{floor:?}");
            assert!(plan.job.operations.iter().any(|operation| {
                operation.setup == "top"
                    && operation.kind == "flat_finish"
                    && operation.name.starts_with("Finish top face")
                    && operation.status.as_deref() == Some("planned")
            }));
            // Expected (setup, native kind) pairs of the manifold default job.
            for (setup, kind) in [
                ("top", "roughing"),
                ("top", "outside_profile"),
                ("bottom", "facing"),
                ("bottom", "roughing"),
                ("bottom", "flat_finish"),
            ] {
                assert!(plan.job.operations.iter().any(|operation| {
                    operation.setup == setup
                        && operation.kind == kind
                        && operation.status.as_deref() == Some("planned")
                }));
            }
            let bottom_roughing = plan
                .programs
                .iter()
                .find(|program| program.setup == "bottom")
                .unwrap()
                .toolpaths
                .iter()
                .find(|path| path.op.0.starts_with("bottom-roughing-"))
                .unwrap();
            assert!(bottom_roughing.spans.iter().any(|span| {
                let Span::ConstantAxis { axis, moves } = span else {
                    return false;
                };
                *axis == -Unit3::Z
                    && moves.iter().any(|movement| {
                        let point = movement.curve.end();
                        movement.kind == MoveKind::Cut
                            && point.x.abs() < 25.0
                            && point.y.abs() < 15.0
                            && (7.5..=8.0).contains(&(point.z - part.bbox.min[2]))
                    })
            }));
            let threaded: Vec<_> = plan
                .programs
                .iter()
                .flat_map(|setup| &setup.authorized_removal)
                .filter(|(id, _)| {
                    plan.job.operations.iter().any(|op| {
                        op.id == id.as_str() && chipwise_cam::spec::targets::is_thread(&op.kind)
                    })
                })
                .collect();
            assert_eq!(threaded.len(), 1);
            assert_eq!(threaded[0].1.cylinders().count(), 4);
        });
    }
}
