//! Baseline the native geometry resolver, using the templates behind planner outlines.

use std::{collections::BTreeSet, path::Path};

use super::*;
use crate::{Planner, Setup, SetupFixture, analyse_step, engine::NextRegistry, spec::specs};

const SAMPLES: [(&str, &[u8]); 3] = [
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

#[path = "stable_json.rs"]
mod stable_json;

/// Cases whose mesh-derived summary sums differ on aarch64 (the mold top
/// flat finish follows platform-dependent curved-face triangulation; see the
/// cross-platform triangulation and flat-finish investigation). Only their
/// summary `sum` and `absSum` are skipped.
const KNOWN_CROSS_PLATFORM: &[&str] = &[
    "mold/top/default/top-flat_finish-c4c5dd7eb1aa8c2b",
    "mold/top/flat_finish/empty",
    "mold/top/flat_finish/planar-up-faces",
    "mold/top/flat_finish/retarget/top-flat_finish-c4c5dd7eb1aa8c2b",
];

#[derive(Default)]
struct Capture {
    cases: Vec<Value>,
}

impl Capture {
    fn record(&mut self, name: String, input: Value, result: Result<Value, String>) {
        let outcome = match result {
            // Small geometry is kept as values, larger geometry as a summary;
            // both compare within a tolerance.
            Ok(geometry) => json!({"geometry": stable_json::record(&geometry)}),
            Err(error) => json!({"error": error}),
        };
        self.cases.push(json!({
            "case": name,
            "input": input,
            "result": outcome,
        }));
    }

    fn check(self) {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/target_resolution.jsonl");
        stable_json::check_golden(
            &path,
            "target resolution",
            &self.cases,
            KNOWN_CROSS_PLATFORM,
        );
    }
}

struct SetupCases<'a> {
    name: String,
    templates: &'a [Value],
    surface: SurfaceTargets<'a>,
}

impl<'a> SetupCases<'a> {
    fn new(sample: &str, part: &'a Part, setup: &'a Value) -> Self {
        Self {
            name: format!("{sample}/{}", setup["id"].as_str().unwrap()),
            templates: setup["operations"].as_array().unwrap(),
            surface: SurfaceTargets::new(part, setup),
        }
    }

    fn resolve(&self, capture: &mut Capture, kind: &str, case: &str, picks: Value) {
        self.resolve_with(capture, kind, case, picks, Map::new());
    }

    fn resolve_with(
        &self,
        capture: &mut Capture,
        kind: &str,
        case: &str,
        picks: Value,
        overrides: Map<String, Value>,
    ) {
        // A workbench or registry spelling resolves to the kind stored.
        let Some(stored) = canonical_kind(kind) else {
            return;
        };
        let operation = Operation {
            targets: Some(serde_json::from_value(picks.clone()).unwrap()),
            overrides,
            ..Operation::new(stored)
        };
        capture.record(
            format!("{}/{kind}/{case}", self.name),
            json!({"targets": picks, "overrides": operation.overrides}),
            geometry(&operation, self.templates, &self.surface),
        );
    }

    fn retarget(&self, capture: &mut Capture, template: &Value, case: &str, picks: Value) {
        let kind = template["kind"].as_str().unwrap();
        let operation = Operation::new(kind.parse().unwrap());
        capture.record(
            format!("{}/{kind}/{case}", self.name),
            picks.clone(),
            retarget(
                &operation,
                template,
                self.templates,
                serde_json::from_value(picks).unwrap(),
                &self.surface,
            ),
        );
    }

    fn default_operations(&self, capture: &mut Capture, job: &Job) {
        let setup = self.surface.setup["id"].as_str().unwrap();
        for operation in job.operations.iter().filter(|op| op.setup == setup) {
            let mut duplicate = operation.clone();
            duplicate.geometry = Some(json!({"template": operation.id}));
            capture.record(
                format!("{}/default/{}", self.name, operation.id),
                json!({"template": operation.id}),
                geometry(&duplicate, self.templates, &self.surface),
            );
            if let Some(template) = self.templates.iter().find(|candidate| {
                candidate["kind"] == operation.kind
                    && crate::operation_id(setup, operation.kind.as_str(), candidate) == operation.id
            }) {
                self.retarget(
                    capture,
                    template,
                    &format!("retarget/{}", operation.id),
                    template_picks(template),
                );
            }
        }
    }

