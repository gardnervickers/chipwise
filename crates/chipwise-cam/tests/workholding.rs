use chipwise_cam::{Job, Planned, Planner, SetupFixture, analyse_step, plan, simulate};
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

const BRACKET: &[u8] = include_bytes!("../../../cam/samples/bracket.step");
const MANIFOLD: &[u8] = include_bytes!("../../../cam/samples/manifold.step");

#[test]
fn vise_defaults_limit_side_cutting_unless_grip_is_disabled() {
    for (name, sample, stock_top) in [("bracket", BRACKET, 1.), ("manifold", MANIFOLD, 0.)] {
        let part = analyse_step(sample).unwrap();
        let mut job: Job = serde_json::from_value(json!({
            "stock":{"kind":"offsets","min":[2.,2.,0.],"max":[2.,2.,stock_top]},
            "setups":[{"id":"top","side":"top","fixture":"vise"}]
        }))
        .unwrap();
        let mut planner = Planner::default();
        let checked = planner.plan_preview(&part, job.clone()).unwrap();
        let setup = &checked.plan["setups"][0];
        let bottom = setup["stock"]["min"][2].as_f64().unwrap();
        let top = setup["stock"]["max"][2].as_f64().unwrap();
        let grip = f64::max(6., (top - bottom) * 0.15);
        let limit = bottom + grip + 1.;
        assert_eq!(
            setup["vise"],
            json!({"gripDepth":grip,"jawWidth":150.,"axis":"X","jawThickness":15.,"clearance":1.})
        );
        assert_eq!(setup["vise_lowest_side_z"]["value"], limit);
        let deepest_side_move = |planned: &Planned| {
            let setup = &planned.plan["setups"][0];
            let side_ops: Vec<_> = setup["operations"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|op| {
                    matches!(
                        op["kind"].as_str(),
                        Some("roughing" | "outside_profile" | "wall_finish" | "flat_finish")
                    )
                })
                .map(|op| op["id"].as_str().unwrap())
                .collect();
            planned.programs[0]
                .motions
                .iter()
                .filter(|motion| side_ops.contains(&motion.operation.as_str()))
                .flat_map(|motion| [motion.curve.start()[2], motion.curve.end()[2]])
                .reduce(f64::min)
                .expect("side-cutting motion")
        };
        assert!(deepest_side_move(&checked) >= limit, "{name}");
        assert!(
            checked
                .warnings
                .iter()
                .any(|note| note.contains("depth limited by vise"))
        );

        if name == "bracket" {
            let mut edited = checked.job.clone();
            edited.fixtures =
                serde_json::from_value(json!({"vise":{"gripDepth":grip,"clearance":2.5}})).unwrap();
            let rough = edited
                .operations
                .iter_mut()
                .find(|op| op.kind == "roughing")
                .unwrap();
            let rough_id = rough.id.clone();
            let floor = bottom + grip + 3.5;
            rough.overrides.insert("floor_z_mm".into(), json!(floor));
            let custom = planner.plan_preview(&part, edited).unwrap();
            assert_eq!(
                custom.plan["setups"][0]["vise_lowest_side_z"]["value"],
                bottom + grip + 2.5
            );
            let rough = custom
                .job
                .operations
                .iter()
                .find(|op| op.id == rough_id)
                .unwrap();
            assert_eq!(rough.params["floor_z_mm"]["source"], "override");
            assert_eq!(rough.params["floor_z_mm"]["value"], floor);
            let cuts: Vec<_> = custom
                .programs
                .iter()
                .flat_map(|program| &program.motions)
                .filter(|motion| {
                    motion.operation == rough_id && motion.kind == camlib::motion::MoveKind::Cut
                })
                .collect();
            assert!(!cuts.is_empty());
            assert!(
                cuts.iter()
                    .all(|motion| motion.curve.start()[2].min(motion.curve.end()[2]) >= floor)
            );
        }

        job.fixtures = serde_json::from_value(json!({"vise":{"gripDepth":0.}})).unwrap();
        let zero = planner.plan_preview(&part, job.clone()).unwrap();
        assert_eq!(zero.plan["setups"][0]["vise"]["gripDepth"], 0.);
        assert!(
            deepest_side_move(&zero) < limit,
            "{name}, explicit zero grip"
        );

        job.setups[0].fixture = Some(SetupFixture::Clamp);
        job.fixtures = serde_json::from_value(json!({"vise":{"gripDepth":6.}})).unwrap();
        let clamp = planner.plan_preview(&part, job).unwrap();
        assert!(clamp.plan["setups"][0]["vise"].is_null());
        assert!(deepest_side_move(&clamp) < limit, "{name}, clamp setup");
    }
}

