use chipwise_cam::{Job, Planner, Setup, Stock, Workholding, analyse_step, engine::NextRegistry};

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
    let part = analyse_step(CUBE).unwrap();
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
