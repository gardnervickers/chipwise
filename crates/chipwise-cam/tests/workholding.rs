use chipwise_cam::{Job, Part, Planned, Planner, Stock, Workholding, analyse_step};
use serde_json::json;

#[path = "support/wavefront.rs"]
mod wavefront;

fn plan(part: &Part, job: Job) -> Result<Planned, String> {
    Planner::default().plan_preview_with_registry(part, job, wavefront::registry())
}

const BRACKET: &[u8] = include_bytes!("../../../cam/samples/bracket.step");

#[test]
fn job_workholding_defaults_to_visible_vise_and_explicit_modes_remove_its_limit() {
    let part = analyse_step(BRACKET).unwrap();
    let job = Job {
        setups: vec![Default::default()],
        ..Job::default()
    };
    let checked = plan(&part, job).unwrap();
    assert_eq!(
        checked.plan["job_settings"]["workholding"],
        json!({"value":"vise","source":"auto"})
    );
    let setup = &checked.plan["setups"][0];
    assert_eq!(
        setup["workholding"],
        checked.plan["job_settings"]["workholding"]
    );
    assert_eq!(setup["vise"]["gripDepth"], 6.);
    assert_eq!(setup["vise"]["gripDepthSource"], "auto");
    let fixtures = setup["fixtures"].as_array().unwrap();
    assert_eq!(
        fixtures
            .iter()
            .filter(|item| item["kind"] == "vise")
            .count(),
        2
    );
    assert_eq!(
        fixtures.iter().filter(|item| item["kind"] == "box").count(),
        2
    );
    assert_eq!(setup["parallels"], true);
    assert_eq!(
        setup["vise_lowest_side_z"]["value"],
        setup["stock"]["min"][2].as_f64().unwrap() + 7.
    );

    let mut job = checked.job;
    job.setups[0].vise = Some(serde_json::from_value(json!({"gripDepth":6.})).unwrap());
    for (mode, value) in [
        (Workholding::None, "none"),
        (Workholding::Clamps, "clamps"),
        (Workholding::Plate, "plate"),
    ] {
        job.workholding = Some(mode);
        assert_eq!(serde_json::to_value(&job).unwrap()["workholding"], value);
        let changed = plan(&part, job.clone()).unwrap();
        let setup = &changed.plan["setups"][0];
        assert_eq!(setup["workholding"], json!({"value":value,"source":"job"}));
        assert!(setup["vise"].is_null() && setup["vise_lowest_side_z"].is_null());
        assert_eq!(setup["fixtures"], json!([]));
    }
}

#[test]
fn default_sample_workholding_adequacy() {
    // Only Manifold's bottom features give its default job a second setup;
    // nothing turns Bracket or Mold over on its own.
    let samples: [(&str, &[u8], &[&str]); 3] = [
        ("Bracket", BRACKET, &["OK"]),
        (
            "Manifold",
            include_bytes!("../../../cam/samples/manifold.step").as_slice(),
            &["OK", "OK"],
        ),
        (
            "Mold",
            include_bytes!("../../../cam/samples/mold.step").as_slice(),
            &["OK"],
        ),
    ];
    for (name, bytes, classes) in samples {
        let part = analyse_step(bytes).unwrap();
        let planned = plan(&part, Job::default()).unwrap();
        let setups = planned.plan["setups"].as_array().unwrap();
        assert_eq!(setups.len(), classes.len(), "{name}");
        for (setup, class) in setups.iter().zip(classes) {
            let adequacy = &setup["workholding_adequacy"];
            eprintln!("{name} {} {adequacy}", setup["id"]);
            assert_eq!(adequacy["classification"], *class, "{name} {adequacy}");
            assert!(adequacy["safetyFactor"].as_f64().unwrap() >= 1.);
        }
    }
}

#[test]
fn default_cube_workholding_across_material_catalog() {
    let part = analyse_step(include_bytes!(
        "../../../cam/fixtures/step-units/cube-mm.step"
    ))
    .unwrap();
    let catalog = chipwise_cam::cutting::catalog();
    for material in catalog["materials"].as_array().unwrap() {
        let name = material["name"].as_str().unwrap();
        let job = Job {
            material: name.into(),
            ..Job::default()
        };
        let planned = plan(&part, job).unwrap();
        let adequacy = &planned.plan["setups"][0]["workholding_adequacy"];
        eprintln!(
            "Cube {name} {adequacy} export={:?}",
            planned.export.blocking_reasons
        );
        assert!(
            planned.export.eligible,
            "{name}: {:?}",
            planned.export.blocking_reasons
        );
        assert_ne!(adequacy["classification"], "REFUSE", "{name}: {adequacy}");
        if name == "acetal" {
            assert_eq!(adequacy["classification"], "OK", "{adequacy}");
            let rough = planned
                .job
                .operations
                .iter()
                .find(|op| op.kind == "roughing")
                .unwrap();
            assert_eq!(rough.status.as_deref(), Some("planned"));
            assert!(
                rough.readouts.get("peakPowerKw").is_none(),
                "{}",
                rough.readouts
            );
            let load = &rough.readouts["cuttingLoad"];
            assert!(
                load["radialEngagementMm"].as_f64().unwrap()
                    <= 0.15 * load["effectiveDiameterMm"].as_f64().unwrap() + 1e-6,
                "{load}"
            );
        }
    }
}

