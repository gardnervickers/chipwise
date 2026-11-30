use camlib::motion::{Curve, Motion, Plane};
use chipwise_cam::{Job, Planned, Planner, analyse_step, engagement_path};
use chipwise_engagement::swept_stock::{BoxStock, SweptStock};

const CENTERS: [[f64; 2]; 3] = [[32., 17.], [72., 17.], [37., 57.]];

fn rough_motions(plan: &Planned) -> Vec<&Motion> {
    let rough = plan
        .job
        .operations
        .iter()
        .find(|op| op.enabled && op.kind == "roughing")
        .unwrap();
    assert_eq!(
        rough.status.as_deref(),
        Some("generated"),
        "{:?}",
        rough.reason
    );
    plan.programs
        .iter()
        .flat_map(|setup| &setup.motions)
        .filter(|motion| motion.operation == rough.id)
        .collect()
}

/// A helix can be split into any number of turns/blocks by the planner. Count
/// the bore sites it enters using their known work coordinates on the STEP part.
fn rough_helix_sites(motions: &[&Motion]) -> [bool; 3] {
    CENTERS.map(|[x, y]| {
        motions.iter().any(|motion| {
            matches!(&motion.curve, Curve::Helix { start, end, center, plane: Plane::Xy, .. }
            if end[2] < start[2] && (center[0] - x).hypot(center[1] - y) < 2.)
        })
    })
}

fn stock_after(plan: &Planned, op_id: &str) -> SweptStock {
    let path = engagement_path::path(plan, op_id).unwrap();
    SweptStock::with_geometries(BoxStock::new(vec![path.stock]), path.moves, path.geometries)
}

fn has_material(stock: &SweptStock, [x, y]: [f64; 2]) -> bool {
    // Inside the only rough layer intersecting the counterbore mouths.
    !stock
        .intervals(x, y, stock.moves().len(), 0., -4.01, -3.99)
        .is_empty()
}

#[test]
fn bracket_roughing_reserves_only_bores_with_a_later_owner() {
    let part = analyse_step(include_bytes!("../../../cam/samples/bracket.step")).unwrap();
    let mut job = Job::default();
    job.prefs.pocket_roughing = Some("offset".into());
    let mut planner = Planner::default();
    let reserved = planner.plan_preview(&part, job).unwrap();
    let rough = rough_motions(&reserved);
    let rough_id = &rough[0].operation;
    let geometries = reserved.plan["setups"][0]["operations"].as_array().unwrap();
    let owner = |kind: &str, diameter: f64| {
        let op = geometries
            .iter()
            .find(|o| o["kind"] == kind && o["diameter"] == diameter)
            .unwrap();
        assert_eq!(op["status"], "generated", "{op}");
        let name = op["id"].as_str().unwrap();
        let ranges = &reserved.programs[0].operations;
        let rough = ranges.iter().find(|r| r.id == *rough_id).unwrap();
        let downstream = ranges.iter().find(|r| r.id == name).unwrap();
        assert!(downstream.start >= rough.end && downstream.end > downstream.start);
        name
    };
    let counterbore = owner("counterbore", 15.);
    let blind_bore = owner("holes", 20.);
    // Off-center probes lie outside the preceding Ø9 pilots and inside the
    // finished mouths. The Ø20 probe is 8 mm from the blind bore axis.
    let witnesses = [[38., 17.], [78., 17.], [45., 57.]];
    let after_counterbore = stock_after(&reserved, counterbore);
    let after_blind_bore = stock_after(&reserved, blind_bore);
    assert!(!has_material(&after_counterbore, witnesses[0]));
    assert!(!has_material(&after_counterbore, witnesses[1]));
    assert!(!has_material(&after_blind_bore, witnesses[2]));
    assert_eq!(rough_helix_sites(&rough), [false; 3]);
    let reserved_stock = stock_after(&reserved, rough_id);
    assert_eq!(
        witnesses.map(|p| has_material(&reserved_stock, p)),
        [true; 3]
    );

    // The Ø9 pilots remain enabled. They do not own the surrounding Ø15
    // counterbore. The independent Ø20 blind-bore operation remains enabled.
    let mut disabled = reserved.job.clone();
    disabled
        .operations
        .iter_mut()
        .find(|op| op.id == counterbore)
        .unwrap()
        .enabled = false;
    let replanned = planner.plan_preview(&part, disabled.clone()).unwrap();
    let rebuilt = Planner::default().plan_preview(&part, disabled).unwrap();
    let replanned_rough = rough_motions(&replanned);
    assert_eq!(replanned_rough, rough_motions(&rebuilt));
    assert_eq!(rough_helix_sites(&replanned_rough), [true, true, false]);
    let restored_stock = stock_after(&replanned, rough_id);
    assert_eq!(
        witnesses.map(|p| has_material(&restored_stock, p)),
        [false, false, true]
    );

    // Both plans rough the outer blank and retain the material beyond each mouth.
    for stock in [&reserved_stock, &restored_stock] {
        assert!(!has_material(stock, [123.5, 42.]));
        assert!(has_material(stock, [40.5, 17.]));
        assert!(has_material(stock, [80.5, 17.]));
        assert!(has_material(stock, [48.5, 57.]));
    }
}

