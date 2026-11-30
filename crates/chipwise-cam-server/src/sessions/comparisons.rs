//! Bounded reuse of immutable roughing comparison responses across local HTTP clients.
use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::sync::{Arc, Mutex, Weak};

use axum::body::Bytes;
use chipwise_cam::Planned;
use serde_json::Value;
use tokio::sync::OnceCell;

use crate::ApiError;

const MAX_ENTRIES: usize = 16;
const MAX_BYTES: usize = 24 * 1024 * 1024;

/// Within a job revision an operation's ordinal refers to one immutable
/// published plan. Distinct positive limits retain their exact IEEE value.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(crate) struct ComparisonKey {
    pub job: String,
    pub rev: u64,
    pub operation: usize,
    pub limit_bits: Option<u64>,
}

#[derive(Default)]
struct Entries {
    ready: VecDeque<(ComparisonKey, Bytes)>,
    size: usize,
    pending: HashMap<ComparisonKey, Weak<OnceCell<Bytes>>>,
}

impl Entries {
    fn hit(&mut self, key: &ComparisonKey) -> Option<Bytes> {
        let index = self.ready.iter().position(|(k, _)| k == key)?;
        let entry = self.ready.remove(index)?;
        let bytes = entry.1.clone();
        self.ready.push_front(entry);
        Some(bytes)
    }

    fn remember(&mut self, key: ComparisonKey, bytes: Bytes) {
        if bytes.len() > MAX_BYTES {
            return;
        }
        self.size += bytes.len();
        self.ready.push_front((key, bytes));
        while self.ready.len() > MAX_ENTRIES || self.size > MAX_BYTES {
            self.size -= self.ready.pop_back().expect("cache has entries").1.len();
        }
    }
}

#[derive(Default)]
pub(crate) struct Comparisons {
    entries: Mutex<Entries>,
    geometry: Arc<NominalGeometry>,
}

impl Comparisons {
    pub fn nominal_times(&self) -> NominalTimes {
        NominalTimes {
            geometry: self.geometry.clone(),
            ..Default::default()
        }
    }

    pub async fn get_or_compute<F, Fut>(
        &self,
        key: ComparisonKey,
        compute: F,
    ) -> Result<Bytes, ApiError>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<Bytes, ApiError>>,
    {
        let pending = {
            let mut entries = self.entries.lock().map_err(ApiError::internal)?;
            if let Some(hit) = entries.hit(&key) {
                return Ok(hit);
            }
            entries.pending.retain(|_, cell| cell.strong_count() != 0);
            if let Some(cell) = entries.pending.get(&key).and_then(Weak::upgrade) {
                cell
            } else {
                // The table owns no active work. If the HTTP requests disappear,
                // their compute/wait futures drop and the worker observes cancellation.
                let cell = Arc::new(OnceCell::new());
                entries.pending.insert(key.clone(), Arc::downgrade(&cell));
                cell
            }
        };
        let result = pending
            .get_or_try_init(|| async {
                let bytes = compute().await?;
                let mut entries = self.entries.lock().map_err(ApiError::internal)?;
                entries.remember(key, bytes.clone());
                Ok::<Bytes, ApiError>(bytes)
            })
            .await?;
        Ok(result.clone())
    }
}

/// Limit retention across all jobs. Very large motion sets and multi-setup jobs
/// can still be compared; their geometry is released after native generation.
const MAX_GEOMETRIES: usize = 8;
const MAX_RETAINED_MOTIONS: usize = 75_000;
const MAX_MOTIONS_PER_GEOMETRY: usize = 24_000;
const MAX_SETUPS_PER_GEOMETRY: usize = 4;

struct Shape {
    revision: Weak<()>,
    operation: String,
    patch: Value,
    plan: Arc<Planned>,
    motions: usize,
}

#[derive(Default)]
struct NominalGeometry(Mutex<VecDeque<Shape>>);

/// Bounds and geometry belong to the exact revision. Certificates and adjusted
/// feeds must be generated from scratch for each new limit.
#[derive(Default)]
pub(crate) struct NominalTimes {
    entries: Mutex<VecDeque<(String, Value, f64)>>,
    revision: Arc<()>,
    geometry: Arc<NominalGeometry>,
}

impl NominalTimes {
    pub fn next_revision(&self) -> Self {
        Self {
            geometry: self.geometry.clone(),
            ..Default::default()
        }
    }

    pub fn retain_geometry(&self, operation: &str, patch: &Value, plan: Arc<Planned>) {
        let motions: usize = plan.programs.iter().map(|p| p.motions.len()).sum();
        if motions == 0
            || motions > MAX_MOTIONS_PER_GEOMETRY
            || plan.job.setups.len() > MAX_SETUPS_PER_GEOMETRY
        {
            return;
        }
        let revision = Arc::downgrade(&self.revision);
        let Ok(mut shapes) = self.geometry.0.lock() else {
            return;
        };
        shapes.retain(|s| {
            s.revision.strong_count() != 0
                && !(s.revision.ptr_eq(&revision) && s.operation == operation && &s.patch == patch)
        });
        shapes.push_front(Shape {
            revision,
            operation: operation.to_owned(),
            patch: patch.clone(),
            plan,
            motions,
        });
        let mut total: usize = shapes.iter().map(|s| s.motions).sum();
        while shapes.len() > MAX_GEOMETRIES || total > MAX_RETAINED_MOTIONS {
            total -= shapes.pop_back().expect("cache has geometry").motions;
        }
    }

