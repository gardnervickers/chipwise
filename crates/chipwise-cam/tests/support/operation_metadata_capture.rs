//! Capture operation display metadata for synthetic inputs and default jobs.

use crate::spec::OpKind;
use std::{collections::BTreeSet, fs, path::Path};

use super::*;
use crate::{Job, Planner, analyse_step, engine::NextRegistry, spec::specs};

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

#[derive(Default)]
struct Capture(Vec<Value>);

impl Capture {
    fn record(&mut self, case: impl AsRef<str>, input: Value, result: impl serde::Serialize) {
        self.0
            .push(json!({"case":case.as_ref(), "input":input, "result":result}));
    }

    fn check(self) {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/operation_metadata_capture.json");
        let rows = self
            .0
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join(",\n    ");
        let actual = format!(
            "{{\n  \"caseCount\": {},\n  \"cases\": [\n    {rows}\n  ]\n}}\n",
            self.0.len(),
        );
        println!("Captured {} operation metadata cases", self.0.len());
        if std::env::var("UPDATE_GOLDEN").as_deref() == Ok("1") {
            fs::write(&path, &actual).unwrap();
        }
        let expected = fs::read_to_string(&path).unwrap();
        if actual != expected {
            let first_difference = actual
                .split('\n')
                .map(Some)
                .chain(std::iter::once(None))
                .zip(expected.split('\n').map(Some).chain(std::iter::once(None)))
                .position(|(a, b)| a != b)
                .unwrap();
            panic!(
                "operation metadata capture differs from {} at line {}",
                path.display(),
                first_difference + 1
            );
        }
    }
}

fn spellings(registry: &NextRegistry) -> BTreeSet<&str> {
    let mut kinds = registry.kinds().collect::<BTreeSet<_>>();
    for spec in specs() {
        kinds.extend(spec.native_display_aliases);
        kinds.extend(spec.client_kinds.iter().map(|client| client.id));
    }
    kinds.extend(["", "unknown_kind", "ßpecial_case"]);
    kinds
}

fn naming_cases(capture: &mut Capture, kinds: &BTreeSet<&str>) {
    for kind in kinds {
        capture.record(
            format!("name/{kind}/missing-geometry"),
            json!({"kind":kind,"geometry":null}),
            name(kind, &Value::Null),
        );
    }
    let holes = [
        ("empty", json!({"centers":[],"diameter":5})),
        ("one", json!({"centers":[[0,0]]})),
        ("many", json!({"centers":[[0,0],[1,0]]})),
        ("one-diameter", json!({"centers":[[0,0]],"diameter":5})),
        (
            "many-diameter",
            json!({"centers":[[0,0],[1,0]],"diameter":5}),
        ),
    ];
    let threads = [
        (
            "empty-designation",
            json!({"centers":[],"designation":"M6x1"}),
        ),
        (
            "designation",
            json!({"centers":[[0,0]],"designation":"M6x1","major":8,"pitch":1.25}),
        ),
        (
            "major-pitch",
            json!({"centers":[[0,0],[1,0]],"major":8,"pitch":1.25}),
        ),
        ("no-size", json!({"centers":[[0,0]]})),
        ("spec", json!({"centers":[[0,0],[1,0]],"spec":"M8x1.25"})),
    ];
    let flat = [
        ("floor", json!({"flat_levels":[{"z":-4},{"z":-8}]})),
        ("top", json!({"top_face":true,"flat_levels":[{"z":0}]})),
        (
            "pocket",
            json!({"sharp_pocket":{},"top_face":true,"flat_levels":[{"z":-4}]}),
        ),
        (
            "rest",
            json!({"floor_rest_tool":"em3","sharp_pocket":{},"top_face":true,"flat_levels":[{"z":-4}]}),
        ),
    ];
    let wall = [
        ("pocket", json!({"target_key":"pocket-1","floor_z":-4})),
        ("island", json!({"target_key":"island-1","floor_z":-4})),
        ("shoulder", json!({"target_key":"shoulder-1","floor_z":-8})),
    ];
    let chamfer = [
        ("edges", json!({"top_z":0})),
        ("holes", json!({"target_filter":"allHoleEdges","top_z":-4})),
        (
            "outside",
            json!({"target_filter":"allOuterTopEdges","top_z":0}),
        ),
        (
            "modeled",
            json!({"modeled":true,"target_filter":"allHoleEdges","top_z":0}),
        ),
    ];
    let surfaces = [
        (
            "shallow",
            json!({"slope_to_deg":35,"cross_finish":true,"ball_rest":true}),
        ),
        ("cross", json!({"cross_finish":true,"ball_rest":true})),
        ("rest", json!({"ball_rest":true})),
        ("steep", json!({"slope_from_deg":35})),
    ];
    let slot = [("width", json!({"width":6.25}))];
    for (spellings, variants) in [
        (
            &[
                "spot",
                "spot_drill",
                "holes",
                "drill",
                "peck",
                "bore",
                "counterbore",
                "drilling",
                "reaming",
            ][..],
            &holes[..],
        ),
        (
            &["tap", "tapping", "thread", "thread_mill", "threadMill"],
            &threads,
        ),
        (
            &["flat_finish", "flatFinish", "floor_finish", "finish"],
            &flat,
        ),
        (&["wall_finish", "wallFinish"], &wall),
        (&["edge_chamfer", "chamfer", "deburr"], &chamfer),
        (
            &[
                "parallel_finish",
                "parallel",
                "finish_3d",
                "waterline_finish",
                "waterline",
                "scallop_finish",
                "scallop",
            ],
            &surfaces,
        ),
        (&["slot"], &slot),
    ] {
        for kind in spellings {
            for (case, geometry) in variants {
                capture.record(
                    format!("name/{kind}/{case}"),
                    json!({"kind":kind,"geometry":geometry}),
                    name(kind, geometry),
                );
            }
        }
    }
    for (major, pitch) in [(6.0, 1.0), (2.5, 0.45)] {
        capture.record(
            format!("tap_designation/{major}/{pitch}"),
            json!({"major":major,"pitch":pitch}),
            tap_designation(major, pitch),
        );
    }
}

