//! A deliberate measurement on a pinned setup and source.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use axum::{
    Json,
    extract::{Path, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use chipwise::replay::{
    DecodedCursor, Floor, PlannedCursor, Presence, StockAt, StockBounds, StockDomain,
    StockInspector, StockLimits, StockMetric, StockReason, StockRequest, StockStop, StockUnits,
    StockWitness,
};
use chipwise_cam::{Part, Planned};
use chipwise_geom::glam::DVec3;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use super::check_rev;
use crate::{
    ApiError, JsonInput,
    sessions::{App, JobState},
    simulation::SimulationError,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Inspection {
    rev: u64,
    state: String,
    setup: String,
    generation: u64,
    cursor: Cursor,
    query: Measure,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "source", rename_all = "camelCase", deny_unknown_fields)]
enum Cursor {
    Planned { index: usize, progress: f64 },
    DecodedEnd { program: String },
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
enum Measure {
    Point {
        point: [f64; 3],
    },
    Region {
        min: [f64; 3],
        max: [f64; 3],
    },
    Normal {
        point: [f64; 3],
        face: usize,
        triangle: usize,
        reach: f64,
    },
    Peak {
        face: usize,
        allowance: f64,
        limit: f64,
    },
}

pub(super) fn superseded() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "The stock source or check was replaced.",
    )
}

fn check_state(state: &JobState, input: &Inspection) -> Result<Arc<Planned>, ApiError> {
    check_rev(state, Some(input.rev))?;
    let run = state.verification_run();
    if Uuid::parse_str(&input.state).ok() != Some(run.id()) || !run.is_current() {
        return Err(superseded());
    }
    state.require_plan()
}

pub(super) async fn inspect(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    JsonInput(input): JsonInput<Inspection>,
) -> Result<Response, ApiError> {
    let job = app.find_job(&id).await?;
    let input = Arc::new(input);
    let (planned, part, run, cache) = {
        let state = job.lock()?;
        let planned = check_state(&state, &input)?;
        let part = state.read_part()?;
        let run = state.verification_run();
        let cache = app.simulation_cache(&job.id, state.rev, &run, &planned);
        (planned, part, run, cache)
    };

    let work = input.clone();
    let work_job = job.id.clone();
    let work_run = run.id();
    let result = app
        .run_inspection_work(&run, move |retained, canceled| {
            let job_setup = work.setup.as_str();
            let (planned_playback, decoded_replay);
            let at = match &work.cursor {
                Cursor::Planned { index, progress } => {
                    planned_playback = cache.completed_playback(job_setup).ok_or_else(|| {
                        ApiError::new(StatusCode::CONFLICT, "Setup playback expired. Reopen the job to check it again.")
                    })?;
                    // The displayed segment and its pose progress. In a gap
                    // the previous segment can remain at 1.0. Preserve that
                    // endpoint without silently including the next move.
                    planned_playback.native.stock_at(PlannedCursor::Through(*index, *progress))
                }
                Cursor::DecodedEnd { program } => {
                    decoded_replay = cache.completed(job_setup).ok_or_else(|| {
                        ApiError::new(StatusCode::CONFLICT, "The decoded program is unavailable. Reopen the job to reload verification.")
                    })?;
                    if decoded_replay.program.as_ref() != Some(program) {
                        return Err(superseded());
                    }
                    decoded_replay.stock_at(DecodedCursor::End)
                }
            }
            .map_err(|error| ApiError::invalid(SimulationError::from(error).to_string()))?;
            if at.setup() != job_setup || at.is_decoded() != matches!(work.cursor, Cursor::DecodedEnd { .. }) {
                return Err(superseded());
            }
            let inspector = retained.for_cursor(work_job, work.rev, work_run, at.key());
            let result = measure(inspector, &at, &work, &part, &planned, canceled)?;
            if canceled.load(Ordering::Relaxed) {
                return Err(superseded());
            }
            Ok(result)
        })
        .await;
    check_state(&*job.lock()?, &input)?;
    let result = result
        .map_err(ApiError::internal)?
        .ok_or_else(superseded)??;
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(json!({
            "job": id, "rev": input.rev, "state": input.state, "setup": input.setup,
            "generation": input.generation, "cursor": input.cursor, "query": input.query, "result": result,
        })),
    )
        .into_response())
}