    pub fn geometry(&self, operation: &str, patch: &Value) -> Option<Arc<Planned>> {
        let revision = Arc::downgrade(&self.revision);
        let mut shapes = self.geometry.0.lock().ok()?;
        let i = shapes.iter().position(|s| {
            s.revision.ptr_eq(&revision) && s.operation == operation && &s.patch == patch
        })?;
        let shape = shapes.remove(i)?;
        let plan = shape.plan.clone();
        shapes.push_front(shape);
        Some(plan)
    }

    pub fn get(&self, operation: &str, patch: &Value) -> Option<f64> {
        self.entries
            .lock()
            .ok()?
            .iter()
            .find_map(|(op, params, seconds)| {
                (op == operation && params == patch).then_some(*seconds)
            })
    }

    pub fn record(&self, operation: &str, patch: &Value, seconds: f64) {
        if !seconds.is_finite() || seconds <= 0. {
            return;
        }
        let Ok(mut entries) = self.entries.lock() else {
            return;
        };
        entries.retain(|(op, params, _)| op != operation || params != patch);
        entries.push_front((operation.into(), patch.clone(), seconds));
        entries.truncate(24);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::StatusCode;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn key(rev: u64, limit: f64) -> ComparisonKey {
        ComparisonKey {
            job: "a".into(),
            rev,
            operation: 1,
            limit_bits: Some(limit.to_bits()),
        }
    }

    #[tokio::test]
    async fn shares_verified_responses_only_for_the_same_inputs() {
        let cache = Comparisons::default();
        let runs = AtomicUsize::new(0);
        let get = |key| {
            cache.get_or_compute(key, || async {
                runs.fetch_add(1, Ordering::Relaxed);
                tokio::task::yield_now().await;
                Ok(Bytes::from_static(b"verified"))
            })
        };
        let (a, b) = tokio::join!(get(key(1, 250.)), get(key(1, 250.)));
        assert_eq!(a.unwrap(), b.unwrap());
        get(key(1, 250.)).await.unwrap();
        assert_eq!(runs.load(Ordering::Relaxed), 1);
        get(key(1, 251.)).await.unwrap();
        get(key(2, 250.)).await.unwrap();
        assert_eq!(runs.load(Ordering::Relaxed), 3);

        assert!(
            cache
                .get_or_compute(key(3, 250.), || async {
                    Err(ApiError::new(StatusCode::CONFLICT, "changed"))
                })
                .await
                .is_err()
        );
        get(key(3, 250.)).await.unwrap();
        assert_eq!(runs.load(Ordering::Relaxed), 4);
    }

    #[test]
    fn nominal_estimates_require_the_exact_operation_and_geometry_patch() {
        let cache = NominalTimes::default();
        let geometry = serde_json::json!({"params":{"stepdown":2}});
        cache.record("op1", &geometry, 88.);
        assert_eq!(cache.get("op1", &geometry), Some(88.));
        assert!(cache.get("op2", &geometry).is_none());
        assert!(
            cache
                .get("op1", &serde_json::json!({"params":{"stepdown":1}}))
                .is_none()
        );
        assert!(NominalTimes::default().get("op1", &geometry).is_none());
    }

    #[test]
    fn retained_geometry_is_bounded_and_isolated_across_revisions_and_sessions() {
        let part =
            chipwise_cam::analyse_step(include_bytes!("../../../../cam/samples/bracket.step"))
                .unwrap();
        let nominal = Arc::new(
            chipwise_cam::Planner::default()
                .plan_preview(&part, chipwise_cam::Job::default())
                .unwrap(),
        );
        let global = Comparisons::default();
        let first = global.nominal_times();
        for i in 0..=MAX_GEOMETRIES {
            first.retain_geometry("rough", &serde_json::json!(i), nominal.clone());
        }
        assert!(first.geometry("rough", &serde_json::json!(0)).is_none());
        let key = serde_json::json!(MAX_GEOMETRIES);
        assert!(Arc::ptr_eq(
            &first.geometry("rough", &key).unwrap(),
            &nominal
        ));
        assert!(first.geometry("another", &key).is_none());
        assert!(first.next_revision().geometry("rough", &key).is_none());
        assert!(global.nominal_times().geometry("rough", &key).is_none());
        drop(first);
        let next = global.nominal_times();
        next.retain_geometry("rough", &key, nominal);
        assert_eq!(global.geometry.0.lock().unwrap().len(), 1);
    }

    #[test]
    fn retains_recent_results_within_global_entry_and_byte_limits() {
        let mut entries = Entries::default();
        for rev in 0..20 {
            entries.remember(key(rev, 1.), Bytes::from_static(b"one"));
        }
        assert!(entries.hit(&key(0, 1.)).is_none());
        assert!(entries.hit(&key(4, 1.)).is_some());
        let large = Bytes::from(vec![0; MAX_BYTES / 2 + 1]);
        entries.remember(key(20, 1.), large.clone());
        entries.remember(key(21, 1.), large);
        assert_eq!(entries.ready.len(), 1);
        assert!(entries.hit(&key(21, 1.)).is_some());
    }
}
