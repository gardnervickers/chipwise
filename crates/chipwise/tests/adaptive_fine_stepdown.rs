//! Use the released motion and an analytic ramp to check fine cleanup.
use chipwise::{
    Document, Engine, EngineOptions, Job, Part, PlanControl, PostRequest, SimControl,
    job::{Origin, OriginZ, Setup, Stock, StockAccuracy, Workholding},
};
use chipwise_cam::spec::settings::FINE_STEPDOWN;
use serde_json::json;

const RAMP: &[u8] = include_bytes!("../../../cam/fixtures/coupons/ramp.step");
const POCKET: &[u8] = include_bytes!("../../../cam/fixtures/coupons/small-pocket.step");

fn document(model: &[u8], tool: &str) -> Document {
    let setup = Setup {
        id: "top".into(),
        origin: Origin {
            z: OriginZ::Custom,
            custom: Some([0.; 3]),
            ..Default::default()
        },
        ..Default::default()
    };
    let ramp = model == RAMP;
    let mut job = Job {
        machine: "xyz".into(),
        setups: vec![setup],
        stock: if ramp {
            Stock::grown([1., 1., 0.], [1., 1., 0.5])
        } else {
            Stock::grown([0.; 3], [0.; 3])
        },
        stock_accuracy: StockAccuracy::Custom(0.2),
        workholding: Some(Workholding::None),
        ..Default::default()
    };
    let mut settings = json!({
        "tool": tool, "stepdown_mm": 3., "stepover_mm": 0.9, "max_engagement_pct": 22.5,
        "bottom_allowance_mm": 0.2, "radial_allowance_mm": 0.3,
        "feed_mm_min": 600., "ramp_mm_min": 150., "spindle_rpm": 12000.
    });
    if ramp {
        settings["floor_z_mm"] = json!(-1.6);
    }
    job.add_operation(
        "roughing",
        "top",
        Default::default(),
        None,
        settings.as_object().unwrap().clone(),
    )
    .unwrap();
    Document::new(Part::from_step(model).unwrap(), job)
}

#[derive(Debug, PartialEq)]
struct RampResult {
    program: String,
    max_left: f64,
    spacing_levels: Option<u64>,
}

fn release_ramp(engine: &Engine, doc: &Document) -> RampResult {
    let plan = engine.plan(doc, &PlanControl::default()).unwrap();
    let verification = engine.verify(doc, &plan, &SimControl::default()).unwrap();
    let posted = engine
        .evaluate_post(doc, &plan, &verification, &PostRequest::default())
        .unwrap();
    let [file] = posted.files.as_slice() else {
        panic!("{:?}", posted.held);
    };
    let [sim] = verification.setups() else {
        panic!("one replay");
    };
    assert!(sim.posted() && sim.stock_chain_complete());
    let stock = sim.stock();
    assert_eq!(stock.summary.gouge_max_mm, 0.);
    assert_eq!(stock.summary.collisions, 0);

    // Model Z = 0.16 (X + Y). Setup X points along model Y, so this
    // becomes 0.16 (x - y) in the setup. Stay clear of the outer walls.
    let grid = stock.sampling_grid();
    let coordinate =
        |axis: usize, index: usize| grid.min[axis] + (index as f64 + 0.5) * grid.pitch[axis];
    let mut max_left = 0_f64;
    for ix in 0..grid.dims[0] {
        let x = coordinate(0, ix);
        if x.abs() > 3. {
            continue;
        }
        for iy in 0..grid.dims[1] {
            let y = coordinate(1, iy);
            if y.abs() > 3. {
                continue;
            }
            let mut ray = stock.dexel_intervals(2, [ix, iy]).unwrap();
            let [_, top] = ray.next().unwrap();
            assert!(ray.next().is_none());
            let left = top - 0.16 * (x - y);
            assert!(left > 0., "stock removed past the ramp at {x}, {y}");
            max_left = max_left.max(left);
        }
    }
    assert!(max_left > 0.);
    RampResult {
        program: file.text.clone(),
        max_left,
        spacing_levels: plan.job().operations[0].readouts["roughingFineStepUpLevels"].as_u64(),
    }
}

#[test]
fn explicit_fine_spacing_trims_the_rotated_ramp_and_reset_restores_automatic() {
    let engine = Engine::new(EngineOptions::default());
    let mut doc = document(RAMP, "em4");
    doc.edit(|job| job.setups[0].axes.x.direction = [0., 1., 0.]);
    let automatic = release_ramp(&engine, &doc);
    doc.edit(|job| {
        job.operations[0]
            .overrides
            .insert(FINE_STEPDOWN.native.into(), json!(0.6));
    });
    let fine = release_ramp(&engine, &doc);
    assert!(
        fine.max_left + 0.1 < automatic.max_left,
        "{} to {}",
        automatic.max_left,
        fine.max_left
    );
    assert_ne!(fine.program, automatic.program);
    assert!(fine.spacing_levels.is_some_and(|n| n > 0));

    let reopened = Document::load(Part::from_step(RAMP).unwrap(), &doc.save()).unwrap();
    assert_eq!(
        release_ramp(&Engine::new(EngineOptions::default()), &reopened),
        fine
    );
    doc.edit(|job| {
        job.operations[0].overrides.remove(FINE_STEPDOWN.native);
    });
    assert_eq!(release_ramp(&engine, &doc), automatic);
}

#[test]
fn fine_spacing_does_not_make_an_oversize_cutter_fit() {
    let mut doc = document(POCKET, "em10");
    doc.edit(|job| {
        job.operations[0]
            .overrides
            .insert(FINE_STEPDOWN.native.into(), json!(0.6));
    });
    let plan = Engine::new(EngineOptions::default())
        .plan(&doc, &Default::default())
        .unwrap();
    let outcome = &plan.planned().operation_outcomes[0];
    assert_eq!(outcome["status"], "skipped", "{outcome:?}");
    assert!(
        outcome["reason"]
            .as_str()
            .unwrap()
            .contains("outside tool reach"),
        "{outcome:?}"
    );
    assert!(plan.toolpaths("top").is_empty());
}

#[test]
fn a_bad_native_fine_spacing_does_not_fall_back_to_automatic() {
    let engine = Engine::new(EngineOptions::default());
    for invalid in [json!(0.), json!(-0.6), json!("0.6")] {
        let mut doc = document(RAMP, "em4");
        doc.edit(|job| {
            job.operations[0]
                .overrides
                .insert(FINE_STEPDOWN.native.into(), invalid);
        });
        let plan = engine.plan(&doc, &Default::default()).unwrap();
        let outcome = &plan.planned().operation_outcomes[0];
        assert_eq!(outcome["status"], "refused", "{outcome:?}");
        assert!(
            outcome["reason"]
                .as_str()
                .unwrap()
                .contains(FINE_STEPDOWN.label),
            "{outcome:?}",
        );
        assert!(plan.toolpaths("top").is_empty());
    }
}