fn measure(
    inspector: &mut StockInspector,
    at: &StockAt<'_>,
    input: &Inspection,
    part: &Part,
    planned: &Planned,
    canceled: &AtomicBool,
) -> Result<Value, ApiError> {
    let mut evaluate = |request: StockRequest<'_>, limits: StockLimits| {
        let report = inspector
            .inspect(at, request, input.generation, limits, canceled)
            .map_err(|stop| match stop {
                StockStop::Canceled => superseded(),
                StockStop::Invalid => {
                    ApiError::invalid("Invalid stock measurement coordinates or bounds.")
                }
                StockStop::Unknown(reason) => ApiError::invalid(reason_words(reason)),
            })?;
        if canceled.load(Ordering::Relaxed)
            || !report.matches(at, request, input.generation, limits)
        {
            return Err(superseded());
        }
        let result = report.result;
        let verdict = match request.metric {
            StockMetric::Peak { limit_mm, .. } => match result.interval {
                Some(bound) if bound.low > limit_mm && result.source_met != Some(false) => {
                    "aboveLimit"
                }
                Some(bound) if bound.high <= limit_mm && result.source_met != Some(false) => {
                    "withinLimit"
                }
                _ => "unknown",
            },
            StockMetric::Attached { .. } => match result.interval {
                Some(_) if result.censored => "openEnded",
                Some(_) if result.achieved => "attached",
                Some(_) => "attachmentBound",
                None if result.air.is_some() => "unattached",
                None => "unknown",
            },
            _ => match result.any {
                Presence::Material => "material",
                Presence::Clear => "clear",
                Presence::Unknown => "unknown",
            },
        };
        Ok(json!({
            "verdict": verdict,
            "presence": match result.any {
                Presence::Material => "material",
                Presence::Clear => "clear",
                Presence::Unknown => "unknown",
            },
            "reason": result.reason.map(reason_words),
            "interval": result.interval.map(|i| json!({"low": i.low, "high": i.high})),
            "units": result.units.map(|unit| match unit {
                StockUnits::Mm => "mm",
                StockUnits::Mm2 => "mm²",
                StockUnits::Mm3 => "mm³",
            }),
            "witness": result.solid.map(witness),
            "airWitness": result.air.map(witness),
            "achieved": result.achieved,
            "censored": result.censored,
            "sourceErrorMm": result.source_error_mm,
            "unresolvedAreaMm2": result.unresolved_area_mm2,
        }))
    };
    let limits = StockLimits::default();
    match input.query {
        Measure::Point { point } => evaluate(StockRequest::point(point), limits),
        Measure::Region { min, max } => evaluate(StockRequest::region(min, max), limits),
        Measure::Normal {
            point,
            face,
            triangle,
            reach,
        } => {
            if !(0.001..=100.).contains(&reach) {
                return Err(ApiError::invalid(
                    "Enter a normal reach from 0.001 to 100 mm.",
                ));
            }
            let frame = chipwise::frame::setup_frame(planned, Some(&input.setup))
                .map_err(ApiError::invalid)?;
            let mesh = FaceMesh::new(part, face, frame).map_err(ApiError::invalid)?;
            let axes =
                axes_of(mesh.triangle(triangle).map_err(ApiError::invalid)?).ok_or_else(|| {
                    ApiError::invalid("The picked triangle has no reliable outward normal.")
                })?;
            let mut result = evaluate(
                StockRequest {
                    domain: StockDomain {
                        origin: point,
                        axes: axes.map(|v| v.to_array()),
                        local: StockBounds {
                            min: [0.; 3],
                            max: [0., 0., reach],
                        },
                    },
                    metric: StockMetric::Attached { width: 0.001 },
                    source_precision_mm: None,
                },
                limits,
            )?;
            result["normal"] = json!(axes[2].to_array());
            Ok(result)
        }
        Measure::Peak {
            face,
            allowance,
            limit,
        } => {
            if ![allowance, limit]
                .into_iter()
                .all(|mm| mm.is_finite() && mm >= 0.)
            {
                return Err(ApiError::invalid(
                    "Enter a nonnegative allowance and peak limit in mm.",
                ));
            }
            let frame = chipwise::frame::setup_frame(planned, Some(&input.setup))
                .map_err(ApiError::invalid)?;
            let patch = match FaceMesh::new(part, face, frame).and_then(|mesh| mesh.patch(canceled))
            {
                Ok(patch) => patch,
                Err(reason) => return Ok(json!({"unsupported": reason})),
            };
            let trim_bytes = patch.triangles.capacity() * std::mem::size_of::<[[f64; 3]; 3]>();
            let Some(bytes) = limits.bytes.checked_sub(trim_bytes) else {
                return Ok(
                    json!({"unsupported":"This face exceeds the whole-face trim memory budget."}),
                );
            };
            let limits = StockLimits { bytes, ..limits };
            let mut result = evaluate(
                StockRequest {
                    domain: patch.domain,
                    metric: StockMetric::Peak {
                        floor: Floor::Triangles(&patch.triangles),
                        allowance_mm: allowance,
                        error_mm: 0.,
                        limit_mm: limit,
                    },
                    source_precision_mm: None,
                },
                limits,
            )?;
            result["normal"] = json!(patch.domain.axes[2]);
            result["meshDeflectionMm"] = part.mesh["deflection_mm"].clone();
            Ok(result)
        }
    }
}

