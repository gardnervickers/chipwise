use chipwise_cam::spec::OpKind;
use std::{collections::BTreeSet, time::Duration};

use chipwise_cam::{
    Operation, Planned, Planner, analyse_step, engine::NextRegistry, spec::targets,
};
use chipwise_sim::verdict::RegionKind;
use serde_json::{Value, json};

use super::{App, bottom_roughing::posted_evidence, submit_step, wait_for_plan_with_deadline};
use crate::draft::{Draft, OpEdit};

const POCKET: &[u8] = include_bytes!("../../../../../cam/fixtures/coupons/pocket.step");
const SLOTS: &[u8] = include_bytes!("../../../../../cam/fixtures/coupons/slots.step");
const DISH: &[u8] = include_bytes!("../../../../../cam/fixtures/coupons/dish.step");
const PROFILE: &[u8] = include_bytes!("../../../../../cam/fixtures/coupons/profile.step");
const FLIP: &[u8] = include_bytes!("../../../../../cam/fixtures/coupons/flip.step");
const POCKET_HOLE: &[u8] = include_bytes!("../../../../../cam/fixtures/coupons/pocket-hole.step");

/// A part with a pocket on each side plans both sides as the operator's two
/// setups. With roughing asked to leave no wall stock and a thin floor skin,
/// the top pocket's floor finish still follows it, the second side faces and
/// cuts its own pocket, and both programs post and replay clean in a chain.
#[tokio::test]
async fn flip_coupon_finishes_after_reduced_allowance_and_posts_both_sides() {
    let app = App::open_with_registry(None, None).unwrap();
    let router = super::super::super::router_for(app.clone());
    let route = submit_step(&router, "flip.step", FLIP, None).await;
    let initial = wait_for_plan_with_deadline(&router, &route, Duration::from_secs(300)).await;
    let rough = initial["setups"][0]["ops"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["name"] == "Rough stock")
        .expect("top roughing")
        .clone();
    let edit = super::call(
        &router,
        "PATCH",
        &format!("{route}/ops/{}", rough["id"].as_str().unwrap()),
        json!({"rev":initial["rev"], "params":{"leaveWalls":0.0, "leaveFloors":0.1}}),
        axum::http::StatusCode::OK,
    )
    .await;
    let snapshot = loop {
        let snapshot = wait_for_plan_with_deadline(&router, &route, Duration::from_secs(300)).await;
        if snapshot["planRevision"] == edit["rev"] {
            break snapshot;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    let setups = snapshot["setups"].as_array().unwrap();
    let [top, second] = setups.as_slice() else {
        panic!("expected two setups: {}", snapshot["readiness"]);
    };
    assert_eq!(
        (&top["wcs"], &second["wcs"]),
        (&json!("G54"), &json!("G55"))
    );
    let named = |setup: &Value, name: &str| {
        setup["ops"]
            .as_array()
            .unwrap()
            .iter()
            .find(|op| op["name"] == name)
            .cloned()
            .unwrap_or_else(|| panic!("{} has no {name}", setup["id"]))
    };
    let rough = named(top, "Rough stock");
    let finish = named(top, "Finish floor Z-5");
    assert_eq!(rough["params"]["leaveWalls"]["value"].as_f64(), Some(0.0));
    assert_eq!(rough["params"]["leaveFloors"]["value"], 0.1);
    assert_eq!(rough["status"], "generated", "{}", rough["refusal"]);
    assert!(rough["n"].as_u64().unwrap() < finish["n"].as_u64().unwrap());
    assert_eq!(finish["status"], "generated", "{}", finish["refusal"]);
    for name in ["Face stock", "Finish floor Z-4"] {
        let op = named(second, name);
        assert_eq!(op["status"], "generated", "{name}: {}", op["refusal"]);
    }

    let session = app.find(route.rsplit('/').next().unwrap()).unwrap();
    let (part, planned) = {
        let state = session.lock().unwrap();
        (state.part.clone().unwrap(), state.require_plan().unwrap())
    };
    assert!(
        planned.export.eligible,
        "{:?}",
        planned.export.blocking_reasons
    );
    assert_eq!(planned.programs.len(), 2);
    let mut previous_stock = None;
    for program in &planned.programs {
        let (case, evidence) = posted_evidence(&part, &planned, program);
        let decoded = evidence.decode(0.25).unwrap();
        let replay = match previous_stock.take() {
            Some(stock) => decoded.simulate_from_stock(&case, stock),
            None => decoded.simulate(&case),
        }
        .unwrap();
        let wcs = &program.work_offset;
        assert!(
            replay.fidelity_gates.iter().all(|gate| gate.pass),
            "{wcs}: {:?}",
            replay.fidelity_gates
        );
        let sweep = replay.sweep;
        assert!(
            sweep.machine_collision.is_none(),
            "{wcs}: {:?}",
            sweep.machine_collision
        );
        assert!(
            sweep.fixture_collisions.is_empty(),
            "{wcs}: {:?}",
            sweep.fixture_collisions.first()
        );
        assert!(
            sweep.part_collisions.is_empty(),
            "{wcs}: {:?}",
            sweep.part_collisions.first()
        );
        let stock = sweep.simulation;
        assert!(
            stock.collisions.is_empty(),
            "{wcs}: {:?}",
            stock.collisions.first()
        );
        assert_eq!(stock.summary.gouge_max_mm, 0.0, "{wcs}");
        eprintln!("Flip coupon {wcs}: clean posted replay");
        previous_stock = Some(stock);
    }
}

fn is_wall_contour(outline: &Planned, operation: &Operation) -> bool {
    if operation.kind != targets::OUTSIDE_PROFILE {
        return false;
    }
    let setup = crate::geometry::display_setup(outline, Some(&operation.setup)).unwrap();
    let has_bands = |geometry: &Value| {
        geometry["wall_bands"]
            .as_array()
            .is_some_and(|bands| !bands.is_empty())
    };
    setup["operations"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|target| target["id"] == operation.id)
        .is_some_and(|target| {
            has_bands(target)
                || target["regions"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(has_bands)
        })
}

/// Restoring a saved job preserves a shoulder finish ahead of its slot.
/// The operator can explicitly move the slot first to clear that wall.
#[test]
fn a_restored_job_keeps_the_wall_contour_ahead_of_its_slot_until_reordered() {
    checks_authored_preparation_order("slots.step", SLOTS, "Mill 12 mm slot", false);
}

/// A pilot opens into the pocket floor. Placing it after the finish
/// leaves stock that the finish must not try to remove.
#[test]
fn a_restored_job_keeps_the_pocket_finish_ahead_of_its_pilot_until_reordered() {
    checks_authored_preparation_order("pocket-hole.step", POCKET_HOLE, "Machine 1 × Ø6 mm", true);
}

fn checks_authored_preparation_order(
    filename: &str,
    step: &[u8],
    prepare: &str,
    include_flat_finish: bool,
) {
    let part = analyse_step(step).unwrap();
    let job = crate::authored::draft(filename, &part, false)
        .prepare_for_plan(&part)
        .unwrap();
    let outline = Planner::default()
        .outline(&part, job, NextRegistry::production())
        .unwrap();
    let mut job = outline.job.clone();
    let finish = |op: &Operation| op.kind == targets::FLAT_FINISH || is_wall_contour(&outline, op);
    let late =
        |op: &Operation| !finish(op) && !matches!(op.kind, targets::ROUGHING | targets::FACING);
    let mut order: Vec<_> = job
        .operations
        .iter()
        .map(|op| (late(op), op.order, op.id.clone()))
        .collect();
    order.sort();
    for (index, (_, _, id)) in order.into_iter().enumerate() {
        let op = job.operations.iter_mut().find(|op| op.id == id).unwrap();
        op.order = Some(index as u32);
    }
    // A recessed finish: one that a preparing operation came after.
    let preparing: Vec<_> = job
        .operations
        .iter()
        .filter(|op| op.name == prepare)
        .map(|op| op.id.clone())
        .collect();
    assert_eq!(preparing.len(), 1, "{filename}: {prepare}");
    let recessed: Vec<_> = job
        .operations
        .iter()
        .filter(|op| {
            is_wall_contour(&outline, op)
                || (include_flat_finish
                    && op.kind == targets::FLAT_FINISH
                    && !op.name.contains("top face"))
        })
        .map(|op| op.id.clone())
        .collect();
    assert!(!recessed.is_empty(), "{filename}: no recessed finish");

    let restored = crate::plan_for_part(&part, filename, outline.job).unwrap();
    for id in preparing.iter().chain(&recessed) {
        let outcome = restored
            .operation_outcomes
            .iter()
            .find(|outcome| outcome["id"] == id.as_str())
            .unwrap();
        assert_eq!(outcome["status"], "planned", "{filename}: {outcome:?}");
    }
    let program = &restored.programs[0];
    let position = |id: &String| {
        program
            .toolpaths
            .iter()
            .position(|path| &path.op.0 == id)
            .unwrap_or_else(|| panic!("{filename}: {id} has no path"))
    };
    let last_preparation = preparing.iter().map(position).max().unwrap();
    let first_finish = recessed.iter().map(position).min().unwrap();
    assert!(last_preparation < first_finish, "{filename}");

    // Even a document with the retired automatic-order preference must
    // preserve the operator's order.
    job.prefs.keep_operation_order = false;
    let kept = crate::plan_for_part(&part, filename, job).unwrap();
    for id in &recessed {
        let outcome = kept
            .operation_outcomes
            .iter()
            .find(|outcome| outcome["id"] == id.as_str())
            .unwrap();
        assert!(
            outcome["status"] == "refused"
                && matches!(
                    outcome["diagnostic"]["code"].as_str(),
                    Some("finish_stock_unresolved" | "finish_stock")
                ),
            "{filename}: {outcome:?}"
        );
    }
}

// Each coupon has one kind of default finish (make_coupons.py). The flip
// coupon's two setups have their own test below.
#[test]
fn default_finishing_after_roughing_on_the_pocket() {
    finishes_after_roughing("pocket.step", POCKET, 2, 1, 0, None);
}

#[test]
fn default_finishing_after_roughing_on_the_slots() {
    finishes_after_roughing("slots.step", SLOTS, 1, 1, 2, None);
}

// The dish's top land gets its own flat finish after roughing the cavity.
#[test]
fn default_finishing_after_roughing_on_the_dish() {
    finishes_after_roughing("dish.step", DISH, 1, 0, 0, None);
}

#[test]
fn default_finishing_after_roughing_on_the_profile() {
    finishes_after_roughing("profile.step", PROFILE, 2, 1, 0, None);
}

/// A saved job that switched the pocket floor finish on again.
#[test]
fn default_finishing_after_roughing_on_a_saved_pocket_floor() {
    finishes_after_roughing(
        "pocket.step",
        POCKET,
        2,
        1,
        0,
        Some("top-flat_finish-0d7061c160b4b32e"),
    );
}

/// The default job's finishes plan after bulk roughing, with at least the
/// given numbers of floor, wall and slot finishes, and post a replay that
/// hits nothing and gouges nothing.
fn finishes_after_roughing(
    filename: &str,
    step: &[u8],
    min_floors: usize,
    min_walls: usize,
    min_slots: usize,
    saved_floor: Option<&str>,
) {
    const SPACING_MM: f64 = 0.25;
    let mut failures = Vec::new();
    {
        let part = analyse_step(step).unwrap();
        let mut draft = Draft::new(filename, &part.sha256);
        let sample = if let Some(id) = saved_floor {
            // Keep the original pocket-floor coverage for restored jobs.
            draft.engine.operations.push(Operation {
                id: id.into(),
                setup: "top".into(),
                ..Operation::new(OpKind::FlatFinish)
            });
            let mut edit = OpEdit::default();
            edit.enabled_edited = true;
            draft.ops.insert(id.into(), edit);
            format!("{filename} (saved floor)")
        } else {
            filename.to_owned()
        };
        let job = Planner::default()
            .with_suggested_setups(&part, draft.prepare_for_plan(&part).unwrap())
            .unwrap();
        let mut planner = Planner::default();
        let outline = planner
            .outline(&part, job.clone(), NextRegistry::production())
            .unwrap();
        let finishes = outline.job.operations.iter().filter(|op| {
            op.enabled
                && (matches!(op.kind, targets::FLAT_FINISH | targets::SLOT)
                    || is_wall_contour(&outline, op))
        });
        // The outline preserves intent before any incoming-stock refusal can
        // switch a finish off. Require the previously recognized finish counts.
        for (kind, minimum) in [
            (targets::FLAT_FINISH, min_floors),
            (targets::OUTSIDE_PROFILE, min_walls),
            (targets::SLOT, min_slots),
        ] {
            let operations: Vec<_> = finishes
                .clone()
                .filter(|op| op.kind == kind)
                .map(|op| op.name.as_str())
                .collect();
            assert!(
                operations.len() >= minimum,
                "{sample}: {kind} {operations:?}"
            );
            eprintln!("{sample}: checking {} {kind} operations", operations.len());
        }

        let planned = planner
            .plan_with_final_stock_with_registry(
                &part,
                job,
                crate::sessions::application_registry(),
            )
            .unwrap();
        let failure_count = failures.len();
        for finish in finishes {
            let outcome = planned
                .operation_outcomes
                .iter()
                .find(|outcome| outcome["id"] == finish.id)
                .unwrap_or_else(|| panic!("{sample}: missing {}", finish.name));
            if outcome["status"] != "planned" || !outcome["reason"].is_null() {
                failures.push(format!("{sample}: {outcome:?}"));
                continue;
            }
            let program = planned
                .programs
                .iter()
                .find(|program| program.setup == finish.setup)
                .unwrap();
            let finish_index = program
                .toolpaths
                .iter()
                .position(|path| path.op.0 == finish.id)
                .unwrap_or_else(|| panic!("{sample}: {} has no path", finish.name));
            if finish.kind == targets::SLOT {
                continue;
            }
            let setup = crate::geometry::display_setup(&outline, Some(&finish.setup)).unwrap();
            let rougher = setup["operations"]
                .as_array()
                .unwrap()
                .iter()
                .find(|target| {
                    target["kind"] == targets::ROUGHING && target["roughing_region"].is_null()
                })
                .unwrap_or_else(|| panic!("{sample}: {} has no default rougher", finish.setup));
            if !program.toolpaths[..finish_index]
                .iter()
                .any(|path| rougher["id"] == path.op.0)
            {
                failures.push(format!(
                    "{sample}: {} has no preceding bulk roughing path in {}",
                    finish.name, finish.setup
                ));
            }
        }
        assert!(failures.len() == failure_count, "{}", failures.join("\n"));
        assert!(
            planned.export.eligible,
            "{sample}: {:?}",
            planned.export.blocking_reasons
        );

        let mut previous_stock = None;
        for program in &planned.programs {
            let label = format!("{sample}, {}", program.setup);
            eprintln!("{label}: replaying posted motion");
            let (case, evidence) = posted_evidence(&part, &planned, program);
            let decoded = evidence.decode(SPACING_MM).unwrap();
            // Posted motion is decoded into part coordinates in both setups.
            // A physical flip therefore leaves the previous stock in the same frame.
            let replay = match previous_stock.take() {
                Some(stock) => decoded.simulate_from_stock(&case, stock),
                None => decoded.simulate(&case),
            }
            .unwrap_or_else(|error| panic!("{label}: {error}"));
            assert!(
                replay.fidelity_gates.iter().all(|gate| gate.pass),
                "{label}: {:?}",
                replay.fidelity_gates
            );
            let sweep = replay.sweep;
            assert!(
                sweep.machine_collision.is_none(),
                "{label}: {:?}",
                sweep.machine_collision
            );
            assert!(
                sweep.fixture_collisions.is_empty(),
                "{label}: {:?}",
                sweep.fixture_collisions.first()
            );
            assert!(
                sweep.part_collisions.is_empty(),
                "{label}: {:?}",
                sweep.part_collisions.first()
            );
            let stock = sweep.simulation;
            assert!(
                stock.collisions.is_empty(),
                "{label}: stock collision or rapid through stock: {:?}",
                stock.collisions.first()
            );
            if stock.summary.gouge_max_mm != 0.0 {
                let mut seen = BTreeSet::new();
                let regions = stock
                    .regions
                    .iter()
                    .filter(|region| region.kind == RegionKind::Gouge && seen.insert(region.op))
                    .map(|region| {
                        let operation = region
                            .op
                            .and_then(|index| program.toolpaths.get(index))
                            .map(|path| path.op.0.as_str());
                        (operation, region)
                    })
                    .collect::<Vec<_>>();
                failures.push(format!(
                    "{label}: posted gouge {:.6} mm, first region per operation {regions:?}",
                    stock.summary.gouge_max_mm
                ));
            }
            previous_stock = Some(stock);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The split-bore coupon, the bearing block at half size on 23 mm bar: an
/// 11 mm bore along Y through both blocks across the slot is cut halfway
/// from each end by two bores the user set at A90 and A270, each down to
/// 0.5 mm past the middle. Each one is
/// authorized to cut the modelled wall from its own end face, 9 mm from the
/// middle, down to its floor: 9.5 mm. With the wall running on past that
/// floor neither was authorized anything, and the replay counted the wall's
/// faceting as a gouge.
#[test]
fn a_bore_cut_halfway_from_each_end_authorizes_its_half_of_the_wall() {
    let step = include_bytes!("../../../../../cam/fixtures/coupons/split-bore.step");
    let part = analyse_step(step).unwrap();
    let mut draft = Draft::new("split-bore.step", &part.sha256);
    draft.settings["stock"] = json!({"mode":"cylinder","axis":"x","diameter":23.,"ends":0.});
    draft.settings["machine"]["profileId"] = json!("pm728vt");
    draft.settings["workholding"] = json!("none");
    let top = draft.add_setup("top", None).unwrap();
    draft
        .setup_settings
        .insert(top, json!({"origin":{"custom":[0., 0., 0.]}}));
    let mut job = draft.prepare(&part).unwrap();
    job.setups[0].fixture_program = false;
    let hole = part.analysis["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|feature| feature["record"]["diameter"].as_f64() == Some(11.))
        .and_then(|feature| feature["id"].as_str())
        .unwrap()
        .to_owned();
    // The bore from each end, turned to it, down to 0.5 mm past the middle.
    let bore = |id: &str, a: f64| {
        let mut operation = Operation {
            id: id.into(),
            setup: "top".into(),
            orientation: Some(chipwise_cam::Orientation::Rotary {
                a: Some(a),
                b: None,
                c: None,
            }),
            targets: Some(chipwise_cam::OperationTargets {
                features: vec![hole.clone()],
                ..Default::default()
            }),
            ..Operation::new(OpKind::Bore)
        };
        operation.overrides.insert("tool".into(), json!("em6"));
        operation.overrides.insert("floor_z_mm".into(), json!(-0.5));
        operation
    };
    let bores = [
        "0f3b1c52-8f43-4a77-9d0a-2d1f0b7a5e01".to_owned(),
        "0f3b1c52-8f43-4a77-9d0a-2d1f0b7a5e02".to_owned(),
    ];
    job.operations = vec![bore(&bores[0], 90.), bore(&bores[1], 270.)];
    let mut planner = Planner::default();
    let planned = planner
        .plan_with_final_stock_with_registry(&part, job, crate::sessions::application_registry())
        .unwrap();
    let removal = serde_json::to_value(&planned.programs[0].authorized_removal).unwrap();
    let mut ends = Vec::new();
    for id in &bores {
        let cylinders = removal[id.as_str()]
            .as_array()
            .unwrap_or_else(|| panic!("{removal}"));
        let [cylinder] = cylinders.as_slice() else {
            panic!("{removal}");
        };
        let mouth: [f64; 3] = serde_json::from_value(cylinder["mouth"].clone()).unwrap();
        let axis: [f64; 3] = serde_json::from_value(cylinder["axis_out"].clone()).unwrap();
        assert!(
            (mouth[0] - 12.0).abs() < 1e-6 && (mouth[2] - 3.0).abs() < 1e-6,
            "{removal}"
        );
        assert!((mouth[1].abs() - 9.0).abs() < 1e-6, "{removal}");
        assert!((axis[1] - mouth[1].signum()).abs() < 1e-9, "{removal}");
        assert!(
            (cylinder["radius_mm"].as_f64().unwrap() - 5.5).abs() < 1e-6,
            "{removal}"
        );
        assert!(
            (cylinder["depth_mm"].as_f64().unwrap() - 9.5).abs() < 1e-6,
            "{removal}"
        );
        ends.push(mouth[1].signum());
    }
    ends.sort_by(f64::total_cmp);
    assert_eq!(ends, [-1.0, 1.0]);
}
