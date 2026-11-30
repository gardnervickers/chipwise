//! The guided workbench ships in the native CAM executable. Interactive
//! playback uses the same stock/geometry implementation as the JSONL utility.
use crate::{ApiError, JsonInput};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, State},
    http::{StatusCode, Uri, header},
    response::{IntoResponse, Redirect, Response},
    routing::{delete, get, post},
};
use chipwise_engagement::descriptor::{CutterDescriptors, JsonSession};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::Semaphore;
use uuid::Uuid;

const SLOTS: usize = 4;
type Session = Arc<Mutex<JsonSession>>;
struct Program {
    id: String,
    session: Session,
    sectors: usize,
    touched: Instant,
}
struct Playback {
    programs: Mutex<VecDeque<Program>>,
    workers: Arc<Semaphore>,
}

pub(super) fn routes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new()
        .route("/guided", get(|| async { Redirect::temporary("/guided/") }))
        .route("/guided/", get(asset))
        .route("/guided/{*path}", get(asset))
        .route(
            "/engagement/program",
            post(register).layer(DefaultBodyLimit::max(32 << 20)),
        )
        .route("/engagement/program/{id}", delete(remove))
        .route(
            "/engagement/sample",
            post(sample).layer(DefaultBodyLimit::max(64 << 10)),
        )
        .with_state(Arc::new(Playback {
            programs: Mutex::default(),
            workers: Arc::new(Semaphore::new(SLOTS)),
        }))
}

async fn asset(uri: Uri) -> Response {
    macro_rules! assets {
        ($($file:literal),+ ; $($vendor:literal),+) => {
            match uri.path().strip_prefix("/guided/") {
                Some("") | Some("index.html") => ("index.html", &include_bytes!("../../../cam/web-fable/index.html")[..]),
                $(Some($file) => ($file,&include_bytes!(concat!("../../../cam/web-fable/", $file))[..]),)+
                $(Some(concat!("vendor/", $vendor)) => ($vendor,&include_bytes!(concat!("../../../cam/web-next/vendor/", $vendor))[..]),)+
                _ => return StatusCode::NOT_FOUND.into_response(),
            }
        }
    }
    let (path, bytes) = assets!("styles.css","js/main.js","js/api.js","js/ui.js","js/view3d.js","js/sim.js","js/engagement-playback.js","js/roughing-comparison.js","js/roughing-progress.js","js/operation-editor.js"; "three.module.min.js","GLTFLoader.js","BufferGeometryUtils.js","LICENSE");
    (
        [(
            header::CONTENT_TYPE,
            mime_guess::from_path(path)
                .first_or_octet_stream()
                .to_string(),
        )],
        bytes,
    )
        .into_response()
}

fn busy() -> ApiError {
    ApiError::new(
        StatusCode::TOO_MANY_REQUESTS,
        "Engagement programs are busy",
    )
}

async fn register(
    State(app): State<Arc<Playback>>,
    JsonInput(body): JsonInput<Value>,
) -> Result<Json<Value>, ApiError> {
    if body.get("samples").is_some() {
        return Err(ApiError::invalid(
            "Use /engagement/sample after registering the program",
        ));
    }
    let moves = body["moves"]
        .as_array()
        .ok_or_else(|| ApiError::invalid("Expected a moves array"))?;
    if moves.len() > 200_000
        || body["stock"]
            .as_array()
            .is_some_and(|boxes| boxes.len() > 4096)
    {
        return Err(ApiError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "Engagement input exceeds the stock or chord budget",
        ));
    }
    let step = body["settings"]["angularStepDeg"].as_f64().unwrap_or(2.);
    if !step.is_finite() || step <= 0. {
        return Err(ApiError::invalid("Invalid angular sampling step"));
    }
    let sectors = (90. / step).ceil() as usize;
    let permit = app
        .workers
        .clone()
        .try_acquire_owned()
        .map_err(|_| busy())?;
    let session = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let mut s = JsonSession::new(CutterDescriptors::default());
        s.handle_value(body)?;
        Ok::<_, String>(Arc::new(Mutex::new(s)))
    })
    .await
    .map_err(ApiError::internal)?
    .map_err(ApiError::invalid)?;
    let mut programs = app.programs.lock().map_err(ApiError::internal)?;
    programs.retain(|p| {
        p.touched.elapsed() < Duration::from_secs(600) || Arc::strong_count(&p.session) > 1
    });
    if programs.len() >= SLOTS {
        let index = programs
            .iter()
            .position(|p| Arc::strong_count(&p.session) == 1)
            .ok_or_else(busy)?;
        programs.remove(index);
    }
    let id = Uuid::new_v4().to_string();
    programs.push_back(Program {
        id: id.clone(),
        session,
        sectors: sectors.saturating_mul(4),
        touched: Instant::now(),
    });
    Ok(Json(json!({"id":id})))
}