#[test]
fn tiny_vise_workholding_refuses_facing() {
    let part = analyse_step(BRACKET).unwrap();
    let job = Job {
        stock: Stock::Offsets {
            min: [2., 2., 1.],
            max: [2., 2., 3.],
        },
        setups: vec![chipwise_cam::Setup {
            vise: Some(serde_json::from_value(json!({"gripDepth":0.05})).unwrap()),
            ..Default::default()
        }],
        ..Job::default()
    };
    let mut planner = Planner::default();
    let mut job = planner
        .outline(&part, job, chipwise_cam::engine::NextRegistry::production())
        .unwrap()
        .job;
    for op in &mut job.operations {
        op.enabled = op.kind == "facing";
    }
    let planned = plan(&part, job).unwrap();
    let assessment = &planned.plan["setups"][0]["workholding_adequacy"];
    assert_eq!(assessment["classification"], "REFUSE", "{assessment}");
    assert!(assessment["safetyFactor"].as_f64().unwrap() < 1.);
    let heaviest = &assessment["heaviestOperation"];
    assert_eq!(
        planned
            .job
            .operations
            .iter()
            .find(|op| heaviest["id"] == op.id)
            .unwrap()
            .kind,
        "facing"
    );
    assert_eq!(planned.readiness["state"], "blocked");
    assert!(!planned.export.eligible);
    assert!(
        planned.readiness["blockers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|finding| {
                finding["kind"] == "workholding_adequacy_refused"
                    && finding["target"]["op"] == heaviest["id"]
            })
    );
}

/// Each setup sizes its jaws from its own vise; one setup's vise never
/// reaches another (#45).
#[test]
fn each_setup_is_held_in_its_own_vise() {
    const FLIP: &[u8] = include_bytes!("../../../cam/fixtures/coupons/flip.step");
    let part = analyse_step(FLIP).unwrap();
    let vise =
        |width: f64| serde_json::from_value(json!({"jawWidth":width,"gripDepth":3.0})).unwrap();
    let job = Job {
        setups: ["top", "bottom"]
            .map(|side| chipwise_cam::Setup {
                id: side.into(),
                side: side.into(),
                vise: (side == "bottom").then(|| vise(20.0)),
                ..chipwise_cam::Setup::default()
            })
            .into(),
        ..Job::default()
    };
    let checked = plan(&part, job.clone()).unwrap();
    let setups = checked.plan["setups"].as_array().unwrap();
    let jaw_width = |setup: &serde_json::Value| {
        let jaw = setup["fixtures"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["kind"] == "vise")
            .expect("vise jaw");
        let along = if setup["vise"]["axis"] == "Y" { 1 } else { 0 };
        jaw["max"][along].as_f64().unwrap() - jaw["min"][along].as_f64().unwrap()
    };
    let [top, bottom] = setups.as_slice() else {
        panic!("two setups: {}", checked.plan["setups"]);
    };
    assert_eq!(top["vise"]["jawWidth"], 150.0);
    assert_eq!(top["vise"]["gripDepthSource"], "auto");
    assert_eq!(bottom["vise"]["jawWidth"], 20.0);
    assert_eq!(bottom["vise"]["gripDepth"], 3.0);
    assert!((jaw_width(top) - 150.0).abs() < 1e-9);
    assert!((jaw_width(bottom) - 20.0).abs() < 1e-9);

    // A clamp in the top setup holds only that setup.
    let mut clamped = job;
    clamped.fixtures =
        serde_json::from_value(json!({"items":[{"id":"toe","kind":"clamp","setup":"top",
        "center":[0.0,15.0],"size":[20.0,20.0],"zMin":0.0,"zMax":15.0}]}))
        .unwrap();
    let checked = plan(&part, clamped).unwrap();
    let holding = |index: usize| checked.plan["setups"][index]["workholding"]["value"].clone();
    assert_eq!((holding(0), holding(1)), (json!("clamps"), json!("vise")));
}