fn record_operation(capture: &mut Capture, case: &str, mut operation: Operation, geometry: &Value) {
    let input = json!({
        "kind":operation.kind, "name":operation.name, "targets":operation.targets,
        "authoredGeometry":operation.geometry, "overrides":operation.overrides, "geometry":geometry,
    });
    name_operation(&mut operation, geometry);
    capture.record(
        case,
        input,
        json!({"kind":operation.kind,"name":operation.name}),
    );
}

fn operation_cases(capture: &mut Capture, kinds: &BTreeSet<&str>) {
    let geometry = json!({
        "centers":[[0,0]],"designation":"M6x1","diameter":5,
        "slope_to_deg":35,"slope_from_deg":35,
    });
    // Only native kinds are stored on an operation.
    for kind in kinds.iter().filter_map(|kind| kind.parse::<OpKind>().ok()) {
        record_operation(
            capture,
            &format!("name_operation/{kind}/override-dispatch"),
            Operation {
                overrides: serde_json::from_value(json!({
                    "tap_mode":"threadMill","finish_strategy":"waterline",
                }))
                .unwrap(),
                ..Operation::new(kind)
            },
            &geometry,
        );
    }
    for (case, overrides) in [
        ("default", json!({})),
        ("parallel", json!({"finish_strategy":"parallel"})),
        ("scallop", json!({"finish_strategy":"scallop"})),
        ("unknown-strategy", json!({"finish_strategy":"bad"})),
        ("non-string-strategy", json!({"finish_strategy":7})),
    ] {
        record_operation(
            capture,
            &format!("name_operation/parallel_finish/{case}"),
            Operation {
                overrides: serde_json::from_value(overrides).unwrap(),
                ..Operation::new(OpKind::ParallelFinish)
            },
            &geometry,
        );
    }
    for (case, existing, targets, authored, tap_mode) in [
        ("authored-targets", " My tap ", true, false, "threadMill"),
        ("authored-geometry", " My tap ", false, true, "threadMill"),
        ("blank-authored-name", "  ", true, false, "threadMill"),
        (
            "existing-template-name",
            " Old label ",
            false,
            false,
            "threadMill",
        ),
        ("unknown-tap-mode", "", false, false, "bad"),
    ] {
        record_operation(
            capture,
            &format!("name_operation/tap/{case}"),
            Operation {
                name: existing.into(),
                targets: targets.then(crate::OperationTargets::default),
                geometry: authored.then(|| json!({})),
                overrides: serde_json::from_value(json!({"tap_mode":tap_mode})).unwrap(),
                ..Operation::new(OpKind::Tap)
            },
            &geometry,
        );
    }
}