#[derive(Deserialize)]
struct Query {
    id: String,
    samples: Vec<Value>,
}

async fn sample(
    State(app): State<Arc<Playback>>,
    JsonInput(q): JsonInput<Query>,
) -> Result<Json<Value>, ApiError> {
    let permit = app
        .workers
        .clone()
        .try_acquire_owned()
        .map_err(|_| busy())?;
    let session = {
        let mut programs = app.programs.lock().map_err(ApiError::internal)?;
        let index = programs
            .iter()
            .position(|p| p.id == q.id && p.touched.elapsed() < Duration::from_secs(600))
            .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "Engagement program expired"))?;
        let mut item = programs.remove(index).expect("registered program");
        let sectors = item.sectors;
        item.touched = Instant::now();
        let session = item.session.clone();
        programs.push_back(item);
        if q.samples.len() > 256
            || q.samples.len().saturating_mul(sectors) > 262_144
            || q.samples
                .iter()
                .filter(|x| x["detail"] == true)
                .count()
                .saturating_mul(sectors)
                > 65_536
        {
            return Err(ApiError::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                "Split the requested samples into smaller batches",
            ));
        }
        session
    };
    let answer = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        session
            .lock()
            .map_err(|e| e.to_string())?
            .handle_value(json!({"samples":q.samples}))
    })
    .await
    .map_err(ApiError::internal)?
    .map_err(ApiError::invalid)?;
    Ok(Json(answer))
}

async fn remove(
    State(app): State<Arc<Playback>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    app.programs
        .lock()
        .map_err(ApiError::internal)?
        .retain(|p| p.id != id);
    Ok(Json(json!({"ok":true})))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::{Body, to_bytes},
        http::Request,
    };
    use tower::ServiceExt;

    #[tokio::test]
    async fn embedded_workbench_serves_its_assets_and_live_engagement() {
        let app = crate::router(None).unwrap();
        for path in [
            "/guided/",
            "/guided/styles.css",
            "/guided/js/roughing-comparison.js",
            "/guided/js/roughing-progress.js",
            "/guided/js/operation-editor.js",
            "/guided/vendor/GLTFLoader.js",
        ] {
            let response = app
                .clone()
                .oneshot(Request::get(path).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK, "{path}");
        }
        let request = |path, data: Value| {
            Request::post(path)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(data.to_string()))
                .unwrap()
        };
        let program = json!({"stock":{"min":{"x":0,"y":0,"z":-2},"max":{"x":10,"y":10,"z":0}},
            "moves":[{"from":[0,5,-1],"to":[8,5,-1],"kind":"cut","dir":1,"tool":{"shape":"flat","radius":1,"fluteLength":4}}]});
        let r = app
            .clone()
            .oneshot(request("/engagement/program", program))
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let saved: Value =
            serde_json::from_slice(&to_bytes(r.into_body(), 4096).await.unwrap()).unwrap();
        let q = json!({"id":saved["id"],"samples":[{"index":0,"fraction":0.5}]});
        let r = app.oneshot(request("/engagement/sample", q)).await.unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let result: Value =
            serde_json::from_slice(&to_bytes(r.into_body(), 65536).await.unwrap()).unwrap();
        assert_eq!(result["results"].as_array().unwrap().len(), 1);
    }
}