    fn representative_picks(&self, capture: &mut Capture) -> Vec<(String, Value)> {
        let part = self.surface.part;
        let setup = self.surface.setup;
        let transform = crate::plan::setup_transform(setup).unwrap();
        let axis: [[f64; 3]; 3] = serde_json::from_value(setup["rotation"].clone()).unwrap();
        let mut up = Vec::new();
        let mut walls = Vec::new();
        for face in part.analysis["faces"].as_array().unwrap() {
            if face["kind"] != "plane" {
                continue;
            }
            let id = face["id"].as_u64().unwrap();
            let normal: [f64; 3] = serde_json::from_value(face["direction"].clone()).unwrap();
            let normal_z: f64 = axis[2].iter().zip(normal).map(|(a, n)| a * n).sum();
            if normal_z > 0.999 {
                let centroid = serde_json::from_value(face["centroid"].clone()).unwrap();
                up.push((id, transform(centroid)[2]));
            } else if normal_z.abs() < 0.001 {
                walls.push(id);
            }
        }
        up.sort_by(|(a, za), (b, zb)| zb.total_cmp(za).then(a.cmp(b)));
        let up: Vec<_> = up.into_iter().take(4).map(|(id, _)| id).collect();
        let mut picks = vec![
            ("empty".into(), json!({})),
            ("one-top-face".into(), json!({"faces":[up[0]]})),
            ("planar-up-faces".into(), json!({"faces":up})),
            (
                "wall-faces".into(),
                json!({"faces":walls.into_iter().take(4).collect::<Vec<_>>()}),
            ),
        ];
        for filter in [
            "allTopFaces",
            "allOuterTopEdges",
            "allHoleEdges",
            "outerContourWalls",
        ] {
            picks.push((filter.into(), json!({"filter":filter})));
        }
        picks.push((
            "combined-edge-filter".into(),
            json!({"filter":["allOuterTopEdges","allHoleEdges"]}),
        ));
        if let Some(faces) = self
            .templates
            .iter()
            .filter(|op| op["kind"] == "wall_finish")
            .find_map(|op| {
                op["target_faces"]
                    .as_array()
                    .filter(|faces| !faces.is_empty())
            })
        {
            picks.push(("recognized-wall-faces".into(), json!({"faces":faces})));
        }

        let edges = self
            .templates
            .iter()
            .map(|template| &template["contour_edge_ids"])
            .chain(std::iter::once(&setup["outer_top_edge_ids"]))
            .filter_map(Value::as_array)
            .filter(|ids| ids.len() > 1)
            .map(|ids| {
                ids.iter()
                    .map(|id| format!("edge-{}", id.as_str().unwrap()))
                    .collect::<Vec<_>>()
            })
            .find(|ids| part.edge_loop(ids).is_ok());
        if let Some(mut ids) = edges {
            for case in ["closed-loop", "open-loop"] {
                capture.record(
                    format!("{}/edge-loop/{case}", self.name),
                    json!({"edges":ids}),
                    part.edge_loop(&ids).map(|path| json!(path)),
                );
                picks.push((case.into(), json!({"edges":ids})));
                ids.pop();
            }
        }

        let mut seen = BTreeSet::new();
        for feature in part.analysis["features"].as_array().unwrap() {
            let family = feature["family"].as_str().unwrap();
            let id = feature["id"].as_str().unwrap();
            let record = &feature["record"];
            let hole = family == "holes";
            let mut traits = Vec::new();
            if hole {
                traits.push(record["bottom"].as_str().unwrap_or("unknown"));
                for trait_name in ["cbore", "spotface", "csink"] {
                    let value = &record[trait_name];
                    if !value.is_null() && value != false {
                        traits.push(trait_name);
                    }
                }
                if let Some(basis) = part.analysis["recognized_threads"][id]["basis"].as_str() {
                    traits.push(basis);
                }
            }
            if seen.insert((family, traits.clone())) {
                let label = if hole {
                    format!("hole-{}", traits.join("-"))
                } else {
                    family.into()
                };
                picks.push((format!("feature/{label}"), json!({"features":[id]})));
                if hole && let Some(face) = feature["faces"].get(0) {
                    picks.push((format!("face/{label}"), json!({"faces":[face]})));
                }
            }
        }
        picks
    }
}

