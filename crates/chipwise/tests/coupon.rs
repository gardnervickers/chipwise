//! The second host end to end: a STEP file to a verified NC program
//! through the library alone, with no HTTP crate in the build.

#[path = "../examples/coupon.rs"]
mod coupon;

use chipwise::{
    Document, Engine, EngineOptions, Error, Job, Part, PlanControl, PostRequest, SimControl,
    job::{FaceReference, Stock, StockAccuracy},
    post::program_identity,
};

/// A 40 x 30 x 10 plate with a closed 20 x 14 x 4 pocket, 3 mm corners.
const POCKET: &[u8] = include_bytes!("../../../cam/fixtures/coupons/pocket.step");

/// The pocket floor in this STEP import.
const POCKET_FLOOR: usize = 14;

/// A job the host set up itself: one setup, top face up, with the
/// operations its features offer.
fn top_up() -> Job {
    let mut job = Job::default();
    job.setups = vec![chipwise::job::Setup::default()];
    job
}

/// The pocket holds 20 x 14 x 4 mm less its four 3 mm corner fillets.
const POCKET_MM3: f64 = (20. * 14. - (4. - std::f64::consts::PI) * 9.) * 4.;

#[test]
fn the_coupon_host_faces_and_roughs_the_pocket_and_posts_what_it_verified() {
    let run = coupon::run(POCKET, "pocket.step", POCKET_FLOOR).unwrap();
    let job = run.document.job();
    let [setup] = job.setups.as_slice() else {
        panic!("one authored setup");
    };
    assert!(!setup.suggest);
    let [facing, roughing] = job.operations.as_slice() else {
        panic!("two authored operations");
    };
    assert_eq!(facing.kind.as_str(), "facing");
    assert_eq!(roughing.kind.as_str(), "roughing");
    let targets = roughing.targets.as_ref().unwrap();
    let [reference @ FaceReference::Step(_)] = targets.face_references.as_slice() else {
        panic!("one importer-issued floor reference");
    };
    assert_eq!(
        Some(reference.clone()),
        run.document.part().face_reference(POCKET_FLOOR)
    );
    assert!(targets.faces.is_empty());
    let Stock::Relative { z_max, .. } = job.stock else {
        panic!("offset stock");
    };
    assert_eq!(z_max, coupon::STOCK_TOP_MM);

    // Facing clears the added stock over the plate at X15. The picked pocket
    // still contains material at Z8 until roughing reaches its Z6 floor.
    let above_plate = [15.0, 0.0, 11.0].into();
    let inside_pocket = [0.0, 0.0, 8.0].into();
    let plate = [15.0, 0.0, 8.0].into();
    assert!(!run.stock_after_facing.occupied(above_plate).unwrap().inside);
    assert!(
        run.stock_after_facing
            .occupied(inside_pocket)
            .unwrap()
            .inside
    );
    assert!(!run.final_stock.occupied(inside_pocket).unwrap().inside);
    assert!(run.final_stock.occupied(plate).unwrap().inside);

    let blocking: Vec<_> = run
        .verification
        .findings()
        .filter(|finding| finding.blocks_post())
        .map(|finding| finding.text())
        .collect();
    assert!(blocking.is_empty(), "{blocking:#?}");

    let [setup] = run.verification.setups() else {
        panic!("one setup");
    };
    assert!(setup.posted());
    // Account for the whole facing layer before checking pocket removal.
    let removed: f64 = setup.stock().removed_volume_by_line().values().sum();
    let facing_volume = 40.0 * 30.0 * coupon::STOCK_TOP_MM;
    assert!(
        removed - facing_volume > POCKET_MM3 * 0.8,
        "removed {removed} mm3 total"
    );

    let [file] = run.posted.files.as_slice() else {
        panic!("one program");
    };
    assert!(file.name.starts_with("pocket."), "{}", file.name);
    assert!(file.text.contains("M30") || file.text.contains("M2"));
    let [decision] = run.posted.decisions.as_slice() else {
        panic!("one release decision");
    };
    assert!(decision.eligible);
    assert_eq!(decision.setup, file.setup);
    let emitted: Vec<_> = decision
        .operations
        .iter()
        .filter(|operation| operation.requested && operation.emitted)
        .map(|operation| operation.id.as_str())
        .collect();
    assert_eq!(emitted, [facing.id.as_str(), roughing.id.as_str()]);
    assert_eq!(
        decision.replayed_identity.as_deref(),
        Some(program_identity(&file.text).as_str())
    );
}