fn check_program(planned: &Planned, part: &str, challenge: &str) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let setup = &planned.plan["setups"][0];
    let program = planned.programs.first().expect("checked setup has motions");
    let posted = program.posted.as_ref().expect("setup was posted");
    let directory = std::env::temp_dir().join(format!("chipwise-e1-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&directory).unwrap();
    let path = directory.join(format!("{part}.ngc"));
    fs::write(&path, &posted.text).unwrap();
    let stock = ["min", "max"]
        .iter()
        .flat_map(|key| setup["stock"][key].as_array().unwrap())
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join(",");
    let output = Command::new("python3")
        .arg(root.join("cam/acceptance/check_ngc.py"))
        .arg(&path)
        .args([
            "--part",
            part,
            "--challenge",
            challenge,
            &format!("--stock={stock}"),
        ])
        .output()
        .unwrap();
    fs::remove_dir_all(directory).unwrap();
    assert!(
        output.status.success(),
        "{part} {challenge}\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("PASS"));
}

fn check_workholding(sample: &[u8], name: &str, width: f64, challenge: &str, fixtures: Value) {
    let part = analyse_step(sample).unwrap();
    assert!((part.bbox.max[1] - part.bbox.min[1] - width).abs() < 0.01);
    let job: Job = serde_json::from_value(json!({
        "stock":{"kind":"offsets", "min":[2.,2.,0.], "max":[2.,2.,0.5]},
        "setups":[{"id":"top","side":"top","origin":{"xy":"center","z":"top"}}], "fixtures":fixtures
    }))
    .unwrap();
    let planned = plan(&part, job).unwrap();
    assert!(
        planned.programs.len() == 1,
        "{:?}",
        planned.export.blocking_reasons
    );
    let verification = simulate(&planned);
    assert!(!verification["setups"][0]["leftover"].is_null());
    for issue in verification["problems"].as_array().unwrap() {
        assert!(
            issue["with"] != "posted G-code" || issue["severity"] != "error",
            "{issue}"
        );
    }
    assert_eq!(
        verification["setups"][0]["postedVerification"]["passed"],
        true
    );
    assert!(
        planned.export.eligible,
        "{:?}",
        planned.export.blocking_reasons
    );
    if name == "manifold" && challenge == "exclude-region" {
        let profile = planned
            .operation_outcomes
            .iter()
            .find(|outcome| outcome["kind"] == "outside_profile")
            .expect("outside profile disposition");
        assert_eq!(profile["status"], "skipped");
        assert!(
            profile["reason"]
                .as_str()
                .unwrap()
                .contains("another setup")
        );
        assert!(
            planned.programs[0]
                .motions
                .iter()
                .all(|motion| { motion.operation != profile["id"].as_str().unwrap() })
        );
        let drilling = planned
            .operation_outcomes
            .iter()
            .filter(|outcome| outcome["kind"] == "holes")
            .find(|outcome| outcome["skippedFeatures"].is_array())
            .expect("protected hole recorded");
        let skips = drilling["skippedFeatures"].as_array().unwrap();
        assert_eq!(skips.len(), 1);
        assert_eq!(skips[0]["center"], json!([-44., -29.]));
        assert!(skips[0]["feature"].is_string());
        assert_eq!(skips[0]["status"], "skipped");
        assert!(skips[0]["reason"].as_str().unwrap().contains("datum"));
        assert!(
            planned
                .warnings
                .iter()
                .any(|warning| warning.contains("skipped") && warning.contains("datum"))
        );
        assert_eq!(drilling["status"], "generated");
        let original = planned.plan["setups"][0]["operations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|op| op["id"] == drilling["id"])
            .unwrap();
        for center in original["centers"].as_array().unwrap() {
            let [x, y]: [f64; 2] = serde_json::from_value(center.clone()).unwrap();
            assert_eq!(
                planned.programs[0].motions.iter().any(|motion| {
                    motion.operation == drilling["id"].as_str().unwrap()
                        && motion.kind == camlib::motion::MoveKind::Plunge
                        && motion.curve.end()[..2] == [x, y]
                }),
                center != &skips[0]["center"],
                "drilling at {center}"
            );
        }
    }
    check_program(&planned, name, challenge);
    let operations = &planned.job.operations;
    match challenge {
        "clamps" => {
            assert!(operations.iter().any(|op| {
                op.calculated.as_ref().is_some_and(|calc| {
                    calc["fixtureParams"]["clearance_z_mm"]
                        == json!({"value":25.,"source":"auto","unit":"mm"})
                })
            }));
        }
        "vise-low-grip" => {
            assert!(
                planned
                    .warnings
                    .iter()
                    .any(|warning| warning.contains("depth limited by vise"))
            );
        }
        _ => {}
    }
}

macro_rules! challenges {
    ($name:ident, $sample:expr, $width:expr, $clamps:ident, $vise:ident, $exclude:ident) => {
        #[test]
        fn $clamps() {
            let edge = $width / 2. + 2.;
            check_workholding($sample, stringify!($name), $width, "clamps", json!({"items":[
                {"id":"C1","kind":"clamp","center":[0.,-edge],"size":[25.,15.],"height":20.},
                {"id":"C2","kind":"clamp","center":[0.,edge],"size":[25.,15.],"height":20.},
            ]}));
        }

        #[test]
        fn $vise() {
            check_workholding($sample, stringify!($name), $width, "vise-low-grip", json!({
                "vise":{"gripDepth":6.,"jawWidth":150.,"axis":"X"}
            }));
        }

        #[test]
        fn $exclude() {
            check_workholding($sample, stringify!($name), $width, "exclude-region", json!({"items":[
                {"id":"datum","kind":"keepout","corner":"-X-Y","size":[20.,20.],"depth":"all"}
            ]}));
        }
    };
}

challenges!(
    bracket,
    BRACKET,
    80.,
    bracket_clamps,
    bracket_vise,
    bracket_keepout
);
challenges!(
    manifold,
    MANIFOLD,
    70.,
    manifold_clamps,
    manifold_vise,
    manifold_keepout
);

#[test]
fn facing_gouge_has_an_applicable_floor_fix() {
    let part = analyse_step(include_bytes!(
        "../../../cam/fixtures/step-units/cube-mm.step"
    ))
    .unwrap();
    let baseline = plan(&part, Job::default()).unwrap();
    let mut job = baseline.job;
    let face = job
        .operations
        .iter_mut()
        .find(|op| op.kind == "facing")
        .unwrap();
    let floor = face.calculated.as_ref().unwrap()["floor_z_mm"]
        .as_f64()
        .unwrap();
    let id = face.id.clone();
    face.overrides
        .insert("floor_z_mm".into(), json!(floor - 2.));
    let plan_with_gouge = plan(&part, job).unwrap();
    assert!(!plan_with_gouge.export.eligible);
    let result = simulate(&plan_with_gouge);
    let gouge = result["problems"]
        .as_array()
        .unwrap()
        .iter()
        .find(|problem| problem["kind"] == "gouge" && problem["op"] == id)
        .unwrap();
    assert_eq!(gouge["depth"], 2.);
    assert_eq!(gouge["fix"]["patch"]["op"], id);

    assert!(
        plan_with_gouge
            .accept_problem(gouge["id"].as_str().unwrap())
            .is_err()
    );
    let mut job = plan_with_gouge.job;
    let face = job.operations.iter_mut().find(|op| op.id == id).unwrap();
    face.overrides
        .extend(gouge["fix"]["patch"]["params"].as_object().unwrap().clone());
    let fixed = plan(&part, job).unwrap();
    assert!(fixed.export.eligible, "{:?}", fixed.export.blocking_reasons);
}