fn template_picks(template: &Value) -> Value {
    for (pick, key) in [
        ("features", "features"),
        ("edges", "contour_edge_ids"),
        ("edges", "edge_ids"),
        ("faces", "target_faces"),
        ("faces", "faces"),
    ] {
        if let Some(ids) = template[key].as_array().filter(|ids| !ids.is_empty()) {
            return json!({(pick): ids});
        }
    }
    template["target_filter"]
        .as_str()
        .map_or_else(|| json!({}), |filter| json!({"filter":filter}))
}

fn aliases(capture: &mut Capture, kinds: &BTreeSet<&str>) {
    let mut job = Job {
        setups: vec![Setup::default()],
        ..Job::default()
    };
    for kind in kinds {
        for (case, original) in [
            ("defaults", Map::new()),
            (
                "explicit-strategy",
                Map::from_iter([("strategy".into(), json!("offset"))]),
            ),
        ] {
            // Roughing no longer has a strategy for a kind to choose, so
            // every kind keeps the overrides it was given.
            let overrides = original.clone();
            let added = job.add_operation(
                kind,
                "top",
                OperationTargets::default(),
                None,
                original.clone(),
            );
            let added = match added {
                Ok(_) => {
                    // The UUID is deliberately excluded from the fixture.
                    let operation = job.operations.pop().unwrap();
                    json!({"kind":operation.kind, "overrides":operation.overrides})
                }
                Err(error) => json!({"error": error}),
            };
            capture.record(
                format!("aliases/{kind}/{case}"),
                json!({"overrides":original}),
                Ok(json!({"canonicalKind": canonical_kind(kind), "overrides":overrides, "addOperation":added})),
            );
        }
    }
}

fn setup_on_side<'a>(geometry: &'a Value, side: &str) -> &'a Value {
    geometry["setups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|setup| setup["id"] == side)
        .unwrap()
}

fn api_sample_picks(sample: &str, part: &Part, geometry: &Value, capture: &mut Capture) {
    let top = SetupCases::new(sample, part, setup_on_side(geometry, "top"));
    match sample {
        "bracket" => top.resolve(
            capture,
            "adaptive",
            "api-bore",
            json!({"features":["holes:20"]}),
        ),
        "manifold" => {
            let bottom = SetupCases::new(sample, part, setup_on_side(geometry, "bottom"));
            let pocket = part.analysis["features"]
                .as_array()
                .unwrap()
                .iter()
                .find(|feature| {
                    let record = &feature["record"];
                    matches!(
                        feature["family"].as_str(),
                        Some("pockets" | "open_pockets" | "closed_pockets")
                    ) && record["length"]
                        .as_f64()
                        .is_some_and(|x| (x - 50.).abs() < 0.005)
                        && record["width"]
                            .as_f64()
                            .is_some_and(|x| (x - 30.).abs() < 0.005)
                })
                .expect("50 × 30 mm bottom pocket");
            bottom.resolve(
                capture,
                "adaptive",
                "api-bottom-pocket",
                json!({"features":[pocket["id"]]}),
            );
            bottom.resolve(
                capture,
                "pocket",
                "api-bottom-floor",
                json!({"faces":["face-51"]}),
            );
            top.resolve(
                capture,
                "roughing",
                "grouped-floors",
                json!({"faces":[3,46,47,54,56]}),
            );
        }
        "mold" => {
            let parallel = top
                .templates
                .iter()
                .find(|candidate| candidate["kind"] == crate::spec::targets::STEEP_SHALLOW_FINISH)
                .expect("mold surface finish template");
            top.retarget(
                capture,
                parallel,
                "api-parallel-face",
                json!({"faces":["face-26"]}),
            );

            let job = Job {
                setups: vec![
                    Setup::default(),
                    Setup {
                        id: "bottom".into(),
                        axes: crate::SetupAxes::facing("bottom").unwrap(),
                        fixture: Some(SetupFixture::Vise),
                        secondary_roughing: true,
                        ..Setup::default()
                    },
                ],
                ..Job::default()
            };
            let outline = Planner::default()
                .outline(part, job, NextRegistry::production())
                .unwrap();
            let bottom = SetupCases::new(
                "mold/manual",
                part,
                setup_on_side(&outline.setup_geometry, "bottom"),
            );
            for (case, picks) in [
                ("api-contour-filter", json!({"filter":"allOuterTopEdges"})),
                (
                    "api-contour-closed-loop",
                    json!({"edges":["edge-35","edge-42","edge-43","edge-59"]}),
                ),
                (
                    "api-contour-open-loop",
                    json!({"edges":["edge-35","edge-42","edge-43"]}),
                ),
                (
                    "api-contour-walls",
                    json!({"faces":["face-11","face-12","face-24","face-9"]}),
                ),
            ] {
                bottom.resolve(capture, "contour", case, picks);
            }
        }
        _ => unreachable!(),
    }
}

