use chipwise_cam::{
    GeneratedSetup, Job, Planner, Setup, Stock, Workholding, analyse_step, engine::NextRegistry,
};
use chipwise_geom::{Curve3, Point3};
use chipwise_toolpath::{MoveKind, Span};
use serde_json::json;

#[path = "support/wavefront.rs"]
mod wavefront;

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
fn mold_flip_seats_on_the_high_land_with_a_far_end_stop() {
    let part = analyse_step(MOLD).unwrap();
    let outline = Planner::default()
        .outline(&part, Job::default(), NextRegistry::production())
        .unwrap();
    let flip = &outline.plan["setups"][1]["automatic_flip"];
    assert_eq!(flip["seat_face"], 3, "{}", outline.plan["flip_refusal"]);
    let patches: [chipwise_cam::Bounds; 2] =
        serde_json::from_value(flip["seat_bounds"].clone()).unwrap();
    for patch in patches {
        let [x0, y0, _] = patch.min;
        let [x1, y1, z] = patch.max;
        assert!((55.005..=110.).contains(&x0) && x1 <= 110., "{patch:?}");
        assert_eq!(z, 0.);
        assert!((x1 - x0) * (y1 - y0) >= 72. - 1e-6, "{patch:?}");
    }
    assert!(patches[0].min[0] < 58.4 && patches[1].max[0] > 58.4);
    assert_eq!(flip["stop_face"], 11);
    assert_eq!(flip["touch_off"]["x_mm"], 110.);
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
                    && blocker["text"].as_str().is_some_and(|text| {
                        text.contains(&format!(
                            "face {}",
                            planned.plan["setups"][1]["automatic_flip"]["seat_face"]
                        )) && text.contains("checked stock replay")
                    })
            }),
        "{}",
        planned.readiness
    );
}