fn witness(witness: StockWitness) -> Value {
    json!({"min": witness.source.min, "max": witness.source.max, "local": witness.local})
}

fn reason_words(reason: StockReason) -> &'static str {
    match reason {
        StockReason::History => "Complete stock history is unavailable for this setup and source.",
        StockReason::Unsupported => "The starting stock or preceding motion could not be bounded.",
        StockReason::Boundary => {
            "The check could not separate this location from a stock boundary."
        }
        StockReason::Contact => {
            "Possible non-cutting tool contact leaves the remaining stock uncertain."
        }
        StockReason::Numeric => "Roundoff prevents a definite result for this location.",
        StockReason::Precision => {
            "The source or boundary could not be bounded at the requested precision."
        }
        StockReason::Work => "The check reached its work limit.",
        StockReason::Memory => "The check reached its memory limit.",
    }
}

struct FaceMesh<'a> {
    part: &'a Part,
    face: usize,
    frame: chipwise::frame::Frame,
    range: std::ops::Range<usize>,
}

struct Patch {
    domain: StockDomain,
    triangles: Vec<[[f64; 3]; 3]>,
}

impl<'a> FaceMesh<'a> {
    fn new(
        part: &'a Part,
        face: usize,
        frame: chipwise::frame::Frame,
    ) -> Result<Self, &'static str> {
        let [start, count] = serde_json::from_value(part.mesh["faces"][face].clone())
            .map_err(|_| "This face has no imported trim.")?;
        let end =
            usize::checked_add(start, count).ok_or("This face has an invalid imported trim.")?;
        if count == 0 {
            return Err("This face has no triangles in the imported trim.");
        }
        Ok(Self {
            part,
            face,
            frame,
            range: start..end,
        })
    }

    fn triangle(&self, index: usize) -> Result<[DVec3; 3], &'static str> {
        const INVALID: &str = "This face has an invalid imported triangle.";
        if !self.range.contains(&index) {
            return Err("The picked triangle is outside this face.");
        }
        let base = index.checked_mul(3).ok_or(INVALID)?;
        let indices = self.part.mesh["indices"].as_array().ok_or(INVALID)?;
        let positions = self.part.mesh["positions"].as_array().ok_or(INVALID)?;
        let vertex = |i: usize| {
            let start = indices.get(base.checked_add(i)?)?.as_u64()?;
            let start = usize::try_from(start).ok()?.checked_mul(3)?;
            let point =
                chipwise::mesh::position(positions.get(start..start.checked_add(3)?)?).ok()?;
            let work = DVec3::from_array(self.frame.work(point));
            work.is_finite().then_some(work)
        };
        Ok([
            vertex(0).ok_or(INVALID)?,
            vertex(1).ok_or(INVALID)?,
            vertex(2).ok_or(INVALID)?,
        ])
    }

    fn patch(&self, canceled: &AtomicBool) -> Result<Patch, &'static str> {
        let face = &self.part.analysis["faces"][self.face];
        let planar = face["id"].as_u64() == Some(self.face as u64) && face["kind"] == "plane";
        if !planar {
            return Err(
                "Choose a flat face. Curved or overhanging faces are outside this height check.",
            );
        }
        if self.range.len() > 32_768 {
            return Err("This face exceeds the whole-face trim budget.");
        }
        let first = self.triangle(self.range.start)?;
        let axes = axes_of(first).ok_or("The imported trim has a degenerate first triangle.")?;
        let origin = first[0];
        let mut triangles = Vec::new();
        triangles
            .try_reserve_exact(self.range.len())
            .map_err(|_| "There is not enough memory to copy this face trim.")?;
        let mut min = DVec3::splat(f64::INFINITY);
        let mut max = DVec3::splat(f64::NEG_INFINITY);
        for index in self.range.clone() {
            if canceled.load(Ordering::Relaxed) {
                return Err("Check canceled.");
            }
            let trim = self.triangle(index)?;
            if axes_of(trim).is_none_or(|orientation| orientation[2].dot(axes[2]) < 0.999_999) {
                return Err(
                    "The imported trim folds, degenerates or changes orientation across this face.",
                );
            }
            triangles.push(trim.map(|vertex| {
                let vertex = vertex - origin;
                let local = DVec3::from_array(axes.map(|axis| axis.dot(vertex)));
                min = min.min(local);
                max = max.max(local);
                local.to_array()
            }));
        }
        Ok(Patch {
            domain: StockDomain {
                origin: origin.to_array(),
                axes: axes.map(|axis| axis.to_array()),
                local: StockBounds {
                    min: min.to_array(),
                    max: max.to_array(),
                },
            },
            triangles,
        })
    }
}