fn calculation_cases(capture: &mut Capture) {
    for (case, built) in [
        ("missing", Value::Null),
        (
            "cut",
            json!({"kind":"drilling","tool":"d5","spindle_rpm":700,"feed_mm_min":85,"plunge_mm_min":70,"entry_feed_mm_min":60,"pitch_mm":1.25}),
        ),
        (
            "entry-fallback",
            json!({"feed_mm_min":100,"plunge_mm_min":"bad","entry_feed_mm_min":40}),
        ),
        (
            "tapping",
            json!({"kind":"tapping","tool":"m6","spindle_rpm":500,"pitch_mm":1.25,"feed_mm_min":100,"plunge_mm_min":60}),
        ),
        (
            "incomplete-tapping",
            json!({"kind":"tapping","spindle_rpm":500,"feed_mm_min":100,"entry_feed_mm_min":60}),
        ),
    ] {
        capture.record(
            format!("effective_cut/{case}"),
            built.clone(),
            effective_cut(&built),
        );
    }

    let low_chip = "Actual maximum chip thickness is below the tool minimum.";
    let regional = "Actual maximum chip thickness is below the tool minimum in this region.";
    let spring_pass = crate::cutting::PLASTIC_SPRING_PASS_NOTE;
    let values = json!({
        "effective":{"tool":"spot1","spindle_rpm":2300,"feed_mm_min":200,"plunge_mm_min":80},
        "params":{"spindle_rpm":{"value":2300},"stepdown_mm":{"value":2}},
        "stickout_mm":22,
        "notes":[regional,"This note does not describe rubbing.",low_chip,7,spring_pass],
        "restrictedChamferEdges":["17",19,"20"],
        "explanations":[{"field":"rpm","reason":"speed range"},{"field":"feed","reason":"feed limit"},{"field":"rpm","reason":"tool limit"}],
    });
    let mut existing_stickout = values.clone();
    existing_stickout["params"]["stickout_mm"] = json!({"value":26});
    let mut no_rpm_hints = values.clone();
    no_rpm_hints["explanations"] = json!([{"field":"feed","reason":"feed limit"}]);
    let geometry = json!({"top_z":-4,"target_filter":"allHoleEdges"});
    let mut regions = Vec::new();
    for (case, values, status, reason) in [
        ("calculated", values, "planned", None),
        ("keeps-stickout", existing_stickout, "planned", None),
        ("no-rpm-hints", no_rpm_hints, "planned", None),
        (
            "refused",
            json!({"params":12}),
            "refused",
            Some("No matching edges"),
        ),
    ] {
        let id = format!("region/{case}");
        let result = region(
            id.clone(),
            "edge_chamfer",
            &geometry,
            &values,
            status,
            reason.map(str::to_owned),
        );
        capture.record(
            id,
            json!({"kind":"edge_chamfer","geometry":geometry,"values":values,"status":status,"reason":reason}),
            &result,
        );
        regions.push(result);
    }
    for (case, calculated, regions) in [
        ("empty", None, &regions[3..]),
        (
            "operation-and-regions",
            Some(json!({"notes":[null,"Another ordinary note",low_chip,spring_pass,low_chip]})),
            &regions[..],
        ),
        (
            "regions-only",
            Some(json!({"notes":"not an array"})),
            &regions[..],
        ),
    ] {
        let operation = Operation {
            calculated,
            regions: regions.to_vec(),
            ..Operation::new(OpKind::Roughing)
        };
        capture.record(
            format!("rubbing_notes/{case}"),
            json!({
                "calculated":operation.calculated,
                "regionNotes":operation.regions.iter().map(|region| &region.calculation_notes).collect::<Vec<_>>(),
            }),
            rubbing_notes(&operation).collect::<Vec<_>>(),
        );
    }

    let first = json!({"tool":"em6","feed":200,"onlyFirst":true,"params":{"rpm":2300,"feed":200,"onlyFirst":true}});
    let second =
        json!({"tool":"em6","feed":300,"params":{"rpm":2300,"feed":300,"onlySecond":true}});
    for (case, regions) in [
        ("empty", vec![]),
        ("non-object-first", vec![Value::Null, first.clone()]),
        ("single", vec![first.clone()]),
        ("identical", vec![first.clone(), first.clone()]),
        ("partial-agreement", vec![first.clone(), second.clone()]),
        ("missing-params", vec![first, second, json!({"tool":"em6"})]),
        (
            "non-object-params",
            vec![json!({"params":7,"tool":"em6"}), json!({"tool":"em6"})],
        ),
    ] {
        capture.record(
            format!("common_calculation/{case}"),
            json!(regions),
            common_calculation(&regions),
        );
    }
}

#[test]
fn operation_metadata_matches_the_golden() {
    let mut capture = Capture::default();
    let registry = NextRegistry::production();
    let kinds = spellings(registry);
    naming_cases(&mut capture, &kinds);
    operation_cases(&mut capture, &kinds);
    calculation_cases(&mut capture);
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
        assert!(!outline.job.operations.is_empty(), "{sample}");
        for operation in outline.job.operations {
            capture.record(
                format!("default/{sample}/{}", operation.id),
                json!({"setup":operation.setup,"kind":operation.kind}),
                operation.name,
            );
        }
    }
    capture.check();
}