#[test]
fn a_result_from_another_revision_is_refused() {
    let engine = Engine::new(EngineOptions::default());
    let mut document = Document::new(Part::from_step(POCKET).unwrap(), top_up());
    let plan = engine.plan(&document, &PlanControl::default()).unwrap();
    let verification = engine
        .verify(&document, &plan, &SimControl::default())
        .unwrap();
    let mut interrupted = document.clone();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        interrupted.edit(|job| {
            job.finish_tolerance_mm *= 0.5;
            job.step.sha256 = "0".repeat(64);
            panic!("interrupted edit");
        });
    }));
    assert!(result.is_err());
    Document::load(interrupted.part().clone(), &interrupted.save()).unwrap();
    assert!(matches!(
        engine.verify(&interrupted, &plan, &SimControl::default()),
        Err(Error::Stale)
    ));

    document.edit(|job| job.finish_tolerance_mm *= 0.5);
    let stale = |result: Result<_, Error>| result.err().map(|error| error.code());
    assert_eq!(
        stale(
            engine
                .verify(&document, &plan, &SimControl::default())
                .map(drop)
        ),
        Some("stale")
    );
    assert_eq!(
        stale(
            engine
                .post(&document, &plan, &verification, &PostRequest::default())
                .map(drop)
        ),
        Some("stale")
    );
}

#[test]
fn a_finer_stock_accuracy_replays_the_same_plan_on_a_finer_grid() {
    let engine = Engine::new(EngineOptions::default());
    let replay = |accuracy| {
        let mut job = top_up();
        job.stock_accuracy = accuracy;
        let document = Document::new(Part::from_step(POCKET).unwrap(), job);
        let plan = engine.plan(&document, &PlanControl::default()).unwrap();
        let verification = engine
            .verify(&document, &plan, &SimControl::default())
            .unwrap();
        let [setup] = verification.setups() else {
            panic!("one setup");
        };
        let removed: f64 = setup.stock().removed_volume_by_line().values().sum();
        (setup.stock().grid().pitch, removed)
    };
    let (normal, normal_removed) = replay(StockAccuracy::Normal);
    for (accuracy, refinement) in [(StockAccuracy::Fine, 1.5), (StockAccuracy::Finest, 2.0)] {
        let (pitch, removed) = replay(accuracy);
        for axis in 0..3 {
            let ratio = normal[axis] / pitch[axis];
            assert!((ratio - refinement).abs() < 0.1, "{accuracy:?} axis {axis}: {ratio}");
        }
        // The same toolpaths take out the same material, sampled finer.
        assert!(
            (removed - normal_removed).abs() < normal_removed * 0.03,
            "{accuracy:?} removed {removed} mm3, normal {normal_removed} mm3"
        );
    }
}

/// The library is what a host links: nothing in it serves HTTP or runs an
/// async runtime.
#[test]
fn the_library_links_no_http_or_async_runtime() {
    let lock = include_str!("../../../Cargo.lock");
    let mut dependencies = std::collections::BTreeMap::<&str, Vec<&str>>::new();
    for package in lock.split("[[package]]").skip(1) {
        let name = package
            .lines()
            .find_map(|line| line.strip_prefix("name = "))
            .unwrap()
            .trim_matches('"');
        let listed = package
            .split_once("dependencies = [")
            .map(|(_, rest)| rest.split_once(']').unwrap().0)
            .unwrap_or_default();
        dependencies.entry(name).or_default().extend(
            listed
                .lines()
                .map(|line| line.trim().trim_matches(',').trim_matches('"'))
                .filter_map(|line| line.split(' ').next())
                .filter(|name| !name.is_empty()),
        );
    }
    let mut reached = std::collections::BTreeSet::new();
    let mut queue = vec!["chipwise"];
    while let Some(name) = queue.pop() {
        if reached.insert(name) {
            queue.extend(dependencies.get(name).into_iter().flatten());
        }
    }
    for banned in ["axum", "hyper", "tokio", "tower", "chipwise-cam-server"] {
        assert!(!reached.contains(banned), "chipwise reaches {banned}");
    }
}

#[test]
fn equal_revisions_do_not_make_document_snapshots_interchangeable() {
    let engine = Engine::new(EngineOptions::default());
    let mut a = Document::new(Part::from_step(POCKET).unwrap(), top_up());
    let mut other_job = top_up();
    other_job.finish_tolerance_mm *= 0.5;
    let b = Document::new(a.part().clone(), other_job);
    let check = |doc: &Document, other: &Document| {
        assert_eq!(doc.rev(), other.rev());
        let plan = engine.plan(doc, &PlanControl::default()).unwrap();
        let unchanged = doc.clone();
        let control = SimControl::default();
        let verified = engine.verify(&unchanged, &plan, &control).unwrap();
        let setup = verified.setups().first().unwrap().setup();
        assert!(engine.simulate(&unchanged, &plan, setup, &control).is_ok());
        let request = PostRequest::default();
        let posted = engine.post(&unchanged, &plan, &verified, &request).unwrap();
        assert!(!posted.files.is_empty());
        let wrong = engine.post(other, &plan, &verified, &request);
        assert!(
            matches!(wrong, Err(Error::Stale)),
            "foreign post returned {:?}",
            wrong.map(|p| p.files.len())
        );
        assert!(matches!(
            engine.verify(other, &plan, &control),
            Err(Error::Stale)
        ));
        assert!(matches!(
            engine.simulate(other, &plan, setup, &control),
            Err(Error::Stale)
        ));
    };
    check(&a, &b);
    let mut fork = a.clone();
    a.edit(|job| job.finish_tolerance_mm *= 0.75);
    fork.edit(|job| job.finish_tolerance_mm *= 0.5);
    check(&a, &fork);
}
