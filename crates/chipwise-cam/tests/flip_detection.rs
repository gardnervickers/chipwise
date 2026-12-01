use chipwise_cam::{
    GeneratedSetup, Job, Planner, Setup, Stock, Workholding, analyse_step, engine::NextRegistry,
};

const BRACKET: &[u8] = include_bytes!("../../../cam/samples/bracket.step");
const MOLD: &[u8] = include_bytes!("../../../cam/samples/mold.step");
const CHALLENGE: &[u8] =
    include_bytes!("../../../cam/fixtures/challenge-16653068502039449290.step");
const MANIFOLD: &[u8] = include_bytes!("../../../cam/samples/manifold.step");
const CUBE: &[u8] = include_bytes!("../../../cam/fixtures/step-units/cube-mm.step");

#[test]
fn flip_detection_finds_trial_bands_and_bottom_stock() {
    for (name, step) in [
        ("Bracket", BRACKET),
        ("Mold", MOLD),
        ("Challenge", CHALLENGE),
    ] {
        let part = analyse_step(step).unwrap();
        let plan = Planner::default()
            .outline(&part, Job::default(), NextRegistry::production())
            .unwrap();
        let candidate = &plan.plan["flip_candidate"];
        assert_eq!(candidate["side"], "bottom", "{name}: {candidate}");
        assert_eq!(
            candidate["bottom"]["allowance_mm"], 1.,
            "{name}: {candidate}"
        );
        assert!(
            candidate["bottom"]["holding_web_mm"].as_f64().unwrap() > 1.,
            "{name}: {candidate}"
        );
        assert!(
            !candidate["lower_profile"]["face_ids"]
                .as_array()
                .unwrap()
                .is_empty(),
            "{name}: {candidate}"
        );
        assert_eq!(
            candidate["lower_profile"]["primary_z_mm"][1],
            plan.plan["setups"][0]["vise_lowest_side_z"]["value"],
            "{name}: {candidate}",
        );
    }
}

#[test]
fn flip_detection_finds_underside_faces_without_secondary_roughing() {
    let part = analyse_step(MANIFOLD).unwrap();
    let mut planner = Planner::default();
    let registry = NextRegistry::production();
    let job = Job {
        setups: vec![Setup::default()],
        ..Job::default()
    };
    let single = planner.outline(&part, job, registry).unwrap();
    let candidate = &single.plan["flip_candidate"];
    assert!(
        candidate["underside_faces"]
            .as_array()
            .unwrap()
            .iter()
            .any(|id| id == 51),
        "{candidate}"
    );
    assert!(
        !candidate["underside_features"]
            .as_array()
            .unwrap()
            .is_empty(),
        "{candidate}"
    );

    let job = Job {
        setups: vec![
            Setup::default(),
            Setup {
                id: "bottom".into(),
                side: "bottom".into(),
                ..Setup::default()
            },
        ],
        ..Job::default()
    };
    let holemaking = planner.outline(&part, job, registry).unwrap();
    assert_eq!(holemaking.plan["setups"][1]["side"], "bottom");
    assert!(holemaking.plan["flip_candidate"]["lower_profile"].is_object());

    let default = planner.outline(&part, Job::default(), registry).unwrap();
    assert_eq!(default.plan["setups"][1]["side"], "bottom");
    assert!(default.plan.get("flip_candidate").is_none());
}

#[test]
fn flip_detection_distinguishes_a_holding_web_from_a_finished_blank() {
    let part = analyse_step(BRACKET).unwrap();
    let mut planner = Planner::default();
    let registry = NextRegistry::production();
    let job = Job {
        stock: Stock::Offsets {
            min: [2., 2., 0.],
            max: [2., 2., 1.],
        },
        ..Job::default()
    };
    let with_web = planner.outline(&part, job, registry).unwrap();
    let bottom = &with_web.plan["flip_candidate"]["bottom"];
    assert_eq!(bottom["allowance_mm"], 0., "{bottom}");
    assert!(bottom["holding_web_mm"].as_f64().unwrap() > 0., "{bottom}");

    let part = analyse_step(CUBE).unwrap();
    let rectangular = planner.outline(&part, Job::default(), registry).unwrap();
    assert_eq!(rectangular.job.setups.len(), 1);
    assert!(rectangular.plan.get("flip_candidate").is_none());

    let job = Job {
        stock: Stock::Explicit {
            min: part.bbox.min,
            max: part.bbox.max,
        },
        workholding: Some(Workholding::Plate),
        ..Job::default()
    };
    let exact = planner.outline(&part, job, registry).unwrap();
    assert!(
        exact.plan.get("flip_candidate").is_none(),
        "{}",
        exact.plan["flip_candidate"]
    );
}

