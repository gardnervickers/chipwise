//! Local, read-only oracle cases and replay artifacts.

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, OnceLock},
    time::Instant,
};

use axum::{
    Json, Router,
    body::Bytes,
    extract::{Path as RoutePath, Query, State},
    http::{StatusCode, Uri, header},
    response::{IntoResponse, Redirect, Response},
    routing::get,
};
use chipwise_camcheck::{
    Case, Tier,
    coupon::selectable_cases,
    lab::{self, CaseEntry, CaseIndex},
};
use futures_util::future::{BoxFuture, FutureExt, Shared};
use serde::Deserialize;

use crate::ApiError;

const CASES_PATH: &str = "/api/lab/cases";
const BUILD: &str = env!("CHIPWISE_CAM_BUILD_FINGERPRINT");
const CACHE_HEADER: &str = "x-chipwise-lab-cache";

pub(crate) fn router<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::<Arc<Lab>>::new()
        .route("/lab", get(|| async { Redirect::permanent("/lab/") }))
        .route(CASES_PATH, get(index))
        .route("/api/lab/cases/{*path}", get(case_resource))
        .with_state(Arc::new(Lab::default()))
}

// Blocking jobs finish and update the cache even when their HTTP clients leave.
// Only the first request schedules work. Concurrent requests share its result.
type Job<T> = Shared<BoxFuture<'static, Result<Arc<T>, String>>>;

struct Cached<T>(OnceLock<Job<T>>);

impl<T> Default for Cached<T> {
    fn default() -> Self {
        Self(OnceLock::new())
    }
}

impl<T: Send + Sync + 'static> Cached<T> {
    async fn get(
        &self,
        work: impl FnOnce() -> Result<T, String> + Send + 'static,
    ) -> Result<(Arc<T>, bool), ApiError> {
        let mut hit = true;
        let job = self.0.get_or_init(|| {
            hit = false;
            let blocking = tokio::task::spawn_blocking(work);
            let completion = async move {
                blocking
                    .await
                    .map_err(|error| error.to_string())?
                    .map(Arc::new)
            }
            .boxed()
            .shared();
            tokio::spawn(completion.clone());
            completion
        });
        Ok((job.clone().await.map_err(ApiError::internal)?, hit))
    }

    fn ready(&self) -> Option<&T> {
        self.0.get()?.peek()?.as_deref().ok()
    }
}

struct CaseSlot {
    case: Case,
    bundle: Cached<Bytes>,
}

struct StoredReport {
    report: Bytes,
    volume: Option<Bytes>,
    passed: bool,
    tier: Tier,
    finished: Instant,
}

type ReportKey = (String, &'static str, &'static str);
type ReportCache = BTreeMap<ReportKey, Arc<Cached<StoredReport>>>;

#[derive(Default)]
struct Lab {
    cases: Cached<Vec<Arc<CaseSlot>>>,
    reports: Mutex<ReportCache>,
}

impl Lab {
    async fn registry(&self) -> Result<Arc<Vec<Arc<CaseSlot>>>, ApiError> {
        let (cases, _) = self
            .cases
            .get(|| {
                Ok(selectable_cases()
                    .into_iter()
                    .map(|case| {
                        Arc::new(CaseSlot {
                            case,
                            bundle: Cached::default(),
                        })
                    })
                    .collect())
            })
            .await?;
        Ok(cases)
    }

    fn reports(&self) -> Result<std::sync::MutexGuard<'_, ReportCache>, ApiError> {
        self.reports.lock().map_err(ApiError::internal)
    }
}

fn report_key(id: &str, tier: Tier) -> ReportKey {
    let tier = match tier {
        Tier::Fast => "fast",
        Tier::Full => "full",
    };
    (id.into(), tier, BUILD)
}

