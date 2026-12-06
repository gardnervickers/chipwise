use chipwise_cam::{
    Job, Part, Planned, Planner, Stock, Workholding, analyse_step, engine::NextRegistry,
    spec::targets::ROUGHING,
};
use serde_json::json;

/// Plan as the application does, with Adaptive Wavefront for roughing.
fn plan(part: &Part, job: Job) -> Result<Planned, String> {
    use chipwise_s5_adapter::{NativeAdapter, PolygonFlow, Settings};
    static REGISTRY: std::sync::OnceLock<NextRegistry> = std::sync::OnceLock::new();
    let registry = REGISTRY.get_or_init(|| {
        let mut registry = NextRegistry::with_builtin_strategies();
        registry.register(
            ROUGHING,
            NativeAdapter::new(PolygonFlow, Settings::default()),
        );
        registry
    });
    Planner::default().plan_preview_with_registry(part, job, registry)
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
    job.fixtures = serde_json::from_value(json!({"vise":{"gripDepth":6.}})).unwrap();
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
    let samples = [
        ("Bracket", BRACKET, ["OK", "WARN"]),
        (
            "Manifold",
            include_bytes!("../../../cam/samples/manifold.step").as_slice(),
            ["OK", "OK"],
        ),
        (
            "Mold",
            include_bytes!("../../../cam/samples/mold.step").as_slice(),
            ["OK", "WARN"],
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
            assert_eq!(adequacy["classification"], class, "{name} {adequacy}");
            assert!(adequacy["safetyFactor"].as_f64().unwrap() >= 1.);
        }
        if name == "Mold" {
            let flip = &setups[1]["workholding_adequacy"];
            assert_eq!(flip["supportContactMm2"], 144.);
            assert_eq!(flip["footprintMm2"], 8_800.);
            for (key, expected, tolerance) in [
                ("supportPercent", 1.6364, 0.001),
                ("overhangMm", 65.00, 0.1),
                ("axialOverhangMm", 65.00, 0.1),
                ("safetyFactor", 2.88, 0.03),
            ] {
                assert!(
                    (flip[key].as_f64().unwrap() - expected).abs() < tolerance,
                    "{key} {flip}"
                );
            }
            // The carried-stock CoG follows the replayed material, so pin only
            // that it sits inside the support polygon beyond the 1 mm WARN margin.
            let margin = flip["cogMarginMm"].as_f64().unwrap();
            assert!((1.0..10.0).contains(&margin), "cogMarginMm {flip}");
            assert_eq!(flip["heaviestOperation"]["name"], "Mill outside profile");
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
        fixtures: serde_json::from_value(json!({"vise":{"gripDepth":0.05}})).unwrap(),
        stock: Stock::Offsets {
            min: [2., 2., 1.],
            max: [2., 2., 3.],
        },
        setups: vec![Default::default()],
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