#[test]
fn flip_contour_tabs_bridge_the_carried_web() {
    for (name, step, floor, tabs) in [
        ("Bracket", BRACKET, 18.5, &[[3.0, 1.0]][..]),
        ("Mold", MOLD, 28.5, &[[3.0, 1.0], [8.0, 2.0]][..]),
    ] {
        let part = analyse_step(step).unwrap();
        let mut planner = Planner::default();
        let outline = planner
            .outline(&part, Job::default(), wavefront::registry())
            .unwrap();
        let profile = outline.plan["setups"][1]["operations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|op| op["required_flip_cut"] == true && op["outer"].is_array())
            .unwrap();
        let id = profile["id"].as_str().unwrap();
        let mut job = outline.job;
        for &[width, height] in tabs {
            let operation = job.operations.iter_mut().find(|op| op.id == id).unwrap();
            operation.overrides.insert(
                "tabs".into(),
                json!({"count": 4, "width": width, "height": height}),
            );
            let planned = planner
                .plan_with_final_stock_with_registry(&part, job.clone(), wavefront::registry())
                .unwrap();
            let path = planned.programs[1]
                .toolpaths
                .iter()
                .find(|path| path.op.0 == id)
                .unwrap_or_else(|| panic!("{name}: {}", planned.readiness));
            let setup = &planned.plan["setups"][1];
            let origin: [f64; 3] = serde_json::from_value(setup["origin_model"].clone()).unwrap();
            let to_work_z = |z: f64| origin[2] - z;
            // The G54 cut ends 0.5 mm above the G55 floor. The programmed
            // tab must rise by the requested height plus that overlap.
            let web_bottom = floor + 0.5;
            let tab_top = web_bottom + height;
            let stock = planned.committed_stock().unwrap();
            let occupied = |point| stock.occupied_at(point, stock.time_s()).unwrap();
            let mut has_floor = false;
            let mut bridges = 0;
            for span in &path.spans {
                let Span::ConstantAxis { axis, moves } = span else {
                    continue;
                };
                for movement in moves
                    .iter()
                    .filter(|movement| movement.kind == MoveKind::Cut)
                {
                    let Curve3::Line { from, to } = movement.curve else {
                        continue;
                    };
                    let start = to_work_z(from.z);
                    let end = to_work_z(to.z);
                    has_floor |= (start - floor).abs() < 1e-6 && (end - floor).abs() < 1e-6;

                    if (start - tab_top).abs() > 0.15 || (end - tab_top).abs() > 0.15 {
                        continue;
                    }
                    // Climb cutting keeps the part to the right. Probe inside
                    // the 12 mm cutter's footprint, 0.8 mm outside the wall.
                    let inward = (to - from).normalize().cross(axis.get());
                    let point = from.midpoint(to) + inward * 5.2;
                    let min = Point3::from_array(part.bbox.min).truncate();
                    let max = Point3::from_array(part.bbox.max).truncate();
                    let xy = point.truncate();
                    if xy == xy.clamp(min, max) {
                        continue;
                    }
                    let at = |z| Point3::new(point.x, point.y, origin[2] - z);
                    if occupied(at(web_bottom + height / 2.0)) {
                        assert!(
                            !occupied(at(web_bottom - 0.25)),
                            "{name}: uncut overlap at {xy}"
                        );
                        assert!(
                            !occupied(at(tab_top + 0.25)),
                            "{name}: stock above tab at {xy}"
                        );
                        bridges += 1;
                    }
                }
            }
            assert!(
                has_floor && bridges > 0,
                "{name}: floor {has_floor}, retained bridges {bridges}"
            );
        }

        let operation = job.operations.iter_mut().find(|op| op.id == id).unwrap();
        operation
            .overrides
            .insert("floor_z_mm".into(), json!(floor + 1.5));
        let blocked = planner
            .plan_preview_with_registry(&part, job, wavefront::registry())
            .unwrap();
        let outcome = blocked
            .operation_outcomes
            .iter()
            .find(|op| op["id"] == id)
            .unwrap();
        assert_eq!(outcome["diagnostic"]["code"], "tab_setup", "{outcome:?}");
        assert!(
            outcome["diagnostic"]["detail"]
                .as_str()
                .unwrap()
                .contains("continuous web")
        );
    }
}

#[test]
fn bracket_flip_accepts_the_final_cut_after_rough_facing() {
    let part = analyse_step(BRACKET).unwrap();
    let mut planner = Planner::default();
    let planned = planner
        .plan_preview_with_registry(&part, Job::default(), wavefront::registry())
        .unwrap();
    let require_bottom = |planned: &chipwise_cam::Planned| {
        let bottom = planned
            .programs
            .iter()
            .find(|program| program.setup == "bottom")
            .unwrap();
        assert_eq!(bottom.work_offset, "G55");
        assert!(bottom.toolpaths.len() >= 2, "{}", planned.readiness);
    };
    require_bottom(&planned);

    let primary = &planned.plan["setups"][0]["operations"];
    let geometry = primary.as_array().unwrap();
    let facing = geometry.iter().find(|op| op["kind"] == "facing").unwrap()["id"]
        .as_str()
        .unwrap();
    let flat = geometry
        .iter()
        .find(|op| op["kind"] == "flat_finish" && op["top_face"] == true)
        .unwrap()["id"]
        .as_str()
        .unwrap();
    let seat_face = planned.plan["setups"][1]["automatic_flip"]["seat_face"].clone();
    let mut job = planned.job;
    job.prefs.keep_operation_order = true;
    job.operations
        .iter_mut()
        .find(|op| op.id == flat)
        .unwrap()
        .enabled = false;
    for op in &mut job.operations {
        op.order = op.order.map(|order| order * 2);
    }
    let finish = job
        .operations
        .iter_mut()
        .find(|op| op.id == facing)
        .unwrap();
    let mut rough = finish.clone();
    rough.id = "ff268132-3f4c-45cb-9586-e156de1bd805".into();
    rough.geometry = Some(json!({"template":finish.id}));
    rough
        .overrides
        .insert("bottom_allowance_mm".into(), json!(0.2));
    finish.order = finish.order.map(|order| order + 1);
    finish.overrides.extend([
        ("bottom_allowance_mm".into(), json!(0.0)),
        ("surface_finish_ra".into(), json!(0.8)),
        ("stepover_mm".into(), json!(0.5)),
        ("pattern".into(), json!("parallel")),
        ("linking".into(), json!("one-way")),
        ("cut_direction".into(), json!("climb")),
    ]);
    let finish_id = finish.id.clone();
    let rough_id = rough.id.clone();
    job.operations.push(rough);
    let mut blocked_job = job.clone();
    let planned = planner
        .plan_preview_with_registry(&part, job, wavefront::registry())
        .unwrap();
    let top_paths = &planned.programs[0].toolpaths;
    assert_eq!(top_paths[0].op.0, rough_id);
    assert_eq!(top_paths[1].op.0, finish_id);
    require_bottom(&planned);

    blocked_job
        .operations
        .iter_mut()
        .find(|op| op.id == finish_id)
        .unwrap()
        .enabled = false;
    let blocked = planner
        .plan_preview_with_registry(&part, blocked_job, wavefront::registry())
        .unwrap();
    assert!(blocked.programs[1].toolpaths.is_empty());
    let blocker = blocked.readiness["blockers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["kind"] == "flip_workholding_refused")
        .unwrap();
    assert_eq!(blocker["target"]["faces"], json!([seat_face]));
    assert!(
        blocker["text"]
            .as_str()
            .unwrap()
            .contains("seating cut at the modeled plane"),
        "{blocker}"
    );
}