async fn index(State(state): State<Arc<Lab>>) -> Result<Json<CaseIndex>, ApiError> {
    let registry = state.registry().await?;
    let reports = state.reports()?;
    let cases = registry
        .iter()
        .map(|slot| {
            let mut entry = CaseEntry::new(&slot.case);
            if let Some(latest) = [Tier::Fast, Tier::Full]
                .into_iter()
                .filter_map(|tier| reports.get(&report_key(&slot.case.id, tier))?.ready())
                .max_by_key(|run| run.finished)
            {
                entry.passed = Some(latest.passed);
                entry.tier = Some(latest.tier);
            }
            entry
        })
        .collect();
    Ok(Json(CaseIndex {
        schema_version: lab::VERSION,
        tier: None,
        cases,
    }))
}

#[derive(Deserialize)]
struct Options {
    #[serde(default)]
    tier: Tier,
}

enum Resource {
    Bundle,
    Report,
    Volume,
}

impl Resource {
    fn parse<'a>(uri: &Uri, decoded: &'a str) -> (&'a str, Self) {
        // Check the raw suffix so an encoded slash inside an ID stays part of
        // that ID. Axum's wildcard extractor has already decoded the path.
        let raw = uri.path().strip_prefix(CASES_PATH).unwrap_or_default();
        for (suffix, resource) in [("/report", Self::Report), ("/volume", Self::Volume)] {
            if raw.ends_with(suffix)
                && let Some(id) = decoded.strip_suffix(suffix)
            {
                return (id, resource);
            }
        }
        (decoded, Self::Bundle)
    }
}

async fn case_resource(
    State(state): State<Arc<Lab>>,
    RoutePath(decoded): RoutePath<String>,
    Query(options): Query<Options>,
    uri: Uri,
) -> Result<Response, ApiError> {
    let (id, resource) = Resource::parse(&uri, &decoded);
    let registry = state.registry().await?;
    let slot = registry
        .iter()
        .find(|slot| slot.case.id == id)
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "Unknown Lab case"))?;
    if matches!(resource, Resource::Bundle) {
        let build_slot = Arc::clone(slot);
        let (bundle, hit) = slot
            .bundle
            .get(move || {
                let bundle = lab::bundle(&build_slot.case).map_err(|error| error.to_string())?;
                json_bytes(&bundle)
            })
            .await?;
        return Ok(payload((*bundle).clone(), "application/json", hit));
    }

    let tier = options.tier;
    let cached = Arc::clone(state.reports()?.entry(report_key(id, tier)).or_default());
    let run_slot = Arc::clone(slot);
    let (cached, hit) = cached
        .get(move || {
            let (report, volume) = lab::report(&run_slot.case, tier, &lab::metrics_root())
                .map_err(|error| error.to_string())?;
            Ok(StoredReport {
                passed: report.report.passed,
                tier,
                report: json_bytes(&report)?,
                volume: volume.map(Bytes::from),
                finished: Instant::now(),
            })
        })
        .await?;

    if matches!(resource, Resource::Report) {
        Ok(payload(cached.report.clone(), "application/json", hit))
    } else {
        let volume = cached
            .volume
            .clone()
            .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "No Lab playback volume"))?;
        Ok(payload(volume, "application/octet-stream", hit))
    }
}

fn json_bytes(value: &impl serde::Serialize) -> Result<Bytes, String> {
    serde_json::to_vec(value)
        .map(Bytes::from)
        .map_err(|error| error.to_string())
}