#[test]
fn unretargeted_copies_of_a_rougher_and_a_bore_inherit_their_template_scope() {
    let part = analyse_step(include_bytes!("../../../cam/samples/bracket.step")).unwrap();
    let mut planner = Planner::default();
    let mut job = planner.plan_preview(&part, Job::default()).unwrap().job;
    let source_id = |kind| {
        job.operations
            .iter()
            .find(|op| op.kind == kind)
            .unwrap()
            .id
            .clone()
    };
    let rougher = source_id("roughing");
    let counterbore = source_id("counterbore");
    let first_copy = job.duplicate_operation(&rougher).unwrap();
    let second_copy = job.duplicate_operation(&first_copy).unwrap();
    let bore_copy = job.duplicate_operation(&counterbore).unwrap();
    for op in &mut job.operations {
        if op.id == rougher || op.id == first_copy || op.id == counterbore {
            op.enabled = false;
        }
    }
    // This copy-of-a-copy is the first enabled rougher, so it must remove
    // exterior stock while leaving the three mouths to their later owners.
    let copied = planner.plan_preview(&part, job).unwrap();
    let motions = rough_motions(&copied);
    assert_eq!(motions[0].operation, second_copy);
    assert_eq!(rough_helix_sites(&motions), [false; 3]);
    let stock = stock_after(&copied, &second_copy);
    assert!(!has_material(&stock, [123.5, 42.]));
    assert!(has_material(&stock, [78., 17.]));

    let mut refused = copied.job.clone();
    let owner = refused
        .operations
        .iter_mut()
        .find(|op| op.id == bore_copy)
        .unwrap();
    // A face mill wider than the Ø15 counterbore cannot machine its floor.
    owner.overrides.insert("tool".into(), "fm25".into());
    let refused = planner.plan_preview(&part, refused).unwrap();
    assert_eq!(
        refused
            .job
            .operations
            .iter()
            .find(|op| op.id == bore_copy)
            .unwrap()
            .status
            .as_deref(),
        Some("refused")
    );
    assert_eq!(
        rough_helix_sites(&rough_motions(&refused)),
        [true, true, false]
    );

    let mut retargeted = copied.job;
    let bore = retargeted
        .operations
        .iter_mut()
        .find(|op| op.id == bore_copy)
        .unwrap();
    assert_eq!(bore.geometry.as_ref().unwrap()["template"], counterbore);
    bore.targets = Some(chipwise_cam::OperationTargets {
        features: vec!["holes:16.35".into()],
        ..Default::default()
    });
    // The saved native schema accepts both a source template and a more
    // specific selector. Reopening the job must preserve the selection.
    let reopened = serde_json::from_value(serde_json::to_value(retargeted).unwrap()).unwrap();
    let narrowed = planner.plan_preview(&part, reopened).unwrap();
    // An edited owner selecting the first counterbore cannot reserve the
    // unselected second one. The independent Ø20 bore remains covered.
    let narrow_bore = narrowed.plan["setups"][0]["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["id"] == bore_copy)
        .unwrap();
    assert_eq!(narrow_bore["status"], "generated");
    assert_eq!(narrow_bore["centers"], serde_json::json!([[32., 17.]]));
    let sites = rough_helix_sites(&rough_motions(&narrowed));
    assert!(sites[1] && !sites[2], "{sites:?}");
}