fn api_cube_picks(capture: &mut Capture) {
    let part = analyse_step(include_bytes!(
        "../../../../cam/fixtures/step-units/cube-mm.step"
    ))
    .unwrap();
    let outline = Planner::default()
        .outline(
            &part,
            crate::Planner::default()
                .with_suggested_setups(&part, Job::default())
                .unwrap(),
            NextRegistry::production(),
        )
        .unwrap();
    let top = SetupCases::new("cube", &part, setup_on_side(&outline.setup_geometry, "top"));
    let flat = top
        .templates
        .iter()
        .find(|candidate| candidate["kind"] == "flat_finish")
        .unwrap();
    let picks = template_picks(flat);
    let face = &picks["faces"][0];
    top.resolve(capture, "flatFinish", "api-flat-faces", picks.clone());
    top.retarget(capture, flat, "api-flat-face", json!({"faces":[face]}));
    top.resolve(
        capture,
        "parallel",
        "api-parallel-face",
        json!({"faces":[face]}),
    );
    top.resolve(
        capture,
        "face",
        "api-top-faces",
        json!({"filter":"allTopFaces"}),
    );
    for kind in ["flatFinish", "pencil"] {
        top.resolve(
            capture,
            kind,
            "api-missing-face",
            json!({"faces":["face-9999"]}),
        );
    }
    top.resolve(
        capture,
        "test_unknown_operation",
        "api-saved-unknown",
        json!({}),
    );
}

#[test]
fn target_resolution_matches_the_golden() {
    let mut capture = Capture::default();
    let registry = NextRegistry::production();
    let native_kinds: BTreeSet<_> = registry.kinds().collect();
    let mut spellings = native_kinds.clone();
    spellings.extend(specs().iter().flat_map(|spec| {
        spec.client_kinds
            .iter()
            .map(|kind| kind.id)
            .chain(spec.native_display_aliases.iter().copied())
    }));
    spellings.extend(["face", "ream", "test_unknown_operation"]);
    aliases(&mut capture, &spellings);
    for (sample, bytes) in SAMPLES {
        let part = analyse_step(bytes).unwrap();
        let outline = Planner::default()
            .outline(
                &part,
                crate::Planner::default()
                    .with_suggested_setups(&part, Job::default())
                    .unwrap(),
                registry,
            )
            .unwrap();
        let protection: Vec<_> = outline.plan["setups"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|setup| setup["operations"].as_array().unwrap())
            .filter_map(|op| {
                op.get("flat_finish_protection").map(|zones| {
                    json!({
                        "id":op["id"], "zones":zones
                    })
                })
            })
            .collect();
        capture.record(
            format!("{sample}/default-flat-face-ownership"),
            json!({}),
            Ok(json!(protection)),
        );
        for setup in outline.setup_geometry["setups"].as_array().unwrap() {
            let cases = SetupCases::new(sample, &part, setup);
            cases.default_operations(&mut capture, &outline.job);
            let picks = cases.representative_picks(&mut capture);
            for kind in &native_kinds {
                for (case, targets) in &picks {
                    cases.resolve(&mut capture, kind, case, targets.clone());
                }
            }
            if let Some((_, hole)) = picks
                .iter()
                .find(|(case, _)| case.starts_with("feature/hole-"))
            {
                for (case, pilot) in [("nominal-tap", 1.0), ("nominal-tap-negative-pilot", -1.0)] {
                    cases.resolve_with(
                        &mut capture,
                        "tap",
                        case,
                        hole.clone(),
                        Map::from_iter([("tap_drill_mm".into(), json!(pilot))]),
                    );
                }
            }
        }
        api_sample_picks(sample, &part, &outline.setup_geometry, &mut capture);
    }
    api_cube_picks(&mut capture);
    capture.check();
}