#[test]
fn bracket_flip_resolves_its_machined_datum_and_vise() {
    let part = analyse_step(BRACKET).unwrap();
    let mut planner = Planner::default();
    let registry = NextRegistry::production();
    let outline = planner.outline(&part, Job::default(), registry).unwrap();
    let [primary, bottom] = outline.plan["setups"].as_array().unwrap().as_slice() else {
        panic!("{}", outline.plan["flip_refusal"]);
    };
    assert_eq!(primary["work_offset"], "G54");
    assert_eq!(bottom["work_offset"], "G55");
    let flip = &bottom["automatic_flip"];
    assert_eq!(flip["predecessor"], "top");
    assert_eq!(flip["touch_off"]["origin_model"], bottom["origin_model"]);
    assert_eq!(outline.job.setups[1].generated, Some(GeneratedSetup::Flip));
    let floor = flip["profile_floor_z"].as_f64().unwrap();
    let jaw_limit = bottom["vise_lowest_side_z"]["value"].as_f64().unwrap();
    let primary_cut = (primary["origin_model"][2].as_f64().unwrap()
        + primary["vise_lowest_side_z"]["value"].as_f64().unwrap()
        - bottom["origin_model"][2].as_f64().unwrap())
        * bottom["rotation"][2][2].as_f64().unwrap();
    assert!(jaw_limit < floor && floor < primary_cut);
    assert!(flip["grip_available_mm"].as_f64().unwrap() >= 3.);
    assert_eq!(
        bottom["operations"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|op| op["required_flip_cut"] == true)
            .map(|op| op["kind"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["facing", "outside_profile"],
    );

    let mut job = outline.job;
    job.prefs.auto_flip = false;
    let single = planner.outline(&part, job, registry).unwrap();
    assert_eq!(single.job.setups.len(), 1);
    assert!(single.job.operations.iter().all(|op| op.setup == "top"));
    let mut job = single.job;
    job.prefs.auto_flip = true;
    let restored = planner.outline(&part, job, registry).unwrap();
    assert_eq!(restored.job.setups.len(), 2);
    assert_eq!(restored.plan["setups"][1]["automatic_flip"], *flip);
}

#[test]
fn bracket_flip_respects_explicit_setups_and_refuses_unmodeled_workholding() {
    let part = analyse_step(BRACKET).unwrap();
    let mut planner = Planner::default();
    let registry = NextRegistry::production();
    let job = Job {
        setups: vec![Setup::default()],
        ..Job::default()
    };
    let single = planner.outline(&part, job, registry).unwrap();
    assert_eq!(single.job.setups.len(), 1);
    assert_eq!(single.job.setups[0].generated, None);

    let job = Job {
        setups: vec![
            Setup::default(),
            Setup {
                id: "operator-flip".into(),
                side: "bottom".into(),
                work_offset: "G57".into(),
                ..Setup::default()
            },
        ],
        ..Job::default()
    };
    let explicit = planner.outline(&part, job, registry).unwrap();
    assert_eq!(explicit.job.setups.len(), 2);
    assert_eq!(explicit.job.setups[1].id, "operator-flip");
    assert_eq!(explicit.job.setups[1].work_offset, "G57");
    assert!(explicit.plan["setups"][1]["automatic_flip"].is_null());

    let mut job = Job::default();
    job.fixtures.push(chipwise_cam::Fixture {
        min: [-100., -100., -100.],
        max: [-90., -90., -90.],
        label: "User fixture".into(),
        kind: chipwise_cam::FixtureKind::Keepout,
    });
    let mut job = planner.outline(&part, job, registry).unwrap().job;
    for operation in &mut job.operations {
        operation.enabled = false;
    }
    let refused = planner.plan_preview(&part, job).unwrap();
    assert_eq!(refused.job.setups.len(), 1);
    assert_eq!(
        refused.plan["flip_refusal"]["code"],
        "flip_fixture_unsupported"
    );
    assert!(
        refused.readiness["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|note| {
                note["kind"] == "flip_workholding_refused"
                    && note["severity"] == "warning"
                    && note["diagnostic"]["code"] == "flip_fixture_unsupported"
            }),
        "{}",
        refused.readiness
    );
    assert_eq!(refused.readiness["blockers"], serde_json::json!([]));
}

#[test]
fn bracket_flip_cannot_start_without_primary_cuts() {
    let part = analyse_step(BRACKET).unwrap();
    let mut planner = Planner::default();
    let mut job = planner
        .outline(&part, Job::default(), NextRegistry::production())
        .unwrap()
        .job;
    assert_eq!(job.setups.len(), 2);
    for operation in &mut job.operations {
        if operation.setup == "top" {
            operation.enabled = false;
        }
    }
    let planned = planner.plan_preview(&part, job).unwrap();
    assert!(
        planned
            .programs
            .iter()
            .all(|program| program.toolpaths.is_empty())
    );
    assert!(
        planned.readiness["blockers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|blocker| {
                blocker["kind"] == "missing_predecessor_stock"
                    && blocker["target"]
                        == serde_json::json!({"setup":"bottom","predecessor":"top"})
            }),
        "{}",
        planned.readiness
    );
}