fn axes_of([a, b, c]: [DVec3; 3]) -> Option<[DVec3; 3]> {
    let u = (b - a).try_normalize()?;
    let n = u.cross(c - a).try_normalize()?;
    Some([u, n.cross(u), n])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_face_keeps_hole_and_outward_direction_in_the_setup_frame() {
        let part = Part {
            model: None,
            sha256: String::new(),
            bbox: chipwise_cam::Bounds {
                min: [0.; 3],
                max: [4., 4., 0.],
            },
            analysis: json!({"faces":[{"id":0, "kind":"plane"},{"id":1, "kind":"cylinder"}]}),
            mesh: json!({
                "positions": [0.,0.,0., 4.,0.,0., 4.,4.,0., 0.,4.,0.,
                              1.,1.,0., 3.,1.,0., 3.,3.,0., 1.,3.,0.],
                "indices": [0,1,5, 0,5,4, 1,2,6, 1,6,5, 2,3,7, 2,7,6, 3,0,4, 3,4,7, 0,1,5],
                "faces": [[0,8],[8,1]],
            }),
        };
        let frame = chipwise::frame::Frame {
            origin: [1., 2., 3.],
            rows: [[0., 0., -1.], [0., 1., 0.], [1., 0., 0.]],
        };
        let mesh = FaceMesh::new(&part, 0, frame).unwrap();
        let cancel = AtomicBool::default();
        let patch = mesh.patch(&cancel).unwrap();
        assert_eq!(patch.triangles.len(), 8);
        assert_eq!(patch.domain.axes[2], [-1., 0., 0.]);
        let cross = |a: [f64; 3], b: [f64; 3], q: [f64; 2]| {
            (b[0] - a[0]) * (q[1] - a[1]) - (b[1] - a[1]) * (q[0] - a[0])
        };
        let covers = |q| {
            patch.triangles.iter().any(|&[a, b, c]| {
                [cross(a, b, q), cross(b, c, q), cross(c, a, q)]
                    .iter()
                    .all(|&d| d >= 0.)
            })
        };
        assert!(!covers([2., 2.]), "the middle of the hole was filled");
        assert!(covers([0.5, 2.]));
        assert!(covers([4., 2.]), "the outer trim edge is included");
        assert!(
            mesh.triangle(8).is_err(),
            "neighboring faces cannot set the normal"
        );
        let curved = FaceMesh::new(&part, 1, frame).unwrap();
        assert!(matches!(curved.patch(&cancel), Err(reason) if reason.contains("flat face")));
    }
}