fn payload(bytes: Bytes, content_type: &'static str, hit: bool) -> Response {
    (
        [(header::CONTENT_TYPE, content_type)],
        [(CACHE_HEADER, if hit { "hit" } else { "miss" })],
        bytes,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use axum::{
        body::{Body, to_bytes},
        http::Request,
    };
    use serde_json::Value;
    use tower::ServiceExt;

    use super::*;

    const CASE: &str = "coupon/helical-groove/ball4";
    const CASE_ENCODED: &str = "coupon%2Fhelical-groove%2Fball4";

    async fn get(app: &Router, uri: &str) -> Response {
        request(app, uri, "127.0.0.1:8737").await
    }

    async fn request(app: &Router, uri: &str, host: &str) -> Response {
        app.clone()
            .oneshot(
                Request::builder()
                    .uri(uri)
                    .header(header::HOST, host)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap()
    }

    async fn bytes(response: Response) -> Bytes {
        assert_eq!(response.status(), StatusCode::OK);
        to_bytes(response.into_body(), 32 * 1024 * 1024)
            .await
            .unwrap()
    }

    async fn json(response: Response) -> Value {
        serde_json::from_slice(&bytes(response).await).unwrap()
    }

    #[tokio::test]
    async fn lab_routes_list_detail_and_oracle_cache() {
        let app = crate::router(None).unwrap();
        assert_eq!(get(&app, "/lab/").await.status(), StatusCode::OK);
        assert_eq!(get(&app, "/lab/machine.js").await.status(), StatusCode::OK);
        assert_eq!(
            request(&app, CASES_PATH, "example.org").await.status(),
            StatusCode::FORBIDDEN
        );
        let initial = json(get(&app, CASES_PATH).await).await;
        assert_eq!(initial["schema_version"], lab::VERSION);
        let entries = initial["cases"].as_array().unwrap();
        let ids: Vec<_> = entries
            .iter()
            .map(|entry| entry["id"].as_str().unwrap())
            .collect();
        assert_eq!(
            ids,
            selectable_cases()
                .into_iter()
                .map(|case| case.id)
                .collect::<Vec<_>>()
        );
        assert!(entries.iter().all(|entry| entry["passed"].is_null()));

        let response = get(&app, &format!("{CASES_PATH}/{CASE_ENCODED}")).await;
        assert_eq!(response.headers()[CACHE_HEADER], "miss");
        let detail = json(response).await;
        assert_eq!(detail["schema_version"], lab::VERSION);
        assert_eq!(detail["case_id"], CASE);
        assert_eq!(detail["machine"]["profile"], "xyza-table");
        assert!(
            detail["machine"]["moves"]
                .as_array()
                .is_some_and(|moves| !moves.is_empty())
        );
        assert_eq!(
            detail,
            json(get(&app, &format!("{CASES_PATH}/{CASE}")).await).await
        );

        assert_eq!(
            get(&app, &format!("{CASES_PATH}/unknown/report?tier=fast"))
                .await
                .status(),
            StatusCode::NOT_FOUND
        );
        let report_uri = format!("{CASES_PATH}/{CASE_ENCODED}/report?tier=fast");
        let (first, concurrent) = tokio::join!(get(&app, &report_uri), get(&app, &report_uri));
        let mut concurrent_statuses = [
            first.headers()[CACHE_HEADER].to_str().unwrap(),
            concurrent.headers()[CACHE_HEADER].to_str().unwrap(),
        ];
        concurrent_statuses.sort_unstable();
        assert_eq!(concurrent_statuses, ["hit", "miss"]);
        let first = bytes(first).await;
        assert_eq!(bytes(concurrent).await, first);
        let second = get(&app, &report_uri).await;
        assert_eq!(second.headers()[CACHE_HEADER], "hit");
        assert_eq!(bytes(second).await, first);
        let report: Value = serde_json::from_slice(&first).unwrap();
        assert_eq!(report["schema_version"], lab::VERSION);
        assert_eq!(report["report"]["case_id"], CASE);
        assert_eq!(report["report"]["tier"], "fast");
        assert_eq!(report["report"]["passed"], true);

        let cached = json(get(&app, CASES_PATH).await).await;
        let entry = cached["cases"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["id"] == CASE)
            .unwrap();
        assert_eq!(entry["passed"], true);
        assert_eq!(entry["tier"], "fast");

        let volume = get(
            &app,
            &format!("{CASES_PATH}/{CASE_ENCODED}/volume?tier=fast"),
        )
        .await;
        assert_eq!(volume.headers()[CACHE_HEADER], "hit");
        assert_eq!(
            volume.headers()[header::CONTENT_TYPE],
            "application/octet-stream"
        );
        let voxels = report["volume"]["dims"]
            .as_array()
            .unwrap()
            .iter()
            .map(|dim| dim.as_u64().unwrap() as usize)
            .product::<usize>();
        assert_eq!(bytes(volume).await.len(), 4 * voxels);
    }
}
