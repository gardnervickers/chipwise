use super::*;
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode, header},
};
use sha2::{Digest, Sha256};
use std::time::{Duration, Instant};
use tokio::sync::broadcast::error::TryRecvError;
use tower::ServiceExt;

const SAMPLES: &[(&str, &[u8])] = &[
    (
        "bracket",
        include_bytes!("../../../../cam/samples/bracket.step"),
    ),
    (
        "manifold",
        include_bytes!("../../../../cam/samples/manifold.step"),
    ),
    ("mold", include_bytes!("../../../../cam/samples/mold.step")),
];

type Gap<'a> = (&'a str, &'a str, &'a str, &'a str, bool, &'a str);
type GapCases = &'static [(&'static str, &'static str, &'static str, &'static str)];

// Each cause lists the exact sample, setup, kinds and picks that refuse.
// A + after a pick denotes the same-diameter suggestion for that pick.
const KNOWN_GAPS: &[(&str, GapCases)] = &[
    ("(Link): (Linking) — Cannot certify in-process stock. Check the stock model and tool assembly. Incoming stock at the job tolerance exceeds the planning boundary budget of 2000000 triangles", &[
        ("bracket", "top", "swarf", "fillets:1 fillets:13 fillets:5 holes:20 step_levels:25 step_levels:27"),
        ("manifold", "top", "swarf", "bosses:53"),
    ]),
    ("(Link): (Linking) — No admissible entry, lead-in or link reaches this piece. Check the stock opening, change the entry styles or increase clearance.", &[
        ("bracket", "top", "restRough", "edge-5 risers:26 through_steps:25.26"),
        ("mold", "top", "pencil rest restRough", "freeform_surfaces:26"),
    ]),
    ("(Link): (Linking) — No admissible entry, lead-in or link reaches this piece. Check the stock opening, change the entry styles or increase clearance. Incoming stock stands 1.5 mm above the tool tip at this entry point.", &[
        ("bracket", "top", "rest", "risers:26 through_steps:25.26"),
    ]),
    ("(Link): The cutter cannot reach a finishing pass with a clear approach or withdrawal. Rough an entry opening before finishing and check clearance around the cutter and holder. Change the pass angle to approach from an open edge, or raise Floor Z.", &[
        ("bracket", "top", "parallel", "through_steps:27.28"),
    ]),
    ("(Link): The cutter cannot reach a finishing pass with a clear approach or withdrawal. Rough an entry opening before finishing and check clearance around the cutter and holder. Raise Floor Z or select a region with a clear approach.", &[
        ("mold", "top", "scallop", "fillets:20 fillets:6 step_levels:13 step_levels:4"),
    ]),
    ("(Link): The cutter cannot reach a finishing pass with a clear approach or withdrawal. Rough an entry opening before finishing and check clearance around the cutter and holder. Raise Floor Z to finish a shallower band.", &[
        ("bracket", "top", "waterline", "fillets:14"),
        ("mold", "top", "waterline", "freeform_surfaces:26"),
    ]),
    ("(Link): The remaining stock is too large to check at this job finish tolerance. Use stock closer to the finished size, or increase the job finish tolerance if the drawing allows it.", &[
        ("bracket", "top", "waterline", "chamfers:2 chamfers:23 chamfers:24 chamfers:29 chamfers:7 chamfers:9 edge-5 face-11
            fillets:13 holes:20 pockets:30.31.32.33.34 risers:26 through_steps:25.26
            through_steps:27.28"),
        ("bracket", "top", "scallop", "chamfers:2 chamfers:23 chamfers:24 chamfers:29 chamfers:7 chamfers:9 edge-5 face-11
            risers:26 through_steps:25.26"),
        ("bracket", "top", "parallel", "chamfers:2 chamfers:23 chamfers:7 chamfers:9 edge-5 face-11 risers:26 through_steps:25.26"),
        ("manifold", "bottom", "waterline", "blends:34 blends:35 blends:38 blends:39 edge-2 face-5
            section_recesses:33.34.35.36.37.38.39.40"),
        ("manifold", "bottom", "parallel", "edge-2 face-5"),
        ("manifold", "top", "waterline", "blends:23 blends:24 blends:27 blends:28 edge-0 face-1
            section_recesses:22.23.24.25.26.27.28.29"),
        ("manifold", "top", "parallel scallop", "edge-0 face-1"),
    ]),
    ("(Linking): Could not certify incoming stock clearance. Incoming stock at the job tolerance exceeds the planning boundary budget of 2000000 triangles", &[
        ("bracket", "top", "bore drill drilling peck", "holes:16.35 holes:16.35+ holes:17.36 holes:17.36+"),
        ("bracket", "top", "threadMill", "holes:40 holes:40+ holes:41 holes:41+ holes:42 holes:42+"),
        ("manifold", "bottom", "bore drill peck", "holes:30 holes:30+ holes:31 holes:31+ holes:32 holes:32+ holes:41 holes:41+"),
        ("manifold", "top", "bore threadMill", "holes:12 holes:12+ holes:13 holes:13+ holes:7 holes:7+ holes:9 holes:9+"),
        ("manifold", "top", "drill drilling peck", "holes:55"),
    ]),
    ("(Linking): The hole's plunge or withdrawal cannot clear the retained part, fixture or non-cutting assembly. Check the hole axis, cutter diameter and reach.", &[
        ("bracket", "top", "drill drilling peck", "holes:18 holes:18+"),
    ]),
    ("(Pattern): Drill a pilot to the required diameter and depth before threading.", &[
        ("bracket", "top", "threadMill", "holes:16.35 holes:16.35+ holes:17.36 holes:17.36+"),
    ]),
    ("(Plan): (Admissibility) — The interpolated tool direction is outside the machine's reachable set (nearest axis is 0.139626 rad away).", &[
        ("mold", "top", "swarf", "step_levels:13 step_levels:4"),
    ]),
    ("(Plan): (Admissibility) — The interpolated tool direction is outside the machine's reachable set (nearest axis is 0.785398 rad away).", &[
        ("bracket", "top", "swarf", "chamfers:2 chamfers:23 chamfers:24 chamfers:29 chamfers:7"),
    ]),
    ("(Plan): (Admissibility) — The interpolated tool direction is outside the machine's reachable set (nearest axis is 0.785426 rad away).", &[
        ("bracket", "top", "swarf", "chamfers:9"),
    ]),
    ("(Plan): (AxisPolicy) — A cutting guide needs a valid tangent from distinct points.", &[
        ("bracket", "top", "scallop", "through_steps:27.28"),
        ("manifold", "bottom", "scallop", "edge-2 face-5"),
    ]),
    ("(Plan): (Clearance) — A cutting chord could not be certified clear.", &[
        ("mold", "top", "swarf", "step_levels:10"),
    ]),
    ("(Plan): (Clearance) — The cutting edge cannot be certified clear of the part and its allowance.", &[
        ("bracket", "top", "swarf", "holes:16.35 holes:16.35+ holes:17.36 holes:17.36+ holes:18 holes:18+ holes:19 holes:19+
            holes:40 holes:40+ holes:41 holes:41+ holes:42 holes:42+ pockets:30.31.32.33.34
            pockets:4.8 step_levels:22"),
        ("manifold", "bottom", "swarf", "blends:34 blends:35 blends:38 blends:39 bosses:53 holes:30 holes:30+ holes:31 holes:31+
            holes:32 holes:32+ holes:41 holes:41+ holes:55 holes:7 holes:9 pockets:33.36.37.40
            section_recesses:33.34.35.36.37.38.39.40 step_levels:33"),
        ("manifold", "top", "swarf", "blends:23 blends:24 blends:27 blends:28 fillets:15 fillets:16 fillets:19 fillets:20
            holes:12 holes:12+ holes:13 holes:13+ holes:55 holes:7 holes:7+ holes:9 holes:9+
            pockets:22.25.26.29 section_recesses:22.23.24.25.26.27.28.29 step_levels:14 step_levels:21
            step_levels:22.40 step_levels:29"),
    ]),
    ("(Plan): (Clearance) — The tool assembly cannot clear target.", &[
        ("bracket", "top", "waterline", "fillets:1 fillets:5"),
        ("manifold", "bottom", "swarf", "blends:23 blends:24 blends:27 blends:28 fillets:15 fillets:16 fillets:19 fillets:20
            holes:12 holes:13 pockets:22.25.26.29 section_recesses:22.23.24.25.26.27.28.29
            step_levels:14 step_levels:21 step_levels:22.40 step_levels:29"),
        ("manifold", "top", "swarf", "blends:34 blends:35 blends:38 blends:39 holes:30 holes:31 holes:32 holes:41
            pockets:33.36.37.40 section_recesses:33.34.35.36.37.38.39.40 step_levels:33"),
        ("manifold", "top", "waterline", "fillets:15 fillets:16 fillets:19 fillets:20"),
    ]),
    ("(Plan): (Pattern) — Could not construct the target face silhouette. invalid planar topology: boundaries intersect, overlap or backtrack", &[
        ("bracket", "top", "parallel pencil rest restRough scallop waterline", "holes:16.35 holes:16.35+ holes:17.36 holes:17.36+ holes:18 holes:18+ holes:19 holes:19+
            holes:40 holes:40+ holes:41 holes:41+ holes:42 holes:42+"),
        ("manifold", "bottom", "parallel pencil rest restRough scallop waterline", "bosses:53 holes:12 holes:13 holes:30 holes:30+ holes:31 holes:31+ holes:32 holes:32+
            holes:41 holes:41+ holes:55 holes:7 holes:9"),
        ("manifold", "top", "parallel pencil rest restRough scallop waterline", "bosses:53 holes:12 holes:12+ holes:13 holes:13+ holes:30 holes:31 holes:32 holes:41
            holes:55 holes:7 holes:7+ holes:9 holes:9+"),
    ]),
    ("(Plan): (Pattern) — No continuous cutting motion remains in the selected region.", &[
        ("bracket", "top", "parallel", "chamfers:24 chamfers:29 fillets:1 fillets:13 fillets:14 fillets:5 holes:20
            pockets:30.31.32.33.34"),
        ("bracket", "top", "rest", "edge-5"),
        ("bracket", "top", "pencil", "edge-5 risers:26 through_steps:25.26"),
        ("manifold", "bottom", "parallel", "blends:23 blends:24 blends:27 blends:28 blends:34 blends:35 blends:38 blends:39 fillets:15
            fillets:16 fillets:19 fillets:20 section_recesses:22.23.24.25.26.27.28.29
            section_recesses:33.34.35.36.37.38.39.40"),
        ("manifold", "bottom", "waterline", "blends:23 blends:24 blends:27 blends:28 fillets:15 fillets:16 fillets:19 fillets:20
            section_recesses:22.23.24.25.26.27.28.29"),
        ("manifold", "top", "parallel", "blends:23 blends:24 blends:27 blends:28 blends:34 blends:35 blends:38 blends:39 fillets:15
            fillets:16 fillets:19 fillets:20 section_recesses:22.23.24.25.26.27.28.29
            section_recesses:33.34.35.36.37.38.39.40"),
        ("manifold", "top", "waterline", "blends:34 blends:35 blends:38 blends:39 section_recesses:33.34.35.36.37.38.39.40"),
        ("mold", "top", "parallel", "fillets:20 fillets:21 fillets:6 fillets:7 freeform_surfaces:26 step_levels:13
            step_levels:4"),
        ("mold", "top", "pencil rest restRough", "risers:23"),
    ]),
    ("(Plan): (Pattern) — No incoming material remains above the roughing floor and bottom allowance.", &[
        ("mold", "top", "adaptive pocket rough3d", "face-3"),
    ]),
    ("(Plan): (Pattern) — Reading the roughing stock: Incoming stock at the job tolerance exceeds the planning boundary budget of 2000000 triangles", &[
        ("bracket", "top", "adaptive pocket rough3d", "face-11 pockets:30.31.32.33.34 pockets:4.8"),
        ("manifold", "bottom", "adaptive pocket rough3d", "face-5 pockets:33.36.37.40"),
        ("manifold", "top", "adaptive pocket rough3d", "face-1 pockets:22.25.26.29"),
    ]),
    ("(Plan): (Pattern) — Scallop guides reach only 0.0% of the selected surface. Check the face boundaries and seam connectivity, or use a parallel finish for this region.", &[
        ("manifold", "bottom", "scallop", "blends:23 blends:24 blends:27 blends:28 fillets:15 fillets:16 fillets:19 fillets:20"),
        ("manifold", "top", "scallop", "blends:23 blends:24 blends:27 blends:28 fillets:15 fillets:16 fillets:19 fillets:20"),
    ]),
    ("(Plan): (Pattern) — Scallop guides reach only 2.0% of the selected surface. Check the face boundaries and seam connectivity, or use a parallel finish for this region.", &[
        ("manifold", "bottom", "scallop", "blends:34 blends:35 blends:38 blends:39"),
        ("manifold", "top", "scallop", "blends:34 blends:35 blends:38 blends:39"),
    ]),
    ("(Plan): (Pattern) — Scallop guides reach only 64.6% of the selected surface. Check the face boundaries and seam connectivity, or use a parallel finish for this region.", &[
        ("bracket", "top", "scallop", "fillets:1"),
    ]),
    ("(Plan): (Pattern) — Scallop guides reach only 65.3% of the selected surface. Check the face boundaries and seam connectivity, or use a parallel finish for this region.", &[
        ("bracket", "top", "scallop", "fillets:13 fillets:14"),
    ]),
    ("(Plan): (Pattern) — Scallop guides reach only 66.7% of the selected surface. Check the face boundaries and seam connectivity, or use a parallel finish for this region.", &[
        ("bracket", "top", "scallop", "fillets:5"),
    ]),
    ("(Plan): (Pattern) — Scallop guides reach only 76.7% of the selected surface. Check the face boundaries and seam connectivity, or use a parallel finish for this region. The import has 18 exposed edges that may be unresolved seams.", &[
        ("mold", "top", "scallop", "freeform_surfaces:26"),
    ]),
    ("(Plan): (Pattern) — Scallop guides reach only 79.1% of the selected surface. Check the face boundaries and seam connectivity, or use a parallel finish for this region.", &[
        ("bracket", "top", "scallop", "holes:20"),
    ]),
    ("(Plan): (Pattern) — Scallop guides reach only 88.7% of the selected surface. Check the face boundaries and seam connectivity, or use a parallel finish for this region.", &[
        ("manifold", "bottom", "scallop", "section_recesses:22.23.24.25.26.27.28.29"),
        ("manifold", "top", "scallop", "section_recesses:22.23.24.25.26.27.28.29"),
    ]),
    ("(Plan): (Pattern) — Scallop guides reach only 89.5% of the selected surface. Check the face boundaries and seam connectivity, or use a parallel finish for this region.", &[
        ("bracket", "top", "scallop", "pockets:30.31.32.33.34"),
    ]),
    ("(Plan): (Pattern) — Scallop guides reach only 90.3% of the selected surface. Check the face boundaries and seam connectivity, or use a parallel finish for this region.", &[
        ("manifold", "bottom", "scallop", "section_recesses:33.34.35.36.37.38.39.40"),
        ("manifold", "top", "scallop", "section_recesses:33.34.35.36.37.38.39.40"),
    ]),
    ("(Plan): (Pattern) — Scallop guides reach only 92.9% of the selected surface. Check the face boundaries and seam connectivity, or use a parallel finish for this region.", &[
        ("mold", "top", "scallop", "fillets:21"),
    ]),
    ("(Plan): (Pattern) — Scallop guides reach only 93.0% of the selected surface. Check the face boundaries and seam connectivity, or use a parallel finish for this region.", &[
        ("mold", "top", "scallop", "fillets:7"),
    ]),
    ("(Plan): (Pattern) — Swarf face 11: the spindle direction is normal to the plane.", &[
        ("bracket", "top", "swarf", "face-11"),
    ]),
    ("(Plan): (Pattern) — Swarf face 1: the spindle direction is normal to the plane.", &[
        ("manifold", "top", "swarf", "edge-0 face-1"),
    ]),
    ("(Plan): (Pattern) — Swarf face 20: the spindle direction is perpendicular to the analytic axis.", &[
        ("mold", "top", "swarf", "fillets:20"),
    ]),
    ("(Plan): (Pattern) — Swarf face 21: the spindle direction is perpendicular to the analytic axis.", &[
        ("mold", "top", "swarf", "fillets:21"),
    ]),
    ("(Plan): (Pattern) — Swarf face 23: the spindle direction is normal to the plane.", &[
        ("mold", "top", "swarf", "risers:23"),
    ]),
    ("(Plan): (Pattern) — Swarf face 26: cannot identify a lower and upper trim from this spindle direction; supply paired guides.", &[
        ("mold", "top", "swarf", "freeform_surfaces:26"),
    ]),
    ("(Plan): (Pattern) — Swarf face 26: the spindle direction is normal to the plane.", &[
        ("bracket", "top", "swarf", "risers:26 through_steps:25.26"),
    ]),
    ("(Plan): (Pattern) — Swarf face 28: the spindle direction is normal to the plane.", &[
        ("bracket", "top", "swarf", "through_steps:27.28"),
    ]),
    ("(Plan): (Pattern) — Swarf face 3: the spindle direction is normal to the plane.", &[
        ("mold", "top", "swarf", "edge-10 face-3"),
    ]),
    ("(Plan): (Pattern) — Swarf face 5: the spindle direction is normal to the plane.", &[
        ("manifold", "bottom", "swarf", "edge-2 face-5"),
    ]),
    ("(Plan): (Pattern) — Swarf face 6: the spindle direction is normal to the plane.", &[
        ("bracket", "top", "swarf", "edge-5"),
    ]),
    ("(Plan): (Pattern) — Swarf face 6: the spindle direction is perpendicular to the analytic axis.", &[
        ("mold", "top", "swarf", "fillets:6"),
    ]),
    ("(Plan): (Pattern) — Swarf face 7: the spindle direction is perpendicular to the analytic axis.", &[
        ("mold", "top", "swarf", "fillets:7"),
    ]),
    ("(Plan): (Pattern) — The machining region is empty after projecting the selected target faces.", &[
        ("bracket", "top", "pencil rest restRough", "pockets:4.8 step_levels:22 step_levels:25 step_levels:27"),
        ("manifold", "bottom", "pencil rest restRough", "pockets:22.25.26.29 pockets:33.36.37.40 step_levels:14 step_levels:21 step_levels:22.40
            step_levels:29 step_levels:33"),
        ("manifold", "top", "pencil rest restRough", "pockets:22.25.26.29 pockets:33.36.37.40 step_levels:14 step_levels:21 step_levels:22.40
            step_levels:29 step_levels:33"),
        ("mold", "top", "pencil rest restRough", "step_levels:10"),
    ]),
    ("No compatible tool in the effective catalog for drilling", &[
        ("bracket", "top", "drilling", "holes:20"),
    ]),
    ("No compatible tool in the effective catalog for holes", &[
        ("bracket", "top", "bore", "holes:40 holes:40+ holes:41 holes:41+ holes:42 holes:42+"),
        ("manifold", "top", "bore", "holes:55"),
    ]),
    ("No compatible tool in the effective catalog for reaming", &[
        ("bracket", "top", "reaming", "holes:16.35 holes:16.35+ holes:17.36 holes:17.36+ holes:18 holes:18+ holes:19 holes:19+
            holes:20 holes:40 holes:40+ holes:41 holes:41+ holes:42 holes:42+"),
        ("manifold", "bottom", "reaming", "holes:30 holes:30+ holes:31 holes:31+ holes:32 holes:32+ holes:41 holes:41+"),
        ("manifold", "top", "reaming", "holes:12 holes:12+ holes:13 holes:13+ holes:55 holes:7 holes:7+ holes:9 holes:9+"),
    ]),
    ("No compatible tool in the effective catalog for tap", &[
        ("bracket", "top", "tap", "holes:16.35 holes:16.35+ holes:17.36 holes:17.36+"),
    ]),
    ("No compatible tool in the effective catalog for thread", &[
        ("bracket", "top", "threadMill", "holes:18 holes:18+ holes:19 holes:19+"),
        ("manifold", "bottom", "threadMill", "holes:30 holes:30+ holes:31 holes:31+ holes:32 holes:32+ holes:41 holes:41+"),
        ("manifold", "top", "threadMill", "holes:55"),
    ]),
    ("Rigid tapping requires a machine with spindle synchronization enabled.", &[
        ("bracket", "top", "tap", "holes:18 holes:18+ holes:19 holes:19+ holes:40 holes:40+ holes:41 holes:41+ holes:42
            holes:42+"),
        ("manifold", "bottom", "tap", "holes:30 holes:30+ holes:31 holes:31+ holes:32 holes:32+ holes:41 holes:41+"),
        ("manifold", "top", "tap", "holes:12 holes:12+ holes:13 holes:13+ holes:55 holes:7 holes:7+ holes:9 holes:9+"),
    ]),
];

fn known_gaps() -> Vec<Gap<'static>> {
    let mut gaps = Vec::new();
    for &(reason, cases) in KNOWN_GAPS {
        for &(sample, setup, kinds, picks) in cases {
            for kind in kinds.split_whitespace() {
                for pick in picks.split_whitespace() {
                    let single = pick.strip_suffix('+');
                    gaps.push((
                        sample,
                        setup,
                        single.unwrap_or(pick),
                        kind,
                        single.is_some(),
                        reason,
                    ));
                }
            }
        }
    }
    assert_eq!(
        gaps.iter().collect::<BTreeSet<_>>().len(),
        gaps.len(),
        "duplicate known gap",
    );
    gaps
}

// Compare the planner's cause without generated operation IDs or hit coordinates.
fn refusal_reason(reason: &str, id: &str) -> String {
    let (reason, _) = reason
        .split_once(" Check near setup ")
        .unwrap_or((reason, ""));
    let mut reason = reason
        .replace(&format!("{id}: "), "")
        .replace(&format!("{id} "), "");
    while let Some(start) = reason.find(" at [") {
        let Some((location, _)) = reason[start..].split_once("] mm") else {
            break;
        };
        reason.replace_range(start..start + location.len() + "] mm".len(), "");
    }
    reason
}

async fn request(
    router: &Router,
    method: Method,
    path: &str,
    body: Value,
    rev: Option<u64>,
    expected: StatusCode,
) -> Value {
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(rev) = rev {
        builder = builder.header(header::IF_MATCH, format!("\"{rev}\""));
    }
    let response = router
        .clone()
        .oneshot(builder.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 2 * 1024 * 1024)
        .await
        .unwrap();
    assert_eq!(
        status,
        expected,
        "{path}: {}",
        String::from_utf8_lossy(&bytes)
    );
    serde_json::from_slice(&bytes).unwrap()
}

struct Added {
    id: String,
    setup: String,
    pick: String,
    kind: String,
    group: bool,
}

#[tokio::test]
#[ignore = "plans the full suggestion batch for three STEP samples"]
async fn suggestion_acceptance_matrix() {
    let app = App::open(None, None, Some("off".into())).unwrap();
    let router = super::super::router_for(app.clone());
    let mut new_gaps = Vec::new();
    let known_gaps = known_gaps();
    let mut stale_gaps = (0..known_gaps.len()).collect::<BTreeSet<_>>();
    let mut batches = Vec::new();

    for &(sample, step) in SAMPLES {
        let mut draft = Draft::new(
            &format!("{sample}.step"),
            &format!("{:x}", Sha256::digest(step)),
        );
        // This checks target acceptance, with hundreds of operations sharing
        // one stock replay per sample. Use a coarser CAM tolerance for the fixture.
        draft.settings["simulation"]["tolerance"] = json!(0.25);
        let job = app.reopen(draft, Some(step.to_vec())).unwrap();
        let (history, mut events) = job.subscribe().unwrap();
        let ready = |event: &Value| event["type"] == "rev" && event["state"] == "ready";
        if !history.iter().any(ready) {
            tokio::time::timeout(Duration::from_secs(120), async {
                while !ready(&events.recv().await.unwrap()) {}
            })
            .await
            .unwrap_or_else(|_| panic!("{sample} initial plan timed out"));
        }
        let verification = job.lock().unwrap().verification_run();
        tokio::time::timeout(Duration::from_secs(120), verification.wait_for_report())
            .await
            .unwrap_or_else(|_| panic!("{sample} initial verification timed out"));

        let (part, prior, mut batch, rev) = {
            let mut state = job.lock().unwrap();
            let draft = state.draft.clone();
            // Give both stacks an entry so the read-only checks detect clearing either.
            state
                .undo
                .push_back(("undo sentinel".into(), draft.clone()));
            state
                .redo
                .push_back(("redo sentinel".into(), draft.clone()));
            (
                state.part.clone().unwrap(),
                state.require_plan().unwrap(),
                draft,
                state.rev,
            )
        };
        let current_state = || {
            let state = job.lock().unwrap();
            json!({"rev":state.rev,"draft":state.draft,"undo":state.undo,"redo":state.redo})
        };
        let before = current_state();
        let (_, mut events) = job.subscribe().unwrap();
        let route = format!("/api/jobs/{}", job.id);
        let suggest_route = format!("{route}/targets/ops");
        let mut added = Vec::new();
        let mut requests = Vec::new();
        let mut pick_count = 0;
        let mut saw_bracket_pocket = false;
        let mut saw_bracket_hole_group = false;
        for setup in &prior.job.setups {
            let features = request(
                &router,
                Method::GET,
                &format!("{route}/features?setup={}", setup.id),
                Value::Null,
                None,
                StatusCode::OK,
            )
            .await;
            let features = features.as_array().unwrap();
            let tagged = |kind, tag| {
                features
                    .iter()
                    .find(|row| {
                        row["kind"] == kind
                            && row["tags"].as_array().unwrap().iter().any(|t| t == tag)
                    })
                    .unwrap_or_else(|| panic!("{sample}/{} is missing a {tag} {kind}", setup.id))
            };
            let picks = features
                .iter()
                .filter(|row| row["kind"] != "face" && row["kind"] != "edge")
                .map(|row| (row, "features"))
                .chain([
                    (tagged("face", "top"), "faces"),
                    (tagged("edge", "outer"), "edges"),
                ]);
            for (row, field) in picks {
                let pick = row["id"].as_str().unwrap();
                let targets = json!({field:[pick]});
                let started = Instant::now();
                let response = request(
                    &router,
                    Method::POST,
                    &suggest_route,
                    json!({"setup":setup.id,"targets":targets}),
                    Some(rev),
                    StatusCode::OK,
                )
                .await;
                requests.push(started.elapsed().as_secs_f64() * 1000.);
                pick_count += 1;
                let suggestions = response["suggestions"].as_array().unwrap();
                if field != "features" {
                    assert!(!suggestions.is_empty(), "{sample}/{} {pick}", setup.id);
                }
                if sample == "bracket" && setup.side == "top" {
                    if pick == "pockets:4.8" {
                        assert_eq!(
                            suggestions[0],
                            json!({
                                "kind":"adaptive","label":"Clear pocket (adaptive)","targets":targets
                            })
                        );
                        saw_bracket_pocket = true;
                    }
                    if row["kind"] == "hole" && row["dia"] == 6.0 {
                        assert_eq!(suggestions[0]["kind"], "drill");
                        let group = &suggestions[1];
                        assert_eq!(group["kind"], "drill");
                        assert_eq!(group["label"], "Drill all Ø6 holes (2)");
                        let holes = group["targets"]["features"].as_array().unwrap();
                        assert_eq!(holes.len(), 2);
                        assert!(holes.contains(&row["id"]));
                        for hole in holes {
                            assert!(
                                features
                                    .iter()
                                    .any(|row| row["id"] == *hole && row["dia"] == 6.0)
                            );
                        }
                        saw_bracket_hole_group = true;
                    }
                }
                print!("{sample}/{} {pick}", setup.id);
                for suggestion in suggestions {
                    let kind = suggestion["kind"].as_str().unwrap();
                    let group = suggestion["targets"] != targets;
                    print!(" {kind}{}", if group { "+" } else { "" });
                    // The route already validated each add against the current plan.
                    // Collect the same edits for one full plan of the whole batch.
                    let result = batch
                        .edit(
                            "add",
                            None,
                            &json!({"setup":setup.id,"kind":kind,"targets":suggestion["targets"]}),
                            None,
                            &part,
                        )
                        .unwrap();
                    added.push(Added {
                        id: result["opId"].as_str().unwrap().into(),
                        setup: setup.id.clone(),
                        pick: pick.into(),
                        kind: kind.into(),
                        group,
                    });
                }
                if suggestions.is_empty() {
                    print!(" (none)");
                }
                println!();
            }
        }
        if sample == "bracket" {
            assert!(saw_bracket_pocket);
            assert!(saw_bracket_hole_group);
            let targets = json!({"features":["pockets:4.8"]});
            let stale = request(
                &router,
                Method::POST,
                &suggest_route,
                json!({"targets":targets,"rev":rev - 1}),
                None,
                StatusCode::CONFLICT,
            )
            .await;
            assert_eq!(stale["details"]["rev"], rev);
            request(
                &router,
                Method::POST,
                &suggest_route,
                json!({"targets":targets}),
                Some(rev - 1),
                StatusCode::CONFLICT,
            )
            .await;
            let default = request(
                &router,
                Method::POST,
                &suggest_route,
                json!({"targets":targets,"rev":rev}),
                Some(rev),
                StatusCode::OK,
            )
            .await;
            assert_eq!(default["suggestions"][0]["kind"], "adaptive");
            request(
                &router,
                Method::POST,
                &suggest_route,
                json!({"targets":{"faces":[]}}),
                Some(rev),
                StatusCode::UNPROCESSABLE_ENTITY,
            )
            .await;
            job.lock().unwrap().working = true;
            request(
                &router,
                Method::POST,
                &suggest_route,
                json!({"targets":targets}),
                Some(rev),
                StatusCode::TOO_EARLY,
            )
            .await;
            job.lock().unwrap().working = false;
        }
        assert_eq!(
            current_state(),
            before,
            "{sample}: suggestions edited the job"
        );
        assert_eq!(
            events.try_recv(),
            Err(TryRecvError::Empty),
            "{sample}: suggestions emitted an event"
        );
        requests.sort_by(f64::total_cmp);
        let mean = requests.iter().sum::<f64>() / requests.len() as f64;
        let p95 = requests[(requests.len() * 95).div_ceil(100) - 1];
        let max = requests.last().unwrap();
        println!(
            "{sample}: {pick_count} requests, {mean:.2} ms mean / {p95:.2} ms p95 / {max:.2} ms max"
        );

        batches.push((sample, part, batch, added));
    }
    for (sample, part, batch, added) in batches {
        let started = Instant::now();
        let mut planner = chipwise_cam::Planner::default();
        let input = batch.prepare(&part).unwrap();
        let labels = input
            .operations
            .iter()
            .map(|op| (op.id.clone(), op.name.clone()))
            .collect::<std::collections::BTreeMap<_, _>>();
        let latest = std::cell::Cell::new(Instant::now());
        planner.set_progress(Some(Box::new(move |progress| {
            // Trace progress during long sample batches.
            if progress.done.is_multiple_of(25) || latest.get().elapsed().as_secs() > 30 {
                println!(
                    "{sample} planning pass {} {}/{} {}",
                    progress.pass + 1,
                    progress.done,
                    progress.total,
                    labels
                        .get(progress.operation)
                        .map_or(progress.operation, String::as_str)
                );
                latest.set(Instant::now());
            }
        })));
        let planned = planner.plan_preview(&part, input).unwrap();
        let mut planned_count = 0;
        let mut skipped_count = 0;
        let mut refused_count = 0;
        for Added {
            id,
            setup,
            pick,
            kind,
            group,
        } in &added
        {
            let outcome = planned
                .operation_outcomes
                .iter()
                .find(|op| op["id"] == *id)
                .unwrap();
            match outcome["status"].as_str() {
                Some("planned") => planned_count += 1,
                Some("skipped") => skipped_count += 1,
                Some("refused") => {
                    refused_count += 1;
                    let reason = refusal_reason(outcome["reason"].as_str().unwrap(), id);
                    let gap = (
                        sample,
                        setup.as_str(),
                        pick.as_str(),
                        kind.as_str(),
                        *group,
                        reason.as_str(),
                    );
                    println!("  refusal {gap:?}");
                    if !known_gaps
                        .iter()
                        .position(|&known| known == gap)
                        .is_some_and(|index| stale_gaps.remove(&index))
                    {
                        new_gaps.push(format!("{gap:?}"));
                    }
                }
                status => {
                    panic!("{sample}/{setup} {pick} {kind}: unexpected {status:?}: {outcome:?}")
                }
            }
        }
        println!(
            "{sample}: {} suggestions, {planned_count} planned, {skipped_count} skipped, {refused_count} refused in {:.2}s",
            added.len(),
            started.elapsed().as_secs_f64()
        );
    }
    let stale_gaps = stale_gaps
        .into_iter()
        .map(|index| known_gaps[index])
        .collect::<Vec<_>>();
    assert!(
        new_gaps.is_empty() && stale_gaps.is_empty(),
        "suggestion gaps changed\nnew:\n{}\nstale:\n{stale_gaps:#?}",
        new_gaps.join("\n")
    );
}
